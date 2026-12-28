import { describe, expect, it } from "vitest";
import { tuneHandlers } from "../../api/mock/areas/tune";
import { makeMarker, markerClip, markerTime } from "./marker";

describe("a marked moment in one saved drive", () => {
  it.each([
    [60, 120, 30, 90],
    [8, 120, 0, 38],
    [115, 120, 85, 120],
    [8, 19, 0, 19],
    [0, 0, 0, 0],
    [30.25, 60.25, 0.25, 60.25],
  ])("clips each side independently at %s s in a %s s drive", (at, seconds, from, to) => {
    expect(makeMarker(at, "  Stumbled here ", seconds)).toMatchObject({ at, label: "Stumbled here", from, to });
  });

  it("distinguishes points in the same second and keeps full windows at fractional times", () => {
    expect(markerTime(60)).toBe("1:00");
    expect(markerTime(60.008)).toBe("1:00.008");
    expect(makeMarker(60.008, "event", 100)).toMatchObject({ beforeSeconds: 30, afterSeconds: 30 });
  });

  it("rejects an empty label or a point outside the drive", () => {
    expect(makeMarker(8, "   ", 19)).toBeNull();
    for (const at of [-1, NaN, Infinity, 20]) expect(makeMarker(at, "event", 19)).toBeNull();
  });

  it("exports only the new view, without changing the recording or filling gaps", async () => {
    const file = "private/car.csv";
    const marker = makeMarker(8, "تردد المحرك", 19)!;
    const view = await tuneHandlers.view_drive!({ file, from: 0, to: 19 });
    const trace = view.values[0]!;
    const drive = {
      ...view, seconds: 19,
      values: [
        { ...trace, times: [0, 8, 19], values: [5, 0, 3] },
        { ...view.values[1]!, times: [8.25], values: [70] },
      ],
    };
    const original = structuredClone(drive);
    const clip = markerClip(marker, drive)!;
    expect(clip).toMatchObject({
      atSeconds: 8, label: "تردد المحرك", beforeSeconds: 8, afterSeconds: 11,
      partialBefore: true, partialAfter: true,
      chartSeries: [
        { key: trace.key, unit: trace.unit, offsetsSeconds: [-8, 0, 11], values: [5, 0, 3] },
        { offsetsSeconds: [0.25], values: [70] },
      ],
    });
    expect(JSON.stringify(clip)).not.toContain(file);
    expect(drive).toEqual(original);
    expect(markerClip(marker, { ...drive, to: 18 })).toBeNull();
    expect(markerClip(marker, { ...drive, values: [] })).toBeNull();
  });
});
