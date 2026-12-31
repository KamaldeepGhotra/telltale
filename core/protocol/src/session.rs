//! A conversation with one adapter: set it up, then ask questions.

use crate::allowlist::is_allowed;
use crate::decode::{self, MemoryFault, MonitorStatus, Reading, SelfTestResult};
use crate::reply::{self, ReplyError};
use std::collections::BTreeSet;
use transport::{Transport, TransportError};

#[derive(Debug)]
pub enum Error {
    /// The command is not on the allowlist and was not sent.
    Blocked(String),
    Transport(TransportError),
    Reply(ReplyError),
    /// The reply was readable but does not answer the question.
    Unexpected {
        command: String,
        reply: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdapterInfo {
    pub version: String,
    /// Protocol number from `ATDPN`. A leading `A` means it was found automatically.
    pub protocol: String,
}

#[derive(Debug, Clone, Copy)]
pub enum CodeKind {
    Stored,
    Pending,
    Permanent,
}

/// What the engine was doing at the moment it stored a trouble code.
#[derive(Debug, Clone, PartialEq)]
pub struct FreezeFrame {
    pub code: String,
    pub readings: Vec<Reading>,
}

/// Control units whose own fault memory can be read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Module {
    Engine,
    Transmission,
    Abs,
    Airbag,
}

impl Module {
    pub const ALL: [Self; 4] = [Self::Engine, Self::Transmission, Self::Abs, Self::Airbag];

    /// Makes the adapter talk to this control unit.
    fn settings(self) -> &'static [&'static str] {
        match self {
            Self::Engine => &["ATSH7E0"],
            Self::Transmission => &["ATSH7E1"],
            // Flow control mode 1 needs its address and data first.
            Self::Abs => &[
                "ATSH713",
                "ATCRA77D",
                "ATFCSH713",
                "ATFCSD300000",
                "ATFCSM1",
            ],
            Self::Airbag => &[
                "ATSH715",
                "ATCRA77F",
                "ATFCSH715",
                "ATFCSD300000",
                "ATFCSM1",
            ],
        }
    }
}

/// `None` means that the control unit gave no answer.
pub type ModuleMemory = (Module, Option<Vec<MemoryFault>>);

/// Owns the transport and never hands it out, so nothing can go around `send`.
pub struct Session<T: Transport> {
    transport: T,
}

impl<T: Transport> Session<T> {
    pub fn new(transport: T) -> Self {
        Self { transport }
    }

    /// The only place where a command leaves for the car.
    pub fn send(&mut self, cmd: &str) -> Result<String, Error> {
        if !is_allowed(cmd) {
            eprintln!("BLOCKED: {cmd:?} is not on the allowlist");
            return Err(Error::Blocked(cmd.to_string()));
        }
        self.transport.request(cmd).map_err(Error::Transport)
    }

    /// Resets and configures the adapter, then makes sure the car answers.
    ///
    /// Uses `ATTP` (try a protocol) and not `ATSP` (set a protocol), because `ATSP` also saves the
    /// choice in the adapter's permanent memory, which this project must never write to.
    pub fn initialize(&mut self) -> Result<AdapterInfo, Error> {
        let version = self.send_text("ATZ")?;
        for setting in ["ATE0", "ATL0", "ATS0", "ATH0", "ATAT1"] {
            self.send_setting(setting)?;
        }
        // 6 is CAN, 11-bit, 500 kbaud, which this Jetta uses. 0 lets the adapter search.
        self.send_setting("ATTP6")?;
        match self.query("0100") {
            Err(Error::Reply(_)) => {
                self.send_setting("ATTP0")?;
                self.query("0100")?;
            }
            other => {
                other?;
            }
        }
        let protocol = self.send_text("ATDPN")?;
        Ok(AdapterInfo { version, protocol })
    }

    /// Voltage measured by the adapter. On our Vgate it reads about 0.76 V lower than the car's
    /// own value (PID 42), so do not compare it with fixed limits.
    pub fn adapter_voltage(&mut self) -> Result<f64, Error> {
        let text = self.send_text("ATRV")?;
        let volts = text.strip_suffix('V').and_then(|v| v.parse().ok());
        volts.ok_or_else(|| unexpected("ATRV", &text))
    }

