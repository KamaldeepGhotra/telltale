//! Learns what is normal for this car from its first good drives, and notices when later drives move
//! away from it. Normal stays fixed, so that a slow change cannot hide by becoming the new normal.

use crate::assess::{CHARGING_HIGH_V, CHARGING_LOW_V, ROUGH_IDLE_RPM, TRIM_WATCH_PCT, finding};
use crate::features::{self, VERSION, measure};
use logger::store::{Finding, Level, Store};
use std::collections::BTreeMap;

const NORMAL_DRIVES: usize = 10;
const RECENT: usize = 5;
/// So many of the recent drives must be off in the same direction. One odd drive can be chance.
const OFF: usize = 4;
/// A normal that varies a lot widens the limit to this many typical deviations.
const DEVIATIONS: f64 = 3.0;
/// But never further than this. Drives that differ more have no normal to compare with.
const WIDEST: f64 = 2.5;
/// Turns the median distance from the middle into a standard deviation.
const MAD_TO_SD: f64 = 1.4826;

/// Warm-up depends on the weather, so each start is compared only with similar ones.
const SIMILAR_STARTS: usize = 5;
const SIMILAR_C: f64 = 5.0;
/// A start from longer ago says nothing about the car today.
const STARTS_COUNT_S: f64 = 30.0 * 86_400.0;
const SLOWER_PCT: f64 = 20.0;

/// After a lost connection, the rest of a drive is saved as another trip. It is still one drive.
const SAME_DRIVE_S: f64 = 300.0;

const AREA: &str = "Wear";
const NORMAL_TITLE: &str = "Normal for your car";
const TOO_DIFFERENT: &str = "The first drives differ too much from each other.";
const CODE_NOTE: &str = "Drives with a trouble code do not count.";

