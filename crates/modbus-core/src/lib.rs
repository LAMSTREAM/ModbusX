//! Modbus RTU/TCP client core for ModbusX-rs.
//!
//! This crate has no GUI dependency. Phase 1 holds the module layout only;
//! the protocol, link and client logic arrive in Phase 2.

pub mod client;
pub mod error;
pub mod frame_rtu;
pub mod frame_tcp;
pub mod link;
pub mod ports;
pub mod request;
