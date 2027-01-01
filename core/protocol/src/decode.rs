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

/// One result of a self-test the car runs on its own (mode 06). The numbers are raw: `unit` is the
/// standard's code for their scaling.
#[derive(Debug, Clone, PartialEq)]
pub struct SelfTestResult {
    pub test: u8,
    pub unit: u8,
    pub value: u16,
    pub min: u16,
    pub max: u16,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Outcome {
    Passed,
    Failed,
    /// The car has no result yet, which is not the same as a pass.
    NotRun,
}

impl SelfTestResult {
    /// Compares the value with the limits that the car itself reports.
    pub fn outcome(&self) -> Outcome {
        if (self.value, self.min, self.max) == (0, 0, 0) {
            return Outcome::NotRun;
        }
        // From 80 on, the standard's scalings are signed.
        let number = |raw: u16| match self.unit {
            0x80.. => i32::from(raw as i16),
            _ => i32::from(raw),
        };
        if (number(self.min)..=number(self.max)).contains(&number(self.value)) {
            Outcome::Passed
        } else {
            Outcome::Failed
        }
    }
}

/// What a mode 06 monitor number stands for in the standard.
pub fn self_test_name(monitor: u8) -> &'static str {
    match monitor {
        0x01..=0x10 => "oxygen sensor",
        0x21..=0x24 => "catalyst",
        0x31..=0x34 => "exhaust gas recirculation",
        0x35..=0x38 => "variable valve timing",
        0x39..=0x3C => "fuel vapour leak check",
        0x3D => "fuel vapour purge flow",
        0x41..=0x50 => "oxygen sensor heater",
        0x61..=0x64 => "heated catalyst",
        0x71..=0x74 => "secondary air",
        0x81..=0x84 => "fuel system",
        0x85..=0x86 => "boost pressure",
        0xA1..=0xAD => "misfire",
        _ => "manufacturer-specific self-test",
    }
}

/// Decodes the data bytes that follow `41 <pid>`.
/// Returns `None` if we have no formula for the PID or the data is too short.
pub fn pid(pid: u8, data: &[u8]) -> Option<Vec<Reading>> {
    match pid {
        0x68 => return intake_temperatures(data),
        0x6D => {
            let names = ["fuel rail pressure, asked", "fuel rail pressure"];
            return asked_and_delivered(data, names, 10.0);
        }
        0x70 => {
            let names = ["boost pressure, asked", "boost pressure"];
            return asked_and_delivered(data, names, 1.0 / 32.0);
        }
        _ => {}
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
        0x08 => ("short-term fuel trim, bank 2", trim, "%"),
        0x09 => ("long-term fuel trim, bank 2", trim, "%"),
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
        0x44 => ("air-fuel ratio, 1 is ideal", word? / 32768.0, ""),
        0x46 => ("ambient air temp", celsius, "°C"),
        0x5C => ("oil temp", celsius, "°C"),
        0x5E => ("fuel rate", word? / 20.0, "L/h"),
        0x62 => ("engine torque", a - 125.0, "%"),
        0x63 => ("reference torque", word?, "Nm"),
        0x9D => ("fuel rate", word? / 50.0, "g/s"),
        0x9E => ("exhaust flow", word? / 5.0, "kg/h"),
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

/// What the engine computer asked for and what the sensor reads, in kPa. The first byte says which of
/// the two exist. Boost is absolute: about 100 is the pressure of the air around us.
fn asked_and_delivered(data: &[u8], names: [&'static str; 2], scale: f64) -> Option<Vec<Reading>> {
    let present = *data.first()?;
    let mut readings = Vec::new();
    for (i, signal) in names.into_iter().enumerate() {
        if present & (1 << i) != 0 {
            let raw = data.get(1 + 2 * i..3 + 2 * i)?;
            readings.push(Reading {
                signal,
                value: f64::from(u16::from_be_bytes([raw[0], raw[1]])) * scale,
                unit: "kPa",
            });
        }
    }
    Some(readings)
}

/// A fault from a control unit's own memory. The status bits are the same for all makers that use
/// this service (ISO 14229).
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryFault {
    pub code: String,
    pub status: u8,
}

/// What the code of a fault starts with if it is VW's own number.
const OWN_NUMBER: &str = "VW ";

impl MemoryFault {
    /// VW's own number, which says nothing without VW's list.
    pub fn is_own_number(&self) -> bool {
        self.code.starts_with(OWN_NUMBER)
    }

    /// Failed on this drive or the last one.
    pub fn recent(&self) -> bool {
        self.status & 0x04 != 0
    }

    pub fn failing_now(&self) -> bool {
        self.status & 0x01 != 0
    }

    pub fn confirmed(&self) -> bool {
        self.status & 0x08 != 0
    }
}

/// Decodes what follows `59 02`: a byte with the supported status bits, then four bytes per fault.
/// VW's engine and transmission send their own fault number in the first three bytes instead of a
/// standard code. Such a number is small, so its first byte is zero. For standard codes the third
/// byte says how the part failed. It has no common meaning, so it is left out.
pub fn memory_faults(data: &[u8]) -> Option<Vec<MemoryFault>> {
    let (faults, rest) = data.get(1..)?.as_chunks::<4>();
    rest.is_empty().then(|| {
        let faults = faults.iter().map(|[a, b, c, status]| MemoryFault {
            code: match a {
                0 => format!("{OWN_NUMBER}{}", u16::from_be_bytes([*b, *c])),
                _ => trouble_code(*a, *b),
            },
            status: *status,
        });
        faults.collect()
    })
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

/// Decodes a mode 06 reply without its first byte. Every result takes 9 bytes and repeats the
/// number of the monitor it belongs to.
pub fn self_test(monitor: u8, data: &[u8]) -> Option<Vec<SelfTestResult>> {
    data.chunks(9)
        .map(|chunk| match *chunk {
            [id, test, unit, v1, v2, min1, min2, max1, max2] if id == monitor => {
                Some(SelfTestResult {
                    test,
                    unit,
                    value: u16::from_be_bytes([v1, v2]),
                    min: u16::from_be_bytes([min1, min2]),
                    max: u16::from_be_bytes([max1, max2]),
                })
            }
            _ => None,
        })
        .collect()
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
