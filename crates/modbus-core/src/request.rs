//! Requests, connection settings and their validation.
//!
//! Every public entry point validates here first, so a bad request never puts
//! a byte on the wire. The rules and messages are those of `validateRead`,
//! `validateWrite`, `validateSlaveId`, `validateTimeout` and `validatePort` in
//! the Electron build's `src/modbus/modbus-client.ts`.

use crate::error::{Error, Result};

/// Function codes whose request PDU differs from the generic custom layouts.
/// Sending them as custom codes would misframe the request (0x08 would turn the
/// address into a diagnostics sub-function), so both directions refuse them.
const OWN_LAYOUT_CODES: &[(u32, &str)] = &[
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
/// Codes that change device state; a read must never put them on the wire.
const WRITE_ONLY_CODES: &[u32] = &[0x05, 0x06, 0x0f, 0x10, 0x16, 0x17];

pub const DEFAULT_TIMEOUT_MS: u64 = 1000;

/// A read. Wide integer types so out-of-range values can be refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRequest {
    /// 1-127; 0x01-0x04 are standard, any other allowed code is a custom read.
    pub function_code: u32,
    pub address: u32,
    pub count: u32,
}

/// What a write carries; which variant is needed depends on the function code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteValues {
    /// 0x05.
    Bool(bool),
    /// 0x06.
    Word(i64),
    /// 0x0F.
    Bools(Vec<bool>),
    /// 0x10 (0..=65535) and custom codes (-32768..=65535).
    Words(Vec<i64>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteRequest {
    /// 1-127; any allowed code other than 0x05/0x06/0x0F/0x10 is a custom write.
    pub function_code: u32,
    pub address: u32,
    pub values: WriteValues,
}

/// The result of a read: coils/inputs for 0x01/0x02, registers otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadResult {
    Bits(Vec<bool>),
    Registers(Vec<u16>),
}

