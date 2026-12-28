// A Bluetooth device with an unknown name: nothing is opened before the user
// said that it is the adapter, and one that was is not asked about again.
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, expect, it, vi } from "vitest";
import type { GarageCar } from "../../api";

const now = vi.hoisted(() => ({ answer: true, asked: 0, calls: [] as [string, unknown][] }));

// Rendering to text has no live store.
vi.mock("../../lib/store", async (original) => ({
  ...(await original<typeof import("../../lib/store")>()),
  useStore: (store: { get(): object }, select: (state: object) => unknown) => select(store.get()),
}));
vi.mock("../../api", async (original) => ({
  ...(await original<typeof import("../../api")>()),
  call: (name: string, args: unknown) => {
    now.calls.push([name, args]);
    return Promise.resolve(null);
  },
}));
vi.mock("../../components/Modal", async (original) => ({
  ...(await original<typeof import("../../components/Modal")>()),
  confirm: () => {
    now.asked++;
    return Promise.resolve(now.answer);
  },
}));

import { autoBle, BLE_KEYS, provenBle, rememberConfirmed, writeStored, type BleChoice, type ConnectLatest, type StartConnect } from "./shared";
import { useConnection } from "./useConnection";

const device: BleChoice = { id: "11:22", name: "BT-7", kinds: 1, label: "BT-7" };

async function connectWith(item: BleChoice, selected = item.id) {
  const latest = {
    current: { mode: "ble", ble: { items: [autoBle(), item], selected }, truck: false, truckRate: 0, generation: null, year: 2020, connected: false, connecting: false } as unknown as ConnectLatest,
  };
  let start: StartConnect = () => undefined;
  const Probe = () => {
    start = useConnection(latest, (_search, then) => then()).startConnect;
    return null;
  };
  renderToStaticMarkup(<Probe />);
  start();
  await Promise.resolve();
  await Promise.resolve();
  return now.calls.find(([name]) => name === "open_ble")?.[1];
}

beforeEach(() => {
  now.answer = true;
  now.asked = 0;
  now.calls = [];
  const kept = new Map<string, string>();
  vi.stubGlobal("localStorage", { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => kept.set(k, v), removeItem: (k: string) => kept.delete(k) });
});

it("opens a device with an unknown name only after a yes", async () => {
  expect(await connectWith(device)).toMatchObject({ id: "11:22", confirmed: true });
  expect(now.asked).toBe(1);
});

it("opens nothing after a no", async () => {
  now.answer = false;
  expect(await connectWith(device)).toBeUndefined();
  expect(now.asked).toBe(1);
});

it("does not ask about an adapter it knows, nor before a search", async () => {
  expect(await connectWith({ ...device, adapter: true })).toMatchObject({ confirmed: true });
  now.calls = [];
  expect(await connectWith(device, "")).toMatchObject({ id: "", confirmed: false });
  expect(now.asked).toBe(0);
});

it("remembers the adapters that answered", () => {
  expect(provenBle("11:22", [])).toBe(false);
  rememberConfirmed("11:22");
  expect(provenBle("11:22", [])).toBe(true);
  for (let i = 0; i < 8; i++) rememberConfirmed(`other-${i}`);
  expect(provenBle("11:22", [])).toBe(false);
  writeStored(BLE_KEYS.id, "33:44");
  expect(provenBle("33:44", [])).toBe(true);
  const car = { connection: { kind: "ble", device: "55:66" } } as GarageCar;
  expect(provenBle("55:66", [car])).toBe(true);
});
