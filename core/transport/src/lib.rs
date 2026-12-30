//! Moves text between us and an ELM327 adapter. It does not know what any command means.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub enum TransportError {
    Timeout,
    /// The connection ended, or an earlier failure made it unsafe to reuse. Reconnect.
    Closed,
    Io(std::io::Error),
}

pub trait Transport {
    /// Sends one command line and returns the reply text, without the `>` prompt.
    fn request(&mut self, line: &str) -> Result<String, TransportError>;
}

impl Transport for Box<dyn Transport> {
    fn request(&mut self, line: &str) -> Result<String, TransportError> {
        (**self).request(line)
    }
}

/// Connects to the simulator, or to a Wi-Fi ELM327 adapter.
pub struct TcpTransport {
    /// `None` after any failure. A late reply could otherwise be mistaken for the answer to the
    /// next command, for example a speed read as an engine temperature.
    stream: Option<TcpStream>,
    timeout: Duration,
}

impl TcpTransport {
    pub fn connect(addr: &str, timeout: Duration) -> Result<Self, TransportError> {
        let addr = addr
            .to_socket_addrs()
            .map_err(TransportError::Io)?
            .next()
            .ok_or_else(|| TransportError::Io(ErrorKind::AddrNotAvailable.into()))?;
        let stream = TcpStream::connect_timeout(&addr, timeout).map_err(from_io)?;
        stream.set_nodelay(true).map_err(from_io)?;
        Ok(Self {
            stream: Some(stream),
            timeout,
        })
    }
}

impl Transport for TcpTransport {
    fn request(&mut self, line: &str) -> Result<String, TransportError> {
        let mut stream = self.stream.take().ok_or(TransportError::Closed)?;
        let reply = exchange(&mut stream, line, self.timeout)?;
        self.stream = Some(stream);
        Ok(reply)
    }
}

fn exchange(
    stream: &mut TcpStream,
    line: &str,
    timeout: Duration,
) -> Result<String, TransportError> {
    let deadline = Instant::now() + timeout;
    stream
        .write_all(format!("{line}\r").as_bytes())
        .map_err(from_io)?;

    let mut reply = Vec::new();
    let mut chunk = [0; 256];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(TransportError::Timeout);
        }
        stream.set_read_timeout(Some(left)).map_err(from_io)?;
        let n = stream.read(&mut chunk).map_err(from_io)?;
        if n == 0 {
            return Err(TransportError::Closed);
        }
        reply.extend_from_slice(&chunk[..n]);
        if let Some(end) = reply.iter().position(|b| *b == b'>') {
            return Ok(String::from_utf8_lossy(&reply[..end]).into_owned());
        }
    }
}

fn from_io(e: std::io::Error) -> TransportError {
    match e.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => TransportError::Timeout,
        ErrorKind::ConnectionReset | ErrorKind::BrokenPipe => TransportError::Closed,
        _ => TransportError::Io(e),
    }
}
