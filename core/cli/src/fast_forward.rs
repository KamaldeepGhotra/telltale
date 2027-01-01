//! Fills a database with simulated days of driving, in seconds, using the real logger.
//!
//! Usage: fast-forward <days> <new-file.sqlite> [scenario.toml]
//!
//! Every day has the same commute at 8:00 and 17:00. A scenario can change the car and the weather. Only the clock and the adapter are simulated.

use logger::rules::Rules;
use logger::store::Store;
use logger::{Clock, log_session};
use protocol::session::Session;
use sim::elm::Elm327;
use sim::vehicle::{Engine, Scenario, Vehicle};
use std::cell::Cell;
use std::error::Error;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use transport::{Transport, TransportError};

/// Midnight UTC on 1 January 2027.
const FIRST_DAY: f64 = 1_798_761_600.0;
const DAY_S: f64 = 86_400.0;
const DEPARTURES_H: [f64; 2] = [8.0, 17.0];
/// Typical reply times measured on the real car.
const VOLTAGE_REPLY_S: f64 = 0.045;
const REPLY_S: f64 = 0.08;

struct VirtualClock(Rc<Cell<f64>>);

impl Clock for VirtualClock {
    fn now(&self) -> f64 {
        self.0.get()
    }
    fn sleep(&self, seconds: f64) {
        self.0.set(self.0.get() + seconds);
    }
}

/// The simulated adapter without a network. Every request takes a little virtual time.
struct Direct {
    elm: Elm327,
    now: Rc<Cell<f64>>,
    key_on: f64,
    /// When the car was first asked something after switch-off, and when it was last asked.
    after_switch_off: Rc<Cell<Option<(f64, f64)>>>,
}

impl Transport for Direct {
    fn request(&mut self, line: &str) -> Result<String, TransportError> {
        let delay = if line == "ATRV" {
            VOLTAGE_REPLY_S
        } else {
            REPLY_S
        };
        let now = self.now.get() + delay;
        self.now.set(now);
        self.elm.vehicle.advance_to(now - self.key_on);
        if self.elm.vehicle.engine == Engine::Off {
            let first = self.after_switch_off.get().map_or(now, |(first, _)| first);
            self.after_switch_off.set(Some((first, now)));
        }
        let reply = self.elm.handle(line);
        Ok(reply.trim_end_matches('>').to_string())
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (days, path, scenario) = match &args[..] {
        [days, path] => (days, path, None),
        [days, path, scenario] => (days, path, Some(scenario)),
        _ => return Err("usage: fast-forward <days> <new-file.sqlite> [scenario.toml]".into()),
    };
    let days: u32 = days.parse()?;
    if Path::new(path).exists() {
        return Err(format!("{path} already exists").into());
    }
    let text = match scenario {
        Some(file) => std::fs::read_to_string(file)?,
        None => include_str!("../../../sim/scenarios/normal_commute.toml").to_string(),
    };
    let scenario = Scenario::parse(&text)?;
    let mut store = Store::open(Path::new(path))?;
    let mut longest = 0.0_f64;
    for day in 0..days {
        for hour in DEPARTURES_H {
            let key_on = FIRST_DAY + f64::from(day) * DAY_S + hour * 3600.0;
            let now = Rc::new(Cell::new(key_on));
            let after_switch_off = Rc::default();
            let car = Direct {
                elm: Elm327::new(Vehicle::new(scenario.on_day(day))),
                now: Rc::clone(&now),
                key_on,
                after_switch_off: Rc::clone(&after_switch_off),
            };
            let clock = VirtualClock(now);
            log_session(
                Session::new(car),
                &mut store,
                &Rules::default(),
                &clock,
                &AtomicBool::new(false),
                |_| {},
            )
            .map_err(|e| format!("{e:?}"))?;
            let (first, last) = after_switch_off
                .get()
                .ok_or("logging ended before the car was switched off")?;
            longest = longest.max(last - first);
        }
    }
    let trips = store.trips()?;
    let km: f64 = trips.iter().filter_map(|t| t.distance_km).sum();
    let litres: f64 = trips.iter().filter_map(|t| t.fuel_used_l).sum();
    println!(
        "{days} days: {} trips, {km:.1} km, {litres:.2} L",
        trips.len()
    );
    println!("Longest polling after switch-off: {longest:.1} s");
    Ok(())
}
