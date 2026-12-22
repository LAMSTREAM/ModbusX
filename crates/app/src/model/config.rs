//! Persisted settings: `config.json` in the ProjectDirs config directory
//! (`com.LAMSTREAM.ModbusX-rs`).
//!
//! A port of the Electron build's `src/renderer/src/lib/modbus-config.ts`
//! (`loadConfig`/`loadSettings`) and the theme key of `hooks/useTheme.ts`.
//! Every field is checked on its own and a bad one falls back alone, so one
//! corrupt or hand-edited value never reaches the UI or the wire. The custom
//! function code's Read/Write direction is deliberately not saved.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::format::{AddressFormat, DataFormat};

pub const MAX_LOG_ENTRIES: usize = 1000;
pub const DEFAULT_AUTO_READ_INTERVAL: u64 = 1000;
/// Shortest auto-read interval accepted, in ms.
pub const MIN_AUTO_READ_INTERVAL: u64 = 50;
/// Longest timer the Electron build accepted (2^31 - 1 ms).
pub const MAX_TIMER_MS: i64 = 2_147_483_647;

pub const BAUD_RATES: [u32; 8] = [1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200];

/// One of the eight standard function codes (`modbus-config.ts:197`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionCode {
    /// Decimal, as stored in `standardFc`.
    pub value: &'static str,
    pub label: &'static str,
    pub name: &'static str,
    pub write: bool,
    /// Coil codes exchange booleans rather than 16-bit words.
    pub coil: bool,
}

const fn fc(
    value: &'static str,
    label: &'static str,
    name: &'static str,
    write: bool,
    coil: bool,
) -> FunctionCode {
    FunctionCode {
        value,
        label,
        name,
        write,
        coil,
    }
}

pub const FUNCTION_CODES: [FunctionCode; 8] = [
    fc("1", "0x01", "Read Coils", false, true),
    fc("2", "0x02", "Read Discrete Inputs", false, true),
    fc("3", "0x03", "Read Holding Registers", false, false),
    fc("4", "0x04", "Read Input Registers", false, false),
    fc("5", "0x05", "Write Single Coil", true, true),
    fc("6", "0x06", "Write Single Register", true, false),
    fc("15", "0x0F", "Write Multiple Coils", true, true),
    fc("16", "0x10", "Write Multiple Registers", true, false),
];

pub const WRITE_CODES: [i64; 4] = [5, 6, 15, 16];
pub const COIL_CODES: [i64; 4] = [1, 2, 5, 15];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Rtu,
    Tcp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parity {
    None,
    Even,
    Odd,
}

impl Parity {
    fn as_str(self) -> &'static str {
        match self {
            Parity::None => "none",
            Parity::Even => "even",
            Parity::Odd => "odd",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
    System,
}

impl Theme {
    fn as_str(self) -> &'static str {
        match self {
            Theme::Light => "light",
            Theme::Dark => "dark",
            Theme::System => "system",
        }
    }
}

/// The connection form. Numeric fields are `None` while the text in them is
/// not a number (`NaN` in the TS build, saved as `null`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionSettings {
    pub mode: Mode,
    pub slave_id: Option<i64>,
    pub timeout: Option<i64>,
    pub ip_address: String,
    pub port: Option<i64>,
    pub serial_port: String,
    pub baud_rate: Option<i64>,
    pub data_bits: u8,
    pub parity: Parity,
    pub stop_bits: u8,
}

