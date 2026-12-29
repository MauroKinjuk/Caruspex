import { useEffect, useState } from "react";
import { call, type ProblemReports } from "../api";
import { Button } from "../components/ui";
import { translator } from "../i18n";
import { useStore } from "../lib/store";
import { shortDateTime } from "../pages/garage/shared";
import { problemStore } from "../state/problem";

const tr = translator("caruspex::Problem");

// "My reports" in the settings: what waits and the numbers of what was sent.
export function MyReports() {
  const open = useStore(problemStore, (s) => s.open);
  const [reports, setReports] = useState<ProblemReports | null>(null);
  const load = () => void call("problem_reports").then(setReports).catch(() => undefined);
  // Again after the window was closed.
  useEffect(load, [open]);
  if (!reports || reports.waiting.length + reports.sent.length === 0) return null;
  const forget = (id: string) => void call("problem_forget", { id }).then(load);
  const when = (seconds: number) => shortDateTime(new Date(seconds * 1000).toISOString());
  return (
    <div className="problem-list">
      <h3 className="section-title">{tr("Meine Meldungen")}</h3>
      <ul>
        {reports.waiting.map((r) => (
          <li key={r.id}>
            <span className="muted">{when(r.when)}</span>
            <span className="grow">{tr("Wird später gesendet")}</span>
            <Button small variant="ghost" icon="trash" title={tr("Löschen")} onClick={() => forget(r.id)} />
          </li>
        ))}
        {reports.sent.map((r) => (
          <li key={`${r.number}${r.when}`}>
            <span className="muted">{when(r.when)}</span>
            <strong className="mono selectable ltr">{r.number}</strong>
            <span className="grow problem-title">{r.title}</span>
          </li>
        ))}
      </ul>
      <div className="row">
        <span className="hint grow">{tr("Diese Liste liegt nur auf diesem Gerät.")}</span>
        {reports.sent.length > 0 ? (
          <Button small variant="ghost" onClick={() => forget("")}>
            {tr("Liste leeren")}
          </Button>
        ) : null}
      </div>
    </div>
  );
}
