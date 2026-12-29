// "Share report" goes to anybody: neither the text nor the QR code has the
// whole VIN. The report on paper keeps it.
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { GarageCar } from "../api";
import { encodeQr, qrPath } from "../lib/qr";
import { VIN_HIDDEN } from "../lib/vin";
import { session } from "../state/session";
import { ShareDialog } from "./ShareDialog";
import { collectReportExtras, collectReportState, reportHtml } from "./report";
import { garageFacts, sessionFacts, shareText, type ShareFacts } from "./share";

vi.mock("react-dom", async (real) => ({ ...(await real<object>()), createPortal: (node: unknown) => node }));

const VINS = ["WVWZZZ1KZ6W123456", "wauzzz8z01n000417", "1HGCM82633A004352", "NHP10-1234567"];
const facts = (vin: string, car = "VW Golf"): ShareFacts => ({ car, vin, codes: ["P0300"], score: 80, date: new Date(2026, 0, 2) });

beforeEach(() => vi.stubGlobal("document", { body: {} }));

describe("share report", () => {
  it("hides the end of every VIN in the text and in the code", () => {
    for (const vin of VINS) {
      // Somebody may have named the car after its VIN as well.
      for (const f of [facts(vin), facts(vin, `Golf ${vin}`)]) {
        const text = shareText(f);
        expect(text).not.toContain(vin.slice(-VIN_HIDDEN));
        expect(text).toContain(vin.slice(0, -VIN_HIDDEN) + "*".repeat(VIN_HIDDEN));

        const html = renderToStaticMarkup(<ShareDialog facts={f} onClose={() => undefined} />);
        expect(html).toContain(qrPath(encodeQr(text, "M"), 4));
        expect(html).toContain(text);
        expect(html).not.toContain('type="checkbox"');
      }
    }
  });

  it("does so for the connected car and for one of the garage", () => {
    const vin = VINS[0]!;
    session.set({ vin });
    const car = { vin, name: "Golf", checks: [] } as unknown as GarageCar;
    for (const f of [sessionFacts(), garageFacts(car)]) {
      expect(shareText(f)).toContain("VIN: WVWZZZ1KZ6*******");
      expect(shareText(f)).not.toContain(vin.slice(-VIN_HIDDEN));
    }
  });

  it("leaves the VIN whole in the report for the workshop", async () => {
    session.set({ vin: VINS[0]! });
    expect(reportHtml(await collectReportState(), collectReportExtras())).toContain(VINS[0]);
  });
});
