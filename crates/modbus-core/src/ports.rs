//! Serial port enumeration (`modbus-list-ports` in the Electron build).

use crate::error::{Error, Result};

/// One serial port, as `SerialPort.list()` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortInfo {
    pub path: String,
    pub manufacturer: Option<String>,
}

/// The serial ports present now.
pub fn list_ports() -> Result<Vec<PortInfo>> {
    let ports = serialport::available_ports()
        .map_err(|e| Error::failed(format!("Failed to list serial ports: {e}")))?;
    Ok(ports
        .into_iter()
        .map(|p| PortInfo {
            manufacturer: match p.port_type {
                serialport::SerialPortType::UsbPort(usb) => usb.manufacturer,
                _ => None,
            },
            path: p.port_name,
        })
        .collect())
}
