use protocol::decode;

fn check(pid: u8, data: &[u8], expected: f64, unit: &str) {
    let readings = decode::pid(pid, data).unwrap_or_else(|| panic!("PID {pid:02X} not decoded"));
    assert_eq!(readings.len(), 1);
    let r = &readings[0];
    assert!(
        (r.value - expected).abs() < 0.01,
        "PID {pid:02X}: {r:?}, expected {expected}"
    );
    assert_eq!(r.unit, unit, "PID {pid:02X}");
}

#[test]
fn decodes_each_pid_in_the_plan() {
    check(0x04, &[57], 22.35, "%"); // seen on the car
    check(0x05, &[64], 24.0, "°C"); // seen on the car
    check(0x06, &[126], -1.56, "%"); // seen on the car
    check(0x07, &[128], 0.0, "%"); // seen on the car
    check(0x0B, &[34], 34.0, "kPa");
    check(0x0C, &[0x0B, 0xC4], 753.0, "rpm"); // seen on the car
    check(0x0D, &[100], 100.0, "km/h");
    check(0x0E, &[137], 4.5, "°"); // seen on the car
    check(0x0F, &[0], -40.0, "°C");
    check(0x10, &[1, 0xF4], 5.0, "g/s");
    check(0x11, &[34], 13.33, "%"); // seen on the car
    check(0x1F, &[1, 0], 256.0, "s");
    check(0x21, &[0, 10], 10.0, "km");
    check(0x2F, &[197], 77.25, "%"); // seen on the car
    check(0x31, &[0xFF, 0xFF], 65535.0, "km"); // seen on the car
    check(0x33, &[100], 100.0, "kPa"); // seen on the car
    check(0x42, &[0x3A, 0x0C], 14.86, "V"); // seen on the car
    check(0x46, &[44], 4.0, "°C"); // seen on the car
    check(0x5C, &[130], 90.0, "°C");
    check(0x5E, &[0, 50], 2.5, "L/h");
    check(0x62, &[165], 40.0, "%");
    check(0x63, &[0, 250], 250.0, "Nm");
    check(0x9D, &[0, 25, 0, 25], 0.5, "g/s"); // seen on the car
    check(0x44, &[0x80, 0x00], 1.0, "");
    check(0x9E, &[0, 0x8D], 28.2, "kg/h");
}

#[test]
fn decodes_only_the_intake_sensors_that_are_present() {
    let both = decode::pid(0x68, &[0b11, 52, 46, 0, 0, 0, 0]).unwrap();
    assert_eq!(
        both.iter().map(|r| r.value).collect::<Vec<_>>(),
        [12.0, 6.0]
    );
    let second_only = decode::pid(0x68, &[0b10, 0, 46, 0, 0, 0, 0]).unwrap();
    assert_eq!(second_only.len(), 1);
    assert_eq!(second_only[0].value, 6.0);
}

#[test]
fn does_not_guess_when_data_is_short_or_the_pid_is_unknown() {
    assert_eq!(decode::pid(0x0C, &[0x0B]), None);
    assert_eq!(decode::pid(0x68, &[0b11, 52]), None);
    assert_eq!(decode::pid(0xEE, &[1, 2, 3, 4]), None);
}

#[test]
fn decodes_trouble_codes_of_every_letter() {
    assert_eq!(decode::trouble_code(0x03, 0x02), "P0302");
    assert_eq!(decode::trouble_code(0x24, 0x21), "P2421");
    assert_eq!(decode::trouble_code(0x44, 0x01), "C0401");
    assert_eq!(decode::trouble_code(0x90, 0x4C), "B104C");
    assert_eq!(decode::trouble_code(0xC4, 0x16), "U0416");
}

#[test]
fn decodes_monitor_status() {
    // MIL on, 2 codes. Misfire supported and complete, fuel system supported and incomplete.
    // Catalyst and EVAP supported, only EVAP incomplete.
    let s = decode::monitor_status(&[0x82, 0b0010_0011, 0b0000_0101, 0b0000_0100]).unwrap();
    assert!(s.mil_on);
    assert_eq!(s.code_count, 2);
    assert_eq!(s.incomplete, ["fuel system", "evaporative system"]);
}

#[test]
fn reads_the_supported_pid_bitmap() {
    assert_eq!(
        decode::supported_pids(0x00, &[0x80, 0, 0, 0x01]),
        [0x01, 0x20]
    );
    assert_eq!(decode::supported_pids(0x80, &[0, 0, 0, 0x08]), [0x9D]);
}

#[test]
fn knows_which_pids_it_can_decode() {
    assert!(decode::is_known(0x0C) && decode::is_known(0x68) && decode::is_known(0x9D));
    assert!(!decode::is_known(0x01) && !decode::is_known(0xEE));
}

#[test]
fn compares_a_self_test_with_the_limits_of_the_car() {
    use protocol::decode::{Outcome, SelfTestResult};
    let outcome = |unit, value, min, max| {
        let test = 1;
        SelfTestResult {
            test,
            unit,
            value,
            min,
            max,
        }
        .outcome()
    };
    assert_eq!(outcome(0x05, 5, 5, 10), Outcome::Passed);
    assert_eq!(outcome(0x05, 11, 5, 10), Outcome::Failed);
    assert_eq!(outcome(0x24, 0, 0, 0xFFFF), Outcome::Passed);
    assert_eq!(outcome(0x05, 0, 0, 0), Outcome::NotRun);
    // Signed: -1 lies between -10 and 10. Read as unsigned it would not.
    assert_eq!(outcome(0x85, 0xFFFF, 0xFFF6, 10), Outcome::Passed);
    assert_eq!(outcome(0x85, 0xFFF0, 0xFFF6, 10), Outcome::Failed);
}

#[test]
fn reads_pressure_asked_for_and_delivered() {
    let values = |pid, data: &[u8]| {
        let readings = decode::pid(pid, data).unwrap();
        readings.iter().map(|r| r.value).collect::<Vec<_>>()
    };
    // 9910 kPa and 99.78 kPa are what another app showed for the real car at idle.
    let rail = [0x03, 0x03, 0xE8, 0x03, 0xDF, 0, 0, 0, 0, 0, 0];
    assert_eq!(values(0x6D, &rail), [10000.0, 9910.0]);
    let boost = [0x02, 0, 0, 0x0C, 0x79, 0, 0, 0, 0, 0];
    assert_eq!(values(0x70, &boost), [99.78125]);
    assert_eq!(decode::pid(0x70, &[0x03, 0, 0, 0x0C]), None);
}

#[test]
fn reads_the_fault_memory_of_a_control_unit() {
    let data = [0xFF, 0x03, 0x00, 0x00, 0x28, 0x24, 0x21, 0x00, 0x2F];
    let faults = decode::memory_faults(&data).unwrap();
    assert_eq!(faults[0].code, "P0300");
    assert!(faults[0].confirmed() && !faults[0].failing_now());
    assert_eq!(faults[1].code, "P2421");
    assert!(faults[1].failing_now());
    // VW's own number 0x4352, not the standard code P0043.
    let own = decode::memory_faults(&[0xFF, 0x00, 0x43, 0x52, 0x20]).unwrap();
    assert_eq!(own[0].code, "VW 17234");
    assert!(own[0].is_own_number() && !own[0].confirmed() && !own[0].recent());
    assert_eq!(decode::memory_faults(&[0xFF]), Some(vec![]));
    assert_eq!(decode::memory_faults(&data[..7]), None);
    assert_eq!(decode::memory_faults(&[]), None);
}
