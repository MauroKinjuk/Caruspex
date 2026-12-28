// What of the interface gets into the history of a problem report.
import { afterAll, afterEach, describe, expect, it, vi } from "vitest";

const notes: string[] = [];
vi.mock("../api", async (original) => ({
  ...(await original<typeof import("../api")>()),
  call: (name: string, args: { text: string }) => {
    if (name === "note_step") notes.push(args.text);
    return Promise.resolve(null);
  },
}));

import { t } from "../i18n";
import { emitApp } from "../lib/store";
import { readAllStore, readEverything } from "./readAll";
import { session } from "./session";
import { recognised, startSteps, waits } from "./steps";

class FakeElement {
  constructor(public textContent: string, private label: string | null = null) {}
  closest = () => this;
  getAttribute = (name: string) => (name === "aria-label" ? this.label : null);
}
let click: (event: unknown) => void = () => undefined;
vi.stubGlobal("Element", FakeElement);
vi.stubGlobal("document", { addEventListener: (_: string, fn: typeof click) => (click = fn), removeEventListener: () => undefined });
const stop = startSteps();

const car = { steps: { car: "running", faults: "waiting", units: "waiting" }, running: true } as const;

afterAll(() => stop());

afterEach(() => {
  notes.length = 0;
});

describe("the steps in a report", () => {
  it("name pages and buttons, never what the user named", () => {
    const text = t("caruspex::Problem", "Problem melden");
    emitApp("navigated", "faults");
    click({ target: new FakeElement(` ${text} `) });
    click({ target: new FakeElement("", text) });
    click({ target: new FakeElement("Omas Golf M-AB 123") });
    expect(notes).toEqual(["page: faults", "pressed: Problem melden", "pressed: Problem melden", "pressed: (a button with other text)"]);
  });

  // Issue 485: it hung at the car, and nothing said what it waited for.
  it("say what reading everything waits for", () => {
    session.set({ connected: true, vin: "WAUZZZ8Z01N000417", identity: null });
    readAllStore.set({ ...car });
    expect(notes).toEqual(["read all: car"]);
    expect(waits()).toBe("read all: car for 0 s, the car behind the VIN is not known yet");
    expect(recognised(session.get())).toBe("not yet, the VIN was read");
    readAllStore.set({ steps: { car: "done", faults: "failed", units: "stopped" }, running: false });
    expect(notes.at(-1)).toBe("read all ended: car done, faults failed, units stopped");
    expect(waits()).toBe("");
    session.set({ connected: false, vin: "" });
  });

  it("say when reading everything gave up waiting", async () => {
    vi.useFakeTimers();
    session.set({ connected: true, vin: "", identity: null });
    const reading = readEverything();
    await vi.advanceTimersByTimeAsync(5_000);
    expect(waits()).toBe("read all: car for 5 s, no VIN yet");
    session.set({ vin: "WAUZZZ8Z01N000417" });
    await vi.advanceTimersByTimeAsync(10_000);
    expect(notes).toEqual(["read all: car", "read all gives up on this step: 15 s without a word from an idle connection"]);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(notes.slice(2)).toEqual(["read all goes on without the car: not found behind the VIN in 10 s", "read all: faults"]);
    session.set({ busy: true });
    await vi.advanceTimersByTimeAsync(400_000);
    await reading;
    expect(notes).toContain("read all gives up on this step: 180 s without a word from a busy connection");
    expect(notes.at(-1)).toBe("read all ended: car done, faults failed, units failed");
    session.set({ connected: false, vin: "", busy: false });
    vi.useRealTimers();
  });
});
