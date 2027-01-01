//! Uses the app's interface exactly as Swift does, with the simulator in place of Bluetooth.

use logger::store::{NewTrip, Store};
use sim::elm::Elm327;
use sim::vehicle::{Scenario, Vehicle};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use telltale::{
    DriveState, Due, History, Level, Recorder, ScanStep, Scanner, finish_interrupted_trips,
};

fn new_file(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_file(&path);
    path.to_str().unwrap().to_string()
}

/// Carries bytes between the recorder and a simulated car whose time runs `speed` times faster.
/// The engine already runs. Otherwise the start window, 5 real seconds, would outlast the drive.
/// Replies are cut into small uneven pieces, as over Bluetooth.
fn carry(recorder: &Arc<Recorder>, speed: f64) -> JoinHandle<()> {
    let recorder = Arc::clone(recorder);
    thread::spawn(move || {
        let text = include_str!("../../../sim/scenarios/normal_commute.toml");
        let mut elm = Elm327::new(Vehicle::new(Scenario::parse(text).unwrap()));
        let start = Instant::now();
        let mut size = 1;
        while let Some(bytes) = recorder.next_outgoing() {
            elm.vehicle
                .advance_to(60.0 + start.elapsed().as_secs_f64() * speed);
            let line = String::from_utf8(bytes).unwrap();
            let mut reply = elm.handle(line.trim_end_matches('\r')).into_bytes();
            while !reply.is_empty() {
                size = size % 7 + 1;
                let rest = reply.split_off(size.min(reply.len()));
                recorder.feed(reply);
                reply = rest;
            }
        }
    })
}

