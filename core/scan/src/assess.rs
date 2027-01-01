//! The rules that turn answers into findings. The limits are general guides for petrol engines, not
//! figures from a car maker, so a finding always says "can" and never states a diagnosis as fact.

use crate::collect::{Evidence, Live, Readings};
use logger::diary::Measure;
use logger::store::{Finding, Level};
use protocol::decode::{Outcome, self_test_name};
use protocol::session::Module;
use std::collections::BTreeSet;

pub(crate) const WARM_C: f64 = 75.0;
const HOT_C: f64 = 112.0;
/// A thermostat that works has the engine warm by then, even in winter.
const WARM_AFTER_S: f64 = 1200.0;
pub(crate) const TRIM_WATCH_PCT: f64 = 10.0;
const TRIM_ACT_PCT: f64 = 20.0;
/// Modern cars lower the charging voltage on purpose to save fuel. Our Jetta went down to 13.1 V.
pub(crate) const CHARGING_LOW_V: f64 = 12.8;
pub(crate) const CHARGING_HIGH_V: f64 = 15.2;
pub(crate) const ROUGH_IDLE_RPM: f64 = 50.0;
/// A cold engine idles faster than a warm one, but not this fast.
const FASTEST_IDLE_RPM: f64 = 1600.0;
const MISFIRES_WATCH: u16 = 20;
/// Below this, the car has not had much time to find a fault again after codes were cleared.
const RECENTLY_CLEARED_KM: f64 = 200.0;

/// Most serious first.
pub fn assess(e: &Evidence) -> Vec<Finding> {
    let mut all = Vec::new();
    codes(e, &mut all);
    memory(e, &mut all);
    readiness(e, &mut all);
    self_tests(e, &mut all);
    misfires(e, &mut all);
    live(e, &mut all);
    all.sort_by_key(|f| f.level);
    all
}

pub(crate) fn finding(
    area: &str,
    level: Level,
    title: impl Into<String>,
    evidence: impl Into<String>,
) -> Finding {
    Finding {
        area: area.to_string(),
        level,
        title: title.into(),
        evidence: evidence.into(),
        causes: String::new(),
        check_first: String::new(),
        code: None,
    }
}

fn codes(e: &Evidence, all: &mut Vec<Finding>) {
    const AREA: &str = "Trouble codes";
    let light = e.status.as_ref().is_some_and(|s| s.mil_on);
    let mut seen = BTreeSet::new();
    for (kind, level, list) in [
        ("stored", Level::Act, &e.stored),
        ("pending", Level::Watch, &e.pending),
        ("permanent", Level::Watch, &e.permanent),
    ] {
        let Some(list) = list else {
            let title = format!("The car did not answer the question about {kind} codes");
            all.push(finding(AREA, Level::NotTested, title, ""));
            continue;
        };
        // Two control units can report the same code, and a stored code is often permanent too.
        for code in list {
            if !seen.insert(code) {
                continue;
            }
            let mut evidence = match kind {
                "stored" => "The car has confirmed this fault.",
                "pending" => "Seen once, not confirmed yet. It is stored if it happens again.",
                _ => "Cleared with a tool, but the car has not yet proved that it is repaired.",
            }
            .to_string();
            if let Some(frame) = e.freeze_frame.as_ref().filter(|f| f.code == *code) {
                let values = frame.readings.iter();
                let values: Vec<_> = values
                    .map(|r| format!("{} {:.0} {}", r.signal, r.value, r.unit))
                    .collect();
                evidence += &format!(" When it was stored: {}.", values.join(", "));
            }
            let (causes, check) = code_advice(code);
            all.push(Finding {
                code: Some(code.clone()),
                ..finding(AREA, level, format!("{code} ({kind})"), evidence).advise(causes, check)
            });
        }
    }
    if light && e.stored.as_ref().is_none_or(Vec::is_empty) {
        let title = "The check-engine light is on, but no code was read";
        all.push(finding(AREA, Level::Act, title, "").advise(
            "The code can be in a control unit that this scan does not read.",
            "Have it read with a tool made for this brand.",
        ));
    }
    if seen.is_empty() && !light && e.stored.is_some() && e.pending.is_some() {
        let note = match e.memory[..] {
            [] => "Only standard codes are read. The brand's own fault memory can hold more.",
            _ => "",
        };
        all.push(finding(AREA, Level::Ok, "No standard trouble codes", note));
    }
}

