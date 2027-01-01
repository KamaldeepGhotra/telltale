//! What one finished drive says about the condition of the car, as a few numbers.

use crate::assess::{TRIMS, WARM_C, median_of};
use crate::trip::{Points, at, typical, warm_trims};
use logger::store::{Store, Trip};
use logger::trip::RUNNING_ABOVE_RPM;

/// Raise this when drives must be measured again.
pub const VERSION: u32 = 1;

pub const IDLE_TRIM: &str = "idle_trim";
pub const DRIVING_TRIM: &str = "driving_trim";
pub const IDLE_SPREAD: &str = "idle_spread";
pub const CHARGING: &str = "charging";
pub const WARM_UP: &str = "warm_up";
/// Instead of `WARM_UP` if the engine never got hot: what it burned was not enough.
pub const WARM_UP_AT_LEAST: &str = "warm_up_at_least";
pub const WARM_UP_COOLANT: &str = "warm_up_coolant";
pub const WARM_UP_AMBIENT: &str = "warm_up_ambient";

/// The engine speed still falls just after a stop, and rises just before driving off.
const SETTLE_S: f64 = 5.0;
const PULL_AWAY_S: f64 = 3.0;
const ENOUGH_IDLE: usize = 10;
/// Ten minutes at one reading every 5 s.
const ENOUGH_VOLTS: usize = 120;
/// How much of the time the car charges at least this hard.
const CHARGING_HARD: f64 = 0.10;
const COLD_START_C: f64 = 50.0;
const WARMED_UP_C: f64 = 80.0;
const LONGEST_GAP_S: f64 = 10.0;

/// Leaves out everything that this drive cannot tell.
pub fn measure(store: &Store, trip: &Trip) -> rusqlite::Result<Vec<(&'static str, f64)>> {
    let read = |signal| store.samples(trip.id, signal);
    let rpm = read("engine speed")?;
    let speed = read("vehicle speed")?;
    let coolant = read("coolant temp")?;
    let mut all = Vec::new();

    let (_, short, long) = TRIMS[0];
    let (idle, driving) = warm_trims(&read(short)?, &read(long)?, &speed, &rpm, &coolant);
    all.extend(typical(&idle).map(|trim| (IDLE_TRIM, trim)));
    all.extend(typical(&driving).map(|trim| (DRIVING_TRIM, trim)));

    let mut volts = read("control module voltage")?;
    volts.retain(|p| at(&rpm, p.0).is_some_and(|rpm| rpm > RUNNING_ABOVE_RPM));
    all.extend(full_charge(&volts).map(|volts| (CHARGING, volts)));

    all.extend(idle_spread(&rpm, &speed, &coolant).map(|spread| (IDLE_SPREAD, spread)));

    let ambient = read("ambient air temp")?.first().map(|p| p.1);
    let warm_up = warm_up(&coolant, &store.fuel_flow(trip.id)?);
    if let Some(((name, from, fuel), ambient)) = warm_up.zip(ambient) {
        all.extend([
            (name, fuel),
            (WARM_UP_COOLANT, from),
            (WARM_UP_AMBIENT, ambient),
        ]);
    }
    Ok(all)
}

/// The voltage when the car charges hard. Our Jetta lowers it to about 13.4 V much of the time to save
/// fuel, so a typical value shows the kind of drive and not the state of the alternator.
fn full_charge(volts: &Points) -> Option<f64> {
    if volts.len() < ENOUGH_VOLTS {
        return None;
    }
    let mut volts: Vec<f64> = volts.iter().map(|p| p.1).collect();
    volts.sort_by(f64::total_cmp);
    let hard = (volts.len() as f64 * CHARGING_HARD) as usize;
    Some(volts[volts.len() - hard])
}

/// How much the engine speed varies at a typical stop with a warm engine, in rpm.
fn idle_spread(rpm: &Points, speed: &Points, coolant: &Points) -> Option<f64> {
    let idling = |p: &(f64, f64)| {
        p.1 > RUNNING_ABOVE_RPM
            && at(speed, p.0) == Some(0.0)
            && at(coolant, p.0).is_some_and(|c| c >= WARM_C)
    };
    let stops = rpm.chunk_by(|a, b| idling(a) == idling(b) && b.0 - a.0 <= LONGEST_GAP_S);
    median_of(stops.filter(|stop| idling(&stop[0])).filter_map(|stop| {
        let (from, to) = (stop[0].0 + SETTLE_S, stop[stop.len() - 1].0 - PULL_AWAY_S);
        let settled: Vec<f64> = stop
            .iter()
            .filter(|p| p.0 >= from && p.0 <= to)
            .map(|p| p.1)
            .collect();
        (settled.len() >= ENOUGH_IDLE).then(|| crate::assess::mean_and_spread(&settled).1)
    }))
}

/// The engine's temperature at a cold start, and the fuel it then needed per degree, in millilitres.
/// The burned fuel makes the heat, so this compares a slow drive with a fast one. Minutes would not.
fn warm_up(coolant: &Points, fuel: &Points) -> Option<(&'static str, f64, f64)> {
    let start = coolant.first().filter(|p| p.1 <= COLD_START_C)?;
    let hot = coolant.iter().find(|p| p.1 >= WARMED_UP_C);
    let (name, end) = match hot {
        Some(hot) => (WARM_UP, hot),
        None => (WARM_UP_AT_LEAST, coolant.last()?),
    };
    let burned: Vec<_> = fuel
        .iter()
        .filter(|p| p.0 >= start.0 && p.0 <= end.0)
        .collect();
    let (first, last) = (burned.first()?, burned.last()?);
    let steps = || {
        burned
            .windows(2)
            .map(|p| (p[1].0 - p[0].0, p[0].1 + p[1].1))
    };
    let longest = steps()
        .map(|s| s.0)
        .fold((first.0 - start.0).max(end.0 - last.0), f64::max);
    if longest > LONGEST_GAP_S {
        return None;
    }
    let litres: f64 = steps().map(|(seconds, sum)| seconds * sum / 2.0).sum();
    let degrees = end.1.max(WARMED_UP_C) - start.1;
    Some((name, start.1, litres * 1000.0 / degrees))
}
