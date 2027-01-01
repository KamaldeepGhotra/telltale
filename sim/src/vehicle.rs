//! A simple car that changes over time. It aims to be plausible, not physically exact: idle values
//! match what the real Jetta showed on 2026-12-29, the rest are rough rules.

use serde::Deserialize;

const KEY_ON_S: f64 = 5.0;
const CRANK_S: f64 = 1.0;
const STEP_S: f64 = 0.1;
const THERMOSTAT_C: f64 = 90.0;
const TANK_L: f64 = 50.0;
const FUEL_G_PER_L: f64 = 745.0;
const IDLE_LOAD_PCT: f64 = 21.0;
const WEATHER_C: f64 = 3.0;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub vin: String,
    pub ambient_c: f64,
    pub start_coolant_c: f64,
    pub fuel_level_pct: f64,
    pub resting_v: f64,
    pub crank_dip_v: f64,
    /// How far the adapter's voltage reading is from the car's real voltage.
    pub adapter_offset_v: f64,
    pub phases: Vec<Phase>,
    #[serde(default)]
    pub faults: Faults,
    pub change: Option<Change>,
}

/// What slowly becomes different over many days. Each value is what it reaches on the last day.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub from_day: u32,
    /// The same as `from_day` if it happens at once.
    pub until_day: u32,
    pub ambient_c: Option<f64>,
    #[serde(default)]
    pub idle_trim_pct: f64,
    #[serde(default)]
    pub raised_trim_pct: f64,
    #[serde(default)]
    pub idle_hunt_rpm: f64,
    #[serde(default)]
    pub warm_up_loss_pct: f64,
}

/// What is wrong with the car. Nothing, unless the scenario says so.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Faults {
    pub stored: Vec<String>,
    pub pending: Vec<String>,
    pub permanent: Vec<String>,
    /// Misfires per cylinder on the last drive.
    pub misfires: [u8; 4],
    /// Long-term fuel trim at idle and above 1500 rpm.
    pub idle_trim_pct: f64,
    pub raised_trim_pct: f64,
    pub vapour_leak: bool,
    /// The engine's own fault memory: code, a colon and the status byte, such as "P0300:28".
    pub engine_memory: Vec<String>,
    pub abs_memory: Vec<String>,
    /// How much less fuel pressure and boost arrive than the engine asks for.
    pub fuel_pressure_loss_pct: f64,
    pub boost_loss_pct: f64,
    /// Voltage with the engine running. 14.5 if not given.
    pub charging_v: Option<f64>,
    /// How far the engine speed swings up and down at idle, on top of the usual 5 rpm.
    pub idle_hunt_rpm: f64,
    /// Share of the engine's heat that an open thermostat lets escape.
    pub warm_up_loss_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phase {
    pub duration_s: f64,
    pub speed_kmh: f64,
    /// Engine speed held with the accelerator. Only for a parked car.
    pub rpm: Option<f64>,
}

