//! Learning what is normal, from the results of made-up drives.

use logger::store::{Level, NewTrip, Store};
use protocol::session::CodeKind;
use scan::baseline::{Signal, wear};
use scan::features::VERSION;
use std::collections::BTreeSet;
use std::path::PathBuf;

const DAY: f64 = 86_400.0;

struct Car {
    store: Store,
    id: i64,
    drives: u32,
}

impl Car {
    fn new(name: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("wear-{name}.sqlite"));
        let _ = std::fs::remove_file(&path);
        let mut store = Store::open(&path).unwrap();
        let id = store
            .add_vehicle("TEST", "6", &BTreeSet::new(), 0.0)
            .unwrap();
        Self {
            store,
            id,
            drives: 0,
        }
    }

    fn now(&self) -> f64 {
        f64::from(self.drives) * DAY
    }

    /// One drive a day.
    fn drive(&mut self, values: &[(&str, f64)]) {
        self.drives += 1;
        let start = NewTrip {
            start_ts: self.now(),
            start_coolant_c: None,
            ambient_c: None,
        };
        let trip = self.store.begin_trip(self.id, &start).unwrap();
        self.store.finish_trip(trip).unwrap();
        self.store.save_features(trip, VERSION, values).unwrap();
    }

    fn drives(&mut self, feature: &str, values: impl IntoIterator<Item = f64>) {
        for value in values {
            self.drive(&[(feature, value)]);
        }
    }

    fn start(&mut self, celsius: f64, fuel: f64) {
        self.start_at(celsius, celsius, fuel);
    }

    fn start_at(&mut self, coolant: f64, ambient: f64, fuel: f64) {
        self.drive(&[
            ("warm_up", fuel),
            ("warm_up_coolant", coolant),
            ("warm_up_ambient", ambient),
        ]);
    }

    /// The engine never got hot, although it burned this much.
    fn never_hot(&mut self, celsius: f64, fuel: f64) {
        self.drive(&[
            ("warm_up_at_least", fuel),
            ("warm_up_coolant", celsius),
            ("warm_up_ambient", celsius),
        ]);
    }

    /// The only signal these drives have.
    fn signal(&mut self) -> Signal {
        let mut all = wear(&mut self.store, self.id).unwrap().signals;
        assert_eq!(all.len(), 1, "a signal that was never measured is left out");
        all.remove(0)
    }

    #[track_caller]
    fn expect(&mut self, level: Level, title: &str) -> Signal {
        let signal = self.signal();
        assert_eq!(
            (signal.finding.level, &signal.finding.title[..]),
            (level, title),
            "{}",
            signal.finding.evidence
        );
        signal
    }
}

const TRIM: &str = "idle_trim";
const NORMAL: &str = "Normal for your car";
const MORE_FUEL: &str = "The engine needs more extra fuel than it used to";
const SLOW_WARM_UP: &str = "The engine warms up more slowly than it used to";

#[test]
fn learning_counts_drives() {
    let mut car = Car::new("learning");
    car.drives(TRIM, [-3.0; 4]);
    car.drive(&[]);
    let signal = car.expect(Level::NotTested, "Learning: 4 of 10 drives");
    assert_eq!(signal.normal, None);
    assert_eq!(signal.points.len(), 4);
}

#[test]
fn ten_drives_are_learned_but_not_yet_compared() {
    let mut car = Car::new("learned");
    car.drives(TRIM, [-3.0; 12]);
    let title = "Normal is learned. 3 more drives until the first comparison";
    let signal = car.expect(Level::NotTested, title);
    assert_eq!(signal.normal, Some((-7.0, 1.0)));
}

#[test]
fn a_steady_car_is_normal() {
    let mut car = Car::new("steady");
    car.drives(TRIM, [-3.0; 30]);
    car.expect(Level::Ok, NORMAL);
}

#[test]
fn one_or_three_odd_drives_raise_nothing() {
    let mut car = Car::new("odd");
    car.drives(TRIM, [-3.0; 14]);
    car.drives(TRIM, [3.0]);
    car.expect(Level::Ok, NORMAL);
    car.drives(TRIM, [3.0; 2]);
    car.expect(Level::Ok, NORMAL);
}

