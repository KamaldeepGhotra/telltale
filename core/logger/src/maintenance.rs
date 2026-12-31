//! Which service is due, by distance and by time, whichever comes first.

use crate::store::Store;
use rusqlite::{OptionalExtension, Result, params};

const DAY_S: f64 = 86_400.0;
const MONTH_S: f64 = 30.44 * DAY_S;
const SOON_KM: f64 = 1_000.0;
const SOON_S: f64 = 30.0 * DAY_S;

struct Interval {
    item: &'static str,
    km: Option<f64>,
    months: Option<f64>,
}

const fn every(item: &'static str, km: Option<f64>, months: Option<f64>) -> Interval {
    Interval { item, km, months }
}

/// Volkswagen's US schedule for the Jetta, with miles turned into round kilometres. See
/// docs/DECISIONS.md. Other markets differ, so every interval can be changed in the app.
const SCHEDULE: [Interval; 8] = [
    every("Engine oil and filter", Some(16_000.0), Some(12.0)),
    every("Cabin filter", Some(32_000.0), Some(24.0)),
    every("Engine air filter", Some(96_000.0), Some(72.0)),
    every("Spark plugs", Some(128_000.0), Some(72.0)),
    every("Brake fluid", None, Some(24.0)),
    every("Automatic transmission fluid", Some(128_000.0), None),
    // Not in Volkswagen's list. A common recommendation.
    every("Tire rotation", Some(16_000.0), Some(12.0)),
    every("Inspection", Some(32_000.0), Some(24.0)),
];

/// Ordered from most to least pressing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Due {
    Overdue,
    Soon,
    Later,
    /// Nobody knows when it was last done. That is fine, so it comes last and never warns.
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Service {
    pub item: String,
    pub every_km: Option<f64>,
    pub every_months: Option<f64>,
    /// The interval before the user changed it.
    pub standard_km: Option<f64>,
    pub standard_months: Option<f64>,
    pub last_ts: Option<f64>,
    pub last_km: Option<f64>,
    pub due_ts: Option<f64>,
    pub due_km: Option<f64>,
    /// When it will probably be due, with the distance driven per day so far.
    pub expected_ts: Option<f64>,
    pub due: Due,
}

impl Store {
    pub fn add_odometer(&mut self, vehicle: i64, ts: f64, km: f64) -> Result<()> {
        let sql = "INSERT INTO odometer (vehicle_id, ts, km) VALUES (?1, ?2, ?3)";
        self.db.execute(sql, params![vehicle, ts, km])?;
        Ok(())
    }

    /// Time and value of the latest reading.
    pub fn odometer(&self, vehicle: i64) -> Result<Option<(f64, f64)>> {
        let sql = "SELECT ts, km FROM odometer WHERE vehicle_id = ?1 ORDER BY ts DESC LIMIT 1";
        let row = |row: &rusqlite::Row| Ok((row.get(0)?, row.get(1)?));
        self.db.query_row(sql, [vehicle], row).optional()
    }

    /// From the odometer readings of the last three months. `None` if they cover less than two
    /// weeks, because a few days say little about a usual week.
    fn km_per_day(&self, vehicle: i64, now: f64) -> Result<Option<f64>> {
        let sql = "SELECT MIN(ts), MAX(ts), MIN(km), MAX(km) FROM odometer WHERE vehicle_id = ?1 AND ts > ?2";
        let since = now - 90.0 * DAY_S;
        let ends = self.db.query_row(sql, params![vehicle, since], |row| {
            Ok((
                row.get::<_, Option<f64>>(0)?,
                row.get::<_, Option<f64>>(1)?,
                row.get::<_, Option<f64>>(2)?,
                row.get::<_, Option<f64>>(3)?,
            ))
        })?;
        let (Some(first), Some(last), Some(low), Some(high)) = ends else {
            return Ok(None);
        };
        let days = (last - first) / DAY_S;
        Ok((days >= 14.0 && high > low).then_some((high - low) / days))
    }

    /// Every service of the schedule, most pressing first.
    pub fn maintenance(&self, vehicle: i64, now: f64) -> Result<Vec<Service>> {
        let odometer = self.odometer(vehicle)?.map(|(_, km)| km);
        let km_per_day = self.km_per_day(vehicle, now)?;
        let mut all = Vec::new();
        for standard in &SCHEDULE {
            let sql = "SELECT every_km, every_months FROM service_intervals WHERE vehicle_id = ?1 AND item = ?2";
            let own = self
                .db
                .query_row(sql, params![vehicle, standard.item], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                });
            let (every_km, every_months) =
                own.optional()?.unwrap_or((standard.km, standard.months));
            let sql = "SELECT ts, km FROM services WHERE vehicle_id = ?1 AND item = ?2 ORDER BY ts DESC, id DESC LIMIT 1";
            let last = self
                .db
                .query_row(sql, params![vehicle, standard.item], |row| {
                    Ok((row.get::<_, f64>(0)?, row.get::<_, Option<f64>>(1)?))
                });
            let last = last.optional()?;
            let last_km = last.and_then(|(_, km)| km);
            let last_ts = last.map(|(ts, _)| ts);
            let due_km = last_km.zip(every_km).map(|(last, every)| last + every);
            let due_ts = last_ts
                .zip(every_months)
                .map(|(last, every)| last + every * MONTH_S);
            let left_km = due_km.zip(odometer).map(|(due, km)| due - km);
            let left_s = due_ts.map(|due| due - now);
            let by_distance = left_km
                .zip(km_per_day)
                .map(|(left, rate)| now + left / rate * DAY_S);
            let expected_ts = [due_ts, by_distance].into_iter().flatten().reduce(f64::min);
            let under = |km: f64, s: f64| {
                left_km.is_some_and(|left| left < km) || left_s.is_some_and(|left| left < s)
            };
            let due = if under(0.0, 0.0) {
                Due::Overdue
            } else if under(SOON_KM, SOON_S) {
                Due::Soon
            } else if left_km.is_none() && left_s.is_none() {
                Due::Unknown
            } else {
                Due::Later
            };
            all.push(Service {
                item: standard.item.to_string(),
                every_km,
                every_months,
                standard_km: standard.km,
                standard_months: standard.months,
                last_ts,
                last_km,
                due_ts,
                due_km,
                expected_ts,
                due,
            });
        }
        all.sort_by_key(|s| s.due);
        Ok(all)
    }

    /// Notes that a service was done.
    pub fn add_service(
        &mut self,
        vehicle: i64,
        item: &str,
        ts: f64,
        km: Option<f64>,
    ) -> Result<()> {
        let sql = "INSERT INTO services (vehicle_id, item, ts, km) VALUES (?1, ?2, ?3, ?4)";
        self.db.execute(sql, params![vehicle, item, ts, km])?;
        Ok(())
    }

    /// Takes back the latest entry, for corrections.
    pub fn undo_service(&mut self, vehicle: i64, item: &str) -> Result<()> {
        let sql = "DELETE FROM services WHERE id = (SELECT id FROM services
                   WHERE vehicle_id = ?1 AND item = ?2 ORDER BY ts DESC, id DESC LIMIT 1)";
        self.db.execute(sql, params![vehicle, item])?;
        Ok(())
    }

    pub fn set_interval(
        &mut self,
        vehicle: i64,
        item: &str,
        km: Option<f64>,
        months: Option<f64>,
    ) -> Result<()> {
        let sql = "INSERT OR REPLACE INTO service_intervals (vehicle_id, item, every_km, every_months) VALUES (?1, ?2, ?3, ?4)";
        self.db.execute(sql, params![vehicle, item, km, months])?;
        Ok(())
    }
}
