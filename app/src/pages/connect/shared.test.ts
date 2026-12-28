import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { initialMode, rememberMode, wifiAddress } from "./shared";

beforeEach(() => {
  const stored = new Map<string, string>();
  vi.stubGlobal("localStorage", { getItem: (k: string) => stored.get(k) ?? null, setItem: (k: string, v: string) => stored.set(k, v) });
});
afterEach(() => vi.unstubAllGlobals());

test("Wi-Fi uses the default port only when the port is omitted", () => {
  expect(wifiAddress(" adapter.test ")).toEqual({ host: "adapter.test", port: 35000 });
  expect(wifiAddress("192.168.0.10:1234 ")).toEqual({ host: "192.168.0.10", port: 1234 });
  expect(wifiAddress("adapter.test:1")?.port).toBe(1);
  expect(wifiAddress("adapter.test:65535")?.port).toBe(65535);
});

test("Wi-Fi rejects incomplete addresses and invalid ports instead of connecting to a numeric prefix", () => {
  for (const port of ["35000abc", "", "0", "-1", "65536", "12.5", "1e3", "12:34"]) {
    expect(wifiAddress(`adapter.test:${port}`)).toBeNull();
  }
  expect(wifiAddress(":35000")).toBeNull();
  expect(wifiAddress(" ")).toBeNull();
});

test("a remembered way wins only where the system has it", () => {
  expect([initialMode("desktop"), initialMode("android"), initialMode("ios")]).toEqual(["cable", "ble", "ble"]);
  rememberMode("wifi");
  expect([initialMode("desktop"), initialMode("android"), initialMode("ios")]).toEqual(["wifi", "wifi", "wifi"]);
  rememberMode("cable");
  expect(initialMode("ios")).toBe("ble");
  expect(initialMode("android")).toBe("cable");
  // The car on a Wi-Fi of its own, and a CAN interface on the Wi-Fi.
  rememberMode("enet");
  expect([initialMode("desktop"), initialMode("android"), initialMode("ios")]).toEqual(["enet", "enet", "enet"]);
  rememberMode("can");
  expect([initialMode("desktop"), initialMode("android"), initialMode("ios")]).toEqual(["can", "can", "can"]);
});
