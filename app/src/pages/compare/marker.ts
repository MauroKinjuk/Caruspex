import type { DriveView } from "../../api";
import { clock, type Part } from "./part";

export interface Marker extends Part {
  at: number;
  label: string;
  beforeSeconds: number;
  afterSeconds: number;
}

// Match the millisecond precision of the chart samples.
export function markerTime(at: number): string {
  const ms = Math.round(at * 1000);
  const fraction = ms % 1000;
  return clock(Math.floor(ms / 1000)) + (fraction ? `.${String(fraction).padStart(3, "0")}` : "");
}

// Unlike ordinary zoom, a short side must never lengthen the other side.
export function makeMarker(at: number, label: string, seconds: number): Marker | null {
  if (!Number.isFinite(at) || at < 0 || at > seconds || !label.trim()) return null;
  return {
    at, label: label.trim(),
    from: Math.max(0, at - 30), to: Math.min(seconds, at + 30),
    beforeSeconds: Math.min(at, 30),
    afterSeconds: at + 30 <= seconds ? 30 : seconds - at,
  };
}

// Only the chart points from the requested part, never the recording's
// path, raw frames or other markers. Each trace has its own sample times.
export function markerClip(marker: Marker, view: DriveView) {
  const { at, label, from, to, beforeSeconds, afterSeconds } = marker;
  if (from !== view.from || to !== view.to || !view.values.length) return null;
  return {
    label,
    atSeconds: at,
    beforeSeconds,
    afterSeconds,
    partialBefore: beforeSeconds < 30,
    partialAfter: afterSeconds < 30,
    chartSeries: view.values.map(({ key, name, unit, times, values }) => ({
      key, name, unit,
      offsetsSeconds: times.map((t) => Number((t - at).toFixed(3))),
      values,
    })),
  };
}
