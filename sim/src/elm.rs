//! The adapter side: understands AT commands and OBD-II requests, and formats replies.
//!
//! It keeps its own list of what it accepts and shares no code with the `protocol` crate. A mistake
//! in that crate's allowlist therefore still shows up as a refused command here.

use crate::vehicle::{Engine, Vehicle};

const VERSION: &str = "ELM327 v2.3";
/// PIDs the real car returned a value for, limited to those in PLAN.md, plus monitor status and the
/// two that let the fuel rate be checked (44 and 9E) the two with fuel and boost pressure, and the odometer.
const SUPPORTED: [u8; 25] = [
    0x01, 0x04, 0x05, 0x06, 0x07, 0x0B, 0x0C, 0x0D, 0x0E, 0x11, 0x21, 0x2F, 0x31, 0x33, 0x42, 0x44,
    0x46, 0x62, 0x63, 0x68, 0x6D, 0x70, 0x9D, 0x9E, 0xA6,
];
/// Self-test results: misfire counts of cylinders 1 to 4. The real car has these too.
const SELF_TESTS: [u8; 4] = [0xA2, 0xA3, 0xA4, 0xA5];
/// Offered only by a car with this fault.
const VAPOUR_LEAK: u8 = 0x3C;
const PADDING: u8 = 0xAA;

pub struct Elm327 {
    pub vehicle: Vehicle,
    settings: Settings,
}

struct Settings {
    echo: bool,
    linefeeds: bool,
    spaces: bool,
    headers: bool,
    protocol: char,
    connected: bool,
    /// The control unit that requests go to. `None` means all of them.
    module: Option<String>,
    /// Settings for control units outside the standard range, as they were sent.
    receive: String,
    flow_header: String,
    flow_data: String,
    flow_on: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            echo: true,
            linefeeds: false,
            spaces: true,
            headers: false,
            protocol: '0',
            connected: false,
            module: None,
            receive: String::new(),
            flow_header: String::new(),
            flow_data: String::new(),
            flow_on: false,
        }
    }
}

impl Elm327 {
    pub fn new(vehicle: Vehicle) -> Self {
        Self {
            vehicle,
            settings: Settings::default(),
        }
    }

    /// Takes one line without its carriage return. Returns the full reply, including the prompt.
    pub fn handle(&mut self, line: &str) -> String {
        let echo = if self.settings.echo {
            format!("{line}\r")
        } else {
            String::new()
        };
        let command: String = line
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let lines = match command.strip_prefix("AT") {
            Some(at) => self.adapter_command(at),
            None => self.obd_request(&command),
        };
        let lines = lines.unwrap_or_else(|| {
            eprintln!("refused: {line:?}");
            vec!["?".to_string()]
        });
        let end = if self.settings.linefeeds {
            "\r\n"
        } else {
            "\r"
        };
        format!("{echo}{}{end}{end}>", lines.join(end))
    }

    /// Returns `None` for commands this adapter refuses.
    fn adapter_command(&mut self, command: &str) -> Option<Vec<String>> {
        let answer = match command {
            "Z" | "WS" => {
                self.settings = Settings::default();
                return Some(vec![String::new(), String::new(), VERSION.to_string()]);
            }
            "I" => VERSION.to_string(),
            "@1" => "OBDII to RS232 Interpreter".to_string(),
            "RV" => {
                let volts = self.vehicle.voltage + self.vehicle.scenario.adapter_offset_v;
                format!("{volts:.1}V")
            }
            // Automatic mode reports what it found: CAN, 11-bit, 500 kbaud.
            "DPN" if self.settings.protocol == '0' => "A6".to_string(),
            "DPN" => self.settings.protocol.to_string(),
            "DP" => "ISO 15765-4 (CAN 11/500)".to_string(),
            _ => {
                self.change_setting(command)?;
                "OK".to_string()
            }
        };
        Some(vec![answer])
    }

