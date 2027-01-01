//! Fill-ups at the pump. They give the real fuel use, and show how far off the app's estimate is.

use crate::store::Store;
use rusqlite::{Result, params};

/// The pump stops a little earlier or later each time. Over a short distance that error is too large.
const LONG_ENOUGH_KM: f64 = 100.0;
/// A comparison is only fair if most of the distance was recorded.
const RECORDED_SHARE: f64 = 0.7;
/// Outside these limits a forgotten fill-up or a typing mistake is more likely than a bad estimate.
const BELIEVABLE: std::ops::RangeInclusive<f64> = 0.7..=1.4;
const LATEST_TANKS: usize = 5;

#[derive(Debug, Clone, PartialEq)]
pub struct FillUp {
    pub id: i64,
    pub ts: f64,
    pub km: f64,
    pub litres: f64,
    pub is_full: bool,
    pub paid: Option<f64>,
}

/// From one full tank to the next.
#[derive(Debug, Clone, PartialEq)]
pub struct Tank {
    /// The one that ended it.
    pub fill_up: i64,
    pub from_ts: f64,
    pub to_ts: f64,
    pub km: f64,
    pub litres: f64,
}

impl Tank {
    pub fn per_100_km(&self) -> f64 {
        self.litres / self.km * 100.0
    }
}

impl Store {
    pub fn add_fill_up(
        &mut self,
        vehicle: i64,
        ts: f64,
        km: f64,
        litres: f64,
        is_full: bool,
        paid: Option<f64>,
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO fill_ups (vehicle_id, ts, km, litres, is_full, paid) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![vehicle, ts, km, litres, is_full, paid],
        )?;
        Ok(())
    }

    pub fn delete_fill_up(&mut self, fill_up: i64) -> Result<()> {
        let sql = "DELETE FROM fill_ups WHERE id = ?1";
        self.db.execute(sql, [fill_up])?;
        Ok(())
    }

    /// In the order of the odometer.
    pub fn fill_ups(&self, vehicle: i64) -> Result<Vec<FillUp>> {
        self.db
            .prepare(
                "SELECT id, ts, km, litres, is_full, paid FROM fill_ups WHERE vehicle_id = ?1 ORDER BY km, id",
            )?
            .query_map([vehicle], |row| {
                Ok(FillUp {
                    id: row.get(0)?,
                    ts: row.get(1)?,
                    km: row.get(2)?,
                    litres: row.get(3)?,
                    is_full: row.get(4)?,
                    paid: row.get(5)?,
                })
            })?
            .collect()
    }

    /// What the app's fuel estimate must be multiplied by to match the pump, or nothing as long as no
    /// tank allows a fair comparison.
    pub fn fuel_correction(&self, vehicle: i64) -> Result<Option<f64>> {
        let trips = self.trips_since(vehicle, f64::MIN)?;
        let factor = |tank: &Tank| {
            let inside = trips
                .iter()
                .filter(|t| t.start_ts > tank.from_ts && t.start_ts <= tank.to_ts);
            let (km, litres) = inside
                .filter_map(|t| t.distance_km.zip(t.fuel_used_l))
                .fold((0.0, 0.0), |sum, t| (sum.0 + t.0, sum.1 + t.1));
            let fair = tank.km >= LONG_ENOUGH_KM && km >= tank.km * RECORDED_SHARE && litres > 0.0;
            let factor = tank.per_100_km() / (litres / km * 100.0);
            (fair && BELIEVABLE.contains(&factor)).then_some(factor)
        };
        let tanks = tanks(&self.fill_ups(vehicle)?);
        let mut latest: Vec<f64> = tanks
            .iter()
            .rev()
            .filter_map(factor)
            .take(LATEST_TANKS)
            .collect();
        latest.sort_by(f64::total_cmp);
        Ok(latest.get(latest.len() / 2).copied())
    }
}

/// Everything filled after one full tank, up to and including the next, replaces what was burned.
pub fn tanks(fill_ups: &[FillUp]) -> Vec<Tank> {
    let mut tanks = Vec::new();
    let mut last: Option<&FillUp> = None;
    let mut litres = 0.0;
    for f in fill_ups {
        litres += f.litres;
        if f.is_full {
            if let Some(last) = last.filter(|last| f.km > last.km) {
                tanks.push(Tank {
                    fill_up: f.id,
                    from_ts: last.ts,
                    to_ts: f.ts,
                    km: f.km - last.km,
                    litres,
                });
            }
            last = Some(f);
            litres = 0.0;
        }
    }
    tanks
}