    pub fn vin(&mut self) -> Result<String, Error> {
        let messages = self.query("0902")?;
        // 49 02, then the number of items (always 1), then 17 characters.
        let vin = messages
            .iter()
            .find_map(|m| m.strip_prefix(&[0x49, 0x02, 0x01]));
        match vin {
            Some(v) if v.len() == 17 && v.iter().all(u8::is_ascii_alphanumeric) => {
                Ok(v.iter().map(|b| char::from(*b)).collect())
            }
            _ => Err(unexpected("0902", &format!("{messages:02X?}"))),
        }
    }

    /// Asks the car which PIDs it supports.
    pub fn supported_pids(&mut self) -> Result<BTreeSet<u8>, Error> {
        self.supported("01", "")
    }

    /// Asks the car which self-test results (mode 06) it offers. A2 to A5 are the misfire counts of
    /// cylinders 1 to 4.
    pub fn supported_self_tests(&mut self) -> Result<BTreeSet<u8>, Error> {
        self.supported("06", "")
    }

    /// The last number of each block of 32 says whether there is another block. Numbers above C0
    /// are not used in this project.
    fn supported(&mut self, mode: &str, frame: &str) -> Result<BTreeSet<u8>, Error> {
        let mut pids = BTreeSet::new();
        for base in [0x00, 0x20, 0x40, 0x60, 0x80, 0xA0] {
            if base != 0 && !pids.remove(&base) {
                break;
            }
            for data in self.answers(&format!("{mode}{base:02X}{frame}"))? {
                pids.extend(decode::supported_pids(base, &data));
            }
        }
        pids.remove(&0xC0);
        Ok(pids)
    }

    /// Reads one PID. If several control units answer, the first answer is used.
    pub fn read(&mut self, pid: u8) -> Result<Vec<Reading>, Error> {
        let data = self.live_data(pid)?.swap_remove(0);
        decode::pid(pid, &data)
            .ok_or_else(|| unexpected(&format!("01{pid:02X}"), &format!("{data:02X?}")))
    }

    /// Reads the stored results of one self-test. This does not start a test.
    pub fn self_test(&mut self, monitor: u8) -> Result<Vec<SelfTestResult>, Error> {
        let command = format!("06{monitor:02X}");
        let mut results = Vec::new();
        for rest in self.answers(&command)? {
            // `answers` removed the monitor number from the first result. Put it back.
            let data = [&[monitor], &rest[..]].concat();
            let one = decode::self_test(monitor, &data)
                .ok_or_else(|| unexpected(&command, &format!("{data:02X?}")))?;
            results.extend(one);
        }
        Ok(results)
    }

    /// Total distance in km. It is not part of `read`, because the exact value identifies a car. That
    /// way it cannot end up among the samples of a trip or in an export.
    pub fn odometer(&mut self) -> Result<f64, Error> {
        let data = self.live_data(0xA6)?.swap_remove(0);
        match data[..] {
            [a, b, c, d, ..] => Ok(f64::from(u32::from_be_bytes([a, b, c, d])) / 10.0),
            _ => Err(unexpected("01A6", "too short")),
        }
    }

    /// Trouble codes from every control unit that answers the standard request.
    pub fn trouble_codes(&mut self, kind: CodeKind) -> Result<Vec<String>, Error> {
        let command = match kind {
            CodeKind::Stored => "03",
            CodeKind::Pending => "07",
            CodeKind::Permanent => "0A",
        };
        let mut codes = Vec::new();
        for data in self.answers(command)? {
            // On CAN the first byte is the number of codes. Anything after them is padding.
            let list = data
                .split_first()
                .and_then(|(count, rest)| rest.get(..usize::from(*count) * 2))
                .ok_or_else(|| unexpected(command, &format!("{data:02X?}")))?;
            codes.extend(list.chunks(2).map(|c| decode::trouble_code(c[0], c[1])));
        }
        Ok(codes)
    }

