//! Everything the iPhone app can call. There is no way to send a command of its own: the app only
//! carries bytes, and the logger decides what to ask, through the allowlist.

pub mod pump;

use logger::maintenance;
use logger::rules::Rules;
use logger::store::{self, Store};
use logger::trip::State;
use logger::{Event, LogError, SystemClock, log_session};
use protocol::session::{Error, Session};
use pump::Pump;
use scan::trip::{HOT_C, HOT_READINGS, horsepower};
use scan::{Progress, scan_session};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use transport::TransportError;

uniffi::setup_scaffolding!();

/// Finding the car's protocol can take several seconds.
const REPLY_LIMIT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Default, uniffi::Enum)]
pub enum DriveState {
    #[default]
    Connecting,
    WaitingForEngine,
    Running,
    Paused,
    /// The connection can be closed. Everything is saved.
    Ended,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum Warning {
    TooHot { coolant_c: f64 },
    NewCode { code: String },
}

/// The latest value of each signal. `None` means not received yet.
#[derive(Debug, Clone, Default, uniffi::Record)]
pub struct Live {
    pub state: DriveState,
    pub speed_kmh: Option<f64>,
    pub rpm: Option<f64>,
    pub coolant_c: Option<f64>,
    pub voltage: Option<f64>,
    pub long_trim_pct: Option<f64>,
    /// Pressure in the intake manifold above the air outside. Below zero while the engine sucks air in.
    pub boost_bar: Option<f64>,
    /// Includes what the engine needs to turn itself, so it is a little more than reaches the gearbox.
    #[uniffi(default)]
    pub torque_nm: Option<f64>,
    /// Worked out from torque and engine speed.
    #[uniffi(default)]
    pub power_hp: Option<f64>,
    #[uniffi(default)]
    pub load_pct: Option<f64>,
    #[uniffi(default)]
    pub throttle_pct: Option<f64>,
    #[uniffi(default)]
    pub fuel_pressure_bar: Option<f64>,
    #[uniffi(default)]
    pub fuel_level_pct: Option<f64>,
    /// Right now. Unknown at walking pace, where it would be a huge number that means nothing.
    #[uniffi(default)]
    pub litres_per_100_km: Option<f64>,
    #[uniffi(default)]
    pub intake_air_c: Option<f64>,
    #[uniffi(default)]
    pub outside_air_c: Option<f64>,
    /// What the driver should know at once, oldest first. Each appears once per drive.
    #[uniffi(default)]
    pub warnings: Vec<Warning>,
    /// Why the drive ended early, in words for the screen.
    pub problem: Option<String>,
}

const SLOWEST_FOR_FUEL_USE_KMH: f64 = 10.0;

impl Live {
    /// Takes the latest value of every signal.
    fn show(&mut self, latest: &HashMap<&str, f64>) {
        let get = |signal| latest.get(signal).copied();
        self.speed_kmh = get("vehicle speed");
        self.rpm = get("engine speed");
        self.coolant_c = get("coolant temp");
        self.voltage = get("control module voltage");
        self.long_trim_pct = get("long-term fuel trim");
        self.boost_bar = get("manifold pressure")
            .zip(get("barometric pressure"))
            .map(|(inside, outside)| (inside - outside) / 100.0);
        self.torque_nm = get("engine torque")
            .zip(get("reference torque"))
            .map(|(percent, full)| percent / 100.0 * full);
        self.power_hp = self
            .torque_nm
            .zip(self.rpm)
            .map(|(nm, rpm)| horsepower(nm, rpm));
        self.load_pct = get("engine load");
        self.throttle_pct = get("throttle position");
        self.fuel_pressure_bar = get("fuel rail pressure").map(|kpa| kpa / 100.0);
        self.fuel_level_pct = get("fuel level");
        let coasting = get("fuel rate") == Some(0.0);
        self.litres_per_100_km = get("exhaust flow")
            .zip(self.speed_kmh.filter(|v| *v >= SLOWEST_FOR_FUEL_USE_KMH))
            .map(|(flow, kmh)| store::litres_per_s(flow, coasting) * 3600.0 / kmh * 100.0);
        self.intake_air_c = get("intake air temp 1");
        self.outside_air_c = get("ambient air temp");
    }
}

/// Records one drive on its own thread.
#[derive(uniffi::Object)]
pub struct Recorder {
    pump: Pump,
    live: Arc<Mutex<Live>>,
    stop: Arc<AtomicBool>,
}

#[uniffi::export]
impl Recorder {
    /// Call this when the adapter is connected and ready for bytes.
    #[uniffi::constructor]
    pub fn start(database: String) -> Arc<Self> {
        let recorder = Arc::new(Self {
            pump: Pump::new(REPLY_LIMIT),
            live: Arc::default(),
            stop: Arc::default(),
        });
        let (pump, live) = (recorder.pump.clone(), Arc::clone(&recorder.live));
        let stop = Arc::clone(&recorder.stop);
        thread::spawn(move || {
            let result = record(&database, &pump, &live, &stop);
            pump.close();
            let mut live = live.lock().expect("no thread panics here");
            live.problem = result.err().map(|e| describe(&e));
            live.state = DriveState::Ended;
        });
        recorder
    }

