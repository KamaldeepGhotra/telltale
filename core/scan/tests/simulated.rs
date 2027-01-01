//! Whole scans of simulated cars, on a virtual clock.

use logger::Clock;
use logger::store::{Finding, Level, Store};
use protocol::session::Session;
use scan::{Progress, scan_session};
use sim::elm::Elm327;
use sim::vehicle::{Scenario, Vehicle};
use std::cell::Cell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use transport::{Transport, TransportError};

const NORMAL: &str = include_str!("../../../sim/scenarios/normal_commute.toml");
const WORN: &str = include_str!("../../../sim/scenarios/worn_car.toml");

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

struct SimulatedCar {
    elm: Elm327,
    clock: VirtualClock,
    lost_at: f64,
    /// When the start-stop system keeps the engine off.
    stopped: Range<f64>,
}

impl Transport for SimulatedCar {
    fn request(&mut self, line: &str) -> Result<String, TransportError> {
        self.clock.sleep(0.08);
        if self.clock.now() > self.lost_at {
            return Err(TransportError::Closed);
        }
        self.elm.vehicle.advance_to(self.clock.now());
        if line.starts_with("010C") && self.stopped.contains(&self.clock.now()) {
            return Ok("410C0000".to_string());
        }
        Ok(self.elm.handle(line).trim_end_matches('>').to_string())
    }
}

struct Setup {
    car: Session<SimulatedCar>,
    clock: VirtualClock,
    store: Store,
}

/// Connects `at` seconds after the ignition was switched on.
fn setup(name: &str, scenario: &str, at: f64, lost_at: f64) -> Setup {
    setup_with_stop(name, scenario, at, lost_at, 0.0..0.0)
}

fn setup_with_stop(
    name: &str,
    scenario: &str,
    at: f64,
    lost_at: f64,
    stopped: Range<f64>,
) -> Setup {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_file(&path);
    let clock = VirtualClock(Rc::new(Cell::new(at)));
    let car = SimulatedCar {
        elm: Elm327::new(Vehicle::new(Scenario::parse(scenario).unwrap())),
        clock: clock.clone(),
        lost_at,
        stopped,
    };
    Setup {
        car: Session::new(car),
        clock,
        store: Store::open(&path).unwrap(),
    }
}

fn scan(name: &str, scenario: &str, at: f64) -> (Vec<Finding>, Vec<Progress>) {
    let mut s = setup(name, scenario, at, f64::MAX);
    let mut steps = Vec::new();
    let stop = AtomicBool::new(false);
    let id = scan_session(
        s.car,
        &mut s.store,
        &s.clock,
        &stop,
        &AtomicBool::new(true),
        |p| steps.push(p),
    );
    let findings = s.store.findings(id.unwrap().unwrap()).unwrap();
    (findings, steps)
}

fn has(findings: &[Finding], level: Level, title: &str) -> bool {
    findings
        .iter()
        .any(|f| f.level == level && f.title.contains(title))
}

#[test]
fn finds_every_fault_of_the_worn_car() {
    let (found, steps) = scan("worn.sqlite", WORN, 20.0);
    for (level, title) in [
        (Level::Act, "P0302 (stored)"),
        (Level::Watch, "P0171 (pending)"),
        (Level::Watch, "fuel vapour leak check"),
        (Level::Watch, "Cylinder 2 misfires more"),
        (Level::Act, "not being charged"),
        (Level::Watch, "lean at idle, but not at higher"),
        (Level::Watch, "P0300 (engine, history)"),
        (Level::Watch, "P2421 (engine, history)"),
        (Level::Watch, "Entry from the engine, not confirmed"),
        (Level::NotTested, "The transmission did not answer"),
        (Level::Act, "C0035 (ABS, active)"),
        (Level::Ok, "Nothing stored in the airbag"),
        (Level::Act, "fuel pressure is too low"),
        (Level::Ok, "The idle is steady"),
        (Level::Ok, "temperature is normal"),
    ] {
        assert!(has(&found, level, title), "{title}: {found:#?}");
    }
    // The permanent copy of the stored code is not a second fault.
    assert_eq!(
        found.iter().filter(|f| f.title.contains("P0302")).count(),
        1
    );
    let stored = found.iter().find(|f| f.title.contains("P0302")).unwrap();
    assert_eq!(stored.code.as_deref(), Some("P0302"));
    assert!(stored.evidence.contains("coolant temp"));
    assert!(found.is_sorted_by_key(|f| f.level), "most serious first");
    assert!(
        steps
            .iter()
            .any(|s| matches!(s, Progress::HoldRevs { holding: true, .. }))
    );
}

#[test]
fn a_healthy_car_gets_no_warnings() {
    // Cold and idling, ignition on only, driving, and warm at the last stop.
    for (i, at) in [10.0, 0.0, 300.0, 1180.0].into_iter().enumerate() {
        let (found, _) = scan(&format!("healthy{i}.sqlite"), NORMAL, at);
        let worst = found.iter().map(|f| f.level).min().unwrap();
        assert!(worst >= Level::NotTested, "at {at}: {found:#?}");
        assert!(has(&found, Level::Ok, "No standard trouble codes"));
    }
}

