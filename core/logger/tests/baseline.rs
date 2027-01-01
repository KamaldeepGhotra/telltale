//! What the store keeps for learning a car's normal.

use logger::store::{NewTrip, Sample, Store};
use protocol::session::CodeKind;
use std::collections::BTreeSet;
use std::path::PathBuf;

fn file(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("baseline-{name}.sqlite"))
}

fn new_store(name: &str) -> (Store, i64) {
    let path = file(name);
    let _ = std::fs::remove_file(&path);
    let mut store = Store::open(&path).unwrap();
    let car = store
        .add_vehicle("TEST", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    (store, car)
}

fn begin(store: &mut Store, car: i64, start_ts: f64) -> i64 {
    let start = NewTrip {
        start_ts,
        start_coolant_c: None,
        ambient_c: None,
    };
    let trip = store.begin_trip(car, &start).unwrap();
    let sample = Sample {
        ts: start_ts,
        signal: "engine speed",
        value: 800.0,
    };
    store.add_samples(trip, &[sample]).unwrap();
    trip
}

fn finished(store: &mut Store, car: i64, start_ts: f64) -> i64 {
    let trip = begin(store, car, start_ts);
    store.finish_trip(trip).unwrap();
    trip
}

#[test]
fn features_are_read_back_and_an_old_version_counts_as_missing() {
    let (mut store, car) = new_store("version");
    let trip = finished(&mut store, car, 1000.0);
    assert_eq!(store.features(trip, 1).unwrap(), None);
    store
        .save_features(trip, 1, &[("idle_trim", -3.0), ("charging", 14.6)])
        .unwrap();
    let found = store.features(trip, 1).unwrap().unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found["idle_trim"], -3.0);
    assert_eq!(store.features(trip, 2).unwrap(), None);

    store.save_features(trip, 2, &[("charging", 14.5)]).unwrap();
    let found = store.features(trip, 2).unwrap().unwrap();
    assert_eq!(found.len(), 1, "older values are replaced");
    assert_eq!(found["charging"], 14.5);
}

#[test]
fn a_drive_without_any_signal_still_counts_as_measured() {
    let (mut store, car) = new_store("empty");
    let trip = finished(&mut store, car, 1000.0);
    store.save_features(trip, 1, &[]).unwrap();
    assert!(store.features(trip, 1).unwrap().unwrap().is_empty());
}

#[test]
fn deleting_a_trip_deletes_its_features() {
    let (mut store, car) = new_store("delete");
    let trip = finished(&mut store, car, 1000.0);
    store.save_features(trip, 1, &[("charging", 14.6)]).unwrap();
    assert!(store.delete_trip(trip).unwrap());
    assert_eq!(store.features(trip, 1).unwrap(), None);
}

#[test]
fn learning_again_keeps_every_drive() {
    let (mut store, car) = new_store("again");
    finished(&mut store, car, 1000.0);
    assert_eq!(store.learning_since(car).unwrap(), 0.0);
    store.learn_again(car, 2000.0).unwrap();
    store.learn_again(car, 3000.0).unwrap();
    assert_eq!(store.learning_since(car).unwrap(), 3000.0);
    assert_eq!(store.trips().unwrap().len(), 1);
}

#[test]
fn a_code_counts_only_while_it_was_open() {
    let (mut store, car) = new_store("codes");
    let mut read = |ts, codes: &[String]| {
        store
            .update_codes(car, ts, CodeKind::Pending, codes)
            .unwrap();
    };
    read(100.0, &["P0171".to_string()]);
    read(200.0, &[]);
    assert!(!store.had_code(car, 10.0, 90.0).unwrap(), "before");
    assert!(store.had_code(car, 90.0, 110.0).unwrap(), "appears");
    assert!(store.had_code(car, 120.0, 130.0).unwrap(), "during");
    assert!(!store.had_code(car, 210.0, 220.0).unwrap(), "after");
    store
        .update_codes(car, 300.0, CodeKind::Stored, &["P0302".to_string()])
        .unwrap();
    assert!(store.had_code(car, 900.0, 910.0).unwrap(), "still open");
    assert!(!store.had_code(car + 1, 900.0, 910.0).unwrap(), "other car");
}

#[test]
fn an_open_trip_is_untouched() {
    let (mut store, car) = new_store("open");
    let done = finished(&mut store, car, 1000.0);
    begin(&mut store, car, 2000.0);
    store.save_features(done, 1, &[("charging", 14.6)]).unwrap();
    assert_eq!(store.trips().unwrap()[1].end_ts, None);
}

#[test]
fn saving_codes_waits_while_the_app_writes_something_else() {
    let (mut store, car) = new_store("busy");
    let other = rusqlite::Connection::open(file("busy")).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        other.execute_batch("COMMIT").unwrap();
    });
    let code = ["P0171".to_string()];
    let new = store.update_codes(car, 1.0, CodeKind::Pending, &code);
    writer.join().unwrap();
    assert_eq!(new.unwrap(), code);
}