fn wait_for(recorder: &Recorder, state: DriveState) {
    let begun = Instant::now();
    while recorder.live().state != state {
        assert!(
            begun.elapsed() < Duration::from_secs(20),
            "{:?}",
            recorder.live()
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_drive_is_recorded_until_switch_off_and_shown_afterwards() {
    let path = new_file("drive.sqlite");
    let recorder = Recorder::start(path.clone());
    let phone = carry(&recorder, 400.0);
    wait_for(&recorder, DriveState::Ended);
    phone.join().unwrap();
    assert_eq!(recorder.live().problem, None);

    let history = History::open(path).unwrap();
    let trips = history.trips().unwrap();
    assert_eq!(trips.len(), 1);
    assert!(trips[0].end_ts.is_some());
    let speeds = history
        .samples(trips[0].id, "vehicle speed".to_string())
        .unwrap();
    assert!(speeds.len() > 2 && speeds.is_sorted_by(|a, b| a.ts <= b.ts));
    let best = history.highlights(trips[0].id).unwrap();
    assert!(best.top_speed_kmh.unwrap() > 20.0 && best.moving_s > 0.0);
    assert!(best.peak_power_hp.unwrap() > 1.0 && best.peak_torque_nm.unwrap() < 300.0);

    let copy = new_file("copy.sqlite");
    history.back_up(copy.clone()).unwrap();
    assert!(history.back_up(copy.clone()).is_err(), "never overwrites");
    assert_eq!(History::open(copy).unwrap().trips().unwrap().len(), 1);
    let health = history.health().unwrap().unwrap();
    assert!(health.codes.is_empty() && !health.mil_on);
}

#[test]
fn live_values_appear_and_stopping_keeps_the_trip() {
    let path = new_file("stopped.sqlite");
    let recorder = Recorder::start(path.clone());
    let phone = carry(&recorder, 20.0);
    wait_for(&recorder, DriveState::Running);
    let begun = Instant::now();
    while recorder.live().coolant_c.is_none() || recorder.live().boost_bar.is_none() {
        assert!(begun.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(5));
    }
    assert!(recorder.live().rpm.unwrap() > 400.0);
    let boost = recorder.live().boost_bar.unwrap();
    assert!((-1.0..2.0).contains(&boost), "{boost} bar");
    recorder.stop();
    wait_for(&recorder, DriveState::Ended);
    phone.join().unwrap();
    assert_eq!(recorder.live().problem, None);
    let trips = History::open(path).unwrap().trips().unwrap();
    assert!(trips.len() == 1 && trips[0].end_ts.is_some());
}

#[test]
fn a_dropped_connection_is_reported_and_keeps_the_trip() {
    let path = new_file("dropped.sqlite");
    let recorder = Recorder::start(path.clone());
    let phone = carry(&recorder, 20.0);
    wait_for(&recorder, DriveState::Running);
    recorder.disconnected();
    wait_for(&recorder, DriveState::Ended);
    phone.join().unwrap();
    assert!(recorder.live().problem.is_some());
    assert_eq!(History::open(path).unwrap().trips().unwrap().len(), 1);
}

#[test]
fn looking_at_history_does_not_end_a_trip_in_progress() {
    let path = new_file("in-progress.sqlite");
    let recorder = Recorder::start(path.clone());
    let phone = carry(&recorder, 20.0);
    wait_for(&recorder, DriveState::Running);
    assert_eq!(
        History::open(path).unwrap().trips().unwrap()[0].end_ts,
        None
    );
    recorder.stop();
    phone.join().unwrap();
}

#[test]
fn a_trip_cut_off_by_the_system_is_finished_when_the_app_starts_again() {
    let path = new_file("interrupted.sqlite");
    let mut store = Store::open(Path::new(&path)).unwrap();
    let car = store
        .add_vehicle("VIN1", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    let trip = NewTrip {
        start_ts: 1000.0,
        start_coolant_c: None,
        ambient_c: None,
    };
    store.begin_trip(car, &trip).unwrap();
    drop(store);
    finish_interrupted_trips(path.clone()).unwrap();
    let trips = History::open(path).unwrap().trips().unwrap();
    assert!(trips[0].end_ts.is_some());
}

#[test]
fn a_trip_can_be_exported_and_deleted() {
    let path = new_file("export.sqlite");
    let recorder = Recorder::start(path.clone());
    let phone = carry(&recorder, 400.0);
    wait_for(&recorder, DriveState::Ended);
    phone.join().unwrap();
    let history = History::open(path).unwrap();
    let trip = history.trips().unwrap()[0].id;

    let csv = history.export_csv(trip).unwrap();
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some("seconds,signal,value"));
    // Names with a comma are quoted, so every line has three fields.
    assert!(csv.contains("\"air-fuel ratio, 1 is ideal\",1\n"), "{csv}");
    let mut last = 0.0;
    for line in lines {
        let seconds: f64 = line.split(',').next().unwrap().parse().unwrap();
        assert!(seconds >= last);
        last = seconds;
    }
    assert!(!csv.contains("SIMULATEDJETTA001"));

    assert!(history.delete_trip(trip).unwrap());
    assert!(history.trips().unwrap().is_empty());
}

#[test]
fn a_scan_ends_with_a_saved_report() {
    let path = new_file("scan.sqlite");
    let scanner = Scanner::start(path.clone());
    scanner.measure_now();
    let phone = {
        let scanner = Arc::clone(&scanner);
        thread::spawn(move || {
            // Only the ignition is on, so there is nothing to measure and the scan is short.
            let text = include_str!("../../../sim/scenarios/worn_car.toml");
            let mut elm = Elm327::new(Vehicle::new(Scenario::parse(text).unwrap()));
            while let Some(bytes) = scanner.next_outgoing() {
                let line = String::from_utf8(bytes).unwrap();
                scanner.feed(elm.handle(line.trim_end_matches('\r')).into_bytes());
            }
        })
    };
    phone.join().unwrap();
    let begun = Instant::now();
    while scanner.state().step != ScanStep::Ended {
        assert!(begun.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(5));
    }
    let state = scanner.state();
    assert_eq!(state.problem, None);
    let history = History::open(path).unwrap();
    let findings = history.findings(state.report.unwrap()).unwrap();
    assert_eq!(findings[0].code.as_deref(), Some("P0302"));
    assert_eq!(findings[0].level, Level::Act);
    assert_eq!(history.scans().unwrap().len(), 1);
}

#[test]
fn a_scan_that_loses_the_adapter_says_why() {
    let path = new_file("scan-lost.sqlite");
    let scanner = Scanner::start(path.clone());
    scanner.next_outgoing();
    scanner.disconnected();
    let begun = Instant::now();
    while scanner.state().step != ScanStep::Ended {
        assert!(begun.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(5));
    }
    assert!(scanner.state().problem.is_some() && scanner.state().report.is_none());
    assert!(History::open(path).unwrap().scans().unwrap().is_empty());
}

#[test]
fn after_a_drive_the_check_and_the_service_list_are_ready() {
    let path = new_file("service.sqlite");
    let recorder = Recorder::start(path.clone());
    let phone = carry(&recorder, 400.0);
    wait_for(&recorder, DriveState::Ended);
    phone.join().unwrap();
    let history = History::open(path).unwrap();
    let trip = history.trips().unwrap()[0].id;
    let findings = history.check_trip(trip).unwrap();
    assert!(
        findings
            .iter()
            .any(|f| f.area == "Charging" && f.level == Level::Ok)
    );

    let list = history.maintenance(0.0).unwrap().unwrap();
    // The simulated car reports this.
    assert_eq!(list.odometer_km, Some(42_000.0));
    let overview = history.overview(0.0).unwrap().unwrap();
    assert_eq!((overview.level, overview.drives), (Level::Ok, 1));
    let start = history.trips().unwrap()[0].start_ts;
    assert!(history.add_note(start + 1.0, "rattle".to_string()).unwrap());
    assert_eq!(history.notes().unwrap()[0].trip, Some(trip));
    assert!(history.battery().unwrap().verdict.is_none());

    let oil = "Engine oil and filter".to_string();
    history
        .add_service(list.car, oil.clone(), 0.0, Some(20_000.0))
        .unwrap();
    let first = history
        .maintenance(0.0)
        .unwrap()
        .unwrap()
        .services
        .remove(0);
    assert_eq!((first.item, first.due), (oil, Due::Overdue));
}

#[test]
fn wear_is_learned_from_recorded_drives_and_can_start_again() {
    let path = new_file("wear.sqlite");
    let recorder = Recorder::start(path.clone());
    let phone = carry(&recorder, 400.0);
    wait_for(&recorder, DriveState::Ended);
    phone.join().unwrap();
    let history = History::open(path.clone()).unwrap();
    // The simulated drive takes only seconds, too short to measure anything.
    assert!(history.wear().unwrap().unwrap().signals.is_empty());
    let trip = history.trips().unwrap()[0].id;
    let mut store = logger::store::Store::open_alongside(path.as_ref()).unwrap();
    store
        .save_features(trip, scan::features::VERSION, &[("charging", 14.6)])
        .unwrap();
    let wear = history.wear().unwrap().unwrap();
    assert_eq!(wear.since, None, "never started again");
    let charging = &wear.signals[0];
    assert_eq!(charging.name, "Charging voltage");
    assert_eq!(charging.finding.title, "Learning: 1 of 10 drives");
    assert_eq!(charging.points.len(), 1);
    assert!(charging.normal.is_none());

    let now = history.trips().unwrap()[0].start_ts + 1.0;
    assert!(history.learn_again(now).unwrap());
    let wear = history.wear().unwrap().unwrap();
    assert!(wear.signals.is_empty());
    assert_eq!(wear.since, Some(now));
    assert_eq!(history.trips().unwrap().len(), 1, "no drive is deleted");
}

#[test]
fn wear_of_an_unknown_car_is_nothing() {
    let history = History::open(new_file("no-wear.sqlite")).unwrap();
    assert!(history.wear().unwrap().is_none());
    assert!(!history.learn_again(1.0).unwrap());
}
