import { describe, expect, it } from "vitest";
import { repairInput, repairIssueUrl } from "./RepairAnswer";

const repair = { when: "2026-12-26T10:00:00", code: "P0171", part: "hose", note: "Riss & Loch", brand: "Audi", model: "Audi A4 (B7)", year: 2007, holds: true };

describe("a shared repair", () => {
  it("says the code, the kind of car and the answer, and nothing else", () => {
    const input = repairInput(repair, "WAUZZZ8E07A000001");
    const said = Object.entries(input).filter(([key, value]) => value && key !== "vin");
    expect(Object.fromEntries(said)).toEqual({
      kind: "repair",
      words: "Riss & Loch",
      details: "code: P0171\npart: hose\nholds: yes",
      brand: "Audi",
      model: "Audi A4 (B7)",
      year: 2007,
    });
  });
  it("opens an issue with the text that was on screen", () => {
    const url = new URL(repairIssueUrl(repair, '{"kind":"repair","words":"Riss & Loch"}'));
    expect(url.searchParams.get("title")).toBe("Repair: P0171, hose");
    expect(url.searchParams.get("body")).toContain('{"kind":"repair","words":"Riss & Loch"}');
  });
});
