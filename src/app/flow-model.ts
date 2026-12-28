import { isCombinedStep } from "../combined-steps";
import { conditionOutcomes, mapConditionOutcomes, usesMatchedPlace } from "../condition-action";
import { enabledLoops, isInsideLoop, loopPlaces, loopProblem, plannedDelayMs, variableNames, withLoopPartners } from "../flow-steps";
import { analyzeMacroDiagnostics, heldInputAction, type MacroDiagnostic } from "../macro-diagnostics";
import type { InputStep, MacroProfile, PlaybackConfig } from "../types";
import type { VisualOutcome, VisualPlan, VisualRule } from "../visual-conditions";
import { checkExits, checkSubject, checkTitle, outcomeWords, plural } from "./words";

/** How the steps of a macro are drawn and changed. No React in here. */

/** Recorded steps that belong together, such as the letters of one word. */
export interface StepGroup { start: number; end: number; title: string; detail: string; type: InputStep["type"] }

/** A press and its release count as a click when the pointer stays this close. */
const SAME_SPOT_PX = 4;
const DOUBLE_CLICK_MS = 500;
type KeyStep = Extract<InputStep, { type: "keyDown" | "keyUp" }>;
type PointStep = Extract<InputStep, { x: number }>;
const MODIFIERS: readonly (readonly [name: string, vks: readonly number[]])[] = [
  ["Ctrl", [0x11, 0xa2, 0xa3]], ["Shift", [0x10, 0xa0, 0xa1]], ["Alt", [0x12, 0xa4, 0xa5]], ["Win", [0x5b, 0x5c]],
];
const modifierName = ({ vk }: KeyStep) => MODIFIERS.find(([, vks]) => vks.includes(vk))?.[0];
const isKey = (step: InputStep): step is KeyStep => step.type === "keyDown" || step.type === "keyUp";
/** The character a key types by itself, or null. Other symbols depend on the keyboard layout. */
function typedCharacter({ vk }: KeyStep): string | null {
  if (vk === 0x20) return " ";
  return (vk >= 0x41 && vk <= 0x5a) || (vk >= 0x30 && vk <= 0x39) ? String.fromCharCode(vk).toLowerCase() : null;
}
const near = (a: PointStep, b: PointStep) => Math.abs(a.x - b.x) <= SAME_SPOT_PX && Math.abs(a.y - b.y) <= SAME_SPOT_PX;