/// Advice for the families of codes where one first step nearly always makes sense.
fn code_advice(code: &str) -> (&'static str, &'static str) {
    let starts = |list: &[&str]| list.iter().any(|p| code.starts_with(p));
    if starts(&["P030", "P031"]) {
        (
            "A worn spark plug, an ignition coil, an injector, an air leak or low compression can cause this.",
            "Look at the plugs. Swap the coil with another cylinder and see if the misfire moves with it.",
        )
    } else if starts(&["P0171", "P0174"]) {
        (
            "Unmeasured air, low fuel pressure or a dirty air-flow sensor can cause this.",
            "Look and listen for cracked hoses and leaks around the intake.",
        )
    } else if starts(&["P0172", "P0175"]) {
        (
            "A leaking injector, high fuel pressure or a wrong air-flow signal can cause this.",
            "Check the air filter, and see if the oil smells of petrol.",
        )
    } else if starts(&["P042", "P043"]) {
        (
            "A worn catalyst, an exhaust leak or an oxygen sensor can cause this.",
            "Rule out misfires and exhaust leaks before replacing the catalyst.",
        )
    } else if starts(&["P0128"]) {
        (
            "A thermostat that stays open or low coolant can cause this.",
            "Check the coolant level with the engine cold.",
        )
    } else if starts(&["P044", "P045"]) {
        (
            "A loose or worn fuel cap, a vent valve or a cracked hose can cause this.",
            "Check the fuel cap and its seal.",
        )
    } else if starts(&["P07", "P08", "P09"]) {
        (
            "Low or old transmission fluid, a solenoid or wiring can cause this.",
            "Have the fluid level and condition checked before anything is replaced.",
        )
    } else {
        (
            "",
            "Look up this code for the exact model and year before replacing any part.",
        )
    }
}

const UNCONFIRMED: &str = "not confirmed";

/// An entry that the control unit itself does not call a fault.
pub(crate) fn is_unconfirmed(f: &Finding) -> bool {
    f.code.is_some() && f.title.contains(UNCONFIRMED)
}

/// Faults that the control units keep for the workshop. An entry can outlive its fault, so an old
/// one is a hint and not a present fault.
fn memory(e: &Evidence, all: &mut Vec<Finding>) {
    const AREA: &str = "VW fault memory";
    for (module, faults) in &e.memory {
        let name = match module {
            Module::Engine => "engine",
            Module::Transmission => "transmission",
            Module::Abs => "ABS",
            Module::Airbag => "airbag",
        };
        let Some(faults) = faults else {
            let title = format!("The {name} did not answer");
            all.push(finding(AREA, Level::NotTested, title, ""));
            continue;
        };
        if faults.is_empty() {
            let title = format!("Nothing stored in the {name}");
            all.push(finding(AREA, Level::Ok, title, ""));
        }
        for fault in faults {
            // Already reported as a standard code.
            if all.iter().any(|f| f.code.as_ref() == Some(&fault.code)) {
                continue;
            }
            let (level, state, evidence) = if fault.failing_now() {
                (Level::Act, "active", "The last check of this part failed.")
            } else if fault.confirmed() {
                let evidence = "It happened before and is not failing now. The entry has no date.";
                (Level::Watch, "history", evidence)
            } else {
                (
                    Level::Watch,
                    UNCONFIRMED,
                    "Seen, but not confirmed as a fault.",
                )
            };
            let mut evidence = evidence.to_string();
            if fault.recent() && !fault.failing_now() {
                evidence += " It happened on this drive or the last one.";
            }
            let (causes, check) = match module {
                _ if fault.is_own_number() => (
                    "Volkswagen uses its own number here, and this app has no list of what those numbers mean.",
                    "Show the number to a workshop that has a Volkswagen diagnostic tool.",
                ),
                Module::Airbag => (
                    "",
                    "Leave airbag parts and their plugs to a workshop. They can go off.",
                ),
                _ => code_advice(&fault.code),
            };
            let title = if fault.is_own_number() {
                format!("Entry from the {name}, {state}")
            } else {
                format!("{} ({name}, {state})", fault.code)
            };
            all.push(Finding {
                code: Some(fault.code.clone()),
                ..finding(AREA, level, title, evidence).advise(causes, check)
            });
        }
    }
}

