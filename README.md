# Telltale

Telltale is an iPhone app that learns how one car normally behaves and points out changes before a warning light
comes on. It reads a 2021 VW Jetta through a Bluetooth OBD-II adapter. The logic is a Rust core with a SwiftUI app on
top, and everything stays on the phone.

| Live | A trip | A wear warning | Health |
|---|---|---|---|
| <img src="docs/images/live.png" width="200" alt="Live screen with speed, engine speed, coolant, voltage and fuel trim"> | <img src="docs/images/trip.png" width="200" alt="Trip screen with distance and charts"> | <img src="docs/images/warm-up.png" width="200" alt="Warm-up screen: 42 percent more fuel than normal, with a chart of each drive and the normal range"> | <img src="docs/images/health.png" width="200" alt="Health screen that says what to keep an eye on and why"> |

*Screens show simulated drives. In the last two, the simulated thermostat got stuck open on day 10.*

It records each drive, scans the parked car for faults, and compares new drives with the car's own history. Every
warning shows its numbers, what can cause it and what to check first.

While driving, two gauges of your choice show on the lock screen and are built to show in CarPlay, which is not tested
in a car yet. An overheating engine or a new trouble code raises a warning at once.

**Status, 1 January 2027:** the app has recorded four drives and run five scans on the real Jetta. It needs about 15
drives before it can judge wear, so those warnings have only been tested in simulation. Recording that starts by itself
is built but not yet proven on the road.

## How it works

```
 car -- adapter -- Bluetooth --+
                               +-- Swift app -- bytes in / bytes out -- Rust core -- SQLite
 simulated car ---- TCP -------+
```

- **Rust core** (`core/`): decides what to ask and when, decodes the replies, saves drives and judges them.
- **Simulator** (`sim/`): a fake adapter and car. It shares no code with the core, so a mistake in one shows up
  against the other.
- **iPhone app** (`ios/`): carries bytes and draws screens. It cannot build or send a command of its own.

Because the core only sees bytes, the same code runs against the real car, the simulator and a recorded drive.

## Safe for the car

- **Read-only.** Every command passes one [allowlist](core/protocol/src/allowlist.rs), and anything unknown is refused.
  Clearing codes, controlling parts and writing to the adapter's permanent memory each have a test that proves it.
- **Lets the car sleep.** Logging stops after three unanswered polls. In 30 simulated days, the longest polling
  after switch-off was under 2 seconds.
- **Private.** There is no server or account. The database stays on the phone and out of iCloud backups.

## Learning what is normal

The first 10 good drives set the normal for fuel trim, idle, charging and warm-up. Telltale warns when 4 of the latest
5 drives have moved away from it in the same direction. Normal then stays fixed, because a rolling average would slowly
learn a fault as normal. The method is medians and typical deviation, so each warning can be checked by hand.

In simulated weeks with two drives a day:

| Simulated fault, from day 10 | Found after |
|---|---|
| Thermostat stuck open, 40 % slower warm-up at once | 1 day |
| Air leak, growing to +12 % fuel trim over 3 weeks | 8 to 10 days |
| Idle that slowly begins to hunt, up to 40 rpm in 3 weeks | 8 to 10 days |
| None: 90 days from 15 °C down to -15 °C | no false alarm in 5 runs |

Each row was run five times with different variation between drives, about as large as on the real Jetta, and one odd
drive in ten. A failing alternator is tested only with made-up values. Simulated faults are simpler than real ones, so
these figures test the logic and do not predict how early a real fault would be found.

## What the real car taught us

- **Voltage does not show whether the engine is running.** With the engine on, the adapter read below 13 V in
  502 of 619 rounds, so Telltale uses engine speed.
- **The adapter answers about 12 questions per second.** The sampling rules are built around that.
- **The car's own fuel rate is about 2.8 times too high.** The fuel gauge, the exhaust flow and the manifold
  pressure agree with each other and not with it, so Telltale works out fuel from the exhaust flow.
- **The car lowers its charging voltage to save fuel.** The typical value on healthy drives ranges from 13.4 to 14.8 V,
  so Telltale judges the alternator by the highest 10 %.

## What else it does

- **Scan:** reads trouble codes, the values saved with them, the car's self-tests, and VW's own fault memory in the
  engine, transmission, ABS and airbag. It also measures at idle and at 2500 rpm. Whatever could not be tested is
  listed as not tested, and each scan is compared with the one before.
- **Drive check:** looks at temperature, charging, fuel mixture, fuel pressure, turbo and gaps in the recording.
- **Insights:** fuel use, idling, short cold drives and hard driving over 30 days. Fill-ups typed in at the pump
  correct the fuel estimate.
- **Service list:** uses the car's odometer to show what is due, and can send reminders.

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

247 Rust tests and 18 app tests cover:

- Every decoder, and every forbidden command.
- The whole logger against the simulator, and against a recorded 26-minute real drive.
- Every scan rule, and whole scans: the worn car gets each expected finding, the healthy one no warnings.
- Faults that grow over simulated weeks, which must be found within a fixed number of days. A healthy winter must raise
  nothing.
- 200,000 randomly damaged replies, none of which may crash the parser.
- The app with a fake adapter: a normal drive, a lost connection and an early stop.

## More

- [DECISIONS.md](docs/DECISIONS.md): each design choice, with the reason.
- [ARCHITECTURE.md](docs/ARCHITECTURE.md): the modules and how data flows through them.
- [SUPPORTED_PIDS.md](docs/SUPPORTED_PIDS.md): what this Jetta reports, as measured.