#[derive(Debug, Clone, PartialEq)]
pub struct Wear {
    /// Without the ones this car never reported.
    pub signals: Vec<Signal>,
    /// Only drives after this time count. Zero if learning was never started again.
    pub since: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Signal {
    pub name: &'static str,
    pub unit: &'static str,
    /// `Watch`, `Ok`, or `NotTested` while there is too little to compare.
    pub finding: Finding,
    /// When each drive began, and its value. Warm-up is in percent of normal at that temperature.
    pub points: Vec<(f64, f64)>,
    /// The lower and upper edge of what is normal.
    pub normal: Option<(f64, f64)>,
}

/// Title, causes and what to check first.
type Advice = (&'static str, &'static str, &'static str);

struct Rule {
    feature: &'static str,
    name: &'static str,
    unit: &'static str,
    limit: f64,
    /// A normal outside of this may already be a fault.
    healthy: (f64, f64),
    higher: Option<Advice>,
    lower: Option<Advice>,
    show: fn(f64) -> String,
}

const TRIM_HIGHER: Option<Advice> = Some((
    "The engine needs more extra fuel than it used to",
    "A small air leak, weak fuel pressure or an ageing oxygen sensor can cause this.",
    "Look at the intake hoses for cracks and loose clamps.",
));
const TRIM_LOWER: Option<Advice> = Some((
    "The engine needs less fuel than it used to",
    "A leaking injector, a clogged air filter or fuel in the oil can cause this.",
    "Check the air filter.",
));

const RULES: [Rule; 4] = [
    Rule {
        feature: features::IDLE_TRIM,
        name: "Fuel trim at idle",
        unit: "%",
        limit: 4.0,
        healthy: (-TRIM_WATCH_PCT, TRIM_WATCH_PCT),
        higher: TRIM_HIGHER,
        lower: TRIM_LOWER,
        show: |v| format!("{v:+.1}"),
    },
    Rule {
        feature: features::DRIVING_TRIM,
        name: "Fuel trim while driving",
        unit: "%",
        limit: 4.0,
        healthy: (-TRIM_WATCH_PCT, TRIM_WATCH_PCT),
        higher: TRIM_HIGHER,
        lower: TRIM_LOWER,
        show: |v| format!("{v:+.1}"),
    },
    Rule {
        feature: features::IDLE_SPREAD,
        name: "Idle steadiness",
        unit: "rpm",
        limit: 10.0,
        healthy: (0.0, ROUGH_IDLE_RPM),
        higher: Some((
            "The idle is less steady than it used to be",
            "Worn spark plugs, a small air leak or a dirty throttle body can cause this.",
            "Find out when the spark plugs were last replaced.",
        )),
        lower: None,
        show: |v| format!("{v:.0}"),
    },
    Rule {
        feature: features::CHARGING,
        name: "Charging voltage",
        unit: "V",
        limit: 0.5,
        healthy: (CHARGING_LOW_V, CHARGING_HIGH_V),
        higher: None,
        lower: Some((
            "The charging voltage is lower than it used to be",
            "A worn alternator, a loose belt or a bad connection can cause this.",
            "Look at the belt and the battery terminals.",
        )),
        show: |v| format!("{v:.1}"),
    },
];

struct Drive {
    ts: f64,
    end: f64,
    values: BTreeMap<String, f64>,
    /// No trouble code was open.
    good: bool,
}

impl Drive {
    /// Adds a later piece of the same drive. What was already measured stays.
    fn add(&mut self, mut piece: BTreeMap<String, f64>, end: f64, good: bool) {
        if self.values.contains_key(features::WARM_UP_COOLANT) {
            // These values belong together, and a drive has only one cold start.
            piece.retain(|name, _| !name.starts_with(features::WARM_UP));
        }
        for (name, value) in piece {
            self.values.entry(name).or_insert(value);
        }
        self.end = end;
        self.good &= good;
    }
}

/// Measures drives that were not measured yet, and compares the latest ones with the car's normal.
pub fn wear(store: &mut Store, vehicle: i64) -> rusqlite::Result<Wear> {
    let since = store.learning_since(vehicle)?;
    let mut drives: Vec<Drive> = Vec::new();
    for trip in store.trips_since(vehicle, since)? {
        let values = match store.features(trip.id, VERSION)? {
            Some(values) => values,
            None => {
                let values = measure(store, &trip)?;
                store.save_features(trip.id, VERSION, &values)?;
                let values = values.into_iter();
                values.map(|(name, v)| (name.to_string(), v)).collect()
            }
        };
        let end = trip.end_ts.unwrap_or(trip.start_ts);
        let good = !store.had_code(vehicle, trip.start_ts, end)?;
        match drives.last_mut() {
            Some(drive) if trip.start_ts - drive.end <= SAME_DRIVE_S => {
                drive.add(values, end, good)
            }
            _ => drives.push(Drive {
                ts: trip.start_ts,
                end,
                values,
                good,
            }),
        }
    }
    let mut signals: Vec<Signal> = RULES.iter().filter_map(|r| compare(r, &drives)).collect();
    signals.extend(warm_up(&drives));
    Ok(Wear { signals, since })
}

fn compare(rule: &Rule, drives: &[Drive]) -> Option<Signal> {
    let measured: Vec<(&Drive, f64)> = drives
        .iter()
        .filter_map(|d| Some((d, *d.values.get(rule.feature)?)))
        .collect();
    if measured.is_empty() {
        return None;
    }
    let signal = |finding, normal| {
        Some(Signal {
            name: rule.name,
            unit: rule.unit,
            finding,
            points: measured.iter().map(|(d, v)| (d.ts, *v)).collect(),
            normal,
        })
    };
    let good: Vec<usize> = (0..measured.len())
        .filter(|i| measured[*i].0.good)
        .take(NORMAL_DRIVES)
        .collect();
    if good.len() < NORMAL_DRIVES {
        let title = format!("Learning: {} of {NORMAL_DRIVES} drives", good.len());
        let note = code_note(measured.iter().map(|m| m.0));
        return signal(finding(AREA, Level::NotTested, title, note), None);
    }
    let first = good.iter().map(|i| measured[*i].1);
    let normal = middle(first.clone())?;
    let limit = widened(rule.limit, first.clone().map(|v| (v - normal).abs()));
    let (first_half, later_half) = (
        first.clone().take(NORMAL_DRIVES / 2),
        first.skip(NORMAL_DRIVES / 2),
    );
    let (low, high) = rule.healthy;
    let evidence = if !(low..=high).contains(&normal) {
        Some(format!(
            "The first drives showed {} {}. {} to {} is healthy.",
            (rule.show)(normal),
            rule.unit,
            (rule.show)(low),
            (rule.show)(high)
        ))
    } else if (middle(later_half)? - middle(first_half)?).abs() > rule.limit {
        Some("The car changed while Telltale was learning.".to_string())
    } else if limit > rule.limit * WIDEST {
        Some(TOO_DIFFERENT.to_string())
    } else {
        None
    };
    if let Some(evidence) = evidence {
        return signal(unusable(evidence), None);
    }
    let band = Some((normal - limit, normal + limit));
    let later = &measured[good[NORMAL_DRIVES - 1] + 1..];
    if later.len() < RECENT {
        let missing = RECENT - later.len();
        let s = if missing == 1 { "" } else { "s" };
        let title =
            format!("Normal is learned. {missing} more drive{s} until the first comparison");
        return signal(finding(AREA, Level::NotTested, title, ""), band);
    }
    let recent: Vec<f64> = later[later.len() - RECENT..].iter().map(|m| m.1).collect();
    let higher = recent.iter().filter(|v| **v > normal + limit).count();
    let lower = recent.iter().filter(|v| **v < normal - limit).count();
    let advice = rule
        .higher
        .filter(|_| higher >= OFF)
        .or(rule.lower.filter(|_| lower >= OFF));
    let mut evidence = format!(
        "Normal is {} {unit}. The latest {RECENT} drives that show it: {} {unit}.",
        (rule.show)(normal),
        (rule.show)(middle(recent.into_iter())?),
        unit = rule.unit
    );
    if advice.is_some() {
        evidence += &format!(" {} of {RECENT} are off.", higher.max(lower));
    }
    signal(verdict(advice, evidence), band)
}

fn unusable(evidence: String) -> Finding {
    finding(AREA, Level::NotTested, "Not usable as normal", evidence).advise(
        "",
        "Scan the car. Then let Telltale learn again, after a repair if it needs one.",
    )
}

fn verdict(advice: Option<Advice>, evidence: String) -> Finding {
    match advice {
        Some((title, causes, check)) => {
            let check =
                format!("{check} If something was just repaired, let Telltale learn again.");
            finding(AREA, Level::Watch, title, evidence).advise(causes, &check)
        }
        None => finding(AREA, Level::Ok, NORMAL_TITLE, evidence),
    }
}

fn widened(limit: f64, distances: impl Iterator<Item = f64>) -> f64 {
    limit.max(DEVIATIONS * MAD_TO_SD * middle(distances).unwrap_or_default())
}

/// The median. With an even count, the average of the two in the middle, so that it leans to no side.
fn middle(values: impl Iterator<Item = f64>) -> Option<f64> {
    let mut values: Vec<f64> = values.collect();
    values.sort_by(f64::total_cmp);
    let upper = *values.get(values.len() / 2)?;
    Some((upper + values[(values.len() - 1) / 2]) / 2.0)
}

fn code_note<'a>(mut drives: impl Iterator<Item = &'a Drive>) -> &'static str {
    if drives.any(|d| !d.good) {
        CODE_NOTE
    } else {
        ""
    }
}

