# Equations of own values

A list in the CSV format of Torque gives every value an equation. This page lists what Caruspex understands in them. The
operators and the first groups of functions are the ones of Torque. The words, the texts, `COALESCE`, `HAS`, `RESET`, `HOLD`,
`LATCH` and `TMED` are extensions: a list that uses them works in Caruspex, but not in Torque.

Upper and lower case make no difference, except inside a text and in what a text is compared with.

## Bytes and numbers

| Written | Meaning |
| --- | --- |
| `A` to `Z`, `AA` to `ZZ` | the data bytes of the answer. `A` is the first one after the identifier |
| `12`, `0.5`, `.25` | numbers |
| `+ - * /`, `( )` | as usual |
| `a^b` | a to the power of b. The loosest of the operators in this table: `2*3^2` is 36 |
| `a<n`, `a>n` | shift the whole part of a by n bits. **Not a comparison** |
| `a&b`, `a\|b` | bitwise and, or. **Not a condition** |
| `{a:n}`, `BIT(a:n)` | bit n of a |
| `SIGNED(a)`, `SIGNED16(a)`, `SIGNED24(a)`, `SIGNED32(a)` | a as a signed number |
| `INT16(a:b)`, `INT24(a:b:c)`, `INT32(a:b:c:d)` | bytes joined, the highest first |
| `MIN(a:b)`, `MAX(a:b)`, `ABS(a)`, `INT(a)` | `INT` drops the fraction |
| `LOOKUP(a:default:1=x:5~9=y)` | the entry for a, else the default, else a |
| `INTERP(a:x1=y1:x2=y2:...)` | the value of a between the points, on the straight line between two of them |
| `INTERP(a:'name')` | the same with the table `name` of the car |

## Lookup tables with interpolation

`LOOKUP` gives the entry of one key or range. `INTERP` gives the value between two points of a table:

```text
INTERP(a:0=0:64=40:255=100)
INTERP(a:'fuel_level')
```

- Between two points, the result lies on the straight line between them: `y0 + (a - x0) * (y1 - y0) / (x1 - x0)`.
- Below the lowest `x` and above the highest `x`, the result is the `y` of that end point. This holds for every table, also for one whose points lie on the line `y = x`, such as `INTERP(a:0=0:255=255)`: a reading of 300 gives 255.
- The points may be written in any order of `x`. `y` may rise, fall or stay the same from point to point, so a sensor whose output falls as the measured value rises works as entered, for example `INTERP(A/51:0.5=100:4.5=0)`.
- `x` and `y` may be negative or have fractions.
- The result is in the unit of the `y` values. `INTERP` does not convert units.
- If `a` has no value, the result has none either.
- The named form takes the table from `lookupTables` of the car in the Garage, where each table is a list of points `[x, y]`. A table without points, `[]`, gives `a` unchanged, also outside any range.
- A name that the car has no table for, and a table with one point, with two points of the same `x`, or with a point that is not a finite number, give no valid result (`#`).
- Points written in the equation need at least two points.

## Other values

| Written | Meaning |
| --- | --- |
| `val{Name}` | the value with this name or short name |
| `[22C218]` | the value with this ModeAndPID |
| `[0C]`, `[010C]` | the standard PID, here the engine speed. It need not be in the list |
| `BARO()` | the air pressure in psi |

What an equation refers to is read along by itself.

## Conditions

```text
if <condition> then <value> else <value>
```

| Written | Result |
| --- | --- |
| `a lt b`, `a le b`, `a gt b`, `a ge b` | 1 if a is less, less or equal, greater, greater or equal, else 0 |
| `a eq b`, `a ne b` | 1 if both are equal, not equal. Compared exactly |
| `a and b`, `a or b`, `not a` | 1 or 0 |

- A condition is true when it is not 0.
- From loose to tight: `if`, `or`, `and`, `not`, the comparisons, then the operators above. So
  `if A + 1 lt B and not C gt 0 then 1 else 0` needs no parentheses.
