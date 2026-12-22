//! Shared app state for every view: the model, the Modbus client and the
//! config file. Views hold an `Entity<Store>`, observe it, and change the
//! model only through [`Store::act`], which also runs the resulting effect.
//!
//! The store owns what the TS components did with timers and promises: the
//! client calls, the 200 ms floor on user operations (`minDelay`), the
//! auto-read interval, the client event pump and saving the config.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::{Context, Task};
use modbus_core::{Client, Event};

use crate::model::config::{Config, Loaded, quarantine};
use crate::model::debugger::{Debugger, Effect};
use std::path::Path;

/// User operations take at least this long, so busy states are visible
/// (`minDelay` in `lib/modbus-format.ts`). Silent polls skip it.
const MIN_BUSY: Duration = Duration::from_millis(200);
/// Quiet time before a changed config is written.
const SAVE_DEBOUNCE: Duration = Duration::from_millis(300);

pub struct Store {
    pub dbg: Debugger,
    client: Client,
    config_path: Option<PathBuf>,
    /// The config last written (or loaded): nothing is saved while it matches.
    saved: Config,
    save_task: Option<Task<()>>,
    /// The running auto-read timer and the interval it was started with.
    auto_read: Option<(u64, Task<()>)>,
    /// The last save failure logged, so a retry that fails the same way
    /// does not log again.
    save_error: Option<String>,
    _pump: Task<()>,
}

impl Store {
    /// Loads the config from `MODBUSX_CONFIG`, or the default path.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let config_path = std::env::var_os("MODBUSX_CONFIG")
            .map(PathBuf::from)
            .or_else(Config::default_path);
        let (config, loaded) = config_path
            .as_deref()
            .map_or((Config::default(), Loaded::Missing), Config::load_checked);
        let mut dbg = Debugger::new(&config);
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let (config_path, note) = guard_config_path(config_path, &loaded, &stamp);
        if let Some((msg, detail)) = note {
            dbg.log_sys(msg, Some(detail), true);
        }
        let client = Client::new();
        let events = client.events();

