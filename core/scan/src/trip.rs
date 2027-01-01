//! Looks at one finished drive with the same rules as a scan. It uses only what was recorded, so it
//! also works for drives from before this check existed.

use crate::assess::{charging, finding, fuel_pressure, median_of, mixture};
use logger::store::{Finding, Level, Store};
use logger::trip::RUNNING_ABOVE_RPM;

const WARM_C: f64 = 75.0;
pub const HOT_C: f64 = 112.0;
/// In a row. They take at least 10 seconds, so one odd value is not enough.
pub const HOT_READINGS: usize = 3;
/// A thermostat that works has the engine warm by then, even in winter.
const WARM_AFTER_MIN: f64 = 20.0;
/// While recording, a value arrives at least every 5 seconds.
const GAP_S: f64 = 30.0;
/// Absolute pressure. Clearly more than the air around us, so the turbo has to work.
const BOOST_ASKED_KPA: f64 = 130.0;
const BOOST_MISSING_KPA: f64 = 20.0;
const ENOUGH_BOOST: usize = 3;
/// A turbo needs a moment. Only a request that already stood in the previous reading counts.
const BOOST_NEIGHBOUR_S: f64 = 5.0;

pub(crate) type Points = Vec<(f64, f64)>;

/// Most serious first.
pub fn check_trip(store: &Store, trip: i64) -> rusqlite::Result<Vec<Finding>> {
    let read = |signal| store.samples(trip, signal);
    let mut all = Vec::new();
    for code in store.new_codes(trip)? {
        let title = format!("{code} appeared on this drive");
        all.push(Finding {
            code: Some(code),
            ..finding(
                "Trouble codes",
                Level::Act,
                title,
                "Scan the car to learn more.",
            )
        });
    }
    let rpm = read("engine speed")?;
    let minutes = match (rpm.first(), rpm.last()) {
        (Some(first), Some(last)) => (last.0 - first.0) / 60.0,
        _ => 0.0,
    };
    gaps(&rpm, minutes, &mut all);

    let coolant = read("coolant temp")?;
    cooling(&coolant, minutes, &mut all);

    // With stop-start, the engine stands still at a light and nothing is charged.
    let running = |t| at(&rpm, t).is_some_and(|rpm| rpm > RUNNING_ABOVE_RPM);
    let volts = read("control module voltage")?;
    let volts = median_of(volts.iter().filter(|p| running(p.0)).map(|p| p.1));
    if let Some(volts) = volts {
        all.push(charging(volts, "with the engine running"));
    }

    let speed = read("vehicle speed")?;
    for (bank, short, long) in crate::assess::TRIMS {
        let (idle, driving) = warm_trims(&read(short)?, &read(long)?, &speed, &rpm, &coolant);
        let idle = typical(&idle).map(|trim| (trim, "at idle"));
        let driving = typical(&driving).map(|trim| (trim, "while driving"));
        match (idle, driving) {
            (Some(idle), driving) => mixture(bank, idle, driving, &mut all),
            (None, Some(driving)) => mixture(bank, driving, None, &mut all),
            (None, None) => {}
        }
    }

    let pairs = |asked: Points, given: Points| -> Vec<(f64, f64)> {
        // Both values come from the same reply, so they have the same time.
        asked.iter().zip(&given).map(|(a, g)| (a.1, g.1)).collect()
    };
    let asked = read("fuel rail pressure, asked")?;
    all.extend(fuel_pressure(&pairs(asked, read("fuel rail pressure")?)));
    boost(
        &read("boost pressure, asked")?,
        &read("boost pressure")?,
        &mut all,
    );
    all.sort_by_key(|f| f.level);
    Ok(all)
}

/// The numbers a driver may want to remember. Each is missing if the car did not report it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Highlights {
    pub top_speed_kmh: Option<f64>,
    pub moving_s: f64,
    /// At lights and in traffic, with the engine on or off.
    pub standing_s: f64,
    /// Above the air outside.
    pub peak_boost_bar: Option<f64>,
    pub peak_torque_nm: Option<f64>,
    pub peak_power_hp: Option<f64>,
}

pub fn highlights(store: &Store, trip: i64) -> rusqlite::Result<Highlights> {
    let read = |signal| store.samples(trip, signal);
    let highest = |points: &Points| points.iter().map(|p| p.1).reduce(f64::max);
    let speed = read("vehicle speed")?;
    let (mut moving_s, mut standing_s) = (0.0, 0.0);
    for pair in speed.windows(2) {
        let seconds = pair[1].0 - pair[0].0;
        if seconds <= GAP_S {
            *(if pair[0].1 > 0.0 {
                &mut moving_s
            } else {
                &mut standing_s
            }) += seconds;
        }
    }
    let rpm = read("engine speed")?;
    let full_nm = median_of(read("reference torque")?.iter().map(|p| p.1));
    let torque: Points = match full_nm {
        Some(full) => read("engine torque")?
            .iter()
            .map(|(t, percent)| (*t, percent / 100.0 * full))
            .collect(),
        None => Vec::new(),
    };
    let power = torque
        .iter()
        .filter_map(|(t, nm)| Some((*t, horsepower(*nm, at(&rpm, *t)?))))
        .collect();
    let outside = median_of(read("barometric pressure")?.iter().map(|p| p.1));
    Ok(Highlights {
        top_speed_kmh: highest(&speed),
        moving_s,
        standing_s,
        peak_boost_bar: highest(&read("manifold pressure")?)
            .zip(outside)
            .map(|(inside, outside)| (inside - outside) / 100.0),
        peak_torque_nm: highest(&torque),
        peak_power_hp: highest(&power),
    })
}

