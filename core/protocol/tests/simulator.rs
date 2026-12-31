//! The real session, over real TCP, against the simulator.

use protocol::decode::Outcome;
use protocol::reply::ReplyError;
use protocol::session::{CodeKind, Error, Session};
use sim::server::{Timing, serve};
use sim::vehicle::Scenario;
use std::net::TcpListener;
use std::thread;
use std::time::Duration;
use transport::TcpTransport;

fn start_simulator(speed: f64) -> String {
    start(
        include_str!("../../../sim/scenarios/normal_commute.toml"),
        speed,
    )
}

fn start(text: &str, speed: f64) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let scenario = Scenario::parse(text).unwrap();
    let timing = Timing {
        speed,
        reply_delay: Duration::ZERO,
    };
    thread::spawn(move || serve(listener, scenario, timing));
    addr
}

fn connect(addr: &str) -> Session<TcpTransport> {
    Session::new(TcpTransport::connect(addr, Duration::from_secs(5)).unwrap())
}

#[test]
fn connects_identifies_the_car_and_reads_every_supported_pid() {
    let mut car = connect(&start_simulator(1.0));
    let info = car.initialize().unwrap();
    assert!(info.version.starts_with("ELM327"), "{info:?}");
    assert_eq!(info.protocol, "6");
    assert_eq!(car.vin().unwrap(), "SIMULATEDJETTA001");

    let pids = car.supported_pids().unwrap();
    assert!(pids.contains(&0x0C) && pids.contains(&0x68) && pids.contains(&0x9D));
    assert!(!pids.contains(&0x10), "this car has no MAF");
    assert_eq!(car.odometer().unwrap(), 42_000.0);
    for pid in pids.into_iter().filter(|p| ![0x01, 0xA6].contains(p)) {
        assert!(!car.read(pid).unwrap().is_empty(), "{pid:02X}");
    }
    assert!(car.trouble_codes(CodeKind::Stored).unwrap().is_empty());
    assert!(car.trouble_codes(CodeKind::Pending).unwrap().is_empty());
    assert!(!car.monitor_status().unwrap().mil_on);
    assert!((11.0..15.0).contains(&car.adapter_voltage().unwrap()));
}

#[test]
fn sees_the_engine_warm_up_and_then_switch_off() {
    let mut car = connect(&start_simulator(1000.0));
    car.initialize().unwrap();
    let cold = car.read(0x05).unwrap()[0].value;
    thread::sleep(Duration::from_millis(800));
    let warm = car.read(0x05).unwrap()[0].value;
    assert!(cold < 60.0 && warm > 80.0, "{cold} then {warm}");
    thread::sleep(Duration::from_millis(700));
    assert!(matches!(
        car.read(0x0C),
        Err(Error::Reply(ReplyError::NoData))
    ));
}

#[test]
fn reads_misfire_counts_for_every_cylinder() {
    let mut car = connect(&start_simulator(1.0));
    car.initialize().unwrap();
    let ids: Vec<u8> = car.supported_self_tests().unwrap().into_iter().collect();
    assert_eq!(ids, [0xA2, 0xA3, 0xA4, 0xA5]);
    for id in ids {
        let results = car.self_test(id).unwrap();
        assert_eq!(results.len(), 2);
        assert!(results.iter().all(|r| r.value == 0 && r.max == 0xFFFF));
    }
}

#[test]
fn reads_everything_a_faulty_car_has_stored() {
    let text = include_str!("../../../sim/scenarios/worn_car.toml");
    let mut car = connect(&start(text, 1.0));
    car.initialize().unwrap();
    assert_eq!(car.trouble_codes(CodeKind::Stored).unwrap(), ["P0302"]);
    assert_eq!(car.trouble_codes(CodeKind::Pending).unwrap(), ["P0171"]);
    assert_eq!(car.trouble_codes(CodeKind::Permanent).unwrap(), ["P0302"]);
    assert!(car.monitor_status().unwrap().mil_on);
    let frame = car.freeze_frame().unwrap().unwrap();
    assert_eq!(frame.code, "P0302");
    let coolant = frame.readings.iter().find(|r| r.signal == "coolant temp");
    assert_eq!(coolant.unwrap().value, 88.0);
    assert_eq!(car.self_test(0x3C).unwrap()[0].outcome(), Outcome::Failed);
    assert_eq!(car.self_test(0xA3).unwrap()[1].value, 140);
}

#[test]
fn a_car_without_codes_has_no_freeze_frame() {
    let mut car = connect(&start_simulator(1.0));
    car.initialize().unwrap();
    assert_eq!(car.freeze_frame().unwrap(), None);
}
