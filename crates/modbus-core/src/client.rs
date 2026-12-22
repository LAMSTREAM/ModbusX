//! The Modbus client: one worker thread owns the link (plan D1-A).
//!
//! Requests reach the worker through an `async-channel` command queue, one at
//! a time, which gives the serialisation the Electron build gets from its
//! `Mutex`. Each request carries a `bounded(1)` reply channel; TX/RX frames and
//! link-state changes go out on one event channel.
//!
//! Fast-fail cancel: `connect` and `disconnect` bump a shared epoch before they
//! are queued. A request records the epoch when it is queued; the worker checks
//! it before starting, between ~50 ms read slices and right before TX, and
//! fails the request with `Request cancelled` once it has moved. The epoch is
//! never reset. A broadcast's write and flush cannot be interrupted.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{fmt, io};

use async_channel::{Receiver, Sender};

use crate::error::{Error, Result};
use crate::frame_rtu::{self, Parsed, Reply};
use crate::frame_tcp;
use crate::link::{self, Link};
use crate::request::{
    Expect, LinkSettings, ReadRequest, ReadResult, SerialSettings, Settings, WriteOutcome,
    WriteRequest, read_pdu, validate_read, validate_settings, validate_write, write_pdu,
};

/// Floor for opening a link: a USB-serial open or a TCP handshake can take far
/// longer than the response timeout.
const CONNECT_DEADLINE_MIN_MS: u64 = 3000;
/// Longest wait on a read before the epoch is checked again.
const READ_SLICE: Duration = Duration::from_millis(50);
/// How often an idle link is checked for loss or unsolicited bytes.
const PROBE_INTERVAL: Duration = Duration::from_millis(250);
/// Quiet time after an RTU broadcast so every device can apply it.
const BROADCAST_TURNAROUND: Duration = Duration::from_millis(200);
/// Added to a broadcast frame's wire time to bound its send.
const BROADCAST_SEND_MARGIN_MS: u64 = 1000;
/// Drain before RTU TX: the quiet gap never drops below this.
const DRAIN_QUIET_MIN: Duration = Duration::from_millis(5);
/// Drain before RTU TX gives up after this long (or the response timeout).
const DRAIN_TIME_CAP: Duration = Duration::from_millis(500);
/// Drain before RTU TX gives up after this many bytes.
const DRAIN_BYTE_CAP: usize = 256;
/// Longest wait for an earlier open that is still running before a new one
/// (`CLOSE_GRACE_MS` in `modbus-client.ts`).
const LATE_OPEN_GRACE: Duration = Duration::from_millis(2000);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Tx,
    Rx,
}

/// Link state owned by the worker. `Lost` means dropped without a disconnect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnState {
    Disconnected,
    Connecting,
    Connected { warning: Option<String> },
    Lost { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Raw traffic; `ts_ms` is milliseconds since the Unix epoch.
    Frame {
        dir: Dir,
        bytes: Vec<u8>,
        ts_ms: u64,
    },
    State(ConnState),
}

/// The answer to one command; await it or block on it.
pub struct Pending<T>(Receiver<Result<T>>);

impl<T> Pending<T> {
    fn ready(result: Result<T>) -> Self {
        let (tx, rx) = async_channel::bounded(1);
        let _ = tx.try_send(result);
        Pending(rx)
    }

    pub async fn wait(self) -> Result<T> {
        self.0.recv().await.unwrap_or_else(|_| Err(stopped()))
    }

    pub fn wait_blocking(self) -> Result<T> {
        self.0.recv_blocking().unwrap_or_else(|_| Err(stopped()))
    }
}

fn stopped() -> Error {
    Error::failed("Modbus worker stopped")
}

type Opener = Arc<dyn Fn(&LinkSettings, Duration) -> io::Result<Box<dyn Link>> + Send + Sync>;
type ReplyTo<T> = Sender<Result<T>>;

enum Command {
    Connect {
        settings: Settings,
        epoch: u64,
        reply: ReplyTo<()>,
    },
    Disconnect {
        reply: ReplyTo<()>,
    },
    Read {
        request: ReadRequest,
        epoch: u64,
        reply: ReplyTo<ReadResult>,
    },
    Write {
        request: WriteRequest,
        epoch: u64,
        reply: ReplyTo<WriteOutcome>,
    },
    State {
        reply: ReplyTo<ConnState>,
    },
    Probe,
    Shutdown,
}