/// The result of a write (`ModbusWriteResult` in the Electron build).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WriteOutcome {
    /// True for an RTU write to slave 0: sent, and no reply awaited.
    pub broadcast: bool,
    /// Broadcasts only: the frame was handed to the port but its transmission
    /// was not confirmed, so it may have reached the devices. Holds why.
    pub uncertain: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parity {
    None,
    Even,
    Odd,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerialSettings {
    pub port: String,
    /// Any positive integer.
    pub baud_rate: u32,
    /// 7 or 8.
    pub data_bits: u8,
    pub parity: Parity,
    /// 1 or 2.
    pub stop_bits: u8,
}

impl SerialSettings {
    /// Bits per character on the wire: start + data + parity + stop.
    pub fn char_bits(&self) -> u32 {
        1 + u32::from(self.data_bits)
            + u32::from(self.parity != Parity::None)
            + u32::from(self.stop_bits)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkSettings {
    Rtu(SerialSettings),
    Tcp { host: String, port: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub link: LinkSettings,
    /// 0-255. RTU slave 0 is the broadcast address.
    pub slave_id: u32,
    /// Response timeout in ms, at least 1.
    pub timeout_ms: u64,
}

pub(crate) fn fc_hex(fc: u32) -> String {
    format!("0x{fc:02X}")
}

fn invalid<T>(msg: String) -> Result<T> {
    Err(Error::Invalid(msg))
}

fn validate_function_code(fc: u32) -> Result<()> {
    if !(1..=0x7f).contains(&fc) {
        return invalid(format!("Invalid function code: {fc} (expected 1-127)"));
    }
    if let Some((_, name)) = OWN_LAYOUT_CODES.iter().find(|(c, _)| *c == fc) {
        return invalid(format!(
            "Function code {} ({name}) has its own request layout and is not supported",
            fc_hex(fc)
        ));
    }
    Ok(())
}

fn validate_address(address: u32) -> Result<()> {
    if address > 0xffff {
        return invalid(format!(
            "Invalid address: {address} (expected an integer 0-65535)"
        ));
    }
    Ok(())
}

pub fn validate_read(req: &ReadRequest) -> Result<()> {
    let fc = req.function_code;
    validate_function_code(fc)?;
    if WRITE_ONLY_CODES.contains(&fc) {
        return invalid(format!(
            "Function code {} is a write code and cannot be used for a read",
            fc_hex(fc)
        ));
    }
    validate_address(req.address)?;
    // A custom read's reply PDU is [fc][byteCount][2 bytes per register]; the
    // 253-byte PDU limit allows 125 registers, as for 0x03/0x04.
    let max = if fc <= 0x02 { 2000 } else { 125 };
    if !(1..=max).contains(&req.count) {
        return invalid(format!(
            "Invalid count: {} (expected 1-{max} for function code {})",
            req.count,
            fc_hex(fc)
        ));
    }
    if req.address + req.count > 0x10000 {
        return invalid("Read range extends beyond address 0xFFFF".into());
    }
    Ok(())
}

pub fn validate_write(req: &WriteRequest) -> Result<()> {
    let fc = req.function_code;
    validate_function_code(fc)?;
    if (0x01..=0x04).contains(&fc) {
        return invalid(format!(
            "Function code {} is a read code and cannot be used for a write",
            fc_hex(fc)
        ));
    }
    validate_address(req.address)?;

    let range_ok = |len: usize| -> Result<()> {
        if req.address as usize + len > 0x10000 {
            return invalid("Write range extends beyond address 0xFFFF".into());
        }
        Ok(())
    };
    let needs = |max: usize, what: &str| -> Result<()> {
        invalid(format!("Function code {} needs 1-{max} {what}", fc_hex(fc)))
    };
    let words_ok = |words: &[i64], min: i64, max: usize| {
        !words.is_empty()
            && words.len() <= max
            && words.iter().all(|&w| (min..=0xffff).contains(&w))
    };

    match (fc, &req.values) {
        (0x05, WriteValues::Bool(_)) => Ok(()),
        (0x05, _) => invalid("Function code 0x05 needs one boolean".into()),
        (0x06, WriteValues::Word(w)) if (0..=0xffff).contains(w) => Ok(()),
        (0x06, _) => invalid("Function code 0x06 needs one integer 0-65535".into()),
        (0x0f, WriteValues::Bools(b)) if (1..=1968).contains(&b.len()) => range_ok(b.len()),
        (0x0f, _) => needs(1968, "booleans"),
        (0x10, WriteValues::Words(w)) if words_ok(w, 0, 123) => range_ok(w.len()),
        (0x10, _) => needs(123, "integers 0-65535"),
        // The custom request PDU is [fc][address:2][count:2][byteCount:1][2 bytes
        // per word]; the 253-byte PDU limit allows 123 words, as for 0x10.
        (_, WriteValues::Words(w)) if words_ok(w, -32768, 123) => range_ok(w.len()),
        _ => needs(123, "integers -32768..65535"),
    }
}

/// Checks connection settings before the current link is touched, so a bad
/// field neither drops a working connection nor becomes a different value.
pub fn validate_settings(s: &Settings) -> Result<()> {
    if s.slave_id > 255 {
        return invalid(format!("Invalid slave ID: {} (expected 0-255)", s.slave_id));
    }
    if !(1..=2_147_483_647).contains(&s.timeout_ms) {
        return invalid(format!(
            "Invalid timeout: {} (expected an integer of at least 1 ms)",
            s.timeout_ms
        ));
    }
    match &s.link {
        LinkSettings::Tcp { host, port } => {
            if !(1..=65535).contains(port) {
                return invalid(format!("Invalid port: {port} (expected 1-65535)"));
            }
            if host.trim().is_empty() {
                return invalid("Connection failed: TCP mode requires ipAddress".into());
            }
        }
        LinkSettings::Rtu(serial) => {
            if serial.port.trim().is_empty() {
                return invalid("Connection failed: RTU mode requires serialPort".into());
            }
            if serial.baud_rate == 0 {
                return invalid("Invalid baud rate: 0 (expected a positive integer)".into());
            }
            if !matches!(serial.data_bits, 7 | 8) {
                return invalid(format!(
                    "Invalid data bits: {} (expected 7 or 8)",
                    serial.data_bits
                ));
            }
            if !matches!(serial.stop_bits, 1 | 2) {
                return invalid(format!(
                    "Invalid stop bits: {} (expected 1 or 2)",
                    serial.stop_bits
                ));
            }
        }
    }
    Ok(())
}

fn push_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

/// Request PDU `[fc][body]` for a validated read. Standard and custom reads
/// share the `[address:u16][count:u16]` body (`modbus-client.ts` `read`).
pub(crate) fn read_pdu(req: &ReadRequest) -> Vec<u8> {
    let mut pdu = vec![req.function_code as u8];
    push_u16(&mut pdu, req.address as u16);
    push_u16(&mut pdu, req.count as u16);
    pdu
}

/// Request PDU `[fc][body]` for a validated write. Bodies follow
/// `modbus-client.ts` `broadcast()` (standard codes, as modbus-serial frames
/// them) and `createCustomWritePayload` (custom codes: the 0x10 layout with
/// byteCount, hardware-verified; negative values are sent as two's complement).
pub(crate) fn write_pdu(req: &WriteRequest) -> Vec<u8> {
    let fc = req.function_code as u8;
    let mut pdu = vec![fc];
    push_u16(&mut pdu, req.address as u16);
    match &req.values {
        WriteValues::Bool(on) => push_u16(&mut pdu, if *on { 0xff00 } else { 0x0000 }),
        WriteValues::Word(w) => push_u16(&mut pdu, *w as u16),
        WriteValues::Bools(bits) => {
            let n = bits.len().div_ceil(8);
            push_u16(&mut pdu, bits.len() as u16);
            pdu.push(n as u8);
            let start = pdu.len();
            pdu.resize(start + n, 0);
            for (i, _) in bits.iter().enumerate().filter(|(_, on)| **on) {
                pdu[start + i / 8] |= 1 << (i % 8);
            }
        }
        WriteValues::Words(words) => {
            push_u16(&mut pdu, words.len() as u16);
            pdu.push((words.len() * 2) as u8);
            for &w in words {
                // -32768..-1 wraps to 0x8000..0xFFFF.
                push_u16(&mut pdu, w as u16);
            }
        }
    }
    pdu
}

/// What a reply to a request must look like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Expect {
    /// 0x01/0x02: `[fc][byteCount = ceil(n/8)][bits]`.
    Bits(u16),
    /// 0x03/0x04: `[fc][byteCount = 2n][registers]`.
    Registers(u16),
    /// Custom read: `[fc][byteCount][registers]`, any even byteCount.
    CustomRegisters,
    /// 0x05/0x06/0x0F/0x10: `[fc][address][value or quantity]`, 8 bytes over RTU.
    WriteAck,
    /// Custom write: the shape is device-defined.
    CustomWrite,
}

impl Expect {
    pub(crate) fn for_read(req: &ReadRequest) -> Self {
        match req.function_code {
            0x01 | 0x02 => Expect::Bits(req.count as u16),
            0x03 | 0x04 => Expect::Registers(req.count as u16),
            _ => Expect::CustomRegisters,
        }
    }

    pub(crate) fn for_write(req: &WriteRequest) -> Self {
        match req.function_code {
            0x05 | 0x06 | 0x0f | 0x10 => Expect::WriteAck,
            _ => Expect::CustomWrite,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(fc: u32, address: u32, count: u32) -> Result<()> {
        validate_read(&ReadRequest {
            function_code: fc,
            address,
            count,
        })
    }

    fn write(fc: u32, address: u32, values: WriteValues) -> Result<()> {
        validate_write(&WriteRequest {
            function_code: fc,
            address,
            values,
        })
    }

    fn words(n: usize, v: i64) -> WriteValues {
        WriteValues::Words(vec![v; n])
    }

    #[test]
    fn read_validation_table() {
        // (fc, address, count, ok)
        let cases: &[(u32, u32, u32, bool)] = &[
            (0x01, 0, 2000, true),
            (0x01, 0, 2001, false),
            (0x02, 0, 2000, true),
            (0x02, 0, 2001, false),
            (0x03, 0, 125, true),
            (0x03, 0, 126, false),
            (0x04, 0, 125, true),
            (0x04, 0, 126, false),
            (0x6a, 0, 125, true),
            (0x6a, 0, 126, false),
            (0x03, 0, 0, false),
            (0x03, 0xffff, 1, true),
            (0x03, 0xffff, 2, false),
            (0x03, 0x10000, 1, false),
            (0x01, 0xf830, 2000, true), // ends exactly at 0x10000
            (0x01, 0xf831, 2000, false),
            (0, 0, 1, false),
            (1, 0, 1, true),
            (127, 0, 1, true),
            (128, 0, 1, false),
        ];
        for &(fc, a, n, ok) in cases {
            assert_eq!(
                read(fc, a, n).is_ok(),
                ok,
                "fc {fc:#x} addr {a:#x} count {n}"
            );
        }
    }

    #[test]
    fn reads_refuse_write_and_own_layout_codes() {
        for fc in [0x05, 0x06, 0x0f, 0x10, 0x16, 0x17] {
            let e = read(fc, 0, 1).unwrap_err();
            assert!(matches!(e, Error::Invalid(_)), "{fc:#x}");
        }
        assert_eq!(
            read(0x10, 0, 1).unwrap_err().to_string(),
            "Function code 0x10 is a write code and cannot be used for a read"
        );
        for fc in [
            0x07, 0x08, 0x0b, 0x0c, 0x11, 0x14, 0x15, 0x16, 0x17, 0x18, 0x2b,
        ] {
            assert!(read(fc, 0, 1).is_err(), "read {fc:#x}");
            assert!(write(fc, 0, words(1, 0)).is_err(), "write {fc:#x}");
        }
        assert_eq!(
            read(0x08, 0, 1).unwrap_err().to_string(),
            "Function code 0x08 (Diagnostics) has its own request layout and is not supported"
        );
    }

    #[test]
    fn write_validation_table() {
        let cases: Vec<(u32, u32, WriteValues, bool)> = vec![
            (0x05, 0, WriteValues::Bool(true), true),
            (0x05, 0, WriteValues::Word(1), false),
            (0x06, 0, WriteValues::Word(0xffff), true),
            (0x06, 0, WriteValues::Word(0x10000), false),
            (0x06, 0, WriteValues::Word(-1), false),
            (0x0f, 0, WriteValues::Bools(vec![true; 1968]), true),
            (0x0f, 0, WriteValues::Bools(vec![true; 1969]), false),
            (0x0f, 0, WriteValues::Bools(vec![]), false),
            (0x10, 0, words(123, 0xffff), true),
            (0x10, 0, words(124, 0), false),
            (0x10, 0, words(1, -1), false),
            (0x10, 0xffff, words(1, 0), true),
            (0x10, 0xffff, words(2, 0), false),
            (0x6a, 0, words(123, -32768), true),
            (0x6a, 0, words(123, 65535), true),
            (0x6a, 0, words(124, 0), false),
            (0x6a, 0, words(1, -32769), false),
            (0x6a, 0, words(1, 65536), false),
            (0x6a, 0, WriteValues::Words(vec![]), false),
            (0x6a, 0, WriteValues::Bool(true), false),
            (0x03, 0, words(1, 0), false),
            (0x01, 0, WriteValues::Bool(true), false),
            (0x10, 0x10000, words(1, 0), false),
        ];
        for (fc, a, v, ok) in cases {
            assert_eq!(
                write(fc, a, v.clone()).is_ok(),
                ok,
                "fc {fc:#x} addr {a:#x} {v:?}"
            );
        }
        assert_eq!(
            write(0x10, 0, words(124, 0)).unwrap_err().to_string(),
            "Function code 0x10 needs 1-123 integers 0-65535"
        );
        assert_eq!(
            write(0x03, 0, words(1, 0)).unwrap_err().to_string(),
            "Function code 0x03 is a read code and cannot be used for a write"
        );
    }

    fn settings(link: LinkSettings, slave_id: u32, timeout_ms: u64) -> Settings {
        Settings {
            link,
            slave_id,
            timeout_ms,
        }
    }

    fn serial(baud_rate: u32) -> LinkSettings {
        LinkSettings::Rtu(SerialSettings {
            port: "COM5".into(),
            baud_rate,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
        })
    }

    #[test]
    fn settings_validation_table() {
        let tcp = |port| LinkSettings::Tcp {
            host: "127.0.0.1".into(),
            port,
        };
        let cases = vec![
            (settings(serial(115200), 1, 1000), true),
            (settings(serial(250000), 1, 1000), true),
            (settings(serial(31250), 1, 1000), true),
            (settings(serial(1), 1, 1000), true),
            (settings(serial(0), 1, 1000), false),
            (settings(serial(9600), 255, 1), true),
            (settings(serial(9600), 256, 1), false),
            (settings(serial(9600), 0, 0), false),
            (settings(tcp(1), 1, 1000), true),
            (settings(tcp(65535), 1, 1000), true),
            (settings(tcp(0), 1, 1000), false),
            (settings(tcp(65536), 1, 1000), false),
        ];
        for (s, ok) in cases {
            assert_eq!(validate_settings(&s).is_ok(), ok, "{s:?}");
        }
        assert_eq!(
            validate_settings(&settings(serial(9600), 256, 1000))
                .unwrap_err()
                .to_string(),
            "Invalid slave ID: 256 (expected 0-255)"
        );
    }

    #[test]
    fn serial_char_bits() {
        let mut s = SerialSettings {
            port: "COM5".into(),
            baud_rate: 9600,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
        };
        assert_eq!(s.char_bits(), 10);
        s.parity = Parity::Even;
        s.stop_bits = 2;
        assert_eq!(s.char_bits(), 12);
        s.data_bits = 7;
        s.parity = Parity::Odd;
        s.stop_bits = 1;
        assert_eq!(s.char_bits(), 10);
    }
}
