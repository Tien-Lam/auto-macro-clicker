import type { InputStep, VariableChange, VariableValue } from "./types";

/** Steps that steer the macro and send no input: loops and variables. */
export type FlowStep = Extract<InputStep, { type: "loopStart" | "loopEnd" | "setVariable" }>;
/** A loop start and its loop end, as positions in the list they were found in. */
export interface StepLoop { start: number; end: number; count: number }
type LoopMarker = { type: string; enabled: boolean };

export const MAX_LOOP_PASSES = 1_000_000;
/** Mirrors the native pause between two passes. */
export const LOOP_PASS_PAUSE_MS = 1;
export const MAX_VARIABLE_NAME = 40;
const MAX_VARIABLE_TEXT = 10_000;
const MAX_VARIABLE_NUMBER = 1_000_000_000;
export const FLOW_STEP_FIELDS: Record<FlowStep["type"], readonly string[]> = {
  loopStart: ["count"],
  loopEnd: [],
  setVariable: ["name", "change"],
};

export function isFlowStep(step: { type?: unknown }): step is FlowStep {
  return typeof step.type === "string" && Object.prototype.hasOwnProperty.call(FLOW_STEP_FIELDS, step.type);
}

/** Numbers keep six decimals, so that ten steps of 0.1 make exactly 1. */
function keptNumber(value: number): number {
  return Math.sign(value) * Math.round(Math.abs(value) * 1_000_000) / 1_000_000;
}
const isObject = (value: unknown, fields: string[]): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value) &&
  Object.keys(value).length === fields.length && fields.every((field) => field in value);

/** Mirrors the native checks. It does not trust the types, so imports can use it too. */
export function variableNameProblem(name: unknown): string | null {
  const valid = typeof name === "string" && name !== "" && name.trim() === name &&
    [...name].length <= MAX_VARIABLE_NAME && !/[\u0000-\u001f\u007f-\u009f]|\p{Surrogate}/u.test(name);
  return valid ? null : `A variable needs a name of 1 to ${MAX_VARIABLE_NAME} characters without spaces around it.`;
}
function variableNumberProblem(value: unknown): string | null {
  return typeof value === "number" && Math.abs(value) <= MAX_VARIABLE_NUMBER && keptNumber(value) === value
    ? null : "A number must be between -1,000,000,000 and 1,000,000,000 with at most 6 decimals.";
}
export function variableValueProblem(value: unknown): string | null {
  if (typeof value !== "string") return variableNumberProblem(value);
  if ([...value].length > MAX_VARIABLE_TEXT) return `Text in a variable can have at most ${MAX_VARIABLE_TEXT.toLocaleString("en-US")} characters.`;
  return /[\u0000-\u0008\u000b-\u001f\u007f-\u009f]|\p{Surrogate}/u.test(value) ? "Text in a variable contains an unsupported character." : null;
}
export function validateFlowStep(step: FlowStep): string | null {
  if (step.type === "loopEnd") return null;
  if (step.type === "loopStart") {
    return Number.isInteger(step.count) && step.count >= 1 && step.count <= MAX_LOOP_PASSES
      ? null : `A loop must run 1 to ${MAX_LOOP_PASSES.toLocaleString("en-US")} times.`;
  }
  const change: unknown = step.change;
  const problem = variableNameProblem(step.name);
  if (problem) return problem;
  if (isObject(change, ["kind", "value"]) && change.kind === "set") return variableValueProblem(change.value);
  if (isObject(change, ["kind", "amount"]) && change.kind === "add") return variableNumberProblem(change.amount);
  return "Unsupported change of a variable.";
}

/** The new value, or the reason why playback would stop. Adding to a variable without a value counts from zero. */
export function changeVariable(current: VariableValue | undefined, change: VariableChange): { value: VariableValue } | { problem: string } {
  if (change.kind === "set") return { value: change.value };
  if (typeof current === "string") return { problem: "holds text, so a number cannot be added to it" };
  const value = keptNumber((current ?? 0) + change.amount);
  return Math.abs(value) <= MAX_VARIABLE_NUMBER ? { value } : { problem: "became too large" };
}

function pairLoops(steps: readonly LoopMarker[]): { loops: (StepLoop & { enabled: boolean })[]; problem: string | null } {
  const open: number[] = [];
  const loops: (StepLoop & { enabled: boolean })[] = [];
  for (const [index, step] of steps.entries()) {
    if (step.type === "loopStart") open.push(index);
    if (step.type !== "loopEnd") continue;
    const start = open.pop();
    if (start === undefined) return { loops, problem: `Step ${index + 1} ends a loop that does not start before it.` };
    loops.push({ start, end: index, count: (steps[start] as LoopMarker & { count: number }).count, enabled: steps[start].enabled && step.enabled });
  }
  return { loops, problem: open.length ? `The loop that starts at step ${open[open.length - 1] + 1} has no end.` : null };
}

/** Why the loop steps do not form whole loops. Disabled ones count too. */
export function loopProblem(steps: readonly LoopMarker[]): string | null {
  return pairLoops(steps).problem;
}

