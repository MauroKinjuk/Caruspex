# Non-SAE fuel level sources: reference

> **Destination:** this document, or a close version of it, is intended to be checked into `docs/` under a filename without a date, for example `docs/non-sae-fuel-sources.md`.

## 0. Overview

Newer vehicles on the CAN bus have a standard way to report the fuel level: SAE J1979 PID `012F` ("Fuel tank level", `A*100/255` %). Most of those vehicles already linearize that value in the instrument cluster or PCM, so a change of 1 % means about the same amount of fuel anywhere in the tank (see [Linearization](#linearization)).

Non-CAN vehicles, and vehicles that do not answer `012F`, need help. This document lists the other ways to get the fuel level (manufacturer Mode 21/22 commands that report percent, litres, or a raw sender value) and how to identify which one works on a given vehicle.

**End state:** every vehicle with a usable fuel source ends up with **both litres left and % left**, either directly from the vehicle or calculated from the tank size and the value the vehicle provides.

**Tank size:** we **always need the tank size** to provide both litres and %, **unless** the vehicle returns both a litres PID and a % PID. In that case, compute the tank size as `litres / (% / 100)` (when the % is in a reliable range, neither zero nor pegged at the top or bottom) and **store it** on the vehicle record. So the usual case asks for, or already has, the tank size; only the vehicles that answer both litres and % supply it themselves.

**Selection principle:** the fuel source is chosen **primarily from what answers when the vehicle is fingerprinted live**, not from a lookup by model of what a spec sheet says the vehicle should do. The OBDb listings below say which commands are worth probing and what they mean; whether a command answers on the car in front of us is decided by probing it.

**Default policy:** an unambiguous match (no collision, or a collision resolved automatically) is selected and used by default without asking the user. The Garage lets the owner override the selected source later. The user is asked only when two plausible readings remain.

**When this runs:** this whole discovery process runs **only when a vehicle is added to the Garage**. The result (the fuel source, the tank size, and the lookup table) can be changed in the Garage afterwards.

Redundancy rule: if a vehicle already reports fuel as % or in litres, use that and ignore its raw sender signal. Those redundant raw-sender signals are listed in [Appendix A](#appendix-a--interesting--redundant-data).

Basis: the OBDb signal-set dump of 643 OBDb repositories (185,812 signal rows). It has no protocol field, so the protocol of each pair is inferred from the header form: 3 hex digits = 11-bit CAN, 8 hex digits = 29-bit CAN, empty = no header recorded. Fuel-level rows were selected by name (tank fuel level, remaining fuel, fuel volume, fuel gauge volume, fuel input, fuel meter, tank fill level diagnostic reference value), leaving out pressure, temperature, consumption, rate, range, trim, injection, additive, water, resistance, and memorized or minimum fuel level. Standard `012F` is excluded. This gives **55 non-SAE `(header, command)` pairs**. One of them, Renault/Dacia `22281B @ 7E0` ("Fuel level, low"), is a low-fuel warning flag rather than a continuous level, so it is not used as a fuel-level source and is left out of the sections below. That leaves **54 continuous pairs**.

| Section | Pairs | Content |
|---|---:|---|
| 2A | 15 (+1 legacy) | Unambiguous, reports %: 15 OBDb pairs, plus the 1999 Ford E-350 `2216C1 @ C410F1` |
| 2B | 24 | Unambiguous, litres, and the same repos also list a % PID (pull both; compute and store the tank size) |
| 2C | 18 | Unambiguous, litres only (17 of these pairs also appear in 2B for their repos that list %) |
| 3 | 1 | Raw voltage sender, special case: Nissan X-Trail `221114 @ 18DA18F1` |
| 4 | 4 | Collisions resolved automatically |
| 5 | 5 (+legacy) | Collisions sometimes resolved, otherwise user confirms |
| Appendix A | 5 | Redundant raw sender signals (1 shared with Section 3) |

## 1. Protocol-first live fingerprinting

This process runs **only when a vehicle is added to the Garage**. Afterwards, the fuel source, the tank size, and the lookup table can be changed in the Garage.

**Tank size:** unless the vehicle answers both a litres PID and a % PID, the tank size is needed to give both litres and %. When both answer, compute the tank size from them (`litres / (% / 100)`, with % in a reliable non-zero, non-pegged range) and store it on the vehicle record.

Order:

1. Read the **active OBD protocol** and drop every candidate whose header cannot be sent on it (table below).
2. If the active protocol is **CAN** (ISO 15765-4, 11-bit or 29-bit) and standard **`012F`** answers, use `012F` as-is. If a litres PID also answers, use both, as in 2B, and compute and store the tank size from the two readings. This is the common case for modern CAN vehicles. CAN became mandatory for US OBD-II in model year 2008, and European vehicles also moved to CAN around 2008. There is no confirmed model year after which every CAN vehicle answers `012F`: the OBDb dump mostly lists manufacturer signals and does not record whether a vehicle answers standard `012F`, so the live probe decides. If a CAN vehicle does not answer `012F`, continue with step 5.
3. For **other (non-CAN) protocols**, fuel readings are less reliably linear, so set up an interpolation lookup table `fuel_level` to record a linearization curve for whichever fuel source is selected. It defaults to a 2-point 1:1 identity table spanning the source's full input range, which is functionally the same as no curve for every valid reading, with a trivial lookup.
4. On those non-CAN protocols, first check if **`012F`** answers. If so, use `012F` with the interpolation table, through Caruspex's standard-value stand-in (`StandIn { pid: 0x2F, always: true, ... }` in `app/src-tauri/src/worker/own_values.rs`). A separate derived value reads the vehicle's original `[012F]` and computes `INTERP([012F]:'fuel_level')`, with the default table `[[0,0],[100,100]]` because `[012F]` is already decoded as a percentage. The stand-in delivers that result as standard `012F`, even though the car answers `012F` itself. The original reading is not overwritten, so the equation does not read its own output. If a litres PID also answers, use both, as in 2B, and compute and store the tank size from the two readings.
5. Probe **Section 2**: 2A (% pairs, including Ford `2216C1 @ C410F1` on J1850 PWM), 2B and 2C (litres pairs). If a % PID and a litres PID both answer, use both, compute the tank size from them, and store it on the vehicle record. If exactly one stable, plausible % source answers, select it; the tank size is then needed to give litres. If several answers in the same unit disagree, treat it as ambiguous.
6. If no % answers, use **Section 2C** litres. Select it; the tank size is needed so % can be calculated. If the only % source is a Section 4/5 candidate, run that candidate's checks first.
7. If an answering candidate is in **Section 4 or 5**, run its checks: reply layout or responding ECU, marker PIDs, companion fuel PID, then physical sanity bounds. If one answer remains, select it.
8. If nothing else answers, try the **Section 3** raw voltage sender (Nissan X-Trail `221114 @ 18DA18F1`), and use it with its lookup table **only if it actually answers**. Some vehicles do not respond to any fuel PID; for example, black-box testing on a 2000 Acura TL (ISO 9141-2) found no fuel level over OBD-II. In that case, report that no fuel source was found.
9. **Last resort only:** if still unresolved, ask: *"we see two possible fuel readings for this vehicle, click on the one that is correct."*

Appendix A signals are outside this flow; they are only a fallback if every preferred PID of that vehicle fails.

| Protocol (ELM id) | Headers that can be sent | Effect on fuel candidates |
|---|---|---|
| J1850 PWM (1) | `616AF1`, `C410F1`, `C418F1`, `C428F1`, `C440F1`, `C458F1`, `C460F1`, `C490F1`, `C498F1` | All CAN-header candidates are out. Only documented PWM fuel source: Ford `2216C1` at `C410F1`. |
| J1850 VPW (2) | `686AF1`, `6C10F1`, `6C18F1`, `6C28F1`, `6C40F1`, `6C58F1`, `6C60F1`, `6C98F1` | All CAN-header candidates are out. No OBDb fuel row has a VPW header. GM `2212C5` and Chrysler `21A2`/`228126` are known from Torque/ScanGauge lists without a header; unconfirmed, user confirms. |
| ISO 9141-2 (3) | `686AF1`, `6810F1`, `6818F1`, `6828F1` | All CAN-header candidates are out. No OBDb fuel row has an ISO 9141 header. |
| KWP2000 (4, 5) | `C233F1`, `C133F1`, `81xxF1`, `80xxF1`, `82xxF1` | All CAN-header candidates are out. No OBDb fuel row has a KWP header. |
| 11-bit CAN (6, 8) | 3-digit ids (`7E0`, `7C0`, `743`, `7DF`, `720`, ...) | 29-bit-only candidates are out. |
| 29-bit CAN (7, 9) | 8-digit ids (`14DA11F1`, `18DAxxF1`, `17FC00F1`) | 11-bit candidates are out. 82 repos list both 11-bit and 29-bit headers, so the active protocol decides what can be sent. |

~~~mermaid
flowchart TD
  S[Adding a vehicle to the Garage:<br/>fuel source needed] --> P{Active OBD protocol}
  P -- J1850 PWM --> PWM[Legacy headers only<br/>Ford 2216C1 at C410F1]
  P -- J1850 VPW --> VPW[Legacy headers only<br/>GM/Chrysler candidates, user confirms]
  P -- ISO 9141-2 / KWP2000 --> ISO[Legacy headers only<br/>No OBDb fuel row]
  P -- 11-bit CAN --> C11[11-bit header pairs only]
  P -- 29-bit CAN --> C29[29-bit header pairs only]
  PWM --> L
  VPW --> L
  ISO --> L
  C11 --> F
  C29 --> F
  F{CAN: 012F answering?} -- yes --> SAE[Use 012F as-is<br/>Also use litres if available: 2B<br/>Both: compute and store tank size]
  L[Set up linearization table<br/>Default 1:1] --> LF{Non-CAN: 012F answering?}
  LF -- yes --> SAEL[INTERP of original 012F<br/>Deliver result as 012F stand-in<br/>Also use litres if available: 2B<br/>Both: compute and store tank size]
  F -- no --> A1{2A: unambiguous % answers?}
  LF -- no --> A1
  A1 -- one stable answer --> A1L{Unambiguous litres also answer?}
  A1L -- yes --> BOTH[2B: use both % and litres<br/>Compute and store tank size]
  A1L -- no --> OK[Select by default<br/>Tank size needed for the other unit<br/>Garage override]
  A1 -- several disagree --> U
  A1 -- no --> A2{Unambiguous litres answer?}
  A2 -- one stable answer --> OKI[Select by default<br/>Tank size to compute %]
  A2 -- several disagree --> U
  A2 -- no --> B{Section 4/5 collision candidate answers?}
  B -- yes --> T{Resolved by layout, responder,<br/>marker, companion, or physical bounds?}
  T -- yes --> OK
  T -- no --> U[Last resort: user picks the correct reading]
  B -- no --> R{Section 3 raw voltage<br/>sender answers?}
  R -- yes --> OKR[Select by default<br/>V to V lookup table, then convert to %<br/>Tank size needed for litres]
  R -- no --> N[No fuel source found]
~~~

## 2. Unambiguous fuel sources (no collisions)

These sources have no collision: each answering command has one meaning. The tank size is normally needed to provide both litres and %, **unless** the vehicle provides both a litres PID and a % PID. The 2B rows list both PIDs to pull; for those vehicles the tank size can be computed from the two readings (`litres / (% / 100)`, when the % is in a reliable non-zero, non-pegged range) and stored on the vehicle record.

### 2A. Percent (15 OBDb pairs + 1 legacy)

Each pair is only ever a tank fuel level in % with one consistent scale. If it answers, select it as a `012F` stand-in. Litres are then `% * tankLitres / 100`, so the tank size is needed.

The **Default identity** column gives the 2-point identity table for the value that `INTERP()` receives (see [Linearization](#linearization)). "raw A" means the table is applied to the raw byte before the formula scales it.

| Pair | Bus | Makes (rows) | OBDb formula | Default identity |
|---|---|---|---|---|
| `22F42F @ 7E0` | 11-bit CAN | 16 makes (132) | `A*100/255 %` or `A*20/51 %` | raw A: `[[0,0],[255,255]]` |
| `22F42F @ 18DA10F1` | 29-bit CAN | Honda (1) | `A*100/255 %` | raw A |
| `2216C1 @ 7E0` | 11-bit CAN | Ford 31, Mazda 5, Land Rover 5, Jaguar 3, Lincoln 2 (46) | `INT16*0.0030518509` cap 200 %, or `INT16*200/65535` cap 100 % | **16-bit raw: `[[0,0],[65535,65535]]`** |
| `2216C1 @ C410F1` | J1850 PWM | 1999 Ford E-350 (legacy, not an OBDb row) | 16-bit, scaled to % | **16-bit raw: `[[0,0],[65535,65535]]`** |
| `226185 @ 720` | 11-bit CAN | Ford 31, Lincoln 3, Mazda 1 (35 rows, 33 repos) | `A*100/255 %` | raw A |
| `22002F @ 7E0` | 11-bit CAN | GM brands, Great Wall, Holden, Subaru, Scion, Toyota (65) | `A*100/255 %` | raw A |
| `2212C5 @ 7E0` | 11-bit CAN | Great Wall (2) | `A*100/255 %` | raw A |
| `220227 @ 7E0` | 11-bit CAN | Chrysler group (20) | `A*100/255 %` | raw A |
| `22A043 @ 7E0` | 11-bit CAN | Chrysler group (15) | `A %` | raw A |
| `21A3 @ 6A0` | 11-bit CAN | Mitsubishi (9) | `MAX(MIN(C-16:100):0) %` | raw C: `[[0,0],[255,255]]` |
| `2100 @ (empty)` | unrecorded | Suzuki Splash (1) | byte `BA` % | raw BA |
| `221F2F @ 700` | 11-bit CAN | Toyota 32, Lexus 9, Scion 3 (44) | `A*100/255 %` | raw A |
| `221008 @ 7E0` | 11-bit CAN | VAG group (34) | `A %` | raw A |
| `222881 @ 7E0` | 11-bit CAN | Renault 5, Dacia 3 (8) | `INT16*100/65535 %` | **16-bit raw: `[[0,0],[65535,65535]]`** |
| `22DBA8 @ 752` | 11-bit CAN | Peugeot (1) | `MIN(A:100) %` | raw A |
| `222516 @ 18DA10F1` | 29-bit CAN | Honda Civic (1) | `MIN(AD:100) %` | raw AD |

**1999 Ford E-350 (`2216C1 @ C410F1`):** nothing conflicts with this command, and it is a % reading with odd scaling, so it is treated like the other non-CAN % sources: it gets the default 1:1 linearization table because the vehicle is non-CAN. Black-box testing on this van shows it does not answer `012F` and has no other fuel % or litres PID. Its `2216C1` reading is strongly non-linear: it reads about 75 % when the tank is half full, and near 10 % the displayed percentage falls about 3 times as fast as early in the tank. This is the case that most benefits from adding points to the lookup table. Litres need the tank size.

### 2B. Litres + % both available: pull both (24 pairs, 123 repos)

For every repo here, the same repo lists this litres pair **and** a fuel % PID; the "% PID in the same repos" column lists both PIDs to pull. Report % from the % PID and litres from the litres PID. These are the vehicles that supply the tank size themselves: compute it as `litres / (% / 100)`, when the level is steady and the % is in a reliable non-zero, non-pegged range, and store it on the vehicle record as `tankLitres` with source `"derived"`.

7 pairs are entirely here; 17 are split, with their litres-only repos in 2C. Kia `22B002`/`22E007` get % only from standard `012F`; if `012F` does not answer (Kia-Cadenza, Kia-Stinger), treat them as litres-only (2C).

| Litres pair | Bus | Repos here | OBDb formula | % PID in the same repos | Default identity |
|---|---|---:|---|---|---|
| `22040F @ 7E0` | 11-bit | 11/11 | `SIGNED16*711/1250 l` | `220227`, `22A043`, `21A8 @ 7E0` | **signed 16-bit raw** |
| `22DBA1 @ 752` | 11-bit | 1/1 | `INT16/100 l` | `22DBA8 @ 752` | **16-bit raw** |
| `22DBA9 @ 752` | 11-bit | 1/1 | `INT16/100 l` | `22DBA8 @ 752` | **16-bit raw** |
| `2261D0 @ 720` | 11-bit | 3/3 | `INT16/10 l` | `22F42F @ 7E0` | **16-bit raw**; one saddle-tank side |
| `2261D1 @ 720` | 11-bit | 3/3 | `INT16/10 l` | `22F42F @ 7E0` | **16-bit raw**; one saddle-tank side |
| `22EE11 @ 720` | 11-bit | 3/3 | `INT16/5 l` | `22F42F @ 7E0` | **16-bit raw** |
| `22EE12 @ 720` | 11-bit | 3/3 | `INT16/5 l` | `22F42F @ 7E0` | **16-bit raw** |
| `220106 @ 7E0` | 11-bit | 2/4 | `INT16/10 l` | `22002F`, `2212C5 @ 7E0` | **16-bit raw** |
| `221022 @ 7C0` | 11-bit | 43/56 | `INT16/100 l` | `221F2F @ 700`, `22F42F`, `2216C1 @ 7E0`, `2261B1 @ 720` | **16-bit raw** |
| `22B002 @ 7C6` | 11-bit | 2/49 | `E/2 l` | `012F` | raw E |
| `22E007 @ 7E0` | 11-bit | 1/40 | `INT16(P:O)/10 l` | `012F` | **16-bit raw** |
| `22100C @ 7E0` | 11-bit | 29/33 | `INT16/100 l` | `22F42F`, `221008 @ 7E0` | **16-bit raw** |
| `2214B4 @ 7E0` | 11-bit | 42/44 | `INT16/100 l` | `22F42F`, `221008 @ 7E0`, `012F` | **16-bit raw** |
| `2214B4 @ 17FC00F1` | 29-bit | 2/4 | `SIGNED16/100 l` | `22F42F @ 7E0` | **signed 16-bit raw** |
| `222206 @ 7E0` | 11-bit | 30/33 | `A l` | `22F42F`, `221008 @ 7E0`, `012F` | raw A |
| `222206 @ 714` | 11-bit | 19/23 | `A l` | `22F42F`, `221008 @ 7E0`, `012F` | raw A |
| `22229A @ 714` | 11-bit | 6/10 | `INT16/8 l` | `22F42F`, `221008 @ 7E0` | **16-bit raw** |
| `2222B0 @ 714` | 11-bit | 14/19 | `INT16(AQ:AR)/10 l` | `22F42F`, `221008 @ 7E0` | **16-bit raw** |
| `2224FC @ 7E0` | 11-bit | 38/39 | `INT16/10 l` | `22F42F`, `221008 @ 7E0`, `012F` | **16-bit raw** |
| `2224FC @ 17FC00F1` | 29-bit | 2/4 | `INT16/10 l` | `22F42F @ 7E0` | **16-bit raw** |
| `220E03 @ 743` | 11-bit | 3/6 | `A*4/5 l` | `21A3 @ 6A0` | raw A |
| `222201 @ 743` | 11-bit | 3/6 | `INT16/100 l` | `22F42F @ 7E0`, `222881 @ 7E0` | **16-bit raw** |
| `222203 @ 743` | 11-bit | 3/6 | `INT16/100 l` | `22F42F @ 7E0`, `222881 @ 7E0` | **16-bit raw** |
| `227029 @ 18DA60F1` | 29-bit | 1/24 | `INT16(M:N)/100 l` | `22F42F`, `222516 @ 18DA10F1` | **16-bit raw** |

Across the 239 repos listing any of the 25 no-collision litres pairs, 123 list litres and % (2B) and 116 list litres only (2C).

Caveats: Volvo `2261D0`/`2261D1` are single saddle-tank sides, so combine both sides. A vehicle with two tanks, each reporting its own litres or %, such as these Volvo saddle tanks, should be combined into one overall litres and one overall % for the dashboard with **Caruspex's existing equation primitives** (derived values), not with special-purpose Rust code. For example, with both sides in litres: overall litres = side 1 + side 2, and overall % = overall litres / `tankLitres` * 100 (or overall litres / (side 1 litres / (side 1 % / 100) + side 2 litres / (side 2 % / 100)) * 100 when each side also reports its own %). The stored tank size is then the total of both tanks. Peugeot "measured"/"calculated" litres and Renault "current"/"displayed" litres can lag each other; compare only when steady. OBDb listing a PID does not prove the car answers it.

### 2C. Litres only (18 pairs, 116 repos)

These can be selected by default. The vehicle reports litres, so the tank size is needed to compute %.

| Pair | Bus | Litres-only repos | OBDb formula | Default identity |
|---|---|---:|---|---|
| `220106 @ 7E0` | 11-bit | 2 (BYD-Sealion-6, Haval-H6-HEV) | `INT16/10 l` | 16-bit raw |
| `221022 @ 7C0` | 11-bit | 13 | `INT16/100 l` | 16-bit raw |
| `22B002 @ 7C6` | 11-bit | 47 | `E/2 l` | raw E |
| `22E007 @ 7E0` | 11-bit | 39 | `INT16(P:O)/10 l` | 16-bit raw |
| `22100C @ 7E0` | 11-bit | 4 (Audi A3, A5, A7, Q3) | `INT16/100 l` | 16-bit raw |
| `2214B4 @ 7E0` | 11-bit | 2 (Audi A3, A7) | `INT16/100 l` | 16-bit raw |
| `2214B4 @ 17FC00F1` | 29-bit | 2 (Cupra-Formentor, Volkswagen-ID.4) | `SIGNED16/100 l` | signed 16-bit raw |
| `222206 @ 7E0` | 11-bit | 3 (Audi A3, A5, Q3) | `A l` | raw A |
| `222206 @ 714` | 11-bit | 4 | `A l` | raw A |
| `22229A @ 714` | 11-bit | 4 | `INT16/8 l` | 16-bit raw |
| `2222B0 @ 714` | 11-bit | 5 | `INT16(AQ:AR)/10 l` | 16-bit raw |
| `2224FC @ 7E0` | 11-bit | 1 (Volkswagen-Scirocco) | `INT16/10 l` | 16-bit raw |
| `2224FC @ 17FC00F1` | 29-bit | 2 (Cupra-Formentor, Volkswagen-ID.4) | `INT16/10 l` | 16-bit raw |
| `220E03 @ 743` | 11-bit | 3 (Nissan Juke, Kicks, Navara) | `A*4/5 l` | raw A |
| `222201 @ 743` | 11-bit | 3 (Renault Megane E-Tech, R 5 E-Tech, Scenic) | `INT16/100 l` | 16-bit raw |
| `222203 @ 743` | 11-bit | 3 (same Renault repos) | `INT16/100 l` | 16-bit raw |
| `22B043 @ 7E0` | 11-bit | 7 (all MG repos) | `INT16/10 l` | 16-bit raw |
| `227029 @ 18DA60F1` | 29-bit | 23 (Honda, Acura) | `INT16(M:N)/100 l` | 16-bit raw |

Tank size: nothing bundled with Caruspex or OBDb stores tank capacity, and published capacities vary widely within most pairs (for example Toyota `221022 @ 7C0` spans about 30–122 L). So the tank size is entered by the owner. (Where the car also reports %, the pair is in 2B and the tank size is computed from the two readings and stored.) A bundled VIN/model tank-size table was considered and dropped because of its size and because many models have several tank options.

## 3. Raw voltage sender (special case) (1 OBDb pair, 1 repo)

The Nissan X-Trail is the only source here, and it is a special case because it outputs **volts**, not % or litres. The lookup table linearizes the voltage in its own unit (V → V), and the linearized voltage is then converted to %.

| Pair | Bus | Vehicle | Formula | Default identity |
|---|---|---|---|---|
| `221114 @ 18DA18F1` | 29-bit CAN | Nissan-X-Trail (1 of 7 repos; the other 6 are in Appendix A) | `A/25 V` | **voltage, V → V: `[[0,0],[10.2,10.2]]`** (full scale of `A/25`) |

**Nissan `221114`:** the Qashqai J11 combination-meter plot shows the fuel sensor signal falling from about 4.5 V empty to about 0.5 V full, on a 0–5 V range. No X-Trail voltage plot was found, so applying this to the X-Trail is an inference. The sender is non-linear, so the identity table is only a starting point; calibration adds points. An identity table on the voltage keeps volts; the result is not a % until the conversion from the linearized voltage is defined. Litres also need the tank size.

## 4. Collisions resolved automatically (4 pairs)

A "marker" is a read-only `(header, command)` listed for repos on one side of the collision and not the other. Physical sanity bounds are applied before any user prompt. Once resolved, select by default (Garage override).

1. **`21A8 @ 7E0`**: Chrysler group fuel % (`MIN(INT16(M:N)/256:255)`, 17 repos) vs Mitsubishi cooling fan duty % (`B`, 7 repos).
   - The marker PIDs and the reply length resolve this automatically, without depending on engine temperature or fan state.
   - Marker `21A3 @ 6A0` is in 7/7 Mitsubishi and 0/17 Chrysler repos; `2117`/`2123 @ 7E0` are 17/17 Chrysler and 0/7 Mitsubishi.
   - Reply length: Chrysler fuel is in data bytes `M:N`, so the reply needs at least 14 data bytes; Mitsubishi fan duty is the 1-byte value `B`. A reply too short to hold bytes `M:N` cannot be Chrysler fuel.
   - Optional extra sanity check, key on, engine off: fan duty is 0 % while fuel is not, **when the engine is cold (`0105` low) and A/C is off**. On a hot engine or with A/C running, the cooling fan can run even with key on, engine off, so a non-zero value then does not rule out the fan. Switching A/C moves fan duty at once.
   - Result is %.
2. **`222030 @ 7E0`**: Mercedes fuel litres (22 repos; 1-byte on A-200) vs Renault/Dacia camshaft dephaser degrees (11 repos).
   - `220163 @ 7E0` is 22/22 Mercedes, 0/11 Renault; `222001 @ 7E0` is 0/22 Mercedes, 11/11 Renault.
   - Engine off: dephaser is normally 0 while fuel is not.
   - A-200: 1-byte reply, or `INT16*0.1 > 120 L`, means the 1-byte form.
   - Result is litres; tank size for %.
3. **`22B043 @ 7DF`**: MG3 fuel litres vs MG EV/PHEV HV battery current.
   - Responder `7E8` (MG3) vs `7ED`. `22B041 @ 7DF` (HV bus voltage) is 5/5 HV repos, 0/1 MG3.
   - Raw `> 1,000` is HV current; raw `<= 600` is fuel.
   - Result is litres; tank size for %.
4. **`2251D8 @ 7E0`**: VAG fuel `INT16/10 l` (46 repos) vs `INT16/256 l` (Audi Q8, Bentley Bentayga).
   - Q8 and Bentayga also list `2214B4`/`22100C @ 7E0` in litres.
   - Raw `> 1,200` means `/256`; `50–1,000` strongly favours `/10`.
   - All 48 repos also list a % PID, so tank size is needed only if that % does not answer.

## 5. Collisions sometimes resolved, otherwise user confirms (5 OBDb pairs + legacy)

Run the automatic checks, including physical sanity bounds, first. Select a single result by default. Only if still ambiguous, ask the user to pick.

1. **`221186 @ 7E0`**: Nissan fuel `A l` vs VAG cam position.
   - Automatic when `221017 @ 7E0` answers (VAG), a VAG fuel PID answers, `221115 @ 740` answers (Nissan), or raw `A >= 128` (would be 128–255 L, beyond any Nissan tank).
   - User confirms when a Nissan repo without `221115` answers with `A < 128` and no VAG marker answers.
2. **`22002F @ 14DA11F1`**: GM fuel % vs GMC Sierra 2500HD battery voltage `A/10 V`.
   - `A < 100` or `A > 165` rules out 12 V battery voltage, so it is fuel.
   - In `100–165`, if `A/10` tracks `0142` control module voltage, reject as voltage.
   - Otherwise user confirms.
3. **`2129 @ 7C0`**: Toyota/Lexus half-litres (`A/2`) vs whole litres (`A`) (66 repos).
   - Automatic when `221022 @ 7C0` answers and matches one scale, or raw `A > 140` (half-litres).
   - User confirms when no companion answers and `A <= 140`.
4. **`2261B1 @ 720`**: Mazda/Toyota litres vs %.
   - `A` in `77–100` must be %, because the largest litre-reporting Mazda tank is 76 L.
   - `A` in `0–76` needs another fuel PID or the user.
5. **`22583B @ 6F1`**: BMW/Alpina/Mini unitless (32 repos) vs litres (4 repos). No marker or companion; user confirms, comparing with the dash.
6. **Legacy candidates, not in OBDb for these makes:**
   - GM `2212C5`: 1-byte (`A*100/255`) and 2-byte (`(A*256+B)/65535*100`) forms; the 2-byte form is trusted only when `012F` agrees. User confirms.
   - Chrysler `21A2`, `228126`: listed by ScanGauge at `7E0` on CAN, no header recorded for legacy buses. User confirms.

BMW `22583B` and Lexus-LS `2129` (raw) are unitless; once the user confirms the meaning, store the resolved unit.

## Linearization

**The question that matters:** is a change from 91 % to 90 % the same amount of fuel as a change from 5 % to 4 %? End-of-scale effects (the gauge staying full for a while, or a reserve left at empty) are a separate matter and are not what decides whether a lookup table is needed.

**Findings:**
- Manufacturers that compute distance to empty, or show litres, convert the sender to volume internally. GM calibration tables map sender A/D counts to volume; BMW maps sensor ohms to litres in the cluster; Ford stores the tank size in the cluster for DTE. Toyota cluster "Fuel Input" litres are evenly spaced across the gauge marks (Prius non-4WD: 8.13 L per quarter).
- So for `012F` on CAN and for CAN manufacturer % or litres, a 1 % step is expected to be close to the same volume across the working range. These are used directly. The user can still add a lookup in a custom formula if a particular car needs one.
- Raw sender values are non-linear by construction (sender resistance against litres is curved; Volvo tables, Nissan resistance checks).
- Pre-CAN vehicles that do not answer `012F`, such as the 1999 Ford E-350 on `2216C1`, can report a scaled but unlinearized sender value (see 2A).
- Limits of the evidence: no public log was found comparing a cluster litre PID and `012F` against fuel pumped across a tank, so "already linear" for modern % and litre PIDs is an expectation, not a measurement.

**Default:** set up a lookup table by default, without asking, for the raw voltage sender (Section 3) and for every fuel source on a non-CAN vehicle, including `012F` and the Ford `2216C1 @ C410F1` % reading (Section 2A) (see [Section 1](#1-protocol-first-live-fingerprinting)). `012F` on CAN and CAN % or litres sources are used directly. The table starts as the 2-point identity line spanning the source's full input range, which changes no valid reading; points are added later when a curve is learned or entered. `INTERP()` always clamps outside the end points, returning the nearest end point's `y`, including for identity tables. An empty table (`[]`) is an unclamped pass-through and returns `x` unchanged.

**Lookup tables:** the linearization curve is a lookup table read by the generic `INTERP()` equation function, with the table applied to the source's own input before any conversion of units (for Nissan `221114`, V → V through the table, then the linearized voltage is converted to %). The syntax, evaluation, and storage of `INTERP()` and of the per-car tables are specified in `docs/equations.md` (`INTERP`) and stored on `GarageCar.lookupTables`. Fuel detection uses the conventional table name `"fuel_level"`.

**Pegged zones:** once the sender pegs at the top or bottom stop, the reading no longer changes, so `INTERP()` cannot compute the fuel volume in that region. It can only clamp to the end value, or the reading can be flagged as being in an untrusted region. Excluding pegged readings when building the table keeps them from distorting the slopes in the middle of the tank. Estimating fuel inside a pegged region requires an outside source, such as `INTEGRAL` of fuel flow.

**Default identity ranges.** Where the formula is on one raw byte (`A`, `A*100/255`, `A/2`, `A*4/5`), the default is `[[0,0],[255,255]]` on that byte and is not repeated. Sources whose range is not obvious:
- 16-bit unsigned (`2216C1`, `222881`, and the 16-bit litre PIDs): `[[0,0],[65535,65535]]` on the raw 16-bit value.
- Signed 16-bit (`22040F @ 7E0`, `2214B4 @ 17FC00F1`): `[[-32768,-32768],[32767,32767]]`.
- Standard `012F` on a non-CAN vehicle, read as decoded percentage: `[[0,0],[100,100]]`.
- Nissan `221114` voltage: V → V, `[[0,0],[10.2,10.2]]`.
- Mercedes `222030 @ 7E0`: 16-bit on most repos, 1-byte on A-200; use the range of the form that answers.
- GM `2212C5` legacy: 1-byte `[[0,0],[255,255]]` or 2-byte `[[0,0],[65535,65535]]`, depending on the confirmed form.

Of the 54 continuous OBDb pairs, 25 are 8-bit only, 28 are 16-bit only, and Mercedes `222030 @ 7E0` has both forms.

## Appendix A — Interesting / Redundant Data

Raw sender signals whose repos already report fuel % or litres. Not used for selection; fallback only. 5 pairs, 17 repos.

| Pair | Repos | Formula | Already available |
|---|---|---|---|
| `224117 @ 726` | Volvo V40, V60, XC60 (3/3) | `INT16*100/20459 V` | `22F42F @ 7E0` %; `2261D0`, `2261D1`, `22EE11`, `22EE12 @ 720` litres |
| `224118 @ 726` | Volvo V40, V60, XC60 (3/3) | `INT16*100/20459 V` | same as `224117` |
| `221114 @ 18DA15F1` | Mitsubishi Eclipse Cross, Outlander (2/2) | `A/25 V` | `21A3 @ 6A0` %; Outlander also `220E03 @ 743` litres |
| `221114 @ 18DA18F1` | 6/7: Mitsubishi Eclipse Cross, Outlander; Nissan Juke, Qashqai, Rogue, Versa (X-Trail is in Section 3) | `A/25 V` | Mitsubishi: `21A3 @ 6A0` %. Nissan: `221186 @ 7E0` litres; Juke also `220E03 @ 743` litres |
| `22F42F @ (empty)` (OBDb `7DF`) | Ford Edge, Expedition, Fusion Energi, Ranger, Territory, Tourneo; Lincoln Nautilus, Navigator (8/8) | `A`, no unit | `22F42F @ 7E0` % on all 8 |

Sender notes: Volvo V50 sender inputs are 0.5–4 V (0.5 V full, 4 V empty), but V60 resistance tables reverse direction for 2012-on diesels, so no single Volvo curve is safe. Ford/Lincoln `22F42F @ 7DF` is the `22 F4xx` mirror of `012F`, so `A*100/255 %` is the reasonable reading if it is ever used as a fallback.

## Appendix B — Public Sources

Each URL was opened on 2026-12-27 unless noted.

- https://github.com/OBDb/SAEJ1979 — `012F` "Fuel tank level" `A*100/255 %`; `0142` control module voltage.
- https://en.wikipedia.org/wiki/OBD-II_PIDs — same definitions of PID 2F and PID 42.
- https://www.autonerdz.com/yabbfiles/Attachments/1979v3.pdf — SAE J1979 (May 2007): FLI is percent of capacity, may come from a sensor, the vehicle bus, or be inferred; example wiring sends the sender to the instrument cluster.
- https://github.com/OBDb/Ford-E-Series — `2216C1 @ 7E0`, `INT16*0.0030518509`, cap 200 %.
- https://github.com/OBDb/Ford-Edge , https://github.com/OBDb/Ford-Ranger , https://github.com/OBDb/Lincoln-Navigator — `22F42F` with `hdr: 7DF` (shown empty in the dump) and `22F42F @ 7E0` as `A*100/255 %`.
- https://github.com/OBDb/Volvo-V60 , https://github.com/OBDb/Volvo-V40 , https://github.com/OBDb/Volvo-XC60 — sender voltages `224117`/`224118 @ 726`; saddle-tank litres `2261D0`/`2261D1`/`22EE11`/`22EE12 @ 720`.
- https://github.com/OBDb/Nissan-Juke , https://github.com/OBDb/Mitsubishi-Outlander — `221114` sender voltage at `DA18`/`DA15` (dump: `18DA18F1`/`18DA15F1`); Mitsubishi `21A3 @ 6A0` fuel %.
- https://github.com/OBDb/Mitsubishi-Eclipse-Cross — `21A8 @ 7E0` "Cooling fan duty".
- https://github.com/OBDb/Mercedes-Benz-A-200 — `220163 @ 7E0` boost air temperature/pressure; 1-byte `222030`.
- https://github.com/OBDb/Renault-Clio — `222001 @ 7E0` coolant; `222201` "Current fuel level", `222203` "Fuel level displayed".
- https://github.com/OBDb/MG-MG3 — `22B043 @ 7DF` listed as "Fuel tank level".
- https://github.com/OBDb/MG-ZS — `22B041 @ 7DF` "HV battery bus voltage".
- https://github.com/OBDb/Audi-Q8 , https://github.com/OBDb/Bentley-Bentayga — `2251D8 @ 7E0` with `/256`, beside `2214B4` and `22100C` litres.
- https://github.com/OBDb/GMC-Sierra-2500HD — `22002F @ DA11` "Battery voltage" (dump header `14DA11F1`).
- https://github.com/OBDb/Mazda-CX-30 — `2261B1 @ 720` as %.
- https://github.com/OBDb/BMW-X5 — `22583B @ 6F1` "Fuel tank level" in litres.
- https://github.com/OBDb/Peugeot-308 — `22DBA1` measured, `22DBA9` calculated, `22DBA8` shown to the driver.
- https://github.com/OBDb/Honda-Civic — `227029 @ DA60` litres.
- https://github.com/OBDb/Kia — `22B002 @ 7C6`, `22E007 @ 7E0` litres.
- https://github.com/OBDb/Chrysler-200 — `22040F` litres.
- https://github.com/OBDb/Toyota-Land-Cruiser — `221022`; `2129` "Fuel input".
- https://github.com/SenseiIssei/Caruspex — `allowed_legacy_headers()` and `named_unit_header()` (legacy header rules); `LOOKUP` in `equation.rs` (exact/range match, no interpolation); `GarageCar` in `app/src-tauri/src/garage.rs`; no tank capacity in the vehicle data.
- https://github.com/davidelang/torque-fuel-smoothing — `FuelSources.kt` lists Ford `22F42F`, GM `2212C5`, Chrysler `21A2`/`228126`, Toyota `2129`; `FuelDetect.kt` trusts GM 2-byte 12C5 only when `012F` agrees; `PluginService.kt` sends `2216C1` at `C410F1` on J1850 PWM; `Curve.kt` stores piecewise-linear points and interpolates, identity `[[0,0],[255,255]]`; manual: "a corrected (linearized) percent", one curve per tank.
- https://www.scangauge.com/xgauge/ford-lincoln-mercury-pwm-fuel-level/ — Ford PWM fuel level, TXD `C410F12216C1`, "Percent".
- https://www.scangauge.com/support/x-gauge-commands/dodge-chrysler-jeep/ — "Fuel Level (%)" `07E021A2`, "Fuel Level Average (%)" `07E0228126`.
- https://gmtnation.com/forums/threads/more-pids-for-torque-app.20176/page-13 — GM `2212C5` "Fuel Tank Level%", `A/2.55`; 2004 Buick Century reply with 2 data bytes (Internet Archive copy of 2026-07-20).
- https://gmtnation.com/forums/threads/more-pids-for-torque-app.20176/page-14 — GM tables converting sender ADC input to volume; poster calls `$12C5` a "0-100% linearized fuel level" (their impression).
- https://forum.hptuners.com/printthread.php?t=4429&s=922d08fc66290f37d12052f8626a19cc&pp=20&page=2 — GM PCM "fuel volume vs. sender input" table.
- https://patents.justia.com/patent/5301113 — Ford: DTE = fuel economy × remaining fuel, computed in the cluster.
- https://forum.forscan.org/viewtopic.php?t=14698 — Ford cluster configuration holds tank size for DTE.
- https://www.fordtremor.com/threads/new-forscan-release-available-now.8635/page-4 — Super Duty: 6–8 gal left at 50 miles to empty; fuel level differs between PCM and IPC.
- https://patents.google.com/patent/US7587939B2/en — GM: remaining fuel from baseline minus consumption.
- https://www.mytoyo.com/meter_gauge_system-3742.html — Prius "Fuel Input" litres at gauge marks; sender cannot detect changes around E and F.
- https://www.tochr.net/2014/fuel_receiver_gauge_display_malfunction.html — C-HR Fuel Input data list.
- https://www.jdmfsm.info/Auto/Japan/Toyota/Corolla/E170%20Corolla%20Auris%20(2012-2019)/2014-2015%20Corolla%20ZRE172%20Service%20Manual%20USA%20(N00041)/N00041/manual/repair/contents/RM100000000DBQM.html — Corolla Fuel Input data list.
- https://priuschat.com/threads/prius-c-panel-displays-to-odb-event-mapping.126929/ — `2129 @ 7C0` live tank reading, half-litre steps.
- https://priuschat.com/threads/stupid-fuel-gauge.208270/ — Prius gauge stays full for the first 100–150 miles.
- https://priuschat.com/threads/correct-summary-of-the-gazillion-fuel-left-when-distance-to-empty-0-fuel-pip-flash-threads.188974/ — about 1.8 gal left at DTE zero.
- https://autos.yahoo.com/ownership/articles/fuel-gauge-says-full-ve-173051795.html — 2015 Seat Leon gauge and range frozen for about 20 L.
- https://www.team-bhp.com/news/car-fuel-gauges-difference-between-indicated-actual-fuel-levels — top quarter of the gauge lasts longer than the bottom.
- https://obdy.app/en-usd/blogs/news/fuel-gauge-accuracy — OBD fuel % comes from the gauge sender, with the same limits.
- https://github.com/OBDb/Acura-TLX/issues/8 , https://github.com/OBDb/Acura-TLX/issues/30 — full tank reported as 95 % / 91 %.
- https://github.com/OBDb/BMW-X3/issues/12 , https://github.com/OBDb/BMW-X2/issues/2 — full tank reported as 95 % / 82 % while the car shows 100 %.
- https://github.com/OBDb/Seat-Leon/issues/31 — fuel widget shows half when full.
- https://github.com/OBDb/Mazda-3/issues/178 — `2261B1` refresh after refuelling.
- https://www.scantool.net/forum/index.php?topic=17622.0 — Haval H6 not 100 % after full fill.
- https://forum.realdash.net/t/obd2-ford-fuel-level-code/4568 — Ford `22F42F` byte read as a percentage.
- https://charm.li/Ford/2009/E%20450%20V10-6.8L/Repair%20and%20Diagnosis/Instrument%20Panel%2C%20Gauges%20and%20Warning%20Indicators/Testing%20and%20Inspection/Pinpoint%20Tests/Instrumentation%2C%20Message%20Center%20and%20Warning%20Chimes/Pinpoint%20Test%20B%3A%20Incorrect%20Fuel%20Gauge%20Indication/ — Ford E-450 IPC reads sender voltage; anti-slosh up to about 55 minutes.
- https://g05.bimmerpost.com/forums/showthread/2007311/fuel-gauge-wrong-won-t-go-to-full — BMW cluster ohm mapping then litre mapping.
- https://f20.bimmerpost.com/forums/showthread/2051889/fuel-tank-level-not-correct — BMW sensor litres vs needle.
- https://www.hondash.net/p/fuel-level-provider.html — older Honda sender goes to the dash gauge.
- https://ownersmanual.hyundai.com/full_webhelp/DN8/2025/en_US/idb2b224ab3e2.html , https://ownersmanual.kia.com/full_webhelp/CL4MH/2027/en_GB/topics/t00119.html — gauge changes only after about 6 L added.
- https://workshop-manuals.com/volvo/v60_2011_factory/3_electrical_system/37_cables_and_fuses/specifications_electrical_electronic/component_specification_central_electronic_module_cem/ — Volvo V60 sender resistance tables, non-linear, direction differs by version.
- https://workshop-manuals.com/volvo/v70_2008_factory/3_electrical_system/37_cables_and_fuses/diagnostic_trouble_codes_and_associated/cem_p046015_fuel_level_sensor_a_circuit_general_electrical_f/ — V70 P046015 above 4.5 V.
- https://workshop-manuals.com/volvo/v50_2004_factory/3_electrical_system/37_cables_and_fuses/specifications_electrical_electronic/signal_description_central_electronic_module_cem/ — V50 sender inputs 0.5–4 V, full 0.5 V, empty 4 V.
- https://workshop-manuals.com/volvo/v50_2004_factory/3_electrical_system/37_cables_and_fuses/specifications_electrical_electronic/component_specification_central_electronic_module_cem_compon/ — V50 voltage per litre.
- https://mitsubishitechinfo.com/data/DG/2023/16/HTML/N5160100R0001200USA.htm — Mitsubishi sender resistance, lower when full.
- https://jdmfsm.info/Auto/Japan/Nissan/J10%20J11%20Qashqai/2014%20J11/MWI.pdf — Qashqai J11 fuel sensor signal about 4.5 V to 0.5 V; resistance check about 93 Ω full, over 278 Ω empty.
- https://drivermanuals.ru/Nissan/Nissan_X-Trail_T32_Service_Manual_ENGLISH/page-1613.html — X-Trail T32 resistance-driven gauge check.
- http://mmc-manuals.ru/manuals/eclipse_cross/online/Service_Manual/M1/html/M15402012A000200ENG.html — Eclipse Cross fuel gauge input about 1 V full, 8 V empty.
- https://drivermanuals.ru/Mitsubishi/Mitsubishi_Lancer_4A9_engine_12GS41_44S_manual_english/page-103.html — Lancer about 2 V full, 8 V empty.
- http://mitsubishi.automotive-manuals.com/outlander-2013/M154020120067101ENG.html — Outlander terminal check (value column garbled).
- https://eztoolset.com/why-arent-fuel-gauges-linear/ — why sender readings are not linear with volume.
- Tank capacity pages used for the 2C ranges: https://autosnoticias.com/toyota/capacidad-del-tanque-de-combustible-toyota/ , https://carwiki.de/vw-up-tankvolumen/ , https://gastanksize.com/volkswagen/ , https://autoguide.top/hyundai-i10-fuel-tank-capacity-complete-guide-2008-2020/ , https://carwiki.de/kia-picanto-tankvolumen/ , https://www.autopadre.com/gas-tank-size/hyundai-palisade , https://fuelradar.com.au/tools/car-fuel-costs/kia-carnival , https://tpautorepair.net/how-many-litres-is-a-honda-fuel-tank/ , https://www.autopadre.com/gas-tank-size/honda-pilot , https://www.elgincdjr.com/ram-2500-fuel-tank-size.htm , https://www.autodoc.co.uk/info/peugeot-308-fuel-tank-size-by-generation-uk-guide , http://carfolio.com/volvo-v60-t4-220220 , https://fuelradar.com.au/tools/car-fuel-costs/mg-zs , https://carwiki.de/nissan-navara-tankvolumen/ , https://www.user-manual.renault.com/en/content/clio/getting-know-your-vehicle/fuel-tank

Not public: the non-linearity of the 1999 Ford E-350 `2216C1` reading, and that this van does not answer `012F`, come from black-box testing on a 1999 Ford E-350.
