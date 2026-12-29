//! Turns the adapter's reply text into message bytes, or a named error.

#[derive(Debug, Clone, PartialEq)]
pub enum ReplyError {
    NoData,
    Stopped,
    CanError,
    BusInit,
    UnableToConnect,
    UnknownCommand,
    /// The car refused the request.
    Negative {
        service: u8,
        code: u8,
    },
    Malformed(String),
}

/// Returns one message per answering control unit. Expects headers to be off (`ATH0`).
///
/// Short answers are one line of hex. Longer ones start with a length line and continue on
/// numbered lines: `014`, `0:490201...`, `1:...`. The last line is padded, so the length matters.
pub fn parse(text: &str) -> Result<Vec<Vec<u8>>, ReplyError> {
    let malformed = || ReplyError::Malformed(text.to_string());
    let mut messages: Vec<Vec<u8>> = Vec::new();
    let mut lines = text.split(['\r', '\n']).filter_map(|line| {
        let line = line.trim();
        let line = line.strip_prefix("SEARCHING...").unwrap_or(line).trim();
        (!line.is_empty()).then_some(line)
    });

    while let Some(line) = lines.next() {
        if let Some(error) = adapter_error(line) {
            return Err(error);
        }
        // Data lines always have an even number of digits, so three digits can only be a length.
        if line.len() == 3 {
            let length = usize::from_str_radix(line, 16).map_err(|_| malformed())?;
            if length == 0 {
                return Err(malformed());
            }
            let mut message = Vec::new();
            let mut index = 0;
            while message.len() < length {
                let part = lines.next().ok_or_else(malformed)?;
                let (number, data) = part.split_once(':').ok_or_else(malformed)?;
                let bytes = hex(data).ok_or_else(malformed)?;
                let expected_len = if index == 0 { 6 } else { 7 };
                let in_order = number == format!("{:X}", index % 16);
                let complete = bytes.len() == expected_len || message.len() + bytes.len() >= length;
                if !in_order || !complete || bytes.len() > expected_len {
                    return Err(malformed());
                }
                message.extend(bytes);
                index += 1;
            }
            message.truncate(length);
            messages.push(message);
        } else {
            messages.push(hex(line).ok_or_else(malformed)?);
        }
    }

    // One control unit may refuse a request that another one answers. Keep the answer.
    let refusal = messages.iter().find_map(|m| match m[..] {
        [0x7F, service, code] => Some(ReplyError::Negative { service, code }),
        _ => None,
    });
    messages.retain(|m| m[0] != 0x7F);
    if messages.is_empty() {
        return Err(refusal.unwrap_or_else(malformed));
    }
    Ok(messages)
}

fn adapter_error(line: &str) -> Option<ReplyError> {
    Some(match line {
        "NO DATA" => ReplyError::NoData,
        "STOPPED" => ReplyError::Stopped,
        "CAN ERROR" => ReplyError::CanError,
        "UNABLE TO CONNECT" => ReplyError::UnableToConnect,
        "?" => ReplyError::UnknownCommand,
        _ if line.starts_with("BUS INIT") => ReplyError::BusInit,
        _ => return None,
    })
}

/// Parses hex digits, with or without spaces. Returns `None` for anything else, or for no digits.
fn hex(s: &str) -> Option<Vec<u8>> {
    let digits: Vec<u8> = s
        .chars()
        .filter(|c| *c != ' ')
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<_>>()?;
    let whole_bytes = !digits.is_empty() && digits.len().is_multiple_of(2);
    whole_bytes.then(|| digits.chunks(2).map(|d| d[0] << 4 | d[1]).collect())
}
