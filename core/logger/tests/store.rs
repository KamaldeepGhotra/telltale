use logger::store::{NewTrip, Sample, Start, Store, drives_in, restore};
use protocol::session::CodeKind;
use rusqlite::Connection;
use std::collections::BTreeSet;
use std::path::PathBuf;

fn new_file(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_file(&path);
    path
}

fn sample(ts: f64, signal: &'static str, value: f64) -> Sample {
    Sample { ts, signal, value }
}

const TRIP: NewTrip = NewTrip {
    start_ts: 1000.0,
    start_coolant_c: Some(15.0),
    ambient_c: Some(4.0),
};

#[test]
fn a_trip_survives_closing_and_reopening_the_database() {
    let path = new_file("reopen.sqlite");
    let mut store = Store::open(&path).unwrap();
    let pids = BTreeSet::from([0x0C, 0x9D]);
    let car = store.add_vehicle("VIN1", "6", &pids, 1000.0).unwrap();
    let trip = store.begin_trip(car, &TRIP).unwrap();
    // 60 km/h for 60 s is 1 km. 7.45 g/s for 60 s is 447 g, or 0.6 litres.
    let samples: Vec<Sample> = (0..=60)
        .flat_map(|s| {
            let ts = 1000.0 + f64::from(s);
            [
                sample(ts, "engine speed", 2000.0),
                sample(ts, "vehicle speed", 60.0),
                // 7.45 g/s of fuel leave with 14.7 times as much air. The car's own rate is ignored.
                sample(ts, "exhaust flow", 7.45 * 15.7 * 3.6),
                sample(ts, "fuel rate", 20.0),
            ]
        })
        .collect();
    store.add_samples(trip, &samples).unwrap();
    store.finish_trip(trip).unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    assert_eq!(store.vehicle("VIN1").unwrap(), Some((car, pids)));
    assert_eq!(store.vehicle("VIN2").unwrap(), None);
    let trips = store.trips().unwrap();
    assert_eq!(trips.len(), 1);
    assert_eq!(trips[0].start_ts, 1000.0);
    assert_eq!(trips[0].end_ts, Some(1060.0));
    assert!((trips[0].distance_km.unwrap() - 1.0).abs() < 1e-9);
    assert!((trips[0].fuel_used_l.unwrap() - 0.6).abs() < 1e-9);
}

