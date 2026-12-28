import { beforeEach, describe, expect, it, vi } from "vitest";
import type { GarageFuelSource } from "../../api";

vi.mock("../../api", () => ({ call: vi.fn(() => Promise.resolve()) }));

const { createManualCar, findCar, garageStore, importGarage, serialiseGarage } = await import("../../state/garage");
const { applyFuelSearch, chooseFuelHit, confirmFuelSource, fuelStandIn, setFuelSource, setFuelSourceEnabled } = await import("../../state/fuelSourceState");

const E350: GarageFuelSource = {
  pack: "ford-e-series-1999-pwm",
  key: 7,
  name: "Fuel level",
  header: "C410F1",
  request: "2216C1",
  unit: "%",
  source: "David Lang, measurement on his own 1999 Ford E-350 V10 (J1850 PWM, C410F1)",
  enabled: true,
};

describe("garage fuelSource", () => {
  beforeEach(() => {
    garageStore.set({ cars: [], loaded: true, locked: false, fuelSearch: {} });
  });

  it("stores a value of this model with its source and lets the owner switch it off", () => {
    const id = createManualCar("Van", "");
    applyFuelSearch(id, { kind: "selected", hit: E350, enabled: true, needsConfirmation: false });
    expect(findCar(id)?.fuelSource?.request).toBe("2216C1");
    expect(findCar(id)?.fuelSource?.source).toContain("David Lang");
    expect(findCar(id)?.fuelSource?.enabled).toBe(true);
    setFuelSourceEnabled(id, false);
    expect(findCar(id)?.fuelSource?.enabled).toBe(false);
  });

  it("does not store a value from other models until the owner confirms it", () => {
    const id = createManualCar("Truck", "");
    const family = { ...E350, otherModels: true, request: "22002F", header: "7E0" };
    applyFuelSearch(id, { kind: "selected", hit: family, enabled: false, needsConfirmation: true });
    expect(findCar(id)?.fuelSource).toBeUndefined();
    chooseFuelHit(id, family);
    expect(findCar(id)?.fuelSource?.enabled).toBe(false);
    expect(findCar(id)?.fuelSource?.needsConfirmation).toBe(true);
    confirmFuelSource(id);
    expect(findCar(id)?.fuelSource?.enabled).toBe(true);
    expect(findCar(id)?.fuelSource?.needsConfirmation).toBe(false);
  });

  it("round-trips fuelSource through serialiseGarage and importGarage", () => {
    const id = createManualCar("Tourer", "");
    setFuelSource(id, E350);
    const backup = serialiseGarage();
    expect(backup).toContain("fuelSource");
    garageStore.set({ cars: [], loaded: true, locked: false, fuelSearch: {} });
    expect(importGarage(backup)).toBe(1);
    expect(findCar(id)?.fuelSource?.request).toBe("2216C1");
    expect(findCar(id)?.fuelSource?.header).toBe("C410F1");
  });

  it("rejects unitless fuel sources in fuelStandIn", () => {
    expect(fuelStandIn({ ...E350, unit: "" }, 60)).toBeUndefined();
    expect(fuelStandIn({ ...E350, unit: "%" }, undefined)?.factor).toBe(1);
    expect(fuelStandIn({ ...E350, unit: "l" }, 50)?.factor).toBe(2);
    expect(fuelStandIn({ ...E350, unit: "l" }, undefined)).toBeUndefined();
  });
});
