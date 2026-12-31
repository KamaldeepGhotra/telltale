use protocol::allowlist::is_allowed;

#[test]
fn accepts_read_only_obd_requests() {
    for cmd in [
        "0100", "010C", "019D", "01FF", "03", "07", "0A", "0902", "0600", "1902AE", "020200",
        "020C00",
    ] {
        assert!(is_allowed(cmd), "{cmd}");
    }
}

#[test]
fn accepts_listed_adapter_commands() {
    for cmd in [
        "ATZ",
        "ATWS",
        "ATE0",
        "ATE1",
        "ATL0",
        "ATL1",
        "ATS0",
        "ATS1",
        "ATH0",
        "ATH1",
        "ATTP0",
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
        "ATTP6",
        "ATAT0",
        "ATAT2",
        "ATST32",
        "ATRV",
        "ATI",
        "AT@1",
        "ATDP",
        "ATDPN",
        "ATCAF0",
        "ATCAF1",
    ] {
        assert!(is_allowed(cmd), "{cmd}");
    }
}

/// One test per forbidden command, so a failure names exactly what became possible.
macro_rules! rejects {
    ($($name:ident: $($cmd:expr),+;)+) => {$(
        #[test]
        fn $name() {
            $(assert!(!is_allowed($cmd), "{:?} must be rejected", $cmd);)+
        }
    )+};
}

rejects! {
    rejects_mode_04_clear_codes: "04", "0400";
    rejects_mode_08_control_system: "08", "0801";
    rejects_malformed_freeze_frame_requests: "02", "0200", "020C", "020C01", "020C0000", "02GG00";
    rejects_uds_10_session_control: "1003";
    rejects_uds_11_ecu_reset: "1101";
    rejects_uds_14_clear_diagnostics: "14FFFFFF";
    rejects_uds_27_security_access: "2701";
    rejects_uds_2e_write_data: "2EF190";
    rejects_uds_2f_output_control: "2F0100";
    rejects_uds_31_routine_control: "3101FF00";
    rejects_uds_34_request_download: "34";
    rejects_uds_35_request_upload: "35";
    rejects_uds_36_transfer_data: "36";
    rejects_uds_37_transfer_exit: "37";
    rejects_kwp_3b_write_data: "3B01";
    rejects_atpp_programmable_parameters: "ATPP01SV00", "ATPPFFON", "ATPPS";
    rejects_atsp_because_it_saves_to_permanent_memory: "ATSP0", "ATSP6", "ATSPA6", "ATSPC";
    rejects_other_modules: "ATSH7DF", "ATSH7E2", "ATSH714", "ATSH710", "ATSH", "ATSH7E", "ATSH7E00";
    rejects_other_fault_requests: "19", "1902", "1902FF", "1901AE", "1902AE00", "14FFFF", "8502";
    rejects_atcra_receive_filter: "ATCRA7E8";
    rejects_other_flow_control: "ATFCSM0", "ATFCSM2", "ATFCSH710", "ATFCSD", "ATFCSD320000", "ATCRA", "ATCRA77A";
    rejects_atma_monitor_all: "ATMA";
    rejects_at_at2_device_description_write: "AT@3ABCDEFGHIJKL";
    rejects_out_of_range_settings: "ATTPD", "ATTP", "ATAT3", "ATST", "ATST123", "ATTPZ";
    rejects_a_second_command_hidden_after_a_carriage_return: "0100\r04", "ATRV\r04", "03\r", "\r04";
    rejects_an_empty_line_because_it_repeats_the_last_command: "", " ";
    rejects_other_spellings_of_forbidden_commands: "0 4", " 04", "atpp01on", "AT PP 01 ON";
    rejects_malformed_requests: "01", "010", "010C0D", "01GG", "0300", "é100";
}
