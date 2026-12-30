//! What to ask while the engine runs, and when each question is due.

use protocol::decode;
use serde::Deserialize;
use std::collections::BTreeSet;

const ENGINE_SPEED: u8 = 0x0C;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    poll: Vec<Poll>,
    pending_codes_every_s: f64,
    pub snapshot: Limits,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Poll {
    every_s: f64,
    /// Written as text, because that is how PIDs are written everywhere else.
    pids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub coolant_above_c: f64,
    pub long_trim_beyond_pct: f64,
}

impl Default for Rules {
    fn default() -> Self {
        Self::parse(include_str!("../rules.toml")).expect("the built-in rules are tested")
    }
}

impl Rules {
    pub fn parse(text: &str) -> Result<Self, String> {
        let rules: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut has_engine_speed = false;
        for poll in &rules.poll {
            for text in &poll.pids {
                let pid = number(text).ok_or(format!("{text:?} is not a PID"))?;
                if !decode::is_known(pid) {
                    return Err(format!("PID {text} has no decoder"));
                }
                has_engine_speed |= pid == ENGINE_SPEED;
            }
        }
        if !has_engine_speed {
            return Err("PID 0C is needed to notice that the engine stopped".to_string());
        }
        let mut intervals = rules.poll.iter().map(|p| p.every_s);
        if !intervals.all(|s| s > 0.0) || rules.pending_codes_every_s <= 0.0 {
            return Err("intervals must be more than zero".to_string());
        }
        Ok(rules)
    }
}

fn number(pid: &str) -> Option<u8> {
    u8::from_str_radix(pid, 16).ok()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Task {
    Pid(u8),
    PendingCodes,
}

pub struct Schedule(Vec<Entry>);

struct Entry {
    task: Task,
    every_s: f64,
    due: f64,
}

impl Schedule {
    /// Everything the car supports is due at once.
    pub fn new(rules: &Rules, supported: &BTreeSet<u8>, now: f64) -> Self {
        let entry = |task, every_s| Entry {
            task,
            every_s,
            due: now,
        };
        let polls = rules.poll.iter().flat_map(|poll| {
            let pids = poll.pids.iter().filter_map(|text| number(text));
            let pids = pids.filter(|pid| supported.contains(pid));
            pids.map(move |pid| entry(Task::Pid(pid), poll.every_s))
        });
        let codes = entry(Task::PendingCodes, rules.pending_codes_every_s);
        Self(polls.chain([codes]).collect())
    }

    /// Returns the task that has waited longest, or the time when the next one is due.
    pub fn next_due(&mut self, now: f64) -> Result<Task, f64> {
        let first = self.0.iter_mut().min_by(|a, b| a.due.total_cmp(&b.due));
        let first = first.expect("there is always the pending codes task");
        if first.due > now {
            return Err(first.due);
        }
        // Counting from the due time keeps the average rate exact. One missed turn is made up for.
        // After a longer delay the rest are dropped, so that they do not all come at once.
        first.due = (first.due + first.every_s).max(now - first.every_s);
        Ok(first.task)
    }
}
