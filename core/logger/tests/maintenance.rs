use logger::maintenance::{Due, Service};
use logger::store::Store;
use std::collections::BTreeSet;
use std::path::PathBuf;

const DAY: f64 = 86_400.0;
const NOW: f64 = 1_800_000_000.0;
const OIL: &str = "Engine oil and filter";

fn car(name: &str) -> (Store, i64) {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("service-{name}.sqlite"));
    let _ = std::fs::remove_file(&path);
    let mut store = Store::open(&path).unwrap();
    let car = store
        .add_vehicle("TEST", "6", &BTreeSet::new(), 0.0)
        .unwrap();
    (store, car)
}

fn oil(store: &Store, car: i64, now: f64) -> Service {
    let all = store.maintenance(car, now).unwrap();
    all.into_iter().find(|s| s.item == OIL).unwrap()
}

#[test]
fn nothing_is_guessed_before_the_first_entry() {
    let (store, car) = car("empty");
    let all = store.maintenance(car, NOW).unwrap();
    assert!(all.len() == 8 && all.iter().all(|s| s.due == Due::Unknown));
}

#[test]
fn distance_or_time_makes_a_service_due_whichever_is_first() {
    let (mut store, car) = car("due");
    store.add_service(car, OIL, NOW, Some(40_000.0)).unwrap();
    store.add_odometer(car, NOW, 41_000.0).unwrap();
    assert_eq!(oil(&store, car, NOW).due, Due::Later);
    assert_eq!(oil(&store, car, NOW).due_km, Some(56_000.0));
    // Hardly driven, but nearly a year later.
    assert_eq!(oil(&store, car, NOW + 340.0 * DAY).due, Due::Soon);
    assert_eq!(oil(&store, car, NOW + 370.0 * DAY).due, Due::Overdue);
    store.add_odometer(car, NOW + DAY, 55_500.0).unwrap();
    assert_eq!(oil(&store, car, NOW + DAY).due, Due::Soon);
    store.add_odometer(car, NOW + 2.0 * DAY, 56_100.0).unwrap();
    assert_eq!(oil(&store, car, NOW + 2.0 * DAY).due, Due::Overdue);
    // The most pressing service comes first.
    assert_eq!(
        store.maintenance(car, NOW + 2.0 * DAY).unwrap()[0].item,
        OIL
    );
}

#[test]
fn a_service_without_a_known_distance_still_counts_time() {
    let (mut store, car) = car("no-km");
    store.add_service(car, OIL, NOW, None).unwrap();
    store.add_odometer(car, NOW, 90_000.0).unwrap();
    assert_eq!(oil(&store, car, NOW).due, Due::Later);
    assert_eq!(oil(&store, car, NOW + 370.0 * DAY).due, Due::Overdue);
}

#[test]
fn entries_can_be_taken_back_and_intervals_changed() {
    let (mut store, car) = car("change");
    store
        .add_service(car, OIL, NOW - 90.0 * DAY, Some(40_000.0))
        .unwrap();
    store.add_service(car, OIL, NOW, Some(99_999.0)).unwrap();
    store.undo_service(car, OIL).unwrap();
    assert_eq!(oil(&store, car, NOW).last_km, Some(40_000.0));
    store
        .set_interval(car, OIL, Some(8_000.0), Some(6.0))
        .unwrap();
    store.add_odometer(car, NOW, 48_100.0).unwrap();
    assert_eq!(oil(&store, car, NOW).due, Due::Overdue);
}

#[test]
fn an_item_without_a_record_never_warns() {
    let (mut store, car) = car("blank");
    store.add_odometer(car, NOW, 300_000.0).unwrap();
    store.add_service(car, OIL, NOW, Some(299_000.0)).unwrap();
    let all = store.maintenance(car, NOW).unwrap();
    // The one known item comes first, the blank ones after it.
    assert_eq!((&all[0].item[..], all[0].due), (OIL, Due::Later));
    assert!(all[1..].iter().all(|s| s.due == Due::Unknown));
}

#[test]
fn the_standard_interval_stays_known_after_a_change() {
    let (mut store, car) = car("standard");
    store.set_interval(car, OIL, Some(8_000.0), None).unwrap();
    let oil = oil(&store, car, NOW);
    assert_eq!((oil.every_km, oil.every_months), (Some(8_000.0), None));
    assert_eq!(
        (oil.standard_km, oil.standard_months),
        (Some(16_000.0), Some(12.0))
    );
}
