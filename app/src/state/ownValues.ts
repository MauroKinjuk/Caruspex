// What the owner set for the imported values and the ones of the packs: which
// are never asked, which are read along with every measurement, and which
// stand in for a standard PID. Kept with the car in the garage; a car that is
// not in it has one set for this device. The backend gets it by the keys of
// this start (worker/own_values.rs).
import { useMemo } from "react";
import { call, on } from "../api";
import type { CustomRow, GarageOwnValues, PersistedPidState, PidInfo, PidPackInfo } from "../api";
import { conversion } from "../lib/convertUnit";
import { createStore, useStore } from "../lib/store";
import { ownRef, packRef } from "./boards";
import { carKey, garageStore, setOwnValues, setSavedEquationState, useGarage } from "./garage";
import { readAlong } from "./liveRun";
import { session, useSession } from "./session";

export interface StandIn {
  // The standard PID, and the value read for it (ownRef or packRef).
  pid: number;
  value: string;
  // Also when the car has the PID.
  always: boolean;
}

export interface OwnValues {
  // ownRef, packRef, or packOff for a whole pack.
  off: string[];
  along: string[];
  standIns: StandIn[];
  // Refs whose stateful equation slots persist across disconnects for this car.
  persist: string[];
  // Last saved equation state snapshots keyed by ref.
  savedState: Record<string, PersistedPidState>;
}

const NONE: OwnValues = { off: [], along: [], standIns: [], persist: [], savedState: {} };

// A whole pack in one word: some have hundreds of values.
export const packOff = (pack: string): string => `pack|${pack}`;

/** The name a row is kept under: keys are given anew with every start. */
export const refOf = (row: CustomRow): string => (row.pack ? packRef(row.pack, row) : ownRef(row));

// From the garage file or the storage of the browser: whatever does not fit
// is left out.
export function cleanOwnValues(raw: unknown): OwnValues {
  const from = (raw ?? {}) as Partial<GarageOwnValues>;
  const refs = (list: unknown): string[] =>
    Array.isArray(list) ? [...new Set(list.filter((v): v is string => typeof v === "string" && /^(own|pack)\|/.test(v)))] : [];
  const pids = new Set<number>();
  const persist = refs(from.persist);
  const persistSet = new Set(persist);
  const savedState: Record<string, PersistedPidState> = {};
  if (from.savedState && typeof from.savedState === "object") {
    for (const [k, v] of Object.entries(from.savedState)) {
      if (
        persistSet.has(k) &&
        v &&
        typeof v === "object" &&
        v.version === 1 &&
        typeof v.equation === "string" &&
        Array.isArray(v.slots)
      ) {
        savedState[k] = v;
      }
    }
  }
  return {
    off: refs(from.off),
    along: refs(from.along),
    standIns: (Array.isArray(from.standIns) ? from.standIns : []).flatMap((s) => {
      if (!Number.isInteger(s?.pid) || refs([s.value]).length === 0 || pids.has(s.pid)) return [];
      pids.add(s.pid);
      return [{ pid: s.pid, value: s.value, always: s.always === true }];
    }),
    persist,
    savedState,
  };
}

export const isOff = (values: OwnValues, row: CustomRow): boolean =>
  values.off.includes(refOf(row)) || (row.pack !== "" && values.off.includes(packOff(row.pack)));

/** Switches one value; `pack` are all values of its pack. */
export function switchValue(values: OwnValues, row: CustomRow, on: boolean, pack: readonly CustomRow[] = []): OwnValues {
  const ref = refOf(row);
  let off = values.off.filter((r) => r !== ref);
  if (!on) off.push(ref);
  else if (row.pack && off.includes(packOff(row.pack))) {
    // One of a pack that was off as a whole: the others stay off.
    off = off.filter((r) => r !== packOff(row.pack));
    off.push(...pack.map(refOf).filter((r) => r !== ref && !off.includes(r)));
  }
  return { ...values, off };
}

/** Switches a whole pack, or everything that was imported. */
export function switchAll(values: OwnValues, rows: readonly CustomRow[], on: boolean): OwnValues {
  const refs = new Set(rows.map(refOf));
  const packs = new Set(rows.filter((r) => r.pack).map((r) => packOff(r.pack)));
  const off = values.off.filter((r) => !refs.has(r) && !packs.has(r));
  if (!on) off.push(...(packs.size > 0 ? packs : refs));
  return { ...values, off };
}

// --- Where it is kept ---------------------------------------------------------------

const KEY = "caruspex.ownValues";

function load(): OwnValues {
  try {
    return cleanOwnValues(JSON.parse(localStorage.getItem(KEY) ?? "null"));
  } catch {
    return NONE;
  }
}

const loose = createStore<{ values: OwnValues }>({ values: load() });

const storedOf = (carId: string) => (carId ? garageStore.get().cars.find((c) => carKey(c) === carId) : undefined);

function save(carId: string, values: OwnValues): void {
  if (storedOf(carId)) {
    setOwnValues(carId, values);
    return;
  }
  loose.set({ values });
  try {
    localStorage.setItem(KEY, JSON.stringify(values));
  } catch {
    // Without storage they only last for this session.
  }
}

/** What is set for the connected car, and how to change it. */
/** Clears one custom value's live and persisted over-time state. */
export function resetCustomPidState(key: number): void {
  void call("reset_custom_pid_state", { key }).catch(() => {});
}

