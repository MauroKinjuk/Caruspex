// What the user opened and pressed, and which step a page is at, for the
// history in a problem report. Only names of pages and texts of the program
// go there: a button with a name of the user on it (a car of the garage, a
// Bluetooth device) says only that something was pressed, and nothing typed
// is looked at.
import { shownText } from "../i18n";
import { onApp } from "../lib/store";
import type { PageId } from "../shell/pages";
import { noteStep as note } from "./noteStep";
import { readAllStore, STEPS } from "./readAll";
import { session, type SessionState } from "./session";

// The step "Alles auslesen" is at, and since when.
let at = "";
let since = 0;

function noteReadAll(): void {
  const { steps, running, stopping } = readAllStore.get();
  const step = running && steps ? (STEPS.find((id) => steps[id] === "running") ?? "") : "";
  // Between two steps none runs for a moment.
  if (step === at || (running && !step)) return;
  if (step) note(`read all: ${step}`);
  else if (steps) note(`read all ended: ${STEPS.map((id) => `${id} ${steps[id]}`).join(", ")}${stopping ? ", stopped" : ""}`);
  at = step;
  since = Date.now();
}

function pressed(event: Event): void {
  const target = event.target instanceof Element ? event.target.closest("button, a, [role=button], [role=tab], [role=menuitem]") : null;
  if (!target) return;
  const shown = [target.textContent, target.getAttribute("aria-label"), target.getAttribute("title")];
  const text = shown.map((s) => shownText(s?.trim() ?? "")).find(Boolean);
  note(`pressed: ${text ?? "(a button with other text)"}`);
}

// What the interface waits for right now, empty when for nothing.
export function waits(): string {
  const { unit } = readAllStore.get();
  const { connected, vin, identity, pendingIdPrompt, busy } = session.get();
  const parts: string[] = [];
  if (at) {
    const seconds = Math.round((Date.now() - since) / 1000);
    let detail = unit ? `, unit ${unit.index} of ${unit.total}` : "";
    if (at === "car" && connected && !identity) detail = vin ? ", the car behind the VIN is not known yet" : ", no VIN yet";
    parts.push(`read all: ${at} for ${seconds} s${detail}`);
  }
  if (pendingIdPrompt) parts.push("the user is asked which car it is");
  if (busy) parts.push("the connection is busy");
  return parts.join("; ");
}

// Whether the car was recognised, and if not, how far that got.
export function recognised({ identity, vin }: Pick<SessionState, "identity" | "vin">): string {
  if (identity?.known) return `yes, confidence ${identity.confidence}`;
  if (identity) return vin ? "no, the VIN fits no car of the catalogue" : "no VIN";
  return vin ? "not yet, the VIN was read" : "no VIN";
}

// Once, with the window. Returns how to stop.
export function startSteps(): () => void {
  const stops = [onApp<PageId>("navigated", (page) => note(`page: ${page}`)), readAllStore.subscribe(noteReadAll)];
  document.addEventListener("click", pressed, true);
  return () => {
    document.removeEventListener("click", pressed, true);
    for (const stop of stops) stop();
  };
}