impl Scenario {
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// The car and the weather on one day. Without a `change`, every day is the same.
    pub fn on_day(&self, day: u32) -> Self {
        let mut car = self.clone();
        let Some(change) = &self.change else {
            return car;
        };
        let share = if day >= change.until_day {
            1.0
        } else if day <= change.from_day {
            0.0
        } else {
            let passed = f64::from(day - change.from_day);
            passed / f64::from(change.until_day - change.from_day)
        };
        let moved = |from: f64, to: f64| from + (to - from) * share;
        car.ambient_c = moved(self.ambient_c, change.ambient_c.unwrap_or(self.ambient_c));
        // Warmer and colder days, the same in every run.
        car.ambient_c += WEATHER_C * (f64::from(day) * 2.4).sin();
        car.start_coolant_c += car.ambient_c - self.ambient_c;
        let f = &mut car.faults;
        f.idle_trim_pct = moved(f.idle_trim_pct, change.idle_trim_pct);
        f.raised_trim_pct = moved(f.raised_trim_pct, change.raised_trim_pct);
        f.idle_hunt_rpm = moved(f.idle_hunt_rpm, change.idle_hunt_rpm);
        f.warm_up_loss_pct = moved(f.warm_up_loss_pct, change.warm_up_loss_pct);
        car
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Engine {
    KeyOn,
    Cranking,
    Running,
    Off,
}

#[derive(Debug, Clone)]
pub struct Vehicle {
    pub scenario: Scenario,
    pub engine: Engine,
    pub rpm: f64,
    pub speed_kmh: f64,
    pub load_pct: f64,
    pub manifold_kpa: f64,
    pub coolant_c: f64,
    pub fuel_rate_gs: f64,
    pub fuel_level_pct: f64,
    pub short_trim_pct: f64,
    pub voltage: f64,
    steps: u64,
}

impl Vehicle {
    pub fn new(scenario: Scenario) -> Self {
        let mut car = Self {
            engine: Engine::KeyOn,
            rpm: 0.0,
            speed_kmh: 0.0,
            load_pct: 0.0,
            manifold_kpa: 100.0,
            coolant_c: scenario.start_coolant_c,
            fuel_rate_gs: 0.0,
            fuel_level_pct: scenario.fuel_level_pct,
            short_trim_pct: 0.0,
            voltage: scenario.resting_v,
            steps: 0,
            scenario,
        };
        car.update(0.0);
        car
    }

    /// Moves the car forward to `seconds` after key-on. Time never goes backwards.
    pub fn advance_to(&mut self, seconds: f64) {
        while (self.steps + 1) as f64 * STEP_S <= seconds {
            self.steps += 1;
            self.update(self.steps as f64 * STEP_S);
        }
    }

    fn update(&mut self, t: f64) {
        let (engine, target_speed, held_rpm) = self.plan_at(t);
        self.engine = engine;
        match engine {
            Engine::KeyOn => self.stand_still(0.0, self.scenario.resting_v - 0.1),
            Engine::Cranking => {
                // Deepest at the start, then recovers a little as the engine begins to turn.
                let recovery = 0.3 * (t - KEY_ON_S) / CRANK_S;
                let dip = self.scenario.crank_dip_v * (1.0 - recovery);
                self.stand_still(200.0, self.scenario.resting_v - dip);
            }
            Engine::Running => self.run(t, target_speed, held_rpm),
            Engine::Off => self.stand_still(0.0, self.scenario.resting_v),
        }
    }

    fn plan_at(&self, t: f64) -> (Engine, f64, Option<f64>) {
        if t < KEY_ON_S {
            return (Engine::KeyOn, 0.0, None);
        }
        let mut phase_end = KEY_ON_S + CRANK_S;
        if t < phase_end {
            return (Engine::Cranking, 0.0, None);
        }
        for phase in &self.scenario.phases {
            phase_end += phase.duration_s;
            if t < phase_end {
                return (Engine::Running, phase.speed_kmh, phase.rpm);
            }
        }
        (Engine::Off, 0.0, None)
    }

    fn stand_still(&mut self, rpm: f64, voltage: f64) {
        self.rpm = rpm;
        self.voltage = voltage;
        self.speed_kmh = 0.0;
        self.load_pct = 0.0;
        self.manifold_kpa = 100.0;
        self.fuel_rate_gs = 0.0;
        self.short_trim_pct = 0.0;
    }

    fn run(&mut self, t: f64, target_speed: f64, held_rpm: Option<f64>) {
        // Accelerate at up to 7 km/h per second, brake at up to 10.
        let change = (target_speed - self.speed_kmh).clamp(-10.0 * STEP_S, 7.0 * STEP_S);
        self.speed_kmh += change;
        let acceleration = (change / STEP_S).max(0.0);

        let cold_idle = 4.0 * (20.0 - self.coolant_c).max(0.0);
        let swing = 5.0 + self.scenario.faults.idle_hunt_rpm;
        let idle_rpm = 750.0 + cold_idle + swing * (t * 1.7).sin();
        let driven_rpm = self.speed_kmh * rpm_per_kmh(self.speed_kmh);
        self.rpm = idle_rpm.max(driven_rpm).max(held_rpm.unwrap_or(0.0));
        self.load_pct =
            (IDLE_LOAD_PCT + 0.12 * self.speed_kmh + 6.0 * acceleration).clamp(0.0, 100.0);
        self.manifold_kpa = 33.0 + (self.load_pct - IDLE_LOAD_PCT) * 1.2;
        self.fuel_rate_gs = 0.5 * (self.rpm / 750.0) * (self.load_pct / IDLE_LOAD_PCT);
        self.short_trim_pct = 2.0 * (t / 7.0).sin();
        self.voltage = self.scenario.faults.charging_v.unwrap_or(14.5);

        // Burning fuel heats the coolant. The thermostat stops it at its opening temperature.
        let kept = 1.0 - self.scenario.faults.warm_up_loss_pct / 100.0;
        let heating = 0.15 * self.fuel_rate_gs * kept;
        let cooling = 0.0003 * (self.coolant_c - self.scenario.ambient_c);
        self.coolant_c = (self.coolant_c + (heating - cooling) * STEP_S).min(THERMOSTAT_C);

        let litres = self.fuel_rate_gs * STEP_S / FUEL_G_PER_L;
        self.fuel_level_pct = (self.fuel_level_pct - litres / TANK_L * 100.0).max(0.0);
    }
}

/// Engine speed per km/h in the gear an automatic gearbox would pick at this speed.
fn rpm_per_kmh(speed: f64) -> f64 {
    match speed {
        s if s < 20.0 => 90.0,
        s if s < 35.0 => 55.0,
        s if s < 50.0 => 38.0,
        s if s < 70.0 => 29.0,
        s if s < 90.0 => 23.0,
        _ => 19.0,
    }
}