    fn change_setting(&mut self, command: &str) -> Option<()> {
        match command {
            "E0" | "E1" => self.settings.echo = command == "E1",
            "L0" | "L1" => self.settings.linefeeds = command == "L1",
            "S0" | "S1" => self.settings.spaces = command == "S1",
            "H0" | "H1" => self.settings.headers = command == "H1",
            // Timing and formatting options with no visible effect here.
            "AT0" | "AT1" | "AT2" | "CAF0" | "CAF1" => {}
            "SH7E0" | "SH7E1" | "SH713" | "SH715" => {
                self.settings.module = Some(command[2..].to_string());
            }
            "CRA77D" | "CRA77F" => self.settings.receive = command[3..].to_string(),
            "FCSH713" | "FCSH715" => self.settings.flow_header = command[4..].to_string(),
            "FCSD300000" => self.settings.flow_data = command[4..].to_string(),
            // Like the real chip, refuses this mode until its header and data are known.
            "FCSM1"
                if !self.settings.flow_header.is_empty() && !self.settings.flow_data.is_empty() =>
            {
                self.settings.flow_on = true;
            }
            _ => {
                if let Some(number) = command.strip_prefix("SP").or(command.strip_prefix("TP")) {
                    let mut chars = number.chars();
                    let protocol = chars
                        .next()
                        .filter(|c| matches!(c, '0'..='9' | 'A'..='C'))?;
                    if chars.next().is_some() {
                        return None;
                    }
                    self.settings.protocol = protocol;
                } else {
                    let timeout = command.strip_prefix("ST")?;
                    if timeout.len() != 2 {
                        return None;
                    }
                    u8::from_str_radix(timeout, 16).ok()?;
                }
            }
        }
        Some(())
    }

    /// Returns `None` for services this simulator refuses, such as clearing codes.
    fn obd_request(&mut self, command: &str) -> Option<Vec<String>> {
        let message = match command {
            "1902AE" => self.fault_memory(),
            "03" => Some(codes(0x43, &self.vehicle.scenario.faults.stored)),
            "07" => Some(codes(0x47, &self.vehicle.scenario.faults.pending)),
            "0A" => Some(codes(0x4A, &self.vehicle.scenario.faults.permanent)),
            _ => {
                let (mode, pid) = command.split_at_checked(2)?;
                // Freeze frame requests end with the frame number. Only frame 00 exists.
                let pid = match mode {
                    "02" => pid.strip_suffix("00")?,
                    _ => pid,
                };
                if pid.len() != 2 {
                    return None;
                }
                let pid = u8::from_str_radix(pid, 16).ok()?;
                match mode {
                    "01" => self
                        .live_data(pid)
                        .map(|data| [vec![0x41, pid], data].concat()),
                    "02" => self
                        .freeze_frame(pid)
                        .map(|data| [vec![0x42, pid, 0], data].concat()),
                    "06" => self.self_test(pid).map(|data| [vec![0x46], data].concat()),
                    "09" => self.vehicle_info(pid),
                    _ => return None,
                }
            }
        };
        let mut lines = Vec::new();
        if !self.settings.connected {
            lines.push("SEARCHING...".to_string());
        }
        match message {
            Some(message) if self.vehicle.engine != Engine::Off => {
                self.settings.connected = true;
                lines.extend(self.format(&message));
            }
            _ => lines.push("NO DATA".to_string()),
        }
        Some(lines)
    }

    fn vehicle_info(&self, pid: u8) -> Option<Vec<u8>> {
        match pid {
            0x00 => Some(vec![0x49, 0x00, 0x40, 0, 0, 0]),
            0x02 => Some([&[0x49, 0x02, 0x01], self.vehicle.scenario.vin.as_bytes()].concat()),
            _ => None,
        }
    }

    /// Every fault ends with how the part failed (always 00 here) and its status.
    /// The transmission is silent in this simulator, and the airbag has nothing stored.
    fn fault_memory(&self) -> Option<Vec<u8>> {
        let settings = &self.settings;
        let faults = &self.vehicle.scenario.faults;
        let module = settings.module.as_deref()?;
        let (list, answers_on) = match module {
            "7E0" => (&faults.engine_memory[..], None),
            "713" => (&faults.abs_memory[..], Some("77D")),
            "715" => (&[][..], Some("77F")),
            _ => return None,
        };
        // Without these settings a real adapter does not see the answer, or only its first part.
        let reachable =
            |id| settings.receive == id && settings.flow_header == module && settings.flow_on;
        if !answers_on.is_none_or(reachable) {
            return None;
        }
        let mut message = vec![0x59, 0x02, 0xFF];
        for fault in list {
            let (code, status) = fault.split_once(':').expect("a code, a colon and a status");
            let status = u8::from_str_radix(status, 16).expect("the status is a hex byte");
            match code.parse::<u16>() {
                // VW's own number.
                Ok(number) => message.extend([&[0], &number.to_be_bytes()[..]].concat()),
                Err(_) => message.extend([&code_bytes(code)[..], &[0]].concat()),
            }
            message.push(status);
        }
        Some(message)
    }

