//! Decides from engine speed alone when a trip starts, pauses and ends.
//!
//! Voltage is not used: on this car it often drops below 13 V while driving, so it cannot tell a
//! running engine from a stopped one (see docs/DECISIONS.md).

/// Above cranking speed and below idle speed.
pub const RUNNING_ABOVE_RPM: f64 = 400.0;
/// How long to keep reading voltage quickly after the engine starts.
const START_WINDOW_S: f64 = 5.0;
/// Longer than any stop at lights. After this the car should be left alone.
const GIVE_UP_AFTER_S: f64 = 300.0;
const SILENT_POLLS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    /// Connected, engine not started yet.
    Waiting,
    /// The engine started a moment ago.
    Starting,
    Running,
    /// The engine stopped but the car still answers, for example at lights.
    Paused,
    /// Stop asking the car anything.
    Closed,
}

pub struct TripState {
    state: State,
    /// When the current state began.
    since: f64,
    saw_engine_stopped: bool,
    silent: u32,
}

impl TripState {
    pub fn new(now: f64) -> Self {
        Self {
            state: State::Waiting,
            since: now,
            saw_engine_stopped: false,
            silent: 0,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Takes one engine speed poll. `None` means that the car did not answer.
    pub fn observe(&mut self, now: f64, rpm: Option<f64>) -> State {
        use State::*;
        let elapsed = now - self.since;
        let next = match rpm.map(|rpm| rpm > RUNNING_ABOVE_RPM) {
            None => {
                self.silent += 1;
                if self.silent >= SILENT_POLLS {
                    Closed
                } else {
                    self.state
                }
            }
            Some(running) => {
                self.silent = 0;
                self.saw_engine_stopped |= !running;
                match (self.state, running) {
                    (Waiting, true) if self.saw_engine_stopped => Starting,
                    (Starting, true) if elapsed < START_WINDOW_S => Starting,
                    (Waiting | Starting | Running | Paused, true) => Running,
                    (Waiting | Paused, false) if elapsed >= GIVE_UP_AFTER_S => Closed,
                    (Waiting, false) => Waiting,
                    (Starting | Running | Paused, false) => Paused,
                    (Closed, _) => Closed,
                }
            }
        };
        if next != self.state {
            self.state = next;
            self.since = now;
        }
        next
    }
}
