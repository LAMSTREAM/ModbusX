//! Modbus TCP (MBAP) framing and transaction-id matching.
//!
//! Follows the TCP branch of `rawTransaction` in the Electron build's
//! `src/modbus/modbus-raw.ts`: a reply with another transaction id is a late
//! reply to an earlier request and is skipped; a wrong protocol id or function
//! code is rejected.

use crate::error::Error;
use crate::frame_rtu::{Parsed, decode_pdu, malformed};
use crate::request::Expect;

const MBAP_LEN: usize = 6;

/// `[txn:u16][protocol 0:u16][length:u16][unit][pdu]`.
pub fn encode(transaction_id: u16, unit: u8, pdu: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(MBAP_LEN + 1 + pdu.len());
    frame.extend_from_slice(&transaction_id.to_be_bytes());
    frame.extend_from_slice(&[0, 0]);
    frame.extend_from_slice(&(1 + pdu.len() as u16).to_be_bytes());
    frame.push(unit);
    frame.extend_from_slice(pdu);
    frame
}

/// Interprets the bytes received so far for the request with `transaction_id`
/// and function code `fc`.
pub(crate) fn parse_reply(buf: &[u8], transaction_id: u16, fc: u8, expect: Expect) -> Parsed {
    let mut b = buf;
    loop {
        if b.len() < MBAP_LEN {
            return Parsed::Incomplete;
        }
        let word = |i: usize| u16::from_be_bytes([b[i], b[i + 1]]);
        if word(2) != 0 {
            return Parsed::Failed(malformed(fc, format!("protocol id {}", word(2))));
        }
        // The length covers unit id + PDU: at least unit + fc.
        let declared = usize::from(word(4));
        if declared < 2 {
            return Parsed::Failed(malformed(fc, format!("MBAP length {declared}")));
        }
        let total = MBAP_LEN + declared;
        if b.len() < total {
            return Parsed::Incomplete;
        }
        if word(0) != transaction_id {
            // A late reply to an earlier request: drop it and keep waiting.
            b = &b[total..];
            continue;
        }
        let pdu = &b[MBAP_LEN + 1..total];
        let reply_fc = pdu[0];
        if reply_fc & 0x7f != fc & 0x7f {
            return Parsed::Failed(malformed(
                fc,
                format!("function code 0x{reply_fc:X} in reply"),
            ));
        }
        if reply_fc & 0x80 != 0 {
            return Parsed::Failed(match pdu.get(1) {
                Some(&code) => Error::Exception {
                    function_code: fc,
                    code,
                },
                None => malformed(fc, "exception reply without an exception code"),
            });
        }
        return match decode_pdu(pdu, expect) {
            Ok(reply) => Parsed::Done(reply),
            Err(e) => Parsed::Failed(e),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame_rtu::{Reply, hex};
    use crate::request::{ReadRequest, ReadResult, WriteRequest, WriteValues, read_pdu, write_pdu};

    /// Expected bytes re-state `tcpFrame` in `src/modbus/modbus-raw.ts` (and
    /// the read/custom-write bodies of `modbus-client.ts`).
    #[test]
    fn request_frames_match_typescript() {
        let read = read_pdu(&ReadRequest {
            function_code: 3,
            address: 0,
            count: 125,
        });
        assert_eq!(
            hex(&encode(1, 1, &read)),
            "00 01 00 00 00 06 01 03 00 00 00 7D"
        );
        let custom = write_pdu(&WriteRequest {
            function_code: 0x6a,
            address: 0x7fff,
            values: WriteValues::Words(vec![5]),
        });
        assert_eq!(
            hex(&encode(0x1234, 1, &custom)),
            "12 34 00 00 00 09 01 6A 7F FF 00 01 02 00 05"
        );
    }

    #[test]
    fn skips_other_transaction_ids() {
        let late = encode(6, 1, &[0x03, 0x02, 0xAA, 0xBB]);
        let mine = encode(7, 1, &[0x03, 0x02, 0x00, 0x2A]);
        let mut buf = late.clone();
        assert_eq!(
            parse_reply(&buf, 7, 3, Expect::Registers(1)),
            Parsed::Incomplete
        );
        buf.extend_from_slice(&mine[..4]);
        assert_eq!(
            parse_reply(&buf, 7, 3, Expect::Registers(1)),
            Parsed::Incomplete
        );
        buf.extend_from_slice(&mine[4..]);
        assert_eq!(
            parse_reply(&buf, 7, 3, Expect::Registers(1)),
            Parsed::Done(Reply::Read(ReadResult::Registers(vec![42])))
        );
    }

    #[test]
    fn rejects_bad_protocol_id_and_function_code() {
        let mut bad = encode(1, 1, &[0x03, 0x02, 0, 1]);
        bad[3] = 1;
        assert_eq!(
            parse_reply(&bad, 1, 3, Expect::Registers(1)),
            Parsed::Failed(Error::failed(
                "Malformed reply for function code 0x3: protocol id 1"
            ))
        );
        let wrong_fc = encode(1, 1, &[0x04, 0x02, 0, 1]);
        assert_eq!(
            parse_reply(&wrong_fc, 1, 3, Expect::Registers(1)),
            Parsed::Failed(Error::failed(
                "Malformed reply for function code 0x3: function code 0x4 in reply"
            ))
        );
        let short_len = [0, 1, 0, 0, 0, 1, 1];
        assert!(matches!(
            parse_reply(&short_len, 1, 3, Expect::Registers(1)),
            Parsed::Failed(_)
        ));
    }

    #[test]
    fn parses_exceptions_and_write_acks() {
        let exc = encode(9, 1, &[0x83, 0x02]);
        assert_eq!(
            parse_reply(&exc, 9, 3, Expect::Registers(1)),
            Parsed::Failed(Error::Exception {
                function_code: 3,
                code: 2
            })
        );
        let ack = encode(9, 1, &[0x10, 0, 1, 0, 2]);
        assert_eq!(
            parse_reply(&ack, 9, 0x10, Expect::WriteAck),
            Parsed::Done(Reply::Written)
        );
        let overlong = encode(9, 1, &[0x03, 0x08, 0, 1]);
        assert_eq!(
            parse_reply(&overlong, 9, 3, Expect::Registers(4)),
            Parsed::Failed(Error::failed(
                "Malformed reply for function code 0x3: byte count 8 exceeds the 2 data bytes received"
            ))
        );
    }
}