/** Finds recorded steps that read better as one. A step with a check always starts its own row. */
export function groupRecordedSteps(steps: readonly InputStep[], hasCheck: (id: string) => boolean = () => false, isOpen: (id: string) => boolean = () => false): StepGroup[] {
  const joins = (index: number, first: InputStep) => index < steps.length && steps[index].enabled === first.enabled && !hasCheck(steps[index].id);

  /** The end of the keys pressed from here on, once all of them are up again. */
  function keyChord(start: number): { end: number; text: string | null; title: string } | null {
    const held = new Map<number, KeyStep>();
    const modifiers: string[] = [];
    const keys: KeyStep[] = [];
    let text: string | null = "";
    let index = start;
    for (; index < steps.length; index += 1) {
      const step = steps[index];
      if (!isKey(step) || (index > start && !joins(index, steps[start]))) return null;
      if (step.type === "keyUp") {
        if (!held.delete(step.vk)) return null;
        if (held.size === 0) break;
        continue;
      }
      const modifier = modifierName(step);
      if (held.has(step.vk)) {
        // The key repeats while it is held.
        if (!modifier) text = null;
        continue;
      }
      held.set(step.vk, step);
      if (modifier) {
        if (!modifiers.includes(modifier)) modifiers.push(modifier);
        if (modifier !== "Shift") text = null;
        continue;
      }
      keys.push(step);
      const character = typedCharacter(step);
      const shifted = [...held.values()].some((item) => modifierName(item) === "Shift");
      if (text !== null) text = character === null || (shifted && !/[a-z ]/.test(character)) ? null : text + (shifted ? character.toUpperCase() : character);
    }
    if (index >= steps.length || (!keys.length && modifiers.length !== 1)) return null;
    if (text === null && keys.length > 1) return null;
    return { end: index, text: keys.length ? text : null, title: `Press ${[...modifiers, ...keys.map(({ label }) => label)].join("+")}` };
  }

  function keyGroup(start: number): StepGroup | null {
    if (steps[start].type !== "keyDown") return null;
    const first = keyChord(start);
    if (!first) return null;
    let { end } = first;
    let text = first.text;
    while (text !== null && joins(end + 1, steps[start]) && steps[end + 1].type === "keyDown") {
      const next = keyChord(end + 1);
      if (next?.text == null) break;
      text += next.text;
      end = next.end;
    }
    return {
      start, end, type: "keyDown", title: text !== null && text.length > 1 ? `Type “${text}”` : first.title,
      detail: `recorded as ${plural(end - start + 1, "key event")}`,
    };
  }

  function mouseGroup(start: number): StepGroup | null {
    const press = steps[start];
    if (press.type !== "mouseDown") return null;
    const releaseOf = (from: number) => {
      let index = from + 1;
      while (joins(index, press) && steps[index].type === "mouseMove") index += 1;
      const step = steps[index];
      return joins(index, press) && step.type === "mouseUp" && step.button === press.button ? index : null;
    };
    const release = releaseOf(start);
    if (release === null) return null;
    const last = steps[release] as PointStep;
    const button = `${press.button === "x1" || press.button === "x2" ? press.button.toUpperCase() : press.button} button`;
    if (!steps.slice(start, release + 1).every((step) => near(step as PointStep, press))) {
      return { start, end: release, type: "mouseDown", title: "Drag", detail: `${button} from ${press.x}, ${press.y} to ${last.x}, ${last.y}, recorded` };
    }
    const again = steps[release + 1];
    if (joins(release + 1, press) && again.type === "mouseDown" && again.button === press.button && near(again, press)) {
      const second = releaseOf(release + 1);
      const between = steps.slice(start + 1, release + 2).reduce((total, step) => total + step.delayMs, 0);
      if (second !== null && between <= DOUBLE_CLICK_MS && near(steps[second] as PointStep, press)) {
        return { start, end: second, type: "mouseDown", title: "Double-click", detail: `${button} at ${press.x}, ${press.y}, recorded` };
      }
    }
    return { start, end: release, type: "mouseDown", title: "Click", detail: `${button} at ${press.x}, ${press.y}, recorded` };
  }

  function pathGroup(start: number): StepGroup | null {
    if (steps[start].type !== "mouseMove") return null;
    let end = start;
    while (joins(end + 1, steps[start]) && steps[end + 1].type === "mouseMove") end += 1;
    const last = steps[end] as PointStep;
    return end === start ? null : {
      start, end, type: "mouseMove", title: "Move the pointer", detail: `along ${plural(end - start + 1, "recorded point")} to ${last.x}, ${last.y}`,
    };
  }

  const groups: StepGroup[] = [];
  for (let index = 0; index < steps.length; index += 1) {
    if (isCombinedStep(steps[index]) || isOpen(steps[index].id)) continue;
    const group = pathGroup(index) ?? mouseGroup(index) ?? keyGroup(index);
    if (!group) continue;
    groups.push(group);
    index = group.end;
  }
  return groups;
}

export function groupedIds(steps: readonly InputStep[], groups: readonly StepGroup[], id: string): string[] {
  const index = steps.findIndex((step) => step.id === id);
  const group = groups.find(({ start }) => start === index);
  return group ? steps.slice(group.start, group.end + 1).map((step) => step.id) : [id];
}

// ---- rows

