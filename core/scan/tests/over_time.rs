//! Scans, drives and starts of one car compared with each other.

use logger::diary::{Cranking, Measure};
use logger::store::{Finding, Level, Store};
use scan::{Change, battery, compare, overview};
use std::collections::BTreeSet;
use std::path::PathBuf;

fn car(name: &str) -> (Store, i64) {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("time-{name}.sqlite"));
    let _ = std::fs::remove_file(&path);
    let mut store = Store::open(&path).unwrap();
    let car = store
        .add_vehicle("TEST", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    (store, car)
}

fn line(area: &str, level: Level, title: &str, code: Option<&str>) -> Finding {
    Finding {
        area: area.to_string(),
        level,
        title: title.to_string(),
        evidence: String::new(),
        causes: String::new(),
        check_first: String::new(),
        code: code.map(str::to_string),
    }
}

fn trim(value: f64) -> Measure {
    Measure {
        name: "Fuel correction at idle".to_string(),
        value,
        unit: "%".to_string(),
    }
}

#[test]
fn a_scan_is_compared_with_the_one_before() {
    let (mut store, car) = car("compare");
    let before = [
        line(
            "Trouble codes",
            Level::Watch,
            "P0301 (pending)",
            Some("P0301"),
        ),
        line("Charging", Level::Act, "Not charged", None),
        line("Idle", Level::Watch, "Unsteady", None),
        line("Self-tests", Level::Watch, "Same as before", None),
    ];
    let now = [
        line("Trouble codes", Level::Act, "P0301 (stored)", Some("P0301")),
        line("Trouble codes", Level::Act, "P0420 (stored)", Some("P0420")),
        line("Charging", Level::Ok, "Charged", None),
        line("Self-tests", Level::Watch, "Same as before", None),
        line("Live check", Level::NotTested, "Not checked", None),
    ];
    let first = store.add_scan(car, 1.0, &before, &[trim(-5.0)]).unwrap();
    let second = store.add_scan(car, 2.0, &now, &[trim(-9.0)]).unwrap();
    assert_eq!(compare(&store, first).unwrap(), None);
    let c = compare(&store, second).unwrap().unwrap();
    let changes: Vec<_> = c.changes.iter().map(|(c, f)| (*c, &f.title[..])).collect();
    assert_eq!(
        changes,
        [
            (Change::Worse, "P0301 (stored)"),
            (Change::New, "P0420 (stored)"),
            (Change::Gone, "Not charged"),
            // Not looked at, so not repaired either.
            (Change::NotChecked, "Unsteady"),
        ]
    );
    assert_eq!((c.measures[0].0.value, c.measures[0].1), (-9.0, -5.0));
}

#[test]
fn two_cars_are_never_compared() {
    let (mut store, jetta) = car("two");
    let other = store
        .add_vehicle("OTHER", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    store.add_scan(other, 1.0, &[], &[]).unwrap();
    let scan = store.add_scan(jetta, 2.0, &[], &[]).unwrap();
    assert_eq!(compare(&store, scan).unwrap(), None);
}

#[test]
fn the_overview_is_only_good_if_something_was_checked() {
    let (mut store, car) = car("overview");
    assert_eq!(
        overview(&mut store, car, 0.0).unwrap().level,
        Level::NotTested
    );
    let fine = [
        line("Idle", Level::Ok, "Steady", None),
        line("X", Level::NotTested, "Y", None),
    ];
    store.add_scan(car, 1.0, &fine, &[]).unwrap();
    let good = overview(&mut store, car, 0.0).unwrap();
    assert!(good.level == Level::Ok && good.findings.is_empty());

    // An overdue service, and a newer scan with a fault.
    store.add_service(car, "Brake fluid", 0.0, None).unwrap();
    let late = overview(&mut store, car, 100_000_000.0).unwrap();
    assert_eq!(
        (late.level, &late.findings[0].title[..]),
        (Level::Watch, "Brake fluid: overdue")
    );
    let bad = [line("Charging", Level::Act, "Not charged", None)];
    store.add_scan(car, 2.0, &bad, &[]).unwrap();
    assert_eq!(overview(&mut store, car, 0.0).unwrap().level, Level::Act);
}

#[test]
fn a_weaker_battery_is_told_apart_from_a_cold_morning() {
    let start = |i: usize, coolant_c, dip_v| Cranking {
        ts: i as f64,
        dip_v,
        coolant_c: Some(coolant_c),
    };
    // Mild and cold mornings. The cold ones always dip deeper.
    let mut starts: Vec<_> = (0..12)
        .map(|i| {
            if i % 2 == 0 {
                start(i, 15.0, 3.0)
            } else {
                start(i, -10.0, 4.0)
            }
        })
        .collect();
    assert_eq!(battery(&starts[..9]), None);
    let cold_week: Vec<_> = (12..16).map(|i| start(i, -10.0, 4.1)).collect();
    let same = battery(&[&starts[..], &cold_week].concat()).unwrap();
    assert_eq!(same.level, Level::Ok);
    starts.extend((12..16).map(|i| start(i, 15.0, 3.8)));
    assert_eq!(battery(&starts).unwrap().level, Level::Watch);
    // Never this warm before, so there is nothing to compare with.
    let mut hot = starts[..12].to_vec();
    hot.extend((12..16).map(|i| start(i, 60.0, 5.0)));
    assert_eq!(battery(&hot), None);
}

#[test]
fn an_entry_that_was_misread_before_is_not_called_new() {
    let (mut store, car) = car("misread");
    let memory = "VW fault memory";
    // Saved by the first version, and corrected when the data is opened again.
    let old = [line(
        memory,
        Level::Watch,
        "P0029 (engine, not confirmed)",
        Some("P0029"),
    )];
    store.add_scan(car, 1.0, &old, &[]).unwrap();
    drop(store);
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("time-misread.sqlite");
    let mut store = Store::open(&path).unwrap();
    let now = [
        line(
            memory,
            Level::Watch,
            "Entry from the engine, not confirmed",
            Some("VW 10592"),
        ),
        line("Charging", Level::Act, "Not charged", None),
    ];
    let scan = store.add_scan(car, 2.0, &now, &[]).unwrap();
    let changes = compare(&store, scan).unwrap().unwrap().changes;
    assert_eq!(changes.len(), 1, "{changes:#?}");
    assert_eq!(
        (changes[0].0, &changes[0].1.title[..]),
        (Change::New, "Not charged")
    );
}
