import { useEffect, useMemo, useState } from "react";
import { checkWords, WALK_END } from "./app/walk";
import { checkExits, checkTitle, plural, shortTime } from "./app/words";
import { errorText } from "./app/workspace";
import { analyzeMacroDiagnostics, heldInputAction, type MacroDiagnostic } from "./macro-diagnostics";
import { macKeyName } from "./mac-keys";
import { simulateMacroPreview, type HypotheticalOutcome, type MacroPreview, type PreviewEvent } from "./macro-preview";
import { schemaV2StepPresentation } from "./platform-ux";
import type { InspectedSchemaV2MacroProfile, SchemaV2InputStep } from "./types";
import { useVisualConditionsDraft } from "./visual-condition-drafts";
import type { VisualRule } from "./visual-conditions";

interface Props { macro: InspectedSchemaV2MacroProfile; onSelectStep: (stepId: string) => void }
type Step = InspectedSchemaV2MacroProfile["steps"][number];

const inputName = (step: Step): string =>
  (step.type === "keyDown" || step.type === "keyUp") && step.key.platform === "macos" ? macKeyName(step.key) : heldInputAction(step as SchemaV2InputStep)?.label ?? "This";

export function macFindings({ steps, ...macro }: InspectedSchemaV2MacroProfile): (Pick<MacroDiagnostic, "stepId" | "stepIndex"> & { text: string })[] {
  return analyzeMacroDiagnostics({ ...macro, steps }).findings.flatMap(({ code, message, stepId, stepIndex }) => {
    const step = stepIndex === undefined ? undefined : steps[stepIndex];
    // A recorded key repeats while it is held.
    if (step && code === "repeated-hold" && step.type === "keyDown") return [];
    const text = !step ? message
      : code === "unmatched-release" ? `${inputName(step)} is let go, but nothing holds it down before.`
        : code === "repeated-hold" ? `${inputName(step)} is pressed again before it is let go.`
          : code === "held-at-end" ? `${inputName(step)} is still held down at the end.` : message;
    return [{ stepId, stepIndex, text }];
  });
}

/** What looks wrong in the steps, and how long they take. It does not stop a run. */
export function MacProblemsPanel({ macro, onSelectStep }: Props) {
  const findings = useMemo(() => macFindings(macro), [macro]);
  const { perRunMs, estimatedTotalMs, repeatCount } = useMemo(() => analyzeMacroDiagnostics(macro).duration, [macro]);
  return <details className="visual-conditions">
    <summary>Things to look at ({findings.length})</summary>
    {estimatedTotalMs !== null && perRunMs !== null && <p className="playback-help">
      It takes about {shortTime(estimatedTotalMs)}{(repeatCount ?? 1) > 1 ? ` for ${plural(repeatCount!, "run")}, and ${shortTime(perRunMs)} for one` : ""}. A check can make it shorter or longer.
    </p>}
    {!findings.length && <p className="playback-help">Nothing looks wrong in the steps.</p>}
    {findings.length > 0 && <ul className="findings">{findings.map(({ stepId, stepIndex, text }, index) => <li key={`${stepId ?? "macro"}-${index}`}>
      <p className="playback-help">{stepIndex !== undefined && `Step ${stepIndex + 1}: `}{text}</p>
      {stepId !== undefined && <button className="secondary-button" type="button" onClick={() => onSelectStep(stepId)}>Show step {stepIndex! + 1}</button>}
    </li>)}</ul>}
  </details>;
}

/** The moments of one run that a person would notice. */
const macMoves = ({ events }: MacroPreview, steps: readonly Step[]): PreviewEvent[] => events.filter(({ kind, stepIndex }) =>
  stepIndex !== undefined && (kind === "condition" || kind === "action" || (kind === "wait" && steps[stepIndex].type === "wait")));