    /// Waits for bytes to send to the adapter. Returns nothing once the drive is over.
    /// It blocks, so call it from a background thread.
    pub fn next_outgoing(&self) -> Option<Vec<u8>> {
        self.pump.next_outgoing()
    }

    /// Hands over bytes received from the adapter, in pieces of any size.
    pub fn feed(&self, bytes: Vec<u8>) {
        self.pump.feed(&bytes);
    }

    /// Tells the recorder that the connection is gone.
    pub fn disconnected(&self) {
        self.pump.close();
    }

    /// Ends the drive after the current question. Wait for `Ended` before disconnecting.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn live(&self) -> Live {
        self.live.lock().expect("no thread panics here").clone()
    }
}

fn record(
    database: &str,
    pump: &Pump,
    live: &Mutex<Live>,
    stop: &AtomicBool,
) -> Result<(), LogError> {
    let mut store = Store::open(Path::new(database))?;
    let mut latest = HashMap::new();
    let mut hot_readings = 0;
    let on_event = |event: Event| {
        let mut live = live.lock().expect("no thread panics here");
        match event {
            Event::State(state) => {
                live.state = match state {
                    State::Waiting => DriveState::WaitingForEngine,
                    State::Starting | State::Running => DriveState::Running,
                    State::Paused => DriveState::Paused,
                    // `Ended` is set only after everything is saved.
                    State::Closed => live.state,
                }
            }
            Event::NewCode(code) => live.warnings.push(Warning::NewCode { code }),
            Event::Reading(r) => {
                if r.signal == "coolant temp" {
                    hot_readings = if r.value > HOT_C { hot_readings + 1 } else { 0 };
                    let told = |w: &Warning| matches!(w, Warning::TooHot { .. });
                    if hot_readings >= HOT_READINGS && !live.warnings.iter().any(told) {
                        let coolant_c = r.value;
                        live.warnings.push(Warning::TooHot { coolant_c });
                    }
                }
                latest.insert(r.signal, r.value);
                live.show(&latest);
            }
        }
    };
    let car = Session::new(pump.transport());
    let clock = SystemClock::default();
    log_session(car, &mut store, &Rules::default(), &clock, stop, on_event)?;
    Ok(())
}

/// What a running scan is doing, for the screen.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum ScanStep {
    Connecting,
    Codes,
    SelfTests {
        done: u32,
        total: u32,
    },
    /// The engine is still cold. `Scanner.measure_now` skips the wait.
    WarmUp {
        coolant_c: f64,
        needed_c: f64,
    },
    /// The start-stop system may have switched the engine off. `Scanner.measure_now` skips the wait.
    EngineOff,
    Idle,
    /// Ask for 2500 rpm. `holding` is true once the engine speed is right.
    HoldRevs {
        rpm: f64,
        holding: bool,
    },
    /// The VW fault memory. The accelerator can be released.
    Memory,
    /// The connection can be closed.
    Ended,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ScanState {
    pub step: ScanStep,
    /// The saved report, once there is one.
    pub report: Option<i64>,
    /// Why there is no report, in words for the screen.
    pub problem: Option<String>,
}

