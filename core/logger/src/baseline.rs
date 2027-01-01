//! What is kept for learning a car's normal: the results of each drive, and when learning began.

use crate::store::Store;
use rusqlite::{OptionalExtension, Result, params};
use std::collections::BTreeMap;

/// Stored with the results, so that a drive without any of them still counts as measured.
const VERSION: &str = "version";

impl Store {
    /// Replaces what was known about this drive.
    pub fn save_features(&mut self, trip: i64, version: u32, values: &[(&str, f64)]) -> Result<()> {
        let all = self.db.transaction()?;
        all.execute("DELETE FROM trip_features WHERE trip_id = ?1", [trip])?;
        for (feature, value) in values.iter().chain(&[(VERSION, f64::from(version))]) {
            all.execute(
                "INSERT INTO trip_features (trip_id, feature, value) VALUES (?1, ?2, ?3)",
                params![trip, feature, value],
            )?;
        }
        all.commit()
    }

    /// `None` if this version has not measured the drive yet.
    pub fn features(&self, trip: i64, version: u32) -> Result<Option<BTreeMap<String, f64>>> {
        let mut found: BTreeMap<String, f64> = self
            .db
            .prepare("SELECT feature, value FROM trip_features WHERE trip_id = ?1")?
            .query_map([trip], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_>>()?;
        let measured = found.remove(VERSION) == Some(f64::from(version));
        Ok(measured.then_some(found))
    }

    /// Forgets the learned normal. Only drives after this time count from now on.
    pub fn learn_again(&mut self, vehicle: i64, ts: f64) -> Result<()> {
        let sql = "INSERT OR REPLACE INTO learning (vehicle_id, since_ts) VALUES (?1, ?2)";
        self.db.execute(sql, params![vehicle, ts])?;
        Ok(())
    }

    /// Zero, so every drive counts, unless learning was started again.
    pub fn learning_since(&self, vehicle: i64) -> Result<f64> {
        let sql = "SELECT since_ts FROM learning WHERE vehicle_id = ?1";
        let since = self.db.query_row(sql, [vehicle], |row| row.get(0));
        Ok(since.optional()?.unwrap_or(0.0))
    }

    /// Whether any trouble code was open at some moment between these times.
    pub fn had_code(&self, vehicle: i64, from: f64, to: f64) -> Result<bool> {
        self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM dtc_events WHERE vehicle_id = ?1 AND ts <= ?3
             AND (cleared_ts IS NULL OR cleared_ts > ?2))",
            params![vehicle, from, to],
            |row| row.get(0),
        )
    }
}
