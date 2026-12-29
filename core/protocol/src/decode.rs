//! Turns message bytes into values. The formulas come from SAE J1979 (see PLAN.md, 5.4).

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub signal: &'static str,
    pub value: f64,
    pub unit: &'static str,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MonitorStatus {
    /// MIL = the "check engine" light.
    pub mil_on: bool,
    pub code_count: u32,
    /// Self-tests the car supports but has not finished since codes were last cleared.
    pub incomplete: Vec<&'static str>,
}

/// Decodes the data bytes that follow `41 <pid>`.
/// Returns `None` if we have no formula for the PID or the data is too short.
pub fn pid(pid: u8, data: &[u8]) -> Option<Vec<Reading>> {
    if pid == 0x68 {
        return intake_temperatures(data);
    }
    let a = f64::from(*data.first()?);
    // Only the two-byte formulas use this, so a missing byte matters only to them.
    let word = data.get(1).map(|b| a * 256.0 + f64::from(*b));
    let percent = a * 100.0 / 255.0;
    let trim = (a - 128.0) * 100.0 / 128.0;
    let celsius = a - 40.0;

    let (signal, value, unit) = match pid {
        0x04 => ("engine load", percent, "%"),
        0x05 => ("coolant temp", celsius, "°C"),
        0x06 => ("short-term fuel trim", trim, "%"),
        0x07 => ("long-term fuel trim", trim, "%"),
        0x0B => ("manifold pressure", a, "kPa"),
        0x0C => ("engine speed", word? / 4.0, "rpm"),
        0x0D => ("vehicle speed", a, "km/h"),
        0x0E => ("timing advance", a / 2.0 - 64.0, "°"),
        0x0F => ("intake air temp", celsius, "°C"),
        0x10 => ("mass air flow", word? / 100.0, "g/s"),
        0x11 => ("throttle position", percent, "%"),
        0x1F => ("run time", word?, "s"),
        0x21 => ("distance with MIL on", word?, "km"),
        0x2F => ("fuel level", percent, "%"),
        0x31 => ("distance since codes cleared", word?, "km"),
        0x33 => ("barometric pressure", a, "kPa"),
        0x42 => ("control module voltage", word? / 1000.0, "V"),
        0x46 => ("ambient air temp", celsius, "°C"),
        0x5C => ("oil temp", celsius, "°C"),
        0x5E => ("fuel rate", word? / 20.0, "L/h"),
        0x9D => ("fuel rate", word? / 50.0, "g/s"),
        _ => return None,
    };
    Some(vec![Reading {
        signal,
        value,
        unit,
    }])
}

/// Whether `pid` has a formula for this PID.
pub fn is_known(number: u8) -> bool {
    pid(number, &[0; 8]).is_some()
}

/// The first byte says which sensors exist. Only the two this car has are decoded.
fn intake_temperatures(data: &[u8]) -> Option<Vec<Reading>> {
    let present = *data.first()?;
    let mut readings = Vec::new();
    for (i, signal) in ["intake air temp 1", "intake air temp 2"]
        .into_iter()
        .enumerate()
    {
        if present & (1 << i) != 0 {
            readings.push(Reading {
                signal,
                value: f64::from(*data.get(i + 1)?) - 40.0,
                unit: "°C",
            });
        }
    }
    Some(readings)
}

/// Two bytes hold a letter (2 bits), a digit from 0 to 3 (2 bits) and three hex digits.
pub fn trouble_code(a: u8, b: u8) -> String {
    let letter = ['P', 'C', 'B', 'U'][usize::from(a >> 6)];
    format!("{letter}{}{:X}{b:02X}", (a >> 4) & 0b11, a & 0x0F)
}

/// Decodes the four data bytes of mode 01 PID 01, for a petrol engine.
pub fn monitor_status(data: &[u8]) -> Option<MonitorStatus> {
    let [a, b, c, d] = *data.get(..4)? else {
        return None;
    };
    const CONTINUOUS: [&str; 3] = ["misfire", "fuel system", "components"];
    const PER_TRIP: [&str; 8] = [
        "catalyst",
        "heated catalyst",
        "evaporative system",
        "secondary air",
        "A/C refrigerant",
        "oxygen sensor",
        "oxygen sensor heater",
        "EGR/VVT",
    ];
    // `supported` and `unfinished` use the same bit for the same test.
    let pick = |names: &[&'static str], supported: u8, unfinished: u8| {
        let bits = supported & unfinished;
        let chosen = names.iter().enumerate().filter(|(i, _)| bits >> i & 1 == 1);
        chosen.map(|(_, name)| *name).collect::<Vec<_>>()
    };
    let mut incomplete = pick(&CONTINUOUS, b, b >> 4);
    incomplete.extend(pick(&PER_TRIP, c, d));
    Some(MonitorStatus {
        mil_on: a & 0x80 != 0,
        code_count: u32::from(a & 0x7F),
        incomplete,
    })
}

/// Each bit stands for one PID, starting at `base + 1` with the highest bit of the first byte.
pub fn supported_pids(base: u8, data: &[u8]) -> Vec<u8> {
    (0..32u8)
        .filter(|i| {
            data.get(usize::from(i / 8))
                .is_some_and(|byte| byte & (0x80 >> (i % 8)) != 0)
        })
        .map(|i| base + 1 + i)
        .collect()
}
