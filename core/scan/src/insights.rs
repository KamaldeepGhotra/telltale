//! Driving habits and fuel use, from the recorded drives of the last month.
//!
//! These rules need no learned picture of the car. Each says what was counted, so it can be checked.

use crate::assess::{finding, median_of};
use crate::trip::at;
use logger::store::{Finding, Level, Store, Trip};
use logger::trip::RUNNING_ABOVE_RPM;

const DAY_S: f64 = 86_400.0;
pub const PERIOD_DAYS: f64 = 30.0;
/// With fewer drives, one unusual day would decide everything.
pub const ENOUGH_DRIVES: usize = 5;
/// The engine ran only for a moment, such as to move the car or for a scan.
const SHORTEST_S: f64 = 60.0;
const LONGEST_GAP_S: f64 = 10.0;
const WARM_C: f64 = 75.0;
const HIGHWAY_KMH: f64 = 80.0;
/// 5 and 6 mph per second, held for a second. Verizon Connect uses these limits for vehicle fleets.
const HARD_ACCELERATION: f64 = 8.0;
const HARD_BRAKING: f64 = 9.7;
/// Hard driving is counted per 100 km, which says nothing after a few kilometres.
const ENOUGH_KM: f64 = 50.0;
/// Hard moments closer together than this are one, because the speed hovers around the limit.
const SAME_MOMENT_S: f64 = 3.0;
const ENOUGH_TO_COMPARE: usize = 3;
/// Traffic and weather move the fuel use by less than this from month to month.
const CHANGED: f64 = 0.10;
/// Colder by this much explains a higher fuel use.
const COLDER_C: f64 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// It ended before the engine was warm.
    Cold,
    Town,
    /// Most of the distance was at 80 km/h or more.
    Highway,
}

/// What matters about one drive.
#[derive(Debug, Clone, PartialEq)]
pub struct Drive {
    pub trip: i64,
    pub ts: f64,
    pub kind: Kind,
    pub km: f64,
    /// Missing if the car does not report its exhaust flow.
    pub litres: Option<f64>,
    /// With the engine on, standing still or not.
    pub engine_s: f64,
    pub idle_s: f64,
    pub idle_l: f64,
    /// Switched off in the middle of a drive, usually by start-stop.
    pub off_s: f64,
    pub hard_accelerations: u32,
    pub hard_brakings: u32,
    pub ambient_c: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Insights {
    /// Of the last 30 days, oldest first.
    pub drives: Vec<Drive>,
    /// How far the fuel estimate was off at the pump. Already applied to every number here.
    pub correction: Option<f64>,
    /// For one litre, at the latest fill-up with a price.
    pub price: Option<f64>,
    pub findings: Vec<Finding>,
}

pub fn insights(store: &Store, vehicle: i64, now: f64) -> rusqlite::Result<Insights> {
    let correction = store.fuel_correction(vehicle)?;
    let start = now - PERIOD_DAYS * DAY_S;
    let mut drives = Vec::new();
    for trip in store.trips_since(vehicle, start - PERIOD_DAYS * DAY_S)? {
        drives.extend(summarize(store, &trip, correction.unwrap_or(1.0))?);
    }
    let recent = drives.split_off(drives.partition_point(|d| d.ts <= start));
    let paid = store.fill_ups(vehicle)?.into_iter().rev();
    let price = paid
        .filter(|f| f.litres > 0.0)
        .find_map(|f| Some(f.paid? / f.litres));
    Ok(Insights {
        findings: judge(&drives, &recent),
        drives: recent,
        correction,
        price,
    })
}

/// Litres per 100 km of several drives together.
pub fn per_100_km<'a>(drives: impl Iterator<Item = &'a Drive>) -> Option<f64> {
    let (km, litres) = drives
        .filter_map(|d| Some((d.km, d.litres?)))
        .fold((0.0, 0.0), |sum, d| (sum.0 + d.0, sum.1 + d.1));
    (km >= 1.0).then_some(litres / km * 100.0)
}

