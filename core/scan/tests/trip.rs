//! Checks of finished drives, on made-up samples.

use logger::store::{Finding, Level, NewTrip, Sample, Store};
use scan::{check_trip, highlights};
use std::collections::BTreeSet;
use std::path::PathBuf;

const MINUTES: f64 = 30.0;

struct Drive {
    coolant: fn(f64) -> f64,
    volts: f64,
    idle_trim: f64,
    driving_trim: f64,
    boost: f64,
    /// Seconds during which nothing was recorded.
    gap: std::ops::Range<f64>,
    code: bool,
}

const NORMAL: Drive = Drive {
    coolant: |t| (20.0 + t / 5.0).min(90.0),
    volts: 14.2,
    idle_trim: -2.0,
    driving_trim: 1.0,
    boost: 165.0,
    gap: 0.0..0.0,
    code: false,
};

/// Alternates between two minutes of driving and one of idling.
fn check(name: &str, d: &Drive) -> Vec<Finding> {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("trip-{name}.sqlite"));
    let _ = std::fs::remove_file(&path);
    let mut store = Store::open(&path).unwrap();
    let car = store
        .add_vehicle("TEST", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    let start = NewTrip {
        start_ts: 0.0,
        start_coolant_c: None,
        ambient_c: None,
    };
    let trip = store.begin_trip(car, &start).unwrap();
    let mut samples = Vec::new();
    for ts in (0..(MINUTES * 60.0) as u32)
        .map(f64::from)
        .filter(|t| !d.gap.contains(t))
    {
        let driving = ts % 180.0 < 120.0;
        let mut add = |signal, value| samples.push(Sample { ts, signal, value });
        add("engine speed", if driving { 2000.0 } else { 750.0 });
        add("vehicle speed", if driving { 60.0 } else { 0.0 });
        if ts % 5.0 == 0.0 {
            add("coolant temp", (d.coolant)(ts));
            add("control module voltage", d.volts);
            add("short-term fuel trim", 0.0);
            add(
                "long-term fuel trim",
                if driving { d.driving_trim } else { d.idle_trim },
            );
        }
        if ts % 2.0 == 0.0 {
            let hard = ts % 180.0 < 20.0;
            add("boost pressure, asked", if hard { 170.0 } else { 100.0 });
            add("boost pressure", if hard { d.boost } else { 100.0 });
        }
    }
    store.add_samples(trip, &samples).unwrap();
    if d.code {
        store
            .add_snapshot(trip, 60.0, "new pending code P0301")
            .unwrap();
    }
    store.finish_trip(trip).unwrap();
    check_trip(&store, trip).unwrap()
}

#[track_caller]
fn expect(name: &str, d: &Drive, level: Level, title: &str) {
    let all = check(name, d);
    let found = all
        .iter()
        .any(|f| f.level == level && f.title.contains(title));
    assert!(found, "{title}: {all:#?}");
}

#[test]
fn highlights_come_from_the_samples() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("trip-highlights.sqlite");
    let _ = std::fs::remove_file(&path);
    let mut store = Store::open(&path).unwrap();
    let car = store
        .add_vehicle("TEST", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    let start = NewTrip {
        start_ts: 0.0,
        start_coolant_c: None,
        ambient_c: None,
    };
    let trip = store.begin_trip(car, &start).unwrap();
    assert_eq!(highlights(&store, trip).unwrap(), Default::default());
    let all = [
        (0.0, "reference torque", 250.0),
        (0.0, "barometric pressure", 98.0),
        (0.0, "vehicle speed", 0.0),
        (10.0, "vehicle speed", 50.0),
        (30.0, "vehicle speed", 90.0),
        // Nothing was recorded for a while. That time is not counted.
        (500.0, "vehicle speed", 0.0),
        (10.0, "engine speed", 2000.0),
        (30.0, "engine speed", 5000.0),
        (11.0, "engine torque", 90.0),
        (31.0, "engine torque", 80.0),
        (11.0, "manifold pressure", 218.0),
    ];
    let samples = all.map(|(ts, signal, value)| Sample { ts, signal, value });
    store.add_samples(trip, &samples).unwrap();
    let h = highlights(&store, trip).unwrap();
    assert_eq!(h.top_speed_kmh, Some(90.0));
    assert_eq!((h.moving_s, h.standing_s), (20.0, 10.0));
    assert!((h.peak_boost_bar.unwrap() - 1.2).abs() < 0.001);
    assert_eq!(h.peak_torque_nm, Some(225.0));
    // The most power came later than the most torque, at a higher engine speed.
    assert!((h.peak_power_hp.unwrap() - 140.4).abs() < 0.1);
}

#[test]
fn a_normal_drive_is_fine_everywhere() {
    let all = check("normal", &NORMAL);
    assert!(
        all.len() >= 4 && all.iter().all(|f| f.level == Level::Ok),
        "{all:#?}"
    );
}

#[test]
fn every_problem_of_a_drive_is_found() {
    let hot = Drive {
        coolant: |t| if t > 900.0 { 118.0 } else { 90.0 },
        ..NORMAL
    };
    expect("hot", &hot, Level::Act, "too hot");
    let cold = Drive {
        coolant: |_| 60.0,
        ..NORMAL
    };
    expect("cold", &cold, Level::Watch, "warms up slowly");
    let weak = Drive {
        volts: 12.3,
        ..NORMAL
    };
    expect("weak", &weak, Level::Act, "not being charged");
    let leak = Drive {
        idle_trim: 18.0,
        driving_trim: 3.0,
        ..NORMAL
    };
    expect("leak", &leak, Level::Watch, "lean at idle, but not");
    let turbo = Drive {
        boost: 130.0,
        ..NORMAL
    };
    expect("turbo", &turbo, Level::Watch, "turbo delivers less");
    let code = Drive {
        code: true,
        ..NORMAL
    };
    expect("code", &code, Level::Act, "P0301 appeared");
}

#[test]
fn one_odd_temperature_is_not_overheating() {
    let odd = Drive {
        coolant: |t| if t == 900.0 { 130.0 } else { 90.0 },
        ..NORMAL
    };
    assert!(check("odd", &odd).iter().all(|f| f.level != Level::Act));
}

#[test]
fn a_gap_in_the_recording_is_pointed_out() {
    let gap = Drive {
        gap: 600.0..1080.0,
        ..NORMAL
    };
    expect("gap", &gap, Level::NotTested, "not recorded");
}

#[test]
fn a_trip_without_samples_does_not_break_the_check() {
    let empty = Drive {
        gap: 0.0..f64::MAX,
        ..NORMAL
    };
    assert!(check("empty", &empty).is_empty());
}
