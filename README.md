# Telltale

Telltale reads a 2021 VW Jetta through a Bluetooth OBD-II adapter and records every drive on the phone. The
goal is to learn what is normal for this one car and to notice changes before a warning light comes on.

It also scans a parked car once and reports what looks wrong, without needing any history.

It is a work in progress. The app has recorded a real drive. The scan has only run against the simulator so far.

| Live | A trip | A wear warning | Health |
|---|---|---|---|
| <img src="docs/images/live.png" width="200" alt="Live screen with speed, engine speed, coolant, voltage and fuel trim"> | <img src="docs/images/trip.png" width="200" alt="Trip screen with distance and charts"> | <img src="docs/images/warm-up.png" width="200" alt="Warm-up screen: 42 percent more fuel than normal, with a chart of each drive and the normal range"> | <img src="docs/images/health.png" width="200" alt="Health screen that says what to keep an eye on and why"> |

*Screens show simulated drives. In the last two, the simulated thermostat got stuck open on day 10.*

## How it works

```
 car -- adapter -- Bluetooth --+
                               +-- Swift app -- bytes in / bytes out -- Rust core -- SQLite
 simulated car ---- TCP -------+
```

- **Rust core** (`core/`): talks to the adapter, decides what to ask and when, decodes replies, saves trips.
- **Simulator** (`sim/`): a fake adapter and car. It shares no code with the core, so a mistake in one shows up
  against the other.
- **iPhone app** (`ios/`): carries bytes and draws screens. It cannot build or send a command.

## Safe for the car

- **Read-only.** Every command passes one [allowlist](core/protocol/src/allowlist.rs). Clearing codes,
  controlling parts and writing to the adapter's permanent memory are refused, with a test for each.
- **Lets the car sleep.** Logging stops after three unanswered polls. In 30 simulated days, the longest polling
  after switch-off was under 2 seconds.
- **Private.** There is no server or account. The database stays on the phone and out of iCloud backups.

## What the real car taught us

- **Voltage does not show whether the engine is running.** With the engine on, the adapter read below 13 V in
  502 of 619 rounds, so Telltale uses engine speed.
- **The adapter answers about 12 questions per second.** The sampling rules are built around that.
- **The car's own fuel rate is about 2.8 times too high.** The fuel gauge, the exhaust flow and the manifold
  pressure agree with each other and not with it, so Telltale works out fuel from the exhaust flow.

## The scan

It reads trouble codes, the fault memory of a VW's engine, transmission, ABS and airbag, the engine values saved with codes, and the car's own self-test results with their
limits. Then it measures at idle and at 2500 rpm. Fixed rules turn this into findings, each with its evidence,
possible causes and what to check first. Whatever could not be tested is listed as not tested.

Every recorded drive is checked in the same way: temperature, charging, fuel mixture, fuel pressure, turbo and gaps
in the recording. A service list uses the car's own odometer to show what is due
and can send reminders. The Health screen sums everything up, and each scan is compared with the one before.

Drives can record by themselves: iOS waits for the adapter and wakes the app when the car is near.

The Insights screen shows fuel use, idling, short cold drives and hard driving over the last 30 days. Fill-ups
typed in at the pump correct the fuel estimate.

It also learns what is normal for this one car from its first 10 good drives: fuel trim, idle, charging and warm-up.
If 4 of the latest 5 drives have moved away from that in the same direction, it says so, with the numbers, what can
cause it and what to check first. These are plain statistics, so every warning can be traced. In simulated weeks of
driving, twice a day:

| Simulated fault, from day 10 | Found after |
|---|---|
| Thermostat stuck open, 40 % slower warm-up at once | 1 day |
| Air leak, growing to +12 % fuel trim over 3 weeks | 8 to 10 days |
| Idle that slowly begins to hunt, up to 40 rpm in 3 weeks | 8 to 10 days |
| None: 90 days from 15 °C down to -15 °C | no false alarm in 5 runs |

Each row was run five times with other variations between drives, about as large as on the real Jetta, and one odd
drive in ten. A failing alternator is tested only with made-up values. Simulated faults are simpler than real ones.
This shows that the logic works, not how early a real fault is found.

More in [DECISIONS.md](docs/DECISIONS.md), [ARCHITECTURE.md](docs/ARCHITECTURE.md) and
[SUPPORTED_PIDS.md](docs/SUPPORTED_PIDS.md).

## Try it without a car

With Rust installed, from `core/`:

```sh
cargo test --workspace

# In one terminal: a simulated car, 60 times faster than real time
cargo run -p sim -- ../sim/scenarios/normal_commute.toml 60
# In another: watch it live
cargo run -p cli --bin obd-live

# Or scan a simulated car with several faults
cargo run -p sim -- ../sim/scenarios/worn_car.toml
cargo run -p cli --bin obd-live -- --scan report.sqlite

# Or fill a database with 30 days of driving
cargo run -p cli --bin fast-forward -- 30 month.sqlite
```

For the app you need a Mac with Apple silicon, Xcode, [XcodeGen](https://github.com/yonaskolb/XcodeGen) and the
Rust targets `aarch64-apple-ios` and `aarch64-apple-ios-sim`:

```sh
tools/build-xcframework.sh
open ios/Telltale.xcodeproj
```

## Tests

- Every decoder, and every forbidden command.
- The whole logger against the simulator, and against a recorded 26-minute real drive.
- Every scan rule, and whole scans: the worn car gets each expected finding, the healthy one no warnings.
- Faults that grow over simulated weeks are found within a fixed number of days, and a healthy winter raises nothing.
- 200,000 randomly damaged replies, none of which may crash the parser.
- The app with a fake adapter: a normal drive, a lost connection and an early stop.
