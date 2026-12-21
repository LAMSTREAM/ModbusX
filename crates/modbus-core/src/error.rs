//! Error type shared by the request, framing and client layers.
//!
//! Messages follow the Electron build (`src/modbus/modbus-client.ts`,
//! `modbus-raw.ts`) so the log pane reads the same.

use std::fmt;

/// Every failure a request can end in. Requests are never retried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The request or settings were refused before anything was sent.
    Invalid(String),
    /// The device answered with a Modbus exception.
    Exception { function_code: u8, code: u8 },
    /// A connect or disconnect overtook the request (fast-fail cancel).
    Cancelled,
    /// Anything else: timeout, malformed reply, I/O failure, line busy.
    Failed(String),
}

impl Error {
    pub(crate) fn failed(msg: impl Into<String>) -> Self {
        Error::Failed(msg.into())
    }
}

/// Text for a Modbus exception code, as in `modbus-raw.ts` `exceptionText`.
pub fn exception_text(code: u8) -> &'static str {
    match code {
        0x01 => "Illegal function",
        0x02 => "Illegal data address",
        0x03 => "Illegal data value",
        0x04 => "Slave device failure",
        0x05 => "Acknowledge",
        0x06 => "Slave device busy",
        0x08 => "Memory parity error",
        0x0a => "Gateway path unavailable",
        0x0b => "Gateway target failed to respond",
        _ => "Unknown exception",
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(m) | Error::Failed(m) => f.write_str(m),
            Error::Exception {
                function_code,
                code,
            } => write!(
                f,
                "Modbus exception {code} ({}) for function code 0x{function_code:X}",
                exception_text(*code)
            ),
            Error::Cancelled => f.write_str("Request cancelled"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
