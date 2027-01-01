use logger::fuel::tanks;
use logger::store::{NewTrip, Sample, Store};
use std::collections::BTreeSet;
use std::path::PathBuf;

const DAY: f64 = 86_400.0;

/// One drive a day at 60 km/h. The estimate says 6 L/100 km.
fn store(name: &str, drives: u32, km_each: f64) -> (Store, i64) {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("fuel-{name}.sqlite"));
    let _ = std::fs::remove_file(&path);
    let mut store = Store::open(&path).unwrap();
    let car = store
        .add_vehicle("TEST", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    for day in 1..=drives {
        let start = NewTrip {
            start_ts: f64::from(day) * DAY,
            start_coolant_c: None,
            ambient_c: None,
        };
        let trip = store.begin_trip(car, &start).unwrap();
        let samples: Vec<Sample> = (0..=(km_each * 12.0) as u32)
            .flat_map(|i| {
                let ts = start.start_ts + f64::from(i) * 5.0;
                let kg_per_h = 3.6 * 0.745 * 15.7;
                [("vehicle speed", 60.0), ("exhaust flow", kg_per_h)]
                    .map(|(signal, value)| Sample { ts, signal, value })
            })
            .collect();
        store.add_samples(trip, &samples).unwrap();
        store.finish_trip(trip).unwrap();
    }
    (store, car)
}

#[test]
fn partial_fill_ups_count_towards_the_next_full_tank() {
    let (mut store, car) = store("partial", 0, 0.0);
    let fills = [
        (1.0, 1000.0, 40.0, true),
        (2.0, 1300.0, 10.0, false),
        (3.0, 1500.0, 25.0, true),
    ];
    for (day, km, litres, full) in fills {
        store
            .add_fill_up(car, day * DAY, km, litres, full, None)
            .unwrap();
    }
    let fills = store.fill_ups(car).unwrap();
    let tanks = tanks(&fills);
    assert_eq!(tanks.len(), 1);
    assert_eq!((tanks[0].km, tanks[0].litres), (500.0, 35.0));
    assert!((tanks[0].per_100_km() - 7.0).abs() < 1e-9);

    store.delete_fill_up(fills[1].id).unwrap();
    assert_eq!(store.fill_ups(car).unwrap().len(), 2);
}

fn correction(name: &str, recorded_km: f64, odometer_km: f64, litres: f64) -> Option<f64> {
    let (mut store, car) = store(name, 10, recorded_km / 10.0);
    for (ts, km, litres) in [(0.5, 1000.0, 40.0), (11.0, 1000.0 + odometer_km, litres)] {
        store
            .add_fill_up(car, ts * DAY, km, litres, true, None)
            .unwrap();
    }
    store.fuel_correction(car).unwrap()
}

#[test]
fn the_pump_corrects_the_estimate() {
    // 200 km with 13.2 L is 6.6 L/100 km, a tenth more than estimated. Not every drive was recorded.
    let factor = correction("plain", 160.0, 200.0, 13.2).unwrap();
    assert!((factor - 1.1).abs() < 0.01, "{factor}");
}

#[test]
fn an_unfair_comparison_changes_nothing() {
    assert_eq!(correction("unrecorded", 100.0, 200.0, 13.2), None);
    assert_eq!(correction("short", 80.0, 80.0, 5.0), None);
    assert_eq!(correction("forgotten", 200.0, 200.0, 3.0), None);
    let (store, car) = store("none", 1, 10.0);
    assert_eq!(store.fuel_correction(car).unwrap(), None);
}