export type Lane = "" | "start" | "middle" | "end";
interface RowBase { key: string; rails: ("" | "top" | "bottom" | "both")[]; lanes: Lane[] }
export type FlowRow = RowBase & (
  | { kind: "gap"; at: number; stepId: string | null; delayMs: number; height: number }
  | { kind: "check"; at: number; stepId: string; rule: VisualRule }
  | { kind: "step"; at: number; end: number; stepId: string; group: StepGroup | null; foldedSteps: number | null }
);
type AnyStep = { id: string; type: string; enabled: boolean; delayMs: number };

const MAX_LANES = 3;

/** One row for each gap, check and step, with the brackets and the side tracks beside them. */
export function flowRows(steps: readonly AnyStep[], options: {
  rules?: readonly VisualRule[]; groups?: readonly StepGroup[]; folded?: ReadonlySet<string>; playback: Pick<PlaybackConfig, "timingMode" | "fixedStepDelayMs">;
}): FlowRow[] {
  const { rules = [], groups = [], folded = new Set<string>(), playback } = options;
  const places = loopPlaces(steps);
  const checks = new Map(rules.map((rule) => [rule.beforeStepId, rule]));
  const groupAt = new Map(groups.map((group) => [group.start, group]));
  const rows: FlowRow[] = [];
  const gapRow = new Map<number, number>();
  const checkRow = new Map<number, number>();
  const rails = (depth: number, last: RowBase["rails"][number] = "") => Array.from({ length: depth }, (_, at) => at === depth - 1 ? last : "");
  const addGap = (at: number) => {
    const step = steps[at] as AnyStep | undefined;
    const delayMs = step ? plannedDelayMs(step, playback) : 0;
    gapRow.set(at, rows.length);
    rows.push({
      kind: "gap", key: `gap-${step?.id ?? "end"}`, at, stepId: step?.id ?? null, delayMs, height: Math.round(26 + Math.min(34, 5 * Math.log2(1 + delayMs / 60))),
      rails: rails(step ? places[at].depth + (step.type === "loopEnd" ? 1 : 0) : 0), lanes: [],
    });
  };
  for (let at = 0; at < steps.length; at += 1) {
    const step = steps[at];
    const group = groupAt.get(at) ?? null;
    const { depth, partner } = places[at];
    const isLoop = step.type === "loopStart" || step.type === "loopEnd";
    addGap(at);
    const rule = checks.get(step.id);
    if (rule) {
      checkRow.set(at, rows.length);
      rows.push({ kind: "check", key: `check-${step.id}`, at, stepId: step.id, rule, rails: rails(step.type === "loopEnd" ? depth + 1 : depth), lanes: [] });
    }
    const isFolded = step.type === "loopStart" && partner !== undefined && folded.has(step.id);
    const end = isFolded ? partner : group?.end ?? at;
    rows.push({
      kind: "step", key: `step-${step.id}`, at, end, stepId: step.id, group, foldedSteps: isFolded ? partner - at - 1 : null,
      rails: rails(isLoop ? depth + 1 : depth, isFolded ? "both" : step.type === "loopStart" ? "top" : step.type === "loopEnd" ? "bottom" : ""), lanes: [],
    });
    at = end;
  }
  addGap(steps.length);
  addLanes(rows, tracks(steps, rules, gapRow, checkRow));
  return rows;
}

interface Track { from: number; to: number }
function tracks(steps: readonly AnyStep[], rules: readonly VisualRule[], gapRow: Map<number, number>, checkRow: Map<number, number>): Track[] {
  const found: Track[] = [];
  for (const rule of rules) {
    const at = steps.findIndex((step) => step.id === rule.beforeStepId);
    const from = checkRow.get(at);
    if (from === undefined || !rule.enabled || !steps[at].enabled) continue;
    const seen = new Set<number>();
    for (const { outcome } of checkExits(rule)) {
      let to = outcomeTarget(outcome, at, steps);
      if (to === null) continue;
      while (to < steps.length && !gapRow.has(to)) to += 1;
      const row = gapRow.get(to)!;
      if (seen.has(row)) continue;
      seen.add(row);
      found.push({ from, to: row });
    }
  }
  return found.sort((a, b) => (a.to - a.from) - (b.to - b.from));
}
function addLanes(rows: FlowRow[], all: readonly Track[]): void {
  const lanes: Track[][] = [];
  for (const track of all) {
    const free = lanes.findIndex((lane) => lane.every((other) => track.from > other.to || other.from > track.to));
    if (free >= 0) lanes[free].push(track);
    else lanes.push([track]);
  }
  const shown = lanes.slice(0, MAX_LANES);
  if (!shown.length) shown.push([]);
  for (const row of rows) row.lanes = shown.map(() => "");
  for (const [lane, list] of shown.entries()) {
    for (const { from, to } of list) for (let at = from; at <= to; at += 1) rows[at].lanes[lane] = at === from ? "start" : at === to ? "end" : "middle";
  }
}

