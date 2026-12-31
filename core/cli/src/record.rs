//! Saves the raw conversation with the adapter, so that a real session can be replayed in tests.
//!
//! One line per command: milliseconds since the start, the command, and the reply with line breaks
//! written as `\r` and `\n`, separated by tabs. The VIN and the odometer are replaced before anything is
//! written.

use protocol::reply::{ReplyError, parse};
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::time::Instant;
use transport::{Transport, TransportError};

/// Same length as a real VIN, so replies keep their exact shape.
const PLACEHOLDER: &[u8; 17] = b"REDACTEDVIN000000";

/// Passes everything through to another transport and writes it down.
pub struct Recorder<T> {
    inner: T,
    file: File,
    start: Instant,
}

impl<T: Transport> Recorder<T> {
    /// Fails if the file already exists, so that an earlier drive is never lost.
    pub fn create(inner: T, path: &Path) -> std::io::Result<Self> {
        let mut file = File::create_new(path)?;
        writeln!(file, "# obd-live recording: milliseconds, command, reply")?;
        Ok(Self {
            inner,
            file,
            start: Instant::now(),
        })
    }
}

impl<T: Transport> Transport for Recorder<T> {
    fn request(&mut self, line: &str) -> Result<String, TransportError> {
        let time = self.start.elapsed().as_millis();
        let result = self.inner.request(line);
        let written = match &result {
            // Mode 09 is vehicle information. The VIN is the only part of it we ask for.
            Ok(reply) if line.starts_with("09") => without_vin(reply),
            // The exact odometer identifies a car too.
            Ok(_) if line == "01A6" => "REDACTED".to_string(),
            Ok(reply) => reply.clone(),
            Err(e) => format!("# {e:?}"),
        };
        // Each line goes straight to the file, so a crash loses nothing already received.
        writeln!(self.file, "{time}\t{line}\t{}", written.escape_default())
            .map_err(TransportError::Io)?;
        result
    }
}

/// Replaces the VIN inside a `0902` reply. If the reply does not look exactly as expected, nothing
/// of it is kept: losing a line is better than leaking part of a VIN.
fn without_vin(reply: &str) -> String {
    let dropped = "REDACTED".to_string();
    match parse(reply) {
        Ok(messages) => match &messages[..] {
            [only] if only.len() == 20 && only.starts_with(&[0x49, 0x02, 0x01]) => {
                replace_vin_digits(reply)
            }
            _ => dropped,
        },
        Err(ReplyError::Malformed(_)) => dropped,
        // Adapter errors such as NO DATA contain no digits. Any digit could be part of a VIN.
        Err(_) if reply.contains(|c: char| c.is_ascii_digit()) => dropped,
        Err(_) => reply.to_string(),
    }
}

/// Data digits follow the colon on each numbered line. The first 6 are the reply header.
fn replace_vin_digits(reply: &str) -> String {
    let placeholder: String = PLACEHOLDER.iter().map(|b| format!("{b:02X}")).collect();
    let mut replacement = placeholder.chars();
    let mut in_data = false;
    let mut seen = 0;
    reply
        .chars()
        .map(|c| {
            match c {
                ':' => in_data = true,
                '\r' | '\n' => in_data = false,
                _ if in_data && c.is_ascii_hexdigit() => {
                    seen += 1;
                    if seen > 6 {
                        // After the VIN only padding is left, which stays as it is.
                        return replacement.next().unwrap_or(c);
                    }
                }
                _ => {}
            }
            c
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::without_vin;
    use protocol::reply::parse;

    /// "SIMULATEDJETTA001" stands in for a real VIN in these tests.
    const REPLY: &str = "014\r0:49020153494D\r1:554C415445444A\r2:45545441303031\r\r";

    #[test]
    fn replaces_the_vin_and_keeps_the_shape_of_the_reply() {
        let safe = without_vin(REPLY);
        let message = parse(&safe).unwrap().remove(0);
        assert_eq!(message, *b"\x49\x02\x01REDACTEDVIN000000");
        assert_eq!(safe.len(), REPLY.len());
    }

    #[test]
    fn handles_spaces_and_linefeeds() {
        let spaced = "014 \r\n0: 49 02 01 53 49 4D \r\n1: 55 4C 41 54 45 44 4A \r\n2: 45 54 54 41 30 30 31 \r\n\r\n";
        let safe = without_vin(spaced);
        assert_eq!(parse(&safe).unwrap()[0], *b"\x49\x02\x01REDACTEDVIN000000");
        assert!(safe.starts_with("014 \r\n0: 49 02 01 52 "), "{safe:?}");
    }

    #[test]
    fn drops_the_whole_reply_when_its_shape_is_unfamiliar() {
        let damaged = "014\r0:49020153494D\r1:554C415445444A\r\r";
        let with_headers = "7E8 10 14 49 02 01 53 49 4D\r7E8 21 55 4C 41 54 45 44 4A\r\r";
        let two_units = format!("{}\r{REPLY}", REPLY.trim_end());
        let as_text = "SIMULATEDJETTA001\r\r";
        for reply in [damaged, with_headers, &two_units, as_text] {
            assert_eq!(without_vin(reply), "REDACTED", "{reply:?}");
        }
    }

    #[test]
    fn keeps_plain_errors_because_they_are_useful() {
        assert_eq!(without_vin("NO DATA\r\r"), "NO DATA\r\r");
        assert_eq!(without_vin("49020153494D\rNO DATA\r\r"), "REDACTED");
    }
}
