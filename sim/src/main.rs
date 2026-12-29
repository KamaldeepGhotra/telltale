//! Usage: sim [scenario.toml] [speed] [listen address]

use sim::server::{Timing, serve};
use sim::vehicle::Scenario;
use std::error::Error;
use std::net::TcpListener;
use std::time::Duration;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let default_scenario = concat!(env!("CARGO_MANIFEST_DIR"), "/scenarios/normal_commute.toml");
    let path = args.next().unwrap_or(default_scenario.to_string());
    let speed = args.next().map_or(Ok(1.0), |s| s.parse())?;
    // Only this Mac can connect by default. Use 0.0.0.0:35000 to reach it from a real iPhone.
    let address = args.next().unwrap_or("127.0.0.1:35000".to_string());

    let scenario = Scenario::parse(&std::fs::read_to_string(&path)?)?;
    let listener = TcpListener::bind(&address)?;
    println!("Simulating {path} at {speed}x on {address}");
    let reply_delay = Duration::from_millis(20);
    serve(listener, scenario, Timing { speed, reply_delay })?;
    Ok(())
}
