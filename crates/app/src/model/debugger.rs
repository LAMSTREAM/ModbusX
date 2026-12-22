//! The debugger's state machine: connection, request, register grid and log.
//!
//! A port of the Electron build's `components/ModbusDebugger.tsx` (cited as
//! `dbg.tsx:N`) and the model parts of `RegisterBlock.tsx`, `CommandBar.tsx`
//! and `LogPane.tsx`. No threads and no gpui: the UI calls a method, sends the
//! returned [`Effect`] to the `modbus_core::Client`, and hands the answer back
//! through the matching `on_*` method. At most one request is in flight.
//!
//! Form fields change through [`Debugger::update`], which then applies what
//! the TS did in effects: resize the grid to the range, clear it when the
//! slave or address table changes, and drop a stale broadcast confirmation.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use modbus_core::{
    ConnState, Dir, LinkSettings, ReadRequest, ReadResult, SerialSettings, Settings, WriteOutcome,
    WriteRequest, WriteValues,
};

use super::config::{
    COIL_CODES, Config, ConnectionSettings, MAX_LOG_ENTRIES, MAX_TIMER_MS, MIN_AUTO_READ_INTERVAL,
    Mode, Parity, Theme, WRITE_CODES,
};
use super::format::{
    AddressFormat, DataFormat, buf2hex, clock_time, format_address, format_value, parse_count,
    parse_fc, parse_value, read_range_error, to_wire_address, write_range_error,
};

const RTU_BROADCAST_READ: &str =
    "Slave ID 0 is the RTU broadcast address; devices do not reply to reads";
const CONFIRM_BROADCAST: &str =
    "Confirm the broadcast first: slave ID 0 reaches every device on the bus";

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

// --- Log -------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Sys,
    Tx,
    Rx,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    /// Shown in the destructive tone.
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub id: u64,
    /// `HH:MM:SS.mmm`.
    pub time: String,
    pub kind: LogKind,
    pub level: LogLevel,
    pub msg: String,
    pub detail: Option<String>,
}

/// The newest [`MAX_LOG_ENTRIES`] rows (`dbg.tsx:300`).
#[derive(Debug, Default)]
pub struct Log {
    entries: VecDeque<LogEntry>,
    next_id: u64,
}

impl Log {
    fn push(
        &mut self,
        kind: LogKind,
        level: LogLevel,
        msg: String,
        detail: Option<String>,
        at: u64,
    ) {
        if self.entries.len() >= MAX_LOG_ENTRIES {
            self.entries.pop_front();
        }
        self.next_id += 1;
        self.entries.push_back(LogEntry {
            id: self.next_id,
            time: clock_time(at),
            kind,
            level,
            msg,
            detail,
        });
    }

    pub fn entries(&self) -> &VecDeque<LogEntry> {
        &self.entries
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

// --- Grid ------------------------------------------------------------------

/// The read that produced the values on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source {
    pub fc: i64,
    pub at_ms: u64,
}

/// The register grid (`MonitorData`, `dbg.tsx:48`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    /// Wire address of `values[0]`.
    pub start: u32,
    /// `None` = never read (or invalidated), shown as `--`.
    pub values: Vec<Option<u16>>,
    /// Wire addresses with a pending edit.
    pub edited: BTreeSet<u32>,
    pub source: Option<Source>,
}

impl Grid {
    fn value_at(&self, addr: u32) -> Option<u16> {
        addr.checked_sub(self.start)
            .and_then(|i| self.values.get(i as usize).copied().flatten())
    }
}

/// Which address table a code reads or writes (`dbg.tsx:62-68`). Values from
/// one table mean nothing in another; every custom code is its own table.
pub fn address_table(fc: Option<i64>) -> String {
    match fc {
        Some(1 | 5 | 15) => "coils".into(),
        Some(2) => "discrete-inputs".into(),
        Some(3 | 6 | 16) => "holding-registers".into(),
        Some(4) => "input-registers".into(),
        Some(n) => format!("fc-{n}"),
        None => "fc-NaN".into(),
    }
}

/// What Ctrl+C copies from `values[low..=high]` (`dbg.tsx:482-511`): one
/// tab-separated item per cell, or per pair in the 32-bit formats. Unread
/// cells and pairs missing their second register are skipped and counted.
/// Returns `(text, copied, skipped)`.
pub fn copy_tsv(
    values: &[Option<u16>],
    a: usize,
    b: usize,
    format: DataFormat,
) -> (String, usize, usize) {
    let (low, high) = (a.min(b), a.max(b));
    let mut rows = Vec::new();
    let mut skipped = 0;
    for i in low..=high {
        if format.is_32bit() && i % 2 != 0 {
            continue;
        }
        let val = values.get(i).copied().flatten();
        let next = values.get(i + 1).copied().flatten();
        if val.is_none() || (format.is_32bit() && next.is_none()) {
            skipped += 1;
            continue;
        }
        rows.push(format_value(val, next, format));
    }
    (rows.join("\t"), rows.len(), skipped)
}

// --- Requests ----------------------------------------------------------------

/// What the UI must send to the client. Answer with the matching `on_*`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Answer with [`Debugger::on_connect_result`].
    Connect(Settings),
    /// Answer with [`Debugger::on_disconnect_result`].
    Disconnect,
    /// Answer with [`Debugger::on_read_result`].
    Read(ReadRequest),
    /// Answer with [`Debugger::on_write_result`].
    Write(WriteRequest),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Read,
    Write,
}

/// What an Exec press means, captured when it is queued behind a poll
/// (`dbg.tsx:92`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct ExecIntent {
    write: bool,
    fc: Option<i64>,
    address: Option<i64>,
    count: Option<i64>,
    edits: String,
}

/// Why a queued Exec no longer means what it meant (`dbg.tsx:102`).
fn intent_change(was: &ExecIntent, now: &ExecIntent) -> Option<String> {
    let dir = |w: bool| if w { "Write" } else { "Read" };
    if was.write != now.write {
        return Some(format!(
            "direction changed from {} to {}",
            dir(was.write),
            dir(now.write)
        ));
    }
    if was.fc != now.fc {
        return Some("function code changed".into());
    }
    if was.address != now.address {
        return Some("address changed".into());
    }
    if was.count != now.count {
        return Some("count changed".into());
    }
    if was.edits != now.edits {
        return Some("edited cells changed".into());
    }
    None
}

#[derive(Debug)]
struct ReadJob {
    silent: bool,
    epoch: u64,
    fc: i64,
    address: u32,
    count: u32,
    /// Grid revision when sent: a late reply never replaces newer edits or range.
    grid_rev: u64,
}

#[derive(Debug)]
struct WriteJob {
    epoch: u64,
    fc: i64,
    start: u32,
    count: u32,
    /// Contiguous runs of edited addresses with the words to send.
    runs: Vec<Vec<(u32, u16)>>,
    labels: Vec<String>,
    next: usize,
    edited_total: usize,
    written: HashMap<u32, u16>,
    broadcast_sent: bool,
}

impl WriteJob {
    fn request(&self, run: usize) -> WriteRequest {
        let words = &self.runs[run];
        let coil = COIL_CODES.contains(&self.fc);
        let values = match self.fc {
            5 => WriteValues::Bool(words[0].1 != 0),
            6 => WriteValues::Word(i64::from(words[0].1)),
            _ if coil => WriteValues::Bools(words.iter().map(|(_, w)| *w != 0).collect()),
            _ => WriteValues::Words(words.iter().map(|(_, w)| i64::from(*w)).collect()),
        };
        WriteRequest {
            function_code: self.fc as u32,
            address: words[0].0,
            values,
        }
    }
}

#[derive(Debug)]
enum Busy {
    Connect,
    Read(ReadJob),
    Write(WriteJob),
    /// The read after a standard write.
    ReadBack {
        epoch: u64,
        start: u32,
        count: u32,
    },
}

/// The fields the connection and request rows edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub settings: ConnectionSettings,
    pub standard_fc: String,
    pub custom_fc_value: String,
    pub custom_fc_mode: bool,
    /// Custom codes only. Session-only: never saved, starts as Read.
    pub custom_direction: Direction,
    pub address: String,
    pub count_param: String,
    pub data_format: DataFormat,
}

pub struct Debugger {
    form: Form,
    addr_format: AddressFormat,
    addr_base: i64,
    auto_read_interval: u64,
    /// TX/RX frames are logged only while this is on; saved.
    pub show_raw_log: bool,
    /// Carried for the config file; the UI applies it.
    pub theme: Theme,

    link: ConnState,
    /// The device the grid belongs to: the link named when a connection was
    /// last made (`dbg.tsx:337-356`). `None` until the first connect.
    link_device: Option<String>,
    disconnecting: bool,
    /// Bumped on every disconnect; a reply from before it is discarded.
    epoch: u64,
    busy: Option<Busy>,
    exec_queued: Option<ExecIntent>,
    pub conn_error: Option<String>,
    pub operation_error: Option<String>,
    auto_read: bool,
    broadcast_confirmed: bool,

    grid: Option<Grid>,
    grid_rev: u64,
    selection: Option<(usize, usize)>,
    selecting: bool,
    log: Log,