#[test]
fn four_of_five_raise_a_warning() {
    let mut car = Car::new("four");
    car.drives(TRIM, [-3.0; 11]);
    car.drives(TRIM, [3.0; 4]);
    let signal = car.expect(Level::Watch, MORE_FUEL);
    assert_eq!(
        signal.finding.evidence,
        "Normal is -3.0 %. The latest 5 drives that show it: +3.0 %. 4 of 5 are off."
    );
    assert!(signal.finding.check_first.contains("learn again"));
    assert!(signal.finding.causes.contains("can cause"));
}

#[test]
fn changes_in_opposite_directions_raise_nothing() {
    let mut car = Car::new("opposite");
    car.drives(TRIM, [0.0; 10]);
    car.drives(TRIM, [6.0, -6.0, 6.0, -6.0, 6.0]);
    car.expect(Level::Ok, NORMAL);
}

#[test]
fn a_better_idle_is_no_warning() {
    let mut car = Car::new("better");
    car.drives("idle_spread", [30.0; 10]);
    car.drives("idle_spread", [5.0; 5]);
    car.expect(Level::Ok, NORMAL);
    car.drives("idle_spread", [45.0; 5]);
    car.expect(Level::Watch, "The idle is less steady than it used to be");
}

#[test]
fn a_lower_charging_voltage_is_noticed() {
    let mut car = Car::new("charging");
    car.drives("charging", [14.6; 10]);
    car.drives("charging", [14.2; 5]);
    car.expect(Level::Ok, NORMAL);
    car.drives("charging", [14.0; 5]);
    let title = "The charging voltage is lower than it used to be";
    car.expect(Level::Watch, title);
}

#[test]
fn a_noisy_normal_widens_the_limit() {
    let mut car = Car::new("noisy");
    // Typically 2 points from the middle, so the limit is 3 x 1.4826 x 2 = 8.9.
    car.drives(TRIM, [-2.0, 2.0, -2.0, 2.0, 0.0, -2.0, 2.0, -2.0, 2.0, 0.0]);
    car.drives(TRIM, [8.0; 5]);
    car.expect(Level::Ok, NORMAL);
    car.drives(TRIM, [9.5; 5]);
    car.expect(Level::Watch, MORE_FUEL);
}

#[test]
fn slow_drift_is_caught_because_normal_stays_fixed() {
    let mut car = Car::new("drift");
    car.drives(TRIM, [0.0; 10]);
    car.drives(TRIM, (1..=10).map(|i| f64::from(i) * 0.3));
    car.expect(Level::Ok, NORMAL);
    car.drives(TRIM, (11..=20).map(|i| f64::from(i) * 0.3));
    car.expect(Level::Watch, MORE_FUEL);
}

#[test]
fn drives_with_an_open_code_do_not_count() {
    let mut car = Car::new("code");
    let code = ["P0171".to_string()];
    car.store
        .update_codes(car.id, 1.0, CodeKind::Stored, &code)
        .unwrap();
    car.drives(TRIM, [8.0; 3]);
    let now = car.now();
    car.store
        .update_codes(car.id, now + 1.0, CodeKind::Stored, &[])
        .unwrap();
    car.drives(TRIM, [0.0; 2]);
    let signal = car.expect(Level::NotTested, "Learning: 2 of 10 drives");
    let note = "Drives with a trouble code do not count.";
    assert_eq!(signal.finding.evidence, note);
    car.drives(TRIM, [0.0; 13]);
    car.expect(Level::Ok, NORMAL);
}

#[test]
fn an_unhealthy_normal_is_not_used() {
    let mut car = Car::new("unhealthy");
    car.drives(TRIM, [14.0; 20]);
    let signal = car.expect(Level::NotTested, "Not usable as normal");
    assert_eq!(signal.normal, None);
}