#[test]
fn a_trip_cut_off_by_a_crash_is_finished_on_the_next_open() {
    let path = new_file("crash.sqlite");
    let mut store = Store::open(&path).unwrap();
    let car = store
        .add_vehicle("VIN1", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    let trip = store.begin_trip(car, &TRIP).unwrap();
    let samples = [
        sample(1001.0, "engine speed", 800.0),
        sample(1002.0, "engine speed", 0.0),
    ];
    store.add_samples(trip, &samples).unwrap();
    drop(store);
    let trips = Store::open(&path).unwrap().trips().unwrap();
    assert_eq!(trips[0].end_ts, Some(1001.0), "last moment the engine ran");
}

#[test]
fn nothing_is_assumed_about_long_gaps() {
    let mut store = Store::open(&new_file("gaps.sqlite")).unwrap();
    let car = store
        .add_vehicle("VIN1", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    let trip = store.begin_trip(car, &TRIP).unwrap();
    let speeds = [1000.0, 1010.0, 1100.0, 1110.0].map(|ts| sample(ts, "vehicle speed", 36.0));
    store.add_samples(trip, &speeds).unwrap();
    store.finish_trip(trip).unwrap();
    let trip = &store.trips().unwrap()[0];
    assert!((trip.distance_km.unwrap() - 0.2).abs() < 1e-9, "{trip:?}");
    assert_eq!(trip.fuel_used_l, None, "never measured is not zero");
}

#[test]
fn coasting_uses_no_fuel_although_air_still_flows() {
    let mut store = Store::open(&new_file("coasting.sqlite")).unwrap();
    let car = store
        .add_vehicle("VIN1", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    let trip = store.begin_trip(car, &TRIP).unwrap();
    let samples: Vec<Sample> = (0..100)
        .flat_map(|s| {
            let ts = 1000.0 + f64::from(s);
            let rate = if s < 50 { 1.0 } else { 0.0 };
            [
                sample(ts, "exhaust flow", 15.7 * 3.6),
                sample(ts, "fuel rate", rate),
            ]
        })
        .collect();
    store.add_samples(trip, &samples).unwrap();
    store.finish_trip(trip).unwrap();
    let litres = store.trips().unwrap()[0].fuel_used_l.unwrap();
    assert!((litres * 745.0 - 49.5).abs() < 0.01, "{litres}");
}

#[test]
fn fuel_totals_from_older_versions_are_corrected_once() {
    let path = new_file("old-fuel.sqlite");
    let mut store = Store::open(&path).unwrap();
    let car = store
        .add_vehicle("VIN1", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    let trip = store.begin_trip(car, &TRIP).unwrap();
    let flow = [1000.0, 1005.0].map(|ts| sample(ts, "exhaust flow", 745.0 * 15.7 * 3.6 / 5.0));
    store.add_samples(trip, &flow).unwrap();
    store.finish_trip(trip).unwrap();
    drop(store);
    let db = Connection::open(&path).unwrap();
    db.execute_batch("UPDATE trips SET fuel_used_l = 2.8; PRAGMA user_version = 0")
        .unwrap();
    let store = Store::open(&path).unwrap();
    assert!((store.trips().unwrap()[0].fuel_used_l.unwrap() - 1.0).abs() < 1e-9);
}

#[test]
fn codes_are_stored_once_and_marked_when_they_disappear() {
    let mut store = Store::open(&new_file("codes.sqlite")).unwrap();
    let car = store
        .add_vehicle("VIN1", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    let codes = |list: &[&str]| list.iter().map(|c| c.to_string()).collect::<Vec<_>>();
    let mut update =
        |ts, kind, list: &[&str]| store.update_codes(car, ts, kind, &codes(list)).unwrap();
    assert_eq!(update(1.0, CodeKind::Pending, &["P0301"]), ["P0301"]);
    assert!(update(2.0, CodeKind::Pending, &["P0301"]).is_empty());
    assert_eq!(update(3.0, CodeKind::Stored, &["P0301"]), ["P0301"]);
    assert!(update(4.0, CodeKind::Pending, &[]).is_empty());
    assert_eq!(
        update(5.0, CodeKind::Pending, &["P0301"]),
        ["P0301"],
        "it came back"
    );
}

#[test]
fn an_hour_of_driving_stays_small() {
    let path = new_file("size.sqlite");
    let mut store = Store::open(&path).unwrap();
    let car = store
        .add_vehicle("VIN1", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    let trip = store.begin_trip(car, &TRIP).unwrap();
    // Saved in small batches, like during a drive.
    for batch in 0..720 {
        let ts = 1.8e9 + f64::from(batch) * 5.0;
        let samples: Vec<Sample> = (0..45)
            .map(|i| {
                let signal = ["engine speed", "vehicle speed", "control module voltage"][i % 3];
                sample(ts + i as f64 * 0.1003, signal, 12.345 + i as f64)
            })
            .collect();
        store.add_samples(trip, &samples).unwrap();
    }
    drop(store);
    let bytes = std::fs::metadata(&path).unwrap().len();
    let per_sample = bytes / (720 * 45);
    assert!(per_sample < 40, "{per_sample} bytes per sample");
}

#[test]
fn deleting_a_trip_removes_all_of_it_and_nothing_else() {
    let path = new_file("delete.sqlite");
    let mut store = Store::open(&path).unwrap();
    let car = store
        .add_vehicle("VIN1", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    let start = Start {
        resting_v: None,
        min_crank_v: None,
        dip_captured: false,
    };
    let trips = [0, 1].map(|_| {
        let trip = store.begin_trip(car, &TRIP).unwrap();
        let samples = [sample(1000.0, "engine speed", 800.0)];
        store.add_samples(trip, &samples).unwrap();
        store.add_start(trip, &start).unwrap();
        store.add_snapshot(trip, 1000.0, "test").unwrap();
        trip
    });
    store.finish_trip(trips[0]).unwrap();
    assert!(store.delete_trip(trips[0]).unwrap());
    // The second trip is still being recorded.
    assert!(!store.delete_trip(trips[1]).unwrap());
    drop(store);
    let db = rusqlite::Connection::open(&path).unwrap();
    for (table, column) in [
        ("trips", "id"),
        ("samples", "trip_id"),
        ("starts", "trip_id"),
        ("snapshots", "trip_id"),
    ] {
        let sql = format!("SELECT group_concat({column}) FROM {table}");
        let left: String = db.query_row(&sql, [], |r| r.get(0)).unwrap();
        assert_eq!(left, trips[1].to_string(), "{table}");
    }
}

#[test]
fn reports_and_codes_belong_to_one_car() {
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("two-cars.sqlite");
    let _ = std::fs::remove_file(&path);
    let mut store = logger::store::Store::open(&path).unwrap();
    let none = std::collections::BTreeSet::new();
    // Made-up VINs. Position 10 is the year: M is 2021, E is 2014.
    let jetta = store.add_vehicle("3VWTES100MM000000", "6", &none, 0.0);
    let outlander = store.add_vehicle("JA4TESTA0EZ000000", "6", &none, 0.0);
    let (jetta, outlander) = (jetta.unwrap(), outlander.unwrap());
    let codes = Some(vec!["P0302".to_string()]);
    let clean = Some(Default::default());
    store
        .save_health(outlander, 1.0, &codes, &None, &clean)
        .unwrap();
    store
        .save_health(jetta, 2.0, &Some(vec![]), &None, &clean)
        .unwrap();
    assert_eq!(store.last_monitor_status().unwrap().unwrap().0, jetta);
    assert!(store.open_codes(jetta).unwrap().is_empty());
    assert_eq!(store.open_codes(outlander).unwrap().len(), 1);

    store.add_scan(outlander, 1.0, &[], &[]).unwrap();
    store.add_scan(jetta, 2.0, &[], &[]).unwrap();
    let cars: Vec<_> = store.scans().unwrap().into_iter().map(|s| s.car).collect();
    // Position 7 of the first VIN is a digit, so its year is not certain and is left out.
    assert_eq!(cars, ["Volkswagen", "2014 Mitsubishi"]);
}

#[test]
fn a_backup_replaces_everything_and_keeps_the_previous_data() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("backup");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let [phone, backup, junk] = ["phone.sqlite", "backup.sqlite", "junk"].map(|f| dir.join(f));
    let begin = |store: &mut Store| {
        let car = match store.vehicle("TEST").unwrap() {
            Some((id, _)) => id,
            None => store
                .add_vehicle("TEST", "6", &BTreeSet::new(), 0.0)
                .unwrap(),
        };
        let start = NewTrip {
            start_ts: 0.0,
            start_coolant_c: None,
            ambient_c: None,
        };
        let trip = store.begin_trip(car, &start).unwrap();
        store.finish_trip(trip).unwrap();
    };
    let mut store = Store::open(&phone).unwrap();
    begin(&mut store);
    store.copy_to(&backup).unwrap();
    begin(&mut store);
    begin(&mut store);

    std::fs::write(&junk, "not a database").unwrap();
    assert!(restore(&phone, &junk).is_err());
    assert_eq!(store.trips().unwrap().len(), 3, "nothing changed");

    // The app may have the file open on another screen.
    restore(&phone, &backup).unwrap();
    assert_eq!(store.trips().unwrap().len(), 1);
    assert_eq!(drives_in(&dir.join("phone.previous.sqlite")).unwrap(), 3);
}