    last_range: Option<(Option<i64>, Option<i64>)>,
    last_table_key: String,
    last_broadcast_key: String,
}

impl Debugger {
    pub fn new(config: &Config) -> Self {
        let mut d = Debugger {
            form: Form {
                settings: config.settings.clone(),
                standard_fc: config.standard_fc.clone(),
                custom_fc_value: config.custom_fc_value.clone(),
                custom_fc_mode: config.custom_fc_mode,
                custom_direction: Direction::Read,
                address: config.address.clone(),
                count_param: config.count_param.clone(),
                data_format: config.data_format,
            },
            addr_format: config.addr_format,
            addr_base: config.addr_base,
            auto_read_interval: config.auto_read_interval,
            show_raw_log: config.show_raw_log,
            theme: config.theme,
            link: ConnState::Disconnected,
            link_device: None,
            disconnecting: false,
            epoch: 0,
            busy: None,
            exec_queued: None,
            conn_error: None,
            operation_error: None,
            auto_read: false,
            broadcast_confirmed: false,
            grid: None,
            grid_rev: 0,
            selection: None,
            selecting: false,
            log: Log::default(),
            last_range: None,
            last_table_key: String::new(),
            last_broadcast_key: String::new(),
        };
        d.last_table_key = d.table_key();
        d.last_broadcast_key = d.broadcast_key();
        d.sync();
        d
    }

    /// Everything that is saved.
    pub fn config(&self) -> Config {
        let f = &self.form;
        Config {
            settings: f.settings.clone(),
            standard_fc: f.standard_fc.clone(),
            custom_fc_value: f.custom_fc_value.clone(),
            address: f.address.clone(),
            addr_format: self.addr_format,
            addr_base: self.addr_base,
            count_param: f.count_param.clone(),
            data_format: f.data_format,
            custom_fc_mode: f.custom_fc_mode,
            auto_read_interval: self.auto_read_interval,
            show_raw_log: self.show_raw_log,
            theme: self.theme,
        }
    }

    // --- Reading the state --------------------------------------------------

    pub fn form(&self) -> &Form {
        &self.form
    }
    pub fn grid(&self) -> Option<&Grid> {
        self.grid.as_ref()
    }
    pub fn log(&self) -> &Log {
        &self.log
    }
    pub fn link(&self) -> &ConnState {
        &self.link
    }
    pub fn selection(&self) -> Option<(usize, usize)> {
        self.selection
    }
    pub fn addr_format(&self) -> AddressFormat {
        self.addr_format
    }
    pub fn addr_base(&self) -> i64 {
        self.addr_base
    }
    pub fn auto_read_interval(&self) -> u64 {
        self.auto_read_interval
    }
    pub fn auto_read(&self) -> bool {
        self.auto_read
    }
    pub fn broadcast_confirmed(&self) -> bool {
        self.broadcast_confirmed
    }
    pub fn disconnecting(&self) -> bool {
        self.disconnecting
    }
    pub fn exec_queued(&self) -> bool {
        self.exec_queued.is_some()
    }
    pub fn connected(&self) -> bool {
        matches!(self.link, ConnState::Connected { .. })
    }
    /// A request the user started is in flight (not a silent poll): "Wait…".
    pub fn sending(&self) -> bool {
        match &self.busy {
            None => false,
            Some(Busy::Read(job)) => !job.silent,
            Some(_) => true,
        }
    }
    fn poll_in_flight(&self) -> bool {
        matches!(&self.busy, Some(Busy::Read(job)) if job.silent)
    }

