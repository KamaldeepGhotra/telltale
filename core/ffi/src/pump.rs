//! Passes bytes between the logger's thread and whatever talks to the adapter.
//!
//! The logger asks a question and waits. The phone side takes the bytes to send and feeds received
//! bytes back in. Neither side needs to know how the other works.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use transport::{Transport, TransportError};

#[derive(Clone)]
pub struct Pump {
    shared: Arc<(Mutex<Buffers>, Condvar)>,
    timeout: Duration,
}

#[derive(Default)]
struct Buffers {
    outgoing: Vec<u8>,
    incoming: Vec<u8>,
    closed: bool,
}

impl Pump {
    /// `timeout` is how long to wait for a complete reply.
    pub fn new(timeout: Duration) -> Self {
        Self {
            shared: Arc::default(),
            timeout,
        }
    }

    pub fn transport(&self) -> PumpTransport {
        PumpTransport(self.clone())
    }

    /// Waits for bytes to send to the adapter. Returns `None` once the connection is over.
    pub fn next_outgoing(&self) -> Option<Vec<u8>> {
        let mut buffers = self.lock();
        loop {
            if buffers.closed {
                return None;
            }
            if !buffers.outgoing.is_empty() {
                return Some(std::mem::take(&mut buffers.outgoing));
            }
            buffers = self.shared.1.wait(buffers).expect("no thread panics here");
        }
    }

    /// Takes bytes received from the adapter, in pieces of any size.
    pub fn feed(&self, bytes: &[u8]) {
        self.lock().incoming.extend_from_slice(bytes);
        self.shared.1.notify_all();
    }

    pub fn close(&self) {
        self.lock().closed = true;
        self.shared.1.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, Buffers> {
        self.shared.0.lock().expect("no thread panics here")
    }
}

/// The logger's end of the pump.
pub struct PumpTransport(Pump);

impl Transport for PumpTransport {
    fn request(&mut self, line: &str) -> Result<String, TransportError> {
        let pump = &self.0;
        let deadline = Instant::now() + pump.timeout;
        let mut buffers = pump.lock();
        // Anything that arrived before the question cannot be its answer.
        buffers.incoming.clear();
        buffers.outgoing = format!("{line}\r").into_bytes();
        pump.shared.1.notify_all();
        loop {
            if buffers.closed {
                return Err(TransportError::Closed);
            }
            if let Some(end) = buffers.incoming.iter().position(|b| *b == b'>') {
                return Ok(String::from_utf8_lossy(&buffers.incoming[..end]).into_owned());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                // A late reply could be mistaken for the next answer, so this ends the connection.
                buffers.closed = true;
                pump.shared.1.notify_all();
                return Err(TransportError::Timeout);
            }
            let woken = pump.shared.1.wait_timeout(buffers, left);
            buffers = woken.expect("no thread panics here").0;
        }
    }
}
