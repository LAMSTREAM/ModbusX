//! Register value formats, address text and request checks.
//!
//! A port of the Electron build's `src/renderer/src/lib/modbus-format.ts`
//! (cited below as `fmt.ts:N`). Text that the TS parses into `NaN` is `None`
//! here; numbers too large for `i64` saturate so they still fail the range
//! checks with the same message rather than as "not a number".

/// The seven cell formats (`modbus-config.ts` `DataFormat`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataFormat {
    Bin,
    Hex,
    Uint16,
    Sint16,
    Uint32,
    Float,
    Ascii,
}

impl DataFormat {
    pub const ALL: [DataFormat; 7] = [
        DataFormat::Bin,
        DataFormat::Hex,
        DataFormat::Uint16,
        DataFormat::Sint16,
        DataFormat::Uint32,
        DataFormat::Float,
        DataFormat::Ascii,
    ];

    /// The name saved in the config and shown on the format toggle.
    pub fn as_str(self) -> &'static str {
        match self {
            DataFormat::Bin => "BIN",
            DataFormat::Hex => "HEX",
            DataFormat::Uint16 => "UINT16",
            DataFormat::Sint16 => "SINT16",
            DataFormat::Uint32 => "UINT32",
            DataFormat::Float => "FLOAT",
            DataFormat::Ascii => "ASCII",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.as_str() == name)
    }

    /// UINT32 and FLOAT occupy two consecutive registers, high word first.
    pub fn is_32bit(self) -> bool {
        matches!(self, DataFormat::Uint32 | DataFormat::Float)
    }
}

/// Radix of the Address field and the grid labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressFormat {
    Hex,
    Dec,
}

impl AddressFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            AddressFormat::Hex => "HEX",
            AddressFormat::Dec => "DEC",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "HEX" => Some(AddressFormat::Hex),
            "DEC" => Some(AddressFormat::Dec),
            _ => None,
        }
    }
}

/// Shown for a register that was never read, or a pair missing its second half.
pub const UNREAD: &str = "--";

/// Stand-in for a non-printable byte in ASCII cells. Outside 0x00-0xFF so it
/// never collides with a real byte (`fmt.ts:186`).
pub const NON_PRINTABLE: char = '\u{2219}';

/// Codes that change device state; a read must never send them.
const READ_REFUSED_CODES: [i64; 6] = [5, 6, 15, 16, 22, 23];

/// Public codes with their own request layout, refused in both directions.
const OWN_LAYOUT_CODES: [(i64, &str); 11] = [
    (0x07, "Read Exception Status"),
    (0x08, "Diagnostics"),
    (0x0b, "Get Comm Event Counter"),
    (0x0c, "Get Comm Event Log"),
    (0x11, "Report Server ID"),
    (0x14, "Read File Record"),
    (0x15, "Write File Record"),
    (0x16, "Mask Write Register"),
    (0x17, "Read/Write Multiple Registers"),
    (0x18, "Read FIFO Queue"),
    (0x2b, "Encapsulated Interface Transport"),
];

fn all_digits(s: &str, radix: u32) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_digit() || (radix == 16 && c.is_ascii_hexdigit()))
}

