//! Keeps everything in one SQLite file. The file holds the real VIN, so it must stay private.

use crate::diary::Measure;
use crate::trip::RUNNING_ABOVE_RPM;
use protocol::decode::MonitorStatus;
use protocol::session::CodeKind;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Result, TransactionBehavior, params};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const FUEL_G_PER_L: f64 = 745.0;
/// Exhaust is the fuel plus 14.7 times as much air.
const EXHAUST_PER_FUEL: f64 = 15.7;
/// Raise this when totals must be worked out again from the saved samples.
const TOTALS_VERSION: i64 = 1;
/// Readings further apart than this say nothing about what happened between them.
const LONGEST_GAP_S: f64 = 10.0;

/// The car's own fuel rate is too high, so it only shows when no fuel is injected at all.
pub fn litres_per_s(exhaust_kg_per_h: f64, coasting: bool) -> f64 {
    if coasting {
        return 0.0;
    }
    exhaust_kg_per_h / 3.6 / EXHAUST_PER_FUEL / FUEL_G_PER_L
}

/// How many drives a backup holds. Fails if the file is damaged or not one of ours.
pub fn drives_in(backup: &Path) -> Result<i64> {
    let db = Connection::open_with_flags(backup, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let state: String = db.pragma_query_value(None, "quick_check", |row| row.get(0))?;
    if state != "ok" {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let sql = "SELECT count(*) FROM trips JOIN vehicles ON vehicles.id = vehicle_id";
    db.query_row(sql, [], |row| row.get(0))
}

/// Replaces everything in `database` with the backup. What was there before is kept next to it, in
/// a file ending in `previous.sqlite`. Must not run during a drive.
pub fn restore(database: &Path, backup: &Path) -> Result<()> {
    drives_in(backup)?;
    let previous = database.with_extension("previous.sqlite");
    // A missing file is fine. Any other problem shows when the copy is written.
    let _ = std::fs::remove_file(&previous);
    Store::open_alongside(database)?.copy_to(&previous)?;
    let from = Connection::open_with_flags(backup, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut to = Connection::open(database)?;
    // All or nothing: if it is interrupted, SQLite goes back to the old content.
    rusqlite::backup::Backup::new(&from, &mut to)?.run_to_completion(
        1000,
        std::time::Duration::ZERO,
        None,
    )?;
    drop(to);
    // The backup may come from an older version of the app.
    Store::open(database)?;
    Ok(())
}

pub struct Store {
    pub(crate) db: Connection,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub ts: f64,
    pub signal: &'static str,
    pub value: f64,
}

#[derive(Debug, Clone)]
pub struct NewTrip {
    pub start_ts: f64,
    pub start_coolant_c: Option<f64>,
    pub ambient_c: Option<f64>,
}

/// `None` in the last three means unknown, not zero.
#[derive(Debug, Clone, PartialEq)]
pub struct Trip {
    pub id: i64,
    pub start_ts: f64,
    pub end_ts: Option<f64>,
    pub distance_km: Option<f64>,
    pub fuel_used_l: Option<f64>,
}

/// Adapter voltage around an engine start.
#[derive(Debug, Clone, PartialEq)]
pub struct Start {
    pub resting_v: Option<f64>,
    pub min_crank_v: Option<f64>,
    pub dip_captured: bool,
}

/// Ordered from most to least serious.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Act,
    Watch,
    NotTested,
    Ok,
}

impl Level {
    const NAMES: [(Self, &str); 4] = [
        (Self::Act, "act"),
        (Self::Watch, "watch"),
        (Self::NotTested, "not tested"),
        (Self::Ok, "ok"),
    ];

    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize].1
    }

    fn parse(name: &str) -> Option<Self> {
        let found = Self::NAMES.iter().find(|(_, n)| *n == name);
        found.map(|(level, _)| *level)
    }
}

/// One line of a scan report. Empty texts mean that there is nothing to say.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub area: String,
    pub level: Level,
    pub title: String,
    pub evidence: String,
    pub causes: String,
    pub check_first: String,
    /// The trouble code this is about, so that the app can add its description.
    pub code: Option<String>,
}

