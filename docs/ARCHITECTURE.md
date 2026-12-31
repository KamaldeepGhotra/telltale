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
                 |        -> SQLite -> features       |
                 |        -> baseline -> insights     |
                 +------------------------------------+
```

## Modules

| Module | Job | Does not do |
|---|---|---|
| `transport` | Defines "send a line, receive text until `>`" | Know what a command means |
| `protocol` | ELM327 setup, allowlist, request building, decoding | Store anything |
| `logger` | Trip lifecycle, sampling rules, SQLite writes | Judge the data |
| `scan` | One-time check: asks the car, then judges the answers with fixed rules | Know a car's history |
| `features` | Turn samples into per-trip and per-start numbers | Decide what is abnormal |
| `baseline` | Learn normal for this car and say if it can be trusted | Write user-facing text |
| `insights` | Find anomalies and trends, rank them, attach evidence | Claim a diagnosis |
| `ffi` | The small API that Swift can call | Expose raw commands |
| `sim` | Fake ELM327 and car, plus replay of recorded sessions | Ship in the app |

## Data flow for one reading

1. The logger's rules say a signal is due.
2. `protocol` builds the request and passes it through the allowlist.
3. The transport sends it and returns the text reply.
4. `protocol` decodes the reply into a value with a unit.
5. The logger stores the value in SQLite.
6. After the trip, `features`, `baseline` and `insights` run on the stored data.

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
