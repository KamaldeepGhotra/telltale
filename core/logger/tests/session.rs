//! The whole logger against a scripted car, on a virtual clock.

use logger::rules::Rules;
use logger::store::Store;
use logger::{Clock, LogError, log_session};
use protocol::session::Session;
use rusqlite::Connection;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use transport::{Transport, TransportError};

const DAY_ONE: f64 = 1_800_000_000.0;

#[derive(Clone)]
struct VirtualClock(Rc<Cell<f64>>);

impl Clock for VirtualClock {
    fn now(&self) -> f64 {
        self.0.get()
    }
    fn sleep(&self, seconds: f64) {
        self.0.set(self.0.get() + seconds);
    }
}

/// Every value is a function of the seconds since connecting.
#[derive(Clone, Copy)]
struct Script {
    /// `None` means switched off.
    rpm: fn(f64) -> Option<u16>,
    volts: fn(f64) -> f64,
    coolant_c: fn(f64) -> u8,
    pending: fn(f64) -> bool,
    connection_lost: fn(f64) -> bool,
}

const COMMUTE: Script = Script {
    rpm: |t| match t {
        t if t < 10.0 => Some(0),
        t if t < 11.0 => Some(200),
        t if t < 600.0 => Some(1500),
        _ => None,
    },
    volts: |t| match t {
        t if (10.0..10.4).contains(&t) => 9.0,
        t if t < 11.0 => 11.6,
        _ => 12.4, // as low as the real car, which must not look like "engine off"
    },
    coolant_c: |_| 90,
    pending: |_| false,
    connection_lost: |_| false,
};

struct FakeCar {
    clock: VirtualClock,
    script: Script,
    sent: Rc<RefCell<Vec<(f64, String)>>>,
}

impl Transport for FakeCar {
    fn request(&mut self, line: &str) -> Result<String, TransportError> {
        self.clock.sleep(if line == "ATRV" { 0.045 } else { 0.08 });
        let t = self.clock.now() - DAY_ONE;
        self.sent.borrow_mut().push((t, line.to_string()));
        if (self.script.connection_lost)(t) {
            return Err(TransportError::Closed);
        }
        let rpm = (self.script.rpm)(t);
        let reply = match line {
            "ATZ" => "ELM327 v2.3".to_string(),
            "ATDPN" => "6".to_string(),
            "ATRV" => format!("{:.1}V", (self.script.volts)(t)),
            _ if line.starts_with("AT") => "OK".to_string(),
            _ if rpm.is_none() => "NO DATA".to_string(),
            "0100" => "41000A180001".to_string(), // 05 07 0C 0D, next page
            "0120" => "412000000001".to_string(),
            "0140" => "414004000000".to_string(), // 46
            "0101" => "410100000000".to_string(),
            "0105" => format!("4105{:02X}", (self.script.coolant_c)(t) + 40),
            "0107" => "410780".to_string(),
            "010C" => format!("410C{:04X}", rpm.unwrap() * 4),
            "010D" => "410D24".to_string(), // 36 km/h, 10 m/s
            "0146" => "41462C".to_string(),
            "03" => "4300".to_string(),
            "07" if (self.script.pending)(t) => "47010301".to_string(),
            "07" => "4700".to_string(),
            "0902" => "014\r0:49020153494D\r1:554C415445444A\r2:45545441303031".to_string(),
            other => panic!("unexpected request {other}"),
        };
        Ok(format!("{reply}\r\r"))
    }
}

struct Logged {
    db: Connection,
    /// Seconds since connecting, and the command.
    sent: Vec<(f64, String)>,
    result: Result<Option<i64>, LogError>,
}

fn log(name: &str, script: Script) -> Logged {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("session-{name}.sqlite"));
    let _ = std::fs::remove_file(&path);
    let clock = VirtualClock(Rc::new(Cell::new(DAY_ONE)));
    let sent = Rc::default();
    let car = FakeCar {
        clock: clock.clone(),
        script,
        sent: Rc::clone(&sent),
    };
    let mut store = Store::open(&path).unwrap();
    let result = log_session(
        Session::new(car),
        &mut store,
        &Rules::default(),
        &clock,
        &AtomicBool::new(false),
        |_| {},
    );
    drop(store);
    Logged {
        db: Connection::open(&path).unwrap(),
        sent: sent.take(),
        result,
    }
}

impl Logged {
    fn number(&self, sql: &str) -> f64 {
        self.db
            .query_row(&format!("SELECT CAST(({sql}) AS REAL)"), [], |r| r.get(0))
            .unwrap()
    }
}