fn summarize(store: &Store, trip: &Trip, correction: f64) -> rusqlite::Result<Option<Drive>> {
    let end = trip.end_ts.unwrap_or(trip.start_ts);
    let Some(km) = trip
        .distance_km
        .filter(|_| end - trip.start_ts >= SHORTEST_S)
    else {
        return Ok(None);
    };
    let read = |signal| store.samples(trip.id, signal);
    let speed = read("vehicle speed")?;
    let rpm = read("engine speed")?;
    let fuel = store.fuel_flow(trip.id)?;

    let (mut engine_s, mut off_s, mut idle_s, mut idle_l, mut fast_km) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (from, to, rpm) in steps(&rpm, end) {
        if rpm > RUNNING_ABOVE_RPM {
            engine_s += to - from;
        } else {
            off_s += to - from;
        }
    }
    for (from, to, speed) in steps(&speed, end) {
        let seconds = to - from;
        if speed >= HIGHWAY_KMH {
            fast_km += speed * seconds / 3600.0;
        } else if speed == 0.0 && at(&rpm, from).is_some_and(|rpm| rpm > RUNNING_ABOVE_RPM) {
            idle_s += seconds;
            idle_l += at(&fuel, from).unwrap_or(0.0) * correction * seconds;
        }
    }
    let warm = read("coolant temp")?.iter().any(|p| p.1 >= WARM_C);
    let kind = if !warm {
        Kind::Cold
    } else if fast_km > km / 2.0 {
        Kind::Highway
    } else {
        Kind::Town
    };
    Ok(Some(Drive {
        trip: trip.id,
        ts: trip.start_ts,
        kind,
        km,
        litres: trip.fuel_used_l.map(|l| l * correction),
        engine_s,
        idle_s,
        idle_l,
        off_s,
        hard_accelerations: hard(&speed, |change| change >= HARD_ACCELERATION),
        hard_brakings: hard(&speed, |change| -change >= HARD_BRAKING),
        ambient_c: median_of(read("ambient air temp")?.iter().map(|p| p.1)),
    }))
}

/// Each reading with the time until the next one, without gaps and without the time after the drive.
fn steps(points: &[(f64, f64)], end: f64) -> impl Iterator<Item = (f64, f64, f64)> {
    points
        .windows(2)
        .map(|p| (p[0].0, p[1].0, p[0].1))
        .filter(move |(from, to, _)| to - from <= LONGEST_GAP_S && *to <= end)
}

/// How often the speed changed hard, in km/h per second, measured over at least one second. A change
/// that lasts for several readings counts once.
fn hard(speed: &[(f64, f64)], is_hard: impl Fn(f64) -> bool) -> u32 {
    let (mut count, mut last, mut first) = (0, f64::MIN, 0);
    for (i, now) in speed.iter().enumerate() {
        // The latest reading that is at least a second old.
        while first + 1 < i && now.0 - speed[first + 1].0 >= 1.0 {
            first += 1;
        }
        let seconds = now.0 - speed[first].0;
        let known = (1.0..2.5).contains(&seconds);
        if known && is_hard((now.1 - speed[first].1) / seconds) {
            count += u32::from(now.0 - last > SAME_MOMENT_S);
            last = now.0;
        }
    }
    count
}

fn judge(before: &[Drive], recent: &[Drive]) -> Vec<Finding> {
    if recent.len() < ENOUGH_DRIVES {
        let evidence = format!("{} of {ENOUGH_DRIVES} drives recorded.", recent.len());
        let title = "Still learning how you drive";
        return vec![finding("Learning", Level::NotTested, title, evidence)];
    }
    let mut all = Vec::new();
    all.extend(fuel_trend(before, recent));
    all.extend(cold_drives(recent));
    all.extend(idling(recent));
    all.extend(hard_driving(recent));
    all
}

