//! Byte transports: serial port and TCP socket.
//!
//! `Link` is the crate's only internal trait. It exists so the client can be
//! driven by a scripted `MockLink` in unit tests.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::request::{LinkSettings, Parity, SerialSettings};

/// A blocking byte transport owned by the client's worker thread.
pub(crate) trait Link: Send {
    /// Writes some of `data`, waiting at most `timeout`; returns how many bytes
    /// the transport took. A short count is not an error.
    fn write(&mut self, data: &[u8], timeout: Duration) -> io::Result<usize>;
    /// Waits until the written bytes have left the host.
    fn flush(&mut self) -> io::Result<()>;
    /// Reads what is available, waiting at most `timeout` for the first byte.
    /// `Ok(0)` means nothing arrived in time; a closed peer is an error.
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize>;
    /// Bytes waiting to be read. An error means the link is gone.
    fn bytes_available(&mut self) -> io::Result<usize>;
    /// Discards unread input.
    #[allow(dead_code)]
    fn clear_input(&mut self) -> io::Result<()>;
}

/// Opens a link. Serial opens are unbounded in the OS, so the caller runs this
/// on a helper thread and enforces its own deadline; `connect_timeout` bounds
/// the TCP handshake.
pub(crate) fn open(
    settings: &LinkSettings,
    connect_timeout: Duration,
) -> io::Result<Box<dyn Link>> {
    match settings {
        LinkSettings::Rtu(serial) => Ok(Box::new(SerialLink::open(serial)?)),
        LinkSettings::Tcp { host, port } => {
            let addrs = (host.as_str(), *port as u16).to_socket_addrs()?;
            let mut last = io::Error::new(io::ErrorKind::NotFound, format!("{host}: no address"));
            for addr in addrs {
                match TcpStream::connect_timeout(&addr, connect_timeout) {
                    Ok(stream) => {
                        stream.set_nodelay(true)?;
                        return Ok(Box::new(TcpLink { stream }));
                    }
                    Err(e) => last = e,
                }
            }
            Err(last)
        }
    }
}

pub(crate) struct SerialLink {
    port: Box<dyn serialport::SerialPort>,
    timeout: Duration,
}

/// Maps the settings onto `serialport`'s builder types.
pub(crate) fn serial_params(
    s: &SerialSettings,
) -> (
    serialport::DataBits,
    serialport::Parity,
    serialport::StopBits,
) {
    let data_bits = if s.data_bits == 7 {
        serialport::DataBits::Seven
    } else {
        serialport::DataBits::Eight
    };
    let parity = match s.parity {
        Parity::None => serialport::Parity::None,
        Parity::Even => serialport::Parity::Even,
        Parity::Odd => serialport::Parity::Odd,
    };
    let stop_bits = if s.stop_bits == 2 {
        serialport::StopBits::Two
    } else {
        serialport::StopBits::One
    };
    (data_bits, parity, stop_bits)
}

impl SerialLink {
    fn open(s: &SerialSettings) -> io::Result<Self> {
        let (data_bits, parity, stop_bits) = serial_params(s);
        let timeout = Duration::from_millis(50);
        let port = serialport::new(&s.port, s.baud_rate)
            .data_bits(data_bits)
            .parity(parity)
            .stop_bits(stop_bits)
            .timeout(timeout)
            .open()
            .map_err(|e| {
                let e = io::Error::from(e);
                io::Error::new(e.kind(), format!("Opening {}: {e}", s.port))
            })?;
        Ok(SerialLink { port, timeout })
    }

    fn set_timeout(&mut self, timeout: Duration) -> io::Result<()> {
        let timeout = timeout.max(Duration::from_millis(1));
        if timeout != self.timeout {
            self.port.set_timeout(timeout)?;
            self.timeout = timeout;
        }
        Ok(())
    }
}

impl Link for SerialLink {
    fn write(&mut self, data: &[u8], timeout: Duration) -> io::Result<usize> {
        self.set_timeout(timeout)?;
        self.port.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.port.flush()
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        self.set_timeout(timeout)?;
        match self.port.read(buf) {
            Ok(n) => Ok(n),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(0),
            Err(e) => Err(e),
        }
    }

    fn bytes_available(&mut self) -> io::Result<usize> {
        // An unplugged adapter reports NoDevice here within one poll (Phase 0).
        Ok(self.port.bytes_to_read()? as usize)
    }

    fn clear_input(&mut self) -> io::Result<()> {
        Ok(self.port.clear(serialport::ClearBuffer::Input)?)
    }
}

pub(crate) struct TcpLink {
    stream: TcpStream,
}

fn closed() -> io::Error {
    io::Error::new(
        io::ErrorKind::ConnectionAborted,
        "the connection was closed",
    )
}