    pub fn fc(&self) -> Option<i64> {
        let f = &self.form;
        parse_fc(if f.custom_fc_mode {
            &f.custom_fc_value
        } else {
            &f.standard_fc
        })
    }
    pub fn is_write(&self) -> bool {
        if self.form.custom_fc_mode {
            self.form.custom_direction == Direction::Write
        } else {
            self.fc().is_some_and(|fc| WRITE_CODES.contains(&fc))
        }
    }
    pub fn wire_address(&self) -> Option<i64> {
        to_wire_address(&self.form.address, self.addr_format, self.addr_base)
    }
    pub fn count(&self) -> Option<i64> {
        parse_count(&self.form.count_param)
    }
    /// RTU slave 0: devices never answer, so reads are refused.
    pub fn rtu_broadcast(&self) -> bool {
        self.form.settings.mode == Mode::Rtu && self.form.settings.slave_id == Some(0)
    }
    pub fn broadcast_write(&self) -> bool {
        self.is_write() && self.rtu_broadcast()
    }
    /// The range check for the current direction.
    pub fn range_error(&self) -> Option<String> {
        if self.is_write() {
            write_range_error(self.fc(), self.wire_address(), self.count())
        } else {
            read_range_error(self.fc(), self.wire_address(), self.count())
        }
    }
    /// Exec and Auto are disabled (`CommandBar.tsx:137`).
    pub fn request_invalid(&self) -> bool {
        self.range_error().is_some() || (!self.is_write() && self.rtu_broadcast())
    }
    /// Auto is disabled in the write direction or on an invalid request, but
    /// stays enabled as Stop while auto-read runs (`CommandBar.tsx:317`).
    pub fn auto_enabled(&self) -> bool {
        self.connected() && !((self.is_write() || self.request_invalid()) && !self.auto_read)
    }
    /// Polls replace the grid every tick, so cells are locked while they run.
    pub fn cells_read_only(&self) -> bool {
        self.auto_read && !self.is_write()
    }
    /// A cell cannot be edited: read-only grid, or a 32-bit pair whose second
    /// register lies outside the range (`RegisterBlock.tsx:86-88`).
    pub fn cell_locked(&self, index: usize) -> bool {
        let len = self.grid.as_ref().map_or(0, |g| g.values.len());
        self.cells_read_only() || (self.form.data_format.is_32bit() && index + 1 >= len)
    }
    pub fn exec_label(&self) -> &'static str {
        if self.exec_queued.is_some() {
            "Queued\u{2026}"
        } else if self.sending() || self.disconnecting {
            "Wait\u{2026}"
        } else if self.broadcast_write() {
            "Exec \u{b7} Broadcast"
        } else if self.is_write() {
            "Exec \u{b7} Write"
        } else {
            "Exec \u{b7} Read"
        }
    }

    fn table_key(&self) -> String {
        format!(
            "{:?}|{}",
            self.form.settings.slave_id,
            address_table(self.fc())
        )
    }
    fn device_key(&self) -> String {
        let s = &self.form.settings;
        match s.mode {
            Mode::Tcp => format!("TCP|{}:{:?}", s.ip_address, s.port),
            Mode::Rtu => format!("RTU|{}", s.serial_port),
        }
    }
    /// `address=value` for every pending edit, sorted.
    fn edits_key(&self) -> String {
        let Some(g) = &self.grid else {
            return String::new();
        };
        g.edited
            .iter()
            .map(|a| match g.value_at(*a) {
                Some(v) => format!("{a}={v}"),
                None => format!("{a}=null"),
            })
            .collect::<Vec<_>>()
            .join(",")
    }
    /// A confirmation covers exactly this broadcast (`dbg.tsx:194-215`).
    fn broadcast_key(&self) -> String {
        if !self.broadcast_write() {
            return String::new();
        }
        format!(
            "{:?}|{:?}|{:?}|{}",
            self.fc(),
            self.wire_address(),
            self.count(),
            self.edits_key()
        )
    }
    fn exec_intent(&self) -> ExecIntent {
        let write = self.is_write();
        ExecIntent {
            write,
            fc: self.fc(),
            address: self.wire_address(),
            count: self.count(),
            edits: if write {
                self.edits_key()
            } else {
                String::new()
            },
        }
    }

    // --- Logging -------------------------------------------------------------

    fn sys(&mut self, msg: impl Into<String>) {
        self.log
            .push(LogKind::Sys, LogLevel::Info, msg.into(), None, now_ms());
    }
    fn sys_error(&mut self, msg: impl Into<String>, detail: Option<String>) {
        self.log
            .push(LogKind::Sys, LogLevel::Error, msg.into(), detail, now_ms());
    }
    /// A SYS line about something outside the model, such as the config file.
    pub fn log_sys(&mut self, msg: impl Into<String>, detail: Option<String>, error: bool) {
        if error {
            self.sys_error(msg, detail);
        } else {
            self.log
                .push(LogKind::Sys, LogLevel::Info, msg.into(), detail, now_ms());
        }
    }
    pub fn clear_log(&mut self) {
        self.log.clear();
    }

    // --- Form ----------------------------------------------------------------

    /// Change form fields, then apply the consequences.
    pub fn update(&mut self, f: impl FnOnce(&mut Form)) {
        f(&mut self.form);
        self.sync();
    }

    /// What the TS did in effects after a render.
    fn sync(&mut self) {
        // Keep values in the overlapping range; new cells are unread (dbg.tsx:225).
        let range = (self.wire_address(), self.count());
        if self.last_range != Some(range) {
            self.last_range = Some(range);
            if let (Some(addr), Some(count)) = range
                && addr >= 0
                && (1..=2000).contains(&count)
                && addr.checked_add(count).is_some_and(|end| end <= 0x10000)
            {
                let (addr, count) = (addr as u32, count as u32);
                let keep = self
                    .grid
                    .as_ref()
                    .is_some_and(|g| g.start == addr && g.values.len() == count as usize);
                if !keep {
                    let prev = self.grid.take();
                    let values = (addr..addr + count)
                        .map(|a| prev.as_ref().and_then(|g| g.value_at(a)))
                        .collect();
                    let edited = prev
                        .as_ref()
                        .map(|g| {
                            g.edited
                                .iter()
                                .copied()
                                .filter(|a| (addr..addr + count).contains(a))
                                .collect()
                        })
                        .unwrap_or_default();
                    self.grid = Some(Grid {
                        start: addr,
                        values,
                        edited,
                        source: prev.and_then(|g| g.source),
                    });
                    self.grid_rev += 1;
                }
                self.selection = None;
            }
        }
        // A different slave or address table makes every value stale.
        let table = self.table_key();
        if table != self.last_table_key {
            self.last_table_key = table;
            self.invalidate_grid();
        }
        let key = self.broadcast_key();
        if key != self.last_broadcast_key {
            self.last_broadcast_key = key;
            self.broadcast_confirmed = false;
        }
    }

    /// Clear every value to unread and drop pending edits (`dbg.tsx:318`).
    fn invalidate_grid(&mut self) {
        let Some(g) = &mut self.grid else {
            return;
        };
        let dropped = g.edited.len();
        g.values.iter_mut().for_each(|v| *v = None);
        g.edited.clear();
        g.source = None;
        self.grid_rev += 1;
        if dropped > 0 {
            self.sys(format!("Discarded {dropped} pending edits"));
        }
    }

    /// The radix toggle converts the Address text (`dbg.tsx:887`).
    pub fn toggle_addr_format(&mut self) {
        let (from, to, next) = match self.addr_format {
            AddressFormat::Hex => (16, 10, AddressFormat::Dec),
            AddressFormat::Dec => (10, 16, AddressFormat::Hex),
        };
        let text = match js_parse_int(&self.form.address, from) {
            Some(v) if to == 16 => {
                let sign = if v < 0 { "-" } else { "" };
                format!("{sign}{:X}", v.unsigned_abs())
            }
            Some(v) => v.to_string(),
            None => "0".into(),
        };
        self.addr_format = next;
        self.form.address = text;
        self.sync();
    }

    /// Settings: display address that maps to wire 0 (`dbg.tsx:899`).
    pub fn set_addr_base(&mut self, base: i64) {
        if base == self.addr_base || base < 0 {
            return;
        }
        self.addr_base = base;
        let wire = self
            .wire_address()
            .map_or("\u{2014}".to_string(), |w| w.to_string());
        self.sys(format!(
            "Address base changed: Address {} now means wire {wire}",
            self.form.address
        ));
        self.sync();
    }

    /// Accepts 50 ms to 2^31-1 ms and applies at once (`AppSettings.tsx:111`).
    pub fn set_auto_read_interval(&mut self, ms: u64) -> bool {
        let ok = (MIN_AUTO_READ_INTERVAL..=MAX_TIMER_MS as u64).contains(&ms);
        if ok {
            self.auto_read_interval = ms;
        }
        ok
    }

    pub fn set_broadcast_confirmed(&mut self, confirmed: bool) {
        self.broadcast_confirmed = confirmed && self.broadcast_write();
    }

    // --- Grid editing and selection -----------------------------------------

    /// Commit an edited cell (`dbg.tsx:434`). Text that cannot be represented
    /// in the format, or a locked cell, leaves the grid unchanged.
    pub fn edit_cell(&mut self, addr: u32, text: &str) -> bool {
        let format = self.form.data_format;
        let Some(g) = &self.grid else {
            return false;
        };
        let Some(index) = addr.checked_sub(g.start).map(|i| i as usize) else {
            return false;
        };
        if index >= g.values.len() || self.cell_locked(index) {
            return false;
        }
        let Some(words) = parse_value(text, format, g.values[index].unwrap_or(0)) else {
            return false;
        };
        if index + words.len() > g.values.len() {
            return false;
        }
        let g = self.grid.as_mut().expect("checked above");
        for (i, w) in words.iter().enumerate() {
            g.values[index + i] = Some(*w);
            g.edited.insert(addr + i as u32);
        }
        self.grid_rev += 1;
        self.sync();
        true
    }

    pub fn select_start(&mut self, index: usize) {
        self.selecting = true;
        self.selection = Some((index, index));
    }
    pub fn select_extend(&mut self, index: usize) {
        if self.selecting
            && let Some((start, _)) = self.selection
        {
            self.selection = Some((start, index));
        }
    }
    pub fn select_end(&mut self) {
        self.selecting = false;
    }

    /// Ctrl+C on the grid: the text for the clipboard, with a log line. The
    /// UI must not call this while a text input has focus.
    pub fn copy_selection(&mut self) -> Option<String> {
        let (a, b) = self.selection?;
        let g = self.grid.as_ref()?;
        let (text, copied, skipped) = copy_tsv(&g.values, a, b, self.form.data_format);
        if copied == 0 {
            return None;
        }
        self.sys(if skipped > 0 {
            format!("Copied {copied} items ({skipped} unread skipped)")
        } else {
            format!("Copied {copied} items")
        });
        Some(text)
    }

    // --- Connection ----------------------------------------------------------

    fn core_settings(&self) -> Settings {
        // A field that is not a number becomes a value modbus-core refuses.
        let s = &self.form.settings;
        let link = match s.mode {
            Mode::Tcp => LinkSettings::Tcp {
                host: s.ip_address.clone(),
                port: s.port.and_then(|p| u32::try_from(p).ok()).unwrap_or(0),
            },
            Mode::Rtu => LinkSettings::Rtu(SerialSettings {
                port: s.serial_port.clone(),
                baud_rate: s.baud_rate.and_then(|b| u32::try_from(b).ok()).unwrap_or(0),
                data_bits: s.data_bits,
                parity: match s.parity {
                    Parity::None => modbus_core::Parity::None,
                    Parity::Even => modbus_core::Parity::Even,
                    Parity::Odd => modbus_core::Parity::Odd,
                },
                stop_bits: s.stop_bits,
            }),
        };
        Settings {
            link,
            slave_id: s
                .slave_id
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(u32::MAX),
            timeout_ms: s.timeout.and_then(|v| u64::try_from(v).ok()).unwrap_or(0),
        }
    }

    /// The Connect/Disconnect button (`dbg.tsx:557`).
    pub fn toggle_connection(&mut self) -> Option<Effect> {
        if self.connected() {
            // Never ignored, even with a request in flight; the epoch bump
            // discards that request's late result.
            if self.disconnecting {
                return None;
            }
            self.disconnecting = true;
            self.epoch += 1;
            self.exec_queued = None;
            self.auto_read = false;
            self.conn_error = None;
            self.operation_error = None;
            return Some(Effect::Disconnect);
        }
        if self.busy.is_some() || self.disconnecting {
            return None;
        }
        self.conn_error = None;
        self.operation_error = None;
        if self.form.settings.mode == Mode::Rtu && self.form.settings.serial_port.is_empty() {
            self.conn_error = Some("Select a serial port before connecting.".into());
            return None;
        }
        self.busy = Some(Busy::Connect);
        Some(Effect::Connect(self.core_settings()))
    }

    pub fn on_connect_result(&mut self, result: modbus_core::Result<()>) {
        if matches!(self.busy, Some(Busy::Connect)) {
            self.busy = None;
        }
        match result {
            Ok(()) => {
                self.conn_error = None;
                let timeout = self.form.settings.timeout.unwrap_or_default();
                self.sys(format!("Connected (Timeout: {timeout}ms)"));
            }
            Err(e) => {
                self.conn_error = Some(e.to_string());
                self.sys_error("Connection Error", Some(e.to_string()));
            }
        }
    }

    pub fn on_disconnect_result(&mut self, result: modbus_core::Result<()>) {
        match result {
            Ok(()) => self.sys("Disconnected"),
            Err(e) => self.sys_error("Disconnect Error", Some(e.to_string())),
        }
        self.disconnecting = false;
    }

    /// A link state pushed by the client (`dbg.tsx:540`).
    pub fn on_state(&mut self, next: ConnState) {
        let was_lost = matches!(self.link, ConnState::Lost { .. });
        let was_connected = self.connected();
        match &next {
            ConnState::Lost { reason } if !was_lost => {
                self.auto_read = false;
                self.sys_error(format!("Connection lost: {reason}"), None);
            }
            ConnState::Connected { warning } if !was_connected => {
                if let Some(w) = warning.clone() {
                    self.sys_error(w, None);
                }
                // The fields are locked while connecting, so they name the
                // device just connected. Another device than the grid's
                // discards it; edits made before any connection are kept.
                let device = self.device_key();
                if self
                    .link_device
                    .as_ref()
                    .is_some_and(|prev| *prev != device)
                {
                    self.invalidate_grid();
                }
                self.link_device = Some(device);
            }
            _ => {}
        }
        self.link = next;
    }

    /// Raw traffic from the client; logged only while Show Raw is on.
    pub fn on_frame(&mut self, dir: Dir, bytes: &[u8], ts_ms: u64) {
        if !self.show_raw_log {
            return;
        }
        let kind = match dir {
            Dir::Tx => LogKind::Tx,
            Dir::Rx => LogKind::Rx,
        };
        self.log
            .push(kind, LogLevel::Info, buf2hex(bytes), None, ts_ms);
    }

    // --- Auto-read ---------------------------------------------------------

    /// The Auto/Stop button. Ignored while it is disabled.
    pub fn toggle_auto_read(&mut self) {
        if self.auto_enabled() {
            self.auto_read = !self.auto_read;
        }
    }

    /// The UI runs a timer every [`Self::auto_read_interval`] while this holds.
    pub fn auto_read_running(&self) -> bool {
        self.auto_read && self.connected()
    }

    /// One auto-read tick: skipped rather than stacked on a request in flight,
    /// and while the request is a write or invalid (`dbg.tsx:401`).
    pub fn auto_read_tick(&mut self) -> Option<Effect> {
        if !self.auto_read_running()
            || self.busy.is_some()
            || self.disconnecting
            || self.is_write()
            || self.rtu_broadcast()
            || read_range_error(self.fc(), self.wire_address(), self.count()).is_some()
        {
            return None;
        }
        self.start_read(true)
    }

    // --- Exec ----------------------------------------------------------------

    /// The Exec button (`dbg.tsx:847`).
    pub fn exec(&mut self) -> Option<Effect> {
        if !self.connected() || self.disconnecting {
            return None;
        }
        if self.busy.is_some() {
            // During a silent poll the press runs when it ends (latest wins).
            if self.poll_in_flight() {
                self.exec_queued = Some(self.exec_intent());
            }
            return None;
        }
        if self.is_write()
            && let Some(e) = write_range_error(self.fc(), self.wire_address(), self.count())
        {
            self.operation_error = Some(format!("Write failed: {e}"));
            self.sys_error("Write Error", Some(e));
            return None;
        }
        if self.broadcast_write() && !self.broadcast_confirmed {
            self.operation_error = Some(format!("Write not sent: {CONFIRM_BROADCAST}"));
            self.sys_error("Write not sent", Some(CONFIRM_BROADCAST.into()));
            return None;
        }
        if self.is_write() {
            self.start_write()
        } else {
            self.start_read(false)
        }
    }

    /// `handleRead` (`dbg.tsx:602`).
    fn start_read(&mut self, silent: bool) -> Option<Effect> {
        if self.busy.is_some() || self.disconnecting {
            return None;
        }
        let mut fc = self.fc();
        if !self.form.custom_fc_mode && !fc.is_some_and(|f| (1..=4).contains(&f)) {
            fc = Some(3);
        }
        let (address, count) = (self.wire_address(), self.count());
        let error = read_range_error(fc, address, count)
            .or_else(|| self.rtu_broadcast().then(|| RTU_BROADCAST_READ.to_string()));
        if let Some(e) = error {
            self.operation_error = Some(format!("Read failed: {e}"));
            self.sys_error("Read Error", Some(e.to_string()));
            return self.finish_read();
        }
        let job = ReadJob {
            silent,
            epoch: self.epoch,
            fc: fc.expect("validated"),
            address: address.expect("validated") as u32,
            count: count.expect("validated") as u32,
            grid_rev: self.grid_rev,
        };
        let request = ReadRequest {
            function_code: job.fc as u32,
            address: job.address,
            count: job.count,
        };
        self.busy = Some(Busy::Read(job));
        Some(Effect::Read(request))
    }

    /// The answer to an [`Effect::Read`]. May return the queued Exec.
    pub fn on_read_result(&mut self, result: modbus_core::Result<ReadResult>) -> Option<Effect> {
        match self.busy.take() {
            Some(Busy::Read(job)) => {
                self.read_done(job, result);
                self.finish_read()
            }
            Some(Busy::ReadBack {
                epoch,
                start,
                count,
            }) => {
                self.read_back_done(epoch, start, count, result);
                self.finish_write();
                None
            }
            other => {
                self.busy = other;
                None
            }
        }
    }

    fn read_done(&mut self, job: ReadJob, result: modbus_core::Result<ReadResult>) {
        // The link was disconnected while this read was queued or in flight.
        if job.epoch != self.epoch {
            return;
        }
        match result.and_then(|r| check_count(r, job.count)) {
            Ok(values) => {
                self.selection = None;
                let mut discarded = 0;
                if self.grid_rev == job.grid_rev {
                    discarded = self.grid.as_ref().map_or(0, |g| g.edited.len());
                    self.grid = Some(Grid {
                        start: job.address,
                        values: values.into_iter().map(Some).collect(),
                        edited: BTreeSet::new(),
                        source: Some(Source {
                            fc: job.fc,
                            at_ms: now_ms(),
                        }),
                    });
                    self.grid_rev += 1;
                    self.sync();
                }
                if discarded > 0 {
                    self.sys(format!("Discarded {discarded} pending edits"));
                }
                if !job.silent {
                    let from =
                        format_address(i64::from(job.address), self.addr_format, self.addr_base);
                    self.sys(format!("Read {} items from {from}", job.count));
                }
                self.operation_error = None;
            }
            Err(e) => {
                self.operation_error = Some(format!("Read failed: {e}"));
                self.sys_error("Read Error", Some(e.to_string()));
            }
        }
    }

    /// Runs the queued Exec only if it still means what it meant.
    fn finish_read(&mut self) -> Option<Effect> {
        self.busy = None;
        let queued = self.exec_queued.take()?;
        match intent_change(&queued, &self.exec_intent()) {
            Some(why) => {
                self.sys(format!(
                    "Queued Exec dropped: {why} while it waited; nothing sent"
                ));
                None
            }
            None => self.exec(),
        }
    }

    /// `handleWrite` (`dbg.tsx:675`): one request per contiguous run of edits.
    fn start_write(&mut self) -> Option<Effect> {
        if self.busy.is_some() || self.disconnecting {
            return None;
        }
        self.grid.as_ref()?;
        let (fc, address, count) = (self.fc(), self.wire_address(), self.count());
        if let Some(e) = write_range_error(fc, address, count) {
            return self.fail_write(e);
        }
        let g = self.grid.as_ref()?;
        let (fc, start, count) = (
            fc.expect("validated"),
            address.expect("validated") as u32,
            count.expect("validated") as u32,
        );
        // Only edited cells go on the wire; never unread zeros or stale values.
        let edited: Vec<u32> = g
            .edited
            .iter()
            .copied()
            .filter(|a| (start..start + count).contains(a))
            .collect();
        if edited.is_empty() {
            return self.fail_write("No edited cells to write".into());
        }
        let mut runs: Vec<Vec<(u32, u16)>> = Vec::new();
        for a in &edited {
            let word = (*a, g.value_at(*a).unwrap_or(0));
            match runs.last_mut() {
                Some(run) if run.last().is_some_and(|(prev, _)| prev + 1 == *a) => run.push(word),
                _ => runs.push(vec![word]),
            }
        }
        let label = |a: u32| format_address(i64::from(a), self.addr_format, self.addr_base);
        let labels = runs
            .iter()
            .map(|run| {
                let (first, last) = (run[0].0, run[run.len() - 1].0);
                if run.len() == 1 {
                    label(first)
                } else {
                    format!("{}\u{2013}{}", label(first), label(last))
                }
            })
            .collect();
        let job = WriteJob {
            epoch: self.epoch,
            fc,
            start,
            count,
            runs,
            labels,
            next: 0,
            edited_total: edited.len(),
            written: HashMap::new(),
            broadcast_sent: false,
        };
        let request = job.request(0);
        self.busy = Some(Busy::Write(job));
        Some(Effect::Write(request))
    }

    /// The answer to an [`Effect::Write`]: the next run, the read-back, or nothing.
    pub fn on_write_result(&mut self, result: modbus_core::Result<WriteOutcome>) -> Option<Effect> {
        if !matches!(self.busy, Some(Busy::Write(_))) {
            return None;
        }
        let Some(Busy::Write(mut job)) = self.busy.take() else {
            unreachable!("checked above");
        };
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(e) => {
                self.clear_written(&job.written);
                let pending = job.edited_total - job.written.len();
                let done = &job.labels[..job.next];
                let msg = if done.is_empty() {
                    e.to_string()
                } else {
                    format!(
                        "{e} (wrote {}; {pending} edited cells still pending)",
                        done.join(", ")
                    )
                };
                return self.fail_write(msg);
            }
        };
        if let Some(reason) = outcome.uncertain {
            // The devices may have applied it: the edits stay pending and no
            // further run is sent (dbg.tsx:777-783).
            self.clear_written(&job.written);
            let done = &job.labels[..job.next];
            let first = if done.is_empty() {
                String::new()
            } else {
                format!(" (sent {} first)", done.join(", "))
            };
            let msg = format!(
                "Broadcast to {} may have reached the devices. Its edits stay pending; \
                 Exec again only to broadcast them a second time{first}. Reason: {reason}",
                job.labels[job.next]
            );
            self.operation_error = Some(msg.clone());
            self.sys_error("Broadcast may have been sent", Some(msg));
            self.finish_write();
            return None;
        }
        job.broadcast_sent |= outcome.broadcast;
        for (a, w) in &job.runs[job.next] {
            job.written.insert(*a, *w);
        }
        job.next += 1;
        if job.next < job.runs.len() {
            let request = job.request(job.next);
            self.busy = Some(Busy::Write(job));
            return Some(Effect::Write(request));
        }
        self.clear_written(&job.written);
        let done = job.labels.join(", ");
        self.sys(if job.broadcast_sent {
            format!("Broadcast sent to {done} (no reply expected)")
        } else {
            format!("Write OK to {done}")
        });
        self.operation_error = None;
        // Read back with the matching read code; a broadcast has no device to
        // read from, and custom codes are not read back (dbg.tsx:797-820).
        if self.connected()
            && !self.disconnecting
            && job.epoch == self.epoch
            && !job.broadcast_sent
            && WRITE_CODES.contains(&job.fc)
        {
            let fc = if COIL_CODES.contains(&job.fc) { 1 } else { 3 };
            self.busy = Some(Busy::ReadBack {
                epoch: job.epoch,
                start: job.start,
                count: job.count,
            });
            return Some(Effect::Read(ReadRequest {
                function_code: fc,
                address: job.start,
                count: job.count,
            }));
        }
        self.finish_write();
        None
    }

    /// Clear the edit mark only where the cell still holds what was sent.
    fn clear_written(&mut self, written: &HashMap<u32, u16>) {
        if let Some(g) = &mut self.grid {
            let values: Vec<(u32, Option<u16>)> =
                g.edited.iter().map(|a| (*a, g.value_at(*a))).collect();
            for (a, v) in values {
                if written.get(&a).is_some_and(|w| Some(*w) == v) {
                    g.edited.remove(&a);
                }
            }
            self.grid_rev += 1;
        }
        self.sync();
    }

    fn read_back_done(
        &mut self,
        epoch: u64,
        start: u32,
        count: u32,
        result: modbus_core::Result<ReadResult>,
    ) {
        if epoch != self.epoch {
            return;
        }
        match result.and_then(|r| check_count(r, count)) {
            Ok(values) => {
                // Never overwrite a cell that still has a pending edit.
                if let Some(g) = &mut self.grid {
                    for (i, v) in values.into_iter().enumerate() {
                        let a = start + i as u32;
                        if let Some(idx) = a.checked_sub(g.start).map(|i| i as usize)
                            && idx < g.values.len()
                            && !g.edited.contains(&a)
                        {
                            g.values[idx] = Some(v);
                        }
                    }
                    self.grid_rev += 1;
                }
                self.sync();
            }
            Err(e) => {
                self.operation_error = Some(format!("Write succeeded; read-back failed: {e}"));
                self.sys_error("Write succeeded; read-back failed", Some(e.to_string()));
            }
        }
    }

    fn fail_write(&mut self, msg: String) -> Option<Effect> {
        self.operation_error = Some(format!("Write failed: {msg}"));
        self.sys_error("Write Error", Some(msg));
        self.finish_write();
        None
    }

    /// One confirmation covers one broadcast attempt.
    fn finish_write(&mut self) {
        self.busy = None;
        self.broadcast_confirmed = false;
    }
}

