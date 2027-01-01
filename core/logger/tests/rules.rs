use logger::rules::{Rules, Schedule, Task};
use std::collections::BTreeSet;

/// Runs a schedule for `seconds` when every request takes `latency`. Returns how often each ran.
fn count(schedule: &mut Schedule, seconds: f64, latency: f64, task: Task) -> usize {
    let (mut now, mut n) = (0.0, 0);
    while now < seconds {
        match schedule.next_due(now) {
            Ok(due) => {
                n += usize::from(due == task);
                now += latency;
            }
            Err(at) => now = at,
        }
    }
    n
}

fn all_pids() -> BTreeSet<u8> {
    (0..=0xFF).collect()
}

#[test]
fn default_rates_are_reached_at_the_speed_of_the_real_adapter() {
    let rules = Rules::default();
    for (task, expected) in [
        (Task::Pid(0x0C), 240),
        (Task::Pid(0x0D), 240),
        (Task::Pid(0x9D), 120),
        (Task::Pid(0x62), 120),
        (Task::Pid(0x9E), 60),
        (Task::Pid(0x05), 24),
        (Task::Pid(0x44), 24),
        (Task::Pid(0x2F), 2),
        (Task::PendingCodes, 2),
    ] {
        // The slowest PIDs took 90 ms on the real car.
        let n = count(
            &mut Schedule::new(&rules, &all_pids(), 0.0),
            120.0,
            0.09,
            task,
        );
        assert!(n.abs_diff(expected) <= 1, "{task:?}: {n} not {expected}");
    }
}

#[test]
fn a_slow_adapter_does_not_starve_the_rare_signals() {
    let mut schedule = Schedule::new(&Rules::default(), &all_pids(), 0.0);
    let n = count(&mut schedule, 120.0, 0.3, Task::Pid(0x2F));
    assert!(n >= 1, "{n}");
}

#[test]
fn skips_what_the_car_does_not_support() {
    let only_rpm = BTreeSet::from([0x0C]);
    let mut schedule = Schedule::new(&Rules::default(), &only_rpm, 0.0);
    assert_eq!(count(&mut schedule, 10.0, 0.09, Task::Pid(0x0D)), 0);
}

#[test]
fn rejects_rules_that_cannot_work() {
    let rest = "pending_codes_every_s = 60\n[snapshot]\ncoolant_above_c = 110\nlong_trim_beyond_pct = 15\n";
    let with = |rule: &str| Rules::parse(&format!("{rest}[[poll]]\n{rule}"));
    assert!(with("every_s = 0.5\npids = [\"0C\"]").is_ok());
    // Without engine speed the logger could never tell that the engine stopped.
    assert!(with("every_s = 0.5\npids = [\"0D\"]").is_err());
    assert!(with("every_s = 0\npids = [\"0C\"]").is_err());
    assert!(
        with("every_s = 1\npids = [\"0C\", \"3C\"]").is_err(),
        "no decoder"
    );
}