#[test]
fn learning_again_starts_from_zero() {
    let mut car = Car::new("again");
    car.drives(TRIM, [-3.0; 10]);
    car.drives(TRIM, [4.0; 5]);
    car.expect(Level::Watch, MORE_FUEL);
    let now = car.now();
    car.store.learn_again(car.id, now).unwrap();
    assert!(
        wear(&mut car.store, car.id).unwrap().signals.is_empty(),
        "nothing is known yet"
    );
    car.drives(TRIM, [4.0; 15]);
    car.expect(Level::Ok, NORMAL);
}

#[test]
fn warm_ups_are_compared_only_at_similar_temperatures() {
    let mut car = Car::new("season");
    for _ in 0..10 {
        car.start(10.0, 2.0);
    }
    car.expect(Level::Ok, NORMAL);
    for _ in 0..4 {
        car.start(-15.0, 2.8);
    }
    let signal = car.expect(Level::Ok, NORMAL);
    assert_eq!(signal.points.len(), 5, "the cold ones are not compared yet");
    for _ in 0..10 {
        car.start(-15.0, 2.8);
    }
    let signal = car.expect(Level::Ok, NORMAL);
    assert_eq!(signal.normal, Some((80.0, 120.0)));
    assert!(signal.points.iter().all(|p| (p.1 - 100.0).abs() < 1e-9));
}

#[test]
fn a_slower_warm_up_at_the_same_temperature_is_noticed() {
    let mut car = Car::new("thermostat");
    for i in 0..10 {
        car.start(f64::from(i % 3), 2.0);
    }
    for i in 0..5 {
        car.start(f64::from(i % 3), 2.8);
    }
    let signal = car.expect(Level::Watch, SLOW_WARM_UP);
    assert!(
        signal.finding.evidence.contains("40 % more fuel"),
        "{}",
        signal.finding.evidence
    );
    // A few warmer days do not repair it. After a month, the old starts say nothing any more.
    for _ in 0..3 {
        car.start(25.0, 2.0);
    }
    car.expect(Level::Watch, SLOW_WARM_UP);
    car.drives += 30;
    car.start(25.0, 2.0);
    let title = "Learning for this temperature: 4 of 5 similar starts";
    car.expect(Level::NotTested, title);
}

#[test]
fn three_slow_warm_ups_raise_nothing() {
    let mut car = Car::new("three");
    for fuel in [2.0; 12].into_iter().chain([2.8; 3]) {
        car.start(0.0, fuel);
    }
    car.expect(Level::Ok, NORMAL);
}

#[test]
fn both_temperatures_must_be_similar() {
    for (name, coolant, ambient) in [("coolant", 20.0, 0.0), ("ambient", 0.0, 20.0)] {
        let mut car = Car::new(name);
        for _ in 0..5 {
            car.start(0.0, 2.0);
        }
        for _ in 0..4 {
            car.start_at(coolant, ambient, 2.8);
        }
        let title = "Learning for this temperature: 4 of 5 similar starts";
        car.expect(Level::NotTested, title);
    }
}

#[test]
fn an_engine_that_no_longer_gets_hot_is_noticed() {
    let mut car = Car::new("plateau");
    for _ in 0..12 {
        car.start(0.0, 2.0);
    }
    // Short errands end too early to say anything.
    for _ in 0..10 {
        car.never_hot(0.0, 1.0);
    }
    let signal = car.expect(Level::Ok, NORMAL);
    assert_eq!(signal.points.len(), 7);
    for _ in 0..4 {
        car.never_hot(0.0, 4.0);
    }
    car.expect(Level::Watch, SLOW_WARM_UP);
}

#[test]
fn a_change_while_learning_is_not_learned_as_normal() {
    for (feature, before, after) in [
        (TRIM, -3.0, 5.0),
        ("charging", 14.6, 13.6),
        ("idle_spread", 5.0, 25.0),
    ] {
        for good in 3..=7 {
            let mut car = Car::new(&format!("split-{feature}-{good}"));
            car.drives(feature, vec![before; good]);
            car.drives(feature, vec![after; 15 - good]);
            let signal = car.expect(Level::NotTested, "Not usable as normal");
            assert!(signal.finding.evidence.contains("changed while"));
        }
    }
}