#[test]
fn says_what_was_not_tested_and_why() {
    let (cold, _) = scan("cold.sqlite", NORMAL, 10.0);
    assert!(has(
        &cold,
        Level::NotTested,
        "Fuel mixture and idle were not judged"
    ));
    let (moving, _) = scan("moving.sqlite", NORMAL, 300.0);
    let skipped = moving.iter().find(|f| f.area == "Live check").unwrap();
    assert_eq!(skipped.level, Level::NotTested);
    assert!(skipped.evidence.contains("the car was moving"));
}

#[test]
fn a_scan_that_lost_the_connection_is_not_saved() {
    let mut s = setup("lost.sqlite", WORN, 20.0, 30.0);
    let stop = AtomicBool::new(false);
    assert!(
        scan_session(
            s.car,
            &mut s.store,
            &s.clock,
            &stop,
            &AtomicBool::new(true),
            |_| {}
        )
        .is_err()
    );
    assert!(s.store.scans().unwrap().is_empty());
}

#[test]
fn a_stopped_scan_is_not_saved() {
    let mut s = setup("stopped.sqlite", WORN, 20.0, f64::MAX);
    let stop = AtomicBool::new(false);
    let on_progress = |p| {
        if p == Progress::Idle {
            stop.store(true, Ordering::Relaxed);
        }
    };
    let result = scan_session(
        s.car,
        &mut s.store,
        &s.clock,
        &stop,
        &AtomicBool::new(true),
        on_progress,
    );
    assert_eq!(result.unwrap(), None);
    assert!(s.store.scans().unwrap().is_empty());
}

#[test]
fn waits_until_the_idle_has_settled() {
    let scenario = |revs_s: f64| {
        // Warm, because a cold idle is not judged.
        let head = WORN.split("[[phases]]").next().unwrap();
        let phase = |s: f64, rpm| format!("[[phases]]\nduration_s = {s:?}\nspeed_kmh = 0\n{rpm}\n");
        let revs = phase(revs_s, "rpm = 2500");
        format!("{head}{revs}{}", phase(600.0, ""))
    };
    // The first run only finds out when the idle check begins.
    let begins = Cell::new(0.0);
    let run = |name: &str, scenario: &str| {
        let mut s = setup(name, scenario, 20.0, f64::MAX);
        let (stop, clock) = (AtomicBool::new(false), s.clock.clone());
        let on_progress = |p| {
            if p == Progress::Idle {
                begins.set(clock.now());
            }
        };
        let id = scan_session(
            s.car,
            &mut s.store,
            &s.clock,
            &stop,
            &AtomicBool::new(true),
            on_progress,
        );
        s.store.findings(id.unwrap().unwrap()).unwrap()
    };
    run("settle1.sqlite", &scenario(600.0));
    let found = run("settle2.sqlite", &scenario(begins.get() + 3.0));
    assert!(has(&found, Level::Ok, "idle is steady"), "{found:#?}");
}

/// One long idle, from a cold or a warm start.
fn idling(scenario: &str) -> String {
    let head = scenario.split("[[phases]]").next().unwrap();
    format!("{head}[[phases]]\nduration_s = 3000\nspeed_kmh = 0\n")
}

#[test]
fn waits_for_a_warm_engine_unless_told_not_to() {
    for no_wait in [false, true] {
        let mut s = setup(
            &format!("warm{no_wait}.sqlite"),
            &idling(NORMAL),
            700.0,
            f64::MAX,
        );
        let (stop, no_wait) = (AtomicBool::new(false), AtomicBool::new(no_wait));
        let mut waited = false;
        let on_progress = |p| waited |= matches!(p, Progress::WarmUp { .. });
        let id = scan_session(s.car, &mut s.store, &s.clock, &stop, &no_wait, on_progress);
        let found = s.store.findings(id.unwrap().unwrap()).unwrap();
        let skipped = no_wait.load(Ordering::Relaxed);
        assert_eq!(waited, !skipped);
        assert_eq!(
            has(&found, Level::Ok, "idle is steady"),
            !skipped,
            "{found:#?}"
        );
    }
}

#[test]
fn an_idle_cut_short_by_start_stop_is_measured_again() {
    let scenario = idling(WORN);
    let run = |name: &str, stopped: Range<f64>| {
        let mut s = setup_with_stop(name, &scenario, 20.0, f64::MAX, stopped);
        let (stop, clock) = (AtomicBool::new(false), s.clock.clone());
        let (mut begins, mut waited) = (None, false);
        let on_progress = |p| {
            waited |= p == Progress::EngineOff;
            if p == Progress::Idle {
                begins.get_or_insert(clock.now());
            }
        };
        let wait = AtomicBool::new(false);
        let id = scan_session(s.car, &mut s.store, &s.clock, &stop, &wait, on_progress);
        let found = s.store.findings(id.unwrap().unwrap()).unwrap();
        (begins.unwrap(), waited, found)
    };
    let (begins, waited, _) = run("no-stop.sqlite", 0.0..0.0);
    assert!(!waited);
    let (_, waited, found) = run("start-stop.sqlite", begins + 12.0..begins + 40.0);
    assert!(waited);
    assert!(has(&found, Level::Ok, "idle is steady"), "{found:#?}");
}