impl Default for ConnectionSettings {
    /// `DEFAULT_SETTINGS` (`modbus-config.ts:10`).
    fn default() -> Self {
        Self {
            mode: Mode::Rtu,
            slave_id: Some(1),
            timeout: Some(1000),
            ip_address: "127.0.0.1".into(),
            port: Some(502),
            serial_port: String::new(),
            baud_rate: Some(115_200),
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub settings: ConnectionSettings,
    pub standard_fc: String,
    pub custom_fc_value: String,
    pub address: String,
    pub addr_format: AddressFormat,
    /// Display offset: labels show `wire + addr_base`. Always decimal.
    pub addr_base: i64,
    pub count_param: String,
    pub data_format: DataFormat,
    pub custom_fc_mode: bool,
    pub auto_read_interval: u64,
    pub show_raw_log: bool,
    pub theme: Theme,
}

impl Default for Config {
    /// `defaultConfig` (`modbus-config.ts:72`); the theme follows the system.
    fn default() -> Self {
        Self {
            settings: ConnectionSettings::default(),
            standard_fc: "3".into(),
            custom_fc_value: String::new(),
            address: "0".into(),
            addr_format: AddressFormat::Dec,
            addr_base: 0,
            count_param: "10".into(),
            data_format: DataFormat::Uint16,
            custom_fc_mode: false,
            auto_read_interval: DEFAULT_AUTO_READ_INTERVAL,
            show_raw_log: false,
            theme: Theme::System,
        }
    }
}

/// `Number.isInteger(v) && min <= v <= max`; `1.0` counts as an integer.
fn int(v: Option<&Value>, min: i64, max: i64) -> Option<i64> {
    let v = v?;
    let n = match v.as_i64() {
        Some(n) => n,
        None => {
            let f = v.as_f64()?;
            if f.fract() != 0.0 || f.abs() > 9.007_199_254_740_991e15 {
                return None;
            }
            f as i64
        }
    };
    (min..=max).contains(&n).then_some(n)
}

fn string(v: Option<&Value>) -> Option<String> {
    v?.as_str().map(str::to_owned)
}

/// Formats renamed after the first release (`modbus-config.ts:61`).
fn data_format(v: Option<&Value>) -> Option<DataFormat> {
    let name = match v?.as_str()? {
        "DEC_U" => "UINT16",
        "DEC_S" => "SINT16",
        other => other,
    };
    DataFormat::from_name(name)
}

/// `loadSettings` (`modbus-config.ts:93`).
fn load_settings(raw: Option<&Value>) -> ConnectionSettings {
    let d = ConnectionSettings::default();
    let empty = Map::new();
    let r = raw.and_then(Value::as_object).unwrap_or(&empty);
    let get = |k: &str| r.get(k);
    ConnectionSettings {
        mode: match get("mode").and_then(Value::as_str) {
            Some("RTU") => Mode::Rtu,
            Some("TCP") => Mode::Tcp,
            _ => d.mode,
        },
        slave_id: int(get("slaveId"), 0, 255).or(d.slave_id),
        timeout: int(get("timeout"), 1, MAX_TIMER_MS).or(d.timeout),
        ip_address: string(get("ipAddress")).unwrap_or(d.ip_address),
        port: int(get("port"), 1, 65535).or(d.port),
        serial_port: string(get("serialPort")).unwrap_or(d.serial_port),
        // The TS bound is MAX_SAFE_INTEGER; the serial layer takes a u32.
        baud_rate: int(get("baudRate"), 1, i64::from(u32::MAX)).or(d.baud_rate),
        data_bits: match int(get("dataBits"), 7, 8) {
            Some(n) => n as u8,
            None => d.data_bits,
        },
        parity: match get("parity").and_then(Value::as_str) {
            Some("none") => Parity::None,
            Some("even") => Parity::Even,
            Some("odd") => Parity::Odd,
            _ => d.parity,
        },
        stop_bits: match int(get("stopBits"), 1, 2) {
            Some(n) => n as u8,
            None => d.stop_bits,
        },
    }
}

impl Config {
    /// `<config dir>/config.json`, or `None` when the OS gives no home directory.
    pub fn default_path() -> Option<PathBuf> {
        directories::ProjectDirs::from("com", "LAMSTREAM", "ModbusX-rs")
            .map(|dirs| dirs.config_dir().join("config.json"))
    }

    /// `loadConfig` (`modbus-config.ts:115`): defaults for a missing or
    /// unreadable file, per-field fallback otherwise.
    pub fn load(path: &Path) -> Config {
        Config::load_checked(path).0
    }

    /// Like [`Config::load`], and says whether the file was there and
    /// readable, so a caller can keep a corrupt file instead of saving over it.
    pub fn load_checked(path: &Path) -> (Config, Loaded) {
        match std::fs::read(path) {
            Ok(bytes) => match std::str::from_utf8(&bytes) {
                Ok(text) if is_json_object(text) => (Config::from_json(text), Loaded::Ok),
                Ok(_) => (
                    Config::default(),
                    Loaded::Corrupt("not a JSON object".into()),
                ),
                Err(e) => (Config::default(), Loaded::Corrupt(e.to_string())),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                (Config::default(), Loaded::Missing)
            }
            Err(e) => (Config::default(), Loaded::Unreadable(e.to_string())),
        }
    }

    pub fn from_json(text: &str) -> Config {
        let config = Config::default();
        let Ok(Value::Object(p)) = serde_json::from_str::<Value>(strip_bom(text)) else {
            return config;
        };
        let get = |k: &str| p.get(k);
        let bool_or = |k: &str, d: bool| get(k).and_then(Value::as_bool).unwrap_or(d);
        Config {
            settings: load_settings(get("settings")),
            standard_fc: string(get("standardFc"))
                .filter(|v| FUNCTION_CODES.iter().any(|f| f.value == v))
                .unwrap_or(config.standard_fc),
            custom_fc_value: string(get("customFcValue")).unwrap_or(config.custom_fc_value),
            address: string(get("address")).unwrap_or(config.address),
            addr_format: get("addrFormat")
                .and_then(Value::as_str)
                .and_then(AddressFormat::from_name)
                .unwrap_or(config.addr_format),
            addr_base: int(get("addrBase"), 0, 9_007_199_254_740_991).unwrap_or(config.addr_base),
            count_param: string(get("countParam")).unwrap_or(config.count_param),
            data_format: data_format(get("dataFormat")).unwrap_or(config.data_format),
            custom_fc_mode: bool_or("customFcMode", config.custom_fc_mode),
            auto_read_interval: int(
                get("autoReadInterval"),
                MIN_AUTO_READ_INTERVAL as i64,
                MAX_TIMER_MS,
            )
            .map_or(config.auto_read_interval, |n| n as u64),
            show_raw_log: bool_or("showRawLog", config.show_raw_log),
            theme: match get("theme").and_then(Value::as_str) {
                Some("light") => Theme::Light,
                Some("dark") => Theme::Dark,
                _ => config.theme,
            },
        }
    }

    pub fn to_json(&self) -> String {
        let s = &self.settings;
        let value = json!({
            "settings": {
                "mode": match s.mode { Mode::Rtu => "RTU", Mode::Tcp => "TCP" },
                "slaveId": s.slave_id,
                "timeout": s.timeout,
                "ipAddress": s.ip_address,
                "port": s.port,
                "serialPort": s.serial_port,
                "baudRate": s.baud_rate,
                "dataBits": s.data_bits,
                "parity": s.parity.as_str(),
                "stopBits": s.stop_bits,
            },
            "standardFc": self.standard_fc,
            "customFcValue": self.custom_fc_value,
            "address": self.address,
            "addrFormat": self.addr_format.as_str(),
            "addrBase": self.addr_base,
            "countParam": self.count_param,
            "dataFormat": self.data_format.as_str(),
            "customFcMode": self.custom_fc_mode,
            "autoReadInterval": self.auto_read_interval,
            "showRawLog": self.show_raw_log,
            "theme": self.theme.as_str(),
        });
        serde_json::to_string_pretty(&value).expect("a JSON value serialises")
    }

    /// Writes `path` atomically, creating its directory: the JSON goes to
    /// `<path>.tmp`, which then replaces `path`.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = sibling(path, ".tmp");
        let result =
            std::fs::write(&tmp, self.to_json()).and_then(|()| std::fs::rename(&tmp, path));
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }
}

/// What [`Config::load_checked`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Loaded {
    Ok,
    /// No file yet: the defaults may be saved.
    Missing,
    /// The file was read, but it is not UTF-8 or not a JSON object.
    Corrupt(String),
    /// The path could not be read: locked, a directory, no permission.
    Unreadable(String),
}

