//! Phase 3's goal: 30 simulated days give a correct database, and polling always stops.

use rusqlite::Connection;
use sim::vehicle::{Engine, Scenario, Vehicle};
use std::path::PathBuf;
use std::process::Command;

/// Distance (km) and fuel (litres) of one commute, straight from the simulated car.
fn truth() -> (f64, f64) {
    let text = include_str!("../../../sim/scenarios/normal_commute.toml");
    let mut car = Vehicle::new(Scenario::parse(text).unwrap());
    let (mut km, mut grams, mut step) = (0.0, 0.0, 0);
    while car.engine != Engine::Off {
        step += 1;
        car.advance_to(f64::from(step) * 0.1 + 0.001);
        km += car.speed_kmh * 0.1 / 3600.0;
        grams += car.fuel_rate_gs * 0.1;
    }
    (km, grams / 745.0)
}

#[test]
fn thirty_days_produce_a_correct_database() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("thirty-days.sqlite");
    let _ = std::fs::remove_file(&path);
    let output = Command::new(env!("CARGO_BIN_EXE_fast-forward"))
        .args(["30", path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let text = String::from_utf8(output.stdout).unwrap();
    let polling = text.split("switch-off: ").nth(1).unwrap();
    let seconds: f64 = polling.trim().trim_end_matches(" s").parse().unwrap();
    assert!(seconds < 3.0, "{text}");

    let db = Connection::open(&path).unwrap();
    let count = |sql: &str| -> i64 { db.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(count("SELECT COUNT(*) FROM vehicles"), 1);
    assert_eq!(
        count("SELECT COUNT(*) FROM trips WHERE end_ts IS NOT NULL"),
        60
    );
    assert_eq!(count("SELECT COUNT(*) FROM starts WHERE dip_captured"), 60);
    assert_eq!(count("SELECT COUNT(*) FROM snapshots"), 0);
    assert_eq!(count("SELECT COUNT(*) FROM dtc_events"), 0);

    let (true_km, true_litres) = truth();
    let mut trips = db
        .prepare("SELECT distance_km, fuel_used_l, end_ts - start_ts FROM trips")
        .unwrap();
    let mut rows = trips.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let km: f64 = row.get(0).unwrap();
        let litres: f64 = row.get(1).unwrap();
        let seconds: f64 = row.get(2).unwrap();
        assert!((km / true_km - 1.0).abs() < 0.01, "{km} not {true_km} km");
        assert!(
            (litres / true_litres - 1.0).abs() < 0.02,
            "{litres} not {true_litres} L"
        );
        assert!((seconds - 1200.0).abs() < 2.0, "{seconds} s");
    }

    // Thirty equal days of a healthy car give nothing to worry about.
    let store = logger::store::Store::open(&path).unwrap();
    let found = scan::insights(&store, 1, 1_798_761_600.0 + 30.0 * 86_400.0).unwrap();
    assert_eq!(found.drives.len(), 60);
    let fine = |f: &logger::store::Finding| f.level == logger::store::Level::Ok;
    assert!(found.findings.iter().all(fine), "{:?}", found.findings);
}
