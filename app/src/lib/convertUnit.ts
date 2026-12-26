// From the unit an imported value has to the one of a standard PID. The files
// write units as their authors like, so the usual spellings are known.

// The kind, the factor to the unit of its kind, and an offset.
type Unit = readonly [kind: string, factor: number, offset?: number];

const UNITS: Readonly<Record<string, Unit>> = {
  "°c": ["temperature", 1],
  "°f": ["temperature", 5 / 9, -160 / 9],
  k: ["temperature", 1, -273.15],
  kpa: ["pressure", 1],
  bar: ["pressure", 100],
  mbar: ["pressure", 0.1],
  hpa: ["pressure", 0.1],
  mpa: ["pressure", 1000],
  psi: ["pressure", 6.894757293],
  inhg: ["pressure", 3.386389],
  "km/h": ["speed", 1],
  mph: ["speed", 1.609344],
  "m/s": ["speed", 3.6],
  km: ["distance", 1],
  mi: ["distance", 1.609344],
  m: ["distance", 0.001],
  v: ["voltage", 1],
  mv: ["voltage", 0.001],
  a: ["current", 1],
  ma: ["current", 0.001],
  "g/s": ["mass flow", 1],
  "kg/h": ["mass flow", 1 / 3.6],
  "lb/min": ["mass flow", 7.55987283],
  "l/h": ["volume flow", 1],
  "gal/h": ["volume flow", 3.785411784],
  s: ["time", 1],
  ms: ["time", 0.001],
  min: ["time", 60],
  h: ["time", 3600],
  nm: ["torque", 1],
  "lb·ft": ["torque", 1.3558179483],
};

const OTHER_NAMES: Readonly<Record<string, string>> = {
  c: "°c",
  degc: "°c",
  "deg c": "°c",
  celsius: "°c",
  f: "°f",
  degf: "°f",
  "deg f": "°f",
  fahrenheit: "°f",
  kph: "km/h",
  kmh: "km/h",
  miles: "mi",
  mile: "mi",
  percent: "%",
  volt: "v",
  volts: "v",
  amps: "a",
  "ft-lb": "lb·ft",
  "ft·lb": "lb·ft",
  "lb-ft": "lb·ft",
  sec: "s",
  seconds: "s",
  gph: "gal/h",
  "1/min": "rpm",
  "u/min": "rpm",
  "min⁻¹": "rpm",
};

function plain(unit: string): string {
  const text = unit.trim().toLowerCase().replace("º", "°");
  return OTHER_NAMES[text] ?? text;
}

export interface Conversion {
  factor: number;
  offset: number;
}

/** wanted = value * factor + offset; null when one says nothing about the
 *  other. A value without a unit is taken as it is. */
export function conversion(from: string, wanted: string): Conversion | null {
  const a = plain(from);
  const b = plain(wanted);
  if (a === b || a === "") return { factor: 1, offset: 0 };
  const [x, y] = [UNITS[a], UNITS[b]];
  if (!x || !y || x[0] !== y[0]) return null;
  return { factor: x[1] / y[1], offset: ((x[2] ?? 0) - (y[2] ?? 0)) / y[1] };
}
