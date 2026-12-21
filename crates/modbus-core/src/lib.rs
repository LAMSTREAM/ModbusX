//! Modbus RTU/TCP client core for ModbusX-rs.
//!
//! No GUI dependency. One worker thread owns the serial port or socket
//! ([`Client`]); requests are validated ([`request`]), framed ([`frame_rtu`],
//! [`frame_tcp`]) and never retried. Behaviour follows the Electron build's
//! `src/modbus/` and its hardware-verified invariants.

pub mod client;
pub mod error;
pub mod frame_rtu;
pub mod frame_tcp;
mod link;
pub mod ports;
pub mod request;

pub use client::{Client, ConnState, Dir, Event, Pending};
pub use error::{Error, Result};
pub use ports::{PortInfo, list_ports};
pub use request::{
    LinkSettings, Parity, ReadRequest, ReadResult, SerialSettings, Settings, WriteOutcome,
    WriteRequest, WriteValues,
};
