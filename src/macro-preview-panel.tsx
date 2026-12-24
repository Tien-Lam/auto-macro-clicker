import { useEffect, useId, useState } from "react";
import type { DiagnosticMacro } from "./macro-diagnostics";
import { formatDiagnosticDuration } from "./macro-diagnostics";
import { hypotheticalOutcomes, simulateMacroPreview, PREVIEW_MAX_EVENTS, PREVIEW_MAX_RUNS } from "./macro-preview";
import type { HypotheticalOutcome, MacroPreview, PreviewStatus } from "./macro-preview";
import { detectorKinds } from "./detectors";
import { useVisualConditionsDraft } from "./visual-condition-drafts";
import type { VisualPlan } from "./visual-conditions";

const statusLabels: Record<PreviewStatus, string> = {
  complete: "Configured scenario complete",
  conditionStop: "Hypothetical condition stop",
  awaitingOutcome: "Awaiting hypothetical outcome",
  captureFailure: "Hypothetical capture failure",
  heldGuardRefusal: "Hypothetical held-input refusal",
  variableError: "Playback would stop with an error",
  durationLimit: "Scheduled stop-after cap",
  truncated: "Preview truncated — not complete",
};
const outcomeLabels: Record<HypotheticalOutcome, string> = {
  match: "Hypothetical match", mismatch: "Hypothetical mismatch", timeout: "Hypothetical time-out", captureFailure: "Hypothetical capture failure",
};
const tracePageSize = 25;
function time(value: string) {
  const exact = BigInt(value);
  return exact <= BigInt(Number.MAX_SAFE_INTEGER) ? formatDiagnosticDuration(Number(exact)) : `${value} ms (exact scheduled)`;
}
interface Snapshot {
  macro: DiagnosticMacro;
  plan: VisualPlan;
  source: string;
  choices: Readonly<Record<string, HypotheticalOutcome>>;
  budget: string;
  resetToken: number;
  result: MacroPreview;
}

