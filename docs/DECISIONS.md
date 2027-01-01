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
| 2026-12-29 | Detect a running engine by RPM above 400, not by voltage | On the recorded drive the adapter read below 13 V in 502 of 619 rounds with the engine running, and PID `42` in 188 |
| 2026-12-29 | Three RPM polls without an answer mean switched off; RPM 0 with answers only pauses the trip | A stop at lights must not split a trip, and one lost reply must not end it |
| 2026-12-29 | Ask for about 10 values per second | One request takes 75-90 ms on the real adapter, so about 12 per second is the limit |
| 2026-12-29 | Calculate a trip's end, distance and fuel from its saved samples | A trip cut off by a crash can then be finished in the same way later |
| 2026-12-29 | Leave a gap of more than 10 s out of distance and fuel | Nothing is known about what happened in between |
| 2026-12-29 | Use `rusqlite` with SQLite built in | The same SQLite version everywhere, and nothing leaves the device |
| 2026-12-29 | Database files must end in `.sqlite`, which Git ignores | They hold the real VIN |
| 2026-12-29 | Swift and Rust exchange plain bytes ("byte pump"); the logger runs on its own thread | Swift never builds a command, so the allowlist stays the only gate. A drive can be tested without Bluetooth, and the existing logger did not need rewriting |
| 2026-12-29 | App database is left out of iCloud backups | It holds the VIN and every trip. The price: deleting the app deletes the trips |
| 2026-12-29 | No route map in the first version | It needs location access and is not needed to log a drive |
| 2026-12-29 | App name Telltale, metric units | Chosen for the first version |
| 2026-12-29 | Store each signal's name once and keep samples in reading order | 30 simulated days (60 trips) take 16 MB instead of 51 MB, with the same content |
| 2026-12-31 | Build a diagnostic scan before the baseline and trends | A car without history can be scanned on the first day |
| 2026-12-31 | Allow Mode `02`, frame `00` only | It reads the engine values saved with a code. It changes nothing |
| 2026-12-31 | Fixed rules judge a scan, in the Rust core | Every finding can be traced to a rule and tested. Nothing leaves the phone |
| 2026-12-31 | A question without an answer is reported as "not tested" | Silence must never look like a good result |
| 2026-12-31 | Do not save a scan that was stopped or lost its connection | Half a scan could look like a clean one |
| 2026-12-31 | Judge fuel mixture and idle only with a warm engine | A cold engine runs differently on purpose |
| 2026-12-31 | Name cars by brand and year from the VIN, never by the VIN | Enough to tell cars apart, and safe to show |
| 2026-12-31 | Keep recording in the background, over Bluetooth only | Without it, opening a map cuts the drive short. Distance comes from the car's speed, so location access is still not needed |
| 2026-12-31 | Read VW fault memory with one exact request, `1902AE`, from the engine, transmission, ABS and airbag | It shows fault history that the standard codes leave out. Neighbouring requests can reset or change a control unit, so nothing else of that kind is allowed |
| 2026-12-31 | Read the fault memory last in a scan | The adapter then talks to one control unit only. The reset at the next connection undoes that |
| 2026-12-31 | Check a drive when it is opened, and do not store the result | Old drives get checked too, and better rules apply to all of them |
| 2026-12-31 | Judge the turbo only on drives, and only when high boost was already asked for in the previous reading | A parked engine asks for no boost, and a turbo needs a moment to respond |
| 2026-12-31 | Log fuel and boost pressure (PIDs `6D`, `70`), both as asked for and as delivered | A difference points to a fault that a single value cannot show |
| 2026-12-31 | Keep the odometer out of samples, exports and recordings | The exact value identifies a car. It is used only for the service list, on the phone |
| 2026-12-31 | Service intervals from [Volkswagen's 2022 US schedule](https://static.nhtsa.gov/odi/tsbs/2021/MC-10190515-0001.pdf), changeable in the app | It names the Jetta. The cabin filter is set to 20,000 miles, as in the [2021 Jetta parts list](https://static.nhtsa.gov/odi/tsbs/2021/MC-10198225-0001.pdf), and not to the 40,000 of 2022. Other markets differ. Tire rotation is not in that schedule |
| 2026-12-31 | Allow the flow-control settings that ABS and airbag need, with fixed values only | A long answer comes in parts, and the adapter must ask for the rest. The settings are gone after a reset |
| 2026-12-31 | A service without a record stays blank and never shows as due | Owners often do not know what was done. A guess would look like a fact |
| 2026-12-31 | Compare a scan only with the one before it, and say "not checked" if this scan could not look | A fault that was not looked for is not repaired |
| 2026-12-31 | The summary counts a finding from a drive if it was on the latest one or on two of the last five | One odd drive can be chance |
| 2026-12-31 | Compare the battery's starting dip only with starts within 5 °C, from 10 starts on | Cold always deepens the dip. Without this, every winter would look like a dying battery |
| 2026-12-31 | Service reminders are notifications planned on the phone | No server is needed. The date for distance comes from the odometer readings of the last three months |
| 2026-12-31 | Show VW's own fault numbers as numbers, such as "VW 17234", and say that their meaning is unknown | The Jetta's engine and transmission send them instead of standard codes. Lists for older cars use the same numbers for other faults, so a guess would mislead |
| 2026-12-31 | Every code is shown in English first, with the code below it | The titles come from two open lists, see `LICENSES-DATA.md`. A mechanic still needs the code |
| 2026-12-31 | Unconfirmed entries are listed in the report but do not change the Health verdict | The control unit itself does not call them faults |
| 2026-12-31 | Wait for the idle to settle before measuring it, and save the single readings | The first real scan called the idle unsteady, and nothing was left to check that with |
| 2026-12-31 | Translate one of VW's own numbers only if a workshop log of the same control unit family shows it | The same fault has another number in another engine computer: a misfire in cylinder 2 is 10592 in the 04E family and 4057 in the 06H family |
| 2026-12-31 | A scan waits for a warm, running engine, and measures the idle again if start-stop switched the engine off | The first scans were cut short by start-stop or done too cold, and a restart looked like a rough idle. A button skips the wait |
| 2027-01-01 | Work out fuel from the exhaust flow (PID `9E`), not from the car's fuel rate (`9D`) | On the evening of 2026-12-31 the gauge fell by 3.1 %, about 1.6 L of a 50 L tank. Exhaust flow gives 1.8 L, manifold pressure 1.8 L and `9D` 5.0 L. `9D` is still used to see when no fuel is injected |
| 2027-01-01 | Exhaust is taken as 15.7 times the fuel | The mixture is read only every 5 s, which is too slow for a changing value. Using it moves the totals by a few percent |
| 2027-01-01 | Fill-ups correct the estimate only if 70 % of the distance was recorded, and only by a factor of 0.7 to 1.4 | Otherwise a forgotten fill-up would spoil every number. The median of the last five tanks is used |
| 2027-01-01 | The fuel price is typed in with a fill-up | No service to ask, and nothing leaves the phone |
| 2027-01-01 | Habits and fuel use are fixed rules in the `scan` crate, without a learned baseline | They need no history, and every number can be checked by hand. Warnings about wear need a baseline and come later |
| 2027-01-01 | Hard acceleration is 8 km/h per second and hard braking 9.7, held for a second | These are the limits Verizon Connect publishes for vehicle fleets (5 and 6 mph per second) |
| 2027-01-01 | Habits never raise a warning. Only a fuel use that rose by 10 % on the same kind of drive does, unless it got 8 °C colder | A habit is not a fault |
| 2027-01-01 | Service moved from its own tab to the Health screen | An iPhone shows five tabs. A sixth would hide two of them behind "More" |
| 2027-01-01 | Drives can start recording by themselves. iOS waits for the known adapter, with a connection request that has no time limit | It works while the app sleeps, costs almost no phone battery and needs no location access |
| 2027-01-01 | After finding a parked car, try every minute for 15 minutes, then every 35 | A drive often starts soon after the phone comes near. After that the adapter must get its 20 to 30 quiet minutes to fall asleep, or it would draw on the car battery. iOS counts the delay, because the app itself may be asleep |
| 2027-01-01 | Do not use Apple's AccessorySetupKit yet | Since iOS 26 only apps that use it are started again after being swiped away. But once declared, Bluetooth stays off until the adapter is paired again that way, which would break the Connect button until then |
| 2027-01-01 | Normal is the median of this car's first 10 good drives and then stays fixed | A rolling average would slowly learn a fault as normal. After a repair, "Learn again" starts over without deleting drives |
| 2027-01-01 | Warn only if 4 of the latest 5 drives are off in the same direction | One odd drive can be chance |
| 2027-01-01 | Limits: 4 points of fuel trim, 10 rpm of idle spread, 0.5 V, 20 % more fuel to warm up | Clearly more than the healthy drives so far differ (about 3 points, 3 rpm, 0.3 V). A noisy normal widens them, up to 2.5 times. Beyond that the drives differ too much to learn from |
| 2027-01-01 | Measure a warm-up in fuel per degree, not in minutes | Burned fuel makes the heat. Minutes would mostly show the traffic |
| 2027-01-01 | Compare a warm-up only with starts within 5 °C, in both coolant and outside temperature | Cold always needs more fuel. The price: each temperature is learned separately |
| 2027-01-01 | Judge the alternator by the highest 10 % of the voltage, on drives of 10 minutes or more | The Jetta lowers the voltage to save fuel. The median of healthy drives ranges from 13.4 to 14.8 V, the top only from 14.6 to 14.9 V |
| 2027-01-01 | Ignore the first 5 s and last 3 s of each stop when measuring the idle | With them, one healthy drive showed a spread of 139 rpm. Without them, all show 3 to 6 |
| 2027-01-01 | Drives with an open trouble code do not count for learning, a normal outside healthy limits is not used, and neither is one that changed between the first and last five drives | A fault should not become normal. One that was there from the start, or began within the first two or three drives, can still be learned if it is small |
| 2027-01-01 | Trips less than 5 minutes apart count as one drive | A lost connection cuts a drive into pieces, and one odd drive must not count five times |
| 2027-01-01 | Show gauges in CarPlay as a Live Activity, not as a widget or a CarPlay app | The app can send it new values during a drive. iOS decides when a widget refreshes, which is too rare for a gauge, and a CarPlay app needs Apple's approval and has fixed layouts. The price: iOS lets it start only while Telltale is on screen |
| 2027-01-01 | The first gauges are coolant and boost, sent every 2 s. Values older than 30 s become a dash | Both are already recorded, so the car gets no extra questions. Boost is manifold pressure minus outside pressure. Torque would need more requests than the adapter has room for, and the Jetta does not offer oil temperature as a standard value |
| 2027-01-01 | The driver picks two of 14 gauges and one of three looks | Two stay readable at a glance. The list follows the dashboard classics, VW's own sport displays (boost, torque, power) and common add-on gauges. Oil pressure, oil temperature and exhaust temperature are missing because the car does not offer them as standard values or we have no confirmed reading |
| 2027-01-01 | Record torque (PID `62`) every second, and load and throttle every 3 s instead of every second | Power and torque are more telling, and no rule uses load or throttle. The total falls from 10.8 to about 10.5 requests per second |
| 2027-01-01 | Warn during the drive, and not only after it, if the coolant is above 112 °C three times in a row or a new trouble code appears | These cannot wait until the drive is over. The heat limit is the one the check after a drive already uses. Each warning comes once per drive |
| 2027-01-01 | A backup is one file that the user saves somewhere. The app sends it nowhere | Deleting the app deletes the drives. The file holds the VIN, and the app says so |
| 2027-01-01 | Restoring checks the file first, replaces everything in one step and keeps the previous data next to it | A wrong or damaged file must not cost any drives. Merging two histories would need rules for duplicates |

## Open

**How exact is the fuel estimate?** It agrees with the fuel gauge, which is coarse. Two full tanks with the
drives in between recorded will tell.