/// A reply with the wrong number of values is not a successful read.
fn check_count(result: ReadResult, count: u32) -> modbus_core::Result<Vec<u16>> {
    let values: Vec<u16> = match result {
        ReadResult::Bits(bits) => bits.into_iter().map(u16::from).collect(),
        ReadResult::Registers(words) => words,
    };
    if values.len() != count as usize {
        return Err(modbus_core::Error::Failed(format!(
            "Device returned {} values for a request of {count}",
            values.len()
        )));
    }
    Ok(values)
}

/// JavaScript `parseInt(s, radix)`: the longest valid prefix, `None` for none.
fn js_parse_int(s: &str, radix: u32) -> Option<i64> {
    let s = s.trim_start();
    let (neg, s) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let s = if radix == 16 {
        s.strip_prefix("0x")
            .or_else(|| s.strip_prefix("0X"))
            .unwrap_or(s)
    } else {
        s
    };
    let end = s
        .char_indices()
        .find(|(_, c)| !c.is_digit(radix))
        .map_or(s.len(), |(i, _)| i);
    if end == 0 {
        return None;
    }
    let n = i64::from_str_radix(&s[..end], radix).unwrap_or(i64::MAX);
    Some(if neg { -n } else { n })
}

#[cfg(test)]
mod tests {
    use super::*;
    use modbus_core::Error;