/** Where an outcome continues, as a step position, or null when it goes on as usual or leads nowhere. */
export function outcomeTarget(outcome: VisualOutcome, at: number, steps: readonly AnyStep[]): number | null {
  if (outcome.kind === "skip" || outcome.kind === "skipClick") return at + 1;
  if (outcome.kind === "jump") {
    const target = steps.findIndex((step) => step.id === outcome.stepId);
    return target > at ? target : null;
  }
  if (outcome.kind !== "exitLoop") return null;
  const end = enclosingLoopEnd(steps, at);
  return end === null ? null : end + 1;
}
/** The end of the innermost repeat that a step runs in. The start of a repeat is outside it. */
export function enclosingLoopEnd(steps: readonly { type: string }[], at: number): number | null {
  if (steps[at].type === "loopEnd") return at;
  let depth = 0;
  for (let index = at + 1; index < steps.length; index += 1) {
    if (steps[index].type === "loopStart") depth += 1;
    if (steps[index].type !== "loopEnd") continue;
    if (depth === 0) return index;
    depth -= 1;
  }
  return null;
}

/** The steps that a check may jump to: later, on, and not inside a repeat that the check is outside of. */
export function jumpTargets<Step extends { id: string; type: string; enabled: boolean }>(steps: readonly Step[], at: number): Step[] {
  if (loopProblem(steps)) return [];
  const enabled = steps.filter((step) => step.enabled);
  const from = enabled.findIndex((step) => step.id === steps[at].id);
  const loops = enabledLoops(steps);
  return enabled.filter((_, index) => index > from && !loops.some((loop) => isInsideLoop(loop, index) && !isInsideLoop(loop, from)));
}

// ---- changes

export interface FlowChange {
  steps: InputStep[];
  plan: VisualPlan;
  /** What to tell the user, such as "Step deleted". */
  message: string;
  /** The step to go to afterwards. */
  focusId: string | null;
}

