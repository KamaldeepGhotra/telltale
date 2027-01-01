//! Two made-up months of driving, with one habit changed at a time.

use logger::store::{Finding, Level, NewTrip, Sample, Store};
use scan::insights::{Drive, Insights, Kind, insights, per_100_km};
use std::collections::BTreeSet;
use std::path::PathBuf;

const DAY: f64 = 86_400.0;
const NOW: f64 = 60.0 * DAY;

/// A drive of 15 minutes: lights, then driving, with a stop in the middle.
#[derive(Clone, Copy)]
struct Plan {
    speed: f64,
    minutes: f64,
    warm: bool,
    /// Litres per 100 km while driving.
    use_l: f64,
    /// Seconds to reach the speed, and to stop again.
    speed_up_s: f64,
    stop_s: f64,
    /// At the stop in the middle, the engine switches itself off.
    start_stop: bool,
    ambient: f64,
}

const TOWN: Plan = Plan {
    speed: 50.0,
    minutes: 15.0,
    warm: true,
    use_l: 7.0,
    speed_up_s: 10.0,
    stop_s: 10.0,
    start_stop: false,
    ambient: 10.0,
};

fn record(store: &mut Store, car: i64, start_ts: f64, p: &Plan) {
    let start = NewTrip {
        start_ts,
        start_coolant_c: None,
        ambient_c: None,
    };
    let trip = store.begin_trip(car, &start).unwrap();
    let length = p.minutes * 60.0;
    let mut samples = Vec::new();
    for i in 0..=(length * 2.0) as u32 {
        let t = f64::from(i) / 2.0;
        // Two equal halves. Each stands for a minute, speeds up, drives and stops.
        let half = length / 2.0;
        let (u, second) = (t % half, t >= half && t < length);
        let speed = p.speed
            * ((u - 60.0) / p.speed_up_s)
                .min((half - u) / p.stop_s)
                .clamp(0.0, 1.0);
        let speed = if t == length { 0.0 } else { speed };
        let off = p.start_stop && second && u < 60.0;
        let litres_per_s = if off {
            0.0
        } else if speed == 0.0 {
            0.9 / 3600.0
        } else {
            speed / 3600.0 * p.use_l / 100.0
        };
        let mut add = |signal, value| {
            samples.push(Sample {
                ts: start_ts + t,
                signal,
                value,
            })
        };
        add("vehicle speed", speed.round());
        add("engine speed", if off { 0.0 } else { 1500.0 });
        add("exhaust flow", litres_per_s * 745.0 * 15.7 * 3.6);
        if t % 60.0 == 0.0 {
            add("coolant temp", if p.warm { 90.0 } else { 40.0 });
            add("ambient air temp", p.ambient);
        }
    }
    store.add_samples(trip, &samples).unwrap();
    store.finish_trip(trip).unwrap();
}

/// Ten drives in each month.
fn two_months(name: &str, before: &[Plan], recent: &[Plan]) -> (Store, i64) {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("insights-{name}.sqlite"));
    let _ = std::fs::remove_file(&path);
    let mut store = Store::open(&path).unwrap();
    let car = store
        .add_vehicle("TEST", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    for (month, plans) in [before, recent].into_iter().enumerate() {
        for (i, plan) in plans.iter().enumerate() {
            let day = month as f64 * 30.0 + 1.0 + i as f64 * 2.0;
            record(&mut store, car, day * DAY, plan);
        }
    }
    (store, car)
}

fn look(name: &str, before: &[Plan], recent: &[Plan]) -> Insights {
    let (store, car) = two_months(name, before, recent);
    insights(&store, car, NOW).unwrap()
}

#[track_caller]
fn about<'a>(found: &'a Insights, area: &str) -> &'a Finding {
    let mut list = found.findings.iter();
    list.find(|f| f.area == area)
        .unwrap_or_else(|| panic!("no {area} in {:?}", found.findings))
}

#[test]
fn steady_driving_raises_no_alarm() {
    let found = look("steady", &[TOWN; 10], &[TOWN; 10]);
    assert_eq!(found.drives.len(), 10, "only the last month is shown");
    assert!(found.findings.iter().all(|f| f.level == Level::Ok));
    assert_eq!(about(&found, "Fuel").title, "Your fuel use is steady");
    assert_eq!(about(&found, "Driving style").title, "You drive smoothly");
    assert!(!found.findings.iter().any(|f| f.area == "Short drives"));
}

#[test]
fn a_few_drives_are_shown_but_not_judged() {
    let found = look("few", &[], &[TOWN; 4]);
    assert_eq!(found.drives.len(), 4);
    assert_eq!(found.findings.len(), 1);
    assert_eq!(found.findings[0].level, Level::NotTested);
    assert_eq!(found.findings[0].evidence, "4 of 5 drives recorded.");
}