- Only the branch that is taken is worked out. `if A gt 0 then B/A else 0` never divides by zero.
- `else if` works. Without `else`, a condition that is not met gives no data.
- `a lt b lt c` is an error. Write `a lt b and b lt c`.
- `LT`, `GT`, `OR` and `IF` are still byte names where a value is due.

## Texts

A text stands in single quotes: `if val{Oil pressure} lt 0.5 and [0C] gt 500 then 'LOW' else 'OK'`.

| Written | Result |
| --- | --- |
| `STR(x)`, `NUM(s)` | a number as text, a text as number |
| `CONCAT(a:b:...)` | all of them as one text |
| `CONTAINS(s:part)` | 1 if the text s contains the text part, else 0 |
| `LEN(s)`, `LOWER(s)`, `UPPER(s)` | length, lower case, upper case |

- Texts are compared character by character, and `'a'` is not `'A'`.
- A number and a text cannot be compared. Convert one of them.
- A quoted result of `LOOKUP` is a text. Where a number is needed, the looked-up input counts, as in Torque.

## No data and no result

| Shown | Meaning |
| --- | --- |
| `-` | no data: a value the equation needs is not there, or the condition is not met and there is no `else` |
| `#` | no valid result: a division by zero, a text in a calculation, a text on a gauge, a bar or in a recording |

| Written | Result |
| --- | --- |
| `COALESCE(a:b:...)` | the first one that is there |
| `HAS(a)` | 1 if a is there, else 0 |

A comparison or condition with a missing value is missing as well, not false.

## Over time

These go on from reading to reading. A value that nothing reads any more starts again, unless you have it kept (below).

| Written | Result |
| --- | --- |
| `AVG(n:x)` | mean of the last n readings |
| `RAVG(x)` | mean of all readings |
| `TAVG(s:x)` | smoothed with a time constant of s seconds |
| `EWMAF(w:x)` | smoothed, w (0 to 1) is the share of the new reading |
| `TMED(s:x)` | median of the last s seconds, with 0 of all readings (at most 65,536). Ignores single spikes |
| `RDLY(n:x)`, `TDLY(s:x)` | the value n readings or s seconds ago |
| `TOT(s:x)` | seconds in which x was not 0, within the last s seconds, with 0 in total |
| `INTEGRAL(x)` | x added up over the seconds |
| `RATE(x)` | change per second |
| `RMIN(x)`, `RMAX(x)`, `RMIN(s:x)`, `RMAX(s:x)` | lowest and highest value so far, or of the last s seconds |
| `SLEW(r:x)` | follows x, but by at most r per second |
| `HOLD(x:freeze)` | x, and while freeze is not 0 the last value before |
| `LATCH(x:take)` | takes x while take is not 0, and gives that value back afterwards |
| `RESET(x:again)` | while again is not 0, everything over time inside x starts from the current reading |

`HOLD` and `LATCH` have no value as long as there is nothing to give back. If the condition of `LATCH` or `RESET` is missing in a
round, it counts as not met: what was gathered stays.

```text
FuelSmooth = RESET(SLEW(0.05:TMED(30:val{Raw fuel})):val{Ignition on})
AtStop     = LATCH(val{Fuel level}:val{Speed} lt 1)
Steady     = HOLD(val{Fuel level}:val{Sensor fault})
```

### Keeping it for the next time

The button beside such a value on the live values page has the switch **Go on from here next time**. Then the total, the mean or
the held value is saved for this car when the measurement ends, and every two minutes while it runs. The next measurement of the
same car goes on from there, also after the app was closed.

- The time in between does not count: a total, an integral and `SLEW` go on where they were. Readings of a time window
  grow older and drop out.
- With another car or a changed equation it starts again.
- At most 10,000 readings of a time window are kept per function.
- It is a file on your device (`kept_values.json`). Switching it off, or taking the car out of the garage, deletes what was saved.