/** Deletes steps, with the other end of every repeat that loses one, and keeps the checks that stay usable. */
export function deleteSteps(steps: InputStep[], plan: VisualPlan, chosen: ReadonlySet<string>): FlowChange {
  const ids = withLoopPartners(steps, chosen);
  const left = steps.filter((step) => !ids.has(step.id));
  const nextLeft = (from: number) => steps.slice(from).find((step) => !ids.has(step.id))?.id ?? null;
  const removed = plan.rules.filter((rule) => ids.has(rule.beforeStepId));
  const repeats = steps.filter((step) => ids.has(step.id) && step.type === "loopStart").length;
  const onlyRepeat = repeats === 1 && ids.size === 2;
  const moved: [from: string, to: string][] = [];
  const broken: string[] = [];
  const rules = plan.rules.filter((rule) => !ids.has(rule.beforeStepId)).map((rule) => {
    const at = steps.findIndex((step) => step.id === rule.beforeStepId);
    if (at < 0) return rule;
    const used = new Set(checkExits(rule).map(({ outcome }) => outcome));
    return mapConditionOutcomes(rule, (outcome) => {
      let from: number;
      if (outcome.kind === "jump" && ids.has(outcome.stepId)) from = steps.findIndex((step) => step.id === outcome.stepId);
      else if (outcome.kind === "exitLoop") {
        const end = enclosingLoopEnd(steps, at);
        if (end === null || !ids.has(steps[end].id)) return outcome;
        from = end + 1;
      } else return outcome;
      const to = nextLeft(from);
      if (used.has(outcome) && rule.enabled) {
        if (to) moved.push([rule.beforeStepId, to]);
        else broken.push(rule.beforeStepId);
      }
      // A jump to a step that is gone keeps Start off until the user chooses another way.
      return { kind: "jump", stepId: to ?? (outcome.kind === "jump" ? outcome.stepId : steps[from - 1].id) };
    });
  });
  const number = (id: string) => left.findIndex((step) => step.id === id) + 1;
  const one = ids.size === 1 || onlyRepeat;
  const sentences = [onlyRepeat ? "Repeat removed, its steps are kept" : ids.size === 1 ? "Step deleted" : `${plural(ids.size, "step")} deleted`];
  if (removed.length > 2) sentences.push(`${plural(removed.length, "check")} went with ${one ? "it" : "them"}`);
  else if (removed.length) sentences.push(`The check for ${removed.map((rule) => checkSubject(rule)).join(" and for ")} went with ${one ? "it" : "them"}`);
  if (moved.length > 2) sentences.push(`${plural(moved.length, "jump")} now go to the next step that is left`);
  else sentences.push(...moved.map(([from, to]) => `Step ${number(from)} now jumps to step ${number(to)}`));
  if (broken.length) sentences.push(`Step ${number(broken[0])} has nowhere to jump to, so choose a place before you start`);
  const first = steps.findIndex((step) => ids.has(step.id));
  return { steps: left, plan: { ...plan, rules }, message: sentences.join(". "), focusId: nextLeft(first) ?? left[left.length - 1]?.id ?? null };
}

/** Moves a step with all that belongs to it: its recorded parts, or its whole repeat. Null when nothing would change. */
export function moveStep(steps: InputStep[], groups: readonly StepGroup[], id: string, to: number): InputStep[] | null {
  const at = steps.findIndex((step) => step.id === id);
  if (at < 0) return null;
  const { partner } = loopPlaces(steps)[at];
  const start = Math.min(at, partner ?? at);
  const end = partner !== undefined ? Math.max(at, partner) : groups.find((group) => group.start === at)?.end ?? at;
  if (to >= start && to <= end + 1) return null;
  const block = steps.slice(start, end + 1);
  const rest = [...steps.slice(0, start), ...steps.slice(end + 1)];
  const target = to > end ? to - block.length : to;
  return [...rest.slice(0, target), ...block, ...rest.slice(target)];
}

/** Copies steps in their order, without their checks, for right after the last one. */
export function copySteps(steps: readonly InputStep[], ids: ReadonlySet<string>): InputStep[] {
  return steps.filter((step) => ids.has(step.id)).map((step) => ({ ...step, id: crypto.randomUUID() }));
}

/** Whether steps follow each other and hold only whole repeats, as repeating, copying and moving need. */
export function isWholeRange(steps: readonly InputStep[], ids: ReadonlySet<string>): boolean {
  const at = steps.flatMap((step, index) => ids.has(step.id) ? [index] : []);
  return at.length > 0 && at[at.length - 1] - at[0] === at.length - 1 && loopProblem(steps.slice(at[0], at[at.length - 1] + 1)) === null;
}

export function withRule(plan: VisualPlan, rule: VisualRule): VisualPlan {
  const exists = plan.rules.some(({ id }) => id === rule.id);
  return { ...plan, rules: exists ? plan.rules.map((item) => item.id === rule.id ? rule : item) : [...plan.rules, rule] };
}
export function withoutRule(plan: VisualPlan, id: string): VisualPlan {
  return { ...plan, rules: plan.rules.filter((rule) => rule.id !== id) };
}

// ---- problems