    /// The first stored code and the car's present values, as if the fault had just happened.
    fn freeze_frame(&self, pid: u8) -> Option<Vec<u8>> {
        const SAVED: [u8; 7] = [0x02, 0x04, 0x05, 0x07, 0x0B, 0x0C, 0x0D];
        let code = self.vehicle.scenario.faults.stored.first()?;
        match pid {
            0x02 => Some(code_bytes(code).to_vec()),
            _ if pid % 0x20 == 0 => bitmap(&SAVED, pid),
            _ if SAVED.contains(&pid) => self.live_data(pid),
            _ => None,
        }
    }

    /// Two results per cylinder: the average of the last ten drives (0B) and the last or current
    /// drive (0C). Both are plain counts (24), with 0 to FFFF allowed.
    fn self_test(&self, id: u8) -> Option<Vec<u8>> {
        let faults = &self.vehicle.scenario.faults;
        let mut offered = SELF_TESTS.to_vec();
        if faults.vapour_leak {
            offered.insert(0, VAPOUR_LEAK);
        }
        if id % 0x20 == 0 {
            return bitmap(&offered, id).map(|bits| [vec![id], bits].concat());
        }
        if !offered.contains(&id) {
            return None;
        }
        if id == VAPOUR_LEAK {
            // 300 where at most 200 is allowed.
            return Some(vec![id, 0x80, 0x05, 0x01, 0x2C, 0, 0, 0, 0xC8]);
        }
        let count = faults.misfires[usize::from(id - SELF_TESTS[0])];
        let result = |test| [id, test, 0x24, 0, count, 0, 0, 0xFF, 0xFF];
        Some([result(0x0B), result(0x0C)].concat())
    }

    fn live_data(&self, pid: u8) -> Option<Vec<u8>> {
        if pid % 0x20 == 0 {
            return bitmap(&SUPPORTED, pid);
        }
        if !SUPPORTED.contains(&pid) {
            return None;
        }
        let car = &self.vehicle;
        let ambient = car.scenario.ambient_c;
        let extra_load = (car.load_pct - 21.0).max(0.0);
        Some(match pid {
            // Light on if a code is stored. All supported self-tests are complete.
            0x01 => vec![
                light_and_count(&car.scenario.faults.stored),
                0b0000_0111,
                0b1110_0101,
                0x00,
            ],
            0x04 => vec![percent(car.load_pct)],
            0x05 => vec![celsius(car.coolant_c)],
            0x06 => vec![byte(car.short_trim_pct * 1.28 + 128.0)],
            0x07 => {
                let faults = &car.scenario.faults;
                let trim = if car.rpm > 1500.0 {
                    faults.raised_trim_pct
                } else {
                    faults.idle_trim_pct
                };
                vec![byte(trim * 1.28 + 128.0)]
            }
            0x0B => vec![byte(car.manifold_kpa)],
            0x0C => word(car.rpm * 4.0),
            0x0D => vec![byte(car.speed_kmh)],
            0x0E => vec![byte((3.0 + car.rpm / 200.0 + 64.0) * 2.0)],
            0x11 => vec![percent(13.0 + extra_load * 0.8)],
            0x21 => word(0.0),
            0x2F => vec![percent(car.fuel_level_pct)],
            0x31 => word(65535.0),
            0x33 => vec![100],
            0x42 => word(car.voltage * 1000.0),
            0x46 => vec![celsius(ambient)],
            0x62 => vec![byte(car.load_pct + 125.0)],
            0x63 => word(250.0),
            0x68 => vec![
                0b11,
                celsius(ambient + 8.0),
                celsius(ambient + 2.0),
                0,
                0,
                0,
                0,
            ],
            // 100 bar at idle, as on the real car, and more under load. 10 kPa per step.
            0x6D => {
                let asked = 1000.0 + extra_load * 20.0;
                let loss = car.scenario.faults.fuel_pressure_loss_pct;
                asked_and_delivered(asked, loss, 11)
            }
            // The turbo is asked for more than the air around us only under load. 1/32 kPa per step.
            0x70 => {
                let asked = 100.0 + (car.load_pct - 40.0).max(0.0) * 2.0;
                asked_and_delivered(asked * 32.0, car.scenario.faults.boost_loss_pct, 10)
            }
            // 42,000 km, in steps of 100 m.
            0xA6 => 420_000_u32.to_be_bytes().to_vec(),
            // The engine burns exactly the right mixture.
            0x44 => word(32768.0),
            // Exhaust is the fuel plus 14.7 times as much air, in kg/h.
            0x9E => word(car.fuel_rate_gs * 15.7 * 3.6 * 5.0),
            0x9D => word(car.fuel_rate_gs * 50.0).repeat(2),
            _ => unreachable!("PID {pid:02X} is in SUPPORTED but has no value"),
        })
    }

