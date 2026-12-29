//! Replays a recorded drive through the real session and decoders. The readings must not change.

use protocol::session::{CodeKind, Error, Session};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt::{Debug, Write};
use std::rc::Rc;
use transport::{Transport, TransportError};

const RECORDING: &str = include_str!("../../../fixtures/2026-12-29-cold-start-drive.txt");
const EXPECTED: &str = include_str!("../../../fixtures/2026-12-29-cold-start-drive.expected.txt");

/// The commands and replies that have not been replayed yet.
type Remaining = Rc<RefCell<VecDeque<(&'static str, String)>>>;

/// Answers each command with the recorded reply, and insists on the recorded order.
struct Replay(Remaining);

impl Transport for Replay {
    fn request(&mut self, line: &str) -> Result<String, TransportError> {
        let (command, reply) = self.0.borrow_mut().pop_front().expect("recording ended");
        assert_eq!(line, command, "the recording has a different command here");
        Ok(reply)
    }
}

fn load() -> VecDeque<(&'static str, String)> {
    let lines = RECORDING.lines().filter(|l| !l.starts_with('#'));
    lines
        .map(|line| {
            let mut fields = line.splitn(3, '\t').skip(1);
            let command = fields.next().expect("no command");
            let reply = fields.next().expect("no reply");
            (command, reply.replace("\\r", "\r").replace("\\n", "\n"))
        })
        .collect()
}

fn note<T: Debug>(out: &mut String, label: &str, answer: Result<T, Error>) {
    writeln!(out, "{label}\t{answer:?}").unwrap();
}

#[test]
fn a_recorded_drive_still_decodes_to_the_same_readings() {
    let remaining: Remaining = Rc::new(RefCell::new(load()));
    let mut car = Session::new(Replay(Rc::clone(&remaining)));
    let mut out = String::new();

    // The same questions, in the same order, as obd-live asked during the drive.
    note(&mut out, "adapter", car.initialize());
    note(&mut out, "supported", car.supported_pids());
    note(&mut out, "vin", car.vin());
    note(&mut out, "stored", car.trouble_codes(CodeKind::Stored));
    note(&mut out, "pending", car.trouble_codes(CodeKind::Pending));
    note(&mut out, "monitors", car.monitor_status());

    loop {
        let Some(command) = remaining.borrow().front().map(|(command, _)| *command) else {
            break;
        };
        if command == "ATRV" {
            note(&mut out, command, car.adapter_voltage());
            continue;
        }
        let pid = command.strip_prefix("01").expect("not a live data request");
        match car.read(u8::from_str_radix(pid, 16).unwrap()) {
            Ok(readings) => {
                for r in readings {
                    // Three decimals are finer than the smallest step of any signal here.
                    writeln!(out, "{command}\t{}\t{:.3} {}", r.signal, r.value, r.unit).unwrap();
                }
            }
            Err(e) => writeln!(out, "{command}\t{e:?}").unwrap(),
        }
    }

    if out != EXPECTED {
        let path = concat!(env!("CARGO_TARGET_TMPDIR"), "/replay-actual.txt");
        std::fs::write(path, &out).unwrap();
        let different = out.lines().zip(EXPECTED.lines()).position(|(a, b)| a != b);
        panic!("readings changed, first at line index {different:?}; compare with {path}");
    }
}
