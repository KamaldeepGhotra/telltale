use sim::server::{Timing, serve};
use sim::vehicle::Scenario;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

fn listen() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    (listener, addr)
}

fn start_simulator(speed: f64) -> String {
    let (listener, addr) = listen();
    let text = include_str!("../../../sim/scenarios/normal_commute.toml");
    let scenario = Scenario::parse(text).unwrap();
    let timing = Timing {
        speed,
        reply_delay: Duration::ZERO,
    };
    thread::spawn(move || serve(listener, scenario, timing));
    addr
}

/// Runs the tool and returns its output. Fails the test if the tool reports failure.
fn obd_live(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_obd-live"))
        .args(args)
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        output.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    text
}

#[test]
fn prints_decoded_values() {
    let text = obd_live(&[&start_simulator(1.0), "1"]);
    for expected in [
        "SIMULATEDJETTA001",
        "engine speed",
        "coolant temp",
        "fuel rate",
        "rpm",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
}

#[test]
fn stops_by_itself_when_the_car_is_switched_off() {
    let text = obd_live(&[&start_simulator(1000.0)]);
    assert!(text.contains("stopped answering"), "{text}");
}

/// A car that supports only coolant temperature, which always fails, and RPM, which gets `rpm`.
fn start_scripted(rpm: &'static str) -> String {
    let (listener, addr) = listen();
    thread::spawn(move || {
        let mut stream = listener.accept().unwrap().0;
        let input = BufReader::new(stream.try_clone().unwrap());
        for line in input.split(b'\r') {
            let reply = match line.unwrap().as_slice() {
                b"ATZ" => "ELM327 v2.3",
                b"ATDPN" => "6",
                b"ATRV" => "14.1V",
                b"0100" => "410008100000", // coolant and RPM
                b"010C" => rpm,
                b"0105" => "CAN ERROR",
                obd if obd[0] == b'0' => "NO DATA",
                _ => "OK",
            };
            write!(stream, "{reply}\r\r>").unwrap();
        }
    });
    addr
}

#[test]
fn one_unanswered_question_does_not_end_the_session() {
    let text = obd_live(&[&start_scripted("410C0BC4"), "1"]);
    assert!(text.contains("753.0 rpm"), "{text}");
    assert!(text.contains("NoData"), "{text}");
    assert!(!text.contains("stopped answering"), "{text}");
}

#[test]
fn any_kind_of_silence_counts_as_switched_off() {
    let text = obd_live(&[&start_scripted("NO DATA"), "2"]);
    assert!(text.contains("stopped answering"), "{text}");
}

/// A file name that is not in use yet.
fn new_file(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn records_every_exchange_without_the_vin() {
    let path = new_file("session.txt");
    let screen = obd_live(&[
        &start_simulator(1.0),
        "2",
        "--record",
        path.to_str().unwrap(),
    ]);
    assert!(
        screen.contains("SIMULATEDJETTA001"),
        "the test needs a VIN to hide"
    );

    let recording = std::fs::read_to_string(&path).unwrap();
    let vin_in_hex = ["53494D", "554C415445444A", "45545441303031"];
    for secret in ["SIMULATEDJETTA001"].iter().chain(&vin_in_hex) {
        assert!(
            !recording.contains(secret),
            "found {secret} in:\n{recording}"
        );
    }

    let lines: Vec<Vec<&str>> = recording
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split('\t').collect())
        .collect();
    assert!(lines.iter().all(|l| l.len() == 3), "{recording}");
    assert_eq!(lines[0][1], "ATZ");
    assert_eq!(lines.iter().filter(|l| l[1] == "010C").count(), 2);
    let ambient = lines.iter().find(|l| l[1] == "0146").unwrap();
    assert_eq!(ambient[2], "41462C\\r\\r");
    let times: Vec<u64> = lines.iter().map(|l| l[0].parse().unwrap()).collect();
    assert!(times.is_sorted());
}

#[test]
fn never_overwrites_an_earlier_recording() {
    let path = new_file("existing.txt");
    std::fs::write(&path, "earlier drive").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_obd-live"))
        .args([
            &start_simulator(1.0),
            "1",
            "--record",
            path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "earlier drive");
}

#[test]
fn prints_misfire_counts() {
    let text = obd_live(&[&start_simulator(1.0), "0"]);
    assert!(text.contains("Tests     A2 A3 A4 A5"), "{text}");
    assert_eq!(text.matches("misfires, this or last drive").count(), 4);
}

#[test]
fn a_car_without_self_test_results_is_not_a_failure() {
    let text = obd_live(&[&start_scripted("410C0BC4"), "1"]);
    assert!(text.contains("Tests     Reply(NoData)"), "{text}");
    assert!(text.contains("753.0 rpm"), "{text}");
}

#[test]
fn reads_codes_again_when_enter_is_pressed() {
    let mut tool = Command::new(env!("CARGO_BIN_EXE_obd-live"))
        .args([&start_simulator(1.0), "3"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    tool.stdin.take().unwrap().write_all(b"\n").unwrap();
    let output = tool.wait_with_output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{text}");
    for label in ["Stored", "Pending", "Monitors", "Tests"] {
        assert_eq!(text.matches(label).count(), 2, "{label} in:\n{text}");
    }
}

#[test]
fn logs_a_drive_to_a_database() {
    let path = new_file("drive.sqlite");
    let text = obd_live(&[&start_simulator(100.0), "--log", path.to_str().unwrap()]);
    for expected in ["Starting", "Running", "Closed", "Trip 1:"] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
}

#[test]
fn refuses_a_database_name_that_git_would_not_ignore() {
    let path = new_file("drive.db");
    let output = Command::new(env!("CARGO_BIN_EXE_obd-live"))
        .args(["127.0.0.1:1", "--log", path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains(".sqlite"));
    assert!(!path.exists());
}
