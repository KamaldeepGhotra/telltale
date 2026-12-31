//! One rule at a time, on made-up answers.

use logger::store::{Finding, Level};
use protocol::decode::{MemoryFault, MonitorStatus, SelfTestResult};
use protocol::session::Module;
use scan::{Evidence, Live, Readings, assess};

fn readings(short: f64, long: f64) -> Readings {
    Readings::from([
        ("engine speed", vec![750.0, 752.0, 748.0]),
        ("coolant temp", vec![90.0]),
        ("control module voltage", vec![14.2]),
        ("short-term fuel trim", vec![short]),
        ("long-term fuel trim", vec![long]),
    ])
}

/// A warm car without faults.
fn healthy() -> Evidence {
    Evidence {
        stored: Some(vec![]),
        pending: Some(vec![]),
        permanent: Some(vec![]),
        status: Some(MonitorStatus::default()),
        freeze_frame: None,
        distance_since_cleared_km: Some(65535.0),
        run_time_s: Some(900.0),
        self_tests: Some((1..=4).map(|c| misfires(c, 0)).collect()),
        unread_self_tests: 0,
        idle: Live::Done(readings(0.0, 0.0)),
        raised: Live::Done(readings(0.0, 0.0)),
        memory: vec![],
    }
}

fn misfires(cylinder: u8, value: u16) -> (u8, SelfTestResult) {
    let result = SelfTestResult {
        test: 0x0C,
        unit: 0x24,
        value,
        min: 0,
        max: 0xFFFF,
    };
    (0xA1 + cylinder, result)
}

#[track_caller]
fn expect(e: &Evidence, level: Level, title: &str) -> Finding {
    let all = assess(e);
    let found = all
        .iter()
        .find(|f| f.level == level && f.title.contains(title));
    found.unwrap_or_else(|| panic!("{title}: {all:#?}")).clone()
}

fn with_idle(change: impl FnOnce(&mut Readings)) -> Evidence {
    let mut r = readings(0.0, 0.0);
    change(&mut r);
    Evidence {
        idle: Live::Done(r),
        ..healthy()
    }
}

#[test]
fn a_healthy_car_is_fine_everywhere() {
    assert!(assess(&healthy()).iter().all(|f| f.level == Level::Ok));
}

#[test]
fn where_the_engine_runs_lean_decides_the_likely_cause() {
    let trims = |idle, raised| Evidence {
        idle: Live::Done(readings(1.0, idle)),
        raised: Live::Done(readings(1.0, raised)),
        ..healthy()
    };
    expect(&trims(17.0, 2.0), Level::Watch, "lean at idle, but not");
    expect(
        &trims(2.0, 17.0),
        Level::Watch,
        "lean when it needs more fuel",
    );
    expect(&trims(15.0, 14.0), Level::Watch, "The engine runs lean");
    expect(&trims(25.0, 24.0), Level::Act, "The engine runs lean");
    expect(&trims(-16.0, -15.0), Level::Watch, "too much fuel");
    expect(&trims(8.0, 8.0), Level::Ok, "little correction");
}

#[test]
fn the_second_bank_of_a_v6_is_judged_on_its_own() {
    let e = with_idle(|r| {
        r.insert("short-term fuel trim, bank 2", vec![0.0]);
        r.insert("long-term fuel trim, bank 2", vec![15.0]);
    });
    expect(&e, Level::Watch, "(bank 2)");
    expect(&e, Level::Ok, "little correction");
}

#[test]
fn an_unanswered_question_is_never_a_good_result() {
    let e = Evidence {
        stored: None,
        status: None,
        self_tests: None,
        idle: Live::Skipped("the engine was not running"),
        ..healthy()
    };
    let all = assess(&e);
    assert!(all.iter().all(|f| f.level != Level::Ok), "{all:#?}");
    expect(&e, Level::NotTested, "about stored codes");
}

