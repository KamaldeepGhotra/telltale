use protocol::decode;
use protocol::reply::{ReplyError, parse};

#[test]
fn parses_a_single_frame() {
    assert_eq!(
        parse("410C0BC4\r\r"),
        Ok(vec![vec![0x41, 0x0C, 0x0B, 0xC4]])
    );
}

#[test]
fn accepts_spaces_and_linefeeds() {
    assert_eq!(
        parse("41 0C 0B C4 \r\n\r\n"),
        Ok(vec![vec![0x41, 0x0C, 0x0B, 0xC4]])
    );
}

#[test]
fn skips_the_searching_notice() {
    let expected = Ok(vec![vec![0x41, 0x05, 0x40]]);
    assert_eq!(parse("SEARCHING...\r410540\r\r"), expected);
    assert_eq!(parse("SEARCHING...410540\r\r"), expected);
}

#[test]
fn keeps_replies_from_two_control_units_apart() {
    assert_eq!(
        parse("4300\r4300\r\r"),
        Ok(vec![vec![0x43, 0], vec![0x43, 0]])
    );
}

#[test]
fn joins_a_multi_frame_reply_and_drops_the_padding() {
    let text = "00A\r0:43040301\r1:03020303AAAAAA\r\r";
    // First frames carry 6 bytes, so a 4-byte one is a damaged reply.
    assert!(matches!(parse(text), Err(ReplyError::Malformed(_))));
    let text = "00A\r0:430403010302\r1:03030420AAAAAA\r\r";
    assert_eq!(
        parse(text),
        Ok(vec![vec![0x43, 4, 3, 1, 3, 2, 3, 3, 4, 0x20]])
    );
}

#[test]
fn rejects_a_multi_frame_reply_with_a_missing_part() {
    let missing_middle = "014\r0:490201334657\r2:41424344454647\r\r";
    let missing_end = "014\r0:490201334657\r1:41424344454647\r\r";
    assert!(matches!(
        parse(missing_middle),
        Err(ReplyError::Malformed(_))
    ));
    assert!(matches!(parse(missing_end), Err(ReplyError::Malformed(_))));
}

#[test]
fn names_each_adapter_error() {
    for (text, error) in [
        ("NO DATA\r\r", ReplyError::NoData),
        (
            "SEARCHING...\rUNABLE TO CONNECT\r\r",
            ReplyError::UnableToConnect,
        ),
        ("STOPPED\r\r", ReplyError::Stopped),
        ("CAN ERROR\r\r", ReplyError::CanError),
        ("BUS INIT: ...ERROR\r\r", ReplyError::BusInit),
        ("?\r\r", ReplyError::UnknownCommand),
    ] {
        assert_eq!(parse(text), Err(error), "{text:?}");
    }
}

#[test]
fn reports_a_refusal_from_the_car() {
    assert_eq!(
        parse("7F0112\r\r"),
        Err(ReplyError::Negative {
            service: 1,
            code: 0x12
        })
    );
}

#[test]
fn rejects_text_that_is_not_data() {
    for text in [
        "",
        "\r\r",
        "000\r",
        "410C0BC4\r<RX ERROR\r",
        "41 0",
        "BUFFER FULL\r",
        "41é\r",
    ] {
        assert!(
            matches!(parse(text), Err(ReplyError::Malformed(_))),
            "{text:?}"
        );
    }
}

#[test]
fn damaged_replies_never_crash_the_parser() {
    // Real replies with random changes. The generator is a fixed sequence, so failures repeat.
    let recording = include_str!("../../../fixtures/2026-12-29-cold-start-drive.txt");
    let replies: Vec<String> = recording
        .lines()
        .take(400)
        .filter_map(|l| l.split('\t').nth(2))
        .map(|r| r.replace("\\r", "\r"))
        .collect();
    let mut seed = 1u32;
    let mut random = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % below
    };
    let noise = b"0123456789ABCDEF:\r\n >?.NO DATA7F";
    for _ in 0..200_000 {
        let mut bytes = replies[random(replies.len())].clone().into_bytes();
        for _ in 0..=random(4) {
            let at = random(bytes.len() + 1);
            match random(3) {
                0 if at < bytes.len() => drop(bytes.remove(at)),
                1 => bytes.truncate(at),
                _ => bytes.insert(at, noise[random(noise.len())]),
            }
        }
        let text = String::from_utf8(bytes).unwrap();
        for message in parse(&text).unwrap_or_default() {
            assert!(!message.is_empty(), "{text:?}");
            if let [_, number, data @ ..] = &message[..] {
                let _ = decode::pid(*number, data);
                let _ = decode::monitor_status(data);
                let _ = decode::self_test(*number, data);
            }
        }
    }
}
