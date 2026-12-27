import { beforeEach, describe, expect, it, vi } from "vitest";
import type { GarageFuelChoice } from "../../api";

vi.mock("../../api", () => ({ call: vi.fn(() => Promise.resolve()) }));

const { applyFuelDiscovery, createManualCar, findCar, FUEL_LEVEL_TABLE_NAME, garageStore, importGarage, serialiseGarage, setFuelSource, setTankLitres } = await import("../../state/garage");

const SAE_012F: GarageFuelChoice = {
  id: "sae_012f",
  label: "012F (SAE %)",
  request: "012F",
  unit: "percent",
  equation: "[012F]",
  linearizedEquation: "INTERP([012F]:'fuel_level')",
  defaultIdentityTable: [[0, 0], [100, 100]],
};

describe("garage fuelSource", () => {
  beforeEach(() => {
    garageStore.set({ cars: [], loaded: true, locked: false, pendingFuelChoices: {} });
  });

  it("applies non-CAN discovery, seeds fuel_level table without overwriting existing table, and derives tank size", () => {
    const id = createManualCar("Van", "");
    applyFuelDiscovery(id, {
      kind: "selected",
      config: { primary: SAE_012F, linearized: true, userOverride: false },
      percentReading: 50,
      litresReading: 35,
      defaultFuelTable: [[0, 0], [100, 100]],
    });
    const car = findCar(id)!;
    expect(car.fuelSource?.primary.id).toBe("sae_012f");
    expect(car.fuelSource?.linearized).toBe(true);
    expect(car.lookupTables?.[FUEL_LEVEL_TABLE_NAME]).toEqual([[0, 0], [100, 100]]);
    expect(car.tankLitres).toBe(70);
    expect(car.tankSizeSource).toBe("derived");

    // Re-running discovery on an already-configured car is a no-op.
    applyFuelDiscovery(id, {
      kind: "selected",
      config: { primary: { ...SAE_012F, id: "other" }, linearized: false, userOverride: false },
      percentReading: 50,
      litresReading: 50,
      defaultFuelTable: null,
    });
    expect(findCar(id)?.fuelSource?.primary.id).toBe("sae_012f");
  });

  it("preserves user-entered tank size and records ambiguous choices", () => {
    const id = createManualCar("Truck", "");
    setTankLitres(id, 120);
    applyFuelDiscovery(id, {
      kind: "ambiguous",
      choices: [SAE_012F],
      linearized: false,
    });
    expect(garageStore.get().pendingFuelChoices[id]?.choices).toHaveLength(1);
    setFuelSource(id, { primary: SAE_012F, linearized: false, userOverride: true });
    expect(garageStore.get().pendingFuelChoices[id]).toBeUndefined();
    expect(findCar(id)?.tankLitres).toBe(120);
    expect(findCar(id)?.tankSizeSource).toBe("user");
  });

  it("round-trips fuelSource through serialiseGarage and importGarage", () => {
    const id = createManualCar("Tourer", "");
    setFuelSource(id, { primary: SAE_012F, linearized: true, userOverride: true });
    const backup = serialiseGarage();
    expect(backup).toContain("fuelSource");
    garageStore.set({ cars: [], loaded: true, locked: false, pendingFuelChoices: {} });
    expect(importGarage(backup)).toBe(1);
    expect(findCar(id)?.fuelSource?.primary.id).toBe("sae_012f");
    expect(findCar(id)?.fuelSource?.userOverride).toBe(true);
  });
});
