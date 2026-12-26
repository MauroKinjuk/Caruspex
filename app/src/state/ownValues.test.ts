// What is kept of the owner's switches, and what the backend gets of them.
import { describe, expect, it } from "vitest";
import type { CustomRow, GarageCar } from "../api";
import { garageStore, importGarage, setOwnValues, setSavedEquationState } from "./garage";
import { cleanOwnValues, isOff, packOff, refOf, switchAll, switchValue } from "./ownValues";

const row = (key: number, name: string, pack = ""): CustomRow => ({ key, name, shortName: name, unit: "%", pack, source: "", request: "2216C1", header: "C410F1" });
const none = cleanOwnValues(null);

describe("own values", () => {
  it("are kept by what they ask, not by their key of today", () => {
    const off = switchValue(none, row(0x200000, "Fuel"), false);
    expect(isOff(off, row(0x200007, "Fuel"))).toBe(true);
    expect(isOff(off, row(0x200000, "Oil"))).toBe(false);
    expect(switchValue(off, row(0x200007, "Fuel"), true).off).toEqual([]);
  });

  it("a whole pack is one word, and one of it can come back alone", () => {
    const pack = [row(1, "A", "vag"), row(2, "B", "vag"), row(3, "C", "vag")];
    const off = switchAll(none, pack, false);
    expect(off.off).toEqual([packOff("vag")]);
    const one = switchValue(off, pack[1]!, true, pack);
    expect(pack.map((r) => isOff(one, r))).toEqual([true, false, true]);
    expect(switchAll(one, pack, true).off).toEqual([]);
  });

  it("imported later stays on when all before were switched off", () => {
    const off = switchAll(none, [row(1, "A"), row(2, "B")], false);
    expect(isOff(off, row(1, "A"))).toBe(true);
    expect(isOff(off, row(3, "C"))).toBe(false);
  });

  it("leaves out what is damaged", () => {
    const value = refOf(row(1, "A"));
    const other = refOf(row(2, "B"));
    const snap = { version: 1, equation: "TOT(0:A)", savedAtSecs: 100, slots: [] };
    expect(cleanOwnValues("no")).toEqual(none);
    expect(
      cleanOwnValues({
        off: [value, value, 5, "rm -r"],
        along: "x",
        standIns: [null, { pid: 47, value }, { pid: 47, value }, { pid: "a", value }, { pid: 5, value: "x" }],
        persist: [value, value, 42, "bad"],
        savedState: { [value]: snap, [other]: snap, broken: { version: 99 } },
      }),
    ).toEqual({
      off: [value],
      along: [],
      standIns: [{ pid: 47, value, always: false }],
      persist: [value],
      savedState: { [value]: snap },
    });
  });

  it("merges saved equation state only for persisted refs of a car", () => {
    const kept = refOf(row(1, "FuelSmooth"));
    const untagged = refOf(row(2, "Temp"));
    const snap = { version: 1, equation: "SLEW(0.05:A)", savedAtSecs: 1000, slots: [] };
    const car = { vin: "WVWZZZ1JZ3W000002", name: "Van", description: "", note: "", firstSeen: "", lastSeen: "", checks: [], fuel: [], trips: [], services: [] } as unknown as GarageCar;
    garageStore.set({ cars: [car], loaded: true, locked: false });
    setOwnValues(car.vin, { ...none, persist: [kept] });
    setSavedEquationState(car.vin, { [kept]: snap, [untagged]: snap });
    expect(cleanOwnValues(garageStore.get().cars[0]!.ownValues).savedState).toEqual({ [kept]: snap });
  });

  it("stay with the car, and a backup brings them back", () => {
    const values = { ...none, standIns: [{ pid: 0x2f, value: refOf(row(1, "Fuel")), always: true }] };
    const car = { vin: "WVWZZZ1JZ3W000001", name: "Golf", description: "", note: "", firstSeen: "", lastSeen: "", checks: [], fuel: [], trips: [], services: [] } as unknown as GarageCar;
    garageStore.set({ cars: [car], loaded: true, locked: false });
    setOwnValues(car.vin, values);
    const backup = JSON.stringify({ version: 2, cars: garageStore.get().cars });
    setOwnValues(car.vin, none);
    expect("ownValues" in garageStore.get().cars[0]!).toBe(false);
    importGarage(backup);
    expect(cleanOwnValues(garageStore.get().cars[0]!.ownValues)).toEqual(values);
  });
});
