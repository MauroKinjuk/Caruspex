import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { GarageFuelSource } from "../../api";

vi.mock("../../lib/store", async (original) => ({
  ...(await original<typeof import("../../lib/store")>()),
  useStore: (store: { get(): object }, select: (state: object) => unknown) => select(store.get()),
}));

vi.mock("../../api", async (original) => ({
  ...(await original<object>()),
  call: vi.fn().mockResolvedValue(undefined),
  on: () => () => undefined,
}));

import { applyFuelSearch, setFuelSource, startFuelSearch } from "../../state/fuelSourceState";
import { createManualCar, findCar, garageStore, setTankLitres } from "../../state/garage";
import { session } from "../../state/session";
import { FuelSourceControl } from "./FuelSourceControl";

const LITRES: GarageFuelSource = { name: "Fuel", request: "222203", header: "17FC0076", unit: "l", source: "OBDb", enabled: true };

describe("FuelSourceControl", () => {
  let id = "";
  const page = () => renderToStaticMarkup(<FuelSourceControl car={findCar(id)!} />);

  beforeEach(() => {
    garageStore.set({ cars: [], loaded: true, locked: false, fuelSearch: {} });
    id = createManualCar("Van", "");
    session.set({ connected: true, carId: id, vin: "" });
  });

  it("says why there is no search on a connection without OBD", () => {
    const text = "Über diese Verbindung kann Caruspex den Tankstand nicht suchen";
    expect(page()).not.toContain(text);
    startFuelSearch(id);
    applyFuelSearch(id, { kind: "notConnected" });
    expect(page()).toContain(text);
  });

  it("asks for the tank size when the value comes in litres", () => {
    const text = "Trage die Tankgröße ein";
    setFuelSource(id, LITRES);
    expect(page()).toContain(text);
    setFuelSource(id, { ...LITRES, unit: "%" });
    expect(page()).not.toContain(text);
    setFuelSource(id, LITRES);
    setTankLitres(id, 60);
    expect(page()).not.toContain(text);
  });
});