fn readiness(e: &Evidence, all: &mut Vec<Finding>) {
    const AREA: &str = "Readiness";
    if let Some(km) = e
        .distance_since_cleared_km
        .filter(|km| *km < RECENTLY_CLEARED_KM)
    {
        let title = "Codes were cleared recently";
        let evidence = format!("{km:.0} km ago. A fault may not have come back yet.");
        all.push(finding(AREA, Level::Watch, title, evidence).advise(
            "A repair, a disconnected battery, or someone hiding a warning light can cause this.",
            "Scan again after a week of normal driving.",
        ));
    }
    all.push(match &e.status {
        None => finding(AREA, Level::NotTested, "The car did not report its readiness", ""),
        Some(s) if s.incomplete.is_empty() => {
            finding(AREA, Level::Ok, "The car has finished all of its own checks", "")
        }
        Some(s) => {
            let evidence = format!("Not finished: {}.", s.incomplete.join(", "));
            finding(AREA, Level::NotTested, "Some of the car's own checks are not finished", evidence)
                .advise("", "Drive normally for a few days, with a cold start and a steady highway stretch. Then scan again.")
        }
    });
}

fn self_tests(e: &Evidence, all: &mut Vec<Finding>) {
    const AREA: &str = "Self-tests";
    let Some(results) = &e.self_tests else {
        let title = "This car does not offer its self-test results";
        all.push(finding(AREA, Level::NotTested, title, ""));
        return;
    };
    let count = |wanted| {
        results
            .iter()
            .filter(|(_, r)| r.outcome() == wanted)
            .count()
    };
    for (monitor, r) in results
        .iter()
        .filter(|(_, r)| r.outcome() == Outcome::Failed)
    {
        let title = format!("Self-test outside its limits: {}", self_test_name(*monitor));
        // The numbers are raw, so they only make sense next to each other.
        let evidence = format!(
            "Test {monitor:02X}-{:02X} read {}. Allowed: {} to {} (raw values, scaling {:02X}).",
            r.test, r.value, r.min, r.max, r.unit
        );
        all.push(finding(AREA, Level::Watch, title, evidence).advise(
            "",
            "The car may store a code for this soon. Scan again after a few drives to see if it stays.",
        ));
    }
    let passed = count(Outcome::Passed);
    if passed > 0 && count(Outcome::Failed) == 0 {
        let title = "All finished self-tests are within the car's own limits";
        all.push(finding(
            AREA,
            Level::Ok,
            title,
            format!("{passed} results."),
        ));
    }
    let missing = count(Outcome::NotRun) + e.unread_self_tests;
    if missing > 0 || passed + count(Outcome::Failed) == 0 {
        let title = "Some self-tests have no result";
        all.push(finding(
            AREA,
            Level::NotTested,
            title,
            format!("{missing} without a result."),
        ));
    }
}

fn misfires(e: &Evidence, all: &mut Vec<Finding>) {
    const AREA: &str = "Misfires";
    let counts = misfire_counts(e);
    let Some(worst) = counts.iter().max_by_key(|(_, n)| *n) else {
        let title = "This car does not offer misfire counts";
        all.push(finding(AREA, Level::NotTested, title, ""));
        return;
    };
    let list: Vec<_> = counts
        .iter()
        .map(|(c, n)| format!("cylinder {c}: {n}"))
        .collect();
    let evidence = format!("This or the last drive: {}.", list.join(", "));
    if worst.1 < MISFIRES_WATCH {
        all.push(finding(AREA, Level::Ok, "Hardly any misfires", evidence));
        return;
    }
    let others = counts.iter().filter(|c| c.0 != worst.0);
    // One bad cylinder points to its own parts, several to something they share.
    if others
        .clone()
        .all(|(_, n)| u32::from(*n) * 3 < u32::from(worst.1))
    {
        let title = format!("Cylinder {} misfires more than the others", worst.0);
        let (causes, check) = code_advice("P0300");
        all.push(finding(AREA, Level::Watch, title, evidence).advise(causes, check));
    } else {
        let title = "Several cylinders misfire";
        all.push(finding(AREA, Level::Watch, title, evidence).advise(
            "Something the cylinders share can cause this: old plugs, low fuel pressure or an air leak.",
            "Find out when the spark plugs were last replaced.",
        ));
    }
}

