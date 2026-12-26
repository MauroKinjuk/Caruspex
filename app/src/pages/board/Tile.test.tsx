// Tile display states: numeric, text on number tile, text on numeric-only
// tiles (#), missing/no-data (--), and invalid (#).
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LiveRow } from "../../api";
import type { BoardTile } from "../../state/boards";
import { live } from "../../state/session";

vi.mock("../../lib/store", async (original) => ({
  ...(await original<typeof import("../../lib/store")>()),
  useStore: (store: { get(): object }, select: (state: object) => unknown) => select(store.get()),
}));
vi.mock("../../state/liveView", () => ({
  useLive: <T,>(keys: readonly number[], pick: (row: LiveRow | undefined) => T): readonly T[] =>
    keys.map((k) => pick(live.get(k))),
}));

import { Tile, pictureOf, type Histories } from "./Tile";
import type { BoardValue } from "./values";

const KEY = 0x20_0100;

const VALUE: BoardValue = {
  ref: "own:test",
  key: KEY,
  name: "Mode",
  unit: "%",
  group: "Own values",
  range: [0, 100],
};

function row(patch: Partial<LiveRow>): LiveRow {
  return {
    pid: KEY,
    name: "Mode",
    unit: "%",
    text: "",
    value: 0,
    warn: false,
    time: 1,
    displayMin: 0,
    displayMax: 100,
    ...patch,
  };
}

function renderTile(form: BoardTile["form"], liveRow?: LiveRow): string {
  live.clear();
  if (liveRow) live.set(KEY, liveRow);
  const histories: Histories = new Map();
  const tile: BoardTile = { value: VALUE.ref, form, size: "small" };
  return renderToStaticMarkup(<Tile tile={tile} value={VALUE} histories={histories} />);
}

afterEach(() => {
  live.clear();
});

describe("pictureOf", () => {
  it("distinguishes missing, invalid, text, and numeric rows", () => {
    expect(pictureOf(undefined, [0, 100], undefined)).toBe("");
    expect(pictureOf(row({ text: "no value", reason: "No value." }), [0, 100], undefined)).toBe("m");
    expect(pictureOf(row({ text: "#", invalid: true, reason: "Type error" }), [0, 100], undefined)).toBe("i");
    expect(pictureOf(row({ text: "Idle", isText: true }), [0, 100], undefined)).toBe("tIdle");
    expect(pictureOf(row({ text: "", isText: true }), [0, 100], undefined)).toBe("t");
    expect(pictureOf(row({ value: 42 }), [0, 100], undefined)).toBe("n042");
  });
});

describe("Tile", () => {
  it("shows text on a number tile and # on numeric-only tiles", () => {
    const textRow = row({ text: "Idle", isText: true, value: 0 });

    const numHtml = renderTile("number", textRow);
    expect(numHtml).toContain("<span>Idle</span>");
    expect(numHtml).not.toContain("<span>#</span>");

    for (const form of ["round", "bar", "history"] as const) {
      const html = renderTile(form, textRow);
      expect(html, form).toContain('<div class="board-number num warn"><span>#</span></div>');
      expect(html, form).not.toContain("<span>Idle</span>");
    }
  });

  it("shows -- for missing/no-data and # for invalid data", () => {
    const missingRow = row({ text: "no value", reason: "No value.", value: 0 });
    const missingHtml = renderTile("number", missingRow);
    expect(missingHtml).toContain("<span>--</span>");
    expect(missingHtml).not.toContain("<span>#</span>");

    const invalidRow = row({ text: "#", invalid: true, reason: "Division by zero.", value: 0 });
    for (const form of ["number", "round", "bar", "history"] as const) {
      const html = renderTile(form, invalidRow);
      expect(html, form).toContain("<span>#</span>");
      expect(html, form).not.toContain("<span>--</span>");
    }
  });

  it("never renders empty text '' as 0", () => {
    const emptyText = row({ text: "", isText: true, value: 0 });
    const numHtml = renderTile("number", emptyText);
    expect(numHtml).toContain("<span></span>");
    expect(numHtml).not.toContain("<span>0</span>");
    expect(numHtml).not.toContain("<span>--</span>");

    const barHtml = renderTile("bar", emptyText);
    expect(barHtml).toContain("<span>#</span>");
  });
});
