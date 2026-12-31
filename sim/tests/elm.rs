use sim::elm::Elm327;
use sim::vehicle::{Scenario, Vehicle};

/// An adapter in a car that has been running for one minute.
fn adapter() -> Elm327 {
    let text = include_str!("../scenarios/normal_commute.toml");
    let mut vehicle = Vehicle::new(Scenario::parse(text).unwrap());
    vehicle.advance_to(60.0);
    Elm327::new(vehicle)
}

/// Echo and spaces off, first search already done.
fn quiet_adapter() -> Elm327 {
    let mut elm = adapter();
    for line in ["ATE0", "ATS0", "0100"] {
        elm.handle(line);
    }
    elm
}

#[test]
fn echoes_until_told_not_to() {
    let mut elm = adapter();
    assert_eq!(elm.handle("ATE0"), "ATE0\rOK\r\r>");
    assert_eq!(elm.handle("ATE0"), "OK\r\r>");
}

#[test]
fn reset_restores_the_defaults() {
    let mut elm = quiet_adapter();
    assert!(elm.handle("ATZ").contains("ELM327 v"));
    assert!(elm.handle("ATI").starts_with("ATI\r"));
}

#[test]
fn respects_linefeeds_spaces_and_headers() {
    let mut elm = quiet_adapter();
    assert_eq!(elm.handle("0133"), "413364\r\r>");
    elm.handle("ATS1");
    assert_eq!(elm.handle("0133"), "41 33 64 \r\r>");
    elm.handle("ATH1");
    assert_eq!(elm.handle("0133"), "7E8 03 41 33 64 \r\r>");
    elm.handle("ATL1");
    assert_eq!(elm.handle("0133"), "7E8 03 41 33 64 \r\n\r\n>");
}

#[test]
fn ignores_spaces_and_case_like_a_real_adapter() {
    let mut elm = quiet_adapter();
    assert_eq!(elm.handle("01 33"), "413364\r\r>");
    assert_eq!(elm.handle("at e0"), "OK\r\r>");
}

#[test]
fn searches_only_on_the_first_request() {
    let mut elm = adapter();
    elm.handle("ATE0");
    assert!(elm.handle("0100").starts_with("SEARCHING...\r"));
    assert!(!elm.handle("0100").contains("SEARCHING"));
}

#[test]
fn says_no_data_for_pids_the_real_car_did_not_list() {
    let mut elm = quiet_adapter();
    for cmd in ["010F", "0110", "011F", "015C", "015E", "0601"] {
        assert_eq!(elm.handle(cmd), "NO DATA\r\r>", "{cmd}");
    }
}

#[test]
fn every_pid_in_the_bitmaps_answers() {
    // `contains`, because PID 68 is long enough to arrive on numbered lines.
    let mut elm = quiet_adapter();
    let mut supported = 0;
    for base in [0x00u8, 0x20, 0x40, 0x60, 0x80] {
        let reply = elm.handle(&format!("01{base:02X}"));
        let bits = u32::from_str_radix(&reply[4..12], 16).unwrap();
        for i in 0..32u8 {
            if bits & (0x8000_0000 >> i) != 0 {
                let pid = base + 1 + i;
                let reply = elm.handle(&format!("01{pid:02X}"));
                assert!(
                    reply.contains(&format!("41{pid:02X}")),
                    "{pid:02X}: {reply}"
                );
                supported += 1;
            }
        }
    }
    assert!(supported >= 18, "{supported}");
}

#[test]
fn sends_the_vin_in_numbered_padded_lines() {
    let expected = "014\r0:49020153494D\r1:554C415445444A\r2:45545441303031\r\r>";
    assert_eq!(quiet_adapter().handle("0902"), expected);
}

#[test]
fn reports_no_trouble_codes() {
    let mut elm = quiet_adapter();
    assert_eq!(elm.handle("03"), "4300\r\r>");
    assert_eq!(elm.handle("07"), "4700\r\r>");
}

#[test]
fn adapter_voltage_reads_lower_than_the_car() {
    let mut elm = quiet_adapter();
    let expected = format!("{:.1}V\r\r>", elm.vehicle.voltage - 0.76);
    assert_eq!(elm.handle("ATRV"), expected);
}

#[test]
fn refuses_forbidden_and_unknown_commands() {
    let mut elm = quiet_adapter();
    for cmd in [
        "04",
        "0801",
        "1003",
        "1101",
        "14FFFFFF",
        "2701",
        "2EF190",
        "2F0100",
        "3101FF00",
        "34",
        "35",
        "36",
        "37",
        "3B01",
        "ATPP01SV00",
        "ATSH710",
        "ATCRA7E8",
        "ATMA",
        "HELLO",
        "é",
    ] {
        assert_eq!(elm.handle(cmd), "?\r\r>", "{cmd}");
    }
}

#[test]
fn a_car_that_is_switched_off_does_not_answer() {
    let mut elm = quiet_adapter();
    elm.vehicle.advance_to(1300.0);
    assert_eq!(elm.handle("010C"), "NO DATA\r\r>");
    assert!(elm.handle("ATRV").contains('V'));
}