/** The loops that repeat, inner ones first, as positions among the enabled steps. */
export function enabledLoops(steps: readonly LoopMarker[]): StepLoop[] {
  const { loops, problem } = pairLoops(steps);
  if (problem) throw new Error(problem);
  let position = 0;
  const positions = steps.map((step) => step.enabled ? position++ : position);
  return loops.filter(({ enabled }) => enabled).map(({ start, end, count }) => ({ start: positions[start], end: positions[end], count }));
}

/** Whether a step runs in every pass. The loop end does. The loop start runs once, before the first pass. */
export function isInsideLoop({ start, end }: StepLoop, index: number): boolean {
  return start < index && index <= end;
}

export interface LoopPlace {
  /** How many loops are around the step. */
  depth: number;
  /** For a loop start or end: the position of the other one. */
  partner?: number;
}
/** Where each step stands in the loops, for display. Tolerates a list without whole loops, such as a filtered one. */
export function loopPlaces(steps: readonly LoopMarker[]): LoopPlace[] {
  const partners = new Map(pairLoops(steps).loops.flatMap(({ start, end }) => [[start, end], [end, start]]));
  let depth = 0;
  return steps.map((step, index) => {
    if (step.type === "loopEnd" && depth > 0) depth--;
    const place = { depth, ...(partners.has(index) ? { partner: partners.get(index)! } : {}) };
    if (step.type === "loopStart") depth++;
    return place;
  });
}

/** The IDs to delete, with the other end of every loop that loses one. The steps inside stay. */
export function withLoopPartners(steps: readonly InputStep[], ids: ReadonlySet<string>): Set<string> {
  const partners = loopPlaces(steps);
  return new Set([...ids, ...steps.flatMap((step, index) => {
    const { partner } = partners[index];
    return partner !== undefined && ids.has(step.id) ? [steps[partner].id] : [];
  })]);
}

/** A loop is on or off as a whole, so its other end follows the changed one. */
export function syncLoopEnabled(steps: InputStep[], changedId: string): InputStep[] {
  const index = steps.findIndex((step) => step.id === changedId);
  const partner = index < 0 ? undefined : loopPlaces(steps)[index].partner;
  if (partner === undefined || steps[partner].enabled === steps[index].enabled) return steps;
  return steps.map((step, at) => at === partner ? { ...step, enabled: steps[index].enabled } : step);
}

/** The planned wait before a step. Fixed timing is for input, so it does not slow loops and variables. */
export function plannedDelayMs(step: { type: string; delayMs: number }, config: { timingMode: string; fixedStepDelayMs: number }): number {
  if (step.type === "wait") return 0;
  if (config.timingMode !== "fixed") return step.delayMs;
  return isFlowStep(step) ? 0 : config.fixedStepDelayMs;
}

export function createLoopEnd(): InputStep {
  return { id: crypto.randomUUID(), enabled: true, delayMs: 0, type: "loopEnd" };
}

/** Puts a loop around one contiguous range that holds only whole loops. */
export function wrapInLoop(steps: InputStep[], indexes: readonly number[], start: InputStep): InputStep[] {
  if (!indexes.length || indexes.some((index, at) => at > 0 && index !== indexes[at - 1] + 1)) {
    throw new Error("Select one contiguous range to repeat.");
  }
  const [first, last] = [indexes[0], indexes[indexes.length - 1]];
  const inside = steps.slice(first, last + 1);
  if (loopProblem(inside)) throw new Error("The selection contains only one end of a loop. Select the whole loop, or only steps inside it.");
  return [...steps.slice(0, first), start, ...inside, createLoopEnd(), ...steps.slice(last + 1)];
}

/** Every variable that an enabled step sets, for suggestions. */
export function variableNames(steps: readonly { type: string }[]): string[] {
  return [...new Set(steps.flatMap((step) => step.type === "setVariable" ? [(step as Extract<InputStep, { type: "setVariable" }>).name] : []))].filter(Boolean).sort();
}

const shortened = (text: string) => [...text].length > 80 ? `${[...text].slice(0, 80).join("")}…` : text;
export const describeValue = (value: VariableValue): string => typeof value === "string" ? `“${shortened(value)}”` : String(value);

export function flowStepTitle(step: FlowStep): string {
  if (step.type === "loopStart") return `Repeat ${step.count === 1 ? "once" : `${step.count.toLocaleString("en-US")} times`}`;
  if (step.type === "loopEnd") return "End of loop";
  const name = step.name || "variable";
  return step.change.kind === "set" ? `Set ${name}` : `Change ${name}`;
}
export function flowStepDetail(step: FlowStep): string {
  if (step.type === "loopStart") return "A condition can end it earlier";
  if (step.type === "loopEnd") return "Goes back to the start of the loop";
  return step.change.kind === "set" ? `to ${describeValue(step.change.value)}` : `by ${step.change.amount > 0 ? "+" : ""}${step.change.amount}`;
}
