//! Modbus RTU framing: CRC16, request frames and reply parsing.
//!
//! Reply parsing follows `rawTransaction` in the Electron build's
//! `src/modbus/modbus-raw.ts`: an exact adapter echo of the request is
//! skipped, a 5-byte exception frame is recognised first, register and bit
//! replies state their own length, and anything that never forms a frame is
//! reported as malformed once the line has been quiet for the idle gap.

use crate::error::Error;
use crate::request::Expect;

/// Minimum RTU reply: slave + fc + exception code + CRC16.
const EXCEPTION_LEN: usize = 5;
/// Standard write acknowledgement: slave + fc + address + value/quantity + CRC.
const WRITE_ACK_LEN: usize = 8;

/// Modbus CRC16 (polynomial 0xA001 reflected, initial value 0xFFFF).
///
/// The result is sent low byte first: `crc16(frame).to_le_bytes()`.
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

/// `[slave][pdu][crc lo][crc hi]`.
pub fn encode(slave: u8, pdu: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(pdu.len() + 3);
    frame.push(slave);
    frame.extend_from_slice(pdu);
    let crc = crc16(&frame);
    frame.extend_from_slice(&crc.to_le_bytes());
    frame
}

fn crc_valid(frame: &[u8]) -> bool {
    frame.len() >= 4 && {
        let (body, crc) = frame.split_at(frame.len() - 2);
        crc16(body).to_le_bytes() == crc
    }
}

/// Space-separated upper-case hex, as `bufToHex` in `modbus-raw.ts`.
pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// End-of-frame silence in ms (`defaultIdleGap` in `modbus-raw.ts`): 3.5
/// nominal 11-bit characters, with a 30 ms floor for USB-serial jitter.
pub fn idle_gap_ms(baud_rate: u32) -> u64 {
    let computed = (3.5 * 11.0 * 1000.0 / f64::from(baud_rate.max(1))).ceil() as u64;
    computed.max(30)
}

/// A decoded reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reply {
    Read(crate::request::ReadResult),
    Written,
}

/// The state of a reply buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Parsed {
    /// Wait for more bytes.
    Incomplete,
    Done(Reply),
    Failed(Error),
}

pub(crate) fn malformed(fc: u8, what: impl std::fmt::Display) -> Error {
    Error::failed(format!(
        "Malformed reply for function code 0x{fc:X}: {what}"
    ))
}

/// Decodes a reply PDU `[fc][body]` that has already passed its frame checks.
pub(crate) fn decode_pdu(pdu: &[u8], expect: Expect) -> Result<Reply, Error> {
    let fc = pdu[0];
    let byte_count = |pdu: &[u8]| -> Result<usize, Error> {
        let Some(&bc) = pdu.get(1) else {
            return Err(malformed(fc, "no byte count"));
        };
        let bc = usize::from(bc);
        if bc > pdu.len() - 2 {
            return Err(malformed(
                fc,
                format!(
                    "byte count {bc} exceeds the {} data bytes received",
                    pdu.len() - 2
                ),
            ));
        }
        Ok(bc)
    };
    let registers = |data: &[u8]| -> Reply {
        Reply::Read(crate::request::ReadResult::Registers(
            data.as_chunks::<2>()
                .0
                .iter()
                .map(|w| u16::from_be_bytes(*w))
                .collect(),
        ))
    };
    match expect {
        Expect::Bits(n) => {
            let bc = byte_count(pdu)?;
            let want = usize::from(n).div_ceil(8);
            if bc != want {
                return Err(malformed(fc, format!("byte count {bc}, expected {want}")));
            }
            let data = &pdu[2..2 + bc];
            // Padding bits in the last byte are not coils that were read.
            let bits = (0..usize::from(n))
                .map(|i| data[i / 8] & (1 << (i % 8)) != 0)
                .collect();
            Ok(Reply::Read(crate::request::ReadResult::Bits(bits)))
        }
        Expect::Registers(n) => {
            let bc = byte_count(pdu)?;
            let want = usize::from(n) * 2;
            if bc != want {
                return Err(malformed(fc, format!("byte count {bc}, expected {want}")));
            }
            Ok(registers(&pdu[2..2 + bc]))
        }
        Expect::CustomRegisters => {
            let bc = byte_count(pdu)?;
            if bc % 2 != 0 {
                return Err(malformed(
                    fc,
                    format!("odd byte count {bc} for 16-bit registers"),
                ));
            }
            Ok(registers(&pdu[2..2 + bc]))
        }
        Expect::WriteAck | Expect::CustomWrite => Ok(Reply::Written),
    }
}