/// Checks a parked car once, on its own thread. Used like `Recorder`.
#[derive(uniffi::Object)]
pub struct Scanner {
    pump: Pump,
    state: Arc<Mutex<ScanState>>,
    stop: Arc<AtomicBool>,
    no_wait: Arc<AtomicBool>,
}

#[uniffi::export]
impl Scanner {
    /// Call this when the adapter is connected and ready for bytes.
    #[uniffi::constructor]
    pub fn start(database: String) -> Arc<Self> {
        let state = ScanState {
            step: ScanStep::Connecting,
            report: None,
            problem: None,
        };
        let scanner = Arc::new(Self {
            pump: Pump::new(REPLY_LIMIT),
            state: Arc::new(Mutex::new(state)),
            stop: Arc::default(),
            no_wait: Arc::default(),
        });
        let (pump, state) = (scanner.pump.clone(), Arc::clone(&scanner.state));
        let (stop, no_wait) = (Arc::clone(&scanner.stop), Arc::clone(&scanner.no_wait));
        thread::spawn(move || {
            let result = scan(&database, &pump, &state, &stop, &no_wait);
            pump.close();
            let mut state = state.lock().expect("no thread panics here");
            match result {
                Ok(report) => state.report = report,
                Err(e) => state.problem = Some(describe(&e)),
            }
            state.step = ScanStep::Ended;
        });
        scanner
    }

    /// Waits for bytes to send to the adapter. Returns nothing once the scan is over.
    /// It blocks, so call it from a background thread.
    pub fn next_outgoing(&self) -> Option<Vec<u8>> {
        self.pump.next_outgoing()
    }

    pub fn feed(&self, bytes: Vec<u8>) {
        self.pump.feed(&bytes);
    }

    /// Tells the scanner that the connection is gone.
    pub fn disconnected(&self) {
        self.pump.close();
    }

    /// Does not wait for a warm, running engine.
    pub fn measure_now(&self) {
        self.no_wait.store(true, Ordering::Relaxed);
    }

    /// Ends the scan without a report.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn state(&self) -> ScanState {
        self.state.lock().expect("no thread panics here").clone()
    }
}

fn scan(
    database: &str,
    pump: &Pump,
    state: &Mutex<ScanState>,
    stop: &AtomicBool,
    no_wait: &AtomicBool,
) -> Result<Option<i64>, LogError> {
    // Opened like the history, so that this never touches trips.
    let mut store = Store::open_alongside(Path::new(database))?;
    let car = Session::new(pump.transport());
    scan_session(
        car,
        &mut store,
        &SystemClock::default(),
        stop,
        no_wait,
        |progress| {
            state.lock().expect("no thread panics here").step = match progress {
                Progress::Codes => ScanStep::Codes,
                Progress::SelfTests { done, total } => ScanStep::SelfTests {
                    done: done as u32,
                    total: total as u32,
                },
                Progress::WarmUp {
                    coolant_c,
                    needed_c,
                } => ScanStep::WarmUp {
                    coolant_c,
                    needed_c,
                },
                Progress::EngineOff => ScanStep::EngineOff,
                Progress::Idle => ScanStep::Idle,
                Progress::HoldRevs { rpm, holding } => ScanStep::HoldRevs { rpm, holding },
                Progress::Memory => ScanStep::Memory,
            };
        },
    )
}

fn describe(error: &LogError) -> String {
    match error {
        LogError::Car(Error::Transport(TransportError::Closed)) => {
            "The connection to the adapter was lost.".to_string()
        }
        LogError::Car(Error::Transport(TransportError::Timeout)) => {
            "The adapter stopped answering.".to_string()
        }
        LogError::Car(Error::Reply(_)) => "The car did not answer. Is the ignition on?".to_string(),
        LogError::Car(e) => format!("Unexpected answer from the adapter: {e:?}"),
        LogError::Store(e) => format!("Could not save the drive: {e}"),
    }
}

