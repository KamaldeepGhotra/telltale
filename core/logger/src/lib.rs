//! Records one drive, from connecting to switch-off, into a database.

pub mod baseline;
pub mod diary;
pub mod fuel;
pub mod maintenance;
pub mod rules;
pub mod store;
pub mod trip;

use protocol::decode::{self, Reading};
use protocol::session::{CodeKind, Error, Session};
use rules::{Rules, Schedule, Task};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use store::{NewTrip, Sample, Start, Store};
use transport::Transport;
use trip::{RUNNING_ABOVE_RPM, State, TripState};

const ENGINE_SPEED: u8 = 0x0C;
const COOLANT: u8 = 0x05;
const AMBIENT: u8 = 0x46;
const ODOMETER: u8 = 0xA6;

/// A crash loses at most this much.
const SAVE_EVERY_S: f64 = 5.0;
const PAUSED_POLL_S: f64 = 5.0;
/// Longest wait before noticing a request to stop.
const STOP_CHECK_S: f64 = 0.5;
/// Voltage readings between two engine speed readings while waiting for the start.
const VOLTAGE_BURST: usize = 5;
/// With fewer readings than this before the start, the resting voltage is not known.
const MIN_RESTING_READINGS: usize = 5;
/// Cranking always pulls the voltage down by more than this. A smaller drop means we missed it.
const MIN_DIP_V: f64 = 0.5;

/// Time comes from outside, so that months can be simulated in seconds.
pub trait Clock {
    /// Unix time in seconds.
    fn now(&self) -> f64;
    fn sleep(&self, seconds: f64);
}

/// Real time. It never jumps, even if the computer's clock is corrected during a drive.
pub struct SystemClock {
    unix_start: f64,
    start: Instant,
}

impl Default for SystemClock {
    fn default() -> Self {
        let unix = SystemTime::now().duration_since(UNIX_EPOCH);
        Self {
            unix_start: unix.unwrap_or_default().as_secs_f64(),
            start: Instant::now(),
        }
    }
}

impl Clock for SystemClock {
    fn now(&self) -> f64 {
        self.unix_start + self.start.elapsed().as_secs_f64()
    }
    fn sleep(&self, seconds: f64) {
        std::thread::sleep(Duration::from_secs_f64(seconds.max(0.0)));
    }
}

/// What happens during a drive, for showing it live.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    State(State),
    Reading(Reading),
    /// A trouble code that appeared during the drive.
    NewCode(String),
}

#[derive(Debug)]
pub enum LogError {
    Car(Error),
    Store(rusqlite::Error),
}

impl From<Error> for LogError {
    fn from(e: Error) -> Self {
        Self::Car(e)
    }
}

impl From<rusqlite::Error> for LogError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(e)
    }
}

/// Sets up the adapter, then finds the car in the database or adds it. Returns its id and PIDs.
pub fn identify<T: Transport, C: Clock>(
    car: &mut Session<T>,
    store: &mut Store,
    clock: &C,
) -> Result<(i64, BTreeSet<u8>), LogError> {
    let info = car.initialize()?;
    let vin = car.vin()?;
    let (id, pids) = match store.vehicle(&vin)? {
        Some(known) => known,
        None => {
            let pids = car.supported_pids()?;
            let id = store.add_vehicle(&vin, &info.protocol, &pids, clock.now())?;
            (id, pids)
        }
    };
    if pids.contains(&ODOMETER)
        && let Some(km) = answered(car.odometer())?
    {
        store.add_odometer(id, clock.now(), km)?;
    }
    Ok((id, pids))
}

/// Logs until the car is switched off or `stop` becomes true, then disconnects by dropping the session.
/// Returns the trip's id, or `None` if the engine never ran. If the connection breaks, the trip is
/// still finished with what was received.
pub fn log_session<T: Transport, C: Clock>(
    mut car: Session<T>,
    store: &mut Store,
    rules: &Rules,
    clock: &C,
    stop: &AtomicBool,
    on_event: impl FnMut(Event),
) -> Result<Option<i64>, LogError> {
    let (vehicle, supported) = identify(&mut car, store, clock)?;
    let mut drive = Drive {
        car,
        store,
        rules,
        clock,
        stop,
        on_event,
        vehicle,
        supported,
        state: TripState::new(clock.now()),
        coolant_c: None,
        ambient_c: None,
        resting: Vec::new(),
        lowest_v: None,
        trip: None,
        start_saved: false,
        unsaved: Vec::new(),
        saved_at: clock.now(),
        snapshots: BTreeSet::new(),
    };
    let result = drive.run();
    drive.finish()?;
    result.map(|()| drive.trip)
}