/// Numbers worth following from scan to scan.
pub fn measures(e: &Evidence) -> Vec<Measure> {
    let mut all = Vec::new();
    let mut add = |name: String, value: Option<f64>, unit: &str| {
        all.extend(value.map(|value| Measure {
            name,
            value,
            unit: unit.to_string(),
        }));
    };
    for (live, when) in [(&e.idle, "at idle"), (&e.raised, "at 2500 rpm")] {
        let Live::Done(r) = live else { continue };
        // Judged only when warm, so compared only when warm.
        if median(r, "coolant temp").is_some_and(|c| c >= WARM_C) {
            for (bank, short, long) in TRIMS {
                let trim = median(r, short).zip(median(r, long)).map(|(s, l)| s + l);
                add(format!("Fuel correction {when}{bank}"), trim, "%");
            }
        }
        add(
            format!("Fuel pressure {when}"),
            median(r, "fuel rail pressure").map(|p| p / 100.0),
            "bar",
        );
    }
    if let Live::Done(r) = &e.idle {
        add(
            "Charging voltage".to_string(),
            median(r, "control module voltage"),
            "V",
        );
    }
    let counts = misfire_counts(e);
    if !counts.is_empty() {
        let total = counts.iter().map(|(_, n)| f64::from(*n)).sum();
        add("Misfires, all cylinders".to_string(), Some(total), "");
    }
    all
}

/// Cylinder and misfires on this or the last drive. A2 is cylinder 1. Result 0C with scaling 24 is
/// that count.
fn misfire_counts(e: &Evidence) -> Vec<(u8, u16)> {
    let results = e.self_tests.iter().flatten();
    results
        .filter(|(m, r)| (0xA2..=0xAD).contains(m) && r.test == 0x0C && r.unit == 0x24)
        .map(|(m, r)| (m - 0xA1, r.value))
        .collect()
}

fn live(e: &Evidence, all: &mut Vec<Finding>) {
    let idle = match &e.idle {
        Live::Done(readings) => readings,
        Live::Skipped(why) => {
            let title = "Fuel mixture, charging, cooling and idle were not checked";
            let evidence = format!("Not possible because {why}.");
            all.push(
                finding("Live check", Level::NotTested, title, evidence)
                    .advise("", "Scan again, parked, with the engine warm and running."),
            );
            return;
        }
    };
    all.push(match median(idle, "control module voltage") {
        Some(volts) => charging(volts, "with the engine idling"),
        None => finding(
            "Charging",
            Level::NotTested,
            "This car does not report its voltage",
            "",
        ),
    });
    let raised = match &e.raised {
        Live::Done(readings) => Some(readings),
        Live::Skipped(_) => None,
    };
    let pressures = [Some(idle), raised].into_iter().flatten().filter_map(|r| {
        let asked = r.get("fuel rail pressure, asked")?.iter().copied();
        let pairs = asked.zip(r.get("fuel rail pressure")?.iter().copied());
        fuel_pressure(&pairs.collect::<Vec<_>>())
    });
    // One line is enough. The worse of the two counts.
    all.extend(pressures.min_by_key(|f| f.level));
    let warm = cooling(e, idle, all);
    if !warm {
        let title = "Fuel mixture and idle were not judged";
        let evidence = match median(idle, "coolant temp") {
            Some(c) => format!(
                "The engine was at {c:.0} °C and needs {WARM_C:.0} °C. A cold engine runs differently on purpose."
            ),
            None => "The temperature of the engine is not known.".to_string(),
        };
        all.push(
            finding("Fuel mixture", Level::NotTested, title, evidence)
                .advise("", "Drive for 15 minutes, then scan again."),
        );
        return;
    }
    steadiness(idle, all);
    let raised = match &e.raised {
        Live::Done(readings) => Some(readings),
        Live::Skipped(why) => {
            let evidence = format!("Not possible because {why}.");
            let title = "No check at raised engine speed";
            all.push(finding("Fuel mixture", Level::NotTested, title, evidence));
            None
        }
    };
    for (bank, short, long) in TRIMS {
        let total = |r: &Readings| Some(median(r, short)? + median(r, long)?);
        match total(idle) {
            Some(at_idle) => {
                let raised = raised.and_then(total).map(|trim| (trim, "at 2500 rpm"));
                mixture(bank, (at_idle, "at idle"), raised, all);
            }
            None if bank.is_empty() => {
                let title = "This car does not report its fuel trims";
                all.push(finding("Fuel mixture", Level::NotTested, title, ""));
            }
            None => {}
        }
    }
}