    fn connected(config: Config) -> Debugger {
        let mut d = Debugger::new(&config);
        d.on_state(ConnState::Connected { warning: None });
        d
    }

    fn holding(address: &str, count: &str) -> Debugger {
        let mut c = Config::default();
        c.settings.serial_port = "COM5".into();
        c.address = address.into();
        c.count_param = count.into();
        connected(c)
    }

    fn set_fc(d: &mut Debugger, fc: &str) {
        d.update(|f| f.standard_fc = fc.into());
    }

    fn regs(values: &[u16]) -> modbus_core::Result<ReadResult> {
        Ok(ReadResult::Registers(values.to_vec()))
    }

    fn ok_write() -> modbus_core::Result<WriteOutcome> {
        Ok(WriteOutcome::default())
    }

    fn last_log(d: &Debugger) -> &LogEntry {
        d.log().entries().back().expect("a log row")
    }

    fn has_log(d: &Debugger, msg: &str) -> bool {
        d.log().entries().iter().any(|e| e.msg == msg)
    }

    fn edited(d: &Debugger) -> Vec<u32> {
        d.grid().unwrap().edited.iter().copied().collect()
    }

    fn values(d: &Debugger) -> Vec<Option<u16>> {
        d.grid().unwrap().values.clone()
    }

    fn write_request(effect: Option<Effect>) -> WriteRequest {
        match effect {
            Some(Effect::Write(w)) => w,
            other => panic!("expected a write, got {other:?}"),
        }
    }

    fn read_request(effect: Option<Effect>) -> ReadRequest {
        match effect {
            Some(Effect::Read(r)) => r,
            other => panic!("expected a read, got {other:?}"),
        }
    }

    /// Reads `values` into the grid at the configured range.
    fn read_in(d: &mut Debugger, values: &[u16]) {
        let req = read_request(d.exec());
        assert_eq!(req.count as usize, values.len());
        assert_eq!(d.on_read_result(regs(values)), None);
    }

    // M-1 ----------------------------------------------------------------------

    #[test]
    fn m1_pending_edits_write_one_request_per_contiguous_run() {
        let mut d = holding("0", "10");
        set_fc(&mut d, "16");
        assert!(d.edit_cell(1, "11"));
        assert!(d.edit_cell(2, "12"));
        assert!(d.edit_cell(5, "15"));
        assert_eq!(edited(&d), vec![1, 2, 5]);

        let first = write_request(d.exec());
        assert_eq!(first.function_code, 16);
        assert_eq!(first.address, 1);
        assert_eq!(first.values, WriteValues::Words(vec![11, 12]));
        let second = write_request(d.on_write_result(ok_write()));
        assert_eq!(second.address, 5);
        assert_eq!(second.values, WriteValues::Words(vec![15]));
        // Then the read-back (M-6).
        read_request(d.on_write_result(ok_write()));
        assert!(has_log(&d, "Write OK to 1\u{2013}2, 5"));
        assert!(edited(&d).is_empty());
    }

    #[test]
    fn m1_write_without_edits_reports_no_edited_cells() {
        let mut d = holding("0", "10");
        set_fc(&mut d, "16");
        assert_eq!(d.exec(), None);
        assert_eq!(
            d.operation_error.as_deref(),
            Some("Write failed: No edited cells to write")
        );
        assert_eq!(last_log(&d).msg, "Write Error");
        assert_eq!(
            last_log(&d).detail.as_deref(),
            Some("No edited cells to write")
        );
        assert!(!d.sending());
    }

    #[test]
    fn m1_coil_and_single_writes_use_the_code_payload() {
        let mut d = holding("0", "1");
        set_fc(&mut d, "5");
        d.edit_cell(0, "1");
        assert_eq!(write_request(d.exec()).values, WriteValues::Bool(true));
        d.on_write_result(ok_write());
        d.on_read_result(Ok(ReadResult::Bits(vec![true])));

        set_fc(&mut d, "6");
        d.edit_cell(0, "7");
        assert_eq!(write_request(d.exec()).values, WriteValues::Word(7));
        d.on_write_result(ok_write());
        d.on_read_result(regs(&[7]));

        let mut d = holding("0", "3");
        set_fc(&mut d, "15");
        d.edit_cell(0, "1");
        d.edit_cell(1, "0");
        assert_eq!(
            write_request(d.exec()).values,
            WriteValues::Bools(vec![true, false])
        );
    }

    // M-2 ----------------------------------------------------------------------

    #[test]
    fn m2_slave_change_clears_grid_and_logs_discarded_edits() {
        let mut d = Debugger::new(&Config::default());
        d.edit_cell(0, "1");
        d.edit_cell(1, "2");
        d.update(|f| f.settings.slave_id = Some(2));
        assert!(values(&d).iter().all(Option::is_none));
        assert!(edited(&d).is_empty());
        assert_eq!(last_log(&d).msg, "Discarded 2 pending edits");
    }

