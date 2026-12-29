// The tour with nothing to show: that is good news only when everything was
// read.
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";

vi.hoisted(() => vi.stubGlobal("navigator", { userAgent: "Mozilla/5.0 (Windows NT 10.0)", maxTouchPoints: 0, language: "de" }));

import { unreadText } from "../../lib/unitFaults";
import { XrayTour } from "./XrayTour";

const FINE = "jedes gefundene Steuergerät ist in Ordnung";
const shown = (haveFaults: boolean, unread: string[]) =>
  renderToStaticMarkup(
    <XrayTour tour={0} step={null} steps={[]} connected haveFaults={haveFaults} unread={unreadText(unread)} setTour={() => undefined} endTour={() => undefined} />,
  );

it("calls the car fine when all of it was read", () => {
  expect(shown(true, [])).toContain(FINE);
  expect(shown(true, [])).toContain('data-tone="good"');
});

it("names the units that kept their fault memory to themselves", () => {
  const text = shown(true, ["Airbag", "ABS"]);
  expect(text).not.toContain(FINE);
  expect(text).toContain("Fehlerspeicher nicht lesbar: Airbag, ABS.");
  expect(text).not.toContain('data-tone="good"');
});

it("does not call a fault memory empty that was not read", () => {
  const text = shown(false, []);
  expect(text).not.toContain("Kein Fehler gespeichert");
  expect(text).toContain("Der Fehlerspeicher ließ sich nicht lesen.");
});