/// Names of the short-term and long-term trims of each bank of cylinders.
pub(crate) const TRIMS: [(&str, &str, &str); 2] = [
    ("", "short-term fuel trim", "long-term fuel trim"),
    (
        " (bank 2)",
        "short-term fuel trim, bank 2",
        "long-term fuel trim, bank 2",
    ),
];

/// Where the correction is needed says more than how large it is. Each value comes with the words
/// that say when it was measured.
pub(crate) fn mixture(
    bank: &str,
    idle: (f64, &str),
    raised: Option<(f64, &str)>,
    all: &mut Vec<Finding>,
) {
    const AREA: &str = "Fuel mixture";
    let (idle, when) = idle;
    let mut evidence = format!("Correction {idle:+.0} % {when}");
    match raised {
        Some((raised, when)) => evidence += &format!(", {raised:+.0} % {when}."),
        None => evidence += ".",
    }
    let raised = raised.map(|(trim, _)| trim);
    let worst = raised.filter(|r| r.abs() > idle.abs()).unwrap_or(idle);
    if worst.abs() <= TRIM_WATCH_PCT {
        let title = format!("The fuel mixture needs little correction{bank}");
        all.push(finding(AREA, Level::Ok, title, evidence));
        return;
    }
    let level = if worst.abs() > TRIM_ACT_PCT {
        Level::Act
    } else {
        Level::Watch
    };
    let (title, causes, check) = if worst < 0.0 {
        let (causes, check) = code_advice("P0172");
        ("The engine gets too much fuel", causes, check)
    } else if raised.is_some_and(|r| r < idle / 2.0) {
        (
            "The engine runs lean at idle, but not at higher engine speed",
            "An air leak in the intake typically looks like this: it matters less as the engine draws more air.",
            "Look and listen for cracked hoses around the intake. A smoke test finds small leaks.",
        )
    } else if raised.is_some_and(|r| r > idle + 5.0) {
        (
            "The engine runs lean when it needs more fuel",
            "A weak fuel pump, a clogged filter or a dirty air-flow sensor can cause this.",
            "Have the fuel pressure measured.",
        )
    } else {
        let (causes, check) = code_advice("P0171");
        ("The engine runs lean", causes, check)
    };
    all.push(finding(AREA, level, format!("{title}{bank}"), evidence).advise(causes, check));
}

/// The pump follows the request with a short delay, so only a lasting difference counts.
const PRESSURE_LOW_PCT: f64 = 15.0;
const ENOUGH_PAIRS: usize = 5;

/// Compares the pressure the engine asked for with what arrived. `None` if there are too few values.
pub(crate) fn fuel_pressure(pairs: &[(f64, f64)]) -> Option<Finding> {
    const AREA: &str = "Fuel pressure";
    let real: Vec<_> = pairs.iter().filter(|(asked, _)| *asked > 0.0).collect();
    if real.len() < ENOUGH_PAIRS {
        return None;
    }
    // 100 kPa is 1 bar.
    let bar = median_of(real.iter().map(|(asked, _)| asked / 100.0))?;
    let given = median_of(real.iter().map(|(asked, given)| given / asked * 100.0))?;
    let evidence = format!("Asked for about {bar:.0} bar. {given:.0} % of that arrived.");
    Some(if given < 100.0 - PRESSURE_LOW_PCT {
        finding(AREA, Level::Act, "The fuel pressure is too low", evidence).advise(
            "The high-pressure pump, the pump in the tank, a clogged filter or the pressure sensor can cause this.",
            "Have the fuel pressure measured before replacing a pump.",
        )
    } else {
        finding(
            AREA,
            Level::Ok,
            "The fuel pressure follows the request",
            evidence,
        )
    })
}

