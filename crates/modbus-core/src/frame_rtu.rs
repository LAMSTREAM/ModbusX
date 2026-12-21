//! Modbus RTU framing: CRC16 and ADU encode/decode.
//!
//! Only the CRC is implemented in Phase 1; framing arrives in Phase 2.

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

#[cfg(test)]
mod tests {
    use super::crc16;

    #[test]
    fn crc16_read_holding_register_vector() {
        // Slave 1, FC03, address 0x0000, quantity 1: verified on hardware.
        let frame = [0x01, 0x03, 0x00, 0x00, 0x00, 0x01];
        assert_eq!(crc16(&frame).to_le_bytes(), [0x84, 0x0A]);
    }
}