    #[test]
    fn m2_address_table_switches_clear_or_keep_the_grid() {
        // (from, to, kept) per dbg.tsx:62-68.
        let cases = [
            ("3", "16", true),
            ("3", "6", true),
            ("1", "15", true),
            ("1", "5", true),
            ("3", "4", false),
            ("1", "2", false),
            ("3", "1", false),
            ("4", "16", false),
        ];
        for (from, to, kept) in cases {
            let mut d = Debugger::new(&Config::default());
            set_fc(&mut d, from);
            d.edit_cell(0, "1");
            set_fc(&mut d, to);
            assert_eq!(edited(&d).len() == 1, kept, "{from} -> {to}");
            assert_eq!(values(&d)[0].is_some(), kept, "{from} -> {to}");
        }
    }

    #[test]
    fn m2_each_custom_code_is_its_own_table_whatever_the_direction() {
        let mut d = Debugger::new(&Config::default());
        d.update(|f| {
            f.custom_fc_mode = true;
            f.custom_fc_value = "0x41".into();
        });
        d.edit_cell(0, "1");
        d.update(|f| f.custom_direction = Direction::Write);
        assert_eq!(edited(&d), vec![0], "direction change keeps the grid");
        d.update(|f| f.custom_fc_value = "0x42".into());
        assert!(edited(&d).is_empty(), "0x41 -> 0x42 clears");
        assert_eq!(last_log(&d).msg, "Discarded 1 pending edits");
        // Custom 0x03 shares the holding-register table with standard 0x03.
        d.update(|f| f.custom_fc_value = "3".into());
        d.edit_cell(0, "1");
        d.update(|f| f.custom_fc_mode = false);
        assert_eq!(edited(&d), vec![0]);
    }

    #[test]
    fn m2_range_change_keeps_the_overlap() {
        let mut d = holding("0", "4");
        read_in(&mut d, &[10, 11, 12, 13]);
        d.edit_cell(3, "99");
        d.update(|f| f.address = "2".into());
        assert_eq!(d.grid().unwrap().start, 2);
        assert_eq!(values(&d), vec![Some(12), Some(99), None, None]);
        assert_eq!(edited(&d), vec![3]);
        d.update(|f| f.count_param = "1".into());
        assert_eq!(values(&d), vec![Some(12)]);
        assert!(edited(&d).is_empty());
        // An invalid range leaves the grid as it was.
        d.update(|f| f.count_param = "0".into());
        assert_eq!(values(&d), vec![Some(12)]);
    }

    // M-3 ----------------------------------------------------------------------

    #[test]
    fn m3_device_is_the_link_captured_at_last_connect() {
        let mut c = Config::default();
        c.settings.mode = Mode::Tcp;
        let mut d = Debugger::new(&c);
        // Edits made before any connection belong to no device and are kept.
        d.edit_cell(0, "1");
        d.on_state(ConnState::Connected { warning: None });
        assert_eq!(edited(&d), vec![0]);
        d.on_state(ConnState::Disconnected);
        // Typing a new host while offline discards nothing...
        d.update(|f| f.settings.ip_address = "192.0.2.1".into());
        assert_eq!(edited(&d), vec![0]);
        // ...going back to the same device keeps the grid...
        d.update(|f| f.settings.ip_address = "127.0.0.1".into());
        d.on_state(ConnState::Connected { warning: None });
        assert_eq!(edited(&d), vec![0]);
        d.on_state(ConnState::Disconnected);
        // ...and connecting to another device clears it.
        d.update(|f| f.settings.port = Some(5502));
        d.on_state(ConnState::Connected { warning: None });
        assert!(edited(&d).is_empty());
        assert_eq!(last_log(&d).msg, "Discarded 1 pending edits");
    }

    #[test]
    fn m3_connect_effect_and_results() {
        let mut d = Debugger::new(&Config::default());
        assert_eq!(d.toggle_connection(), None);
        assert_eq!(
            d.conn_error.as_deref(),
            Some("Select a serial port before connecting.")
        );
        d.update(|f| f.settings.serial_port = "COM5".into());
        let Some(Effect::Connect(s)) = d.toggle_connection() else {
            panic!("expected a connect")
        };
        assert_eq!(s.slave_id, 1);
        assert!(d.sending());
        d.on_connect_result(Err(Error::Failed("Access denied".into())));
        assert_eq!(d.conn_error.as_deref(), Some("Access denied"));
        assert_eq!(last_log(&d).msg, "Connection Error");
        d.toggle_connection();
        d.on_connect_result(Ok(()));
        d.on_state(ConnState::Connected {
            warning: Some("Port warning".into()),
        });
        assert!(has_log(&d, "Connected (Timeout: 1000ms)"));
        assert_eq!(last_log(&d).msg, "Port warning");
        assert_eq!(d.toggle_connection(), Some(Effect::Disconnect));
        assert_eq!(d.toggle_connection(), None, "one disconnect at a time");
        d.on_disconnect_result(Ok(()));
        assert_eq!(last_log(&d).msg, "Disconnected");
    }

    // M-4 ----------------------------------------------------------------------

    #[test]
    fn m4_auto_read_interval_is_at_least_50_ms() {
        let mut d = Debugger::new(&Config::default());
        assert!(!d.set_auto_read_interval(49));
        assert_eq!(d.auto_read_interval(), 1000);
        assert!(d.set_auto_read_interval(50));
        assert_eq!(d.auto_read_interval(), 50);
    }

    #[test]
    fn m4_auto_read_tick_skips_while_busy_or_invalid() {
        let mut d = holding("0", "2");
        d.toggle_auto_read();
        assert!(d.auto_read_running());
        let req = read_request(d.auto_read_tick());
        assert_eq!((req.function_code, req.address, req.count), (3, 0, 2));
        assert!(!d.sending(), "a poll is silent");
        assert_eq!(d.auto_read_tick(), None, "busy: skipped");
        d.on_read_result(regs(&[1, 2]));
        assert!(!has_log(&d, "Read 2 items from 0"), "silent poll");
        assert_eq!(d.grid().unwrap().source.map(|s| s.fc), Some(3));
        d.update(|f| f.count_param = "126".into());
        assert_eq!(d.auto_read_tick(), None, "invalid range: skipped");
        assert!(d.auto_read(), "auto-read stays on");
    }

    #[test]
    fn m4_connection_lost_turns_auto_read_off_and_logs() {
        let mut d = holding("0", "2");
        d.toggle_auto_read();
        d.on_state(ConnState::Lost {
            reason: "Port unplugged".into(),
        });
        assert!(!d.auto_read());
        let row = last_log(&d);
        assert_eq!(row.msg, "Connection lost: Port unplugged");
        assert_eq!(row.level, LogLevel::Error);
    }

    #[test]
    fn m4_exec_during_poll_is_queued_and_runs_when_unchanged() {
        let mut d = holding("0", "2");
        d.toggle_auto_read();
        read_request(d.auto_read_tick());
        assert_eq!(d.exec(), None);
        assert!(d.exec_queued());
        assert_eq!(d.exec_label(), "Queued\u{2026}");
        // The poll ends; the queued read runs.
        let req = read_request(d.on_read_result(regs(&[1, 2])));
        assert_eq!(req.count, 2);
        assert!(!d.exec_queued());
        assert!(d.sending());
    }

    #[test]
    fn m4_queued_exec_is_dropped_when_the_request_changed() {
        let mut d = holding("0", "2");
        d.toggle_auto_read();
        read_request(d.auto_read_tick());
        d.exec();
        d.update(|f| f.count_param = "3".into());
        assert_eq!(d.on_read_result(regs(&[1, 2])), None);
        assert_eq!(
            last_log(&d).msg,
            "Queued Exec dropped: count changed while it waited; nothing sent"
        );
        // A press in Read never turns into a write.
        read_request(d.auto_read_tick());
        d.exec();
        set_fc(&mut d, "16");
        d.on_read_result(regs(&[1, 2, 3]));
        assert_eq!(
            last_log(&d).msg,
            "Queued Exec dropped: direction changed from Read to Write while it waited; nothing sent"
        );
    }

    #[test]
    fn m4_write_code_disables_auto_but_it_still_stops() {
        let mut d = holding("0", "2");
        set_fc(&mut d, "16");
        assert!(!d.auto_enabled());
        d.toggle_auto_read();
        assert!(!d.auto_read(), "disabled: ignored");
        set_fc(&mut d, "3");
        d.toggle_auto_read();
        set_fc(&mut d, "16");
        assert!(d.auto_enabled(), "enabled as Stop");
        assert_eq!(d.auto_read_tick(), None, "ticks skipped in write");
        d.toggle_auto_read();
        assert!(!d.auto_read());
    }

    #[test]
    fn m4_disconnect_discards_the_read_in_flight() {
        let mut d = holding("0", "2");
        read_request(d.exec());
        assert_eq!(d.toggle_connection(), Some(Effect::Disconnect));
        d.on_read_result(Err(Error::Cancelled));
        assert_eq!(d.operation_error, None);
        assert!(!has_log(&d, "Read Error"));
    }

