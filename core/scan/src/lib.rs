//! A one-time check of a parked car, for cars without any recorded history.
//!
//! `collect` asks the car, `assess` judges the answers. Keeping them apart means that every rule can
//! be tested without a car.

pub mod assess;
pub mod baseline;
pub mod collect;
pub mod compare;
pub mod features;
pub mod insights;
pub mod overview;
pub mod trip;

pub use assess::{assess, measures};
pub use baseline::{Wear, wear};
pub use collect::{Evidence, Live, Progress, Readings, collect};
pub use compare::{Change, Comparison, compare};
pub use insights::{Insights, insights};
pub use overview::{Overview, battery, overview};
pub use trip::{Highlights, check_trip, highlights};

use logger::store::Store;
use logger::{Clock, LogError, identify};
use protocol::session::Session;
use std::sync::atomic::AtomicBool;
use transport::Transport;

/// Scans the car and saves the report. Returns its id, or `None` if it was stopped. A scan that was
/// stopped or lost its connection is not saved, because half a scan could look like a clean one.
pub fn scan_session<T: Transport, C: Clock>(
    mut car: Session<T>,
    store: &mut Store,
    clock: &C,
    stop: &AtomicBool,
    no_wait: &AtomicBool,
    mut on_progress: impl FnMut(Progress),
) -> Result<Option<i64>, LogError> {
    let (vehicle, supported) = identify(&mut car, store, clock)?;
    let started = clock.now();
    let Some(mut evidence) = collect(&mut car, &supported, clock, stop, no_wait, &mut on_progress)?
    else {
        return Ok(None);
    };
    // Last, because the adapter talks to single control units from here on.
    if store.is_volkswagen(vehicle)? {
        on_progress(Progress::Memory);
        evidence.memory = car.into_memory_faults()?;
    }
    store.save_health(
        vehicle,
        started,
        &evidence.stored,
        &evidence.pending,
        &evidence.status,
    )?;
    let (findings, measures) = (assess(&evidence), measures(&evidence));
    let scan = store.add_scan(vehicle, started, &findings, &measures)?;
    for (part, live) in [("idle", &evidence.idle), ("raised", &evidence.raised)] {
        if let Live::Done(readings) = live {
            store.add_scan_readings(scan, part, readings)?;
        }
    }
    Ok(Some(scan))
}
