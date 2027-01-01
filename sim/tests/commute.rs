use sim::vehicle::{Engine, Scenario, Vehicle};

fn commute() -> Vehicle {
    let text = include_str!("../scenarios/normal_commute.toml");
    Vehicle::new(Scenario::parse(text).unwrap())
}

#[test]
fn goes_from_key_on_to_cranking_to_running_to_off() {
    let mut car = commute();
    let mut seen = vec![];
    for (t, expected) in [
        (1.0, Engine::KeyOn),
        (5.5, Engine::Cranking),
        (10.0, Engine::Running),
        (1200.0, Engine::Running),
        (1300.0, Engine::Off),
    ] {
        car.advance_to(t);
        seen.push((car.engine, expected));
    }
    assert!(seen.iter().all(|(got, want)| got == want), "{seen:?}");
    assert_eq!(car.rpm, 0.0);
    assert_eq!(car.speed_kmh, 0.0);
}

#[test]
fn voltage_rests_dips_while_cranking_and_then_charges() {
    let mut car = commute();
    car.advance_to(1.0);
    let resting = car.voltage;
    car.advance_to(5.2);
    let cranking = car.voltage;
    car.advance_to(30.0);
    let charging = car.voltage;
    assert!((12.4..=12.8).contains(&resting), "{resting}");
    assert!((9.5..=10.5).contains(&cranking), "{cranking}");
    assert!((13.8..=14.9).contains(&charging), "{charging}");
}

#[test]
fn coolant_warms_up_steadily_and_then_holds() {
    let mut car = commute();
    let mut previous = f64::MIN;
    for t in (10..=600).step_by(10) {
        car.advance_to(f64::from(t));
        assert!(car.coolant_c >= previous, "cooled down at {t} s");
        previous = car.coolant_c;
    }
    assert!((85.0..=95.0).contains(&car.coolant_c), "{}", car.coolant_c);
    car.advance_to(1000.0);
    assert!((85.0..=95.0).contains(&car.coolant_c), "{}", car.coolant_c);
}

#[test]
fn idle_matches_what_the_real_car_showed() {
    let mut car = commute();
    car.advance_to(60.0);
    assert!((700.0..=850.0).contains(&car.rpm), "rpm {}", car.rpm);
    assert!(
        (18.0..=25.0).contains(&car.load_pct),
        "load {}",
        car.load_pct
    );
    assert!(
        (30.0..=36.0).contains(&car.manifold_kpa),
        "MAP {}",
        car.manifold_kpa
    );
    assert!(
        (0.4..=0.7).contains(&car.fuel_rate_gs),
        "fuel {}",
        car.fuel_rate_gs
    );
}

#[test]
fn highway_driving_is_plausible() {
    let mut car = commute();
    car.advance_to(900.0);
    assert!((98.0..=102.0).contains(&car.speed_kmh), "{}", car.speed_kmh);
    assert!((1500.0..=2600.0).contains(&car.rpm), "{}", car.rpm);
    let litres_per_100_km = car.fuel_rate_gs * 3600.0 / 745.0 / car.speed_kmh * 100.0;
    assert!(
        (4.0..=10.0).contains(&litres_per_100_km),
        "{litres_per_100_km}"
    );
}

#[test]
fn fuel_level_drops_slowly() {
    let mut car = commute();
    car.advance_to(1300.0);
    assert!(
        (72.0..76.9).contains(&car.fuel_level_pct),
        "{}",
        car.fuel_level_pct
    );
}

#[test]
fn a_scenario_with_a_misspelled_setting_is_refused() {
    let text = include_str!("../scenarios/normal_commute.toml").replace("ambient_c", "ambient");
    assert!(Scenario::parse(&text).is_err());
}

#[test]
fn a_scenario_without_change_is_the_same_every_day() {
    let text = include_str!("../scenarios/normal_commute.toml");
    let scenario = Scenario::parse(text).unwrap();
    for day in [0, 7, 90] {
        assert_eq!(scenario.on_day(day), scenario);
    }
}

#[test]
fn a_change_grows_in_a_straight_line() {
    let text = include_str!("../scenarios/vacuum_leak_drift.toml");
    let scenario = Scenario::parse(text).unwrap();
    let trim = |day| scenario.on_day(day).faults.idle_trim_pct;
    assert_eq!((trim(0), trim(10)), (0.0, 0.0));
    assert!((trim(17) - 4.0).abs() < 1e-9, "{}", trim(17));
    assert_eq!((trim(31), trim(60)), (12.0, 12.0));

    let text = include_str!("../scenarios/thermostat_stuck_open.toml");
    let scenario = Scenario::parse(text).unwrap();
    let loss = |day| scenario.on_day(day).faults.warm_up_loss_pct;
    assert_eq!((loss(9), loss(10)), (0.0, 28.6), "at once");

    let text = include_str!("../scenarios/healthy_seasons.toml");
    let scenario = Scenario::parse(text).unwrap();
    for (day, celsius) in [(0, 15.0), (89, -15.0)] {
        let car = scenario.on_day(day);
        assert!((car.ambient_c - celsius).abs() <= 3.0);
        assert_eq!(car.start_coolant_c, car.ambient_c, "stood all night");
    }
}

#[test]
fn a_lossy_thermostat_slows_the_warm_up_by_its_share() {
    let text = include_str!("../scenarios/thermostat_stuck_open.toml");
    let scenario = Scenario::parse(text).unwrap();
    let seconds = |day| {
        let mut car = Vehicle::new(scenario.on_day(day));
        // Equal weather, so that only the fault differs.
        car.scenario.ambient_c = 4.0;
        car.coolant_c = 4.0;
        (1..2000).find(|t| {
            car.advance_to(f64::from(*t));
            car.coolant_c >= 30.0
        })
    };
    assert!(seconds(10) > seconds(9), "{:?}", (seconds(10), seconds(9)));
}