#[test]
fn logs_a_trip_and_stops_after_switch_off() {
    let logged = log("commute", COMMUTE);
    assert!(matches!(logged.result, Ok(Some(_))));
    assert_eq!(logged.number("SELECT COUNT(*) FROM trips"), 1.0);
    let duration = logged.number("SELECT end_ts - start_ts FROM trips");
    assert!((587.0..590.0).contains(&duration), "{duration}");
    // 10 m/s for 589 s, minus the start window, where only voltage and engine speed are read.
    let km = logged.number("SELECT distance_km FROM trips");
    assert!((5.8..5.9).contains(&km), "{km}");
    assert_eq!(logged.number("SELECT ambient_c FROM trips"), 4.0);
    let last = logged.sent.last().unwrap().0;
    assert!((600.0..603.0).contains(&last), "still polling at {last}");
}

#[test]
fn catches_the_voltage_dip_while_cranking() {
    let logged = log("dip", COMMUTE);
    assert_eq!(logged.number("SELECT dip_captured FROM starts"), 1.0);
    assert_eq!(logged.number("SELECT resting_v FROM starts"), 11.6);
    assert_eq!(logged.number("SELECT min_crank_v FROM starts"), 9.0);
    let window = logged
        .sent
        .iter()
        .filter(|(t, c)| c == "ATRV" && (5.0..15.0).contains(t));
    let per_second = window.count() as f64 / 10.0;
    assert!(per_second >= 15.0, "{per_second}");
}

#[test]
fn a_late_connection_is_marked_as_having_no_dip() {
    let late = Script {
        rpm: |t| (t < 60.0).then_some(800),
        ..COMMUTE
    };
    let logged = log("late", late);
    assert_eq!(logged.number("SELECT COUNT(*) FROM starts"), 1.0);
    assert_eq!(logged.number("SELECT dip_captured FROM starts"), 0.0);
    assert_eq!(logged.number("SELECT resting_v IS NULL FROM starts"), 1.0);
}

#[test]
fn a_stop_at_lights_stays_in_one_trip_and_is_polled_slowly() {
    let lights = Script {
        rpm: |t| match t {
            t if (100.0..160.0).contains(&t) => Some(0),
            t if t < 300.0 => Some(1500),
            _ => None,
        },
        ..COMMUTE
    };
    let logged = log("lights", lights);
    assert_eq!(logged.number("SELECT COUNT(*) FROM trips"), 1.0);
    assert_eq!(logged.number("SELECT COUNT(*) FROM starts"), 1.0);
    let stopped = logged
        .sent
        .iter()
        .filter(|(t, _)| (102.0..158.0).contains(t));
    assert!(stopped.count() <= 12);
}

#[test]
fn ignition_on_without_a_start_makes_no_trip() {
    let parked = Script {
        rpm: |_| Some(0),
        ..COMMUTE
    };
    let logged = log("parked", parked);
    assert!(matches!(logged.result, Ok(None)));
    assert_eq!(logged.number("SELECT COUNT(*) FROM trips"), 0.0);
    assert!((300.0..303.0).contains(&logged.sent.last().unwrap().0));
}

#[test]
fn a_lost_connection_keeps_the_trip() {
    let lost = Script {
        connection_lost: |t| t > 300.0,
        ..COMMUTE
    };
    let logged = log("lost", lost);
    assert!(matches!(logged.result, Err(LogError::Car(_))));
    let duration = logged.number("SELECT end_ts - start_ts FROM trips");
    assert!((287.0..290.0).contains(&duration), "{duration}");
    assert_eq!(logged.number("SELECT dip_captured FROM starts"), 1.0);
}

#[test]
fn overheating_and_new_pending_codes_each_trigger_one_snapshot() {
    let trouble = Script {
        coolant_c: |t| if t > 200.0 { 112 } else { 90 },
        pending: |t| t > 400.0,
        ..COMMUTE
    };
    let logged = log("trouble", trouble);
    let reasons: String = logged
        .db
        .query_row(
            "SELECT group_concat(reason, '; ') FROM snapshots",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(reasons, "coolant above 110 °C; new pending code P0301");
    assert_eq!(logged.number("SELECT COUNT(*) FROM dtc_events"), 1.0);
    assert_eq!(
        log("healthy", COMMUTE).number("SELECT COUNT(*) FROM snapshots"),
        0.0
    );
}

#[test]
fn the_second_drive_reuses_the_stored_car() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("session-two-drives.sqlite");
    let _ = std::fs::remove_file(&path);
    let mut store = Store::open(&path).unwrap();
    let mut bitmap_requests = Vec::new();
    for _ in 0..2 {
        let clock = VirtualClock(Rc::new(Cell::new(DAY_ONE)));
        let sent: Rc<RefCell<Vec<(f64, String)>>> = Rc::default();
        let car = FakeCar {
            clock: clock.clone(),
            script: COMMUTE,
            sent: Rc::clone(&sent),
        };
        log_session(
            Session::new(car),
            &mut store,
            &Rules::default(),
            &clock,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        bitmap_requests.push(sent.borrow().iter().filter(|(_, c)| c == "0120").count());
    }
    assert_eq!(bitmap_requests, [1, 0]);
    let db = Connection::open(&path).unwrap();
    let count = |table: &str| -> i64 {
        db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!((count("vehicles"), count("trips")), (1, 2));
}