/// Compares drives of the same kind, because a month with more town driving always needs more fuel.
fn fuel_trend(before: &[Drive], recent: &[Drive]) -> Option<Finding> {
    const AREA: &str = "Fuel";
    let of = |drives: &[Drive], kind| -> Vec<Drive> {
        let same = drives
            .iter()
            .filter(|d| d.kind == kind && d.km >= 1.0 && d.litres.is_some());
        same.cloned().collect()
    };
    let (kind, old, new) = [(Kind::Town, "town"), (Kind::Highway, "highway")]
        .map(|(kind, name)| (name, of(before, kind), of(recent, kind)))
        .into_iter()
        .filter(|(_, old, new)| old.len().min(new.len()) >= ENOUGH_DRIVES)
        .max_by_key(|(_, _, new)| new.len())?;
    let typical =
        |drives: &[Drive]| median_of(drives.iter().filter_map(|d| per_100_km([d].into_iter())));
    let (was, is) = (typical(&old)?, typical(&new)?);
    let change = is / was - 1.0;
    let evidence = format!(
        "Your warm {kind} drives typically used {is:.1} L/100 km, and {was:.1} in the 30 days before."
    );
    let ambient = |drives: &[Drive]| median_of(drives.iter().filter_map(|d| d.ambient_c));
    let colder = ambient(&old)
        .zip(ambient(&new))
        .is_some_and(|(was, is)| was - is >= COLDER_C);
    Some(if change.abs() < CHANGED {
        finding(AREA, Level::Ok, "Your fuel use is steady", evidence)
    } else if change < 0.0 {
        finding(
            AREA,
            Level::Ok,
            "You are using less fuel than before",
            evidence,
        )
    } else if colder {
        finding(
            AREA,
            Level::Ok,
            "You are using more fuel, as usual in colder weather",
            evidence,
        )
    } else {
        finding(AREA, Level::Watch, "You are using more fuel than before", evidence).advise(
            "Low tire pressure, heavier traffic, faster driving, a dragging brake or old spark plugs can cause this.",
            "Check the tire pressure first. It is free.",
        )
    })
}

fn cold_drives(recent: &[Drive]) -> Option<Finding> {
    let (cold, warm): (Vec<&Drive>, Vec<&Drive>) =
        recent.iter().partition(|d| d.kind == Kind::Cold);
    if cold.is_empty() {
        return None;
    }
    let mut evidence = format!(
        "{} of {} drives ended before the engine was warm.",
        cold.len(),
        recent.len()
    );
    let fuel = per_100_km(cold.iter().copied()).zip(per_100_km(warm.iter().copied()));
    if let Some((cold_use, warm_use)) = fuel
        && cold.len().min(warm.len()) >= ENOUGH_TO_COMPARE
    {
        evidence += &format!(" They used {cold_use:.1} L/100 km, the others {warm_use:.1}.");
    }
    let title = "Some drives are too short for the engine";
    Some(finding("Short drives", Level::Ok, title, evidence).advise(
        "A cold engine burns more fuel, and the water and fuel that get into the oil do not dry out.",
        "Combine errands where you can. If most drives are this short, change the oil earlier.",
    ))
}

fn idling(recent: &[Drive]) -> Option<Finding> {
    let sum = |value: fn(&Drive) -> f64| recent.iter().map(value).sum::<f64>();
    let (engine_s, idle_s, off_s) = (sum(|d| d.engine_s), sum(|d| d.idle_s), sum(|d| d.off_s));
    if engine_s == 0.0 {
        return None;
    }
    let share = idle_s / engine_s * 100.0;
    let mut evidence = format!(
        "The engine ran for {:.0} minutes while the car stood still and used {:.1} L.",
        idle_s / 60.0,
        sum(|d| d.idle_l)
    );
    if off_s >= 60.0 && idle_s >= 60.0 {
        let saved = sum(|d| d.idle_l) / idle_s * off_s;
        evidence += &format!(
            " It was off for another {:.0} minutes at stops, which saved about {saved:.1} L.",
            off_s / 60.0
        );
    }
    let title = format!("{share:.0} % of the engine's time is idling");
    Some(finding("Idling", Level::Ok, title, evidence).advise(
        "",
        "Drive off gently instead of warming up while parked. It also warms the engine faster.",
    ))
}

fn hard_driving(recent: &[Drive]) -> Option<Finding> {
    let km: f64 = recent.iter().map(|d| d.km).sum();
    if km < ENOUGH_KM {
        return None;
    }
    let accelerations: u32 = recent.iter().map(|d| d.hard_accelerations).sum();
    let brakings: u32 = recent.iter().map(|d| d.hard_brakings).sum();
    let evidence = format!(
        "{accelerations} hard accelerations and {brakings} hard stops in {km:.0} km. The limits are those of a fleet tracking system."
    );
    const AREA: &str = "Driving style";
    if accelerations + brakings == 0 {
        return Some(finding(AREA, Level::Ok, "You drive smoothly", evidence));
    }
    let rate = f64::from(accelerations + brakings) / km * 100.0;
    let title = format!("{rate:.0} hard moments per 100 km");
    Some(finding(AREA, Level::Ok, title, evidence).advise(
        "Each one costs fuel and wears the brakes and tires.",
        "Look further ahead and lift off early. The engine uses no fuel while the car coasts in gear.",
    ))
}
