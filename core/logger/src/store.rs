//! Keeps everything in one SQLite file. The file holds the real VIN, so it must stay private.

use crate::trip::RUNNING_ABOVE_RPM;
use protocol::decode::MonitorStatus;
use protocol::session::CodeKind;
use rusqlite::{Connection, OptionalExtension, Result, params};
use std::collections::BTreeSet;
use std::path::Path;

const FUEL_G_PER_L: f64 = 745.0;
/// Readings further apart than this say nothing about what happened between them.
const LONGEST_GAP_S: f64 = 10.0;

pub struct Store {
    db: Connection,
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

impl Store {
    /// Opens or creates the file. A trip left open by a crash is finished from its saved samples.
    pub fn open(path: &Path) -> Result<Self> {
        let mut store = Self::open_alongside(path)?;
        let unfinished: Vec<i64> = store
            .db
            .prepare("SELECT id FROM trips WHERE end_ts IS NULL")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_>>()?;
        for trip in unfinished {
            store.finish_trip(trip)?;
        }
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
        let distance_km = self.total(trip, "vehicle speed")?.map(|sum| sum / 3600.0);
        let fuel_l = self
            .total(trip, "fuel rate")?
            .map(|grams| grams / FUEL_G_PER_L);
        self.db.execute(
            "UPDATE trips SET end_ts = COALESCE(?2, start_ts), distance_km = ?3, fuel_used_l = ?4 WHERE id = ?1",
            params![trip, end, distance_km, fuel_l],
        )?;
        Ok(())
    }

    /// Adds up a rate over time: the average of each two neighbours times the time between them.
    fn total(&self, trip: i64, signal: &str) -> Result<Option<f64>> {
        let points = self.samples(trip, signal)?;
        let pairs = points
            .windows(2)
            .map(|p| (p[1].0 - p[0].0, p[0].1 + p[1].1));
        let close = pairs.filter(|(seconds, _)| *seconds <= LONGEST_GAP_S);
        let sum = close.map(|(seconds, sum)| seconds * sum / 2.0).sum();
        Ok((!points.is_empty()).then_some(sum))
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

    /// Code, kind and time first seen of every code that has not disappeared.
    pub fn open_codes(&self) -> Result<Vec<(String, String, f64)>> {
        self.db
            .prepare(
                "SELECT code, kind, ts FROM dtc_events WHERE cleared_ts IS NULL ORDER BY ts DESC",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect()
    }

    /// Time, check-engine light and unfinished self-tests from the latest check.
    pub fn last_monitor_status(&self) -> Result<Option<(f64, bool, String)>> {
        let sql = "SELECT ts, mil_on, incomplete FROM monitor_status ORDER BY ts DESC LIMIT 1";
        let row = |row: &rusqlite::Row| Ok((row.get(0)?, row.get(1)?, row.get(2)?));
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
        let all = self.db.transaction()?;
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
