//! What changed between a scan and the one before it.

use logger::diary::Measure;
use logger::store::{Finding, Level, Store};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    New,
    Worse,
    Better,
    Gone,
    /// It was there before, and this scan could not look.
    NotChecked,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    /// When the earlier scan was made.
    pub since: f64,
    pub changes: Vec<(Change, Finding)>,
    /// Numbers that both scans have: now, and before.
    pub measures: Vec<(Measure, f64)>,
}

/// `None` if this was the car's first scan.
pub fn compare(store: &Store, scan: i64) -> rusqlite::Result<Option<Comparison>> {
    let Some((before, since)) = store.previous_scan(scan)? else {
        return Ok(None);
    };
    let changes = changes(&store.findings(before)?, &store.findings(scan)?);
    let old = store.measures(before)?;
    let measures = store.measures(scan)?.into_iter().filter_map(|now| {
        let before = old.iter().find(|m| m.name == now.name)?.value;
        Some((now, before))
    });
    Ok(Some(Comparison {
        since,
        changes,
        measures: measures.collect(),
    }))
}

fn is_problem(f: &&Finding) -> bool {
    f.level <= Level::Watch
}

/// The title that `schema.sql` gives to VW entries of the first version.
const MISREAD: &str = "An entry was read wrongly by an older version";

/// A code can move from pending to stored, which changes the title but not the fault.
fn same(a: &Finding, b: &Finding) -> bool {
    match (&a.code, &b.code) {
        (Some(a), Some(b)) => a == b,
        (None, None) => a.area == b.area && a.title == b.title,
        _ => false,
    }
}

fn changes(before: &[Finding], now: &[Finding]) -> Vec<(Change, Finding)> {
    // Entries that an older version misread may well be the same ones, so they are not called new.
    let misread = |area: &str| before.iter().any(|f| f.area == area && f.title == MISREAD);
    let mut all = Vec::new();
    for f in now.iter().filter(is_problem) {
        let old = before.iter().filter(is_problem).find(|old| same(old, f));
        let change = match old.map(|old| old.level.cmp(&f.level)) {
            None if misread(&f.area) => continue,
            None => Change::New,
            Some(std::cmp::Ordering::Greater) => Change::Worse,
            Some(std::cmp::Ordering::Less) => Change::Better,
            Some(std::cmp::Ordering::Equal) => continue,
        };
        all.push((change, f.clone()));
    }
    for f in before.iter().filter(is_problem) {
        if now.iter().filter(is_problem).any(|new| same(new, f)) {
            continue;
        }
        // The live check covers several areas. If it did not run, they are all missing.
        let looked = now.iter().any(|new| new.area == f.area)
            && !now
                .iter()
                .any(|new| new.area == f.area && new.level == Level::NotTested);
        let change = if looked {
            Change::Gone
        } else {
            Change::NotChecked
        };
        all.push((change, f.clone()));
    }
    all
}