#[test]
fn a_drive_is_measured_correctly() {
    let found = look("one", &[], &[TOWN]);
    let d: &Drive = &found.drives[0];
    assert_eq!(d.kind, Kind::Town);
    assert!((d.engine_s - 900.0).abs() < 1.0, "{d:?}");
    assert!((d.idle_s - 120.0).abs() < 3.0, "{d:?}");
    assert!((d.idle_l - 0.03).abs() < 0.002, "{d:?}");
    // 380 s at 50 km/h and two ramps of 10 s at half speed, twice.
    assert!((d.km - 2.0 * 380.0 * 50.0 / 3600.0).abs() < 0.1, "{d:?}");
    assert_eq!(d.ambient_c, Some(10.0));
}

#[test]
fn higher_fuel_use_is_noticed_unless_the_cold_explains_it() {
    let thirsty = Plan { use_l: 8.5, ..TOWN };
    let found = look("thirsty", &[TOWN; 10], &[thirsty; 10]);
    let fuel = about(&found, "Fuel");
    assert_eq!(fuel.level, Level::Watch, "{fuel:?}");

    let winter = Plan {
        ambient: -5.0,
        ..thirsty
    };
    let found = look("winter", &[TOWN; 10], &[winter; 10]);
    assert_eq!(about(&found, "Fuel").level, Level::Ok);

    let found = look("thrifty", &[thirsty; 10], &[TOWN; 10]);
    assert_eq!(
        about(&found, "Fuel").title,
        "You are using less fuel than before"
    );
}

#[test]
fn other_roads_are_not_mistaken_for_a_thirsty_car() {
    let highway = Plan {
        speed: 110.0,
        use_l: 5.0,
        speed_up_s: 20.0,
        stop_s: 20.0,
        ..TOWN
    };
    let found = look("roads", &[highway; 10], &[TOWN; 10]);
    assert!(!found.findings.iter().any(|f| f.area == "Fuel"));
    let (store, car) = two_months("highway", &[], &[highway]);
    let found = insights(&store, car, NOW).unwrap();
    assert_eq!(found.drives[0].kind, Kind::Highway);
}

#[test]
fn short_cold_drives_are_compared_with_the_others() {
    let errand = Plan {
        minutes: 5.0,
        warm: false,
        use_l: 12.0,
        ..TOWN
    };
    let mut month = [TOWN; 10];
    month[..4].fill(errand);
    let found = look("errands", &[], &month);
    let evidence = &about(&found, "Short drives").evidence;
    assert!(
        evidence.starts_with("4 of 10 drives ended before the engine was warm. They used"),
        "{evidence}"
    );
}

#[test]
fn start_stop_is_not_counted_as_idling() {
    let saver = Plan {
        start_stop: true,
        ..TOWN
    };
    let found = look("start-stop", &[], &[saver; 10]);
    let d = &found.drives[0];
    assert!((d.idle_s - 60.0).abs() < 3.0, "{d:?}");
    assert!((d.off_s - 60.0).abs() < 1.0, "{d:?}");
    let evidence = &about(&found, "Idling").evidence;
    assert!(
        evidence.contains("off for another 10 minutes"),
        "{evidence}"
    );
}

#[test]
fn hard_driving_is_counted_once_per_event() {
    // 50 km/h in 5 s is 10 km/h per second. In 4 s it is 12.5.
    let hard = Plan {
        speed_up_s: 5.0,
        stop_s: 4.0,
        ..TOWN
    };
    let found = look("hard", &[], &[hard; 10]);
    let d = &found.drives[0];
    assert_eq!((d.hard_accelerations, d.hard_brakings), (2, 2), "{d:?}");
    let evidence = &about(&found, "Driving style").evidence;
    assert!(
        evidence.starts_with("20 hard accelerations and 20 hard stops"),
        "{evidence}"
    );
}

#[test]
fn fill_ups_correct_the_fuel_and_give_a_price() {
    let (mut store, car) = two_months("pump", &[], &[TOWN; 10]);
    let plain = insights(&store, car, NOW).unwrap();
    assert_eq!((plain.correction, plain.price), (None, None));
    let estimate = per_100_km(plain.drives.iter()).unwrap();
    let km: f64 = plain.drives.iter().map(|d| d.km).sum();
    let litres = km * estimate / 100.0 * 1.2;
    store
        .add_fill_up(car, 30.5 * DAY, 1000.0, 40.0, true, None)
        .unwrap();
    store
        .add_fill_up(
            car,
            59.0 * DAY,
            1000.0 + km,
            litres,
            true,
            Some(litres * 1.5),
        )
        .unwrap();
    let fixed = insights(&store, car, NOW).unwrap();
    assert!((fixed.price.unwrap() - 1.5).abs() < 1e-9);
    let ratio = per_100_km(fixed.drives.iter()).unwrap() / estimate;
    assert!((ratio - 1.2).abs() < 1e-6, "{ratio}");
}
