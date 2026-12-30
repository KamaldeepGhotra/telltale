//! Connects to an adapter, identifies the car and prints live values.
//!
//! Usage: obd-live [address | ble] [number of samples] [--record new-file] [--log file.sqlite]
//!
//! Press Enter while it runs to read trouble codes and misfire counts again.
//! With `--log` it saves the drive to a database instead of printing values.
//! An address reaches the simulator. `ble` reaches the real adapter over Bluetooth.

mod ble;
mod record;

use logger::rules::Rules;
use logger::store::Store;
use logger::{Event, LogError, SystemClock, log_session};
use protocol::decode::{self, SelfTestResult};
use protocol::session::{CodeKind, Error, Session};
use record::Recorder;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use transport::{TcpTransport, Transport, TransportError};

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let options = take_file(&mut args, "--record")
        .and_then(|record| Ok((record, take_file(&mut args, "--log")?)));
    let (recording, database) = match options {
        Ok(files) => files,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    // Git ignores this ending. The database holds the real VIN, so it must never be published.
    if database
        .as_ref()
        .is_some_and(|d| d.extension().is_none_or(|e| e != "sqlite"))
    {
        eprintln!("The --log file name must end in .sqlite");
        return ExitCode::FAILURE;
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
    let connected: Result<Box<dyn Transport>, TransportError> = if address == "ble" {
        ble::BleTransport::connect().map(|t| Box::new(t) as _)
    } else {
        TcpTransport::connect(&address, Duration::from_secs(10)).map(|t| Box::new(t) as _)
    };
    let result = connected
        .map_err(|e| LogError::Car(Error::Transport(e)))
        .and_then(|t| start(t, samples, recording, database));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Failed: {e:?}");
            ExitCode::FAILURE
        }
    }
}

/// Removes an option and its file name from the arguments.
fn take_file(args: &mut Vec<String>, option: &str) -> Result<Option<PathBuf>, String> {
    let Some(i) = args.iter().position(|a| a == option) else {
        return Ok(None);
    };
    if i + 1 == args.len() {
        return Err(format!("{option} needs a file name."));
    }
    let file = args.remove(i + 1);
    args.remove(i);
    Ok(Some(file.into()))
}

fn start(
    mut transport: Box<dyn Transport>,
    samples: usize,
    recording: Option<PathBuf>,
    database: Option<PathBuf>,
) -> Result<(), LogError> {
    if let Some(path) = recording {
        let recorder = Recorder::create(transport, &path)
            .map_err(|e| Error::Transport(TransportError::Io(e)))?;
        println!("Recording to {}", path.display());
        transport = Box::new(recorder);
    }
    match database {
        Some(path) => log(transport, &path),
        None => Ok(run(transport, samples)?),
    }
}

/// Saves one drive to the database. Ends by itself after switch-off.
fn log(transport: Box<dyn Transport>, path: &Path) -> Result<(), LogError> {
    let mut store = Store::open(path)?;
    println!("Logging to {}", path.display());
    let trip = log_session(
        Session::new(transport),
        &mut store,
        &Rules::default(),
        &SystemClock::default(),
        &AtomicBool::new(false),
        |event| {
            if let Event::State(state) = event {
                println!("{state:?}");
            }
        },
    )?;
    let trips = store.trips()?;
    match trips.iter().find(|t| Some(t.id) == trip) {
        None => println!("The engine never ran, so there is no trip."),
        Some(t) => println!(
            "Trip {}: {:.1} min, {:.1} km, {:.2} L",
            t.id,
            (t.end_ts.unwrap_or(t.start_ts) - t.start_ts) / 60.0,
            t.distance_km.unwrap_or(0.0),
            t.fuel_used_l.unwrap_or(0.0)
        ),
    }
    Ok(())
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
