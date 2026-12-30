use protocol::reply::ReplyError;
use protocol::session::{CodeKind, Error, Session};
use std::cell::RefCell;
use std::rc::Rc;
use transport::{Transport, TransportError};

type Sent = Rc<RefCell<Vec<String>>>;

/// Answers from a fixed table and records what would have reached the car.
struct Scripted {
    replies: Vec<(&'static str, &'static str)>,
    sent: Sent,
}

impl Transport for Scripted {
    fn request(&mut self, line: &str) -> Result<String, TransportError> {
        self.sent.borrow_mut().push(line.to_string());
        // A command can be listed twice to answer differently the second time.
        let i = self.replies.iter().position(|(c, _)| *c == line);
        let i = i.unwrap_or_else(|| panic!("no scripted reply for {line}"));
        let reply = self.replies[i].1;
        if self.replies.iter().filter(|(c, _)| *c == line).count() > 1 {
            self.replies.remove(i);
        }
        Ok(reply.to_string())
    }
}

fn session(replies: &[(&'static str, &'static str)]) -> (Session<Scripted>, Sent) {
    let sent = Sent::default();
    let transport = Scripted {
        replies: replies.to_vec(),
        sent: sent.clone(),
    };
    (Session::new(transport), sent)
}

const SETUP: [(&str, &str); 6] = [
    ("ATZ", "ATZ\r\r\rELM327 v2.3\r\r"),
    ("ATE0", "ATE0\rOK\r\r"),
    ("ATL0", "OK\r\r"),
    ("ATS0", "OK\r\r"),
    ("ATH0", "OK\r\r"),
    ("ATAT1", "OK\r\r"),
];

#[test]
fn a_blocked_command_never_reaches_the_transport() {
    let (mut s, sent) = session(&[]);
    assert!(matches!(s.send("04"), Err(Error::Blocked(_))));
    assert!(sent.borrow().is_empty());
}

#[test]
fn initializes_with_the_expected_protocol() {
    let mut replies = SETUP.to_vec();
    replies.extend([
        ("ATTP6", "OK\r\r"),
        ("0100", "4100BE3FA813\r\r"),
        ("ATDPN", "6\r\r"),
    ]);
    let (mut s, sent) = session(&replies);
    let info = s.initialize().unwrap();
    assert_eq!(info.version, "ELM327 v2.3");
    assert_eq!(info.protocol, "6");
    assert_eq!(
        *sent.borrow(),
        [
            "ATZ", "ATE0", "ATL0", "ATS0", "ATH0", "ATAT1", "ATTP6", "0100", "ATDPN"
        ]
    );
}

#[test]
fn falls_back_to_automatic_protocol_search() {
    let mut replies = SETUP.to_vec();
    replies.extend([
        ("ATTP6", "OK\r\r"),
        ("0100", "UNABLE TO CONNECT\r\r"),
        ("0100", "SEARCHING...\r4100BE3FA813\r\r"),
        ("ATTP0", "OK\r\r"),
        ("ATDPN", "A7\r\r"),
    ]);
    let (mut s, _) = session(&replies);
    assert_eq!(s.initialize().unwrap().protocol, "A7");
}

#[test]
fn setup_fails_if_the_adapter_does_not_confirm_a_setting() {
    let (mut s, _) = session(&[("ATZ", "ELM327 v1.5\r\r"), ("ATE0", "?\r\r")]);
    assert!(matches!(s.initialize(), Err(Error::Unexpected { .. })));
}

#[test]
fn reads_adapter_voltage() {
    let (mut s, _) = session(&[("ATRV", "14.1V\r\r")]);
    assert_eq!(s.adapter_voltage().unwrap(), 14.1);
}

#[test]
fn reads_a_multi_frame_vin() {
    let reply = "014\r0:49020153494D\r1:554C415445444A\r2:45545441303031\r\r";
    let (mut s, _) = session(&[("0902", reply)]);
    assert_eq!(s.vin().unwrap(), "SIMULATEDJETTA001");
}

