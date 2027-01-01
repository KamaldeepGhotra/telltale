//! Weeks of driving with a fault that begins on day 10: it must be found soon, and nothing else may be.

use logger::store::{Level, NewTrip, Store};
use scan::features::VERSION;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Command;

const FIRST_DAY: f64 = 1_798_761_600.0;
const DAY: f64 = 86_400.0;
const FAULT_FROM_DAY: u32 = 10;

/// Day and title of the first warning of each kind, if the app is opened after every drive.
fn warnings(scenario: &str, days: u32) -> Vec<(u32, String)> {
    let file = |kind: &str| {
        let name = format!("wear-{scenario}-{kind}.sqlite");
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = std::fs::remove_file(&path);
        path
    };
    let path = file("drives");
    let toml = format!(
        "{}/../../sim/scenarios/{scenario}.toml",
        env!("CARGO_MANIFEST_DIR")
    );
    let output = Command::new(env!("CARGO_BIN_EXE_fast-forward"))
        .args([&days.to_string(), path.to_str().unwrap(), &toml])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let mut store = Store::open(&path).unwrap();
    let all = scan::wear(&mut store, 1).unwrap();
    assert_eq!(all.signals.len(), 5, "every signal is measured");

    // The results of each drive are fed to a second store one by one, as they would arrive.
    let mut live = Store::open(&file("live")).unwrap();
    let car = live
        .add_vehicle("TEST", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    let mut seen: Vec<(u32, String)> = Vec::new();
    for trip in store.trips().unwrap() {
        let values = store.features(trip.id, VERSION).unwrap().unwrap();
        let values: Vec<_> = values.iter().map(|(name, v)| (&name[..], *v)).collect();
        let start = NewTrip {
            start_ts: trip.start_ts,
            start_coolant_c: None,
            ambient_c: None,
        };
        let id = live.begin_trip(car, &start).unwrap();
        live.finish_trip(id).unwrap();
        live.save_features(id, VERSION, &values).unwrap();
        let day = ((trip.start_ts - FIRST_DAY) / DAY) as u32;
        for s in scan::wear(&mut live, car).unwrap().signals {
            let known = seen.iter().any(|(_, title)| *title == s.finding.title);
            if s.finding.level <= Level::Watch && !known {
                seen.push((day, s.finding.title));
            }
        }
    }
    println!("{scenario}: {seen:?}");
    seen
}

#[track_caller]
fn finds(scenario: &str, days: u32, title: &str, within_days: u32) {
    let found = warnings(scenario, days);
    assert!(
        found.len() == 1 && found[0].1 == title,
        "only this may be found: {found:?}"
    );
    let day = found[0].0;
    assert!(
        day >= FAULT_FROM_DAY,
        "warned on day {day}, before the fault"
    );
    assert!(day - FAULT_FROM_DAY <= within_days, "found on day {day}");
}

#[test]
fn healthy_seasons_raise_nothing() {
    assert_eq!(warnings("healthy_seasons", 90), []);
}

#[test]
fn a_thermostat_that_stays_open_is_found() {
    let title = "The engine warms up more slowly than it used to";
    finds("thermostat_stuck_open", 30, title, 4);
}

#[test]
fn a_growing_air_leak_is_found() {
    let title = "The engine needs more extra fuel than it used to";
    finds("vacuum_leak_drift", 35, title, 14);
}

#[test]
fn an_idle_that_gets_rough_is_found() {
    let title = "The idle is less steady than it used to be";
    finds("rough_idle_drift", 35, title, 14);
}