/** Advisory UI only. The provider loads an existing plan through read-only IPC. */
export function MacroPreviewPanel({ macro, onSelectStep, resetToken = 0 }: {
  macro: DiagnosticMacro;
  onSelectStep?: (stepId: string) => void;
  resetToken?: number;
}) {
  const platform = "platform" in macro ? macro.platform : "windows";
  const [draft] = useVisualConditionsDraft({ platform, macroId: macro.id });
  const [source, setSource] = useState("saved");
  const [choices, setChoices] = useState<Record<string, HypotheticalOutcome>>({});
  const [budget, setBudget] = useState("10");
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [cursor, setCursor] = useState(0);
  const [error, setError] = useState("");
  const headingId = useId();
  const plan = source === "saved" ? draft.sourcePlan : draft.plan;
  useEffect(() => { setSnapshot(null); setCursor(0); setError(""); setChoices({}); }, [macro, plan, source, resetToken]);
  const current = snapshot && snapshot.macro === macro && snapshot.plan === plan && snapshot.source === source && snapshot.choices === choices && snapshot.budget === budget && snapshot.resetToken === resetToken ? snapshot : null;
  const result = current?.result;
  const event = result?.events[cursor];
  const pageStart = Math.floor(cursor / tracePageSize) * tracePageSize;
  const rules = plan?.rules.filter(rule => rule.enabled) ?? [];
  const unavailable = !plan || draft.busy;

  return <details className="visual-conditions macro-preview" aria-labelledby={headingId}>
    <summary id={headingId}>Macro preview &amp; debugging</summary>
    <p className="playback-help">Input-free, hypothetical simulation of current editor input and the chosen visual plan. No input, capture, focus, permission request, or save occurs. Inactive profiles stay inactive.</p>
    <p className="inline-help">Scheduled time excludes native overhead, screen evaluation, pauses, and cleanup. Pointer positions are stored coordinates, not validated desktop destinations. This is not a readiness or safe-playback check.</p>
    <label className="field"><span>Preview visual source</span><select value={source} onChange={event => setSource(event.target.value)}>
      <option value="saved">Saved visual conditions</option><option value="draft">Current visual-condition draft</option>
    </select></label>
    <p className="inline-help">{source === "saved" ? "Saved visual plan; editor input may include unsaved changes." : `Current visual draft${draft.dirty ? " (unsaved)" : " (same as saved)"}; nothing is saved by preview.`} Source and scenario changes clear the trace.</p>
    {!plan && <p role={draft.error ? "alert" : "status"} className={draft.error ? "field-error" : "inline-help"}>{draft.error ? `Preview unavailable: ${draft.error}. No guard-free fallback is used.` : "Loading the visual plan before preview…"}</p>}
    {draft.busy && <p className="inline-help">Wait for the existing visual operation to finish before building a preview.</p>}
    {rules.length > 0 && <fieldset className="visual-fields" disabled={unavailable}><legend>Hypothetical visual outcomes</legend>
      <p className="playback-help">Choices apply every time that condition is reached, including repeats. Unspecified pauses the preview; it never assumes a real pixel match. A condition on a variable is worked out from the steps, and uses its choice here only when the value comes from the screen.</p>
      {rules.map((rule, index) => <label className="field" key={rule.id}><span>Hypothetical outcome for condition {index + 1} (before step {macro.steps.findIndex(step => step.id === rule.beforeStepId) + 1})</span>
        <select value={Object.prototype.hasOwnProperty.call(choices, rule.id) ? choices[rule.id] : ""} onChange={event => {
          const next = { ...choices, [rule.id]: event.target.value as HypotheticalOutcome };
          if (!event.target.value) delete next[rule.id];
          setChoices(next); setSnapshot(null); setCursor(0); setError("");
        }}><option value="">Unspecified — pause here</option>{hypotheticalOutcomes(rule).filter((item) => item !== "captureFailure" || detectorKinds[rule.detector.kind].usesScreen).map((item) => <option key={item} value={item}>{outcomeLabels[item]}</option>)}</select>
      </label>)}
    </fieldset>}
    <label className="field"><span>Preview run budget</span><input type="number" min="1" max={PREVIEW_MAX_RUNS} step="1" value={budget} onChange={event => { setBudget(event.target.value); setSnapshot(null); setCursor(0); setError(""); }} /></label>
    <p className="inline-help">At most {PREVIEW_MAX_RUNS} runs and {PREVIEW_MAX_EVENTS} events. Budget exhaustion is truncation, not completion. No wall-clock waiting is performed.</p>
    <div className="button-row"><button type="button" className="secondary-button" disabled={unavailable} onClick={() => {
      if (!plan) return;
      try {
        const simulated = simulateMacroPreview(macro, plan, choices, Number(budget));
        setSnapshot({ macro, plan, source, choices, budget, resetToken, result: simulated }); setCursor(0); setError("");
      } catch (failure) { setSnapshot(null); setError(failure instanceof Error ? failure.message : String(failure)); }
    }}>Build input-free preview</button>
      <button type="button" className="secondary-button" disabled={!current && !error} onClick={() => { setSnapshot(null); setCursor(0); setError(""); }}>Clear preview</button></div>
    {error && <p className="field-error" role="alert">Preview unavailable: {error} No native action was taken.</p>}
    {result && <>
      <p className="playback-help" role="status">Preview result: {statusLabels[result.status]}. {result.reason}</p>
      {result.notes.map(note => <p className="inline-help" key={note}>{note}</p>)}
      <dl className="inspection-list"><div><dt>Scheduled total</dt><dd>{time(result.elapsedMs)}</dd></div><div><dt>Scheduled active time</dt><dd>{time(result.activeMs)}</dd></div>
        <div><dt>Completed hypothetical runs</dt><dd>{result.completedRuns}{result.configuredRuns === null ? " (runs until stopped)" : ` of ${result.configuredRuns}`}</dd></div><div><dt>Terminal hypothetical held inputs</dt><dd>{result.heldCount} (no cleanup sent or verified)</dd></div></dl>
      {event && <section className="preview-event" aria-label="Current preview event">
        <h3>Event {cursor + 1} of {result.events.length}</h3>
        <p className="playback-help">Run {event.run}{event.stepIndex !== undefined ? ` · Step ${event.stepIndex + 1}` : ""} · {event.kind}</p>
        <p>{event.description}</p>
        <p className="inline-help">Scheduled interval: {time(event.startMs)} → {time(event.endMs)}</p>
        <p className="playback-help">Hypothetical held inputs after event: {event.heldCount ? event.held.join(", ") : "None"}{event.heldCount > event.held.length ? ` (first ${event.held.length} of ${event.heldCount})` : ""}.</p>
        {event.stepId && onSelectStep && <button type="button" className="secondary-button" onClick={() => onSelectStep(event.stepId!)}>Show current preview step</button>}
      </section>}
      <div className="button-row preview-navigation"><button type="button" className="secondary-button" disabled={cursor <= 0} onClick={() => setCursor(0)}>First preview event</button>
        <button type="button" className="secondary-button" disabled={cursor <= 0} onClick={() => setCursor(index => index - 1)}>Previous preview event</button>
        <button type="button" className="secondary-button" disabled={cursor >= result.events.length - 1} onClick={() => setCursor(index => index + 1)}>Next preview event</button>
        <button type="button" className="secondary-button" disabled={cursor >= result.events.length - 1} onClick={() => setCursor(result.events.length - 1)}>Last preview event</button></div>
      <details className="preview-trace"><summary>Scheduled trace (page {Math.floor(cursor / tracePageSize) + 1})</summary>
        <ol start={pageStart + 1}>{result.events.slice(pageStart, pageStart + tracePageSize).map((item, offset) => <li key={pageStart + offset}>
          <button type="button" className="secondary-button" aria-current={pageStart + offset === cursor ? "step" : undefined} aria-label={`Inspect preview event ${pageStart + offset + 1}`} onClick={() => setCursor(pageStart + offset)}>
            Run {item.run}{item.stepIndex !== undefined ? ` · Step ${item.stepIndex + 1}` : ""} · {item.description} · {time(item.endMs)}
          </button></li>)}</ol>
        <div className="button-row"><button type="button" className="secondary-button" disabled={pageStart === 0} onClick={() => setCursor(pageStart - tracePageSize)}>Previous trace page</button>
          <button type="button" className="secondary-button" disabled={pageStart + tracePageSize >= result.events.length} onClick={() => setCursor(pageStart + tracePageSize)}>Next trace page</button></div>
      </details>
      <details className="preview-findings"><summary>Branch and hold diagnostics ({result.findings.length}{result.omittedFindings ? ` shown; ${result.omittedFindings} omitted` : ""})</summary>
        <p className="playback-help">Graph reachability considers configured match/mismatch branches, not native failures or timing caps. Hold findings describe only this hypothetical scenario, not every possible path.</p>
        {result.findings.length === 0 && <p className="inline-help">No branch/hold findings in this bounded scenario. This does not establish safe native playback.</p>}
        <ul className="diagnostic-findings">{result.findings.map((item, index) => <li key={index}><p className="playback-help">{item.stepIndex !== undefined ? `Step ${item.stepIndex + 1}: ` : ""}{item.run !== undefined ? `Run ${item.run}: ` : ""}{item.message}</p>
          {item.stepId && onSelectStep && <button type="button" className="secondary-button" onClick={() => onSelectStep(item.stepId!)}>Show preview finding step {item.stepIndex! + 1}</button>}</li>)}</ul>
        {result.scenarioUnvisitedStepIds.length > 0 && <p className="inline-help">{result.scenarioUnvisitedStepIds.length} enabled action(s) were not reached in this completed/stopped scenario. This does not mean they are unreachable under other hypotheses.</p>}
      </details>
    </>}
  </details>;
}
