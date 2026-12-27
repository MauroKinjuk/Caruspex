// The note tab.
import { useEffect, useRef, useState } from "react";
import type { GarageCar, GarageFuelChoice } from "../../api";
import { translator } from "../../i18n";
import { fromShown, shownUnit, toShown, useUnits } from "../../lib/units";
import { carKey, setFuelSource, setManualVin, setNote, setTankLitres, useGarage } from "../../state/garage";

const tr = translator("caruspex::GaragePage");

// The note is saved shortly after typing stops, and right away when another
// car is picked, so nothing typed gets lost.
export function NoteTab({ car }: { car: GarageCar }) {
  const [text, setText] = useState(car.note);
  const pending = useRef<{ vin: string; text: string } | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const flush = () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
    const p = pending.current;
    pending.current = null;
    if (p) setNote(p.vin, p.text);
  };

  useEffect(() => {
    flush();
    setText(car.note);
    // Only a change of car resets the field; the note itself follows below.
  }, [carKey(car)]);

  useEffect(() => {
    // A change from elsewhere (an import) shows, unless something is being typed.
    if (!pending.current && car.note !== text) setText(car.note);
  }, [car.note]);

  useEffect(() => () => flush(), []);

  const detected = !!car.vin && car.vinSource !== "manual";
  const [vin, setVin] = useState(detected ? "" : car.vin);

  useEffect(() => {
    if (!detected) setVin(car.vin);
  }, [car.vin, detected]);

  return (
    <div className="garage-tab">
      <TankSize car={car} />
      <FuelSourceControl car={car} />
      {!detected ? (
        <label className="garage-manual-vin">
          {tr("VIN (optional)")}
          <input
            className="input"
            value={vin}
            onChange={(e) => setVin(e.target.value)}
            onBlur={() => setManualVin(carKey(car), vin)}
          />
        </label>
      ) : null}
      <textarea
        className="textarea garage-note"
        aria-label={tr("Notiz")}
        value={text}
        placeholder={tr("z.B. Zahnriemen bei 180 000 km gewechselt")}
        onChange={(e) => {
          setText(e.target.value);
          pending.current = { vin: carKey(car), text: e.target.value };
          if (timer.current) clearTimeout(timer.current);
          timer.current = setTimeout(flush, 700);
        }}
      />
    </div>
  );
}

// The tank size as it is shown: in the volume unit of the user, with at most
// two decimals.
function shownTankSize(litres: number | undefined): string {
  if (litres === undefined) return "";
  return String(Number(toShown(litres, "l").toFixed(2)));
}

// What the owner typed, in litres: undefined for an empty field, null for
// something that is no tank size. A decimal comma is read like a point.
export function parseTankSize(text: string): number | undefined | null {
  const trimmed = text.trim();
  if (trimmed === "") return undefined;
  if (!/^\+?(\d+([.,]\d*)?|[.,]\d+)$/.test(trimmed)) return null;
  const shown = Number(trimmed.replace(",", "."));
  const litres = fromShown(shown, "l");
  return Number.isFinite(litres) && litres > 0 ? litres : null;
}

// The fuel tank size of the car, kept in litres and entered in the volume
// unit of the user. It may stay empty: calculations that need it then have
// no value.
function TankSize({ car }: { car: GarageCar }) {
  useUnits();
  const stored = shownTankSize(car.tankLitres);
  const [text, setText] = useState(stored);
  const [invalid, setInvalid] = useState(false);

  useEffect(() => {
    setText(stored);
    setInvalid(false);
  }, [stored, carKey(car)]);

  const commit = () => {
    // Unchanged text keeps the stored size exactly, also when it was shown
    // rounded, and keeps an estimated size an estimate.
    if (text.trim() === stored) {
      setText(stored);
      setInvalid(false);
      return;
    }
    const litres = parseTankSize(text);
    if (litres === null) {
      setInvalid(true);
      return;
    }
    setInvalid(false);
    setTankLitres(carKey(car), litres);
    if (litres === undefined) setText("");
  };

  return (
    <div className="garage-tank-size">
      <label className="garage-manual-vin">
        {tr("Tankgröße")}
        <span className="garage-tank-size-input">
          <input
            className="input"
            inputMode="decimal"
            value={text}
            placeholder={tr("nicht angegeben")}
            aria-invalid={invalid || undefined}
            onChange={(e) => setText(e.target.value)}
            onBlur={commit}
            onKeyDown={(e) => {
              if (e.key === "Enter") e.currentTarget.blur();
            }}
          />
          <span className="subtle">{shownUnit("l")}</span>
        </span>
      </label>
      {invalid ? (
        <div className="small garage-tank-size-hint" role="alert">
          {tr("Bitte eine Tankgröße größer als 0 eingeben oder das Feld leer lassen.")}
        </div>
      ) : car.tankLitres !== undefined && car.tankSizeSource === "derived" ? (
        <div className="small subtle garage-tank-size-hint">{tr("Aus Litern und Prozent geschätzt")}</div>
      ) : null}
    </div>
  );
}

