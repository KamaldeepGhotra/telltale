# Decisions

| Date | Decision | Why |
|---|---|---|
| 2026-12-29 | Do not depend on MAF (`10`) | It is not in the car's sensor list |
| 2026-12-29 | Use PID `9D` for fuel rate | It returned 0.5 g/s at idle; `5E` is not listed |
| 2026-12-29 | Base the air-flow check on manifold pressure, RPM and load | All three returned live values |
| 2026-12-29 | Discover PIDs through `01A0` | Useful signals appear to sit above `80`, beyond the original `0160` limit |
| 2026-12-29 | Do not treat "no standard codes" as proof of health | The standard scan was clean, but VW-specific history held past misfires |
| 2026-12-29 | Do not compare raw adapter voltage with fixed limits; calibrate it against PID `42` first | The adapter read about 0.76 V lower than the car's own value. Crank dip is a difference, so a constant offset mostly cancels out |
| 2026-12-29 | Choose the protocol with `ATTP6`, not `ATSP6` | `ATSP` also saves the choice in the adapter's permanent memory, which PLAN.md section 0 forbids. `ATTP` only tries it. The allowlist blocks `ATSP` |
| 2026-12-29 | After a timeout, the connection must be reopened | A late reply could be mistaken for the answer to the next command |
| 2026-12-29 | The simulator shares no code with the protocol crate | A mistake in one then shows up as a mismatch with the other |
| 2026-12-29 | Mac Bluetooth code (`btleplug`) lives in the command-line tool, not in the core | It is for testing in the car. The iPhone app will use CoreBluetooth |
| 2026-12-29 | Recordings replace the VIN before writing, and drop a VIN reply that looks unusual | A leaked VIN cannot be taken back once the repo is public |
| 2026-12-29 | Keep the VIN out of docs and fixtures | It identifies a real car, and the repo may become public |

## Open

**How Rust reaches the Bluetooth transport.** To be decided before Phase 4.

- *Callback:* Rust calls a Swift "send" function and waits for the reply. Simple to read, but it mixes
  threads and async code across the language boundary.
- *Byte pump:* Swift feeds received bytes in and takes bytes to send out. Rust does no I/O, so it is
  easier to test and replay, but it needs an explicit state machine.
- *Recommendation:* byte pump, because replay testing is central to this project.

**Also open:** final app name, fuel price source, units (metric assumed).