#[test]
fn follows_the_bitmap_chain_and_merges_control_units() {
    let (mut s, sent) = session(&[
        ("0100", "410000100001\r410000180000\r\r"), // 0C + next page; 0C and 0D
        ("0120", "412000020000\r\r"),               // 2F, no next page
    ]);
    let pids: Vec<u8> = s.supported_pids().unwrap().into_iter().collect();
    assert_eq!(pids, [0x0C, 0x0D, 0x2F]);
    assert_eq!(*sent.borrow(), ["0100", "0120"]);
}

#[test]
fn reads_one_pid() {
    let (mut s, _) = session(&[("010C", "410C0BC4\r\r")]);
    assert_eq!(s.read(0x0C).unwrap()[0].value, 753.0);
}

#[test]
fn does_not_accept_an_answer_to_a_different_question() {
    let (mut s, _) = session(&[("010C", "410D32\r\r")]);
    assert!(matches!(s.read(0x0C), Err(Error::Unexpected { .. })));
}

#[test]
fn passes_on_no_data() {
    let (mut s, _) = session(&[("010C", "NO DATA\r\r")]);
    assert!(matches!(
        s.read(0x0C),
        Err(Error::Reply(ReplyError::NoData))
    ));
}

#[test]
fn reads_codes_from_every_control_unit_and_ignores_padding() {
    let (mut s, _) = session(&[("03", "4301030200000000\r4300\r\r"), ("07", "4700\r\r")]);
    assert_eq!(s.trouble_codes(CodeKind::Stored).unwrap(), ["P0302"]);
    assert!(s.trouble_codes(CodeKind::Pending).unwrap().is_empty());
}

#[test]
fn a_truncated_code_list_is_an_error_not_a_clean_bill_of_health() {
    let (mut s, _) = session(&[("03", "43020302\r\r")]);
    assert!(matches!(
        s.trouble_codes(CodeKind::Stored),
        Err(Error::Unexpected { .. })
    ));
}

#[test]
fn combines_monitor_status_from_every_control_unit() {
    let (mut s, _) = session(&[("0101", "410100000000\r410181000000\r\r")]);
    let status = s.monitor_status().unwrap();
    assert!(status.mil_on);
    assert_eq!(status.code_count, 1);
}

#[test]
fn lists_supported_self_tests() {
    let (mut s, sent) = session(&[
        ("0600", "460080000001\r\r"), // 01 and the next page
        ("0620", "462000000001\r\r"),
        ("0640", "464000000001\r\r"),
        ("0660", "466000000001\r\r"),
        ("0680", "468000000001\r\r"),
        ("06A0", "46A078000000\r\r"), // A2 to A5, one per cylinder
    ]);
    let ids: Vec<u8> = s.supported_self_tests().unwrap().into_iter().collect();
    assert_eq!(ids, [0x01, 0xA2, 0xA3, 0xA4, 0xA5]);
    assert_eq!(sent.borrow().len(), 6);
}

#[test]
fn reads_every_result_of_a_self_test() {
    // Two results of 9 bytes each after the 46, then padding.
    let reply = "013\r0:46A20B240001\r1:0000FFFFA20C24\r2:01020003FFFEAA\r\r";
    let (mut s, _) = session(&[("06A2", reply)]);
    let results = s.self_test(0xA2).unwrap();
    let numbers: Vec<_> = results
        .iter()
        .map(|r| (r.test, r.unit, r.value, r.min, r.max))
        .collect();
    assert_eq!(
        numbers,
        [(0x0B, 0x24, 1, 0, 0xFFFF), (0x0C, 0x24, 0x0102, 3, 0xFFFE)]
    );
}

#[test]
fn a_damaged_self_test_reply_is_an_error() {
    let cut_short = "46A20B2400\r\r";
    let other_monitor_inside = "013\r0:46A20B240001\r1:0000FFFFA30C24\r2:01020003FFFEAA\r\r";
    for reply in [cut_short, other_monitor_inside] {
        let (mut s, _) = session(&[("06A2", reply)]);
        assert!(matches!(s.self_test(0xA2), Err(Error::Unexpected { .. })));
    }
}