const PRESET_FUEL_SOURCES: readonly GarageFuelChoice[] = [
  {
    id: "sae_012f",
    label: "012F (SAE %)",
    request: "012F",
    unit: "percent",
    equation: "[012F]",
    linearizedEquation: "INTERP([012F]:'fuel_level')",
    defaultIdentityTable: [[0, 0], [100, 100]],
  },
  {
    id: "22f42f_7e0",
    label: "22F42F @ 7E0 (%)",
    header: "7E0",
    request: "22F42F",
    unit: "percent",
    equation: "A*100/255",
    linearizedEquation: "INTERP(A:'fuel_level')*100/255",
    defaultIdentityTable: [[0, 0], [255, 255]],
  },
  {
    id: "2216c1_c410f1",
    label: "2216C1 @ C410F1 (%)",
    header: "C410F1",
    request: "2216C1",
    unit: "percent",
    equation: "INT16(A:B)*200/65535",
    linearizedEquation: "INTERP(INT16(A:B):'fuel_level')*200/65535",
    defaultIdentityTable: [[0, 0], [65535, 65535]],
  },
  {
    id: "221114_18da18f1",
    label: "221114 @ 18DA18F1 (V)",
    header: "18DA18F1",
    request: "221114",
    unit: "volts",
    equation: "A/25",
    linearizedEquation: "INTERP(A/25:'fuel_level')",
    defaultIdentityTable: [[0, 0], [10.2, 10.2]],
  },
];

function FuelSourceControl({ car }: { car: GarageCar }) {
  const id = carKey(car);
  const pending = useGarage((s) => s.pendingFuelChoices[id]);
  const current = car.fuelSource;
  const options: GarageFuelChoice[] = [];
  const addOpt = (c: GarageFuelChoice) => {
    if (!options.some((o) => o.id === c.id)) options.push(c);
  };
  if (current) addOpt(current.primary);
  if (pending) for (const c of pending.choices) addOpt(c);
  for (const c of PRESET_FUEL_SOURCES) addOpt(c);

  const selectedId = current ? current.primary.id : "";

  return (
    <div className="garage-tank-size">
      <label className="garage-manual-vin">
        {tr("Kraftstoffquelle")}
        <select
          className="input"
          value={selectedId}
          onChange={(e) => {
            const val = e.target.value;
            if (!val) {
              setFuelSource(id, undefined);
              return;
            }
            const picked = options.find((o) => o.id === val);
            if (!picked) return;
            const linearized =
              picked.unit === "volts"
                ? true
                : pending
                  ? pending.linearized
                  : current?.linearized ?? false;
            setFuelSource(id, {
              primary: picked,
              ...(current?.companionLitres ? { companionLitres: current.companionLitres } : {}),
              linearized,
              userOverride: true,
            });
          }}
        >
          <option value="">{tr("Automatisch")}</option>
          {options.map((opt) => (
            <option key={opt.id} value={opt.id}>
              {opt.label}
            </option>
          ))}
        </select>
      </label>
      {pending && !current ? (
        <div className="small garage-tank-size-hint" role="alert">
          {tr("Mehrere Kraftstoffquellen passen – bitte auswählen.")}
        </div>
      ) : current?.linearized ? (
        <div className="small subtle garage-tank-size-hint">
          {tr("Linearisierung über Tabelle fuel_level aktiv")}
        </div>
      ) : null}
    </div>
  );
}
