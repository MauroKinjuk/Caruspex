// One saved drive over time: the chart of the live values, standing still,
// and below it the smallest, mean and largest reading of every value. A
// click on one of them shows that moment. The backend thins the drive and
// reads the file again for every part, so zooming in brings back the detail.
import { useEffect, useRef, useState } from "react";
import { call } from "../../api";
import type { DriveTrace, DriveView } from "../../api";
import { SeriesStore, TimeSeriesChart } from "../../components/charts/TimeSeriesChart";
import { Button, Card, Note, Spinner, TextInput } from "../../components/ui";
import { toast } from "../../components/Toast";
import { localeNumber, translator } from "../../i18n";
import { quantity, toShown, useUnits } from "../../lib/units";
import { around, clock, moved, scaled, SHORTEST, type Part } from "./part";
import { makeMarker, markerClip, markerTime, type Marker } from "./marker";

const tr = translator("caruspex::ComparePage");

function duration(seconds: number, before: boolean) {
  const value = localeNumber(seconds, Number.isInteger(seconds) ? 0 : 3);
  const text = before ? tr("%1 s davor", value) : tr("%1 s danach", value);
  return seconds < 30 ? tr("%1 (gekürzt)", text) : text;
}

// Drawn at first, as far as the drive has them: engine and road speed,
// coolant, load.
const FIRST = [0x0c, 0x0d, 0x05, 0x04];

function firstDrawn(values: readonly DriveTrace[]): Set<number> {
  const known = FIRST.filter((key) => values.some((v) => v.key === key));
  return new Set(known.length > 0 ? known : values.slice(0, 4).map((v) => v.key));
}

function decimals(v: DriveTrace): number {
  const top = Math.max(Math.abs(toShown(v.low, v.unit, v.name)), Math.abs(toShown(v.high, v.unit, v.name)));
  return top >= 100 ? 0 : top >= 10 ? 1 : 2;
}