        // Drain the client's events in batches, then notify once per batch.
        let pump = cx.spawn(async move |this, cx| {
            while let Ok(first) = events.recv().await {
                let mut batch = vec![first];
                while let Ok(next) = events.try_recv() {
                    batch.push(next);
                }
                let alive = this.update(cx, |store, cx| {
                    for event in batch {
                        match event {
                            Event::Frame { dir, bytes, ts_ms } => {
                                store.dbg.on_frame(dir, &bytes, ts_ms)
                            }
                            Event::State(state) => store.dbg.on_state(state),
                        }
                    }
                    store.changed(cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        Self {
            dbg,
            client,
            config_path,
            saved: config,
            save_task: None,
            auto_read: None,
            save_error: None,
            _pump: pump,
        }
    }

    /// Change the model; if it asks for I/O, send it to the client and feed
    /// the answer back. Notifies observers and saves the config.
    pub fn act(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Debugger) -> Option<Effect>) {
        if let Some(effect) = f(&mut self.dbg) {
            self.run(effect, cx);
        }
        self.changed(cx);
    }

    /// Send an effect to the client.
    fn run(&mut self, effect: Effect, cx: &mut Context<Self>) {
        let started = self.user_operation(&effect).then(Instant::now);
        self.send(effect, started, cx);
    }

    /// Connect, Disconnect, and any request that is not a silent poll.
    fn user_operation(&self, effect: &Effect) -> bool {
        match effect {
            Effect::Connect(_) | Effect::Disconnect => true,
            Effect::Read(_) | Effect::Write(_) => self.dbg.sending(),
        }
    }

    /// `started` is when the user operation began, or `None` for a poll.
    fn send(&mut self, effect: Effect, started: Option<Instant>, cx: &mut Context<Self>) {
        match effect {
            Effect::Connect(settings) => {
                let pending = self.client.connect(settings);
                cx.spawn(async move |this, cx| {
                    let result = pending.wait().await;
                    floor(started, cx).await;
                    this.update(cx, |store, cx| {
                        store.dbg.on_connect_result(result);
                        store.changed(cx);
                    })
                    .ok();
                })
                .detach();
            }
            Effect::Disconnect => {
                let pending = self.client.disconnect();
                cx.spawn(async move |this, cx| {
                    let result = pending.wait().await;
                    floor(started, cx).await;
                    this.update(cx, |store, cx| {
                        store.dbg.on_disconnect_result(result);
                        store.changed(cx);
                    })
                    .ok();
                })
                .detach();
            }
            Effect::Read(request) => {
                let pending = self.client.read(request);
                cx.spawn(async move |this, cx| {
                    let result = pending.wait().await;
                    floor(started, cx).await;
                    this.update(cx, |store, cx| {
                        let next = store.dbg.on_read_result(result);
                        store.follow_up(next, started, cx);
                    })
                    .ok();
                })
                .detach();
            }
            Effect::Write(request) => {
                let pending = self.client.write(request);
                cx.spawn(async move |this, cx| {
                    let result = pending.wait().await;
                    floor(started, cx).await;
                    this.update(cx, |store, cx| {
                        let next = store.dbg.on_write_result(result);
                        store.follow_up(next, started, cx);
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    /// The next write run or the read-back continues the same operation; a
    /// queued Exec released by a poll starts a new one.
    fn follow_up(
        &mut self,
        next: Option<Effect>,
        started: Option<Instant>,
        cx: &mut Context<Self>,
    ) {
        if let Some(effect) = next {
            let started = if self.user_operation(&effect) {
                Some(started.unwrap_or_else(Instant::now))
            } else {
                None
            };
            self.send(effect, started, cx);
        }
        self.changed(cx);
    }

    /// After any model change: notify, keep the auto-read timer in step and
    /// schedule a save.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.sync_auto_read(cx);
        self.schedule_save(cx);
        cx.notify();
    }

    /// One timer while auto-read runs, restarted when the interval changes
    /// (`setInterval` in `dbg.tsx:419`). Ticks are fixed-rate, measured from
    /// when the timer started: a timer that wakes late does not push every
    /// later tick back (sleeping `ms` after each wake-up ran about 8% slow).
    fn sync_auto_read(&mut self, cx: &mut Context<Self>) {
        let want = self
            .dbg
            .auto_read_running()
            .then(|| self.dbg.auto_read_interval());
        if self.auto_read.as_ref().map(|(ms, _)| *ms) == want {
            return;
        }
        self.auto_read = want.map(|ms| {
            let period = Duration::from_millis(ms);
            let task = cx.spawn(async move |this, cx| {
                let start = Instant::now();
                loop {
                    let due = next_tick(start.elapsed(), period);
                    cx.background_executor()
                        .timer(due.saturating_sub(start.elapsed()))
                        .await;
                    let alive = this.update(cx, |store, cx| {
                        if let Some(effect) = store.dbg.auto_read_tick() {
                            store.run(effect, cx);
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            });
            (ms, task)
        });
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.config_path.is_none() || self.dbg.config() == self.saved {
            return;
        }
        // Replacing the task cancels the previous wait.
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DEBOUNCE).await;
            this.update(cx, |store, cx| {
                store.save_now();
                // A failure adds a log line: show it now.
                cx.notify();
            })
            .ok();
        }));
    }

    /// Writes the config if it changed. A failure is logged once and the
    /// next change tries again.
    fn save_now(&mut self) {
        let config = self.dbg.config();
        let Some(path) = &self.config_path else {
            return;
        };
        if config == self.saved {
            return;
        }
        match config.save(path) {
            Ok(()) => {
                self.saved = config;
                self.save_error = None;
            }
            Err(e) => {
                let message = e.to_string();
                if self.save_error.as_deref() != Some(message.as_str()) {
                    self.dbg.log_sys(
                        format!("Saving settings to {} failed", path.display()),
                        Some(message.clone()),
                        true,
                    );
                    self.save_error = Some(message);
                }
            }
        }
    }
}

/// Changes made in the last moments before the window closes are written
/// here: the store is dropped before app-quit observers run.
impl Drop for Store {
    fn drop(&mut self) {
        self.save_now();
    }
}

/// Decides where settings may be saved after loading them, so the defaults
/// never overwrite a file that was not understood. A file that was read but
/// is not valid settings is moved aside to `.bad-<stamp>`; a path that could
/// not be read at all (locked, a directory) is left alone and saving is off.
/// Returns the path to save to and an error line for the log.
fn guard_config_path(
    path: Option<PathBuf>,
    loaded: &Loaded,
    stamp: &str,
) -> (Option<PathBuf>, Option<(String, String)>) {
    let Some(p) = path else {
        return (None, None);
    };
    let off = |p: &Path, detail: String| {
        (
            None,
            Some((
                format!(
                    "Settings file {} could not be read; changes will not be saved",
                    p.display()
                ),
                detail,
            )),
        )
    };
    match loaded {
        Loaded::Ok | Loaded::Missing => (Some(p), None),
        Loaded::Unreadable(reason) => off(&p, reason.clone()),
        Loaded::Corrupt(reason) if p.is_file() => match quarantine(&p, stamp) {
            Ok(bad) => (
                Some(p),
                Some((
                    format!("Settings file was unreadable; kept as {}", bad.display()),
                    reason.clone(),
                )),
            ),
            Err(e) => off(&p, format!("{reason}; moving it aside failed: {e}")),
        },
        Loaded::Corrupt(reason) => off(&p, reason.clone()),
    }
}

/// Waits out the rest of [`MIN_BUSY`] for a user operation.
async fn floor(started: Option<Instant>, cx: &mut gpui_kit::AsyncApp) {
    if let Some(started) = started {
        let left = (started + MIN_BUSY).saturating_duration_since(Instant::now());
        if !left.is_zero() {
            cx.background_executor().timer(left).await;
        }
    }
}

/// The first fixed-rate tick strictly after `elapsed`, as an offset from the
/// timer's start. Ticks that were missed are skipped, like `setInterval`.
fn next_tick(elapsed: Duration, period: Duration) -> Duration {
    let period_ns = period.as_nanos().max(1);
    let n = elapsed.as_nanos() / period_ns + 1;
    Duration::from_nanos(u64::try_from(n * period_ns).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    #[test]
    fn auto_read_ticks_are_fixed_rate() {
        use super::next_tick;
        let ms = Duration::from_millis;
        assert_eq!(next_tick(ms(0), ms(100)), ms(100));
        // A tick that woke 8 ms late does not delay the next one.
        assert_eq!(next_tick(ms(108), ms(100)), ms(200));
        assert_eq!(next_tick(ms(200), ms(100)), ms(300));
        // A long stall skips the missed ticks instead of firing them in a burst.
        assert_eq!(next_tick(ms(1050), ms(100)), ms(1100));
    }

    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir()
            .join(format!("modbusxrs-store-test-{}", std::process::id()))
            .join(name);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_directory_is_neither_renamed_nor_overwritten() {
        let path = dir("as-dir").join("config.json");
        std::fs::create_dir_all(&path).unwrap();
        let (_, loaded) = Config::load_checked(&path);
        let (save_to, note) = guard_config_path(Some(path.clone()), &loaded, "x");
        assert_eq!(save_to, None);
        assert!(note.is_some());
        assert!(path.is_dir());
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_corrupt_file_is_moved_aside_and_saving_continues() {
        let path = dir("corrupt").join("config.json");
        std::fs::write(&path, "{\"settings\":").unwrap();
        let (_, loaded) = Config::load_checked(&path);
        let (save_to, note) = guard_config_path(Some(path.clone()), &loaded, "t");
        assert_eq!(save_to.as_deref(), Some(path.as_path()));
        assert!(note.unwrap().0.contains("kept as"));
        assert!(!path.exists());
        let bad = path.with_file_name("config.json.bad-t");
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "{\"settings\":");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn missing_or_good_files_keep_saving() {
        let path = PathBuf::from("nowhere/config.json");
        assert_eq!(
            guard_config_path(Some(path.clone()), &Loaded::Missing, "t"),
            (Some(path.clone()), None)
        );
        assert_eq!(
            guard_config_path(Some(path.clone()), &Loaded::Ok, "t"),
            (Some(path), None)
        );
    }
}