/// Digits already checked; too many of them saturate instead of failing.
fn parse_saturating(digits: &str, radix: u32) -> i64 {
    i64::from_str_radix(digits, radix).unwrap_or(i64::MAX)
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

/// A wire address for display, shifted by the base offset (`fmt.ts:15`).
pub fn format_address(addr: i64, fmt: AddressFormat, base: i64) -> String {
    let shown = addr + base;
    match fmt {
        AddressFormat::Hex => format!("{shown:04X}"),
        AddressFormat::Dec => shown.to_string(),
    }
}

/// What the user typed, as a wire address: the whole text must be a number
/// in the current radix (`fmt.ts:26`). May be negative (below the base).
pub fn to_wire_address(text: &str, fmt: AddressFormat, base: i64) -> Option<i64> {
    let s = text.trim();
    let n = match fmt {
        AddressFormat::Hex => {
            let body = strip_prefix_ci(s, "0x").unwrap_or(s);
            if !all_digits(body, 16) {
                return None;
            }
            parse_saturating(body, 16)
        }
        AddressFormat::Dec => {
            if !all_digits(s, 10) {
                return None;
            }
            parse_saturating(s, 10)
        }
    };
    Some(n.saturating_sub(base))
}

/// Count text: decimal digits only (`fmt.ts:37`).
pub fn parse_count(text: &str) -> Option<i64> {
    let s = text.trim();
    all_digits(s, 10).then(|| parse_saturating(s, 10))
}

/// Function code text: `0x` plus one or two hex digits, or up to three decimal
/// digits; "6A" is refused (`fmt.ts:100`).
pub fn parse_fc(input: &str) -> Option<i64> {
    let s = input.trim();
    if let Some(hex) = strip_prefix_ci(s, "0x")
        && (1..=2).contains(&hex.len())
        && all_digits(hex, 16)
    {
        return Some(parse_saturating(hex, 16));
    }
    if (1..=3).contains(&s.len()) && all_digits(s, 10) {
        return Some(parse_saturating(s, 10));
    }
    None
}

/// `0x03`-style label.
pub fn fc_hex(fc: i64) -> String {
    format!("0x{fc:02X}")
}

/// A code used against its direction, or one this app cannot frame (`fmt.ts:138`).
pub fn direction_error(fc: Option<i64>, write: bool) -> Option<String> {
    let fc = fc?;
    if let Some((_, own)) = OWN_LAYOUT_CODES.iter().find(|(c, _)| *c == fc) {
        return Some(format!(
            "{} ({own}) has its own request layout and is not supported",
            fc_hex(fc)
        ));
    }
    if !write && READ_REFUSED_CODES.contains(&fc) {
        return Some(format!("{} is a write function code", fc_hex(fc)));
    }
    if write && (1..=4).contains(&fc) {
        return Some(format!("{} is a read function code", fc_hex(fc)));
    }
    None
}

fn fc_and_address_error(
    fc: Option<i64>,
    address: Option<i64>,
    count: Option<i64>,
    write: bool,
) -> Result<(i64, i64, i64), String> {
    let Some(fc) = fc.filter(|f| (1..=0x7f).contains(f)) else {
        return Err("Invalid function code (1\u{2013}127)".into());
    };
    if let Some(e) = direction_error(Some(fc), write) {
        return Err(e);
    }
    let Some(address) = address.filter(|a| (0..=0xffff).contains(a)) else {
        let dir = if write { "Write" } else { "Read" };
        return Err(format!("{dir} address must be between 0 and 0xFFFF"));
    };
    let Some(count) = count.filter(|c| *c >= 1) else {
        return Err("Count must be a positive integer".into());
    };
    Ok((fc, address, count))
}

/// Checks for a single read (`fmt.ts:148`).
pub fn read_range_error(
    fc: Option<i64>,
    address: Option<i64>,
    count: Option<i64>,
) -> Option<String> {
    let (fc, address, count) = match fc_and_address_error(fc, address, count, false) {
        Ok(v) => v,
        Err(e) => return Some(e),
    };
    let max = if fc <= 2 { 2000 } else { 125 };
    if count > max {
        return Some(format!("Max {max} per read"));
    }
    if address + count > 0x10000 {
        return Some("Read range extends beyond 0xFFFF".into());
    }
    None
}

/// Checks before a write (`fmt.ts:163`).
pub fn write_range_error(
    fc: Option<i64>,
    address: Option<i64>,
    count: Option<i64>,
) -> Option<String> {
    let (fc, address, count) = match fc_and_address_error(fc, address, count, true) {
        Ok(v) => v,
        Err(e) => return Some(e),
    };
    let max = match fc {
        5 | 6 => 1,
        15 => 1968,
        _ => 123,
    };
    if count > max {
        return Some(format!("Max {max} per write"));
    }
    if address + count > 0x10000 {
        return Some("Write range extends beyond 0xFFFF".into());
    }
    None
}

/// Bytes as upper-case hex pairs separated by spaces (`fmt.ts:72`).
pub fn buf2hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Local wall-clock `HH:MM:SS.mmm` for a Unix time in ms (`ModbusDebugger.tsx:76`).
pub fn clock_time(at_ms: u64) -> String {
    use chrono::TimeZone as _;
    match chrono::Local.timestamp_millis_opt(at_ms as i64).single() {
        Some(t) => t.format("%H:%M:%S%.3f").to_string(),
        None => "--:--:--.---".into(),
    }
}

/// The grid header's source line: "Read 0x03 @ 12:34:56.789" (`DataMonitor.tsx:65`).
pub fn source_label(fc: i64, at_ms: u64) -> String {
    format!("Read {} @ {}", fc_hex(fc), clock_time(at_ms))
}

fn is_printable(b: u16) -> bool {
    b > 31 && b < 127
}

/// A finite f64 as JavaScript's `String(n)` writes it: shortest round-trip
/// digits, exponent form below 1e-6 and from 1e21.
fn js_number(n: f64) -> String {
    if n == 0.0 {
        return "0".into();
    }
    // `{:e}` gives the shortest round-trip digits: "-1.2345e-7".
    let sci = format!("{n:e}");
    let (mantissa, exp) = sci.split_once('e').expect("LowerExp has an exponent");
    let exp: i32 = exp.parse().expect("LowerExp exponent is an integer");
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(m) => ("-", m),
        None => ("", mantissa),
    };
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let point = exp + 1;
    let body = if k <= point && point <= 21 {
        format!("{digits}{}", "0".repeat((point - k) as usize))
    } else if 0 < point && point <= 21 {
        format!(
            "{}.{}",
            &digits[..point as usize],
            &digits[point as usize..]
        )
    } else if -6 < point && point <= 0 {
        format!("0.{}{digits}", "0".repeat((-point) as usize))
    } else {
        let tail = if k > 1 {
            format!(".{}", &digits[1..])
        } else {
            String::new()
        };
        let e = point - 1;
        let esign = if e < 0 { "-" } else { "+" };
        format!("{}{tail}e{esign}{}", &digits[..1], e.abs())
    };
    format!("{sign}{body}")
}