struct ColdStart<'a> {
    drive: &'a Drive,
    coolant: f64,
    ambient: f64,
    fuel: f64,
    /// Otherwise the engine never got hot, and `fuel` is only the least it needs.
    got_hot: bool,
}

impl ColdStart<'_> {
    fn is_similar(&self, other: &Self) -> bool {
        (self.coolant - other.coolant).abs() <= SIMILAR_C
            && (self.ambient - other.ambient).abs() <= SIMILAR_C
    }
}

/// Like `compare`, but each start has its own normal: the first good starts at a similar temperature.
fn warm_up(drives: &[Drive]) -> Option<Signal> {
    let starts: Vec<ColdStart> = drives
        .iter()
        .filter_map(|drive| {
            let value = |name| drive.values.get(name).copied();
            Some(ColdStart {
                drive,
                coolant: value(features::WARM_UP_COOLANT)?,
                ambient: value(features::WARM_UP_AMBIENT)?,
                fuel: value(features::WARM_UP).or(value(features::WARM_UP_AT_LEAST))?,
                got_hot: value(features::WARM_UP).is_some(),
            })
        })
        .collect();
    let latest = starts.last()?;
    let similar = |to: usize| -> Vec<&ColdStart> {
        let before = starts[..to].iter();
        before
            .filter(|s| s.drive.good && s.got_hot && s.is_similar(&starts[to]))
            .take(SIMILAR_STARTS)
            .collect()
    };
    // Each start that can be compared, and how far its similar starts are from their own middle.
    let mut compared: Vec<((f64, f64), Vec<f64>)> = Vec::new();
    for (i, start) in starts.iter().enumerate() {
        let similar = similar(i);
        if similar.len() < SIMILAR_STARTS {
            continue;
        }
        let normal = middle(similar.iter().map(|s| s.fuel))?;
        let percent = |fuel: f64| fuel / normal * 100.0;
        // A short drive ends before the engine is hot, which says nothing.
        if start.got_hot || percent(start.fuel) > 100.0 + SLOWER_PCT {
            let distances = similar.iter().map(|s| (percent(s.fuel) - 100.0).abs());
            compared.push(((start.drive.ts, percent(start.fuel)), distances.collect()));
        }
    }
    let today = drives.last()?.ts;
    let recent = &compared[compared.len().saturating_sub(RECENT)..];
    let recent: Vec<_> = recent
        .iter()
        .filter(|(p, _)| today - p.0 <= STARTS_COUNT_S)
        .collect();
    let points = compared.iter().map(|c| c.0).collect();
    let signal = |finding, points, normal| {
        Some(Signal {
            name: "Warm-up",
            unit: "% of normal",
            finding,
            points,
            normal,
        })
    };
    if recent.len() < OFF {
        let alike = starts.iter().filter(|s| s.drive.good && s.got_hot);
        let alike = alike.filter(|s| s.is_similar(latest)).count();
        let title = if alike < SIMILAR_STARTS {
            format!("Learning for this temperature: {alike} of {SIMILAR_STARTS} similar starts")
        } else {
            "Normal is learned. A few more starts until the first comparison".to_string()
        };
        let note = code_note(starts.iter().map(|s| s.drive));
        return signal(finding(AREA, Level::NotTested, title, note), points, None);
    }
    let distances = recent.iter().flat_map(|(_, distances)| distances);
    let limit = widened(SLOWER_PCT, distances.copied());
    if limit > SLOWER_PCT * WIDEST {
        return signal(unusable(TOO_DIFFERENT.to_string()), points, None);
    }
    let slower = recent.iter().filter(|(p, _)| p.1 > 100.0 + limit);
    let slower = slower.count();
    let count = recent.len();
    let change = middle(recent.iter().map(|(p, _)| p.1))? - 100.0;
    let evidence = format!(
        "The engine needed {:.0} % {} fuel to get warm than on earlier starts at a similar temperature, on the latest {count} starts that could be compared.",
        change.abs(),
        if change < 0.0 { "less" } else { "more" }
    );
    let advice = (slower >= OFF).then_some((
        "The engine warms up more slowly than it used to",
        "A thermostat that stays partly open or low coolant can cause this.",
        "Check the coolant level with the engine cold.",
    ));
    let band = Some((100.0 - limit, 100.0 + limit));
    signal(verdict(advice, evidence), points, band)
}