#[test]
fn a_self_test_that_has_not_run_is_not_a_pass() {
    let mut e = healthy();
    let empty = SelfTestResult {
        test: 1,
        unit: 0x05,
        value: 0,
        min: 0,
        max: 0,
    };
    e.self_tests = Some(vec![(0x21, empty)]);
    expect(&e, Level::NotTested, "no result");
    assert!(
        !assess(&e)
            .iter()
            .any(|f| f.title.contains("All finished self-tests"))
    );
}

#[test]
fn recently_cleared_codes_are_pointed_out() {
    let e = Evidence {
        distance_since_cleared_km: Some(12.0),
        ..healthy()
    };
    assert!(
        expect(&e, Level::Watch, "cleared recently")
            .evidence
            .contains("12 km")
    );
}

#[test]
fn a_light_without_a_code_is_serious() {
    let status = MonitorStatus {
        mil_on: true,
        ..Default::default()
    };
    let e = Evidence {
        status: Some(status),
        ..healthy()
    };
    expect(&e, Level::Act, "light is on");
    assert!(
        !assess(&e)
            .iter()
            .any(|f| f.title == "No standard trouble codes")
    );
}

#[test]
fn misfires_on_one_cylinder_and_on_several_mean_different_things() {
    let with = |counts: [u16; 4]| Evidence {
        self_tests: Some((1..).zip(counts).map(|(c, n)| misfires(c, n)).collect()),
        ..healthy()
    };
    // What the real Jetta reported on 2026-12-31.
    expect(&with([1, 0, 1, 1]), Level::Ok, "Hardly any misfires");
    expect(
        &with([2, 3, 90, 1]),
        Level::Watch,
        "Cylinder 3 misfires more",
    );
    expect(&with([80, 70, 90, 60]), Level::Watch, "Several cylinders");
}

#[test]
fn temperature_voltage_and_idle_have_limits() {
    let coolant = |c| with_idle(|r| drop(r.insert("coolant temp", vec![c])));
    let volts = |v| with_idle(|r| drop(r.insert("control module voltage", vec![v])));
    expect(&coolant(118.0), Level::Act, "too hot");
    let mut slow = coolant(60.0);
    slow.run_time_s = Some(1500.0);
    expect(&slow, Level::Watch, "warms up slowly");
    expect(&volts(12.2), Level::Act, "not being charged");
    expect(&volts(13.1), Level::Ok, "being charged");
    expect(&volts(15.6), Level::Watch, "voltage is high");
    let rough = with_idle(|r| drop(r.insert("engine speed", vec![650.0, 850.0, 640.0, 860.0])));
    expect(&rough, Level::Watch, "idle is unsteady");
}

#[test]
fn the_vw_memory_separates_present_faults_from_history() {
    let fault = |code: &str, status| MemoryFault {
        code: code.to_string(),
        status,
    };
    let faults = vec![
        fault("P0300", 0x28),
        fault("P0171", 0x2F),
        fault("P2421", 0x04),
    ];
    let e = Evidence {
        memory: vec![(Module::Engine, Some(faults)), (Module::Transmission, None)],
        ..healthy()
    };
    expect(&e, Level::Act, "P0171 (engine, active)");
    expect(&e, Level::Watch, "P0300 (engine, history)");
    expect(&e, Level::Watch, "P2421 (engine, not confirmed)");
    expect(&e, Level::NotTested, "transmission did not answer");
}

#[test]
fn low_fuel_pressure_at_either_engine_speed_is_reported_once() {
    let with = |given: f64| {
        let mut r = readings(0.0, 0.0);
        r.insert("fuel rail pressure, asked", vec![10_000.0; 8]);
        r.insert("fuel rail pressure", vec![given; 8]);
        Live::Done(r)
    };
    for (idle, raised, level) in [
        (9_900.0, 9_900.0, Level::Ok),
        (9_900.0, 7_000.0, Level::Act),
        (7_000.0, 9_900.0, Level::Act),
    ] {
        let all = assess(&Evidence {
            idle: with(idle),
            raised: with(raised),
            ..healthy()
        });
        let found: Vec<_> = all.iter().filter(|f| f.area == "Fuel pressure").collect();
        assert!(
            found.len() == 1 && found[0].level == level,
            "{idle} {raised}: {found:#?}"
        );
    }
}
