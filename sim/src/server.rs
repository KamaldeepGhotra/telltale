//! Serves the fake adapter over TCP, the way Wi-Fi ELM327 adapters do.

use crate::elm::Elm327;
use crate::vehicle::{Scenario, Vehicle};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Simulated seconds per real second.
    pub speed: f64,
    /// Pause before every reply. A real adapter needs tens of milliseconds.
    pub reply_delay: Duration,
}

/// Runs until the listener fails. Every connection starts the scenario from the beginning.
pub fn serve(listener: TcpListener, scenario: Scenario, timing: Timing) -> std::io::Result<()> {
    for stream in listener.incoming() {
        let stream = stream?;
        let car = Vehicle::new(scenario.clone());
        thread::spawn(move || {
            // An error here only means that the client went away.
            let _ = talk(stream, Elm327::new(car), timing);
        });
    }
    Ok(())
}

fn talk(mut stream: TcpStream, mut elm: Elm327, timing: Timing) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    let start = Instant::now();
    let mut input = BufReader::new(stream.try_clone()?);
    let mut line = Vec::new();
    while input.read_until(b'\r', &mut line)? > 0 {
        thread::sleep(timing.reply_delay);
        elm.vehicle
            .advance_to(start.elapsed().as_secs_f64() * timing.speed);
        let text = String::from_utf8_lossy(&line);
        let reply = elm.handle(text.trim_end_matches('\r'));
        stream.write_all(reply.as_bytes())?;
        line.clear();
    }
    Ok(())
}