export function useOwnValues(): [OwnValues, (values: OwnValues) => void] {
  const carId = useSession((s) => s.carId || s.vin);
  const stored = useGarage((s) => (carId ? s.cars.find((c) => carKey(c) === carId) : undefined));
  const here = useStore(loose, (s) => s.values);
  const kept = useMemo(() => cleanOwnValues(stored?.ownValues), [stored?.ownValues]);
  return [stored ? kept : here, (values) => save(carId, values)];
}

// --- The imported values ------------------------------------------------------------

const imported = createStore<{ rows: CustomRow[] }>({ rows: [] });

export const useImported = (): CustomRow[] => useStore(imported, (s) => s.rows);

/** Reads the list again: after an import, a removal, or for another car,
 *  whose alarm others of them can set off. */
export async function loadImported(): Promise<void> {
  const generationId = session.get().identity?.generation?.id ?? null;
  const rows = await call("user_custom_pids", { generationId }).catch(() => null);
  if (rows) imported.set({ rows });
}

// --- For the backend ------------------------------------------------------------------

let table: Promise<PidInfo[]> | null = null;
let packs: { car: string; rows: Promise<CustomRow[]> } | null = null;

// The values of the packs, only fetched when something is set for one.
function packRows(): Promise<CustomRow[]> {
  const { identity } = session.get();
  const generationId = identity?.generation?.id ?? null;
  const year = identity?.year ?? 0;
  const car = `${generationId} ${year}`;
  if (packs?.car !== car) {
    const none: PidPackInfo[] = [];
    const own = generationId === null ? none : call("obdb_packs", { generationId, year }).catch(() => none);
    packs = {
      car,
      rows: Promise.all([call("pid_packs").catch(() => none), own]).then((lists) => lists.flat().flatMap((p) => p.values)),
    };
  }
  return packs.rows;
}

let turn = 0;
let sent = "";

async function tellBackend(): Promise<void> {
  const mine = ++turn;
  const { carId, vin } = session.get();
  const activeCarId = carId || vin;
  const car = storedOf(activeCarId);
  const values = car ? cleanOwnValues(car.ownValues) : loose.get().values;
  const refs = [...values.off, ...values.along, ...values.persist, ...values.standIns.map((s) => s.value)];
  const rows = [...imported.get().rows, ...(refs.some((r) => r.startsWith("pack|")) ? await packRows() : [])];
  const pids = values.standIns.length > 0 ? await (table ??= call("pid_table")) : [];
  if (mine !== turn) return;
  const byRef = new Map(rows.map((r) => [refOf(r), r]));
  const free = (ref: string) => {
    const row = byRef.get(ref);
    return row && !row.alarm && !isOff(values, row) ? row : undefined;
  };
  const off = rows.filter((r) => isOff(values, r)).map((r) => r.key);
  const standIns = values.standIns.flatMap(({ pid, value, always }) => {
    const row = free(value);
    const info = pids.find((p) => p.key === pid);
    const by = row && info && !info.isText ? conversion(row.unit, info.unit) : null;
    return row && by ? [{ pid, key: row.key, always, ...by }] : [];
  });
  const persist: Record<number, string> = {};
  const savedState: Record<number, PersistedPidState> = {};
  for (const ref of values.persist) {
    const row = byRef.get(ref);
    if (!row || row.alarm) continue;
    persist[row.key] = ref;
    const snap = values.savedState[ref];
    if (snap) savedState[row.key] = snap;
  }
  readAlong(values.along.flatMap((ref) => free(ref)?.key ?? []));
  // Deduplicate on config (excluding savedState checkpoints) so periodic
  // equation_state_saved events do not echo set_own_values back to the worker.
  const configKey = JSON.stringify({ carId: activeCarId, off, standIns, persist });
  if (configKey === sent) return;
  sent = configKey;
  await call("set_own_values", {
    values: { carId: activeCarId, off, standIns, persist, savedState },
  }).catch(() => (sent = ""));
}

export function startOwnValues(): void {
  sent = JSON.stringify({ carId: "", off: [], standIns: [], persist: {} });
  const tell = () => void tellBackend();
  let seen: unknown[] = [];
  const check = () => {
    const { carId, vin, identity } = session.get();
    const generation = identity?.generation?.id ?? null;
    const now = [carId || vin, generation, identity?.year ?? 0, storedOf(carId || vin)?.ownValues, loose.get().values, imported.get().rows];
    if (now.every((v, i) => v === seen[i])) return;
    const otherCar = seen.length > 0 && now[1] !== seen[1];
    seen = now;
    if (otherCar) void loadImported();
    tell();
  };
  session.subscribe(check);
  garageStore.subscribe(check);
  loose.subscribe(check);
  imported.subscribe(check);
  on("custom_imported", ({ rows }) => {
    if (rows.length > 0) void loadImported();
  });
  on("equation_state_saved", ({ carId, states }) => {
    if (!states || Object.keys(states).length === 0) return;
    if (carId && storedOf(carId)) {
      setSavedEquationState(carId, states);
      return;
    }
    const cur = loose.get().values;
    const allowed = new Set(cur.persist);
    const nextSaved: Record<string, PersistedPidState> = { ...cur.savedState };
    let changed = false;
    for (const [ref, snap] of Object.entries(states)) {
      if (allowed.has(ref)) {
        nextSaved[ref] = snap;
        changed = true;
      }
    }
    if (!changed) return;
    const next = { ...cur, savedState: nextSaved };
    loose.set({ values: next });
    try {
      localStorage.setItem(KEY, JSON.stringify(next));
    } catch {
      // Without storage they only last for this session.
    }
  });
  void loadImported();
}
