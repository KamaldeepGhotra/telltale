//! Lets the logger drive along on the recorded real trip. Each question gets the reply that the real
//! car last gave to it at that moment.

use logger::rules::Rules;
use logger::store::Store;
use logger::{Clock, log_session};
use protocol::session::Session;
use rusqlite::Connection;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use transport::{Transport, TransportError};

const RECORDING: &str = include_str!("../../../fixtures/2026-12-29-cold-start-drive.txt");

#[derive(Clone, Default)]
struct VirtualClock(Rc<Cell<f64>>);

impl Clock for VirtualClock {
    fn now(&self) -> f64 {
        self.0.get()
    }
    fn sleep(&self, seconds: f64) {
        self.0.set(self.0.get() + seconds);
    }
}

struct RecordedCar {
    clock: VirtualClock,
    /// For each command, its replies with their times in seconds.
    replies: HashMap<&'static str, Vec<(f64, String)>>,
}

impl RecordedCar {
    fn load(clock: VirtualClock) -> Self {
        let mut replies: HashMap<_, Vec<_>> = HashMap::new();
        for line in RECORDING.lines().filter(|l| !l.starts_with('#')) {
            let fields: Vec<&str> = line.split('\t').collect();
            let time = fields[0].parse::<f64>().unwrap() / 1000.0;
            let reply = fields[2].replace("\\r", "\r");
            replies.entry(fields[1]).or_default().push((time, reply));
        }
        Self { clock, replies }
    }
}

impl Transport for RecordedCar {
    fn request(&mut self, line: &str) -> Result<String, TransportError> {
        self.clock.sleep(0.08);
        // The logger may ask for signals that were not recorded on that day.
        let Some(replies) = self.replies.get(line) else {
            return Ok("NO DATA\r\r".to_string());
        };
        let next = replies.partition_point(|(time, _)| *time <= self.clock.now());
        Ok(replies[next.saturating_sub(1)].1.clone())
    }
}

/// Distance in km between consecutive recorded speeds, without using the logger.
fn recorded_km(car: &RecordedCar) -> f64 {
    let speeds: Vec<(f64, f64)> = car.replies["010D"]
        .iter()
        .filter(|(_, reply)| reply.starts_with("410D"))
        .map(|(time, reply)| {
            (
                *time,
                f64::from(u8::from_str_radix(&reply[4..6], 16).unwrap()),
            )
        })
        .collect();
    let pairs = speeds.windows(2);
    pairs
        .map(|p| (p[1].0 - p[0].0) * (p[0].1 + p[1].1) / 7200.0)
        .sum()
}

#[test]
fn the_real_drive_becomes_one_correct_trip() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("recorded.sqlite");
    let _ = std::fs::remove_file(&path);
    let clock = VirtualClock::default();
    let car = RecordedCar::load(clock.clone());
    let true_km = recorded_km(&car);
    let mut store = Store::open(&path).unwrap();
    let trip = log_session(
        Session::new(car),
        &mut store,
        &Rules::default(),
        &clock,
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(trip.unwrap().is_some());

    // The recording first shows more than 400 rpm at 44.7 s, and the logger looks about twice per
    // second. The last answer came at 1548 s.
    let trips = store.trips().unwrap();
    assert_eq!(trips.len(), 1);
    let (start, end) = (trips[0].start_ts, trips[0].end_ts.unwrap());
    assert!((44.6..45.4).contains(&start), "{start}");
    assert!((1548.0..1553.0).contains(&end), "{end}");
    assert!(
        clock.now() - end < 5.0,
        "kept polling until {}",
        clock.now()
    );

    let km = trips[0].distance_km.unwrap();
    assert!((km / true_km - 1.0).abs() < 0.01, "{km} not {true_km}");
    let db = Connection::open(&path).unwrap();
    let alarms: i64 = db
        .query_row("SELECT COUNT(*) FROM snapshots", [], |r| r.get(0))
        .unwrap();
    assert_eq!(alarms, 0);
    println!("{trips:?}");
}
