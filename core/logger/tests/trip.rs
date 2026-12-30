use logger::trip::{State, TripState};

const IDLE: Option<f64> = Some(750.0);
const STOPPED: Option<f64> = Some(0.0);
const SILENT: Option<f64> = None;

/// Feeds (time, engine speed) pairs and returns the state after each one.
fn states(polls: &[(f64, Option<f64>)]) -> Vec<State> {
    let mut trip = TripState::new(0.0);
    let observe = |(now, rpm): &(f64, Option<f64>)| trip.observe(*now, *rpm);
    polls.iter().map(observe).collect()
}

#[test]
fn a_normal_start_goes_through_the_start_window() {
    use State::*;
    let cranking = Some(200.0);
    let seen = states(&[
        (1.0, STOPPED),
        (2.0, cranking),
        (3.0, IDLE),
        (7.9, IDLE),
        (8.0, IDLE),
    ]);
    assert_eq!(seen, [Waiting, Waiting, Starting, Starting, Running]);
}

#[test]
fn connecting_to_a_running_engine_skips_the_start_window() {
    assert_eq!(states(&[(1.0, IDLE)]), [State::Running]);
}

#[test]
fn a_stop_at_lights_pauses_the_trip_and_does_not_end_it() {
    use State::*;
    let seen = states(&[
        (1.0, IDLE),
        (60.0, STOPPED),
        (150.0, STOPPED),
        (151.0, IDLE),
    ]);
    assert_eq!(seen, [Running, Paused, Paused, Running]);
}

#[test]
fn five_minutes_without_the_engine_ends_the_session() {
    use State::*;
    let after_a_trip = states(&[
        (1.0, IDLE),
        (60.0, STOPPED),
        (359.0, STOPPED),
        (360.0, STOPPED),
    ]);
    assert_eq!(after_a_trip, [Running, Paused, Paused, Closed]);
    assert_eq!(
        states(&[(299.0, STOPPED), (300.0, STOPPED)]),
        [Waiting, Closed]
    );
}

#[test]
fn three_silent_polls_in_a_row_mean_switched_off() {
    use State::*;
    let one_answer_between = [
        (1.0, IDLE),
        (2.0, SILENT),
        (3.0, SILENT),
        (4.0, IDLE),
        (5.0, SILENT),
        (6.0, SILENT),
        (7.0, SILENT),
    ];
    let seen = states(&one_answer_between);
    assert_eq!(seen[..6], [Running; 6]);
    assert_eq!(seen[6], Closed);
}

#[test]
fn a_closed_trip_stays_closed() {
    let seen = states(&[(1.0, SILENT), (2.0, SILENT), (3.0, SILENT), (4.0, IDLE)]);
    assert_eq!(seen[2..], [State::Closed; 2]);
}
