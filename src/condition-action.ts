import { detectorKinds } from "./detectors";
import { exact, integer } from "./detectors/checks";
import { parseOutcome, type VisualKey, type VisualOutcome, type VisualRule } from "./visual-conditions";

/** Check again and again until the answer is the wanted one. */
export type VisualWait = { until: "match" | "noMatch"; timeoutMs: number; intervalMs: number; onTimeout: VisualOutcome };
/** Use the centre of the match, moved by this offset, instead of the stored position of the mouse action. */
export type MatchPosition = { offsetX: number; offsetY: number };

export const MIN_WAIT_INTERVAL_MS = 50;
export const MAX_WAIT_MS = 86_400_000;
export const MAX_MATCH_OFFSET = 32_767;

export function parseWait(value: unknown): VisualWait {
  exact(value, ["until", "timeoutMs", "intervalMs", "onTimeout"]);
  if (value.until !== "match" && value.until !== "noMatch") throw new Error("Unsupported condition wait");
  if (![value.timeoutMs, value.intervalMs].every(Number.isInteger) || Number(value.timeoutMs) < 1 || Number(value.timeoutMs) > MAX_WAIT_MS || Number(value.intervalMs) < MIN_WAIT_INTERVAL_MS || Number(value.intervalMs) > MAX_WAIT_MS) {
    throw new Error(`A wait needs a time limit of at most 24 hours and at least ${MIN_WAIT_INTERVAL_MS} ms between checks`);
  }
  parseOutcome(value.onTimeout);
  // The backend's field order: recovery compares saved plans as text.
  return { until: value.until, timeoutMs: Number(value.timeoutMs), intervalMs: Number(value.intervalMs), onTimeout: value.onTimeout };
}
export function parseMatchPosition(value: unknown): MatchPosition {
  exact(value, ["offsetX", "offsetY"]);
  const { offsetX, offsetY } = value;
  integer(offsetX, -MAX_MATCH_OFFSET, MAX_MATCH_OFFSET); integer(offsetY, -MAX_MATCH_OFFSET, MAX_MATCH_OFFSET);
  return { offsetX, offsetY };
}

export function conditionOutcomes(rule: VisualRule): VisualOutcome[] {
  return [rule.onMatch, rule.onMismatch, ...(rule.wait ? [rule.wait.onTimeout] : [])];
}
export function mapConditionOutcomes(rule: VisualRule, map: (outcome: VisualOutcome) => VisualOutcome): VisualRule {
  return { ...rule, onMatch: map(rule.onMatch), onMismatch: map(rule.onMismatch), ...(rule.wait ? { wait: { ...rule.wait, onTimeout: map(rule.wait.onTimeout) } } : {}) };
}

/** Refuses combinations that would be ignored or that have no place to use. Same rules as the backend. */
export function validateConditionAction(rule: VisualRule, platform: VisualKey["platform"]) {
  if (rule.wait && rule[rule.wait.until === "match" ? "onMismatch" : "onMatch"].kind !== "stop") throw new Error("The outcome that a wait never takes must be stop");
  if (!rule.matchPosition) return;
  if (platform !== "windows") throw new Error("Using the matched place is available on Windows only");
  if (!detectorKinds[rule.detector.kind].reportsPlace) throw new Error("This kind of condition has no matched place to use");
  const [onMatch, ...others] = conditionOutcomes(rule);
  if (onMatch.kind !== "continue" || others.some((outcome) => outcome.kind === "continue")) throw new Error("An action that uses the matched place can only continue on a match");
}

/** Whether a step type can start at a matched place. A release cannot: it belongs where its press was. */
export function usesMatchedPlace(stepType: string): boolean {
  return ["mouseMove", "mouseDown", "wheel"].includes(stepType);
}

const SAME_SPOT = 4;
/** The last step of the click that a press begins, including a directly repeated press on the same spot.
 * Undefined when no release follows. Same rule as the backend. */
export function clickEnd(steps: readonly { id: string; type: string; button?: string; x?: number; y?: number }[], start: number, hasCondition: (id: string) => boolean): number | undefined {
  const press = steps[start];
  if (press?.type !== "mouseDown") return undefined;
  const sameSpot = (step: { x?: number; y?: number }) => Math.abs(step.x! - press.x!) <= SAME_SPOT && Math.abs(step.y! - press.y!) <= SAME_SPOT;
  const releaseAfter = (index: number) => {
    const next = steps.findIndex((step, at) => at > index && (step.type === "mouseUp" || step.type === "mouseDown") && step.button === press.button);
    return next >= 0 && steps[next].type === "mouseUp" ? next : undefined;
  };
  let end = releaseAfter(start);
  if (end === undefined) return undefined;
  for (let next = end + 1; next < steps.length && !hasCondition(steps[next].id); next++) {
    const step = steps[next];
    if (step.type === "wait" || (step.type === "mouseMove" && sameSpot(step))) continue;
    const release = step.type === "mouseDown" && step.button === press.button && sameSpot(step) ? releaseAfter(next) : undefined;
    if (release === undefined) break;
    end = next = release;
  }
  return end;
}

const stop: VisualOutcome = { kind: "stop" };
const proceed: VisualOutcome = { kind: "continue" };
const unlessContinue = (outcome: VisualOutcome) => outcome.kind === "continue" ? stop : outcome;

/** Turns waiting on, changes it, or turns it off. The outcome that can no longer happen becomes stop,
 * and what a mismatch did becomes the time-out outcome, because both mean that nothing was found. */
export function withWait(rule: VisualRule, wait: VisualWait | null): VisualRule {
  const { wait: previous, matchPosition, ...rest } = rule;
  const at = matchPosition ? { matchPosition } : {};
  if (!wait) return previous?.until === "match" ? { ...rest, ...at, onMismatch: previous.onTimeout } : { ...rest, ...at };
  if (wait.until === previous?.until) return { ...rest, ...at, wait };
  // Something that went away has no place to use.
  return wait.until === "noMatch" ? { ...rest, onMatch: stop, onMismatch: proceed, wait } : { ...rest, ...at, onMatch: previous ? proceed : rest.onMatch, onMismatch: stop, wait: previous ? wait : { ...wait, onTimeout: rest.onMismatch } };
}
/** Uses the matched place, or the stored position again. Every answer without a place stops continuing. */
export function withMatchPosition(rule: VisualRule, matchPosition: MatchPosition | null): VisualRule {
  const { matchPosition: _, ...rest } = rule;
  if (!matchPosition) return rest;
  return { ...mapConditionOutcomes(rest, unlessContinue), onMatch: proceed, matchPosition };
}

export function describeMatchPosition({ offsetX, offsetY }: MatchPosition): string {
  return offsetX || offsetY ? `the matched place, ${offsetX}, ${offsetY} pixels from its centre` : "the centre of the matched place";
}