/// Shortest decimal text that reads back as exactly this float32 (`fmt.ts:194`).
fn format_float32(x: f32) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let wide = f64::from(x);
    let mut n = wide;
    for p in 1..=9 {
        n = to_precision(wide, p);
        if n as f32 == x {
            break;
        }
    }
    js_number(n)
}

/// `Number(x.toPrecision(p))`: `p` significant digits, a decimal tie rounded
/// away from zero as JavaScript does (Rust's `{:.*e}` rounds ties to even).
fn to_precision(x: f64, p: usize) -> f64 {
    // An f32 widened to f64 has at most 112 significant digits, so this
    // expansion is exact.
    let exact = format!("{:.150e}", x.abs());
    let (mantissa, exp) = exact.split_once('e').expect("LowerExp has an exponent");
    let mut exp: i32 = exp.parse().expect("LowerExp exponent is an integer");
    let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    let mut kept = digits[..p].to_vec();
    if digits[p] >= b'5' {
        let mut i = p;
        loop {
            if i == 0 {
                kept.insert(0, b'1');
                kept.pop();
                exp += 1;
                break;
            }
            i -= 1;
            if kept[i] == b'9' {
                kept[i] = b'0';
            } else {
                kept[i] += 1;
                break;
            }
        }
    }
    let digits = String::from_utf8(kept).expect("ASCII digits");
    let n: f64 = format!("{digits}e{}", exp - (p as i32 - 1))
        .parse()
        .expect("digits parse");
    if x < 0.0 { -n } else { n }
}

/// A cell's text (`fmt.ts:207`). `next` is the following register, needed by
/// the 32-bit formats; `None` there (unread or out of range) shows `--`.
pub fn format_value(value: Option<u16>, next: Option<u16>, format: DataFormat) -> String {
    let Some(value) = value else {
        return UNREAD.into();
    };
    if format.is_32bit() && next.is_none() {
        return UNREAD.into();
    }
    let pair = (u32::from(value) << 16) | u32::from(next.unwrap_or(0));
    match format {
        DataFormat::Hex => format!("0x{value:04X}"),
        DataFormat::Sint16 => (value as i16).to_string(),
        DataFormat::Bin => format!("{value:016b}"),
        DataFormat::Uint32 => pair.to_string(),
        DataFormat::Float => format_float32(f32::from_bits(pair)),
        DataFormat::Ascii => {
            let ch = |b: u16| {
                if is_printable(b) {
                    char::from(b as u8)
                } else {
                    NON_PRINTABLE
                }
            };
            [ch(value >> 8), ch(value & 0xff)].iter().collect()
        }
        DataFormat::Uint16 => value.to_string(),
    }
}