    /// CAN frames hold 8 bytes. Longer messages are split and padded, like on the real bus.
    fn format(&self, message: &[u8]) -> Vec<String> {
        if message.len() <= 7 {
            return vec![if self.settings.headers {
                let frame = [&[message.len() as u8], message].concat();
                self.with_header(&frame)
            } else {
                self.hex(message)
            }];
        }
        let (first, rest) = message.split_at(6);
        let mut parts = vec![first.to_vec()];
        parts.extend(rest.chunks(7).map(|chunk| {
            let mut part = chunk.to_vec();
            part.resize(7, PADDING);
            part
        }));
        if self.settings.headers {
            let length = message.len() as u16;
            let numbered = parts.iter().enumerate().map(|(i, part)| {
                let start = if i == 0 {
                    vec![0x10 | (length >> 8) as u8, length as u8]
                } else {
                    vec![0x20 | (i % 16) as u8]
                };
                self.with_header(&[start, part.clone()].concat())
            });
            return numbered.collect();
        }
        let space = if self.settings.spaces { " " } else { "" };
        let mut lines = vec![format!("{:03X}", message.len())];
        let numbered = parts.iter().enumerate();
        lines.extend(numbered.map(|(i, part)| format!("{:X}:{space}{}", i % 16, self.hex(part))));
        lines
    }

    fn with_header(&self, frame: &[u8]) -> String {
        let space = if self.settings.spaces { " " } else { "" };
        format!("7E8{space}{}", self.hex(frame))
    }

    fn hex(&self, bytes: &[u8]) -> String {
        let space = if self.settings.spaces { " " } else { "" };
        bytes.iter().map(|b| format!("{b:02X}{space}")).collect()
    }
}

fn light_and_count(stored: &[String]) -> u8 {
    if stored.is_empty() {
        0
    } else {
        0x80 | stored.len() as u8
    }
}

/// The number of codes, then two bytes for each.
fn codes(header: u8, list: &[String]) -> Vec<u8> {
    let bytes = list.iter().flat_map(|code| code_bytes(code));
    [header, list.len() as u8]
        .into_iter()
        .chain(bytes)
        .collect()
}

/// `P0301` becomes 03 01. The letter takes the two highest bits.
fn code_bytes(code: &str) -> [u8; 2] {
    let letter = "PCBU"
        .find(&code[..1])
        .expect("codes start with P, C, B or U") as u16;
    let digits = u16::from_str_radix(&code[1..], 16).expect("codes end with hex digits");
    (letter << 14 | digits).to_be_bytes()
}

/// One bit per PID from `base + 1` to `base + 32`. The last bit announces the next block.
fn bitmap(supported: &[u8], base: u8) -> Option<Vec<u8>> {
    let last = *supported.last()?;
    if base > last {
        return None;
    }
    let mut bits = 0u32;
    for &pid in supported {
        if pid > base && pid - base <= 32 {
            bits |= 1 << (32 - (pid - base));
        }
    }
    if last > base + 32 {
        bits |= 1;
    }
    Some(bits.to_be_bytes().to_vec())
}

// Casting a float to an integer in Rust limits it to the integer's range, so these cannot overflow.
fn byte(value: f64) -> u8 {
    value.round() as u8
}

/// Both values exist (bits 0 and 1). The rest belongs to a second system that this car lacks.
fn asked_and_delivered(asked: f64, loss_pct: f64, length: usize) -> Vec<u8> {
    let delivered = asked * (1.0 - loss_pct / 100.0);
    let mut data = [vec![0b11], word(asked), word(delivered)].concat();
    data.resize(length, 0);
    data
}

fn percent(value: f64) -> u8 {
    byte(value * 2.55)
}

fn celsius(value: f64) -> u8 {
    byte(value + 40.0)
}

fn word(value: f64) -> Vec<u8> {
    (value.round() as u16).to_be_bytes().to_vec()
}