/// Interprets the bytes received so far for one request.
///
/// `request` is the frame that was sent (to recognise an adapter echo);
/// `final_` is set once the line has been quiet for the idle gap, after which
/// bytes that do not form a frame are malformed rather than incomplete.
pub(crate) fn parse_reply(buf: &[u8], request: &[u8], expect: Expect, final_: bool) -> Parsed {
    let slave = request[0];
    let fc = request[1];
    let mut b = buf;
    let mut echo_stripped = false;

    // An RS-485 adapter with local echo returns the request itself first. It
    // is CRC-valid with the right slave and FC, so an exact copy is dropped.
    // Not for 0x05/0x06, whose genuine reply is an exact copy of the request;
    // a second copy from an echoing adapter is drained before the next TX.
    if !matches!(fc, 0x05 | 0x06) {
        if b.len() < request.len() && request.starts_with(b) {
            if !final_ {
                return Parsed::Incomplete;
            }
        } else if b.starts_with(request) {
            b = &b[request.len()..];
            echo_stripped = true;
        }
    }

    // Exception replies are a fixed 5 bytes; check that shape first so a
    // rejection does not have to wait out the idle gap.
    if b.len() >= EXCEPTION_LEN
        && b[0] == slave
        && b[1] == fc | 0x80
        && crc_valid(&b[..EXCEPTION_LEN])
    {
        return Parsed::Failed(Error::Exception {
            function_code: fc,
            code: b[2],
        });
    }

    let from_slave = b.len() >= 2 && b[0] == slave && b[1] == fc;
    let fixed_len = match expect {
        Expect::Bits(_) | Expect::Registers(_) | Expect::CustomRegisters if from_slave => {
            b.get(2).map(|&bc| 3 + usize::from(bc) + 2)
        }
        Expect::WriteAck if from_slave => Some(WRITE_ACK_LEN),
        _ => None,
    };
    if let Some(len) = fixed_len {
        if b.len() >= len {
            let frame = &b[..len];
            if !crc_valid(frame) {
                return Parsed::Failed(malformed(
                    fc,
                    format!("bad CRC on a {len}-byte frame ({})", hex(frame)),
                ));
            }
            return match decode_pdu(&frame[1..len - 2], expect) {
                Ok(reply) => Parsed::Done(reply),
                Err(e) => Parsed::Failed(e),
            };
        }
    } else if from_slave && expect == Expect::CustomWrite {
        // The reply shape is device-defined, so a complete reply is the
        // shortest CRC-valid prefix; checking prefixes tolerates trailing noise.
        if (EXCEPTION_LEN..=b.len()).any(|len| crc_valid(&b[..len])) {
            return Parsed::Done(Reply::Written);
        }
    }

    // Only the copy of the request has arrived; the device's reply may still
    // follow it, so leave the verdict to the response timeout.
    if echo_stripped && b.is_empty() {
        return Parsed::Incomplete;
    }
    if final_ {
        return Parsed::Failed(Error::failed(format!(
            "Malformed reply for function code 0x{fc:X}: {} bytes, no valid CRC ({})",
            b.len(),
            hex(b)
        )));
    }
    Parsed::Incomplete
}

