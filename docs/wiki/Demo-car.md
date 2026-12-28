# Demo car

The demo car is built into Caruspex. It is a simulated adapter with a simulated car behind it, so every page can be tried
without a car, an adapter or the internet.

## Starting it

- In the app: **Connect**, then **Demo car**.
- From a terminal: `caruspex --demo`, or with the command line tool `caruspex_cli read --demo`.

## What it simulates

- A modern petrol car on CAN that starts, warms up at idle and then repeats a drive: accelerate, cruise, brake, stand.
- An engine and a gearbox control unit with stored and pending faults, freeze frame, readiness and component tests.
- ABS, airbag, instrument cluster and climate control, which only answer over UDS, as in a real car.
- Clearing: the faults go away and the readiness monitors start from zero, just like in reality.
- A truck with five control units on SAE J1939.
- For the KKL and BMW pages there are simulated cars in the port list: an Audi A2, a BMW E46 and a BMW E60.

The car is made up. Its faults and values say nothing about any real model.

## For developers

| Switch | What it does |
|---|---|
| `CARUSPEX_DEMO_ADAPTER=obdlink-mx` or `obdlink-ex` | the demo adapter answers like an OBDLink with its extra networks |
| `CARUSPEX_DEMO_UNPLUG=<seconds>` | pulls the cable after that time, to see what a lost connection looks like |

A real session can be played back in the same way, see [recordings](Reports-and-recordings.md#recordings).

## Vehicle packs

Besides the built-in car, the demo can load a vehicle pack: a JSON file that describes the protocol, the control units, which PIDs and the VIN are answered, manufacturer requests by header, and how values change over time. Values can be fixed, taken from the built-in drive cycle, ramps, lookup curves, steps, sequences, and noise or slosh with a fixed seed. A sequence signal gives its first value the first time it is read and moves on only when it is read again; with `repeat` false it then stays at its last value. A pack whose signals refer to each other in a cycle, or form a chain of more than 16 named signals, is refused when it loads. Events at a fixed time or request count, or by chance (`chance_per_request`, `rate_per_minute` with optional `cooldown_s`, `max_times`, `after_s` and `before_s`), can disconnect, silence a unit or change the stored and pending fault codes. Units and request rules can also mark replies with a bus `collision` (`data_error`, `garbled` or `duplicate`). After a disconnect by a pack event, connecting again with the same pack and seed in the app continues the run, so later events such as a refuel still happen; after a manual disconnect, or with another pack or seed, the run starts again at 0. The same seed repeats a run when the requests arrive at the same demo times and in the same order; `rate_per_minute`, `cooldown_s`, `after_s` and `before_s` go by demo time in seconds, so repeating a run depends on the clock and an event can hit another request on a slower computer (tests use `DemoClock`). Noise depends on the seed and the request count only. Unknown fields are an error that names the field.

Without a pack the demo car behaves as before.

| Switch | What it does |
|---|---|
| `CARUSPEX_DEMO_PACK=<id or path>` | loads a built-in pack or a pack file |
| `CARUSPEX_DEMO_SEED=<number or random>` | sets the seed of a pack run |

The command line accepts `--demo-pack <id or path>` and `--demo-seed <number or random>`. `caruspex_cli pack-from-recording <recording> -o <pack.json>` writes a pack from a recorded session, with multi-frame answers reassembled per control unit and changing values kept as sequences. Unless `--include-vin` is given, the VIN and other values that identify this vehicle (serial numbers, fingerprints, workshop codes and dates, hardware addresses, file paths) are replaced everywhere in the pack, also as hex and over several lines; the summary lists every original, its replacement and how often it was replaced, so the owner can map the pack back. An existing output file is only replaced with `--force`, and the recording itself is never overwritten.

A pack file is checked before it is read into memory (at most 1 MB), and every problem is reported with its place in the file, for example `signals.fuel.then[1].clamp`. A pack with problems is not used. When every problem can be repaired, `--accept-pack-problems` (or `CARUSPEX_DEMO_PACK_ACCEPT_PROBLEMS=1`) runs the repaired pack and lists the repairs; a pack that cannot be repaired, for example one that is not JSON or has no `units`, is refused either way.

Built-in packs: `j1850-pwm-no-vin` (J1850 PWM without a VIN and without 012F, fuel level only at the manufacturer header C410F1), `j1850-vpw` (J1850 VPW with VIN and 012F), `iso9141-no-vin` (ISO 9141-2 without a VIN and with only a few mode 01 PIDs), `can29-two-units` (CAN 29 bit with two units that answer the same request) `refuel-and-disconnect` (a refuel step and a disconnect at a fixed time), `kwp-fast` (KWP2000 fast init), `multi-ecu-legacy` (two units on J1850 VPW whose answers collide) and `intermittent-faults` (fault codes and silence that appear by chance, with a random seed).
