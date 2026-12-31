//! The safety gate: only commands that read from the car may be sent.

/// Adapter commands with no parameters, or with every allowed parameter spelled out.
const ADAPTER_COMMANDS: [&str; 20] = [
    "ATZ", "ATWS", "ATE0", "ATE1", "ATL0", "ATL1", "ATS0", "ATS1", "ATH0", "ATH1", "ATAT0",
    "ATAT1", "ATAT2", "ATRV", "ATI", "AT@1", "ATDP", "ATDPN", "ATCAF0", "ATCAF1",
];

/// Engine, transmission, ABS (713) and airbag (715). The last two are outside the standard range, so
/// the adapter must be told where their answers come from (`CRA`) and how to ask for the rest of a
/// long one (`FC`). These settings are gone after a reset and change nothing in the car.
const VW_FAULT_MEMORY: [&str; 11] = [
    "ATSH7E0",
    "ATSH7E1",
    "ATSH713",
    "ATSH715",
    "ATCRA77D",
    "ATCRA77F",
    "ATFCSH713",
    "ATFCSH715",
    "ATFCSD300000",
    "ATFCSM1",
    "1902AE",
];

/// Returns true only for commands known to be safe. Everything else is refused, including other
/// spellings of a safe command: the adapter ignores spaces and case, so being strict here means
/// there is only one form of each command to reason about.
pub fn is_allowed(cmd: &str) -> bool {
    if ADAPTER_COMMANDS.contains(&cmd) {
        return true;
    }
    // ATTP tries a protocol. ATSP is refused because it also saves the choice in the adapter's
    // permanent memory.
    if let Some(protocol) = cmd.strip_prefix("ATTP") {
        return matches!(protocol.as_bytes(), [b'0'..=b'9' | b'A'..=b'C']);
    }
    if let Some(timeout) = cmd.strip_prefix("ATST") {
        return is_hex_byte(timeout);
    }
    // Stored, pending and permanent trouble codes take no parameter.
    if matches!(cmd, "03" | "07" | "0A") {
        return true;
    }
    // VW fault memory: address one control unit, then ask for its fault list. The list is the only
    // request of this kind. Its neighbours can reset or change a control unit.
    if VW_FAULT_MEMORY.contains(&cmd) {
        return true;
    }
    // Freeze frame: one PID, always from frame 00, the only one every car has.
    if let Some(rest) = cmd.strip_prefix("02") {
        return rest.strip_suffix("00").is_some_and(is_hex_byte);
    }
    // Live data, self-test results and vehicle information take exactly one byte.
    ["01", "06", "09"]
        .iter()
        .any(|mode| cmd.strip_prefix(mode).is_some_and(is_hex_byte))
}

fn is_hex_byte(s: &str) -> bool {
    s.len() == 2 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'F'))
}
