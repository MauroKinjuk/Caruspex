// "Read everything" goes on when a step gets no answer (#485).
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { call } from "../api";
import { emit } from "../api/mock/runtime";
import { identifyVin } from "../lib/vehicleIdentity";
import { garageStore, touchCar } from "./garage";
import { readAllStore, readEverything, startReadAll } from "./readAll";
import { session, startSession } from "./session";

// Made up, with the maker and the model of a Renault from Colombia.
const VIN = "9FBBSRALSBM000001";

const silent = vi.hoisted(() => new Set<string>());
vi.mock("../api", async (original) => {
  const api = await original<typeof import("../api")>();
  const ask = api.call as (command: string, args?: unknown) => Promise<unknown>;
  // A worker that takes the job and never says a word about it.
  const quiet = (command: string, args?: unknown) => (silent.has(command) ? Promise.resolve() : ask(command, args));
  return { ...api, call: quiet };
});

const steps = () => readAllStore.get().steps;

beforeAll(async () => {
  startSession();
  startReadAll();
  await call("list_serial_ports").catch(() => undefined);
  // Loaded now: the clock of the tests does not wait for files.
  await identifyVin(VIN);
});

beforeEach(async () => {
  vi.useFakeTimers();
  await call("open_demo", { protocolOrder: "" });
  await vi.advanceTimersByTimeAsync(10_000);
});

afterEach(async () => {
  silent.clear();
  await call("close_adapter");
  await vi.runOnlyPendingTimersAsync();
  vi.useRealTimers();
});

// What the worker says about a car it found in the garage.
function identified(carId: string) {
  session.set({ vin: "", carId: "", identity: null });
  emit("vehicle_identified", {
    outcome: "selected",
    carId,
    vin: VIN,
    vinSource: "obd",
    fingerprint: { protocol: "4" },
    candidates: [],
    adapterMismatch: false,
  } as never);
  emit("vehicle_info", { vin: VIN, freezeCode: "", freezeRows: [] });
}

function garageCar(): string {
  garageStore.set({ cars: [], loaded: true });
  touchCar(VIN, "Renault", "", 0);
  return garageStore.get().cars[0]!.id!;
}

async function readAll() {
  const reading = readEverything();
  await vi.advanceTimersByTimeAsync(600_000);
  await reading;
}

it("names a car that is in the garage already", async () => {
  identified(garageCar());
  await readAll();
  expect(session.get().identity).not.toBeNull();
  expect(steps()).toEqual({ car: "done", faults: "done", units: "done" });
});

it("names the car when the owner chooses another one meanwhile", async () => {
  identified(garageCar());
  session.set({ carId: "car-000000000001" });
  await vi.advanceTimersByTimeAsync(1000);
  expect(session.get()).toMatchObject({ vin: VIN, carId: "car-000000000001" });
  expect(session.get().identity).not.toBeNull();
});

it("goes on with the faults when the car behind the VIN is not found", async () => {
  session.set({ vin: VIN, identity: null });
  await readAll();
  expect(steps()).toEqual({ car: "done", faults: "done", units: "done" });
});

it("goes on when a job never answers", async () => {
  for (const job of ["read_details", "read_faults", "scan_uds"]) silent.add(job);
  session.set({ vin: "", identity: null });
  await readAll();
  expect(steps()).toEqual({ car: "failed", faults: "failed", units: "failed" });
  expect(readAllStore.get().running).toBe(false);
});

it("waits for a slow car as long as the worker is at work", async () => {
  silent.add("read_faults");
  const reading = readEverything();
  await vi.advanceTimersByTimeAsync(5_000);
  expect(steps()?.faults).toBe("running");
  emit("busy", { active: true });
  await vi.advanceTimersByTimeAsync(120_000);
  expect(steps()?.faults).toBe("running");
  emit("busy", { active: false });
  await vi.advanceTimersByTimeAsync(120_000);
  await reading;
  expect(steps()?.faults).toBe("failed");
});