/// `path` with `suffix` added to its file name.
pub fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Moves a corrupt config aside to `<path>.bad-<stamp>` so nothing saves over
/// it. Returns the new path.
pub fn quarantine(path: &Path, stamp: &str) -> std::io::Result<PathBuf> {
    let bad = sibling(path, &format!(".bad-{stamp}"));
    std::fs::rename(path, &bad)?;
    Ok(bad)
}

/// Editors on Windows may start UTF-8 files with a byte-order mark.
fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

fn is_json_object(text: &str) -> bool {
    matches!(
        serde_json::from_str::<Value>(strip_bom(text)),
        Ok(Value::Object(_))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bom_file_loads() {
        let path = temp_path("bom");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(br#"{"address":"42","theme":"dark"}"#);
        std::fs::write(&path, bytes).unwrap();
        let (config, loaded) = Config::load_checked(&path);
        assert_eq!(loaded, Loaded::Ok);
        assert_eq!(config.address, "42");
        assert_eq!(config.theme, Theme::Dark);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn corrupt_file_is_reported_and_kept_aside() {
        let path = temp_path("corrupt");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"address":"4"#).unwrap();
        let (config, loaded) = Config::load_checked(&path);
        assert!(matches!(loaded, Loaded::Corrupt(_)));
        assert_eq!(config, Config::default());
        let bad = quarantine(&path, "20261221-120000").unwrap();
        assert!(!path.exists());
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), r#"{"address":"4"#);
        // Saving now creates a fresh file and leaves the bad one alone.
        Config::default().save(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), r#"{"address":"4"#);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(&bad).unwrap();
    }

    #[test]
    fn missing_and_non_object_files() {
        let path = temp_path("kinds");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(Config::load_checked(&path).1, Loaded::Missing);
        std::fs::write(&path, "[1,2]").unwrap();
        assert!(matches!(Config::load_checked(&path).1, Loaded::Corrupt(_)));
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert!(matches!(Config::load_checked(&path).1, Loaded::Corrupt(_)));
        std::fs::remove_file(&path).unwrap();
        // A directory where the file should be cannot be read.
        std::fs::create_dir_all(&path).unwrap();
        let got = Config::load_checked(&path).1;
        assert!(matches!(got, Loaded::Unreadable(_)), "{got:?}");
        std::fs::remove_dir(&path).unwrap();
    }

    #[test]
    fn atomic_save_leaves_no_tmp() {
        let path = temp_path("atomic");
        let mut config = Config {
            address: "7".into(),
            ..Config::default()
        };
        config.save(&path).unwrap();
        config.address = "8".into();
        config.save(&path).unwrap();
        assert!(!sibling(&path, ".tmp").exists());
        assert_eq!(Config::load(&path).address, "8");
        std::fs::remove_file(&path).unwrap();
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("modbusx-rs-config-test-{}", std::process::id()))
            .join(name)
            .join("config.json")
    }

    #[test]
    fn missing_file_gives_defaults() {
        let config = Config::load(&temp_path("missing"));
        assert_eq!(config, Config::default());
        assert_eq!(config.settings.baud_rate, Some(115_200));
        assert_eq!(config.settings.mode, Mode::Rtu);
        assert_eq!(config.standard_fc, "3");
        assert_eq!(config.theme, Theme::System);
    }

    #[test]
    fn non_json_or_non_object_gives_defaults() {
        for text in ["", "garbage{", "[1,2]", "null", "42"] {
            assert_eq!(Config::from_json(text), Config::default(), "{text:?}");
        }
    }

    #[test]
    fn single_bad_field_falls_back_alone() {
        let mut saved = Config::default();
        saved.settings.mode = Mode::Tcp;
        saved.settings.port = Some(5502);
        saved.address = "100".into();
        let mut value: Value = serde_json::from_str(&saved.to_json()).unwrap();
        value["settings"]["slaveId"] = json!(300);
        value["standardFc"] = json!("0x03");
        value["autoReadInterval"] = json!(49);
        value["addrFormat"] = json!("OCT");
        let loaded = Config::from_json(&value.to_string());
        assert_eq!(loaded.settings.slave_id, Some(1));
        assert_eq!(loaded.standard_fc, "3");
        assert_eq!(loaded.auto_read_interval, 1000);
        assert_eq!(loaded.addr_format, AddressFormat::Dec);
        // Everything else survives.
        assert_eq!(loaded.settings.mode, Mode::Tcp);
        assert_eq!(loaded.settings.port, Some(5502));
        assert_eq!(loaded.address, "100");
    }

    #[test]
    fn per_field_rules_follow_load_settings() {
        let text = r#"{"settings":{"mode":"tcp","timeout":0,"port":65536,"baudRate":250000.0,
            "dataBits":9,"parity":"mark","stopBits":1.5,"ipAddress":5,"serialPort":"COM5"},
            "addrBase":-1,"customFcMode":"yes","showRawLog":true,"countParam":12}"#;
        let c = Config::from_json(text);
        let d = ConnectionSettings::default();
        assert_eq!(c.settings.mode, d.mode);
        assert_eq!(c.settings.timeout, d.timeout);
        assert_eq!(c.settings.port, d.port);
        assert_eq!(c.settings.baud_rate, Some(250_000));
        assert_eq!(c.settings.data_bits, 8);
        assert_eq!(c.settings.parity, Parity::None);
        assert_eq!(c.settings.stop_bits, 1);
        assert_eq!(c.settings.ip_address, d.ip_address);
        assert_eq!(c.settings.serial_port, "COM5");
        assert_eq!(c.addr_base, 0);
        assert!(!c.custom_fc_mode);
        assert!(c.show_raw_log);
        assert_eq!(c.count_param, "10");
    }

    #[test]
    fn nan_fields_saved_as_null_load_as_defaults() {
        let mut c = Config::default();
        c.settings.slave_id = None;
        c.settings.timeout = None;
        let loaded = Config::from_json(&c.to_json());
        assert_eq!(loaded.settings.slave_id, Some(1));
        assert_eq!(loaded.settings.timeout, Some(1000));
    }

    #[test]
    fn legacy_format_names_map_to_current() {
        let c = Config::from_json(r#"{"dataFormat":"DEC_U"}"#);
        assert_eq!(c.data_format, DataFormat::Uint16);
        let c = Config::from_json(r#"{"dataFormat":"DEC_S"}"#);
        assert_eq!(c.data_format, DataFormat::Sint16);
        let c = Config::from_json(r#"{"dataFormat":"FLOAT"}"#);
        assert_eq!(c.data_format, DataFormat::Float);
        let c = Config::from_json(r#"{"dataFormat":"DEC"}"#);
        assert_eq!(c.data_format, DataFormat::Uint16);
    }

    #[test]
    fn every_field_round_trips_through_a_file() {
        let config = Config {
            settings: ConnectionSettings {
                mode: Mode::Tcp,
                slave_id: Some(0),
                timeout: Some(250),
                ip_address: "192.0.2.7".into(),
                port: Some(5502),
                serial_port: "COM5".into(),
                baud_rate: Some(31_250),
                data_bits: 7,
                parity: Parity::Even,
                stop_bits: 2,
            },
            standard_fc: "16".into(),
            custom_fc_value: "0x6A".into(),
            address: "F040".into(),
            addr_format: AddressFormat::Hex,
            addr_base: 1,
            count_param: "8".into(),
            data_format: DataFormat::Ascii,
            custom_fc_mode: true,
            auto_read_interval: 50,
            show_raw_log: true,
            theme: Theme::Dark,
        };
        let path = temp_path("round-trip");
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path), config);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("irection"),
            "direction must not be saved: {text}"
        );
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn default_path_is_in_the_project_config_dir() {
        if let Some(path) = Config::default_path() {
            assert!(path.ends_with("config.json"));
            // Linux lowercases the project name (~/.config/modbusx-rs).
            let text = path.to_string_lossy().to_lowercase();
            assert!(text.contains("modbusx-rs"), "{path:?}");
        }
    }
}
