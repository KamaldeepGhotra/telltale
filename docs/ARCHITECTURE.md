# Architecture

The app learns one car's normal behaviour from its own data and warns when that behaviour changes.
Everything runs on the phone, and the app only ever reads from the car.

```
 Jetta --OBD-II-- Vgate adapter            Simulator (Mac)
                       | BLE                    | TCP 35000 (dev only)
                 +-----v------------------------v-----+
                 |  Swift app: transports + screens   |
                 +-----------------+------------------+
                                   | UniFFI (core/ffi)
                 +-----------------v------------------+
                 |  Rust core                         |
                 |  protocol (allowlist) -> logger    |
                 |        -> SQLite -> scan           |
                 |  (features, baseline, insights)    |
                 +------------------------------------+
```

## Modules

| Module | Job | Does not do |
|---|---|---|
| `transport` | Defines "send a line, receive text until `>`" | Know what a command means |
| `protocol` | ELM327 setup, allowlist, request building, decoding | Store anything |
| `logger` | Trip lifecycle, sampling rules, SQLite writes | Judge the data |
| `scan` | One-time check: asks the car, then judges the answers with fixed rules | Claim a diagnosis |
| `scan::features` | Turn the samples of one drive into a few numbers, saved in `trip_features` | Decide what is abnormal |
| `scan::baseline` | Learn normal for this car, and find drives that moved away from it | Predict when a part fails |
| `scan::insights` | Driving habits and fuel use of the last 30 days | Need a learned normal |
| `ffi` | The small API that Swift can call | Expose raw commands |
| `sim` | Fake ELM327 and car, plus replay of recorded sessions | Ship in the app |

## Data flow for one reading

1. The logger's rules say a signal is due.
2. `protocol` builds the request and passes it through the allowlist.
3. The transport sends it and returns the text reply.
4. `protocol` decodes the reply into a value with a unit.
5. The logger stores the value in SQLite.
6. When Health or Insights opens, `features` measures the new drives, and `baseline` and `insights` judge them.

## Key design choices

**The transport can be swapped.** Everything above it behaves the same with the simulator, a replay or
the real car. Most of the system can therefore be tested without the car.

**One gate for safety.** Every outgoing command passes through a single allowlist in Rust. Unknown
commands are rejected by default. The UI cannot send raw commands.

**The car decides which signals exist.** Supported PIDs are discovered at first connection. A missing
signal hides the feature that needs it instead of causing an error.

**Stop when the engine stops.** The logger ends polling and disconnects, so the car's modules can sleep
and the battery is not drained.

**Trust is separate from learning.** The baseline must pass health checks before insights depend on it.
Standard codes can be clean while manufacturer history is not, so "no codes" is evidence, not proof.
