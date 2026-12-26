import { describe, expect, it } from "vitest";
import { conversion } from "./convertUnit";

const as = (value: number, from: string, to: string) => {
  const c = conversion(from, to);
  return c && Number((value * c.factor + c.offset).toFixed(3));
};

describe("an imported value in the unit of a standard PID", () => {
  it("is converted where the units measure the same", () => {
    expect(as(212, "°F", "°C")).toBe(100);
    expect(as(32, "degF", "°C")).toBe(0);
    expect(as(100, "°C", "°F")).toBe(212);
    expect(as(14.5, "psi", "kPa")).toBe(99.974);
    expect(as(100, "miles", "km")).toBe(160.934);
    expect(as(12400, "mV", "V")).toBe(12.4);
  });
  it("stays as it is with the same unit or none", () => {
    expect(as(42, "%", "%")).toBe(42);
    expect(as(42, "percent", "%")).toBe(42);
    expect(as(42, "", "%")).toBe(42);
    expect(as(800, "rpm", "1/min")).toBe(800);
  });
  it("is refused where they do not", () => {
    expect(conversion("l", "%")).toBeNull();
    expect(conversion("°C", "kPa")).toBeNull();
    expect(conversion("V", "")).toBeNull();
  });
});
