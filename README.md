# Telltale

Telltale reads a 2021 VW Jetta through a Bluetooth OBD-II adapter and records every drive on the phone. The
goal is to learn what is normal for this one car and to notice changes before a warning light comes on.

It is a work in progress. Recording works in the simulator and on a recorded real drive. Learning the car's
normal behaviour is the next step.

| Live | A trip |
|---|---|
| <img src="docs/images/live.png" width="260" alt="Live screen with speed, engine speed, coolant, voltage and fuel trim"> | <img src="docs/images/trip.png" width="260" alt="Trip screen with distance and charts"> |

*Screens show simulated drives.*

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
- **The car's own fuel rate looks about twice too high.** Totals are marked as unverified, and a second signal
  is now recorded to check it.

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
- 200,000 randomly damaged replies, none of which may crash the parser.
- The app with a fake adapter: a normal drive, a lost connection and an early stop.