    /// Readings saved with a trouble code, or `None` if the car holds none.
    pub fn freeze_frame(&mut self) -> Result<Option<FreezeFrame>, Error> {
        let answers = match self.answers("020200") {
            Err(Error::Reply(ReplyError::NoData)) => return Ok(None),
            other => other?,
        };
        // A control unit without a frame may answer with code 0000.
        let Some(code) = answers.iter().find_map(|data| match data[..] {
            [a, b, ..] if (a, b) != (0, 0) => Some(decode::trouble_code(a, b)),
            _ => None,
        }) else {
            return Ok(None);
        };
        let mut readings = Vec::new();
        for pid in self.supported("02", "00")? {
            if !decode::is_known(pid) {
                continue;
            }
            match self.answers(&format!("02{pid:02X}00")) {
                Ok(data) => readings.extend(decode::pid(pid, &data[0]).unwrap_or_default()),
                // One missing value does not make the others less useful.
                Err(Error::Reply(_) | Error::Unexpected { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(Some(FreezeFrame { code, readings }))
    }

    /// Reads the fault memory of single control units, the way VW stores it. This takes the session, because the adapter keeps
    /// talking to one control unit afterwards. The reset at the next connection undoes that.
    pub fn into_memory_faults(mut self) -> Result<Vec<ModuleMemory>, Error> {
        let mut all = Vec::new();
        for module in Module::ALL {
            let faults = match self.memory_faults(module) {
                Err(Error::Reply(_) | Error::Unexpected { .. }) => None,
                other => Some(other?),
            };
            all.push((module, faults));
        }
        Ok(all)
    }

    fn memory_faults(&mut self, module: Module) -> Result<Vec<MemoryFault>, Error> {
        const COMMAND: &str = "1902AE";
        for setting in module.settings() {
            self.send_setting(setting)?;
        }
        let mut result = self.query(COMMAND);
        // Code 78 means "still working on it". Asking again is harmless.
        for _ in 0..3 {
            if !matches!(
                result,
                Err(Error::Reply(ReplyError::Negative { code: 0x78, .. }))
            ) {
                break;
            }
            result = self.query(COMMAND);
        }
        let messages = result?;
        messages
            .iter()
            .find_map(|m| m.strip_prefix(&[0x59, 0x02]))
            .and_then(decode::memory_faults)
            .ok_or_else(|| unexpected(COMMAND, &format!("{messages:02X?}")))
    }

    /// Check-engine light, code count and unfinished self-tests, combined over all control units.
    pub fn monitor_status(&mut self) -> Result<MonitorStatus, Error> {
        let mut total = MonitorStatus::default();
        for data in self.live_data(0x01)? {
            let one = decode::monitor_status(&data)
                .ok_or_else(|| unexpected("0101", &format!("{data:02X?}")))?;
            total.mil_on |= one.mil_on;
            total.code_count += one.code_count;
            total.incomplete.extend(one.incomplete);
        }
        Ok(total)
    }

    fn live_data(&mut self, pid: u8) -> Result<Vec<Vec<u8>>, Error> {
        self.answers(&format!("01{pid:02X}"))
    }

    /// Sends a request and returns what follows the reply header, one entry per control unit.
    /// The header repeats the request with 0x40 added to the mode, so we can check that the car is
    /// answering this question. The result is never empty.
    fn answers(&mut self, cmd: &str) -> Result<Vec<Vec<u8>>, Error> {
        let mut header = reply::parse(cmd).map_err(Error::Reply)?.swap_remove(0);
        header[0] += 0x40;
        let messages = self.query(cmd)?;
        let answers: Vec<Vec<u8>> = messages
            .iter()
            .filter_map(|m| m.strip_prefix(&header[..]).map(<[u8]>::to_vec))
            .collect();
        if answers.is_empty() {
            return Err(unexpected(cmd, &format!("{messages:02X?}")));
        }
        Ok(answers)
    }

    fn query(&mut self, cmd: &str) -> Result<Vec<Vec<u8>>, Error> {
        reply::parse(&self.send(cmd)?).map_err(Error::Reply)
    }

    fn send_setting(&mut self, cmd: &str) -> Result<(), Error> {
        match self.send_text(cmd)?.as_str() {
            "OK" => Ok(()),
            other => Err(unexpected(cmd, other)),
        }
    }

    /// For adapter commands: the last line is the answer. Earlier lines can be an echo.
    fn send_text(&mut self, cmd: &str) -> Result<String, Error> {
        let text = self.send(cmd)?;
        let last = text
            .split(['\r', '\n'])
            .map(str::trim)
            .rfind(|l| !l.is_empty());
        last.map(str::to_string)
            .ok_or_else(|| unexpected(cmd, &text))
    }
}

fn unexpected(command: &str, reply: &str) -> Error {
    Error::Unexpected {
        command: command.to_string(),
        reply: reply.to_string(),
    }
}