pub(crate) fn charging(volts: f64, when: &str) -> Finding {
    const AREA: &str = "Charging";
    let evidence = format!("{volts:.1} V {when}.");
    if volts < CHARGING_LOW_V {
        finding(AREA, Level::Act, "The battery is probably not being charged", evidence).advise(
            "A worn alternator, a loose belt or a bad connection can cause this.",
            "Look at the belt and the battery terminals. Many shops test battery and alternator for free.",
        )
    } else if volts > CHARGING_HIGH_V {
        finding(AREA, Level::Watch, "The charging voltage is high", evidence).advise(
            "The voltage regulator can cause this. It wears out the battery.",
            "Have the alternator tested.",
        )
    } else {
        finding(AREA, Level::Ok, "The battery is being charged", evidence)
    }
}

/// Returns whether the engine is warm enough to judge the rest.
fn cooling(e: &Evidence, idle: &Readings, all: &mut Vec<Finding>) -> bool {
    const AREA: &str = "Cooling";
    let Some(coolant) = median(idle, "coolant temp") else {
        let title = "This car does not report its coolant temperature";
        all.push(finding(AREA, Level::NotTested, title, ""));
        return false;
    };
    let evidence = format!("Coolant at {coolant:.0} °C.");
    let cold = coolant < WARM_C;
    if coolant > HOT_C {
        all.push(
            finding(AREA, Level::Act, "The engine is too hot", evidence).advise(
                "Low coolant, a fan, the thermostat or the water pump can cause this.",
                "Switch the engine off. Check the coolant level only after it has cooled down.",
            ),
        );
    } else if cold && e.run_time_s.is_some_and(|s| s > WARM_AFTER_S) {
        let (causes, check) = code_advice("P0128");
        let title = "The engine warms up slowly";
        let minutes = e.run_time_s.unwrap_or_default() / 60.0;
        let evidence = format!("{evidence} It has been running for {minutes:.0} minutes.");
        all.push(finding(AREA, Level::Watch, title, evidence).advise(causes, check));
    } else if !cold {
        let title = "The engine temperature is normal";
        all.push(finding(AREA, Level::Ok, title, evidence));
    }
    !cold
}

pub(crate) fn mean_and_spread(values: &[f64]) -> (f64, f64) {
    let count = values.len() as f64;
    let mean = values.iter().sum::<f64>() / count;
    let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / count;
    (mean, variance.sqrt())
}

/// Steady, and slow enough that nobody is pressing the accelerator.
pub(crate) fn is_settled(readings: &Readings) -> bool {
    let (mean, spread) = mean_and_spread(&readings["engine speed"]);
    mean < FASTEST_IDLE_RPM && spread <= ROUGH_IDLE_RPM
}

fn steadiness(idle: &Readings, all: &mut Vec<Finding>) {
    const AREA: &str = "Idle";
    let speeds = &idle["engine speed"];
    let (mean, spread) = mean_and_spread(speeds);
    let lowest = speeds.iter().copied().fold(f64::MAX, f64::min);
    let highest = speeds.iter().copied().fold(f64::MIN, f64::max);
    let evidence = format!("{mean:.0} rpm on average, between {lowest:.0} and {highest:.0}.");
    all.push(if spread > ROUGH_IDLE_RPM {
        finding(AREA, Level::Watch, "The idle is unsteady", evidence).advise(
            "Misfires, an air leak or a dirty throttle body can cause this. So can the air conditioning switching on and off.",
            "Scan again with the air conditioning off.",
        )
    } else {
        finding(AREA, Level::Ok, "The idle is steady", evidence)
    });
}

/// The middle value, so that one odd reading changes nothing.
fn median(readings: &Readings, signal: &str) -> Option<f64> {
    median_of(readings.get(signal)?.iter().copied())
}

pub(crate) fn median_of(values: impl Iterator<Item = f64>) -> Option<f64> {
    let mut values: Vec<f64> = values.collect();
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied()
}
