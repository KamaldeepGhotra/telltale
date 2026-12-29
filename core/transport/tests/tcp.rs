use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;
use transport::{TcpTransport, Transport, TransportError};

/// Starts a one-connection server that runs `script` and returns its address.
fn server(script: impl FnOnce(std::net::TcpStream) + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    thread::spawn(move || script(listener.accept().unwrap().0));
    addr
}

fn read_line(stream: &mut std::net::TcpStream) -> String {
    let mut line = Vec::new();
    let mut byte = [0];
    while stream.read_exact(&mut byte).is_ok() && byte[0] != b'\r' {
        line.push(byte[0]);
    }
    String::from_utf8(line).unwrap()
}

#[test]
fn joins_a_reply_that_arrives_in_pieces() {
    let addr = server(|mut s| {
        assert_eq!(read_line(&mut s), "ATRV");
        s.write_all(b"12.").unwrap();
        thread::sleep(Duration::from_millis(30));
        s.write_all(b"4V\r\r>").unwrap();
    });
    let mut t = TcpTransport::connect(&addr, Duration::from_secs(2)).unwrap();
    assert_eq!(t.request("ATRV").unwrap(), "12.4V\r\r");
}

#[test]
fn a_late_reply_is_never_returned_for_the_next_command() {
    let addr = server(|mut s| {
        read_line(&mut s);
        thread::sleep(Duration::from_millis(150));
        let _ = s.write_all(b"LATE\r>");
        thread::sleep(Duration::from_millis(300));
    });
    let mut t = TcpTransport::connect(&addr, Duration::from_millis(50)).unwrap();
    assert!(matches!(t.request("010C"), Err(TransportError::Timeout)));
    thread::sleep(Duration::from_millis(150));
    assert!(matches!(t.request("010D"), Err(TransportError::Closed)));
}

#[test]
fn reports_a_closed_connection() {
    let addr = server(|mut s| {
        read_line(&mut s);
    });
    let mut t = TcpTransport::connect(&addr, Duration::from_secs(2)).unwrap();
    assert!(matches!(t.request("010C"), Err(TransportError::Closed)));
}
