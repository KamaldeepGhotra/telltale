# Supported PIDs: 2021 VW Jetta 1.4L TSI

**Status: supported PIDs confirmed** with our own bitmap queries on 2026-12-29 (`obd-live ble`).
The sensor readings in the "Value seen" table came earlier the same day from Car Scanner ELM OBD2
2.2.64 (iOS). The VIN is deliberately not recorded here.

## Confirmed by the car

Protocol 6 (ISO 15765-4 CAN, 11-bit, 500 kbaud). Adapter reports `ELM327 v2.3`. Two modules answer:

| Module | Supported PIDs |
|---|---|
| Engine | 01 03 04 05 06 07 0B 0C 0D 0E 11 12 13 15 1C 1F 21 2E 2F 30 31 33 34 3C 41 42 43 44 45 46 47 49 4A 4C 51 54 56 62 63 65 67 68 6D 70 8E 9D 9E A4 A6 |
| Second module (probably the transmission) | 01 04 05 0C 0D 11 41 42 43 49 |

When both modules answer a request, the two replies can differ slightly (PID 42 differs by about 0.1 V).

Readiness (`0101`): warning light off, no codes, every supported monitor complete.

## Value seen

| PID | Signal | Reading |
|---|---|---|
| 04 | Calculated load | 20-22 % at idle |
| 05 | Coolant temp | 24 °C, rising to 38 °C in about 3 min |
| 06 | Short-term fuel trim, bank 1 | -1.56 to -2.34 % |
| 07 | Long-term fuel trim, bank 1 | 0 % |
| 0B | Intake manifold pressure | 32-34 kPa at idle |
| 0C | RPM | 745-758 at idle |
| 0D | Speed | 0 km/h (parked) |
| 0E | Timing advance | 1.5-4.5° |
| 11 | Throttle position | about 13 % |
| 15 | O2 sensor 2, bank 1 voltage | 0.75-0.84 V |
| 21 | Distance with MIL on | 0 km |
| 2E | Commanded evaporative purge | 0 % |
| 2F | Fuel level | 77.25 % |
| 30 | Warm-ups since codes cleared | 255 (counter maximum) |
| 31 | Distance since codes cleared | 65535 km (counter maximum) |
| 33 | Barometric pressure | 100 kPa |
| 42 | Control module voltage | 14.84 V, engine running |
| 46 | Ambient air temp | 4 °C |
| 68 | Intake air temp, B1S1 / B1S2 | 12 °C / 6 °C |
| 9D | Engine / vehicle fuel rate | 0.5 / 0.5 g/s at idle (the app's own estimate was 2.47 L/h). Probably too high, see `DECISIONS.md` |
| A4 | Actual gear | 0 while parked |
| A6 | Odometer | works; value not recorded here |
| not identified | Boost pressure sensor A | 99.78 kPa at idle |
| not identified | Fuel rail pressure | 9910 kPa at idle |

Adapter voltage (not a PID, probably `ATRV`): 11 V before engine start, 14.0-14.1 V running.
The adapter reads about 0.8 V lower than PID 42. Over the recorded drive the median gap was 0.80 V with
the engine off (15 comparisons) and 0.82 V with it running (461). The two are read up to a second or so
apart, so single comparisons vary while the voltage is changing. The gap while cranking is not measured.

With the ignition on, engine off, 6-8 hours after the last run: PID 42 read 12.2 V, the adapter 11.4 V.

## Supported, but no value read yet

| PID | Signal |
|---|---|
| 34 | O2 sensor 1 wide-range current / equivalence ratio |
| 3C | Catalyst temp, bank 1 sensor 1 |
| 43 | Absolute load |
| 44 | Commanded equivalence ratio |
| 45, 47, 49, 4A, 4C | Throttle and pedal positions |
| 62, 63 | Actual torque %, reference torque |
| 67 | Coolant temp, sensors A and B |
| 8E | Engine friction torque % |
| 9E | Exhaust flow rate |

Also listed, PID not yet identified: EVAP vapor pressure, long-term secondary O2 trim.

## Self-test results (Mode 06)

Read on 2026-12-31 with the engine running. Offered: 01 02 21 35 3B 3C 3D 41 42 71 81 A2 A3 A4 A5.
A2 to A5 are cylinders 1 to 4. Misfires on this or the last drive: 1, 0, 1, 1. Average of the last ten
drives: 2 each. The results of the other tests have not been read yet.

## Not supported

`0F` intake air temp (use `68`), `10` MAF, `5C` oil temp, `5E` fuel rate in L/h (use `9D`).
`1F` run time was missing from the app's list, but the car does support it.

## Trouble codes

- Standard OBD-II scan: no codes.
- VW-specific scan of the engine module: inactive history including `P0300`, `P0302`, `P0303`, `P0316`
  (misfires), `P2421` (EVAP vent valve) and `P1250` (low fuel). These entries have no dates.
- Consequence: a clean Mode 03/07 result does not prove there is no fault history.

## Adapter over Bluetooth LE

Seen with LightBlue on 2026-12-29. Advertised name `IOS-Vlink`, advertised service `18F0`.
The adapter's serial number is deliberately not recorded.

| Service | Characteristic | Properties |
|---|---|---|
| `18F0` | `2AF0` | Notify, Indicate |
| `18F0` | `2AF1` | Write, Write Without Response |
| `E7810A71-73AE-499D-8C15-FAA9AEF0C3F2` | `BEF8D6C9-9C21-4C9E-B632-BD58C1009F9F` | Read, Write, Write Without Response, Notify, Indicate |
| `180A` (device information) | standard strings | Read |

Bluetooth module: Feasycom FSC-BT826N, hardware 1.2, software `5.4.2,20190819`.

Confirmed: commands written to `2AF1` are answered on `2AF0`. The second service looks like an
alternative single-characteristic channel; it is untested and not needed.

## Recorded drive

`fixtures/2026-12-29-cold-start-drive.txt`: 26 minutes from ignition on, through the engine start and a
drive, to switch-off. No errors until the car stopped answering at the end. The VIN is replaced and the
odometer was never requested. One full round of 18 PIDs plus `ATRV` takes about 2.5 s.

## Still to record

- [x] Supported-PID bitmaps from our own code
- [x] Protocol (`ATDPN`) and adapter version (from the `ATZ` reply)
- [x] BLE service and characteristic UUIDs, with properties
- [x] Which BLE channel answers
- [x] Adapter voltage and PID 42 at the same moment, engine running
- [x] The same comparison with ignition on, engine off
- [x] Readiness (`0101`)
- [x] Mode 06 support