/// True when `buf` is exactly one copy of `request` (an echo and nothing else).
pub(crate) fn only_echo(buf: &[u8], request: &[u8]) -> bool {
    buf == request
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::{ReadRequest, ReadResult, WriteRequest, WriteValues, read_pdu, write_pdu};

    fn unhex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    fn rd(fc: u32, address: u32, count: u32) -> ReadRequest {
        ReadRequest {
            function_code: fc,
            address,
            count,
        }
    }

    fn wr(fc: u32, address: u32, values: WriteValues) -> WriteRequest {
        WriteRequest {
            function_code: fc,
            address,
            values,
        }
    }

    #[test]
    fn crc16_read_holding_register_vector() {
        // Slave 1, FC03, address 0x0000, quantity 1: verified on hardware.
        let frame = [0x01, 0x03, 0x00, 0x00, 0x00, 0x01];
        assert_eq!(crc16(&frame).to_le_bytes(), [0x84, 0x0A]);
        // Hardware-verified in Phase 0: FC03 0xF040 x8 and exception 02.
        assert_eq!(
            crc16(&unhex("01 03 F0 40 00 08")).to_le_bytes(),
            [0x76, 0xD8]
        );
        assert!(crc_valid(&unhex("01 83 02 C0 F1")));
    }

    /// Expected bytes were produced by re-stating the Electron builders with
    /// modbus-serial 8.0.25's own `utils/crc16`: `rtuFrame` in
    /// `src/modbus/modbus-raw.ts`, the read body in `modbus-client.ts` `read`,
    /// the standard bodies in `modbus-client.ts` `broadcast()` (identical to
    /// modbus-serial `writeFC5/6/15/16`) and `createCustomWritePayload`.
    #[test]
    fn request_frames_match_typescript() {
        let cases: Vec<(Vec<u8>, &str)> = vec![
            (
                encode(1, &read_pdu(&rd(0x01, 0x0013, 10))),
                "01 01 00 13 00 0A 4D C8",
            ),
            (
                encode(1, &read_pdu(&rd(0x02, 0x00C4, 22))),
                "01 02 00 C4 00 16 B8 39",
            ),
            (
                encode(1, &read_pdu(&rd(0x03, 0xF040, 8))),
                "01 03 F0 40 00 08 76 D8",
            ),
            (
                encode(17, &read_pdu(&rd(0x04, 0x0008, 1))),
                "11 04 00 08 00 01 B2 98",
            ),
            (
                encode(1, &write_pdu(&wr(0x05, 0x00AC, WriteValues::Bool(true)))),
                "01 05 00 AC FF 00 4C 1B",
            ),
            (
                encode(1, &write_pdu(&wr(0x05, 0x00AC, WriteValues::Bool(false)))),
                "01 05 00 AC 00 00 0D EB",
            ),
            (
                encode(1, &write_pdu(&wr(0x06, 0x0001, WriteValues::Word(0xABCD)))),
                "01 06 00 01 AB CD 66 AF",
            ),
            (
                encode(
                    1,
                    &write_pdu(&wr(
                        0x0f,
                        0x0013,
                        WriteValues::Bools(vec![
                            true, false, true, true, false, false, true, true, true, false,
                        ]),
                    )),
                ),
                "01 0F 00 13 00 0A 02 CD 01 72 CB",
            ),
            (
                encode(
                    1,
                    &write_pdu(&wr(0x10, 0x0001, WriteValues::Words(vec![0x000A, 0x0102]))),
                ),
                "01 10 00 01 00 02 04 00 0A 01 02 92 30",
            ),
            (
                encode(1, &read_pdu(&rd(0x6a, 0x9000, 2))),
                "01 6A 90 00 00 02 B5 02",
            ),
            (
                encode(
                    1,
                    &write_pdu(&wr(
                        0x6a,
                        0x9000,
                        WriteValues::Words(vec![1, 65535, -1, -32768]),
                    )),
                ),
                "01 6A 90 00 00 04 08 00 01 FF FF FF FF 80 00 7D AE",
            ),
            (
                encode(0, &write_pdu(&wr(0x06, 0x9000, WriteValues::Word(0x1234)))),
                "00 06 90 00 12 34 A8 6C",
            ),
        ];
        for (got, want) in cases {
            assert_eq!(hex(&got), want);
        }
    }

    #[test]
    fn idle_gap_has_a_30ms_floor() {
        assert_eq!(idle_gap_ms(115200), 30);
        assert_eq!(idle_gap_ms(19200), 30);
        assert_eq!(idle_gap_ms(1200), 33);
    }

    fn req03() -> Vec<u8> {
        encode(1, &read_pdu(&rd(0x03, 0xF040, 2)))
    }

    #[test]
    fn parses_register_reply() {
        let req = req03();
        let reply = encode(1, &[0x03, 0x04, 0x41, 0x48, 0x42, 0x32]);
        assert_eq!(
            parse_reply(&reply, &req, Expect::Registers(2), false),
            Parsed::Done(Reply::Read(ReadResult::Registers(vec![0x4148, 0x4232])))
        );
        // Partial: wait for more.
        assert_eq!(
            parse_reply(&reply[..5], &req, Expect::Registers(2), false),
            Parsed::Incomplete
        );
    }

    #[test]
    fn skips_adapter_echo() {
        let req = req03();
        let reply = encode(1, &[0x03, 0x04, 0, 1, 0, 2]);
        let mut buf = req.clone();
        assert_eq!(
            parse_reply(&buf, &req, Expect::Registers(2), true),
            Parsed::Incomplete,
            "only the echo so far: leave it to the timeout"
        );
        assert_eq!(
            parse_reply(&buf[..3], &req, Expect::Registers(2), false),
            Parsed::Incomplete
        );
        buf.extend_from_slice(&reply);
        assert_eq!(
            parse_reply(&buf, &req, Expect::Registers(2), false),
            Parsed::Done(Reply::Read(ReadResult::Registers(vec![1, 2])))
        );
    }

    #[test]
    fn parses_exception_even_after_echo() {
        let req = encode(1, &read_pdu(&rd(0x03, 0x9000, 1)));
        let exc = unhex("01 83 02 C0 F1"); // captured on COM5
        let e = Parsed::Failed(Error::Exception {
            function_code: 3,
            code: 2,
        });
        assert_eq!(parse_reply(&exc, &req, Expect::Registers(1), false), e);
        let mut both = req.clone();
        both.extend_from_slice(&exc);
        assert_eq!(parse_reply(&both, &req, Expect::Registers(1), false), e);
        assert_eq!(
            e_text(&exc, &req),
            "Modbus exception 2 (Illegal data address) for function code 0x3"
        );
    }

    fn e_text(buf: &[u8], req: &[u8]) -> String {
        match parse_reply(buf, req, Expect::Registers(1), false) {
            Parsed::Failed(e) => e.to_string(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn rejects_bad_crc_and_wrong_length() {
        let req = req03();
        let mut reply = encode(1, &[0x03, 0x04, 0, 1, 0, 2]);
        *reply.last_mut().unwrap() ^= 0xff;
        match parse_reply(&reply, &req, Expect::Registers(2), false) {
            Parsed::Failed(e) => assert!(e.to_string().contains("bad CRC on a 9-byte frame")),
            other => panic!("{other:?}"),
        }
        // Valid frame, but one register where two were asked for.
        let short = encode(1, &[0x03, 0x02, 0, 1]);
        assert_eq!(
            parse_reply(&short, &req, Expect::Registers(2), false),
            Parsed::Failed(Error::failed(
                "Malformed reply for function code 0x3: byte count 2, expected 4"
            ))
        );
        // Garbage that never forms a frame: malformed only once the line is quiet.
        let junk = [0x55, 0xAA, 0x01];
        assert_eq!(
            parse_reply(&junk, &req, Expect::Registers(2), false),
            Parsed::Incomplete
        );
        assert_eq!(
            parse_reply(&junk, &req, Expect::Registers(2), true),
            Parsed::Failed(Error::failed(
                "Malformed reply for function code 0x3: 3 bytes, no valid CRC (55 AA 01)"
            ))
        );
    }

    #[test]
    fn wrong_slave_is_not_accepted() {
        let req = req03();
        let other = encode(2, &[0x03, 0x04, 0, 1, 0, 2]);
        assert_eq!(
            parse_reply(&other, &req, Expect::Registers(2), false),
            Parsed::Incomplete
        );
        assert!(matches!(
            parse_reply(&other, &req, Expect::Registers(2), true),
            Parsed::Failed(_)
        ));
    }

    #[test]
    fn parses_bits_and_drops_padding() {
        let req = encode(1, &read_pdu(&rd(0x01, 0, 10)));
        let reply = encode(1, &[0x01, 0x02, 0b1100_1101, 0b0000_0001]);
        assert_eq!(
            parse_reply(&reply, &req, Expect::Bits(10), false),
            Parsed::Done(Reply::Read(ReadResult::Bits(vec![
                true, false, true, true, false, false, true, true, true, false
            ])))
        );
    }

    #[test]
    fn write_acks() {
        let req = encode(1, &write_pdu(&wr(0x06, 1, WriteValues::Word(5))));
        // A 0x06 reply is an exact copy of the request: not mistaken for an echo.
        assert_eq!(
            parse_reply(&req, &req, Expect::WriteAck, false),
            Parsed::Done(Reply::Written)
        );
        let req16 = encode(1, &write_pdu(&wr(0x10, 1, WriteValues::Words(vec![1, 2]))));
        let ack = encode(1, &[0x10, 0, 1, 0, 2]);
        let mut buf = req16.clone();
        buf.extend_from_slice(&ack);
        assert_eq!(
            parse_reply(&buf, &req16, Expect::WriteAck, false),
            Parsed::Done(Reply::Written)
        );
        // Custom write: the device's 8-byte reply (memory: FC 0x6A format).
        let req6a = encode(
            1,
            &write_pdu(&wr(0x6a, 0x9000, WriteValues::Words(vec![1]))),
        );
        let ack6a = encode(1, &[0x6a, 0x90, 0x00, 0x00, 0x01]);
        assert_eq!(
            parse_reply(&ack6a, &req6a, Expect::CustomWrite, false),
            Parsed::Done(Reply::Written)
        );
        assert_eq!(
            parse_reply(&ack6a[..6], &req6a, Expect::CustomWrite, false),
            Parsed::Incomplete
        );
    }

    #[test]
    fn custom_read_accepts_even_byte_counts() {
        let req = encode(1, &read_pdu(&rd(0x6a, 0x9000, 2)));
        let reply = encode(1, &[0x6a, 0x02, 0x12, 0x34]);
        assert_eq!(
            parse_reply(&reply, &req, Expect::CustomRegisters, false),
            Parsed::Done(Reply::Read(ReadResult::Registers(vec![0x1234])))
        );
        let odd = encode(1, &[0x6a, 0x01, 0x12]);
        assert_eq!(
            parse_reply(&odd, &req, Expect::CustomRegisters, false),
            Parsed::Failed(Error::failed(
                "Malformed reply for function code 0x6A: odd byte count 1 for 16-bit registers"
            ))
        );
    }
}