    // M-5 ----------------------------------------------------------------------

    fn broadcast() -> Debugger {
        let mut c = Config::default();
        c.settings.serial_port = "COM5".into();
        c.settings.slave_id = Some(0);
        c.standard_fc = "16".into();
        c.count_param = "4".into();
        let mut d = connected(c);
        d.edit_cell(0, "1");
        d
    }

    #[test]
    fn m5_broadcast_needs_confirmation_cleared_after_every_attempt() {
        let mut d = broadcast();
        assert!(d.broadcast_write());
        assert_eq!(d.exec_label(), "Exec \u{b7} Broadcast");
        assert_eq!(d.exec(), None);
        assert_eq!(
            d.operation_error.as_deref(),
            Some(
                "Write not sent: Confirm the broadcast first: slave ID 0 reaches every device on the bus"
            )
        );
        d.set_broadcast_confirmed(true);
        write_request(d.exec());
        let outcome = WriteOutcome {
            broadcast: true,
            uncertain: None,
        };
        assert_eq!(d.on_write_result(Ok(outcome)), None, "no read-back");
        assert!(has_log(&d, "Broadcast sent to 0 (no reply expected)"));
        assert!(!d.broadcast_confirmed());
        // A failed attempt clears it too.
        d.edit_cell(1, "2");
        d.set_broadcast_confirmed(true);
        write_request(d.exec());
        d.on_write_result(Err(Error::Failed("Port closed".into())));
        assert!(!d.broadcast_confirmed());
    }