/** Shows what one run would do. Nothing is clicked, typed, saved or read from the screen. */
export function MacWalkPanel({ macro, onSelectStep, resetToken }: Props & { resetToken: number }) {
  const [{ plan, error: loadError }] = useVisualConditionsDraft({ platform: macro.platform, macroId: macro.id });
  const [choices, setChoices] = useState<Record<string, HypotheticalOutcome>>({});
  const [at, setAt] = useState<number | null>(null);
  useEffect(() => { setAt(null); setChoices({}); }, [macro.id, macro.steps, plan, resetToken]);
  const walk = useMemo(() => {
    if (at === null || !plan) return null;
    try {
      const preview = simulateMacroPreview(macro, plan, choices, 1);
      return { moves: macMoves(preview, macro.steps), preview, error: "" };
    } catch (reason) { return { moves: [], preview: null, error: errorText(reason) }; }
  }, [at === null, macro, plan, choices]);

  const last = (walk?.moves.length ?? 0) - 1;
  const position = Math.min(at ?? 0, Math.max(0, last));
  const move = walk?.moves[position];
  const rule = move?.kind === "condition" ? plan?.rules.find(({ id }) => id === move.ruleId) : undefined;
  const words = (event: PreviewEvent) => rule ? checkWords(rule, choices[rule.id], event, macro.steps)
    : schemaV2StepPresentation(macro.steps[event.stepIndex!] as SchemaV2InputStep, macro.platform).title;

  return <details className="visual-conditions">
    <summary>Walk through</summary>
    <p className="playback-help">See what one run would do, step by step. Nothing is clicked, typed or saved.</p>
    {loadError && <p className="field-error" role="alert">The checks could not be opened. {loadError}</p>}
    {at === null && <div className="button-row"><button type="button" className="secondary-button" disabled={!plan} onClick={() => setAt(0)}>Start the walk</button></div>}
    {walk?.error && <p className="field-error" role="alert">This macro can’t be walked through. {walk.error}</p>}
    {walk && !walk.error && !move && <p className="playback-help">There is nothing to walk through. All steps are off.</p>}
    {move && <div role="status" className="stack">
      <strong>Step {move.stepIndex! + 1}: {words(move)}</strong>
      <p className="playback-help">{position + 1} of {last + 1}, after {shortTime(Number(move.startMs))}</p>
      {position === last && <p className="playback-help">{WALK_END[walk!.preview!.status]}</p>}
    </div>}
    {rule && <WalkAnswer rule={rule} value={choices[rule.id]} onChange={(choice) => setChoices((current) => ({ ...current, [rule.id]: choice }))} />}
    {at !== null && <div className="button-row">
      <button type="button" className="secondary-button" disabled={position <= 0} onClick={() => setAt(position - 1)}>Back</button>
      <button type="button" className="secondary-button" disabled={position >= last} onClick={() => setAt(position + 1)}>Next</button>
      {move && <button type="button" className="secondary-button" onClick={() => onSelectStep(move.stepId!)}>Show this step</button>}
      <button type="button" className="secondary-button" onClick={() => setAt(null)}>Finish</button>
    </div>}
  </details>;
}

const ANSWERS = { onMatch: "match", onMismatch: "mismatch", onTimeout: "timeout" } as const;

function WalkAnswer({ rule, value, onChange }: { rule: VisualRule; value: HypotheticalOutcome | undefined; onChange: (value: HypotheticalOutcome) => void }) {
  return <label className="field"><span>What does the check find?</span>
    <select aria-label={`What does the check find? ${checkTitle(rule)}`} value={value ?? ""} onChange={(event) => onChange(event.target.value as HypotheticalOutcome)}>
      <option value="" disabled>Choose an answer</option>
      {checkExits(rule).map(({ field, label }) => <option key={field} value={ANSWERS[field]}>{label}</option>)}
      {rule.detector.kind !== "chance" && <option value="captureFailure">The screen can’t be read</option>}
    </select></label>;
}