#[derive(Debug, uniffi::Error)]
pub enum HistoryError {
    Database { reason: String },
}

impl std::fmt::Display for HistoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let Self::Database { reason } = self;
        write!(f, "could not read the saved drives: {reason}")
    }
}

impl std::error::Error for HistoryError {}

impl From<rusqlite::Error> for HistoryError {
    fn from(e: rusqlite::Error) -> Self {
        let reason = e.to_string();
        Self::Database { reason }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Trip {
    pub id: i64,
    pub start_ts: f64,
    /// Missing while the trip is being recorded.
    pub end_ts: Option<f64>,
    pub distance_km: Option<f64>,
    /// An estimate from the exhaust flow.
    pub fuel_used_l: Option<f64>,
}

/// Each is missing if the car did not report it.
#[derive(Debug, Clone, uniffi::Record)]
pub struct Highlights {
    pub top_speed_kmh: Option<f64>,
    pub moving_s: f64,
    pub standing_s: f64,
    pub peak_boost_bar: Option<f64>,
    pub peak_torque_nm: Option<f64>,
    pub peak_power_hp: Option<f64>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Point {
    pub ts: f64,
    pub value: f64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Code {
    pub code: String,
    /// "stored" or "pending".
    pub kind: String,
    pub first_seen_ts: f64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Health {
    pub checked_ts: f64,
    pub mil_on: bool,
    /// Names of self-tests that have not finished.
    pub incomplete: String,
    pub codes: Vec<Code>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Scan {
    pub id: i64,
    pub ts: f64,
    /// Such as "2021 Volkswagen". Never the VIN.
    pub car: String,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum Level {
    Act,
    Watch,
    NotTested,
    Ok,
}

/// One line of a scan report. Empty texts mean that there is nothing to say.
#[derive(Debug, Clone, uniffi::Record)]
pub struct Finding {
    pub area: String,
    pub level: Level,
    pub title: String,
    pub evidence: String,
    pub causes: String,
    pub check_first: String,
    pub code: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum Due {
    Overdue,
    Soon,
    Later,
    /// Nobody knows when it was last done. That is fine and never warns.
    Unknown,
}

#[derive(Debug, Clone, uniffi::Record)]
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

#[derive(Debug, Clone, uniffi::Record)]
pub struct Maintenance {
    pub car: i64,
    /// From the car itself, at the last connection.
    pub odometer_km: Option<f64>,
    /// Most pressing first.
    pub services: Vec<Service>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Overview {
    /// `NotTested` as long as there is neither a scan nor a drive.
    pub level: Level,
    /// Only what needs attention, most serious first.
    pub findings: Vec<Finding>,
    pub scan_ts: Option<f64>,
    /// How many of the latest drives were looked at.
    pub drives: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum Change {
    New,
    Worse,
    Better,
    Gone,
    /// It was there before, and this scan could not look.
    NotChecked,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Changed {
    pub change: Change,
    pub finding: Finding,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Measured {
    pub name: String,
    pub unit: String,
    pub before: f64,
    pub now: f64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Comparison {
    pub since: f64,
    pub changes: Vec<Changed>,
    pub measures: Vec<Measured>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct EngineStart {
    pub ts: f64,
    pub dip_v: f64,
    pub coolant_c: Option<f64>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Battery {
    pub starts: Vec<EngineStart>,
    /// How many starts a verdict needs.
    pub needed: u32,
    pub verdict: Option<Finding>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Note {
    pub id: i64,
    pub ts: f64,
    pub text: String,
    /// The drive it was written on or soon after.
    pub trip: Option<i64>,
}

/// Finishes trips that were cut off, for example when iOS ended the app. Call this when the app
/// starts, before recording. Otherwise such a trip would keep saying that it is being recorded.
#[uniffi::export]
pub fn finish_interrupted_trips(database: String) -> Result<(), HistoryError> {
    Store::open(Path::new(&database))?;
    Ok(())
}

/// How many drives a backup holds. Fails if the file is not a backup.
#[uniffi::export]
pub fn drives_in_backup(backup: String) -> Result<i64, HistoryError> {
    Ok(store::drives_in(Path::new(&backup))?)
}

/// Replaces everything with a backup. Do not call this during a drive.
#[uniffi::export]
pub fn restore_backup(database: String, backup: String) -> Result<(), HistoryError> {
    Ok(store::restore(Path::new(&database), Path::new(&backup))?)
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum DriveKind {
    /// It ended before the engine was warm.
    Cold,
    Town,
    Highway,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct DriveSummary {
    pub ts: f64,
    pub kind: DriveKind,
    pub km: f64,
    pub litres: Option<f64>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Insights {
    /// Of the last 30 days, oldest first.
    pub drives: Vec<DriveSummary>,
    /// Whether fill-ups at the pump already corrected the fuel estimate.
    pub corrected: bool,
    /// For one litre, at the latest fill-up with a price.
    pub price: Option<f64>,
    pub findings: Vec<Finding>,
}

/// Everything between these two is normal for the car.
#[derive(Debug, Clone, uniffi::Record)]
pub struct NormalBand {
    pub low: f64,
    pub high: f64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct WearSignal {
    pub name: String,
    pub unit: String,
    pub finding: Finding,
    /// One value per drive, oldest first.
    pub points: Vec<Point>,
    pub normal: Option<NormalBand>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Wear {
    pub signals: Vec<WearSignal>,
    /// When the owner last let the app learn again.
    pub since: Option<f64>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FillUp {
    pub id: i64,
    pub ts: f64,
    pub km: f64,
    pub litres: f64,
    pub is_full: bool,
    pub paid: Option<f64>,
    /// Real fuel use since the last full tank.
    pub per_100_km: Option<f64>,
}

/// Reads saved drives. Safe to use while a drive is being recorded.
#[derive(uniffi::Object)]
pub struct History(Mutex<Store>);

#[uniffi::export]
impl History {
    #[uniffi::constructor]
    pub fn open(database: String) -> Result<Arc<Self>, HistoryError> {
        let store = Store::open_alongside(Path::new(&database))?;
        Ok(Arc::new(Self(Mutex::new(store))))
    }

    /// Newest first.
    pub fn trips(&self) -> Result<Vec<Trip>, HistoryError> {
        let store = self.store();
        let correction = match last_car(&store)? {
            Some(car) => store.fuel_correction(car)?.unwrap_or(1.0),
            None => 1.0,
        };
        let trips = store.trips()?.into_iter().rev();
        Ok(trips
            .map(|t| Trip {
                id: t.id,
                start_ts: t.start_ts,
                end_ts: t.end_ts,
                distance_km: t.distance_km,
                fuel_used_l: t.fuel_used_l.map(|l| l * correction),
            })
            .collect())
    }

    pub fn samples(&self, trip: i64, signal: String) -> Result<Vec<Point>, HistoryError> {
        let points = self.store().samples(trip, &signal)?.into_iter();
        Ok(points.map(|(ts, value)| Point { ts, value }).collect())
    }

    /// The whole trip as a table for a spreadsheet. It does not contain the VIN.
    pub fn export_csv(&self, trip: i64) -> Result<String, HistoryError> {
        let mut csv = "seconds,signal,value\n".to_string();
        for (seconds, signal, value) in self.store().all_samples(trip)? {
            // Rounding removes digits that are finer than any measurement, such as 0.1 + 0.2.
            let value = (value * 1000.0).round() / 1000.0;
            let quote = if signal.contains(',') { "\"" } else { "" };
            csv += &format!("{seconds:.3},{quote}{signal}{quote},{value}\n");
        }
        Ok(csv)
    }

    pub fn highlights(&self, trip: i64) -> Result<Highlights, HistoryError> {
        let h = scan::highlights(&self.store(), trip)?;
        Ok(Highlights {
            top_speed_kmh: h.top_speed_kmh,
            moving_s: h.moving_s,
            standing_s: h.standing_s,
            peak_boost_bar: h.peak_boost_bar,
            peak_torque_nm: h.peak_torque_nm,
            peak_power_hp: h.peak_power_hp,
        })
    }

    /// Copies everything, including the VIN, to a file that does not exist yet.
    pub fn back_up(&self, path: String) -> Result<(), HistoryError> {
        Ok(self.store().copy_to(Path::new(&path))?)
    }

    /// Returns false if the trip is still being recorded.
    pub fn delete_trip(&self, trip: i64) -> Result<bool, HistoryError> {
        Ok(self.store().delete_trip(trip)?)
    }

    /// Newest first.
    pub fn scans(&self) -> Result<Vec<Scan>, HistoryError> {
        let scans = self.store().scans()?.into_iter();
        Ok(scans
            .map(|s| Scan {
                id: s.id,
                ts: s.ts,
                car: s.car,
            })
            .collect())
    }

    /// The report of one scan, most serious first.
    pub fn findings(&self, scan: i64) -> Result<Vec<Finding>, HistoryError> {
        Ok(translate(self.store().findings(scan)?))
    }

    /// What stands out on one finished drive, most serious first.
    pub fn check_trip(&self, trip: i64) -> Result<Vec<Finding>, HistoryError> {
        Ok(translate(scan::check_trip(&self.store(), trip)?))
    }

    /// Services of the car that was connected last, or nothing if there is no car yet.
    pub fn maintenance(&self, now: f64) -> Result<Option<Maintenance>, HistoryError> {
        let store = self.store();
        let Some(car) = last_car(&store)? else {
            return Ok(None);
        };
        let services = store.maintenance(car, now)?.into_iter();
        Ok(Some(Maintenance {
            car,
            odometer_km: store.odometer(car)?.map(|(_, km)| km),
            services: services
                .map(|s| Service {
                    item: s.item,
                    every_km: s.every_km,
                    every_months: s.every_months,
                    standard_km: s.standard_km,
                    standard_months: s.standard_months,
                    last_ts: s.last_ts,
                    last_km: s.last_km,
                    due_ts: s.due_ts,
                    due_km: s.due_km,
                    expected_ts: s.expected_ts,
                    due: match s.due {
                        maintenance::Due::Overdue => Due::Overdue,
                        maintenance::Due::Soon => Due::Soon,
                        maintenance::Due::Unknown => Due::Unknown,
                        maintenance::Due::Later => Due::Later,
                    },
                })
                .collect(),
        }))
    }

    /// One answer from everything known about the car that was connected last.
    pub fn overview(&self, now: f64) -> Result<Option<Overview>, HistoryError> {
        let mut store = self.store();
        let Some(car) = last_car(&store)? else {
            return Ok(None);
        };
        let o = scan::overview(&mut store, car, now)?;
        Ok(Some(Overview {
            level: level(o.level),
            findings: translate(o.findings),
            scan_ts: o.scan_ts,
            drives: o.drives as u32,
        }))
    }

    /// What changed since the scan before this one, or nothing if it was the first.
    pub fn compare_scan(&self, scan: i64) -> Result<Option<Comparison>, HistoryError> {
        let Some(c) = scan::compare(&self.store(), scan)? else {
            return Ok(None);
        };
        let changes = c.changes.into_iter().map(|(change, finding)| Changed {
            change: match change {
                scan::Change::New => Change::New,
                scan::Change::Worse => Change::Worse,
                scan::Change::Better => Change::Better,
                scan::Change::Gone => Change::Gone,
                scan::Change::NotChecked => Change::NotChecked,
            },
            finding: translate_one(finding),
        });
        let measures = c.measures.into_iter().map(|(now, before)| Measured {
            name: now.name,
            unit: now.unit,
            before,
            now: now.value,
        });
        Ok(Some(Comparison {
            since: c.since,
            changes: changes.collect(),
            measures: measures.collect(),
        }))
    }

    /// How far the voltage fell at each engine start, oldest first.
    pub fn battery(&self) -> Result<Battery, HistoryError> {
        let store = self.store();
        let starts = match last_car(&store)? {
            Some(car) => store.crankings(car)?,
            None => Vec::new(),
        };
        let verdict = scan::battery(&starts).map(translate_one);
        let starts = starts.into_iter().map(|s| EngineStart {
            ts: s.ts,
            dip_v: s.dip_v,
            coolant_c: s.coolant_c,
        });
        Ok(Battery {
            starts: starts.collect(),
            needed: scan::overview::ENOUGH_STARTS as u32,
            verdict,
        })
    }

    /// Driving habits and fuel use of the last 30 days.
    pub fn insights(&self, now: f64) -> Result<Option<Insights>, HistoryError> {
        let store = self.store();
        let Some(car) = last_car(&store)? else {
            return Ok(None);
        };
        let found = scan::insights(&store, car, now)?;
        let drives = found.drives.into_iter().map(|d| DriveSummary {
            ts: d.ts,
            kind: match d.kind {
                scan::insights::Kind::Cold => DriveKind::Cold,
                scan::insights::Kind::Town => DriveKind::Town,
                scan::insights::Kind::Highway => DriveKind::Highway,
            },
            km: d.km,
            litres: d.litres,
        });
        Ok(Some(Insights {
            drives: drives.collect(),
            corrected: found.correction.is_some(),
            price: found.price,
            findings: translate(found.findings),
        }))
    }

    /// What is normal for the car that was connected last, and what has moved away from it.
    pub fn wear(&self) -> Result<Option<Wear>, HistoryError> {
        let mut store = self.store();
        let Some(car) = last_car(&store)? else {
            return Ok(None);
        };
        let found = scan::wear(&mut store, car)?;
        let signals = found.signals.into_iter().map(|s| WearSignal {
            name: s.name.to_string(),
            unit: s.unit.to_string(),
            finding: translate_one(s.finding),
            points: s
                .points
                .into_iter()
                .map(|(ts, value)| Point { ts, value })
                .collect(),
            normal: s.normal.map(|(low, high)| NormalBand { low, high }),
        });
        Ok(Some(Wear {
            signals: signals.collect(),
            since: Some(found.since).filter(|since| *since > 0.0),
        }))
    }

    /// Learns from new drives only, such as after a repair. Returns false if no car was ever connected.
    pub fn learn_again(&self, now: f64) -> Result<bool, HistoryError> {
        let mut store = self.store();
        let Some(car) = last_car(&store)? else {
            return Ok(false);
        };
        store.learn_again(car, now)?;
        Ok(true)
    }

    /// Newest first.
    pub fn fill_ups(&self) -> Result<Vec<FillUp>, HistoryError> {
        let store = self.store();
        let Some(car) = last_car(&store)? else {
            return Ok(Vec::new());
        };
        let fill_ups = store.fill_ups(car)?;
        let tanks = logger::fuel::tanks(&fill_ups);
        let per_100_km = |id| {
            let tank = tanks.iter().find(|t| t.fill_up == id)?;
            Some(tank.per_100_km())
        };
        let fill_ups = fill_ups.into_iter().rev().map(|f| FillUp {
            id: f.id,
            ts: f.ts,
            km: f.km,
            litres: f.litres,
            is_full: f.is_full,
            paid: f.paid,
            per_100_km: per_100_km(f.id),
        });
        Ok(fill_ups.collect())
    }

    /// Returns false if no car was ever connected.
    pub fn add_fill_up(
        &self,
        ts: f64,
        km: f64,
        litres: f64,
        is_full: bool,
        paid: Option<f64>,
    ) -> Result<bool, HistoryError> {
        let mut store = self.store();
        let Some(car) = last_car(&store)? else {
            return Ok(false);
        };
        store.add_fill_up(car, ts, km, litres, is_full, paid)?;
        Ok(true)
    }

    pub fn delete_fill_up(&self, fill_up: i64) -> Result<(), HistoryError> {
        Ok(self.store().delete_fill_up(fill_up)?)
    }

    /// Newest first.
    pub fn notes(&self) -> Result<Vec<Note>, HistoryError> {
        let store = self.store();
        let Some(car) = last_car(&store)? else {
            return Ok(Vec::new());
        };
        let notes = store.notes(car)?.into_iter();
        Ok(notes
            .map(|n| Note {
                id: n.id,
                ts: n.ts,
                text: n.text,
                trip: n.trip,
            })
            .collect())
    }

    /// Returns false if no car was ever connected.
    pub fn add_note(&self, ts: f64, text: String) -> Result<bool, HistoryError> {
        let mut store = self.store();
        let Some(car) = last_car(&store)? else {
            return Ok(false);
        };
        store.add_note(car, ts, &text)?;
        Ok(true)
    }

    pub fn delete_note(&self, note: i64) -> Result<(), HistoryError> {
        Ok(self.store().delete_note(note)?)
    }

    /// Notes that a service was done. The distance can be left out if nobody remembers it.
    pub fn add_service(
        &self,
        car: i64,
        item: String,
        ts: f64,
        km: Option<f64>,
    ) -> Result<(), HistoryError> {
        Ok(self.store().add_service(car, &item, ts, km)?)
    }

    /// Takes back the latest entry.
    pub fn undo_service(&self, car: i64, item: String) -> Result<(), HistoryError> {
        Ok(self.store().undo_service(car, &item)?)
    }

    pub fn set_interval(
        &self,
        car: i64,
        item: String,
        km: Option<f64>,
        months: Option<f64>,
    ) -> Result<(), HistoryError> {
        Ok(self.store().set_interval(car, &item, km, months)?)
    }

    /// The last health check, or nothing if no car was ever connected.
    pub fn health(&self) -> Result<Option<Health>, HistoryError> {
        let store = self.store();
        let Some((vehicle, checked_ts, mil_on, incomplete)) = store.last_monitor_status()? else {
            return Ok(None);
        };
        let codes = store.open_codes(vehicle)?.into_iter();
        Ok(Some(Health {
            checked_ts,
            mil_on,
            incomplete,
            codes: codes
                .map(|(code, kind, first_seen_ts)| Code {
                    code,
                    kind,
                    first_seen_ts,
                })
                .collect(),
        }))
    }
}

fn last_car(store: &Store) -> rusqlite::Result<Option<i64>> {
    Ok(store.last_monitor_status()?.map(|(car, ..)| car))
}

fn level(level: store::Level) -> Level {
    match level {
        store::Level::Act => Level::Act,
        store::Level::Watch => Level::Watch,
        store::Level::NotTested => Level::NotTested,
        store::Level::Ok => Level::Ok,
    }
}

fn translate(findings: Vec<store::Finding>) -> Vec<Finding> {
    findings.into_iter().map(translate_one).collect()
}

fn translate_one(f: store::Finding) -> Finding {
    Finding {
        area: f.area,
        level: level(f.level),
        title: f.title,
        evidence: f.evidence,
        causes: f.causes,
        check_first: f.check_first,
        code: f.code,
    }
}

impl History {
    fn store(&self) -> std::sync::MutexGuard<'_, Store> {
        self.0.lock().expect("no thread panics here")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live(latest: &[(&str, f64)]) -> Live {
        let mut live = Live::default();
        live.show(&latest.iter().copied().collect());
        live
    }

    #[test]
    fn torque_and_power_fit_the_data_sheet() {
        // The 1.4 TSI gives 250 Nm, and 147 hp at 5000 rpm.
        let signals = [
            ("engine torque", 83.74),
            ("reference torque", 250.0),
            ("engine speed", 5000.0),
        ];
        let full = live(&signals);
        assert!((full.torque_nm.unwrap() - 209.35).abs() < 0.01);
        assert!((full.power_hp.unwrap() - 147.0).abs() < 0.1);
        assert_eq!(live(&signals[..1]).torque_nm, None);
    }

    #[test]
    fn fuel_use_is_known_only_while_moving_and_zero_while_coasting() {
        // 1.5 g/s of fuel is 7.25 litres per hour.
        let at = |kmh, own| {
            let signals = [
                ("exhaust flow", 1.5 * 15.7 * 3.6),
                ("fuel rate", own),
                ("vehicle speed", kmh),
            ];
            live(&signals).litres_per_100_km
        };
        assert!((at(100.0, 4.0).unwrap() - 7.25).abs() < 0.01);
        assert_eq!(at(100.0, 0.0), Some(0.0));
        assert_eq!(at(3.0, 4.0), None);
    }
}