impl Link for TcpLink {
    fn write(&mut self, data: &[u8], timeout: Duration) -> io::Result<usize> {
        self.stream
            .set_write_timeout(Some(timeout.max(Duration::from_millis(1))))?;
        self.stream.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        self.stream
            .set_read_timeout(Some(timeout.max(Duration::from_millis(1))))?;
        match self.stream.read(buf) {
            Ok(0) => Err(closed()),
            Ok(n) => Ok(n),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Ok(0)
            }
            Err(e) => Err(e),
        }
    }

    fn bytes_available(&mut self) -> io::Result<usize> {
        // A non-blocking peek: 0 bytes means the peer closed the socket.
        self.stream.set_nonblocking(true)?;
        let mut buf = [0u8; 256];
        let result = self.stream.peek(&mut buf);
        self.stream.set_nonblocking(false)?;
        match result {
            Ok(0) => Err(closed()),
            Ok(n) => Ok(n),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(0),
            Err(e) => Err(e),
        }
    }

    fn clear_input(&mut self) -> io::Result<()> {
        let mut buf = [0u8; 256];
        while self.bytes_available()? > 0 && self.stream.read(&mut buf)? > 0 {}
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod mock {
    //! A scripted link for client tests.

    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    pub(crate) type Responder = Box<dyn FnMut(&[u8]) -> Vec<u8> + Send>;

    #[derive(Default)]
    pub(crate) struct MockState {
        /// Bytes waiting to be read.
        pub rx: VecDeque<u8>,
        /// Every byte the link took, in order.
        pub written: Vec<u8>,
        /// Called with each accepted write; its bytes are queued as the reply.
        pub responder: Option<Responder>,
        /// Take at most this many more bytes, then fail every write.
        pub write_limit: Option<usize>,
        pub fail_flush: bool,
        /// Writes fail as if the device were unplugged (`BrokenPipe`).
        pub write_gone: bool,
        /// The line never goes quiet: every read returns bytes.
        pub stream: bool,
        /// `bytes_available` and reads fail: the device is gone.
        pub dead: bool,
    }

    #[derive(Clone, Default)]
    pub(crate) struct MockLink(pub Arc<Mutex<MockState>>);

    impl MockLink {
        pub(crate) fn state(&self) -> std::sync::MutexGuard<'_, MockState> {
            self.0.lock().unwrap()
        }
    }

    fn gone() -> io::Error {
        io::Error::new(io::ErrorKind::NotConnected, "device removed")
    }

    impl Link for MockLink {
        fn write(&mut self, data: &[u8], _timeout: Duration) -> io::Result<usize> {
            let mut s = self.state();
            if s.write_gone {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "device removed"));
            }
            let take = match s.write_limit {
                Some(0) => return Err(io::Error::other("write failed")),
                Some(limit) => {
                    s.write_limit = Some(limit.saturating_sub(data.len()));
                    limit.min(data.len())
                }
                None => data.len(),
            };
            s.written.extend_from_slice(&data[..take]);
            if let Some(mut responder) = s.responder.take() {
                let reply = responder(&data[..take]);
                s.rx.extend(reply);
                s.responder = Some(responder);
            }
            Ok(take)
        }

        fn flush(&mut self) -> io::Result<()> {
            if self.state().fail_flush {
                return Err(io::Error::other("flush failed"));
            }
            Ok(())
        }

        fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
            let end = Instant::now() + timeout;
            loop {
                {
                    let mut s = self.state();
                    if s.dead {
                        return Err(gone());
                    }
                    if s.stream {
                        drop(s);
                        std::thread::sleep(Duration::from_millis(1));
                        let n = buf.len().min(4);
                        buf[..n].fill(0x55);
                        return Ok(n);
                    }
                    if !s.rx.is_empty() {
                        let n = buf.len().min(s.rx.len());
                        for b in buf.iter_mut().take(n) {
                            *b = s.rx.pop_front().unwrap();
                        }
                        return Ok(n);
                    }
                }
                if Instant::now() >= end {
                    return Ok(0);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        fn bytes_available(&mut self) -> io::Result<usize> {
            let s = self.state();
            if s.dead {
                return Err(gone());
            }
            Ok(if s.stream { 4 } else { s.rx.len() })
        }

        fn clear_input(&mut self) -> io::Result<()> {
            self.state().rx.clear();
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_parameter_mapping() {
        let mut s = SerialSettings {
            port: "COM5".into(),
            baud_rate: 250000,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
        };
        assert_eq!(
            serial_params(&s),
            (
                serialport::DataBits::Eight,
                serialport::Parity::None,
                serialport::StopBits::One
            )
        );
        s.data_bits = 7;
        s.parity = Parity::Even;
        s.stop_bits = 2;
        assert_eq!(
            serial_params(&s),
            (
                serialport::DataBits::Seven,
                serialport::Parity::Even,
                serialport::StopBits::Two
            )
        );
        s.parity = Parity::Odd;
        assert_eq!(serial_params(&s).1, serialport::Parity::Odd);
    }
}
