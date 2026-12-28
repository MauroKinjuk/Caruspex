// The way to the window "Report a problem": the button at an error, and the
// window itself, which is loaded when it opens.
import { lazy, Suspense } from "react";
import { Button } from "../components/ui";
import { translator } from "../i18n";
import { useStore } from "../lib/store";
import { problemStore, reportProblem, type Problem } from "../state/problem";

const ProblemDialog = lazy(() => import("./ProblemDialog"));

// The small button at an error message.
export function ReportButton({ error, kind = "error", failed, cable }: { error: string; kind?: string; failed?: boolean; cable?: () => Problem["cable"] }) {
  return (
    <Button small variant="ghost" icon="message" className="report-button" onClick={() => reportProblem({ kind, error, failed, cable: cable?.() })}>
      {translator("caruspex::Problem")("Problem melden")}
    </Button>
  );
}

export function ProblemHost() {
  const open = useStore(problemStore, (s) => s.open);
  return open ? (
    <Suspense>
      <ProblemDialog problem={open} />
    </Suspense>
  ) : null;
}
