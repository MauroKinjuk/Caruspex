import { describe, expect, it } from "vitest";
import type { LiveRow } from "../api";
import { notANumber } from "./ownText";

const row = (pid: number, text: string, reason = ""): LiveRow => ({ pid, text, reason, name: "x", unit: "", value: 0, warn: false, time: 0, displayMin: 0, displayMax: 0 });

describe("a text where a number is needed", () => {
  it("is every text of an own value, and what is wrong", () => {
    expect(notANumber(row(0x200000, "OK"))).toBe(true);
    expect(notANumber(row(0x200000, "#", "Division by zero."))).toBe(true);
  });
  it("is not a number, no data, or a status of the standard", () => {
    expect(notANumber(row(0x200000, ""))).toBe(false);
    expect(notANumber(row(0x200000, "-", "No value in this round"))).toBe(false);
    expect(notANumber(row(0x03, "Closed loop"))).toBe(false);
  });
});
