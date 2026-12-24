import { useMemo } from "react";
import { analyzeMacroDiagnostics, formatDiagnosticDuration } from "./macro-diagnostics";
import type { DiagnosticMacro } from "./macro-diagnostics";

export function MacroDiagnosticsPanel({ macro, onSelectStep }: {
  macro: DiagnosticMacro;
  onSelectStep?: (stepId: string) => void;
}) {
  const { findings, duration } = useMemo(() => analyzeMacroDiagnostics(macro), [macro]);
  const total = duration.endless
    ? "No end, runs until stopped"
    : duration.longestTotalMs === duration.estimatedTotalMs
      ? formatDiagnosticDuration(duration.estimatedTotalMs)
      : `${formatDiagnosticDuration(duration.estimatedTotalMs)} to ${formatDiagnosticDuration(duration.longestTotalMs)}`;
  return <details className="visual-conditions macro-diagnostics">
    <summary>Pre-run diagnostics ({findings.length})</summary>
    <p className="playback-help">Advisory timeline checks only. These do not verify permissions, target availability, native delivery, or whether playback is safe on the current desktop.</p>
    <p className="inline-help">
      Scheduled duration: {total}. Per run: {formatDiagnosticDuration(duration.perRunMs)}. Runs: {duration.repeatCount ?? "until stopped"}.
      {duration.stopAfterMs !== null && <> Stop-after cap: {formatDiagnosticDuration(duration.stopAfterMs)} of active playback.</>}
    </p>
    {findings.length === 0 && <p className="playback-help">No timeline issues detected. Runtime safety checks still apply.</p>}
    {findings.length > 0 && <ul className="diagnostic-findings">
      {findings.map((finding, index) => <li key={`${finding.code}-${finding.stepId ?? "config"}-${index}`}>
        <p className="playback-help">{finding.stepIndex !== undefined && <>Step {finding.stepIndex + 1}: </>}{finding.message}</p>
        {finding.stepId !== undefined && onSelectStep && <button className="secondary-button" type="button" onClick={() => onSelectStep(finding.stepId!)}>Show step {finding.stepIndex! + 1}</button>}
      </li>)}
    </ul>}
    {duration.notes.map((note) => <p className="playback-help" key={note}>{note}</p>)}
  </details>;
}