struct Drive<'a, T: Transport, C, F> {
    car: Session<T>,
    store: &'a mut Store,
    rules: &'a Rules,
    clock: &'a C,
    stop: &'a AtomicBool,
    on_event: F,
    vehicle: i64,
    supported: BTreeSet<u8>,
    state: TripState,
    coolant_c: Option<f64>,
    ambient_c: Option<f64>,
    /// Voltages read while the engine stood still.
    resting: Vec<f64>,
    lowest_v: Option<f64>,
    trip: Option<i64>,
    start_saved: bool,
    unsaved: Vec<Sample>,
    saved_at: f64,
    /// Reasons that already had their snapshot on this trip.
    snapshots: BTreeSet<String>,
}

/// A question the car did not answer is not a failure. A lost connection is.
pub fn answered<V>(answer: Result<V, Error>) -> Result<Option<V>, LogError> {
    match answer {
        Ok(value) => Ok(Some(value)),
        Err(Error::Reply(_) | Error::Unexpected { .. }) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

impl<T: Transport, C: Clock, F: FnMut(Event)> Drive<'_, T, C, F> {
    fn run(&mut self) -> Result<(), LogError> {
        self.check_health()?;
        self.coolant_c = self.first_value(COOLANT)?;
        self.ambient_c = self.first_value(AMBIENT)?;
        let mut schedule = Schedule::new(self.rules, &self.supported, self.clock.now());
        (self.on_event)(Event::State(State::Waiting));
        while !self.stop.load(Ordering::Relaxed) {
            match self.state.state() {
                State::Waiting | State::Starting => {
                    // Engine speed first: if the engine already runs, no voltage is a resting one.
                    self.poll(ENGINE_SPEED)?;
                    if matches!(self.state.state(), State::Waiting | State::Starting) {
                        for _ in 0..VOLTAGE_BURST {
                            self.read_voltage()?;
                        }
                    }
                }
                State::Running => match schedule.next_due(self.clock.now()) {
                    Ok(Task::Pid(pid)) => self.poll(pid)?,
                    Ok(Task::PendingCodes) => self.check_pending_codes()?,
                    Err(at) => self.wait_until(at),
                },
                State::Paused => {
                    self.wait_until(self.clock.now() + PAUSED_POLL_S);
                    self.poll(ENGINE_SPEED)?;
                }
                State::Closed => return Ok(()),
            }
            if self.clock.now() - self.saved_at >= SAVE_EVERY_S {
                self.save()?;
            }
        }
        Ok(())
    }

    /// Sleeps in short pieces, so that a request to stop is noticed quickly.
    fn wait_until(&self, time: f64) {
        while !self.stop.load(Ordering::Relaxed) {
            let left = time - self.clock.now();
            if left <= 0.0 {
                break;
            }
            self.clock.sleep(left.min(STOP_CHECK_S));
        }
    }

    fn check_health(&mut self) -> Result<(), LogError> {
        let stored = answered(self.car.trouble_codes(CodeKind::Stored))?;
        let pending = answered(self.car.trouble_codes(CodeKind::Pending))?;
        let status = answered(self.car.monitor_status())?;
        self.store
            .save_health(self.vehicle, self.clock.now(), &stored, &pending, &status)?;
        Ok(())
    }

    fn first_value(&mut self, pid: u8) -> Result<Option<f64>, LogError> {
        if !self.supported.contains(&pid) {
            return Ok(None);
        }
        let readings = answered(self.car.read(pid))?;
        Ok(readings.and_then(|r| r.first().map(|r| r.value)))
    }

    fn read_voltage(&mut self) -> Result<(), LogError> {
        if let Some(volts) = answered(self.car.adapter_voltage())? {
            if self.trip.is_none() {
                self.resting.push(volts);
            }
            self.lowest_v = Some(self.lowest_v.map_or(volts, |low| low.min(volts)));
        }
        Ok(())
    }

    /// Reads one PID, keeps the values and reacts to them.
    fn poll(&mut self, pid: u8) -> Result<(), LogError> {
        let readings = answered(self.car.read(pid))?;
        if pid == ENGINE_SPEED {
            self.observe(readings.as_ref().map(|r| r[0].value))?;
        }
        let readings = readings.unwrap_or_default();
        self.keep(&readings);
        let limits = &self.rules.snapshot;
        for r in &readings {
            if r.signal == "coolant temp" && r.value > limits.coolant_above_c {
                let reason = format!("coolant above {} °C", limits.coolant_above_c);
                self.take_snapshot(reason)?;
            }
            if r.signal == "long-term fuel trim" && r.value.abs() > limits.long_trim_beyond_pct {
                let reason = format!(
                    "long-term fuel trim beyond {} %",
                    limits.long_trim_beyond_pct
                );
                self.take_snapshot(reason)?;
            }
        }
        Ok(())
    }

    /// Follows the engine. The trip begins when the engine is first seen running.
    fn observe(&mut self, rpm: Option<f64>) -> Result<(), LogError> {
        let now = self.clock.now();
        let before = self.state.state();
        let after = self.state.observe(now, rpm);
        if self.trip.is_none() && rpm.is_some_and(|rpm| rpm > RUNNING_ABOVE_RPM) {
            let trip = NewTrip {
                start_ts: now,
                start_coolant_c: self.coolant_c,
                ambient_c: self.ambient_c,
            };
            self.trip = Some(self.store.begin_trip(self.vehicle, &trip)?);
        }
        if before != after {
            if after != State::Starting {
                self.save_start()?;
            }
            (self.on_event)(Event::State(after));
        }
        Ok(())
    }

    fn save_start(&mut self) -> Result<(), LogError> {
        let Some(trip) = self.trip.filter(|_| !self.start_saved) else {
            return Ok(());
        };
        self.resting.sort_by(f64::total_cmp);
        let known = self.resting.len() >= MIN_RESTING_READINGS;
        // The median ignores the few low readings taken while cranking.
        let resting_v = known.then(|| self.resting[self.resting.len() / 2]);
        let min_crank_v = self.lowest_v.filter(|_| known);
        let dip = resting_v.zip(min_crank_v).map(|(rest, low)| rest - low);
        let start = Start {
            resting_v,
            min_crank_v,
            dip_captured: dip.is_some_and(|dip| dip >= MIN_DIP_V),
        };
        self.store.add_start(trip, &start)?;
        self.start_saved = true;
        Ok(())
    }

    fn check_pending_codes(&mut self) -> Result<(), LogError> {
        let kind = CodeKind::Pending;
        if let Some(codes) = answered(self.car.trouble_codes(kind))? {
            let now = self.clock.now();
            for code in self.store.update_codes(self.vehicle, now, kind, &codes)? {
                self.take_snapshot(format!("new pending code {code}"))?;
                (self.on_event)(Event::NewCode(code));
            }
        }
        Ok(())
    }

    /// Records everything we can read, once per reason and trip.
    fn take_snapshot(&mut self, reason: String) -> Result<(), LogError> {
        let Some(trip) = self.trip else {
            return Ok(());
        };
        if self.snapshots.contains(&reason) {
            return Ok(());
        }
        self.store.add_snapshot(trip, self.clock.now(), &reason)?;
        self.snapshots.insert(reason);
        for pid in self.supported.clone() {
            if decode::is_known(pid)
                && let Some(readings) = answered(self.car.read(pid))?
            {
                self.keep(&readings);
            }
        }
        Ok(())
    }

    fn keep(&mut self, readings: &[Reading]) {
        for r in readings {
            (self.on_event)(Event::Reading(r.clone()));
        }
        if self.trip.is_none() {
            return;
        }
        let ts = self.clock.now();
        self.unsaved.extend(readings.iter().map(|r| Sample {
            ts,
            signal: r.signal,
            value: r.value,
        }));
    }

    fn save(&mut self) -> Result<(), LogError> {
        if let Some(trip) = self.trip {
            self.store.add_samples(trip, &self.unsaved)?;
            self.unsaved.clear();
        }
        self.saved_at = self.clock.now();
        Ok(())
    }

    fn finish(&mut self) -> Result<(), LogError> {
        self.save_start()?;
        self.save()?;
        if let Some(trip) = self.trip {
            self.store.finish_trip(trip)?;
        }
        Ok(())
    }
}
