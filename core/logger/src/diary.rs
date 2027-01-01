//! What the store knows about one car over time: its starts, its latest trips and the owner's notes.

use crate::store::{Store, Trip};
use rusqlite::{Result, params};

/// A note belongs to the last drive if it was written at most this long after it began.
const SAME_OUTING_S: f64 = 12.0 * 3600.0;

/// An engine start whose voltage dip was seen.
#[derive(Debug, Clone, PartialEq)]
pub struct Cranking {
    pub ts: f64,
    pub dip_v: f64,
    /// The engine's temperature at that moment.
    pub coolant_c: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub id: i64,
    pub ts: f64,
    pub text: String,
    /// The drive it was written on or soon after.
    pub trip: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Measure {
    pub name: String,
    pub value: f64,
    pub unit: String,
}

impl Store {
    /// Oldest first.
    pub fn crankings(&self, vehicle: i64) -> Result<Vec<Cranking>> {
        self.db
            .prepare(
                "SELECT start_ts, resting_v - min_crank_v, start_coolant_c FROM starts
                 JOIN trips ON trips.id = trip_id
                 WHERE vehicle_id = ?1 AND dip_captured ORDER BY start_ts",
            )?
            .query_map([vehicle], |row| {
                Ok(Cranking {
                    ts: row.get(0)?,
                    dip_v: row.get(1)?,
                    coolant_c: row.get(2)?,
                })
            })?
            .collect()
    }

    /// The latest finished trips of one car, newest first.
    pub fn latest_trips(&self, vehicle: i64, count: usize) -> Result<Vec<Trip>> {
        let ids: Vec<i64> = self
            .db
            .prepare(
                "SELECT id FROM trips WHERE vehicle_id = ?1 AND end_ts IS NOT NULL
                 ORDER BY start_ts DESC LIMIT ?2",
            )?
            .query_map(params![vehicle, count as i64], |row| row.get(0))?
            .collect::<Result<_>>()?;
        let all = self.trips()?;
        let find = |id| all.iter().find(|t| t.id == id).cloned();
        Ok(ids.into_iter().filter_map(find).collect())
    }

    /// Finished trips of one car that began after this time, oldest first.
    pub fn trips_since(&self, vehicle: i64, ts: f64) -> Result<Vec<Trip>> {
        self.db
            .prepare(
                "SELECT id, start_ts, end_ts, distance_km, fuel_used_l FROM trips
                 WHERE vehicle_id = ?1 AND start_ts > ?2 AND end_ts IS NOT NULL ORDER BY start_ts",
            )?
            .query_map(params![vehicle, ts], |row| {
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

    /// Id and time of the latest scan of one car.
    pub fn latest_scan(&self, vehicle: i64) -> Result<Option<(i64, f64)>> {
        self.scan_before(vehicle, f64::MAX)
    }

    /// The scan of the same car before this one.
    pub fn previous_scan(&self, scan: i64) -> Result<Option<(i64, f64)>> {
        let sql = "SELECT vehicle_id, ts FROM scans WHERE id = ?1";
        let (vehicle, ts) = self
            .db
            .query_row(sql, [scan], |row| Ok((row.get(0)?, row.get(1)?)))?;
        self.scan_before(vehicle, ts)
    }

    fn scan_before(&self, vehicle: i64, ts: f64) -> Result<Option<(i64, f64)>> {
        self.db
            .prepare(
                "SELECT id, ts FROM scans WHERE vehicle_id = ?1 AND ts < ?2 ORDER BY ts DESC LIMIT 1",
            )?
            .query_map(params![vehicle, ts], |row| Ok((row.get(0)?, row.get(1)?)))?
            .next()
            .transpose()
    }

    pub fn measures(&self, scan: i64) -> Result<Vec<Measure>> {
        self.db
            .prepare("SELECT name, value, unit FROM scan_values WHERE scan_id = ?1 ORDER BY name")?
            .query_map([scan], |row| {
                Ok(Measure {
                    name: row.get(0)?,
                    value: row.get(1)?,
                    unit: row.get(2)?,
                })
            })?
            .collect()
    }

    pub fn add_note(&mut self, vehicle: i64, ts: f64, text: &str) -> Result<()> {
        let sql = "INSERT INTO notes (vehicle_id, ts, text) VALUES (?1, ?2, ?3)";
        self.db.execute(sql, params![vehicle, ts, text])?;
        Ok(())
    }

    pub fn delete_note(&mut self, note: i64) -> Result<()> {
        self.db.execute("DELETE FROM notes WHERE id = ?1", [note])?;
        Ok(())
    }

    /// Newest first.
    pub fn notes(&self, vehicle: i64) -> Result<Vec<Note>> {
        self.db
            .prepare(
                "SELECT id, ts, text,
                    (SELECT trips.id FROM trips WHERE trips.vehicle_id = notes.vehicle_id
                     AND start_ts <= notes.ts AND start_ts > notes.ts - ?2
                     ORDER BY start_ts DESC LIMIT 1)
                 FROM notes WHERE vehicle_id = ?1 ORDER BY ts DESC, id DESC",
            )?
            .query_map(params![vehicle, SAME_OUTING_S], |row| {
                Ok(Note {
                    id: row.get(0)?,
                    ts: row.get(1)?,
                    text: row.get(2)?,
                    trip: row.get(3)?,
                })
            })?
            .collect()
    }
}