/// Matches `^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$` (`fmt.ts:316`).
fn is_float_literal(s: &str) -> bool {
    let s = s.strip_prefix(['+', '-']).unwrap_or(s);
    let (mantissa, exp) = match s.find(['e', 'E']) {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (s, None),
    };
    let mantissa_ok = match mantissa.split_once('.') {
        Some((int, frac)) => {
            (all_digits(int, 10) && (frac.is_empty() || all_digits(frac, 10)))
                || (int.is_empty() && all_digits(frac, 10))
        }
        None => all_digits(mantissa, 10),
    };
    let exp_ok = exp.is_none_or(|e| all_digits(e.strip_prefix(['+', '-']).unwrap_or(e), 10));
    mantissa_ok && exp_ok
}

/// The inverse of [`format_value`] (`fmt.ts:264`): one word for the 16-bit
/// formats, two (high word first) for UINT32 and FLOAT, `None` to reject the
/// edit. `prev` is the word being replaced, which ASCII needs to keep a byte
/// shown as [`NON_PRINTABLE`].
pub fn parse_value(text: &str, format: DataFormat, prev: u16) -> Option<Vec<u16>> {
    let s = text.trim();
    if s.is_empty() {
        return None;
    }
    let u16_of = |n: i64| u16::try_from(n).ok().map(|w| vec![w]);
    match format {
        DataFormat::Hex => {
            let body = strip_prefix_ci(s, "0x").unwrap_or(s);
            if !all_digits(body, 16) {
                return None;
            }
            u16_of(parse_saturating(body, 16))
        }
        DataFormat::Bin => {
            let body = strip_prefix_ci(s, "0b").unwrap_or(s);
            let bits: String = body
                .chars()
                .filter(|c| !c.is_whitespace() && *c != '_')
                .collect();
            if bits.is_empty() || bits.len() > 16 || !bits.chars().all(|c| c == '0' || c == '1') {
                return None;
            }
            u16_of(parse_saturating(&bits, 2))
        }
        DataFormat::Sint16 => {
            let digits = s.strip_prefix('-').unwrap_or(s);
            if !all_digits(digits, 10) {
                return None;
            }
            let n: i64 = s.parse().ok()?;
            if !(-32768..=32767).contains(&n) {
                return None;
            }
            Some(vec![(n as i16) as u16])
        }
        DataFormat::Ascii => {
            let chars: Vec<char> = s.chars().collect();
            if chars.len() > 2 {
                return None;
            }
            let prev_bytes = [prev >> 8, prev & 0xff];
            let mut bytes = [0u32; 2];
            for (i, p) in prev_bytes.into_iter().enumerate() {
                bytes[i] = match chars.get(i) {
                    None => 0,
                    Some(&NON_PRINTABLE) => {
                        if is_printable(p) {
                            0
                        } else {
                            u32::from(p)
                        }
                    }
                    Some(&c) => u32::from(c),
                };
            }
            if bytes.iter().any(|b| *b > 0xff) {
                return None;
            }
            Some(vec![((bytes[0] << 8) | bytes[1]) as u16])
        }
        DataFormat::Uint32 => {
            if !all_digits(s, 10) {
                return None;
            }
            let n = u32::try_from(parse_saturating(s, 10)).ok()?;
            Some(vec![(n >> 16) as u16, n as u16])
        }
        DataFormat::Float => {
            if !is_float_literal(s) {
                return None;
            }
            let x = s.parse::<f64>().ok()? as f32;
            if !x.is_finite() {
                return None;
            }
            let bits = x.to_bits();
            Some(vec![(bits >> 16) as u16, bits as u16])
        }
        DataFormat::Uint16 => {
            if !all_digits(s, 10) {
                return None;
            }
            u16_of(parse_saturating(s, 10))
        }
    }
}

/// Field checks the Connect button waits on (`fmt.ts:49`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectionFieldErrors {
    pub slave_id: Option<String>,
    pub timeout: Option<String>,
    pub port: Option<String>,
}

impl ConnectionFieldErrors {
    pub fn is_empty(&self) -> bool {
        self.slave_id.is_none() && self.timeout.is_none() && self.port.is_none()
    }

