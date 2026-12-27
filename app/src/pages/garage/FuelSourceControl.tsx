// The fuel level source of a car: search, choose, confirm and switch off.
import { useState } from "react";
import { call } from "../../api";
import type { GarageCar, GarageFuelSource } from "../../api";
import { translator } from "../../i18n";
import { generationOf } from "../../lib/vehicleIdentity";
import { chooseFuelHit, confirmFuelSource, setFuelSource, setFuelSourceEnabled } from "../../state/fuelSourceState";
import { carKey, useGarage } from "../../state/garage";
import { session } from "../../state/session";

const tr = translator("caruspex::GaragePage");

async function carForFuel(car: GarageCar): Promise<{ brand: string; model: string; year: number; yearFrom: number; yearTo: number }> {
  const picked = car.model ? await generationOf(car.model).catch(() => null) : null;
  let brand = picked?.brand ?? "";
  let model = picked?.model ?? "";
  let year = 0;
  let yearFrom = picked?.yearFrom ?? 0;
  let yearTo = picked?.yearTo ?? 0;
  const identity = session.get().identity;
  if (!brand && identity?.generation) {
    brand = identity.generation.brand;
    model = identity.generation.model;
    yearFrom = identity.generation.yearFrom;
    yearTo = identity.generation.yearTo;
    year = identity.year ?? 0;
  }
  if (car.vin && car.vinSource !== "manual") {
    const match = await call("match_vin", { vin: car.vin }).catch(() => null);
    if (match) {
      if (!year && match.year > 0) year = match.year;
      if (!brand && match.brand) brand = match.brand;
      if (!model && match.generation) {
        brand = match.generation.brand;
        model = match.generation.model;
        yearFrom = match.generation.yearFrom;
        yearTo = match.generation.yearTo;
      }
    }
  }
  if (!year && yearFrom > 0 && yearFrom === yearTo) year = yearFrom;
  return { brand, model, year, yearFrom, yearTo };
}

function labelOf(hit: GarageFuelSource): string {
  const where = hit.header ? `${hit.request} @ ${hit.header}` : hit.request;
  return hit.name && hit.name !== hit.request ? `${hit.name} (${where})` : where;
}

export function FuelSourceControl({ car }: { car: GarageCar }) {
  const id = carKey(car);
  const search = useGarage((s) => s.fuelSearch[id]);
  const current = car.fuelSource;
  const [busy, setBusy] = useState(false);
  const [familyAsk, setFamilyAsk] = useState(false);

  const run = async (family: boolean) => {
    setBusy(true);
    setFamilyAsk(false);
    try {
      const who = await carForFuel(car);
      await call("detect_fuel_source", {
        carId: id,
        brand: who.brand,
        model: who.model,
        year: who.year,
        yearFrom: who.yearFrom,
        yearTo: who.yearTo,
        family,
      });
    } finally {
      setBusy(false);
    }
  };

  const outcome = search?.outcome;
  return (
    <div className="garage-tank-size">
      <div className="garage-manual-vin">{tr("Kraftstoffquelle")}</div>
      {current ? (
        <div className="small">
          <div>{labelOf(current)}</div>
          {current.source ? <div className="subtle">{tr("Quelle: %1", current.source)}</div> : null}
          {current.unconfirmed ? <div className="subtle">{tr("unbestätigt")}</div> : null}
          {current.otherModels ? (
            <div className="subtle">{tr("Von anderen Modellen dieses Herstellers, für dieses Auto nicht bestätigt")}</div>
          ) : null}
          <label>
            <input
              type="checkbox"
              checked={current.enabled && !current.needsConfirmation}
              onChange={(e) => setFuelSourceEnabled(id, e.target.checked)}
            />
            {tr("Diese Kraftstoffquelle verwenden")}
          </label>
          {current.needsConfirmation ? (
            <button type="button" className="btn" onClick={() => confirmFuelSource(id)}>
              {tr("Bestätigen")}
            </button>
          ) : null}
          <button type="button" className="btn" onClick={() => setFuelSource(id, undefined)}>
            {tr("Kraftstoffquelle entfernen")}
          </button>
        </div>
      ) : null}
      <button type="button" className="btn" disabled={busy} onClick={() => void run(false)}>
        {tr("Kraftstoffstand suchen")}
      </button>
      {outcome?.kind === "needModel" ? (
        <div className="small garage-tank-size-hint" role="alert">
          {tr("Marke und Baujahr sind nicht bekannt. Bitte das Auto im Katalog wählen.")}
        </div>
      ) : null}
      {outcome?.kind === "offerFamily" || familyAsk ? (
        <div className="small garage-tank-size-hint">
          <div>{tr("Für dieses Modell wurde kein Kraftstoffstand gefunden.")}</div>
          <div>{tr("Die Suche fragt Werte anderer Modelle dieses Herstellers aus denselben Jahren. Zündung einschalten und das Auto aufschließen. Steuergeräte, die die Alarmanlage auslösen können, werden nicht gefragt.")}</div>
          <button type="button" className="btn" disabled={busy} onClick={() => void run(true)}>
            {tr("Andere Modelle dieses Herstellers fragen")}
          </button>
        </div>
      ) : null}
      {outcome?.kind === "noneFound" ? (
        <div className="small garage-tank-size-hint" role="status">
          {tr("Kein Kraftstoffstand gefunden. Bitte melden, wenn dieses Auto keinen zeigt.")}
        </div>
      ) : null}
      {outcome?.kind === "choose" ? (
        <div className="small garage-tank-size-hint" role="alert">
          <div>{tr("Mehrere Kraftstoffquellen passen – bitte auswählen.")}</div>
          {outcome.choices.map((choice) => (
            <button key={`${choice.pack}-${choice.key}-${choice.request}`} type="button" className="btn" onClick={() => chooseFuelHit(id, choice)}>
              {labelOf(choice)} · {choice.source}
            </button>
          ))}
        </div>
      ) : null}
      {outcome?.kind === "selected" && outcome.needsConfirmation ? (
        <div className="small garage-tank-size-hint">
          <div>{labelOf(outcome.hit)}</div>
          <div className="subtle">{tr("Von anderen Modellen dieses Herstellers, für dieses Auto nicht bestätigt")}</div>
          <div className="subtle">{outcome.hit.source}</div>
          <button
            type="button"
            className="btn"
            onClick={() => chooseFuelHit(id, { ...outcome.hit, otherModels: true })}
          >
            {tr("Übernehmen")}
          </button>
        </div>
      ) : null}
    </div>
  );
}
