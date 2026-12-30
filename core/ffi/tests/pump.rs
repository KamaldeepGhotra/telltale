use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use telltale::pump::Pump;
use transport::{Transport, TransportError};

const PATIENT: Duration = Duration::from_secs(5);

#[test]
fn a_reply_may_arrive_in_any_number_of_pieces() {
    let pump = Arc::new(Pump::new(PATIENT));
    let phone = Arc::clone(&pump);
    let bluetooth = thread::spawn(move || {
        assert_eq!(phone.next_outgoing().unwrap(), b"010C\r");
        for byte in b"410C0BC4\r\r>" {
            phone.feed(&[*byte]);
        }
    });
    assert_eq!(pump.transport().request("010C").unwrap(), "410C0BC4\r\r");
    bluetooth.join().unwrap();
}

#[test]
fn after_a_timeout_a_late_reply_is_never_used() {
    let pump = Pump::new(Duration::from_millis(20));
    let mut car = pump.transport();
    assert!(matches!(car.request("0105"), Err(TransportError::Timeout)));
    pump.feed(b"410582\r\r>");
    assert!(matches!(car.request("010D"), Err(TransportError::Closed)));
}

#[test]
fn closing_wakes_both_sides_at_once() {
    let pump = Arc::new(Pump::new(Duration::from_secs(60)));
    let (rust, phone) = (Arc::clone(&pump), Arc::clone(&pump));
    let begun = Instant::now();
    let request = thread::spawn(move || rust.transport().request("0105"));
    let sender = thread::spawn(move || while phone.next_outgoing().is_some() {});
    thread::sleep(Duration::from_millis(50));
    pump.close();
    assert!(matches!(
        request.join().unwrap(),
        Err(TransportError::Closed)
    ));
    sender.join().unwrap();
    assert!(begun.elapsed() < Duration::from_secs(5));
}

#[test]
fn bytes_nobody_asked_for_are_not_taken_as_an_answer() {
    let pump = Arc::new(Pump::new(PATIENT));
    pump.feed(b"stray>");
    let phone = Arc::clone(&pump);
    thread::spawn(move || {
        phone.next_outgoing();
        phone.feed(b"410D32\r\r>");
    });
    assert_eq!(pump.transport().request("010D").unwrap(), "410D32\r\r");
}
