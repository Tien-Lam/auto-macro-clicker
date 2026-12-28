import { detectorKinds, parseDetector, type Detector } from "./detectors";
import { conditionOutcomes, parseMatchPosition, parseWait, usesMatchedPlace, validateConditionAction, type MatchPosition, type VisualWait } from "./condition-action";
import { exact } from "./detectors/checks";
import { enabledLoops, isInsideLoop, variableNames } from "./flow-steps";
import type { SchemaV2TargetSpec, TargetSpec } from "./types";
export type VisualRect = { x: number; y: number; width: number; height: number };
export type VisualReference = { width: number; height: number; rgbaBase64: string };
export type VisualScope = { kind: "location" | "region"; rect: VisualRect } | { kind: "window" | "screen" };
export type VisualOutcome = { kind: "continue" | "stop" | "skip" | "skipClick" | "exitLoop" } | { kind: "jump"; stepId: string };
export type VisualRule = { id: string; beforeStepId: string; enabled: boolean; detector: Detector; onMatch: VisualOutcome; onMismatch: VisualOutcome; wait?: VisualWait; matchPosition?: MatchPosition;
  /** The variable that keeps what the check read. */
  storeAs?: string };
export type VisualKey = { platform: "windows" | "macos"; macroId: string };
/** Always the version 2 form in memory. Use storedVisualPlan for anything saved or exported. */
export type VisualPlan = { schemaVersion: 2; key: VisualKey; rules: VisualRule[] };
export type VisualTarget = { platform: "windows"; target: TargetSpec } | { platform: "macos"; target: SchemaV2TargetSpec };

function id(value: unknown): asserts value is string { if (typeof value !== "string" || !value.trim() || value.length > 128) throw new Error("Invalid visual-condition identifier"); }
export function parseOutcome(value: unknown): asserts value is VisualOutcome {
  if (!value || typeof value !== "object") throw new Error("Invalid visual outcome");
  const kind = (value as Record<string, unknown>).kind;
  exact(value, kind === "jump" ? ["kind", "stepId"] : ["kind"]);
  if (kind === "jump") id(value.stepId); else if (!["continue", "stop", "skip", "skipClick", "exitLoop"].includes(String(kind))) throw new Error("Unsupported visual outcome");
}
/** Reads version 1, as written by 1.1.0, and version 2, which puts each kind's fields under `detector`. */
export function parseVisualPlan(value: unknown): VisualPlan {
  exact(value, ["schemaVersion", "key", "rules"]);
  const version = value.schemaVersion;
  if (version !== 1 && version !== 2) throw new Error("Unsupported visual-condition version");
  exact(value.key, ["platform", "macroId"]); id(value.key.macroId);
  if (!["windows", "macos"].includes(String(value.key.platform))) throw new Error("Unsupported visual platform");
  if (!Array.isArray(value.rules) || value.rules.length > 32) throw new Error("At most 32 visual conditions are supported");
  const { platform } = value.key; const ids = new Set<string>(); const steps = new Set<string>();
  const rules = value.rules.map((rule): VisualRule => {
    exact(rule, ["id", "beforeStepId", "enabled", ...(version === 1 ? ["scope", "reference", "thresholdPercent"] : ["detector", ...["wait", "matchPosition", "storeAs"].filter((key) => rule && typeof rule === "object" && key in rule)]), "onMatch", "onMismatch"]);
    id(rule.id); id(rule.beforeStepId); if (ids.has(rule.id) || steps.has(rule.beforeStepId)) throw new Error("Duplicate visual condition or attachment"); ids.add(rule.id); steps.add(rule.beforeStepId);
    if (typeof rule.enabled !== "boolean") throw new Error("Invalid visual condition enabled state");
    parseOutcome(rule.onMatch); parseOutcome(rule.onMismatch);
    const detector = parseDetector(version === 1 ? { kind: "image", scope: rule.scope, reference: rule.reference, thresholdPercent: rule.thresholdPercent } : rule.detector);
    if (detectorKinds[detector.kind].windowsOnly && platform !== "windows") throw new Error("Conditions that read text need Windows");
    const parsed: VisualRule = { id: rule.id, beforeStepId: rule.beforeStepId, enabled: rule.enabled, detector, onMatch: rule.onMatch, onMismatch: rule.onMismatch,
      ...("wait" in rule ? { wait: parseWait(rule.wait) } : {}), ...("matchPosition" in rule ? { matchPosition: parseMatchPosition(rule.matchPosition) } : {}), ...("storeAs" in rule ? { storeAs: rule.storeAs as string } : {}) };
    if (version === 1 && hasVersion2Outcome(parsed)) throw new Error("Unsupported visual outcome");
    validateConditionAction(parsed, platform as VisualKey["platform"]);
    return parsed;
  });
  return { schemaVersion: 2, key: value.key, rules } as VisualPlan;
}

const hasVersion2Outcome = (rule: VisualRule) => conditionOutcomes(rule).some(({ kind }) => kind === "exitLoop" || kind === "skipClick");
/** Loops, variables and skipping a whole click exist only in macros that this app plays on Windows. */
export function needsWindowsPlayback(rule: VisualRule): boolean {
  return rule.detector.kind === "variable" || rule.storeAs !== undefined || hasVersion2Outcome(rule);
}

/** The saved and exported form. Version 1 whenever it can hold the plan, so that 1.1.0 can still read it. */
export function storedVisualPlan(plan: VisualPlan): unknown {
  if (plan.rules.some((rule) => rule.detector.kind !== "image" || rule.wait || rule.matchPosition || needsWindowsPlayback(rule))) return plan;
  return { schemaVersion: 1, key: plan.key, rules: plan.rules.map(({ detector, onMatch, onMismatch, ...rule }) => {
    const { kind: _, ...image } = detector;
    return { ...rule, ...image, onMatch, onMismatch };
  }) };
}

export function validateVisualAttachments(plan: VisualPlan, steps: { id: string; type: string; enabled: boolean }[]) {
  const enabledSteps = steps.filter((step) => step.enabled);
  const enabled = enabledSteps.map((step) => step.id);
  const rules = plan.rules.filter((rule) => rule.enabled);
  const loops = enabledLoops(steps);
  const variables = new Set([...variableNames(enabledSteps), ...rules.map((rule) => rule.storeAs)]);
  for (const rule of rules) {
    const index = enabled.indexOf(rule.beforeStepId);
    if (index < 0) throw new Error("A visual condition refers to a missing or disabled step");
    if (rule.matchPosition && !usesMatchedPlace(enabledSteps[index].type)) throw new Error("Only a pointer move, button press, click or wheel action can use the matched place");
    for (const outcome of conditionOutcomes(rule)) if (outcome.kind === "jump" && !enabled.slice(index + 1).includes(outcome.stepId)) throw new Error("Visual branches must point to a later enabled step");
    for (const outcome of conditionOutcomes(rule)) {
      if (outcome.kind === "exitLoop" && !loops.some((loop) => isInsideLoop(loop, index))) throw new Error("Only a condition inside a loop can leave the loop");
      if (outcome.kind === "jump" && loops.some((loop) => isInsideLoop(loop, enabled.indexOf(outcome.stepId)) && !isInsideLoop(loop, index))) throw new Error("A branch cannot lead into a loop from outside. Use the start of the loop as the destination");
    }
    if (rule.detector.kind === "variable" && !variables.has(rule.detector.name)) throw new Error(`A condition compares the variable “${rule.detector.name}”, but nothing sets it`);
  }
}