export function DriveOverTime({ file }: { file: string }) {
  useUnits();
  const store = useRef<SeriesStore | null>(null);
  store.current ??= new SeriesStore();
  const chart = store.current;
  const [part, setPart] = useState<Part | null>(null);
  const [view, setView] = useState<DriveView | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(true);
  const [markers, setMarkers] = useState<Marker[]>([]);
  const [time, setTime] = useState("");
  const [label, setLabel] = useState("");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let gone = false;
    setBusy(true);
    call("view_drive", { file, from: part?.from ?? null, to: part?.to ?? null })
      .then((next) => {
        if (gone) return;
        // The whole drive comes first, so this decides for every value once.
        // What the user switches on or off afterwards stays that way.
        chart.showPart(next.from, next.to, next.values, firstDrawn(next.values));
        setView(next);
        setError("");
      })
      .catch((e: unknown) => {
        if (!gone) setError(String(e));
      })
      .finally(() => {
        if (!gone) setBusy(false);
      });
    return () => {
      gone = true;
    };
  }, [chart, file, part]);

  if (error)
    return (
      <Note tone="var(--bad)" icon="alert">
        {error}
      </Note>
    );
  if (!view) return <Spinner />;
  if (view.values.length === 0 && !part)
    return (
      <Note tone="var(--warn)" icon="info">
        {tr("In dieser Datei stehen keine Messwerte, die Caruspex zeichnen kann.")}
      </Note>
    );

  const now: Part = { from: view.from, to: view.to };
  const whole = now.from <= 0 && now.to >= view.seconds;
  const at = time === "" ? NaN : Number(time);
  const draft = makeMarker(at, label, view.seconds);
  const active = time ? undefined : markers.find((m) => m === part);
  const show = (marker: Marker) => {
    setTime("");
    setPart(marker);
  };
  const save = async (marker: Marker) => {
    const clip = markerClip(marker, view);
    if (!clip) return;
    setSaving(true);
    try {
      await call("save_text_file", {
        title: tr("Diagrammdaten speichern"),
        suggestedName: `caruspex-event-${marker.at}s.json`,
        filters: [{ name: "JSON", extensions: ["json"] }],
        content: JSON.stringify(clip),
        createNew: true,
      });
    } catch (e) {
      toast(String(e), "error", 6000);
    } finally {
      setSaving(false);
    }
  };
  const moment = (v: DriveTrace, value: number, at: number) => (
    <button type="button" className="drive-moment" title={tr("Diese Stelle zeigen")} onClick={() => setPart(around(now, at, view.seconds))}>
      {quantity(value, v.unit, decimals(v), v.name)}
      <span className="subtle ltr">{clock(at)}</span>
    </button>
  );

  return (
    <Card>
      <div className="drive-tools">
        <span className="subtle">
          {whole
            ? tr("%1 min, %2 Messrunden", localeNumber(view.seconds / 60, 1), localeNumber(view.rounds, 0))
            : tr("%1 bis %2 von %3", clock(now.from), clock(now.to), clock(view.seconds))}
        </span>
        <span className="row">
          {busy ? <Spinner /> : null}
          <Button small disabled={now.from <= 0} onClick={() => setPart(moved(now, -1, view.seconds))}>
            {tr("Früher")}
          </Button>
          <Button small disabled={now.to >= view.seconds} onClick={() => setPart(moved(now, 1, view.seconds))}>
            {tr("Später")}
          </Button>
          <Button small disabled={now.to - now.from <= SHORTEST} onClick={() => setPart(scaled(now, 0.5, view.seconds))}>
            {tr("Näher heran")}
          </Button>
          <Button small disabled={whole} onClick={() => setPart(null)}>
            {tr("Ganze Fahrt")}
          </Button>
        </span>
      </div>
      <TimeSeriesChart
        store={chart}
        xTitle={tr("Zeit seit Beginn")}
        yTitle={tr("% Bereich")}
        formatTime={clock}
        marker={time ? at : active?.at}
        onPickTime={(t) => setTime(String(Math.min(view.seconds, Number(t.toFixed(3)))))}
      />
      <div className="drive-markers">
        <span className="subtle">{tr("Wähle eine Stelle im Diagramm oder gib die Sekunden ein. Markierungen bleiben nur in dieser Ansicht.")}</span>
        <form className="row" onSubmit={(e) => {
          e.preventDefault();
          if (!draft || busy) return;
          setMarkers([...markers, draft]);
          setLabel("");
          show(draft);
        }}>
          <TextInput className="drive-seconds ltr" type="number" min={0} max={view.seconds} step="any" value={time} onChange={setTime}
            aria-label={tr("Zeit seit Beginn")} placeholder="s" />
          <TextInput className="grow" dir="auto" value={label} onChange={setLabel} maxLength={100}
            aria-label={tr("Ereignis")} placeholder={tr("Ereignis")} />
          <Button small type="submit" disabled={!draft || busy}>{tr("Stelle markieren")}</Button>
        </form>
        {markers.map((m, i) => (
          <div className="row" key={i}>
            <Button small aria-pressed={active === m} variant={active === m ? "primary" : "default"} onClick={() => show(m)}>
              <bdi className="ltr">{markerTime(m.at)}</bdi> <bdi>{m.label}</bdi>
            </Button>
            <Button small icon="x" title={tr("Entfernen")} aria-label={`${tr("Entfernen")} ${markerTime(m.at)} ${m.label}`}
              onClick={() => setMarkers(markers.filter((other) => other !== m))} />
            {active === m && !busy && view.from === m.from && view.to === m.to ? (
              <>
                <span className="subtle">
                  {duration(m.beforeSeconds, true)} · {duration(m.afterSeconds, false)}
                </span>
                <Button small busy={saving} disabled={saving || !view.values.length} onClick={() => void save(m)}>
                  {tr("Diagrammdaten speichern")} (JSON)
                </Button>
              </>
            ) : null}
          </div>
        ))}
      </div>
      <p className="subtle">{tr("Ein Klick auf einen Namen blendet die Linie ein oder aus. Ein Klick auf einen Wert in der Tabelle zeigt die Stelle, an der er gemessen wurde.")}</p>
      <div className="table-wrap">
        <table className="table drive-table">
          <thead>
            <tr>
              <th>{tr("Messwert")}</th>
              <th>{tr("Kleinster")}</th>
              <th>{tr("Mittel")}</th>
              <th>{tr("Größter")}</th>
            </tr>
          </thead>
          <tbody>
            {view.values.map((v) => (
              <tr key={v.key}>
                <td>{v.name}</td>
                <td>{moment(v, v.low, v.lowAt)}</td>
                <td>{quantity(v.mean, v.unit, decimals(v), v.name)}</td>
                <td>{moment(v, v.high, v.highAt)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {view.unnamed > 0 ? <p className="subtle">{tr("Dazu enthält die Datei %1 eigene Werte oder Herstellerwerte. Die zeigt diese Ansicht noch nicht.", view.unnamed)}</p> : null}
    </Card>
  );
}