impl Finding {
    pub fn advise(self, causes: &str, check_first: &str) -> Self {
        Self {
            causes: causes.to_string(),
            check_first: check_first.to_string(),
            ..self
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scan {
    pub id: i64,
    pub ts: f64,
    /// Such as "2021 Volkswagen".
    pub car: String,
}

const VOLKSWAGEN: &str = "Volkswagen";

/// The first characters of a VIN belong to the maker.
fn brand(vin: &str) -> &'static str {
    match vin.get(..2).unwrap_or_default() {
        "WV" | "3V" | "1V" => VOLKSWAGEN,
        "KM" | "5N" | "2H" => "Hyundai",
        "JA" | "4A" => "Mitsubishi",
        _ => "Car",
    }
}

/// Brand and model year, read from the VIN. The VIN itself is not shown.
fn car_name(vin: &str) -> String {
    let brand = brand(vin);
    // North American rule: position 10 is the year. A letter in position 7 means 2010 or later.
    let vin = vin.as_bytes();
    let year = b"ABCDEFGHJKLMNPRSTVWXY123456789"
        .iter()
        .position(|c| Some(c) == vin.get(9))
        .filter(|_| vin.get(6).is_some_and(u8::is_ascii_alphabetic));
    match year {
        Some(years) => format!("{} {brand}", 2010 + years),
        None => brand.to_string(),
    }
}

/// Adds up a rate over time: the average of each two neighbours times the time between them.
fn total(points: &[(f64, f64)]) -> Option<f64> {
    let pairs = points
        .windows(2)
        .map(|p| (p[1].0 - p[0].0, p[0].1 + p[1].1));
    let close = pairs.filter(|(seconds, _)| *seconds <= LONGEST_GAP_S);
    let sum = close.map(|(seconds, sum)| seconds * sum / 2.0).sum();
    (!points.is_empty()).then_some(sum)
}

impl Store {
    /// Opens or creates the file. A trip left open by a crash is finished from its saved samples. Totals
    /// worked out by an older version are worked out again.
    pub fn open(path: &Path) -> Result<Self> {
        let mut store = Self::open_alongside(path)?;
        let version: i64 = store
            .db
            .pragma_query_value(None, "user_version", |r| r.get(0))?;
        let unfinished: Vec<i64> = store
            .db
            .prepare("SELECT id FROM trips WHERE end_ts IS NULL OR ?1")?
            .query_map([version < TOTALS_VERSION], |row| row.get(0))?
            .collect::<Result<_>>()?;
        for trip in unfinished {
            store.finish_trip(trip)?;
        }
        store
            .db
            .pragma_update(None, "user_version", TOTALS_VERSION)?;
        Ok(store)
    }

    /// Opens or creates the file but leaves open trips alone, because one may be recording now.
    pub fn open_alongside(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(include_str!("schema.sql"))?;
        Ok(Self { db })
    }

    /// Finds a known car, with the PIDs it supports.
    pub fn vehicle(&self, vin: &str) -> Result<Option<(i64, BTreeSet<u8>)>> {
        let sql = "SELECT id, supported_pids FROM vehicles WHERE vin = ?1";
        let row = self.db.query_row(sql, [vin], |row| {
            let pids: String = row.get(1)?;
            let pids = pids.split_whitespace();
            let pids = pids.filter_map(|p| u8::from_str_radix(p, 16).ok());
            Ok((row.get(0)?, pids.collect()))
        });
        row.optional()
    }

    pub fn add_vehicle(
        &mut self,
        vin: &str,
        protocol: &str,
        pids: &BTreeSet<u8>,
        ts: f64,
    ) -> Result<i64> {
        let pids: Vec<String> = pids.iter().map(|p| format!("{p:02X}")).collect();
        self.db.execute(
            "INSERT INTO vehicles (vin, protocol, supported_pids, created_ts) VALUES (?1, ?2, ?3, ?4)",
            params![vin, protocol, pids.join(" "), ts],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    /// Whether this is a car from Volkswagen, whose control units keep a fault memory of their own.
    pub fn is_volkswagen(&self, vehicle: i64) -> Result<bool> {
        let sql = "SELECT vin FROM vehicles WHERE id = ?1";
        let vin: String = self.db.query_row(sql, [vehicle], |row| row.get(0))?;
        Ok(brand(&vin) == VOLKSWAGEN)
    }

    pub fn begin_trip(&mut self, vehicle: i64, trip: &NewTrip) -> Result<i64> {
        self.db.execute(
            "INSERT INTO trips (vehicle_id, start_ts, start_coolant_c, ambient_c) VALUES (?1, ?2, ?3, ?4)",
            params![vehicle, trip.start_ts, trip.start_coolant_c, trip.ambient_c],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    /// Saves all samples, or none if something fails.
    pub fn add_samples(&mut self, trip: i64, samples: &[Sample]) -> Result<()> {
        let all = self.db.transaction()?;
        {
            let mut name =
                all.prepare_cached("INSERT OR IGNORE INTO signals (name) VALUES (?1)")?;
            // Two readings of one signal at the same instant can only be the same reading.
            let mut insert = all.prepare_cached(
                "INSERT OR REPLACE INTO samples (trip_id, signal_id, ts, value)
                 VALUES (?1, (SELECT id FROM signals WHERE name = ?2), ?3, ?4)",
            )?;
            let names: BTreeSet<&str> = samples.iter().map(|s| s.signal).collect();
            for signal in names {
                name.execute([signal])?;
            }
            for s in samples {
                insert.execute(params![trip, s.signal, s.ts, s.value])?;
            }
        }
        all.commit()
    }

    /// Works out the end, distance and fuel from the saved samples. The trip ends when the engine
    /// was last seen running, so waiting for the car to fall silent does not count.
    pub fn finish_trip(&mut self, trip: i64) -> Result<()> {
        let end: Option<f64> = self.db.query_row(
            "SELECT MAX(ts) FROM named_samples WHERE trip_id = ?1 AND signal = 'engine speed' AND value > ?2",
            params![trip, RUNNING_ABOVE_RPM],
            |row| row.get(0),
        )?;
        let distance_km = total(&self.samples(trip, "vehicle speed")?).map(|sum| sum / 3600.0);
        let fuel_l = total(&self.fuel_flow(trip)?);
        self.db.execute(
            "UPDATE trips SET end_ts = COALESCE(?2, start_ts), distance_km = ?3, fuel_used_l = ?4 WHERE id = ?1",
            params![trip, end, distance_km, fuel_l],
        )?;
        Ok(())
    }

    /// Litres per second over a trip, from the exhaust flow. The car's own fuel rate is about 2.8
    /// times too high, so it only shows when no fuel is injected at all, which is while coasting.
    pub fn fuel_flow(&self, trip: i64) -> Result<Vec<(f64, f64)>> {
        let own = self.samples(trip, "fuel rate")?;
        let exhaust = self.samples(trip, "exhaust flow")?.into_iter();
        Ok(exhaust
            .map(|(ts, kg_per_h)| {
                let before = own.partition_point(|p| p.0 <= ts);
                let coasting = before > 0 && own[before - 1].1 == 0.0;
                (ts, litres_per_s(kg_per_h, coasting))
            })
            .collect())
    }

    /// Writes a complete copy to a new file, even while a drive is being recorded.
    pub fn copy_to(&self, path: &Path) -> Result<()> {
        self.db
            .execute("VACUUM INTO ?1", [path.to_string_lossy()])?;
        Ok(())
    }

    /// Trouble codes that were first seen on this trip.
    pub fn new_codes(&self, trip: i64) -> Result<Vec<String>> {
        let start = "new pending code ";
        self.db
            .prepare("SELECT reason FROM snapshots WHERE trip_id = ?1 ORDER BY ts")?
            .query_map([trip], |row| row.get::<_, String>(0))?
            .filter_map(|reason| match reason {
                Ok(reason) => reason.strip_prefix(start).map(|code| Ok(code.to_string())),
                Err(e) => Some(Err(e)),
            })
            .collect()
    }

    /// Deletes a finished trip with everything recorded on it. Returns false, and deletes nothing, if
    /// the trip does not exist or is still being recorded. Trouble codes belong to the car and stay.
    pub fn delete_trip(&mut self, trip: i64) -> Result<bool> {
        // Overwrite the data. Otherwise it would stay readable in the file until reused.
        self.db.pragma_update(None, "secure_delete", true)?;
        let all = self.db.transaction()?;
        let sql = "SELECT EXISTS (SELECT 1 FROM trips WHERE id = ?1 AND end_ts IS NOT NULL)";
        if !all.query_row(sql, [trip], |row| row.get(0))? {
            return Ok(false);
        }
        for sql in [
            "DELETE FROM samples WHERE trip_id = ?1",
            "DELETE FROM starts WHERE trip_id = ?1",
            "DELETE FROM snapshots WHERE trip_id = ?1",
            "DELETE FROM trip_features WHERE trip_id = ?1",
            "DELETE FROM trips WHERE id = ?1",
        ] {
            all.execute(sql, [trip])?;
        }
        all.commit()?;
        Ok(true)
    }

    /// Every reading of a trip in order of time, with seconds since the start of the trip.
    pub fn all_samples(&self, trip: i64) -> Result<Vec<(f64, String, f64)>> {
        self.db
            .prepare(
                "SELECT ts - start_ts, signal, value FROM named_samples
                 JOIN trips ON trips.id = trip_id WHERE trip_id = ?1 ORDER BY ts",
            )?
            .query_map([trip], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect()
    }

    /// Time and value of every reading of one signal, in order.
    pub fn samples(&self, trip: i64, signal: &str) -> Result<Vec<(f64, f64)>> {
        self.db
            .prepare(
                "SELECT ts, value FROM named_samples WHERE trip_id = ?1 AND signal = ?2 ORDER BY ts",
            )?
            .query_map(params![trip, signal], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Code, kind and time first seen of every code of this car that has not disappeared.
    pub fn open_codes(&self, vehicle: i64) -> Result<Vec<(String, String, f64)>> {
        self.db
            .prepare(
                "SELECT code, kind, ts FROM dtc_events WHERE vehicle_id = ?1 AND cleared_ts IS NULL ORDER BY ts DESC",
            )?
            .query_map([vehicle], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect()
    }

    /// Car, time, check-engine light and unfinished self-tests from the latest check of any car.
    pub fn last_monitor_status(&self) -> Result<Option<(i64, f64, bool, String)>> {
        let sql = "SELECT vehicle_id, ts, mil_on, incomplete FROM monitor_status ORDER BY ts DESC LIMIT 1";
        let row = |row: &rusqlite::Row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?));
        self.db.query_row(sql, [], row).optional()
    }

    pub fn trips(&self) -> Result<Vec<Trip>> {
        self.db
            .prepare("SELECT id, start_ts, end_ts, distance_km, fuel_used_l FROM trips ORDER BY start_ts")?
            .query_map([], |row| {
                Ok(Trip {
                    id: row.get(0)?,
                    start_ts: row.get(1)?,
                    end_ts: row.get(2)?,
                    distance_km: row.get(3)?,
                    fuel_used_l: row.get(4)?,
                })
            })?
            .collect()
    }

    pub fn add_start(&mut self, trip: i64, start: &Start) -> Result<()> {
        self.db.execute(
            "INSERT INTO starts (trip_id, resting_v, min_crank_v, dip_captured) VALUES (?1, ?2, ?3, ?4)",
            params![trip, start.resting_v, start.min_crank_v, start.dip_captured],
        )?;
        Ok(())
    }

    /// The values themselves are ordinary samples with nearby times.
    pub fn add_snapshot(&mut self, trip: i64, ts: f64, reason: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO snapshots (trip_id, ts, reason) VALUES (?1, ?2, ?3)",
            params![trip, ts, reason],
        )?;
        Ok(())
    }

    /// Compares the codes just read with the ones known so far. Returns the new ones.
    pub fn update_codes(
        &mut self,
        vehicle: i64,
        ts: f64,
        kind: CodeKind,
        codes: &[String],
    ) -> Result<Vec<String>> {
        let kind = match kind {
            CodeKind::Stored => "stored",
            CodeKind::Pending => "pending",
            CodeKind::Permanent => "permanent",
        };
        // Reads before it writes. Without claiming the file first, SQLite would not wait for the app, which
        // may be saving something else, and the recording would end.
        let all = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let known: Vec<(i64, String)> = all
            .prepare(
                "SELECT id, code FROM dtc_events WHERE vehicle_id = ?1 AND kind = ?2 AND cleared_ts IS NULL",
            )?
            .query_map(params![vehicle, kind], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_>>()?;
        for (id, _) in known.iter().filter(|(_, code)| !codes.contains(code)) {
            all.execute(
                "UPDATE dtc_events SET cleared_ts = ?2 WHERE id = ?1",
                params![id, ts],
            )?;
        }
        let mut new: Vec<String> = Vec::new();
        for code in codes {
            // Two control units can report the same code.
            if new.contains(code) || known.iter().any(|(_, k)| k == code) {
                continue;
            }
            all.execute(
                "INSERT INTO dtc_events (vehicle_id, ts, code, kind) VALUES (?1, ?2, ?3, ?4)",
                params![vehicle, ts, code, kind],
            )?;
            new.push(code.clone());
        }
        all.commit()?;
        Ok(new)
    }

    /// Saves what a health check found. `None` means no answer, so what was known stays.
    pub fn save_health(
        &mut self,
        vehicle: i64,
        ts: f64,
        stored: &Option<Vec<String>>,
        pending: &Option<Vec<String>>,
        status: &Option<MonitorStatus>,
    ) -> Result<()> {
        for (kind, codes) in [(CodeKind::Stored, stored), (CodeKind::Pending, pending)] {
            if let Some(codes) = codes {
                self.update_codes(vehicle, ts, kind, codes)?;
            }
        }
        if let Some(status) = status {
            self.add_monitor_status(vehicle, ts, status)?;
        }
        Ok(())
    }

    /// Saves a whole report, or nothing if something fails.
    pub fn add_scan(
        &mut self,
        vehicle: i64,
        ts: f64,
        findings: &[Finding],
        measures: &[Measure],
    ) -> Result<i64> {
        let all = self.db.transaction()?;
        all.execute(
            "INSERT INTO scans (vehicle_id, ts) VALUES (?1, ?2)",
            params![vehicle, ts],
        )?;
        let scan = all.last_insert_rowid();
        for m in measures {
            all.execute(
                "INSERT INTO scan_values (scan_id, name, value, unit) VALUES (?1, ?2, ?3, ?4)",
                params![scan, m.name, m.value, m.unit],
            )?;
        }
        for f in findings {
            all.execute(
                "INSERT INTO findings (scan_id, area, level, title, evidence, causes, check_first, code)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![scan, f.area, f.level.name(), f.title, f.evidence, f.causes, f.check_first, f.code],
            )?;
        }
        all.commit()?;
        Ok(scan)
    }

    /// The single readings behind a report, to be able to question its verdicts later.
    pub fn add_scan_readings(
        &mut self,
        scan: i64,
        part: &str,
        readings: &BTreeMap<&'static str, Vec<f64>>,
    ) -> Result<()> {
        let all = self.db.transaction()?;
        for (signal, values) in readings {
            for (i, value) in values.iter().enumerate() {
                all.execute(
                    "INSERT INTO scan_readings (scan_id, part, signal, position, value)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![scan, part, signal, i as i64, value],
                )?;
            }
        }
        all.commit()
    }

    /// Newest first.
    pub fn scans(&self) -> Result<Vec<Scan>> {
        self.db
            .prepare(
                "SELECT scans.id, ts, vin FROM scans JOIN vehicles ON vehicles.id = vehicle_id
                 ORDER BY ts DESC",
            )?
            .query_map([], |row| {
                Ok(Scan {
                    id: row.get(0)?,
                    ts: row.get(1)?,
                    car: car_name(&row.get::<_, String>(2)?),
                })
            })?
            .collect()
    }

    /// The report of one scan, most serious first.
    pub fn findings(&self, scan: i64) -> Result<Vec<Finding>> {
        self.db
            .prepare(
                "SELECT area, level, title, evidence, causes, check_first, code FROM findings
                 WHERE scan_id = ?1 ORDER BY id",
            )?
            .query_map([scan], |row| {
                Ok(Finding {
                    area: row.get(0)?,
                    // An unknown level must not look like a good result.
                    level: Level::parse(&row.get::<_, String>(1)?).unwrap_or(Level::NotTested),
                    title: row.get(2)?,
                    evidence: row.get(3)?,
                    causes: row.get(4)?,
                    check_first: row.get(5)?,
                    code: row.get(6)?,
                })
            })?
            .collect()
    }

    pub fn add_monitor_status(
        &mut self,
        vehicle: i64,
        ts: f64,
        status: &MonitorStatus,
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO monitor_status (vehicle_id, ts, mil_on, dtc_count, incomplete) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![vehicle, ts, status.mil_on, status.code_count, status.incomplete.join(", ")],
        )?;
        Ok(())
    }
}