/// Handle to the worker. Dropping it cancels any request, closes the link and
/// joins the worker.
pub struct Client {
    commands: Sender<Command>,
    events: Receiver<Event>,
    epoch: Arc<AtomicU64>,
    worker: Option<JoinHandle<()>>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client").finish_non_exhaustive()
    }
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    pub fn new() -> Self {
        Self::with_opener(Arc::new(link::open))
    }

    fn with_opener(opener: Opener) -> Self {
        let (commands, command_rx) = async_channel::unbounded();
        let (event_tx, events) = async_channel::unbounded();
        let epoch = Arc::new(AtomicU64::new(0));
        let probe_pending = Arc::new(AtomicBool::new(false));

        let mut worker = Worker {
            conn: None,
            state: ConnState::Disconnected,
            pending_open: None,
            epoch: epoch.clone(),
            events: event_tx,
            opener,
            probe_pending: probe_pending.clone(),
            next_txn: 1,
        };
        let worker = thread::Builder::new()
            .name("modbus-worker".into())
            .spawn(move || worker.run(command_rx))
            .expect("spawn modbus worker");

        let ticks = commands.clone();
        thread::Builder::new()
            .name("modbus-probe".into())
            .spawn(move || {
                while !ticks.is_closed() {
                    thread::sleep(PROBE_INTERVAL);
                    // At most one probe queued: none piles up behind a slow request.
                    if !probe_pending.swap(true, Ordering::SeqCst)
                        && ticks.try_send(Command::Probe).is_err()
                    {
                        break;
                    }
                }
            })
            .expect("spawn modbus probe ticker");

        Client {
            commands,
            events,
            epoch,
            worker: Some(worker),
        }
    }

    /// TX/RX frames and state changes, in order. Clones share one stream.
    pub fn events(&self) -> Receiver<Event> {
        self.events.clone()
    }

    fn send<T>(&self, make: impl FnOnce(ReplyTo<T>) -> Command) -> Pending<T> {
        let (tx, rx) = async_channel::bounded(1);
        if self.commands.try_send(make(tx)).is_err() {
            return Pending::ready(Err(stopped()));
        }
        Pending(rx)
    }

    /// Opens a link, closing any current one first. Settings are checked before
    /// the current link is touched.
    pub fn connect(&self, settings: Settings) -> Pending<()> {
        if let Err(e) = validate_settings(&settings) {
            return Pending::ready(Err(e));
        }
        let epoch = self.epoch.fetch_add(1, Ordering::SeqCst) + 1;
        self.send(|reply| Command::Connect {
            settings,
            epoch,
            reply,
        })
    }

    /// Closes the link; requests in flight or queued fail fast.
    pub fn disconnect(&self) -> Pending<()> {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        self.send(|reply| Command::Disconnect { reply })
    }

    pub fn read(&self, request: ReadRequest) -> Pending<ReadResult> {
        if let Err(e) = validate_read(&request) {
            return Pending::ready(Err(e));
        }
        let epoch = self.epoch.load(Ordering::SeqCst);
        self.send(|reply| Command::Read {
            request,
            epoch,
            reply,
        })
    }

    pub fn write(&self, request: WriteRequest) -> Pending<WriteOutcome> {
        if let Err(e) = validate_write(&request) {
            return Pending::ready(Err(e));
        }
        let epoch = self.epoch.load(Ordering::SeqCst);
        self.send(|reply| Command::Write {
            request,
            epoch,
            reply,
        })
    }

    /// The current link state, e.g. for a freshly opened window.
    pub fn state(&self) -> Pending<ConnState> {
        self.send(|reply| Command::State { reply })
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        let _ = self.commands.try_send(Command::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Errors that mean the device or peer is gone (serialport maps `NoDevice`
/// to `NotFound`).
fn gone(e: &io::Error) -> bool {
    use io::ErrorKind::*;
    matches!(
        e.kind(),
        NotFound | NotConnected | BrokenPipe | ConnectionReset | ConnectionAborted | UnexpectedEof
    )
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

struct Conn {
    link: Box<dyn Link>,
    /// `Some` for RTU: the serial line, for drain gaps and broadcast wire time.
    serial: Option<SerialSettings>,
    slave: u8,
    timeout: Duration,
}

struct Worker {
    conn: Option<Conn>,
    state: ConnState,
    /// An open that missed its deadline or was abandoned by a disconnect. It is
    /// joined (and the late link dropped) before the next open, so no stray
    /// handle holds the port when it is reopened.
    pending_open: Option<JoinHandle<io::Result<Box<dyn Link>>>>,
    epoch: Arc<AtomicU64>,
    events: Sender<Event>,
    opener: Opener,
    probe_pending: Arc<AtomicBool>,
    next_txn: u16,
}

/// How a drain before RTU TX ended.
enum Drained {
    Quiet,
    /// The cap was reached without a quiet gap; holds the message.
    Busy(String),
}

impl Worker {
    fn run(&mut self, commands: Receiver<Command>) {
        while let Ok(command) = commands.recv_blocking() {
            match command {
                Command::Connect {
                    settings,
                    epoch,
                    reply,
                } => {
                    let _ = reply.try_send(self.connect(settings, epoch));
                }
                Command::Disconnect { reply } => {
                    let _ = reply.try_send(self.disconnect());
                }
                Command::Read {
                    request,
                    epoch,
                    reply,
                } => {
                    let _ = reply.try_send(self.read(&request, epoch));
                }
                Command::Write {
                    request,
                    epoch,
                    reply,
                } => {
                    let _ = reply.try_send(self.write(&request, epoch));
                }
                Command::State { reply } => {
                    let _ = reply.try_send(Ok(self.state.clone()));
                }
                Command::Probe => self.probe(),
                Command::Shutdown => break,
            }
        }
        self.conn = None;
    }

    fn cancelled(&self, epoch: u64) -> bool {
        self.epoch.load(Ordering::SeqCst) != epoch
    }

    fn emit(&self, dir: Dir, bytes: &[u8]) {
        if !bytes.is_empty() {
            let _ = self.events.try_send(Event::Frame {
                dir,
                bytes: bytes.to_vec(),
                ts_ms: now_ms(),
            });
        }
    }

    fn set_state(&mut self, state: ConnState) {
        if self.state != state {
            self.state = state.clone();
            let _ = self.events.try_send(Event::State(state));
        }
    }

    /// The link failed: drop it, report `Lost` and return the request error.
    fn lost(&mut self, e: io::Error) -> Error {
        self.conn = None;
        self.set_state(ConnState::Lost {
            reason: e.to_string(),
        });
        Error::failed(format!("Connection closed during request: {e}"))
    }

    /// Joins an abandoned open that has finished, dropping (closing) the link
    /// it may have produced, so a late open does not keep the port.
    fn reap_pending_open(&mut self) {
        if self.pending_open.as_ref().is_some_and(|h| h.is_finished()) {
            drop(self.pending_open.take().map(JoinHandle::join));
        }
    }

    fn connect(&mut self, settings: Settings, epoch: u64) -> Result<()> {
        self.set_state(ConnState::Connecting);
        // Drop the old link (the OS close completes here) and wait out any
        // earlier open, so nothing else holds the port when it is reopened.
        // The wait is bounded: a hung driver must not wedge the worker.
        self.conn = None;
        let waited = Instant::now();
        loop {
            self.reap_pending_open();
            if self.pending_open.is_none() {
                break;
            }
            // A cancel leaves the state alone: the newer connect or the
            // disconnect that caused it sets the next one.
            if self.cancelled(epoch) {
                return Err(Error::Cancelled);
            }
            if waited.elapsed() >= LATE_OPEN_GRACE {
                self.set_state(ConnState::Disconnected);
                return Err(Error::failed(
                    "Connection failed: Port is still opening from the previous attempt; unplug and replug the adapter",
                ));
            }
            thread::sleep(Duration::from_millis(5));
        }

        let deadline = Duration::from_millis(settings.timeout_ms.max(CONNECT_DEADLINE_MIN_MS));
        let opener = self.opener.clone();
        let link_settings = settings.link.clone();
        // Do not start an open that a newer connect or a disconnect has
        // already made useless.
        if self.cancelled(epoch) {
            return Err(Error::Cancelled);
        }
        let opening = thread::spawn(move || opener(&link_settings, deadline));
        let started = Instant::now();
        while !opening.is_finished() {
            if self.cancelled(epoch) {
                self.pending_open = Some(opening);
                return Err(Error::Cancelled);
            }
            if started.elapsed() >= deadline {
                self.pending_open = Some(opening);
                self.set_state(ConnState::Disconnected);
                let what = match &settings.link {
                    LinkSettings::Rtu(s) => format!(
                        "Timed out opening {}; if the port stays unavailable, re-plug the adapter",
                        s.port
                    ),
                    LinkSettings::Tcp { host, port } => {
                        format!("Timed out connecting to {host}:{port}")
                    }
                };
                return Err(Error::failed(format!("Connection failed: {what}")));
            }
            thread::sleep(Duration::from_millis(5));
        }

        let opened = opening
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("the open thread panicked")));
        match opened {
            Ok(_) if self.cancelled(epoch) => Err(Error::Cancelled),
            Ok(link) => {
                self.conn = Some(Conn {
                    link,
                    serial: match settings.link {
                        LinkSettings::Rtu(s) => Some(s),
                        LinkSettings::Tcp { .. } => None,
                    },
                    slave: settings.slave_id as u8,
                    timeout: Duration::from_millis(settings.timeout_ms),
                });
                self.set_state(ConnState::Connected { warning: None });
                Ok(())
            }
            Err(e) => {
                self.set_state(ConnState::Disconnected);
                Err(Error::failed(format!("Connection failed: {e}")))
            }
        }
    }

    fn disconnect(&mut self) -> Result<()> {
        self.conn = None;
        // An abandoned open that has finished is joined now; one still running
        // is reaped by the idle probe or waited for before the next open.
        self.reap_pending_open();
        self.set_state(ConnState::Disconnected);
        Ok(())
    }

    fn require_conn(&self, epoch: u64) -> Result<&Conn> {
        if self.cancelled(epoch) {
            return Err(Error::Cancelled);
        }
        self.conn
            .as_ref()
            .ok_or_else(|| Error::failed("Modbus client is not connected."))
    }

    fn read(&mut self, request: &ReadRequest, epoch: u64) -> Result<ReadResult> {
        let conn = self.require_conn(epoch)?;
        if conn.serial.is_some() && conn.slave == 0 {
            return Err(Error::failed(
                "Slave ID 0 is the RTU broadcast address; devices do not reply to reads",
            ));
        }
        match self.transact(&read_pdu(request), Expect::for_read(request), epoch)? {
            Reply::Read(result) => Ok(result),
            Reply::Written => Err(Error::failed("Unexpected write reply to a read")),
        }
    }

    fn write(&mut self, request: &WriteRequest, epoch: u64) -> Result<WriteOutcome> {
        let conn = self.require_conn(epoch)?;
        if conn.serial.is_some() && conn.slave == 0 {
            return self.broadcast(request, epoch);
        }
        self.transact(&write_pdu(request), Expect::for_write(request), epoch)?;
        Ok(WriteOutcome::default())
    }

    /// Reads until the line has been quiet for `max(t3.5, 5 ms)`, logging what
    /// arrived as RX. Once `min(timeout, 500 ms)` or 256 bytes is reached, any
    /// further byte means the line is busy.
    fn drain(&mut self, epoch: u64) -> Result<Drained> {
        let Some(conn) = self.conn.as_mut() else {
            return Ok(Drained::Quiet);
        };
        let serial = conn.serial.as_ref().expect("drain is RTU only");
        let t35 = 3.5 * f64::from(serial.char_bits()) / f64::from(serial.baud_rate);
        let quiet = Duration::from_secs_f64(t35).max(DRAIN_QUIET_MIN);
        let cap = conn.timeout.min(DRAIN_TIME_CAP);

        let started = Instant::now();
        let mut last = started;
        let mut drained = Vec::new();
        let mut buf = [0u8; DRAIN_BYTE_CAP];
        let end = loop {
            if self.epoch.load(Ordering::SeqCst) != epoch {
                break Err(Error::Cancelled);
            }
            let now = Instant::now();
            let quiet_left = quiet.saturating_sub(now - last);
            if quiet_left.is_zero() {
                break Ok(Drained::Quiet);
            }
            let over_cap =
                drained.len() >= DRAIN_BYTE_CAP || (now - started >= cap && !drained.is_empty());
            let room = DRAIN_BYTE_CAP.saturating_sub(drained.len()).max(1);
            match conn.link.read(&mut buf[..room], quiet_left.min(READ_SLICE)) {
                Ok(0) => {}
                Ok(n) => {
                    drained.extend_from_slice(&buf[..n]);
                    last = Instant::now();
                    if over_cap {
                        break Ok(Drained::Busy(format!(
                            "Line busy: {} bytes arrived within {} ms without a {:.1} ms quiet gap; nothing was sent",
                            drained.len(),
                            (last - started).as_millis(),
                            quiet.as_secs_f64() * 1000.0
                        )));
                    }
                }
                Err(e) => {
                    self.emit(Dir::Rx, &drained);
                    return Err(self.lost(e));
                }
            }
        };
        self.emit(Dir::Rx, &drained);
        end
    }

    /// Writes all of `frame`; returns how much was taken and the first error.
    fn send_frame(&mut self, frame: &[u8], bound: Duration) -> (usize, Option<io::Error>) {
        let conn = self.conn.as_mut().expect("connected");
        let started = Instant::now();
        let mut written = 0;
        let mut error = None;
        while written < frame.len() {
            let left = bound.saturating_sub(started.elapsed());
            if left.is_zero() {
                error = Some(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "the port did not confirm transmission within {} ms",
                        bound.as_millis()
                    ),
                ));
                break;
            }
            match conn.link.write(&frame[written..], left) {
                Ok(0) => {}
                Ok(n) => written += n,
                Err(e) => {
                    error = Some(e);
                    break;
                }
            }
        }
        if error.is_none() {
            error = conn.link.flush().err();
        }
        if error.is_none() && started.elapsed() > bound {
            error = Some(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "the port did not confirm transmission within {} ms",
                    bound.as_millis()
                ),
            ));
        }
        self.emit(Dir::Tx, &frame[..written]);
        (written, error)
    }

    /// One request and its reply. Never retried.
    fn transact(&mut self, pdu: &[u8], expect: Expect, epoch: u64) -> Result<Reply> {
        let conn = self.conn.as_ref().expect("connected");
        let rtu = conn.serial.is_some();
        let timeout = conn.timeout;
        let idle_gap = Duration::from_millis(match &conn.serial {
            Some(s) => frame_rtu::idle_gap_ms(s.baud_rate),
            None => frame_rtu::idle_gap_ms(0),
        });
        let fc = pdu[0];
        let txn = self.next_txn;
        let frame = if rtu {
            frame_rtu::encode(conn.slave, pdu)
        } else {
            self.next_txn = self.next_txn.wrapping_add(1);
            frame_tcp::encode(txn, conn.slave, pdu)
        };

        // RTU: leftovers on the line are logged and cleared so they cannot be
        // parsed as this reply. TCP relies on the transaction id instead.
        if rtu && let Drained::Busy(msg) = self.drain(epoch)? {
            return Err(Error::failed(msg));
        }
        if self.cancelled(epoch) {
            return Err(Error::Cancelled);
        }
        if let (_, Some(e)) = self.send_frame(&frame, timeout) {
            // Only a device that is gone drops the link, as the idle probe does.
            let conn = self.conn.as_mut().expect("connected");
            if gone(&e) || conn.link.bytes_available().is_err() {
                self.lost(io::Error::new(e.kind(), e.to_string()));
            }
            return Err(Error::failed(format!("Failed to write request: {e}")));
        }

        let parse = |buf: &[u8], final_: bool| {
            if rtu {
                frame_rtu::parse_reply(buf, &frame, expect, final_)
            } else {
                frame_tcp::parse_reply(buf, txn, fc, expect)
            }
        };
        let started = Instant::now();
        let deadline = started + timeout;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 512];
        let mut last_rx: Option<Instant> = None;
        loop {
            if self.cancelled(epoch) {
                return Err(Error::Cancelled);
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let mut slice = READ_SLICE.min(deadline - now);
            if let Some(at) = last_rx {
                // The line went quiet: what we have is all there will be.
                if now >= at + idle_gap {
                    last_rx = None;
                    match parse(&buf, true) {
                        Parsed::Done(reply) => return Ok(reply),
                        Parsed::Failed(e) => return Err(e),
                        Parsed::Incomplete => continue,
                    }
                }
                slice = slice.min(at + idle_gap - now);
            }
            let conn = self.conn.as_mut().expect("connected");
            match conn.link.read(&mut chunk, slice) {
                Ok(0) => {}
                Ok(n) => {
                    self.emit(Dir::Rx, &chunk[..n]);
                    buf.extend_from_slice(&chunk[..n]);
                    last_rx = Some(Instant::now());
                    match parse(&buf, false) {
                        Parsed::Done(reply) => return Ok(reply),
                        Parsed::Failed(e) => return Err(e),
                        Parsed::Incomplete => {}
                    }
                }
                Err(e) => return Err(self.lost(e)),
            }
        }

        if rtu && !matches!(fc, 0x05 | 0x06) && frame_rtu::only_echo(&buf, &frame) {
            // An adapter echo and a device that answers with an exact copy
            // look the same on one line.
            return Err(Error::failed(format!(
                "Only a copy of the function code 0x{fc:X} request came back (adapter echo, or a device that replies with an exact copy). {}",
                if matches!(expect, Expect::WriteAck | Expect::CustomWrite) {
                    "The write may have been applied."
                } else {
                    "No register data was returned."
                }
            )));
        }
        if !buf.is_empty()
            && let Parsed::Failed(e) = parse(&buf, true)
        {
            return Err(e);
        }
        let partial = if buf.is_empty() {
            String::new()
        } else {
            format!(" (partial: {})", frame_rtu::hex(&buf))
        };
        Err(Error::failed(format!(
            "Timed out after {}ms waiting for function code 0x{fc:X} reply{partial}",
            timeout.as_millis()
        )))
    }

    /// RTU slave 0: every device applies the write and none replies. The send
    /// is bounded by the frame's wire time plus a margin, not by the response
    /// timeout. A failure after the frame was handed to the port may still
    /// have reached the devices, so it is returned as `uncertain`.
    fn broadcast(&mut self, request: &WriteRequest, epoch: u64) -> Result<WriteOutcome> {
        let serial = self
            .conn
            .as_ref()
            .and_then(|c| c.serial.clone())
            .expect("broadcast is RTU only");
        let frame = frame_rtu::encode(0, &write_pdu(request));
        if let Drained::Busy(msg) = self.drain(epoch)? {
            return Err(Error::failed(msg));
        }
        if self.cancelled(epoch) {
            return Err(Error::Cancelled);
        }

        let wire_ms = (frame.len() as u64 * u64::from(serial.char_bits()) * 1000)
            .div_ceil(u64::from(serial.baud_rate));
        let bound = Duration::from_millis(wire_ms + BROADCAST_SEND_MARGIN_MS);
        let (written, error) = self.send_frame(&frame, bound);
        let uncertain = match error {
            Some(e) if written == 0 => {
                return Err(Error::failed(format!("Failed to write request: {e}")));
            }
            Some(e) => Some(format!(
                "{e} ({} bytes, {wire_ms} ms on the wire at {} baud)",
                frame.len(),
                serial.baud_rate
            )),
            None => None,
        };

        // Turnaround: keep the bus quiet. A connect or disconnect may cut it
        // short; the outcome is already known.
        let started = Instant::now();
        while started.elapsed() < BROADCAST_TURNAROUND && !self.cancelled(epoch) {
            thread::sleep(
                BROADCAST_TURNAROUND
                    .saturating_sub(started.elapsed())
                    .min(READ_SLICE),
            );
        }
        Ok(WriteOutcome {
            broadcast: true,
            uncertain,
        })
    }

    /// Idle check: a link error means `Lost`; unsolicited bytes are logged.
    fn probe(&mut self) {
        self.probe_pending.store(false, Ordering::SeqCst);
        self.reap_pending_open();
        let Some(conn) = self.conn.as_mut() else {
            return;
        };
        match conn.link.bytes_available() {
            Err(e) => {
                self.lost(e);
            }
            Ok(0) => {}
            Ok(_) if conn.serial.is_some() => {
                // Same capped drain as before a TX; over the cap only the RX is logged.
                let epoch = self.epoch.load(Ordering::SeqCst);
                let _ = self.drain(epoch);
            }
            Ok(_) => {
                let mut buf = [0u8; 512];
                match conn.link.read(&mut buf, Duration::from_millis(1)) {
                    Ok(n) => self.emit(Dir::Rx, &buf[..n]),
                    Err(e) => {
                        self.lost(e);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::mock::MockLink;
    use crate::request::{Parity, WriteValues};
    use std::sync::atomic::AtomicUsize;

    fn rtu(slave_id: u32, timeout_ms: u64) -> Settings {
        Settings {
            link: LinkSettings::Rtu(SerialSettings {
                port: "MOCK".into(),
                baud_rate: 115200,
                data_bits: 8,
                parity: Parity::None,
                stop_bits: 1,
            }),
            slave_id,
            timeout_ms,
        }
    }

    fn mock_client(link: &MockLink, settings: Settings) -> Client {
        let link = link.clone();
        let client = Client::with_opener(Arc::new(move |_, _| {
            Ok(Box::new(link.clone()) as Box<dyn Link>)
        }));
        client.connect(settings).wait_blocking().unwrap();
        client
    }

    fn read03(address: u32, count: u32) -> ReadRequest {
        ReadRequest {
            function_code: 3,
            address,
            count,
        }
    }

    fn write06(address: u32, value: i64) -> WriteRequest {
        WriteRequest {
            function_code: 6,
            address,
            values: WriteValues::Word(value),
        }
    }

    /// Answers every FC03 request from slave 1 with registers 0, 1, 2, ...
    fn fc03_responder(link: &MockLink) {
        link.state().responder = Some(Box::new(|req: &[u8]| {
            let n = u16::from_be_bytes([req[4], req[5]]);
            let mut pdu = vec![0x03, (n * 2) as u8];
            for i in 0..n {
                pdu.extend_from_slice(&i.to_be_bytes());
            }
            frame_rtu::encode(req[0], &pdu)
        }));
    }

    fn frames(events: &Receiver<Event>) -> Vec<(Dir, Vec<u8>, u64)> {
        let mut out = Vec::new();
        while let Ok(e) = events.try_recv() {
            if let Event::Frame { dir, bytes, ts_ms } = e {
                out.push((dir, bytes, ts_ms));
            }
        }
        out
    }

    #[test]
    fn late_frame_is_logged_and_cleared_before_tx() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(1, 1000));
        let events = client.events();
        fc03_responder(&link);
        // A late reply to an earlier request, shaped exactly like this one's.
        let stale = frame_rtu::encode(1, &[0x03, 0x04, 0xDE, 0xAD, 0xBE, 0xEF]);
        link.state().rx.extend(stale.iter().copied());

        let result = client.read(read03(0, 2)).wait_blocking().unwrap();
        assert_eq!(result, ReadResult::Registers(vec![0, 1]));
        let log = frames(&events);
        assert_eq!(log[0].0, Dir::Rx, "stale bytes logged first: {log:?}");
        assert_eq!(log[0].1, stale);
        assert_eq!(log[1].0, Dir::Tx);
        assert_eq!(log[2].0, Dir::Rx);
    }

    #[test]
    fn frames_carry_millisecond_timestamps() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(1, 1000));
        let events = client.events();
        fc03_responder(&link);
        let before = now_ms();
        client.read(read03(0xF040, 8)).wait_blocking().unwrap();
        let after = now_ms();
        let log = frames(&events);
        assert_eq!(
            log.iter().map(|f| f.0).collect::<Vec<_>>(),
            vec![Dir::Tx, Dir::Rx]
        );
        assert_eq!(frame_rtu::hex(&log[0].1), "01 03 F0 40 00 08 76 D8");
        assert!(log.iter().all(|f| (before..=after).contains(&f.2)));
    }

    #[test]
    fn exception_reply_and_no_retry_on_timeout() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(1, 100));
        link.state().responder = Some(Box::new(|_| vec![0x01, 0x83, 0x02, 0xC0, 0xF1]));
        assert_eq!(
            client.read(read03(0x9000, 1)).wait_blocking(),
            Err(Error::Exception {
                function_code: 3,
                code: 2
            })
        );
        link.state().responder = None;
        link.state().written.clear();
        let err = client.read(read03(0, 1)).wait_blocking().unwrap_err();
        assert_eq!(
            err.to_string(),
            "Timed out after 100ms waiting for function code 0x3 reply"
        );
        assert_eq!(link.state().written.len(), 8, "sent exactly once");
    }

    #[test]
    fn invalid_requests_send_nothing() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(1, 1000));
        let events = client.events();
        let bad_reads = [
            read03(0, 126),
            read03(0xffff, 2),
            ReadRequest {
                function_code: 0x10,
                address: 0,
                count: 1,
            },
        ];
        for r in bad_reads {
            assert!(matches!(
                client.read(r).wait_blocking(),
                Err(Error::Invalid(_))
            ));
        }
        for w in [
            write06(0, 0x10000),
            write06(0x10000, 1),
            WriteRequest {
                function_code: 3,
                address: 0,
                values: WriteValues::Words(vec![1]),
            },
        ] {
            assert!(matches!(
                client.write(w).wait_blocking(),
                Err(Error::Invalid(_))
            ));
        }
        assert!(link.state().written.is_empty());
        assert!(frames(&events).is_empty());
    }

    #[test]
    fn rtu_slave_zero_read_is_refused_before_tx() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(0, 1000));
        let err = client.read(read03(0, 1)).wait_blocking().unwrap_err();
        assert_eq!(
            err.to_string(),
            "Slave ID 0 is the RTU broadcast address; devices do not reply to reads"
        );
        assert!(link.state().written.is_empty());
    }

    #[test]
    fn broadcast_is_sent_without_waiting_for_a_reply() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(0, 5000));
        let started = Instant::now();
        let outcome = client
            .write(write06(0x9000, 0x1234))
            .wait_blocking()
            .unwrap();
        assert_eq!(
            outcome,
            WriteOutcome {
                broadcast: true,
                uncertain: None
            }
        );
        assert_eq!(
            frame_rtu::hex(&link.state().written),
            "00 06 90 00 12 34 A8 6C"
        );
        let took = started.elapsed();
        assert!(took >= BROADCAST_TURNAROUND, "{took:?}");
        assert!(
            took < Duration::from_millis(1000),
            "no reply awaited: {took:?}"
        );
    }

    #[test]
    fn broadcast_flush_failure_is_uncertain() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(0, 1000));
        link.state().fail_flush = true;
        let outcome = client.write(write06(0x9000, 1)).wait_blocking().unwrap();
        assert!(outcome.broadcast);
        let reason = outcome.uncertain.expect("uncertain");
        assert_eq!(
            reason,
            "flush failed (8 bytes, 1 ms on the wire at 115200 baud)"
        );
    }

    #[test]
    fn broadcast_partial_write_is_uncertain() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(0, 1000));
        let events = client.events();
        link.state().write_limit = Some(3);
        let outcome = client.write(write06(0x9000, 1)).wait_blocking().unwrap();
        assert!(outcome.broadcast);
        assert!(outcome.uncertain.unwrap().starts_with("write failed"));
        assert_eq!(link.state().written.len(), 3);
        let tx: Vec<_> = frames(&events)
            .into_iter()
            .filter(|f| f.0 == Dir::Tx)
            .collect();
        assert_eq!(tx.len(), 1);
        assert_eq!(tx[0].1.len(), 3, "the log shows what was handed over");
    }

    #[test]
    fn broadcast_failing_before_handoff_is_an_error() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(0, 1000));
        link.state().write_limit = Some(0);
        let err = client
            .write(write06(0x9000, 1))
            .wait_blocking()
            .unwrap_err();
        assert_eq!(err.to_string(), "Failed to write request: write failed");
    }

    #[test]
    fn disconnect_cancels_a_read_in_flight_within_100ms() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(1, 10_000));
        let pending = client.read(read03(0, 1));
        thread::sleep(Duration::from_millis(150));
        let started = Instant::now();
        let disconnected = client.disconnect();
        assert_eq!(pending.wait_blocking(), Err(Error::Cancelled));
        assert!(
            started.elapsed() <= Duration::from_millis(200),
            "{:?}",
            started.elapsed()
        );
        disconnected.wait_blocking().unwrap();
        assert_eq!(
            client.state().wait_blocking().unwrap(),
            ConnState::Disconnected
        );
    }

    #[test]
    fn queued_requests_are_cancelled_without_touching_the_wire() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(1, 10_000));
        let first = client.read(read03(0, 1));
        let second = client.read(read03(1, 1));
        let third = client.write(write06(2, 3));
        thread::sleep(Duration::from_millis(50));
        let started = Instant::now();
        // A reconnect also cancels everything queued before it.
        let reconnect = client.connect(rtu(1, 10_000));
        assert_eq!(first.wait_blocking(), Err(Error::Cancelled));
        assert_eq!(second.wait_blocking(), Err(Error::Cancelled));
        assert_eq!(third.wait_blocking(), Err(Error::Cancelled));
        assert!(started.elapsed() <= Duration::from_millis(200));
        reconnect.wait_blocking().unwrap();
        assert_eq!(
            link.state().written.len(),
            8,
            "only the first request was sent"
        );
        // A request queued after the reconnect is not cancelled by it.
        fc03_responder(&link);
        assert!(client.read(read03(0, 1)).wait_blocking().is_ok());
    }

    #[test]
    fn continuous_byte_stream_fails_line_busy_without_tx() {
        for (timeout_ms, byte_cap) in [(1000, true), (20, false)] {
            let link = MockLink::default();
            let client = mock_client(&link, rtu(1, timeout_ms));
            let events = client.events();
            link.state().stream = true;
            let started = Instant::now();
            let err = client.read(read03(0, 1)).wait_blocking().unwrap_err();
            let took = started.elapsed();
            assert!(err.to_string().starts_with("Line busy: "), "{err}");
            assert!(link.state().written.is_empty(), "nothing sent");
            let log = frames(&events);
            assert!(log.iter().all(|f| f.0 == Dir::Rx));
            let rx: usize = log.iter().map(|f| f.1.len()).sum();
            assert!(rx > 0 && rx <= DRAIN_BYTE_CAP + 1, "{rx}");
            if byte_cap {
                // 256 bytes, then the one more byte that proves the line busy.
                assert_eq!(rx, DRAIN_BYTE_CAP + 1);
            } else {
                assert!(rx < DRAIN_BYTE_CAP, "time cap hit first: {rx}");
            }
            let cap = Duration::from_millis(timeout_ms).min(DRAIN_TIME_CAP);
            assert!(took <= cap + Duration::from_millis(200), "{took:?}");
        }
    }

    #[test]
    fn idle_probe_reports_lost_but_disconnect_does_not() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(1, 1000));
        let events = client.events();
        while events.try_recv().is_ok() {}
        client.disconnect().wait_blocking().unwrap();
        thread::sleep(PROBE_INTERVAL * 2);
        let mut states = Vec::new();
        while let Ok(e) = events.try_recv() {
            if let Event::State(s) = e {
                states.push(s);
            }
        }
        assert_eq!(states, vec![ConnState::Disconnected]);

        client.connect(rtu(1, 1000)).wait_blocking().unwrap();
        let started = Instant::now();
        link.state().dead = true;
        loop {
            match events.recv_blocking().unwrap() {
                Event::State(ConnState::Lost { reason }) => {
                    assert_eq!(reason, "device removed");
                    break;
                }
                Event::State(ConnState::Connecting | ConnState::Connected { .. })
                | Event::Frame { .. } => {}
                other => panic!("{other:?}"),
            }
        }
        assert!(
            started.elapsed() <= PROBE_INTERVAL * 4,
            "{:?}",
            started.elapsed()
        );
        assert_eq!(
            client
                .read(read03(0, 1))
                .wait_blocking()
                .unwrap_err()
                .to_string(),
            "Modbus client is not connected."
        );
    }

    #[test]
    fn unsolicited_bytes_are_logged_while_idle() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(1, 1000));
        let events = client.events();
        link.state().rx.extend([0x01, 0x02, 0x03]);
        thread::sleep(PROBE_INTERVAL * 2);
        let log = frames(&events);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].1, vec![1, 2, 3]);
        assert_eq!(
            client.state().wait_blocking().unwrap(),
            ConnState::Connected { warning: None }
        );
    }

    /// An opener that counts concurrent opens, so a stray open thread shows up.
    fn slow_opener(
        link: &MockLink,
        delay: Duration,
        active: Arc<AtomicUsize>,
        overlap: Arc<AtomicBool>,
    ) -> Opener {
        let link = link.clone();
        Arc::new(move |_, _| {
            if active.fetch_add(1, Ordering::SeqCst) > 0 {
                overlap.store(true, Ordering::SeqCst);
            }
            thread::sleep(delay);
            active.fetch_sub(1, Ordering::SeqCst);
            Ok(Box::new(link.clone()) as Box<dyn Link>)
        })
    }

    #[test]
    fn open_past_its_deadline_is_reaped_when_it_finishes() {
        let link = MockLink::default();
        let active = Arc::new(AtomicUsize::new(0));
        let overlap = Arc::new(AtomicBool::new(false));
        let client = Client::with_opener(slow_opener(
            &link,
            Duration::from_millis(3600),
            active.clone(),
            overlap.clone(),
        ));
        let started = Instant::now();
        let err = client.connect(rtu(1, 100)).wait_blocking().unwrap_err();
        assert_eq!(
            err.to_string(),
            "Connection failed: Timed out opening MOCK; if the port stays unavailable, re-plug the adapter"
        );
        let took = started.elapsed();
        assert!(
            took >= Duration::from_millis(3000) && took < Duration::from_millis(3600),
            "{took:?}"
        );
        // The open succeeds late; the idle probe joins it and drops the link,
        // so it does not keep the port. Held now: this test and the opener.
        let reaped = Instant::now();
        while Arc::strong_count(&link.0) != 2 {
            assert!(
                reaped.elapsed() < Duration::from_secs(3),
                "late link not dropped"
            );
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            client.state().wait_blocking().unwrap(),
            ConnState::Disconnected
        );
    }

    #[test]
    fn hung_open_fails_the_next_connect_after_a_grace_period() {
        let link = MockLink::default();
        let release = Arc::new(AtomicBool::new(false));
        let opens = Arc::new(AtomicUsize::new(0));
        let opener: Opener = {
            let (link, release, opens) = (link.clone(), release.clone(), opens.clone());
            Arc::new(move |_, _| {
                opens.fetch_add(1, Ordering::SeqCst);
                while !release.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(Box::new(link.clone()) as Box<dyn Link>)
            })
        };
        let client = Client::with_opener(opener);
        assert!(client.connect(rtu(1, 100)).wait_blocking().is_err());

        let started = Instant::now();
        let err = client.connect(rtu(1, 100)).wait_blocking().unwrap_err();
        let took = started.elapsed();
        assert_eq!(
            err.to_string(),
            "Connection failed: Port is still opening from the previous attempt; unplug and replug the adapter"
        );
        assert!(
            took >= LATE_OPEN_GRACE && took < LATE_OPEN_GRACE * 2,
            "{took:?}"
        );
        assert_eq!(
            opens.load(Ordering::SeqCst),
            1,
            "no second open while one hangs"
        );

        let started = Instant::now();
        client.disconnect().wait_blocking().unwrap();
        assert_eq!(
            client.state().wait_blocking().unwrap(),
            ConnState::Disconnected
        );
        drop(client);
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "{:?}",
            started.elapsed()
        );
        release.store(true, Ordering::SeqCst);
    }

    #[test]
    fn a_superseded_connect_does_not_report_disconnected() {
        let link = MockLink::default();
        let active = Arc::new(AtomicUsize::new(0));
        let overlap = Arc::new(AtomicBool::new(false));
        let client = Client::with_opener(slow_opener(
            &link,
            Duration::from_millis(300),
            active,
            overlap.clone(),
        ));
        let events = client.events();
        let first = client.connect(rtu(1, 1000));
        thread::sleep(Duration::from_millis(50));
        let second = client.connect(rtu(1, 1000));
        assert_eq!(first.wait_blocking(), Err(Error::Cancelled));
        second.wait_blocking().unwrap();
        assert!(!overlap.load(Ordering::SeqCst), "two opens overlapped");
        let mut states = Vec::new();
        while let Ok(e) = events.try_recv() {
            if let Event::State(s) = e {
                states.push(s);
            }
        }
        assert_eq!(
            states,
            vec![
                ConnState::Connecting,
                ConnState::Connected { warning: None }
            ]
        );
    }

    #[test]
    fn failed_write_keeps_the_link_unless_the_device_is_gone() {
        let link = MockLink::default();
        let client = mock_client(&link, rtu(1, 1000));
        link.state().write_limit = Some(0);
        let err = client.write(write06(1, 1)).wait_blocking().unwrap_err();
        assert_eq!(err.to_string(), "Failed to write request: write failed");
        assert_eq!(
            client.state().wait_blocking().unwrap(),
            ConnState::Connected { warning: None }
        );

        link.state().write_gone = true;
        let err = client.write(write06(1, 1)).wait_blocking().unwrap_err();
        assert_eq!(err.to_string(), "Failed to write request: device removed");
        assert_eq!(
            client.state().wait_blocking().unwrap(),
            ConnState::Lost {
                reason: "device removed".into()
            }
        );
    }

    #[test]
    fn a_full_stale_frame_followed_by_silence_is_not_line_busy() {
        for stale in [DRAIN_BYTE_CAP - 1, DRAIN_BYTE_CAP] {
            let link = MockLink::default();
            let client = mock_client(&link, rtu(1, 1000));
            let events = client.events();
            fc03_responder(&link);
            link.state().rx.extend(std::iter::repeat_n(0xAA, stale));
            assert!(client.read(read03(0, 1)).wait_blocking().is_ok(), "{stale}");
            let log = frames(&events);
            assert_eq!(log[0].0, Dir::Rx);
            assert_eq!(log[0].1.len(), stale);
        }
    }

    #[test]
    fn disconnect_while_connecting_stops_waiting_and_the_next_open_joins() {
        let link = MockLink::default();
        let active = Arc::new(AtomicUsize::new(0));
        let overlap = Arc::new(AtomicBool::new(false));
        let client = Client::with_opener(slow_opener(
            &link,
            Duration::from_millis(400),
            active.clone(),
            overlap.clone(),
        ));
        let connecting = client.connect(rtu(1, 1000));
        let spinning = Instant::now();
        while active.load(Ordering::SeqCst) != 1 {
            assert!(
                spinning.elapsed() < Duration::from_secs(5),
                "the open never started"
            );
            thread::sleep(Duration::from_millis(1));
        }
        let started = Instant::now();
        client.disconnect().wait_blocking().unwrap();
        assert_eq!(connecting.wait_blocking(), Err(Error::Cancelled));
        // Under the 400 ms open: the disconnect did not wait for it.
        assert!(
            started.elapsed() <= Duration::from_millis(300),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(
            active.load(Ordering::SeqCst),
            1,
            "the open is still running"
        );

        client.connect(rtu(1, 1000)).wait_blocking().unwrap();
        assert!(!overlap.load(Ordering::SeqCst), "two opens overlapped");
        assert_eq!(
            client.state().wait_blocking().unwrap(),
            ConnState::Connected { warning: None }
        );
    }
}
