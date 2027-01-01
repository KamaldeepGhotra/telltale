//! Asks the car everything a scan needs. Nothing is judged here.

use crate::assess::{WARM_C, is_settled};
use logger::trip::RUNNING_ABOVE_RPM;
use logger::{Clock, LogError, answered};
use protocol::decode::{MonitorStatus, SelfTestResult};
use protocol::session::{CodeKind, Error, FreezeFrame, ModuleMemory, Session};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicBool, Ordering};
use transport::Transport;

const RUN_TIME: u8 = 0x1F;
const DISTANCE_SINCE_CLEARED: u8 = 0x31;
const ENGINE_SPEED: u8 = 0x0C;
const VEHICLE_SPEED: u8 = 0x0D;
const COOLANT: u8 = 0x05;
/// Engine and vehicle speed, fuel trims of both banks, voltage, coolant and fuel rail pressure.
const LIVE: [u8; 9] = [
    ENGINE_SPEED,
    VEHICLE_SPEED,
    0x06,
    0x07,
    0x08,
    0x09,
    0x42,
    0x05,
    0x6D,
];

const IDLE_S: f64 = 20.0;
const IDLE_TRIES: usize = 3;
/// How long to wait for a warm, running engine.
const READY_WAIT_S: f64 = 900.0;
const ENGINE_OFF: &str = "the engine was not running";
const SETTLE_S: f64 = 5.0;
const SETTLE_TRIES: usize = 6;
const RAISED_S: f64 = 15.0;
/// How long to wait for someone to press the accelerator.
const RAISED_WAIT_S: f64 = 60.0;
/// The screen asks for 2500 rpm. Nobody holds it exactly.
const RAISED_RPM: RangeInclusive<f64> = 2000.0..=3000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    Codes,
    SelfTests {
        done: usize,
        total: usize,
    },
    /// Waiting for a warm engine, because a cold one cannot be judged.
    WarmUp {
        coolant_c: f64,
        needed_c: f64,
    },
    /// Waiting for the engine. The start-stop system may have switched it off.
    EngineOff,
    Idle,
    /// The driver should hold 2500 rpm. `holding` is true once the engine speed is right.
    HoldRevs {
        rpm: f64,
        holding: bool,
    },
    /// The brand's own fault memory.
    Memory,
}

/// All values read of each signal, by name.
pub type Readings = BTreeMap<&'static str, Vec<f64>>;