pub fn horsepower(nm: f64, rpm: f64) -> f64 {
    /// Newton metres times revolutions per minute in one horsepower.
    const NM_RPM: f64 = 7_120.9;
    nm * rpm / NM_RPM
}

/// Short-term and long-term trim together, at idle and while driving, from a warm and running engine.
pub(crate) fn warm_trims(
    short: &Points,
    long: &Points,
    speed: &Points,
    rpm: &Points,
    coolant: &Points,
) -> (Points, Points) {
    let warm_from = coolant.iter().find(|p| p.1 >= WARM_C).map(|p| p.0);
    let total = short.iter().filter_map(|&(t, short)| {
        let warm = warm_from.is_some_and(|from| t >= from);
        let running = at(rpm, t).is_some_and(|rpm| rpm > RUNNING_ABOVE_RPM);
        (warm && running).then_some((at(speed, t)?, short + at(long, t)?))
    });
    total.partition(|(speed, _)| *speed == 0.0)
}

/// The middle value, if there are enough to rely on it.
pub(crate) fn typical(points: &Points) -> Option<f64> {
    (points.len() >= 3).then(|| median_of(points.iter().map(|p| p.1)))?
}

/// The last value read before or at this time.
pub(crate) fn at(points: &[(f64, f64)], time: f64) -> Option<f64> {
    let after = points.partition_point(|p| p.0 <= time);
    points[..after].last().map(|p| p.1)
}

fn gaps(rpm: &Points, minutes: f64, all: &mut Vec<Finding>) {
    let steps = rpm.windows(2).map(|p| p[1].0 - p[0].0);
    let missing = steps.filter(|s| *s > GAP_S).sum::<f64>() / 60.0;
    if missing > 0.0 {
        let title = "Part of this drive was not recorded";
        let evidence = format!(
            "{missing:.0} of {minutes:.0} minutes are missing, so the distance is too short."
        );
        let check = "Keep Telltale open in the background, and do not swipe it away.";
        all.push(finding("Recording", Level::NotTested, title, evidence).advise("", check));
    }
}

fn cooling(coolant: &Points, minutes: f64, all: &mut Vec<Finding>) {
    const AREA: &str = "Cooling";
    let Some(highest) = coolant.iter().map(|p| p.1).reduce(f64::max) else {
        return;
    };
    let evidence = format!("The coolant reached {highest:.0} °C in {minutes:.0} minutes.");
    let hot = coolant
        .windows(HOT_READINGS)
        .any(|w| w.iter().all(|p| p.1 > HOT_C));
    all.push(if hot {
        finding(AREA, Level::Act, "The engine got too hot", evidence).advise(
            "Low coolant, a fan, the thermostat or the water pump can cause this.",
            "Do not drive on if it happens again. Check the coolant level with the engine cold.",
        )
    } else if highest >= WARM_C {
        finding(
            AREA,
            Level::Ok,
            "The engine temperature is normal",
            evidence,
        )
    } else if minutes > WARM_AFTER_MIN {
        finding(AREA, Level::Watch, "The engine warms up slowly", evidence).advise(
            "A thermostat that stays open or low coolant can cause this.",
            "Check the coolant level with the engine cold.",
        )
    } else {
        let title = "Too short to warm up, so the fuel mixture was not judged";
        finding(AREA, Level::NotTested, title, evidence)
    });
}

fn boost(asked: &Points, given: &Points, all: &mut Vec<Finding>) {
    const AREA: &str = "Turbo";
    if asked.is_empty() || given.is_empty() {
        return;
    }
    let steady = |i: usize| {
        i > 0
            && asked[i].1 > BOOST_ASKED_KPA
            && asked[i - 1].1 > BOOST_ASKED_KPA
            && asked[i].0 - asked[i - 1].0 < BOOST_NEIGHBOUR_S
    };
    let pairs = asked.iter().zip(given).enumerate();
    let missing: Vec<f64> = pairs
        .filter(|(i, _)| steady(*i))
        .map(|(_, (asked, given))| asked.1 - given.1)
        .collect();
    if missing.len() < ENOUGH_BOOST {
        let title = "Not enough hard acceleration to judge the turbo";
        all.push(finding(AREA, Level::NotTested, title, ""));
        return;
    }
    let count = missing.len();
    let typical = median_of(missing.into_iter()).unwrap_or_default();
    let evidence = format!(
        "Typically {:.0} kPa below the request, in {count} readings under load.",
        typical.max(0.0)
    );
    all.push(if typical > BOOST_MISSING_KPA {
        finding(
            AREA,
            Level::Watch,
            "The turbo delivers less than the engine asks for",
            evidence,
        )
        .advise(
            "A leaking charge-air hose, a sticking wastegate or a worn turbo can cause this.",
            "Check the hoses between the turbo and the engine for cracks and loose clamps.",
        )
    } else {
        finding(
            AREA,
            Level::Ok,
            "The turbo delivers what the engine asks for",
            evidence,
        )
    });
}
