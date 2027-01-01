//! One answer to "is my car all right?", from the latest scan, the latest drives and the services.

use crate::assess::{finding, is_unconfirmed, median_of};
use crate::baseline::wear;
use crate::trip::check_trip;
use logger::diary::Cranking;
use logger::maintenance::Due;
use logger::store::{Finding, Level, Store};

const DRIVES: usize = 5;
/// Something seen on only one drive can be chance, unless it was the latest one.
const REPEATED: usize = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct Overview {
    /// `NotTested` as long as there is neither a scan nor a drive.
    pub level: Level,
    /// Only what needs attention, most serious first.
    pub findings: Vec<Finding>,
    pub scan_ts: Option<f64>,
    pub drives: usize,
}

pub fn overview(store: &mut Store, vehicle: i64, now: f64) -> rusqlite::Result<Overview> {
    let problem = |f: &Finding| f.level <= Level::Watch;
    let mut all: Vec<Finding> = Vec::new();
    let scan = store.latest_scan(vehicle)?;
    if let Some((id, _)) = scan {
        // Unconfirmed entries stay in the report. They are no reason to call the car faulty.
        let found = store.findings(id)?.into_iter();
        all.extend(found.filter(|f| problem(f) && !is_unconfirmed(f)));
    }
    // Codes are read at every connection, so they can be newer than the scan.
    for (code, kind, _) in store.open_codes(vehicle)? {
        if !all.iter().any(|f| f.code.as_ref() == Some(&code)) {
            let level = if kind == "pending" {
                Level::Watch
            } else {
                Level::Act
            };
            let title = format!("{code} ({kind})");
            all.push(Finding {
                code: Some(code),
                ..finding(
                    "Trouble codes",
                    level,
                    title,
                    "Read at the last connection.",
                )
            });
        }
    }

    let trips = store.latest_trips(vehicle, DRIVES)?;
    let mut seen: Vec<(Finding, usize, bool)> = Vec::new();
    for (i, trip) in trips.iter().enumerate() {
        // A code of a drive is already covered above for as long as it is there.
        let found = check_trip(store, trip.id)?.into_iter();
        for f in found.filter(|f| problem(f) && f.code.is_none()) {
            match seen.iter_mut().find(|(old, ..)| old.title == f.title) {
                Some((_, count, _)) => *count += 1,
                None => seen.push((f, 1, i == 0)),
            }
        }
    }
    for (mut f, count, latest) in seen {
        let known = all.iter().any(|old| old.title == f.title);
        if (count >= REPEATED || latest) && !known {
            let drives = trips.len();
            f.evidence += &format!(" Seen on {count} of the last {drives} drives.");
            all.push(f);
        }
    }

    if let Some(f) = battery(&store.crankings(vehicle)?).filter(problem) {
        all.push(f);
    }
    let worn = wear(store, vehicle)?.signals.into_iter();
    all.extend(worn.map(|s| s.finding).filter(problem));
    for s in store.maintenance(vehicle, now)? {
        let state = match s.due {
            Due::Overdue => "overdue",
            Due::Soon => "due soon",
            Due::Later | Due::Unknown => continue,
        };
        let title = format!("{}: {state}", s.item);
        all.push(finding(
            "Service",
            Level::Watch,
            title,
            "See Service on the Health screen.",
        ));
    }
    all.sort_by_key(|f| f.level);
    let level = match all.first() {
        Some(worst) => worst.level,
        None if scan.is_none() && trips.is_empty() => Level::NotTested,
        None => Level::Ok,
    };
    Ok(Overview {
        level,
        findings: all,
        scan_ts: scan.map(|(_, ts)| ts),
        drives: trips.len(),
    })
}

/// Enough starts to have both a recent group and older ones to compare it with.
pub const ENOUGH_STARTS: usize = 10;
const RECENT: usize = 4;
const SIMILAR_C: f64 = 5.0;
const DEEPER_V: f64 = 0.5;

/// Compares the latest starts with older ones at a similar temperature, because a cold engine always
/// pulls the voltage down further. `None` until there is enough to compare.
pub fn battery(starts: &[Cranking]) -> Option<Finding> {
    const AREA: &str = "Battery";
    if starts.len() < ENOUGH_STARTS {
        return None;
    }
    let (older, recent) = starts.split_at(starts.len() - RECENT);
    let extra: Vec<f64> = recent
        .iter()
        .filter_map(|new| {
            let temp = new.coolant_c?;
            let alike = older.iter().filter(|old| {
                old.coolant_c
                    .is_some_and(|old| (old - temp).abs() <= SIMILAR_C)
            });
            Some(new.dip_v - median_of(alike.map(|old| old.dip_v))?)
        })
        .collect();
    // One comparable start could be chance.
    if extra.len() < RECENT - 1 {
        return None;
    }
    let extra = median_of(extra.into_iter())?;
    let evidence = format!(
        "Compared with earlier starts at a similar temperature, the dip changed by {extra:+.1} V."
    );
    Some(if extra > DEEPER_V {
        finding(
            AREA,
            Level::Watch,
            "The battery dips deeper when starting than it used to",
            evidence,
        )
        .advise(
            "An ageing battery or a bad connection can cause this.",
            "Have the battery tested. Many shops do it for free.",
        )
    } else {
        finding(
            AREA,
            Level::Ok,
            "The battery starts the engine as well as before",
            evidence,
        )
    })
}
