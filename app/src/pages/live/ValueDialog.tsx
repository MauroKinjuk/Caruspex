// The switches of one imported or pack value for this car: whether it is asked
// at all, read along with every measurement, or stands in for a standard PID.
import { useMemo } from "react";
import { createPortal } from "react-dom";
import type { CustomRow, PidInfo } from "../../api";
import { Modal } from "../../components/Modal";
import { Button, Check, Segmented, Select } from "../../components/ui";
import { translator } from "../../i18n";
import { conversion } from "../../lib/convertUnit";
import { isOff, refOf, switchValue, type OwnValues } from "../../state/ownValues";

const tr = translator("caruspex::LivePage");

export default function ValueDialog({
  row,
  pack,
  table,
  values,
  onChange,
  onClose,
}: {
  row: CustomRow;
  // All values of its pack.
  pack?: readonly CustomRow[];
  table: readonly PidInfo[];
  values: OwnValues;
  onChange: (values: OwnValues) => void;
  onClose: () => void;
}) {
  const ref = refOf(row);
  const on = !isOff(values, row);
  const mine = values.standIns.find((s) => s.value === ref);
  // Only the first value of a PID, and only where the units go together.
  const standard = useMemo(
    () =>
      table
        .filter((p) => p.pid !== 0 && p.key === p.pid && !p.isText && conversion(row.unit, p.unit))
        .sort((a, b) => a.name.localeCompare(b.name)),
    [table, row],
  );
  const standFor = (pid: number, always: boolean) =>
    onChange({
      ...values,
      // One value for a PID, one PID for a value.
      standIns: [...values.standIns.filter((s) => s.value !== ref && s.pid !== pid), ...(pid < 0 ? [] : [{ pid, value: ref, always }])],
    });

  // Outside the page: its slot is transformed, which would move the dialog.
  return createPortal(
    <Modal
      small
      title={row.name}
      icon="sliders"
      onClose={onClose}
      footer={
        <Button variant="primary" onClick={onClose}>
          {tr("Fertig")}
        </Button>
      }
    >
      <div className="live-value-dialog">
        <Check checked={on} onChange={(v) => onChange(switchValue(values, row, v, pack))}>
          {tr("Diesen Wert abfragen")}
        </Check>
        <p className="hint">{tr("Ausgeschaltet wird er nie gefragt und nie berechnet, egal welche Seite offen ist.")}</p>
        {row.alarm ? null : (
          <>
            <Check
              checked={on && values.along.includes(ref)}
              disabled={!on}
              onChange={(v) => onChange({ ...values, along: v ? [...values.along, ref] : values.along.filter((r) => r !== ref) })}
            >
              {tr("Bei jeder Messung mitlesen")}
            </Check>
            <p className="hint">{tr("Auch wenn ihn gerade keine Seite zeigt. So steht er in jeder Aufzeichnung.")}</p>
            <label className="live-value-standard">
              {tr("Als Standardwert verwenden")}
              <Select
                value={mine?.pid ?? -1}
                disabled={!on}
                options={[{ value: -1, label: tr("Nein") }, ...standard.map((p) => ({ value: p.pid, label: `${p.name} (${p.unit})` }))]}
                onChange={(pid) => standFor(pid, mine?.always ?? false)}
              />
            </label>
            {mine ? (
              <Segmented
                value={mine.always ? "always" : "missing"}
                options={[
                  { value: "missing", label: tr("Wenn er dem Auto fehlt") },
                  { value: "always", label: tr("Immer") },
                ]}
                onChange={(v) => standFor(mine.pid, v === "always")}
              />
            ) : null}
            <p className="hint">{tr("Kacheln, Tafeln, Bordcomputer und Aufzeichnungen zeigen dann diesen Wert. Die Einheit wird umgerechnet.")}</p>
          </>
        )}
        <p className="hint">{tr("Gespeichert für dieses Auto.")}</p>
      </div>
    </Modal>,
    document.body,
  );
}