#[derive(Debug, Clone, PartialEq)]
pub enum Live {
    Done(Readings),
    /// The reason, for the report.
    Skipped(&'static str),
}

/// `None` means that the car did not answer the question.
#[derive(Debug, Clone, PartialEq)]
pub struct Evidence {
    pub stored: Option<Vec<String>>,
    pub pending: Option<Vec<String>>,
    pub permanent: Option<Vec<String>>,
    pub status: Option<MonitorStatus>,
    pub freeze_frame: Option<FreezeFrame>,
    pub distance_since_cleared_km: Option<f64>,
    pub run_time_s: Option<f64>,
    /// Each result with the number of the monitor it belongs to. `None`: not offered by this car.
    pub self_tests: Option<Vec<(u8, SelfTestResult)>>,
    pub unread_self_tests: usize,
    pub idle: Live,
    pub raised: Live,
    /// The brand's own fault memory. Empty for brands we do not know.
    pub memory: Vec<ModuleMemory>,
}

/// Returns `None` if `stop` became true. `no_wait` measures the engine as it is, even if it is cold.
pub fn collect<T: Transport, C: Clock>(
    car: &mut Session<T>,
    supported: &BTreeSet<u8>,
    clock: &C,
    stop: &AtomicBool,
    no_wait: &AtomicBool,
    mut on_progress: impl FnMut(Progress),
) -> Result<Option<Evidence>, LogError> {
    let stopped = || stop.load(Ordering::Relaxed);
    on_progress(Progress::Codes);
    let stored = answered(car.trouble_codes(CodeKind::Stored))?;
    let pending = answered(car.trouble_codes(CodeKind::Pending))?;
    let permanent = answered(car.trouble_codes(CodeKind::Permanent))?;
    let status = answered(car.monitor_status())?;
    let freeze_frame = answered(car.freeze_frame())?.flatten();
    let distance_since_cleared_km = value(car, supported, DISTANCE_SINCE_CLEARED)?;
    let run_time_s = value(car, supported, RUN_TIME)?;

    let monitors = answered(car.supported_self_tests())?;
    let total = monitors.as_ref().map_or(0, BTreeSet::len);
    let mut unread_self_tests = 0;
    let mut results = Vec::new();
    for (done, monitor) in monitors.iter().flatten().enumerate() {
        if stopped() {
            return Ok(None);
        }
        on_progress(Progress::SelfTests { done, total });
        match answered(car.self_test(*monitor))? {
            Some(found) => results.extend(found.into_iter().map(|r| (*monitor, r))),
            None => unread_self_tests += 1,
        }
    }

    let mut tries = 0;
    let idle = loop {
        wait_until_ready(car, supported, clock, stop, no_wait, &mut on_progress)?;
        on_progress(Progress::Idle);
        let idle = settled_idle(car, supported, clock, stop)?;
        tries += 1;
        // The start-stop system can switch the engine off in the middle. Half a measurement with the
        // restart in it looks like a rough idle, so it is thrown away and taken again.
        let again = tries < IDLE_TRIES && !stopped() && !no_wait.load(Ordering::Relaxed);
        if !(again && matches!(idle, Live::Skipped(ENGINE_OFF))) {
            break idle;
        }
    };
    let raised = match &idle {
        Live::Skipped(why) => Live::Skipped(why),
        Live::Done(_) => hold_revs(car, supported, clock, stop, &mut on_progress)?,
    };
    if stopped() {
        return Ok(None);
    }
    Ok(Some(Evidence {
        stored,
        pending,
        permanent,
        status,
        freeze_frame,
        distance_since_cleared_km,
        run_time_s,
        self_tests: (total > 0).then_some(results),
        unread_self_tests,
        idle,
        raised,
        memory: Vec::new(),
    }))
}

fn value<T: Transport>(
    car: &mut Session<T>,
    supported: &BTreeSet<u8>,
    pid: u8,
) -> Result<Option<f64>, LogError> {
    if !supported.contains(&pid) {
        return Ok(None);
    }
    Ok(answered(car.read(pid))?.and_then(|r| r.first().map(|r| r.value)))
}

/// Returns when the engine runs and is warm, when `no_wait` is set, or when the wait is too long.
fn wait_until_ready<T: Transport, C: Clock>(
    car: &mut Session<T>,
    supported: &BTreeSet<u8>,
    clock: &C,
    stop: &AtomicBool,
    no_wait: &AtomicBool,
    on_progress: &mut impl FnMut(Progress),
) -> Result<(), LogError> {
    let give_up = clock.now() + READY_WAIT_S;
    let ended = || stop.load(Ordering::Relaxed) || no_wait.load(Ordering::Relaxed);
    while clock.now() < give_up && !ended() {
        // A moving car is not measured at all, so there is nothing to wait for.
        if value(car, supported, VEHICLE_SPEED)?.is_some_and(|v| v > 0.0) {
            break;
        }
        let rpm = value(car, supported, ENGINE_SPEED)?;
        if rpm.is_some_and(|rpm| rpm <= RUNNING_ABOVE_RPM) {
            on_progress(Progress::EngineOff);
        } else if let Some(coolant_c) = value(car, supported, COOLANT)?.filter(|c| *c < WARM_C) {
            on_progress(Progress::WarmUp {
                coolant_c,
                needed_c: WARM_C,
            });
        } else {
            break;
        }
        clock.sleep(0.5);
    }
    Ok(())
}

fn settled_idle<T: Transport, C: Clock>(
    car: &mut Session<T>,
    supported: &BTreeSet<u8>,
    clock: &C,
    stop: &AtomicBool,
) -> Result<Live, LogError> {
    // Just after a start, or after a tap on the accelerator, the engine speed is still moving. An
    // engine that never settles is measured anyway, because that is a finding.
    for _ in 0..SETTLE_TRIES {
        match live(car, supported, clock, stop, SETTLE_S, |_| {})? {
            Live::Done(r) if !is_settled(&r) => {}
            _ => break,
        }
    }
    live(car, supported, clock, stop, IDLE_S, |_| {})
}

/// Waits until the engine speed is right, then measures.
fn hold_revs<T: Transport, C: Clock>(
    car: &mut Session<T>,
    supported: &BTreeSet<u8>,
    clock: &C,
    stop: &AtomicBool,
    on_progress: &mut impl FnMut(Progress),
) -> Result<Live, LogError> {
    let give_up = clock.now() + RAISED_WAIT_S;
    while clock.now() < give_up && !stop.load(Ordering::Relaxed) {
        let rpm = value(car, supported, ENGINE_SPEED)?.unwrap_or(0.0);
        let holding = RAISED_RPM.contains(&rpm);
        on_progress(Progress::HoldRevs { rpm, holding });
        if holding {
            let measured = live(car, supported, clock, stop, RAISED_S, |rpm| {
                let holding = RAISED_RPM.contains(&rpm);
                on_progress(Progress::HoldRevs { rpm, holding });
            })?;
            match measured {
                Live::Done(r) if !r["engine speed"].iter().all(|v| RAISED_RPM.contains(v)) => {}
                other => return Ok(other),
            }
        }
        clock.sleep(0.2);
    }
    Ok(Live::Skipped("2500 rpm was not held long enough"))
}

/// Reads the live signals over and over. Only a parked car with a running engine is measured.
fn live<T: Transport, C: Clock>(
    car: &mut Session<T>,
    supported: &BTreeSet<u8>,
    clock: &C,
    stop: &AtomicBool,
    seconds: f64,
    mut on_rpm: impl FnMut(f64),
) -> Result<Live, LogError> {
    let mut all = Readings::new();
    let end = clock.now() + seconds;
    while clock.now() < end && !stop.load(Ordering::Relaxed) {
        for pid in LIVE.into_iter().filter(|p| supported.contains(p)) {
            let readings = match car.read(pid) {
                Err(Error::Reply(_) | Error::Unexpected { .. }) => continue,
                other => other?,
            };
            for r in readings {
                match pid {
                    ENGINE_SPEED if r.value <= RUNNING_ABOVE_RPM => {
                        return Ok(Live::Skipped(ENGINE_OFF));
                    }
                    ENGINE_SPEED => on_rpm(r.value),
                    VEHICLE_SPEED if r.value > 0.0 => {
                        return Ok(Live::Skipped("the car was moving"));
                    }
                    _ => {}
                }
                all.entry(r.signal).or_default().push(r.value);
            }
        }
        // Keeps this loop from spinning if the car answers nothing.
        clock.sleep(0.05);
    }
    if !all.contains_key("engine speed") {
        return Ok(Live::Skipped("the car did not report its engine speed"));
    }
    Ok(Live::Done(all))
}