    #[test]
    fn m5_any_change_to_the_broadcast_clears_confirmation() {
        type Change = (&'static str, fn(&mut Debugger));
        let changes: [Change; 6] = [
            ("slave", |d| d.update(|f| f.settings.slave_id = Some(1))),
            ("fc", |d| d.update(|f| f.standard_fc = "6".into())),
            ("direction", |d| {
                d.update(|f| {
                    f.custom_fc_mode = true;
                    f.custom_fc_value = "16".into();
                })
            }),
            ("address", |d| d.update(|f| f.address = "1".into())),
            ("count", |d| d.update(|f| f.count_param = "5".into())),
            ("edit", |d| {
                d.edit_cell(2, "3");
            }),
        ];
        for (what, change) in changes {
            let mut d = broadcast();
            d.set_broadcast_confirmed(true);
            assert!(d.broadcast_confirmed());
            change(&mut d);
            assert!(!d.broadcast_confirmed(), "{what}");
        }
        // Confirmation is only possible for a broadcast write.
        let mut d = holding("0", "2");
        d.set_broadcast_confirmed(true);
        assert!(!d.broadcast_confirmed());
    }

    // M-6 ----------------------------------------------------------------------

    #[test]
    fn m6_standard_write_reads_back_once_with_matching_code() {
        let mut d = holding("0", "3");
        set_fc(&mut d, "15");
        d.edit_cell(1, "1");
        write_request(d.exec());
        let back = read_request(d.on_write_result(ok_write()));
        assert_eq!((back.function_code, back.address, back.count), (1, 0, 3));
        d.on_read_result(Ok(ReadResult::Bits(vec![true, true, false])));
        assert_eq!(values(&d), vec![Some(1), Some(1), Some(0)]);
        assert!(!d.sending());

        set_fc(&mut d, "16");
        d.edit_cell(0, "5");
        write_request(d.exec());
        let back = read_request(d.on_write_result(ok_write()));
        assert_eq!(back.function_code, 3);
    }

    #[test]
    fn m6_read_back_never_overwrites_pending_cells() {
        let mut d = holding("0", "3");
        set_fc(&mut d, "16");
        d.edit_cell(0, "5");
        write_request(d.exec());
        // Edited again while the write was in flight: stays pending.
        d.edit_cell(0, "6");
        d.edit_cell(2, "8");
        read_request(d.on_write_result(ok_write()));
        d.on_read_result(regs(&[5, 70, 80]));
        assert_eq!(values(&d), vec![Some(6), Some(70), Some(8)]);
        assert_eq!(edited(&d), vec![0, 2]);
    }

    #[test]
    fn m6_custom_writes_are_not_read_back() {
        let mut d = holding("0", "2");
        d.update(|f| {
            f.custom_fc_mode = true;
            f.custom_fc_value = "0x6A".into();
            f.custom_direction = Direction::Write;
        });
        d.edit_cell(0, "1");
        let w = write_request(d.exec());
        assert_eq!(w.function_code, 0x6a);
        assert_eq!(w.values, WriteValues::Words(vec![1]));
        assert_eq!(d.on_write_result(ok_write()), None);
        assert!(!d.sending());
    }

    #[test]
    fn m6_read_back_failure_is_reported() {
        let mut d = holding("0", "2");
        set_fc(&mut d, "16");
        d.edit_cell(0, "5");
        write_request(d.exec());
        read_request(d.on_write_result(ok_write()));
        d.on_read_result(regs(&[5]));
        assert_eq!(
            d.operation_error.as_deref(),
            Some("Write succeeded; read-back failed: Device returned 1 values for a request of 2")
        );
    }

    // M-7 ----------------------------------------------------------------------

    #[test]
    fn m7_partial_write_failure_reports_runs_and_pending_cells() {
        let mut d = holding("0", "10");
        set_fc(&mut d, "16");
        d.edit_cell(0, "1");
        d.edit_cell(1, "2");
        d.edit_cell(4, "5");
        d.edit_cell(7, "8");
        write_request(d.exec());
        // Cell 1 changes while its run is in flight: it must stay pending.
        d.edit_cell(1, "20");
        write_request(d.on_write_result(ok_write()));
        let err = Error::Exception {
            function_code: 0x10,
            code: 2,
        };
        assert_eq!(d.on_write_result(Err(err.clone())), None);
        let want = format!("{err} (wrote 0\u{2013}1; 2 edited cells still pending)");
        assert_eq!(d.operation_error, Some(format!("Write failed: {want}")));
        assert_eq!(last_log(&d).detail.as_deref(), Some(want.as_str()));
        assert_eq!(edited(&d), vec![1, 4, 7]);
    }

    #[test]
    fn m7_failure_on_the_first_run_is_the_plain_error() {
        let mut d = holding("0", "10");
        set_fc(&mut d, "16");
        d.edit_cell(0, "1");
        write_request(d.exec());
        d.on_write_result(Err(Error::Failed("Response timeout".into())));
        assert_eq!(
            d.operation_error.as_deref(),
            Some("Write failed: Response timeout")
        );
        assert_eq!(edited(&d), vec![0]);
    }

    // M-8 ----------------------------------------------------------------------

    #[test]
    fn m8_uncertain_broadcast_keeps_edits_and_stops_remaining_runs() {
        let mut d = broadcast();
        d.edit_cell(2, "3");
        d.set_broadcast_confirmed(true);
        write_request(d.exec());
        let sent = WriteOutcome {
            broadcast: true,
            uncertain: None,
        };
        let second = write_request(d.on_write_result(Ok(sent)));
        assert_eq!(second.address, 2);
        let uncertain = WriteOutcome {
            broadcast: true,
            uncertain: Some("flush failed".into()),
        };
        assert_eq!(d.on_write_result(Ok(uncertain)), None, "nothing more sent");
        let msg = "Broadcast to 2 may have reached the devices. Its edits stay pending; \
                   Exec again only to broadcast them a second time (sent 0 first). \
                   Reason: flush failed";
        assert_eq!(d.operation_error.as_deref(), Some(msg));
        let row = last_log(&d);
        assert_eq!(row.msg, "Broadcast may have been sent");
        assert_eq!(row.detail.as_deref(), Some(msg));
        assert_eq!(edited(&d), vec![2], "the uncertain run stays pending");
        assert!(!d.sending());
        assert!(!d.broadcast_confirmed());
    }

    // M-9 ----------------------------------------------------------------------

    #[test]
    fn m9_copy_selection_as_tsv_skipping_unread() {
        let vals = [Some(1), None, Some(3), Some(0xffff)];
        assert_eq!(
            copy_tsv(&vals, 3, 0, DataFormat::Uint16),
            ("1\t3\t65535".into(), 3, 1)
        );
        assert_eq!(
            copy_tsv(&vals, 0, 3, DataFormat::Hex).0,
            "0x0001\t0x0003\t0xFFFF"
        );
        // 32-bit formats copy by pairs, from even indices only.
        assert_eq!(
            copy_tsv(&vals, 0, 3, DataFormat::Uint32),
            ("262143".into(), 1, 1)
        );

        let mut d = holding("0", "4");
        read_in(&mut d, &[1, 2, 3, 4]);
        assert_eq!(d.copy_selection(), None, "nothing selected");
        d.select_start(1);
        d.select_extend(2);
        d.select_end();
        d.select_extend(3);
        assert_eq!(d.selection(), Some((1, 2)), "drag ended");
        assert_eq!(d.copy_selection().as_deref(), Some("2\t3"));
        assert_eq!(last_log(&d).msg, "Copied 2 items");
        d.update(|f| f.count_param = "6".into());
        assert_eq!(d.selection(), None, "a range change clears the selection");
        d.select_start(3);
        d.select_extend(5);
        assert_eq!(d.copy_selection().as_deref(), Some("4"));
        assert_eq!(last_log(&d).msg, "Copied 1 items (2 unread skipped)");
    }

    // M-10 ---------------------------------------------------------------------

    #[test]
    fn m10_pair_with_second_register_out_of_range_is_locked() {
        let mut d = holding("0", "3");
        d.update(|f| f.data_format = DataFormat::Uint32);
        assert!(!d.cell_locked(0));
        assert!(d.cell_locked(2));
        assert!(!d.edit_cell(2, "1"));
        assert!(d.edit_cell(0, "65538"));
        assert_eq!(values(&d)[..2], [Some(1), Some(2)]);
        assert_eq!(edited(&d), vec![0, 1]);
    }

    // M-11 ---------------------------------------------------------------------

    #[test]
    fn m11_grid_is_read_only_during_auto_read() {
        let mut d = holding("0", "2");
        d.toggle_auto_read();
        assert!(d.cells_read_only());
        assert!(!d.edit_cell(0, "1"));
        d.toggle_auto_read();
        assert!(d.edit_cell(0, "1"));
    }

    // M-12 ---------------------------------------------------------------------

    #[test]
    fn m12_show_raw_toggle_gates_frames() {
        let mut d = Debugger::new(&Config::default());
        d.on_frame(Dir::Tx, &[1, 3], 0);
        assert!(d.log().entries().is_empty());
        d.show_raw_log = true;
        d.on_frame(Dir::Tx, &[0x01, 0x03, 0xab], 1_700_000_000_123);
        d.on_frame(Dir::Rx, &[0x01], 1_700_000_000_124);
        let rows: Vec<_> = d.log().entries().iter().collect();
        assert_eq!(
            (rows[0].kind, rows[0].msg.as_str()),
            (LogKind::Tx, "01 03 AB")
        );
        assert!(rows[0].time.ends_with(".123"));
        assert_eq!(rows[1].kind, LogKind::Rx);
        assert!(d.config().show_raw_log, "the toggle is saved");
    }

    #[test]
    fn m12_log_keeps_the_newest_1000_rows() {
        let mut d = Debugger::new(&Config::default());
        for i in 0..1001 {
            d.sys(format!("row {i}"));
        }
        let rows = d.log().entries();
        assert_eq!(rows.len(), 1000);
        assert_eq!(rows.front().unwrap().msg, "row 1");
        assert_eq!(rows.back().unwrap().msg, "row 1000");
        d.clear_log();
        assert!(d.log().entries().is_empty());
    }

    // Supporting behaviour ------------------------------------------------------

    #[test]
    fn oversized_address_leaves_the_grid_alone() {
        let mut d = holding("0", "2");
        d.update(|f| f.address = "99999999999999999999".into());
        assert_eq!(d.grid().unwrap().start, 0);
        assert!(d.request_invalid());
        let mut d = holding("0", "2");
        d.toggle_addr_format();
        d.update(|f| f.address = "FFFFFFFFFFFFFFFFFFFF".into());
        assert_eq!(d.grid().unwrap().start, 0);
        d.update(|f| f.address = "0x7FFFFFFFFFFFFFFF".into());
        assert_eq!(d.grid().unwrap().start, 0);
        assert_eq!(d.exec(), None);
        assert!(d.operation_error.is_some());
    }

    #[test]
    fn successful_reply_after_disconnect_is_ignored() {
        let mut d = holding("0", "2");
        read_request(d.exec());
        assert_eq!(d.toggle_connection(), Some(Effect::Disconnect));
        assert_eq!(d.on_read_result(regs(&[1, 2])), None);
        assert_eq!(values(&d), vec![None, None]);
        assert!(!has_log(&d, "Read 2 items from 0"));
        assert!(!d.sending());
    }

    #[test]
    fn slave_or_custom_fc_change_during_a_read_keeps_the_cleared_grid() {
        let mut d = holding("0", "2");
        read_request(d.exec());
        d.update(|f| f.settings.slave_id = Some(2));
        d.on_read_result(regs(&[1, 2]));
        assert_eq!(values(&d), vec![None, None], "stale reply not applied");

        let mut d = holding("0", "2");
        d.update(|f| {
            f.custom_fc_mode = true;
            f.custom_fc_value = "0x41".into();
        });
        read_request(d.exec());
        d.update(|f| f.custom_fc_value = "0x42".into());
        d.on_read_result(regs(&[1, 2]));
        assert_eq!(values(&d), vec![None, None]);
        assert!(d.grid().unwrap().source.is_none());
    }

    #[test]
    fn disconnect_during_a_multi_run_write_or_read_back() {
        let mut d = holding("0", "10");
        set_fc(&mut d, "16");
        d.edit_cell(0, "1");
        d.edit_cell(5, "2");
        write_request(d.exec());
        assert_eq!(d.toggle_connection(), Some(Effect::Disconnect));
        // The first run's reply arrives; the second run still goes to the
        // client (as in the TS), which fails it as cancelled.
        let second = write_request(d.on_write_result(ok_write()));
        assert_eq!(second.address, 5);
        assert_eq!(d.on_write_result(Err(Error::Cancelled)), None);
        assert_eq!(edited(&d), vec![5]);
        assert!(!d.sending());

        // The last run completes while disconnecting: no read-back.
        let mut d = holding("0", "10");
        set_fc(&mut d, "16");
        d.edit_cell(0, "1");
        write_request(d.exec());
        d.toggle_connection();
        assert_eq!(d.on_write_result(ok_write()), None);
        assert!(!d.sending());

        // Disconnect during the read-back: its reply is ignored.
        let mut d = holding("0", "2");
        set_fc(&mut d, "16");
        d.edit_cell(0, "1");
        write_request(d.exec());
        read_request(d.on_write_result(ok_write()));
        d.toggle_connection();
        d.on_read_result(regs(&[9, 9]));
        assert_eq!(values(&d), vec![Some(1), None]);
        assert_eq!(d.operation_error, None);
        assert!(!d.sending());
    }

    #[test]
    fn unexpected_write_result_leaves_busy_alone() {
        let mut d = holding("0", "2");
        read_request(d.exec());
        assert_eq!(d.on_write_result(ok_write()), None);
        assert!(d.sending(), "the read is still in flight");
    }

    #[test]
    fn read_replaces_grid_discards_edits_and_sets_source() {
        let mut d = holding("0", "2");
        d.edit_cell(0, "9");
        read_in(&mut d, &[1, 2]);
        assert_eq!(values(&d), vec![Some(1), Some(2)]);
        assert!(has_log(&d, "Discarded 1 pending edits"));
        assert_eq!(last_log(&d).msg, "Read 2 items from 0");
        assert_eq!(d.grid().unwrap().source.unwrap().fc, 3);
    }

    #[test]
    fn late_read_never_replaces_newer_edits() {
        let mut d = holding("0", "2");
        read_request(d.exec());
        d.edit_cell(0, "9");
        d.on_read_result(regs(&[1, 2]));
        assert_eq!(values(&d), vec![Some(9), None]);
        assert_eq!(edited(&d), vec![0]);
    }

    #[test]
    fn short_reply_and_rtu_broadcast_read_fail() {
        let mut d = holding("0", "2");
        read_request(d.exec());
        d.on_read_result(regs(&[1]));
        assert_eq!(
            d.operation_error.as_deref(),
            Some("Read failed: Device returned 1 values for a request of 2")
        );
        let mut d = holding("0", "2");
        d.update(|f| f.settings.slave_id = Some(0));
        assert!(d.request_invalid());
        assert_eq!(d.start_read(false), None);
        assert_eq!(
            d.operation_error.as_deref(),
            Some(format!("Read failed: {RTU_BROADCAST_READ}").as_str())
        );
    }

    #[test]
    fn address_base_and_radix_toggle() {
        let mut d = holding("10", "2");
        d.set_addr_base(1);
        assert_eq!(d.wire_address(), Some(9));
        assert_eq!(
            last_log(&d).msg,
            "Address base changed: Address 10 now means wire 9"
        );
        assert_eq!(d.grid().unwrap().start, 9);
        d.toggle_addr_format();
        assert_eq!(d.form().address, "A");
        assert_eq!(d.addr_format(), AddressFormat::Hex);
        d.toggle_addr_format();
        assert_eq!(d.form().address, "10");
        d.update(|f| f.address = "zz".into());
        d.toggle_addr_format();
        assert_eq!(d.form().address, "0");
        assert_eq!(js_parse_int("0x1Fg", 16), Some(31));
        assert_eq!(js_parse_int("1e3", 10), Some(1));
    }

    #[test]
    fn config_round_trips_and_custom_direction_starts_as_read() {
        let c = Config {
            custom_fc_mode: true,
            custom_fc_value: "0x6A".into(),
            theme: Theme::Dark,
            ..Config::default()
        };
        let mut d = Debugger::new(&c);
        d.update(|f| f.custom_direction = Direction::Write);
        let saved = d.config();
        assert_eq!(saved, c);
        assert_eq!(
            Debugger::new(&saved).form().custom_direction,
            Direction::Read
        );
    }
}
