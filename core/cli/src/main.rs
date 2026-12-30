//! Connects to an adapter, identifies the car and prints live values.
//!
//! Usage: obd-live [address | ble] [number of samples] [--record new-file]
//!
//! Press Enter while it runs to read trouble codes and misfire counts again.
//! An address reaches the simulator. `ble` reaches the real adapter over Bluetooth.

mod ble;
mod record;

use protocol::decode::{self, SelfTestResult};
use protocol::session::{CodeKind, Error, Session};
use record::Recorder;
use std::fmt::Debug;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use transport::{TcpTransport, Transport, TransportError};

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut recording = None;
    if let Some(i) = args.iter().position(|a| a == "--record") {
        if i + 1 == args.len() {
            eprintln!("--record needs a file name.");
            return ExitCode::FAILURE;
        }
        recording = Some(PathBuf::from(args.remove(i + 1)));
        args.remove(i);
    }
    let mut args = args.into_iter();
    let address = args.next().unwrap_or("127.0.0.1:35000".to_string());
    let samples = match args.next().map(|n| n.parse::<usize>()) {
        None => usize::MAX,
        Some(Ok(n)) => n,
        Some(Err(_)) => {
            eprintln!("The number of samples must be a whole number.");
            return ExitCode::FAILURE;
        }
    };
    let result = if address == "ble" {
        ble::BleTransport::connect()
            .map_err(Error::Transport)
            .and_then(|t| start(t, samples, recording))
    } else {
        TcpTransport::connect(&address, Duration::from_secs(10))
            .map_err(Error::Transport)
            .and_then(|t| start(t, samples, recording))
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Failed: {e:?}");
            ExitCode::FAILURE
        }
    }
}

fn start(
    transport: impl Transport,
    samples: usize,
    recording: Option<PathBuf>,
) -> Result<(), Error> {
    match recording {
        None => run(transport, samples),
        Some(path) => {
            let recorder = Recorder::create(transport, &path)
                .map_err(|e| Error::Transport(TransportError::Io(e)))?;
            println!("Recording to {}", path.display());
            run(recorder, samples)
        }
    }
}

fn run(transport: impl Transport, samples: usize) -> Result<(), Error> {
    let mut car = Session::new(transport);
    let adapter = car.initialize()?;
    println!(
        "Adapter   {} (protocol {})",
        adapter.version, adapter.protocol
    );
    let supported = car.supported_pids()?;
    let list: Vec<String> = supported.iter().map(|p| format!("{p:02X}")).collect();
    println!("PIDs      {}", list.join(" "));
    show("VIN", car.vin())?;
    check_health(&mut car)?;

    let readable: Vec<u8> = supported
        .into_iter()
        .filter(|p| decode::is_known(*p))
        .collect();
    let enter = watch_for_enter();
    println!("\nPress Enter to read codes and misfire counts again. Only do this while parked.");
    for sample in 0..samples {
        if sample > 0 {
            thread::sleep(Duration::from_secs(1));
        }
        if enter.try_iter().count() > 0 {
            println!();
            check_health(&mut car)?;
        }
        println!(
            "\n{:<30}{:>10.1} V",
            "adapter voltage",
            car.adapter_voltage()?
        );
        let mut silent = true;
        for pid in &readable {
            let result = car.read(*pid);
            silent &= result.is_err();
            match result {
                Ok(readings) => {
                    for r in readings {
                        println!("{:<30}{:>10.1} {}", r.signal, r.value, r.unit);
                    }
                }
                Err(Error::Transport(e)) => return Err(Error::Transport(e)),
                Err(e) => println!("PID {pid:02X}: {e:?}"),
            }
        }
        if silent {
            println!("The car stopped answering. It is probably switched off.");
            break;
        }
    }
    Ok(())
}

/// Reading the keyboard waits until something is typed, so it needs its own thread.
fn watch_for_enter() -> mpsc::Receiver<()> {
    let (pressed, enter) = mpsc::channel();
    thread::spawn(move || {
        for line in std::io::stdin().lines() {
            if line.is_err() || pressed.send(()).is_err() {
                break;
            }
        }
    });
    enter
}

/// Trouble codes, self-test status and misfire counts.
fn check_health<T: Transport>(car: &mut Session<T>) -> Result<(), Error> {
    show("Stored", car.trouble_codes(CodeKind::Stored))?;
    show("Pending", car.trouble_codes(CodeKind::Pending))?;
    show("Monitors", car.monitor_status())?;

    let tests = match car.supported_self_tests() {
        Ok(tests) => tests,
        other => return show("Tests", other),
    };
    let list: Vec<String> = tests.iter().map(|t| format!("{t:02X}")).collect();
    println!("Tests     {}", list.join(" "));
    for cylinder in 1..=4 {
        let test = 0xA1 + cylinder;
        if !tests.contains(&test) {
            println!("Cylinder {cylinder}: this car does not offer misfire counts");
            continue;
        }
        match car.self_test(test) {
            Ok(results) => {
                for r in results {
                    println!("Cylinder {cylinder}: {}", describe(&r));
                }
            }
            other => show(&format!("Cylinder {cylinder}: "), other)?,
        }
    }
    Ok(())
}

/// Names the two standard misfire results. Anything else is shown as raw numbers.
fn describe(r: &SelfTestResult) -> String {
    const COUNT: u8 = 0x24;
    match (r.test, r.unit) {
        (0x0B, COUNT) => format!("{} misfires, average of last ten drives", r.value),
        (0x0C, COUNT) => format!("{} misfires, this or last drive", r.value),
        _ => format!("{r:02X?}"),
    }
}

/// Prints an answer. A question the car does not answer is worth noting, but only a lost
/// connection ends the session.
fn show<T: Debug>(label: &str, answer: Result<T, Error>) -> Result<(), Error> {
    match answer {
        Err(Error::Transport(e)) => return Err(Error::Transport(e)),
        Err(e) => println!("{label:<10}{e:?}"),
        Ok(value) => println!("{label:<10}{value:?}"),
    }
    Ok(())
}