    /// The first error, for a tooltip.
    pub fn first(&self) -> Option<&str> {
        self.slave_id
            .as_deref()
            .or(self.timeout.as_deref())
            .or(self.port.as_deref())
    }
}

pub fn connection_field_errors(
    slave_id: Option<i64>,
    timeout: Option<i64>,
    tcp_port: Option<Option<i64>>,
) -> ConnectionFieldErrors {
    let in_range = |v: Option<i64>, lo: i64, hi: i64| v.is_some_and(|v| (lo..=hi).contains(&v));
    ConnectionFieldErrors {
        slave_id: (!in_range(slave_id, 0, 255)).then(|| "Slave ID must be an integer 0-255".into()),
        timeout: (!in_range(timeout, 1, 2_147_483_647))
            .then(|| "Timeout must be a whole number of at least 1 ms".into()),
        port: tcp_port
            .filter(|p| !in_range(*p, 1, 65535))
            .map(|_| "Port must be an integer 1-65535".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DataFormat::*;

    #[test]
    fn format_value_table() {
        // (value, next, format, expected), derived from fmt.ts:207-244.
        let cases: &[(Option<u16>, Option<u16>, DataFormat, &str)] = &[
            (None, Some(1), Uint16, "--"),
            (Some(1), None, Uint32, "--"),
            (Some(1), None, Float, "--"),
            (Some(1), None, Uint16, "1"),
            (Some(0xab), None, Hex, "0x00AB"),
            (Some(0xffff), None, Hex, "0xFFFF"),
            (Some(0xffff), None, Sint16, "-1"),
            (Some(0x8000), None, Sint16, "-32768"),
            (Some(32767), None, Sint16, "32767"),
            (Some(65535), None, Uint16, "65535"),
            (Some(5), None, Bin, "0000000000000101"),
            (Some(0xffff), Some(0xffff), Uint32, "4294967295"),
            (Some(1), Some(2), Uint32, "65538"),
            (Some(0x4248), Some(0x0a3d), Float, "50.01"),
            (Some(0x3f80), Some(0), Float, "1"),
            (Some(0xbfc0), Some(0), Float, "-1.5"),
            (Some(0x7fc0), Some(0), Float, "NaN"),
            (Some(0x7f80), Some(0), Float, "Infinity"),
            (Some(0xff80), Some(0), Float, "-Infinity"),
            (Some(0x8000), Some(0), Float, "0"),
            (Some(0x7f7f), Some(0xffff), Float, "3.4028235e+38"),
            (Some(0x0000), Some(0x0001), Float, "1e-45"),
            (Some(0x3dfc), Some(0xd6e9), Float, "0.12345678"),
            (Some(0x3dfc), Some(0xd6ea), Float, "0.12345679"),
            (Some(0x3727), Some(0xc5ac), Float, "0.00001"),
            // Decimal ties round away from zero, as JS toPrecision does.
            (Some(0x4a00), Some(0x0001), Float, "2097152.3"),
            (Some(0xca00), Some(0x0001), Float, "-2097152.3"),
            (Some(0x4a7f), Some(0xffff), Float, "4194303.8"),
            (Some(0x3dcc), Some(0xcccd), Float, "0.1"),
            (Some(0x33d6), Some(0xbf95), Float, "1e-7"),
            (Some(0x3fc0), Some(0x0000), Float, "1.5"),
            (Some(0x47f1), Some(0x2065), Float, "123456.79"),
            (Some(0x4148), Some(0x0000), Ascii, "AH"),
            (Some(0x4100), None, Ascii, "A\u{2219}"),
            (Some(0x7f20), None, Ascii, "\u{2219} "),
        ];
        for (v, n, f, want) in cases {
            assert_eq!(format_value(*v, *n, *f), *want, "{v:?} {n:?} {f:?}");
        }
    }

    #[test]
    fn parse_value_table() {
        let cases: &[(&str, DataFormat, u16, Option<&[u16]>)] = &[
            ("", Uint16, 0, None),
            ("  ", Uint16, 0, None),
            ("65535", Uint16, 0, Some(&[65535])),
            ("65536", Uint16, 0, None),
            ("1.5", Uint16, 0, None),
            ("-1", Uint16, 0, None),
            ("0x1F", Hex, 0, Some(&[0x1f])),
            ("1f", Hex, 0, Some(&[0x1f])),
            ("0X10000", Hex, 0, None),
            ("0xG", Hex, 0, None),
            ("0b0000_0000 0000_0101", Bin, 0, Some(&[5])),
            ("11111111111111111", Bin, 0, None),
            ("2", Bin, 0, None),
            ("-1", Sint16, 0, Some(&[0xffff])),
            ("-32768", Sint16, 0, Some(&[0x8000])),
            ("32768", Sint16, 0, None),
            ("-32769", Sint16, 0, None),
            ("4294967295", Uint32, 0, Some(&[0xffff, 0xffff])),
            ("4294967296", Uint32, 0, None),
            ("65538", Uint32, 0, Some(&[1, 2])),
            ("50.01", Float, 0, Some(&[0x4248, 0x0a3d])),
            ("-1.5", Float, 0, Some(&[0xbfc0, 0])),
            (".5", Float, 0, Some(&[0x3f00, 0])),
            ("1.", Float, 0, Some(&[0x3f80, 0])),
            ("1e3", Float, 0, Some(&[0x447a, 0])),
            ("1e39", Float, 0, None),
            ("NaN", Float, 0, None),
            ("0x10", Float, 0, None),
            ("AH", Ascii, 0, Some(&[0x4148])),
            ("A", Ascii, 0x4142, Some(&[0x4100])),
            ("ABC", Ascii, 0, None),
            ("\u{e9}", Ascii, 0, Some(&[0xe900])),
            ("\u{4e2d}", Ascii, 0, None),
            // A placeholder left in place keeps the non-printable byte it stands for.
            ("\u{2219}B", Ascii, 0x0142, Some(&[0x0142])),
            // ...but over a printable byte it means NUL.
            ("\u{2219}B", Ascii, 0x4142, Some(&[0x0042])),
        ];
        for (text, f, prev, want) in cases {
            let got = parse_value(text, *f, *prev);
            assert_eq!(got.as_deref(), *want, "{text:?} {f:?}");
        }
    }

    #[test]
    fn every_format_round_trips() {
        let pairs: &[(u16, u16)] = &[
            (0, 0),
            (1, 2),
            (0x4248, 0x0a3d),
            (0xffff, 0xffff),
            (0x8000, 1),
        ];
        for f in DataFormat::ALL {
            for &(a, b) in pairs {
                if f == Float && f32::from_bits((u32::from(a) << 16) | u32::from(b)).is_nan() {
                    continue;
                }
                let shown = format_value(Some(a), Some(b), f);
                let words = parse_value(&shown, f, a).unwrap_or_else(|| panic!("{f:?} {shown}"));
                let want: Vec<u16> = if f.is_32bit() { vec![a, b] } else { vec![a] };
                assert_eq!(words, want, "{f:?} {shown}");
            }
        }
    }

    #[test]
    fn address_text() {
        assert_eq!(format_address(0x10, AddressFormat::Hex, 0), "0010");
        assert_eq!(format_address(0xfff, AddressFormat::Hex, 1), "1000");
        assert_eq!(format_address(9, AddressFormat::Dec, 1), "10");
        assert_eq!(to_wire_address(" 10 ", AddressFormat::Dec, 1), Some(9));
        assert_eq!(to_wire_address("0", AddressFormat::Dec, 1), Some(-1));
        assert_eq!(to_wire_address("1e3", AddressFormat::Dec, 0), None);
        assert_eq!(
            to_wire_address("0xF040", AddressFormat::Hex, 0),
            Some(0xf040)
        );
        assert_eq!(to_wire_address("f040", AddressFormat::Hex, 0), Some(0xf040));
        assert_eq!(to_wire_address("12G4", AddressFormat::Hex, 0), None);
        assert_eq!(to_wire_address("0x", AddressFormat::Hex, 0), None);
        assert_eq!(to_wire_address("", AddressFormat::Dec, 0), None);
        assert_eq!(parse_count("10"), Some(10));
        assert_eq!(parse_count("1e1"), None);
        assert_eq!(parse_count("-1"), None);
    }

    #[test]
    fn parse_fc_accepts_0x6a_and_decimal_rejects_6a() {
        assert_eq!(parse_fc("0x6A"), Some(0x6a));
        assert_eq!(parse_fc("0x6a"), Some(0x6a));
        assert_eq!(parse_fc("106"), Some(106));
        assert_eq!(parse_fc(" 3 "), Some(3));
        assert_eq!(parse_fc("6A"), None);
        assert_eq!(parse_fc("0x"), None);
        assert_eq!(parse_fc("0x100"), None);
        assert_eq!(parse_fc("1000"), None);
        assert_eq!(fc_hex(0x6a), "0x6A");
    }

    #[test]
    fn range_and_direction_checks() {
        let r = |fc, a, c| read_range_error(fc, a, c);
        let w = |fc, a, c| write_range_error(fc, a, c);
        assert_eq!(
            r(None, Some(0), Some(1)).unwrap(),
            "Invalid function code (1\u{2013}127)"
        );
        assert_eq!(
            r(Some(128), Some(0), Some(1)).unwrap(),
            "Invalid function code (1\u{2013}127)"
        );
        assert_eq!(
            r(Some(6), Some(0), Some(1)).unwrap(),
            "0x06 is a write function code"
        );
        assert_eq!(
            r(Some(0x16), Some(0), Some(1)).unwrap(),
            "0x16 (Mask Write Register) has its own request layout and is not supported"
        );
        assert_eq!(
            w(Some(3), Some(0), Some(1)).unwrap(),
            "0x03 is a read function code"
        );
        assert_eq!(
            r(Some(3), Some(-1), Some(1)).unwrap(),
            "Read address must be between 0 and 0xFFFF"
        );
        assert_eq!(
            w(Some(16), None, Some(1)).unwrap(),
            "Write address must be between 0 and 0xFFFF"
        );
        assert_eq!(
            r(Some(3), Some(0), Some(0)).unwrap(),
            "Count must be a positive integer"
        );
        assert_eq!(r(Some(1), Some(0), Some(2000)), None);
        assert_eq!(
            r(Some(1), Some(0), Some(2001)).unwrap(),
            "Max 2000 per read"
        );
        assert_eq!(r(Some(3), Some(0), Some(125)), None);
        assert_eq!(
            r(Some(0x41), Some(0), Some(126)).unwrap(),
            "Max 125 per read"
        );
        assert_eq!(
            r(Some(3), Some(0xffff), Some(2)).unwrap(),
            "Read range extends beyond 0xFFFF"
        );
        assert_eq!(w(Some(5), Some(0), Some(2)).unwrap(), "Max 1 per write");
        assert_eq!(w(Some(15), Some(0), Some(1968)), None);
        assert_eq!(
            w(Some(16), Some(0), Some(124)).unwrap(),
            "Max 123 per write"
        );
        assert_eq!(
            w(Some(0x6a), Some(0xffff), Some(2)).unwrap(),
            "Write range extends beyond 0xFFFF"
        );
        assert_eq!(direction_error(Some(0x6a), true), None);
        assert_eq!(direction_error(None, true), None);
    }

    #[test]
    fn hex_dump_clock_and_source_label() {
        assert_eq!(buf2hex(&[0x01, 0x03, 0xab]), "01 03 AB");
        assert_eq!(buf2hex(&[]), "");
        let t = clock_time(1_700_000_000_123);
        assert_eq!(t.len(), 12, "{t}");
        assert!(t.ends_with(".123"), "{t}");
        assert_eq!(&t[2..3], ":");
        let label = source_label(3, 1_700_000_000_123);
        assert!(label.starts_with("Read 0x03 @ "), "{label}");
    }

    #[test]
    fn connection_field_checks() {
        let ok = connection_field_errors(Some(1), Some(1000), Some(Some(502)));
        assert!(ok.is_empty());
        let rtu = connection_field_errors(Some(0), Some(1), None);
        assert!(rtu.is_empty());
        let bad = connection_field_errors(Some(256), None, Some(Some(0)));
        assert_eq!(
            bad.slave_id.as_deref(),
            Some("Slave ID must be an integer 0-255")
        );
        assert_eq!(
            bad.timeout.as_deref(),
            Some("Timeout must be a whole number of at least 1 ms")
        );
        assert_eq!(bad.port.as_deref(), Some("Port must be an integer 1-65535"));
        assert_eq!(bad.first(), Some("Slave ID must be an integer 0-255"));
    }
}