#[test]
fn drives_that_differ_wildly_are_no_normal() {
    let mut car = Car::new("wild");
    car.drives(
        TRIM,
        [-8.0, 8.0, -8.0, 8.0, 0.0].into_iter().cycle().take(15),
    );
    let signal = car.expect(Level::NotTested, "Not usable as normal");
    assert!(signal.finding.evidence.contains("differ too much"));

    let mut car = Car::new("wild-starts");
    for fuel in [1.0, 1.2, 2.0, 3.0, 3.2, 3.1, 3.1, 3.1, 3.1, 3.1] {
        car.start(0.0, fuel);
    }
    car.expect(Level::NotTested, "Not usable as normal");
}

#[test]
fn a_drive_cut_into_pieces_counts_once() {
    let mut car = Car::new("pieces");
    car.drives(TRIM, [-3.0; 14]);
    let begin = car.now() + DAY;
    for i in 0..5 {
        let start = NewTrip {
            start_ts: begin + f64::from(i) * 200.0,
            start_coolant_c: None,
            ambient_c: None,
        };
        let trip = car.store.begin_trip(car.id, &start).unwrap();
        car.store.finish_trip(trip).unwrap();
        car.store
            .save_features(trip, VERSION, &[(TRIM, 3.0)])
            .unwrap();
    }
    let signal = car.expect(Level::Ok, NORMAL);
    assert_eq!(signal.points.len(), 15);
}

#[test]
fn a_drive_on_which_a_code_appears_does_not_count() {
    let mut car = Car::new("midway");
    let start = NewTrip {
        start_ts: 100.0,
        start_coolant_c: None,
        ambient_c: None,
    };
    let trip = car.store.begin_trip(car.id, &start).unwrap();
    let sample = |ts| logger::store::Sample {
        ts,
        signal: "engine speed",
        value: 2000.0,
    };
    car.store
        .add_samples(trip, &[sample(100.0), sample(900.0)])
        .unwrap();
    car.store.finish_trip(trip).unwrap();
    car.store
        .save_features(trip, VERSION, &[(TRIM, 0.0)])
        .unwrap();
    let code = ["P0171".to_string()];
    for (ts, codes) in [(500.0, &code[..]), (1000.0, &[])] {
        car.store
            .update_codes(car.id, ts, CodeKind::Pending, codes)
            .unwrap();
    }
    car.expect(Level::NotTested, "Learning: 0 of 10 drives");
}

#[test]
fn a_drive_that_is_still_recorded_is_left_alone() {
    let mut car = Car::new("recording");
    car.drives(TRIM, [0.0]);
    let start = NewTrip {
        start_ts: car.now() + DAY,
        start_coolant_c: None,
        ambient_c: None,
    };
    let open = car.store.begin_trip(car.id, &start).unwrap();
    car.expect(Level::NotTested, "Learning: 1 of 10 drives");
    assert_eq!(car.store.features(open, VERSION).unwrap(), None);
}

#[test]
fn less_fuel_than_before_is_noticed_too() {
    let mut car = Car::new("less");
    car.drives(TRIM, [0.0; 10]);
    car.drives(TRIM, [-5.0; 5]);
    car.expect(Level::Watch, "The engine needs less fuel than it used to");
}

#[test]
fn the_overview_shows_wear() {
    let mut car = Car::new("overview");
    car.drives(TRIM, [-3.0; 15]);
    let now = car.now();
    let found = scan::overview(&mut car.store, car.id, now).unwrap();
    assert!(found.findings.is_empty(), "{:?}", found.findings);
    car.drives(TRIM, [3.0; 5]);
    let now = car.now();
    let found = scan::overview(&mut car.store, car.id, now).unwrap();
    assert_eq!(found.level, Level::Watch);
    assert_eq!(found.findings[0].title, MORE_FUEL);
}
