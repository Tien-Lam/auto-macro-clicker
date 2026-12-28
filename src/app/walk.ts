import type { MacroPreview, PreviewEvent, PreviewStatus } from "../macro-preview";
import { compareVariable } from "../detectors/variable";
import { describeValue } from "../flow-steps";
import type { InputStep, RunEvent, VariableValue } from "../types";
import type { VisualRule } from "../visual-conditions";
import { checkExits, checkTitle, outcomeWords, stepName } from "./words";

/** One move of a walk through a macro. Nothing is clicked, typed or looked at. */
export interface WalkMove {
  stepId: string;
  part: "step" | "check";
  atMs: number;
  text: string;
  passes: RunEvent["passes"];
  values: Record<string, VariableValue | null>;
}

const SHOWN = new Set<PreviewEvent["kind"]>(["condition", "action", "wait", "loop", "variable"]);

/** The events of a preview that a run would report, each with the repeats around it. */
export function reportedEvents(events: readonly PreviewEvent[], steps: readonly InputStep[]): (RunEvent & { event: PreviewEvent })[] {
  const passes: RunEvent["passes"] = [];
  const reported: (RunEvent & { event: PreviewEvent })[] = [];
  for (const event of events) {
    if (event.stepId === undefined || !SHOWN.has(event.kind)) continue;
    const step = steps[event.stepIndex!];
    // Typing also reports the waits between its letters.
    if (event.kind === "wait" && step.type !== "wait") continue;
    reported.push({ kind: event.kind === "condition" ? "check" : "step", stepId: event.stepId, passes: passes.map((pass) => ({ ...pass })), run: event.run, atMs: Number(event.startMs), event });
    if (event.kind !== "loop") continue;
    const inner = passes[passes.length - 1];
    if (step.type === "loopStart") passes.push({ pass: 1, count: step.count });
    else if (inner && inner.pass < inner.count) inner.pass += 1;
    else passes.pop();
  }
  return reported;
}

export function walkMoves(preview: MacroPreview, steps: readonly InputStep[], rules: readonly VisualRule[], choices: Readonly<Record<string, string>>): WalkMove[] {
  const moves: WalkMove[] = [];
  for (const { kind, stepId, passes, atMs, event } of reportedEvents(preview.events, steps)) {
    const step = steps[event.stepIndex!];
    const rule = rules.find((item) => item.beforeStepId === stepId);
    const last = moves[moves.length - 1];
    if (step.type === "mouseMove" && kind === "step" && last?.part === "step" && steps.find(({ id }) => id === last.stepId)?.type === "mouseMove") {
      moves[moves.length - 1] = { ...last, stepId, atMs };
      continue;
    }
    moves.push({ stepId, part: kind, atMs, passes, values: event.values ?? {}, text: kind === "check" && rule ? checkWords(rule, choices[rule.id], event, steps) : stepName(step, Boolean(rule?.matchPosition)) });
  }
  return moves;
}

export function checkWords(rule: VisualRule, choice: string | undefined, { values = {} }: PreviewEvent, steps: readonly { id: string; type: string }[]): string {
  let field = choice === "match" ? "onMatch" : choice === "timeout" ? "onTimeout" : choice === "mismatch" ? "onMismatch" : null;
  let because = "";
  if (rule.detector.kind === "variable" && typeof values[rule.detector.name] !== "object") {
    const matches = compareVariable(rule.detector, values[rule.detector.name] ?? undefined);
    if (matches === null) return `${checkTitle(rule)}: this can’t be compared, so the macro stops.`;
    field = matches ? "onMatch" : "onMismatch";
    because = ` It is ${describeValue(values[rule.detector.name]!)}.`;
  }
  const exit = checkExits(rule).find((item) => item.field === field);
  return exit ? `${checkTitle(rule)}. ${exit.label}: ${outcomeWords(rule, exit.outcome, steps)}.${because}` : `${checkTitle(rule)}: what if?`;
}

export const WALK_END: Record<PreviewStatus, string> = {
  complete: "This is the end of the macro.",
  conditionStop: "The macro stops here.",
  awaitingOutcome: "Choose an answer to go on.",
  captureFailure: "The macro stops here, because the screen could not be read.",
  heldGuardRefusal: "The macro stops here: a check can’t be made while a key or button is held down.",
  variableError: "The macro stops here with an error.",
  durationLimit: "The time is up, so the macro stops here.",
  truncated: "The walk ends here. The macro itself goes on.",
};

export function passWords(passes: RunEvent["passes"]): string {
  return passes.map(({ pass, count }) => `${pass} of ${count}`).join(", ");
}
