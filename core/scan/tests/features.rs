//! Made-up drives with known values.

use logger::store::{NewTrip, Sample, Store, Trip};
use scan::features::measure;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// What the car shows at one moment.
#[derive(Clone, Copy)]
struct Now {
    rpm: f64,
    speed: f64,
    coolant: f64,
    long_trim: f64,
}

const IDLE: Now = Now {
    rpm: 750.0,
    speed: 0.0,
    coolant: 90.0,
    long_trim: -3.0,
};
const DRIVING: Now = Now {
    rpm: 2000.0,
    speed: 50.0,
    coolant: 90.0,
    long_trim: -2.0,
};
const LITRES_PER_S: f64 = 0.001;

fn drive(name: &str, seconds: u32, at: impl Fn(f64) -> Now) -> BTreeMap<&'static str, f64> {
    drive_without(name, seconds, "", at)
}

fn drive_without(
    name: &str,
    seconds: u32,
    missing: &str,
    at: impl Fn(f64) -> Now,
) -> BTreeMap<&'static str, f64> {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("features-{name}.sqlite"));
    let _ = std::fs::remove_file(&path);
    let mut store = Store::open(&path).unwrap();
    let car = store
        .add_vehicle("TEST", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    let start = NewTrip {
        start_ts: 1000.0,
        start_coolant_c: None,
        ambient_c: None,
    };
    let id = store.begin_trip(car, &start).unwrap();
    let mut samples = Vec::new();
    for i in 0..=seconds * 2 {
        let t = f64::from(i) / 2.0;
        let now = at(t);
        let mut add = |signal, value| {
            if signal != missing {
                samples.push(Sample {
                    ts: 1000.0 + t,
                    signal,
                    value,
                });
            }
        };
        add("engine speed", now.rpm);
        add("vehicle speed", now.speed);
        if i % 4 == 0 {
            add("exhaust flow", LITRES_PER_S * 745.0 * 15.7 * 3.6);
        }
        if i % 10 == 0 {
            add("coolant temp", now.coolant);
            add("short-term fuel trim", 0.0);
            add("long-term fuel trim", now.long_trim);
            // The car charges hard only some of the time, to save fuel.
            let hard = i % 50 == 0;
            add("control module voltage", if hard { 14.6 } else { 13.4 });
        }
        if i % 120 == 0 {
            add("ambient air temp", 4.0);
        }
    }
    store.add_samples(id, &samples).unwrap();
    store.finish_trip(id).unwrap();
    let trip: Trip = store.trips().unwrap().remove(0);
    measure(&store, &trip).unwrap().into_iter().collect()
}

#[track_caller]
fn near(value: f64, wanted: f64) {
    assert!(
        (value - wanted).abs() <= wanted.abs() * 0.01,
        "{value} is not {wanted}"
    );
}

#[test]
fn each_signal_is_measured() {
    // From 20 °C, 0.25 °C more every second, so 80 °C after 240 s.
    let found = drive("each", 620, |t| Now {
        coolant: (20.0 + t / 4.0).min(90.0),
        ..if t < 400.0 { DRIVING } else { IDLE }
    });
    near(found["idle_trim"], -3.0);
    near(found["driving_trim"], -2.0);
    near(found["charging"], 14.6);
    assert_eq!(found["idle_spread"], 0.0);
    near(found["warm_up"], LITRES_PER_S * 1000.0 * 240.0 / 60.0);
    assert_eq!(found["warm_up_coolant"], 20.0);
    assert_eq!(found["warm_up_ambient"], 4.0);
}

#[test]
fn start_stop_and_rolling_to_a_stop_do_not_look_like_a_rough_idle() {
    let found = drive("start-stop", 600, |t| {
        let u = t % 100.0;
        // Rolls to a stop with falling revs, idles, switches off, starts again and pulls away.
        match u {
            _ if u < 40.0 => DRIVING,
            _ if u < 44.0 => Now {
                rpm: 1500.0 - (u - 40.0) * 180.0,
                ..IDLE
            },
            _ if u < 60.0 => IDLE,
            _ if u < 80.0 => Now { rpm: 0.0, ..IDLE },
            _ if u < 83.0 => Now {
                rpm: 1200.0,
                ..IDLE
            },
            _ if u < 98.0 => IDLE,
            _ => Now {
                rpm: 1400.0,
                ..IDLE
            },
        }
    });
    assert!(found["idle_spread"] < 1.0, "{found:?}");
}

#[test]
fn a_hunting_idle_is_measured() {
    let found = drive("hunting", 300, |t| Now {
        rpm: 750.0 + 30.0 * (t * 1.7).sin(),
        ..IDLE
    });
    assert!((found["idle_spread"] - 21.2).abs() < 1.0, "{found:?}");
}

#[test]
fn a_warm_start_or_a_drive_that_stays_cold_has_no_warm_up() {
    let warm = drive("warm", 300, |t| Now {
        coolant: (60.0 + t).min(90.0),
        ..DRIVING
    });
    let cold = drive("cold", 300, |t| Now {
        coolant: 10.0 + t / 10.0,
        ..DRIVING
    });
    for found in [&warm, &cold] {
        assert!(!found.contains_key("warm_up"), "{found:?}");
    }
    assert!(!warm.contains_key("charging"), "too short to judge");
    assert!(!cold.contains_key("driving_trim"), "a cold engine differs");
}

#[test]
fn a_missing_signal_leaves_the_others() {
    let warming = |t: f64| Now {
        coolant: (20.0 + t / 2.0).min(90.0),
        ..if t < 300.0 { DRIVING } else { IDLE }
    };
    for (missing, lost, others) in [
        ("exhaust flow", "warm_up", 4),
        ("ambient air temp", "warm_up", 4),
        ("control module voltage", "charging", 6),
        ("long-term fuel trim", "idle_trim", 5),
    ] {
        let found = drive_without("missing", 620, missing, warming);
        assert!(!found.contains_key(lost), "without {missing}: {found:?}");
        assert_eq!(found.len(), others, "without {missing}: {found:?}");
    }
}

#[test]
fn an_engine_that_never_gets_hot_says_how_much_fuel_was_not_enough() {
    let found = drive("plateau", 1200, |t| Now {
        coolant: (20.0 + t / 4.0).min(70.0),
        ..DRIVING
    });
    // 1200 s of fuel did not raise it by the 60 degrees to 80.
    near(
        found["warm_up_at_least"],
        LITRES_PER_S * 1000.0 * 1200.0 / 60.0,
    );
    assert_eq!(found["warm_up_coolant"], 20.0);
}