export interface FlowProblem {
  message: string;
  /** The macro cannot start until this is fixed. */
  blocking: boolean;
  at: { stepId: string; part: "step" | "check" } | null;
  /** A check whose step is gone. It can only be removed. */
  orphanRuleId?: string;
}

/** Everything about the steps and checks that is wrong or looks wrong, in plain words. */
export function flowProblems(macro: MacroProfile, plan: VisualPlan | null): FlowProblem[] {
  const { steps } = macro;
  const problems: FlowProblem[] = [];
  const number = (id: string) => steps.findIndex((step) => step.id === id) + 1;
  const broken = loopProblem(steps);
  if (broken) problems.push({ message: broken.replace(/loop/g, "repeat"), blocking: true, at: null });
  if (plan && !broken) {
    const enabled = steps.filter((step) => step.enabled);
    const loops = enabledLoops(steps);
    const rules = plan.rules.filter((rule) => rule.enabled);
    const names = new Set<string | undefined>([...variableNames(enabled), ...rules.map(({ storeAs }) => storeAs)]);
    for (const rule of rules) {
      const step = steps.find(({ id }) => id === rule.beforeStepId);
      if (!step) {
        problems.push({ message: `A check, “${checkTitle(rule)}”, belongs to a step that is gone.`, blocking: true, at: null, orphanRuleId: rule.id });
        continue;
      }
      const at = { stepId: step.id, part: "check" as const };
      const where = `Step ${number(step.id)}: `;
      if (!step.enabled) {
        problems.push({ message: `${where}the step is off but its check is on. Turn one of them on or off.`, blocking: true, at });
        continue;
      }
      const inside = loops.some((loop) => isInsideLoop(loop, enabled.indexOf(step)));
      const targets = jumpTargets(steps, steps.indexOf(step));
      const { detector } = rule;
      if (rule.matchPosition && !usesMatchedPlace(step.type)) problems.push({ message: `${where}this kind of step cannot use the place that the check finds.`, blocking: true, at });
      if (detector.kind === "variable" && !names.has(detector.name)) problems.push({ message: `${where}nothing remembers a value called “${detector.name}”.`, blocking: true, at });
      const lost = conditionOutcomes(rule).find((outcome) => (outcome.kind === "exitLoop" && !inside) || (outcome.kind === "jump" && !targets.some(({ id }) => id === outcome.stepId)));
      if (lost) {
        const label = checkExits(rule).find(({ outcome }) => outcome === lost)?.label ?? "An answer";
        problems.push({
          message: `${where}“${label}” ${lost.kind === "exitLoop" ? "leaves a repeat, but no repeat is around it" : `leads to ${outcomeWords(rule, lost, steps).replace(/^jump to /, "")}, which it cannot reach`}. Choose another way.`,
          blocking: true, at,
        });
      }
    }
  }
  for (const finding of analyzeMacroDiagnostics(macro).findings) {
    if (finding.severity !== "warning" || finding.code === "loop" || finding.code === "empty-macro") continue;
    const step = finding.stepIndex === undefined ? undefined : steps[finding.stepIndex];
    // A recorded key repeats while it is held.
    if (finding.code === "repeated-hold" && step?.type === "keyDown" && finding.message.includes("goes down again")) continue;
    problems.push({
      message: step ? `Step ${finding.stepIndex! + 1}: ${findingWords(finding, step)}` : findingWords(finding), blocking: finding.code === "invalid-step" || finding.code === "invalid-configuration",
      at: finding.stepId ? { stepId: finding.stepId, part: "step" } : null,
    });
  }
  return problems;
}

function findingWords({ code, message }: MacroDiagnostic, step?: InputStep): string {
  const held = step && heldInputAction(step);
  if (held && code === "unmatched-release") return `${held.label} is let go, but nothing holds it down before.`;
  if (held && code === "held-at-end") return `${held.label} is still held down at the end.`;
  return message.replace(/\bloop\b/g, "repeat").replace(/\bcondition\b/g, "check");
}
