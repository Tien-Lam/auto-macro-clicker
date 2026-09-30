import type { SchemaV2TargetSpec, TargetSpec } from "./types";
export type VisualRect = { x: number; y: number; width: number; height: number };
export type VisualReference = { width: number; height: number; rgbaBase64: string };
export type VisualScope = { kind: "location" | "region"; rect: VisualRect } | { kind: "window" | "screen" };
export type VisualOutcome = { kind: "continue" | "stop" | "skip" } | { kind: "jump"; stepId: string };
export type VisualRule = { id: string; beforeStepId: string; enabled: boolean; scope: VisualScope; reference: VisualReference; thresholdPercent: number; onMatch: VisualOutcome; onMismatch: VisualOutcome };
export type VisualKey = { platform: "windows" | "macos"; macroId: string };
export type VisualPlan = { schemaVersion: 1; key: VisualKey; rules: VisualRule[] };
export type VisualTarget = { platform: "windows"; target: TargetSpec } | { platform: "macos"; target: SchemaV2TargetSpec };
export type VisualMatch = { matched: boolean; similarityPercent: number | null; x: number | null; y: number | null };

function exact(value: unknown, keys: string[]): asserts value is Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value) || Object.keys(value).some((key) => !keys.includes(key)) || keys.some((key) => !(key in value))) throw new Error("Unsupported visual-condition fields");
}
function integer(value: unknown, min: number, max: number): asserts value is number {
  if (typeof value !== "number" || !Number.isInteger(value) || value < min || value > max) throw new Error("Invalid visual-condition number");
}
function id(value: unknown): asserts value is string { if (typeof value !== "string" || !value.trim() || value.length > 128) throw new Error("Invalid visual-condition identifier"); }
function rect(value: unknown) {
  exact(value, ["x", "y", "width", "height"]); integer(value.x, -2147483648, 2147483647); integer(value.y, -2147483648, 2147483647); integer(value.width, 1, 16000000); integer(value.height, 1, 16000000);
  if (value.width * value.height > 16000000 || value.x + value.width > 2147483647 || value.y + value.height > 2147483647) throw new Error("Capture area exceeds limits");
}
function outcome(value: unknown) {
  if (!value || typeof value !== "object") throw new Error("Invalid visual outcome");
  const kind = (value as Record<string, unknown>).kind;
  exact(value, kind === "jump" ? ["kind", "stepId"] : ["kind"]);
  if (kind === "jump") id(value.stepId); else if (!["continue", "stop", "skip"].includes(String(kind))) throw new Error("Unsupported visual outcome");
}
export function parseVisualPlan(value: unknown): VisualPlan {
  exact(value, ["schemaVersion", "key", "rules"]);
  if (value.schemaVersion !== 1) throw new Error("Unsupported visual-condition version");
  exact(value.key, ["platform", "macroId"]); id(value.key.macroId);
  if (!["windows", "macos"].includes(String(value.key.platform))) throw new Error("Unsupported visual platform");
  if (!Array.isArray(value.rules) || value.rules.length > 32) throw new Error("At most 32 visual conditions are supported");
  const ids = new Set<string>(); const steps = new Set<string>();
  for (const rule of value.rules) {
    exact(rule, ["id", "beforeStepId", "enabled", "scope", "reference", "thresholdPercent", "onMatch", "onMismatch"]);
    id(rule.id); id(rule.beforeStepId); if (ids.has(rule.id) || steps.has(rule.beforeStepId)) throw new Error("Duplicate visual condition or attachment"); ids.add(rule.id); steps.add(rule.beforeStepId);
    if (typeof rule.enabled !== "boolean") throw new Error("Invalid visual condition enabled state"); integer(rule.thresholdPercent, 1, 100);
    exact(rule.reference, ["width", "height", "rgbaBase64"]); integer(rule.reference.width, 1, 262144); integer(rule.reference.height, 1, 262144);
    if (rule.reference.width * rule.reference.height > 262144 || typeof rule.reference.rgbaBase64 !== "string" || rule.reference.rgbaBase64.length > 1572864) throw new Error("Reference exceeds limits");
    const bytes = atob(rule.reference.rgbaBase64);
    if (bytes.length !== rule.reference.width * rule.reference.height * 4) throw new Error("Invalid reference pixel length");
    for (let offset = 3; offset < bytes.length; offset += 4) if (bytes.charCodeAt(offset) !== 255) throw new Error("Reference pixels must be opaque");
    if (!rule.scope || typeof rule.scope !== "object") throw new Error("Invalid visual scope");
    const kind = (rule.scope as Record<string, unknown>).kind;
    exact(rule.scope, kind === "location" || kind === "region" ? ["kind", "rect"] : ["kind"]);
    if (kind === "location" || kind === "region") {
      rect(rule.scope.rect);
      if (kind === "location" && ((rule.scope.rect as VisualRect).width !== rule.reference.width || (rule.scope.rect as VisualRect).height !== rule.reference.height)) throw new Error("Location size must equal reference size");
    } else if (kind !== "window" && kind !== "screen") throw new Error("Unsupported visual scope");
    outcome(rule.onMatch); outcome(rule.onMismatch);
  }
  return value as unknown as VisualPlan;
}

export function validateVisualAttachments(plan: VisualPlan, steps: { id: string; enabled: boolean }[]) {
  const enabled = steps.filter((step) => step.enabled).map((step) => step.id);
  for (const rule of plan.rules.filter((rule) => rule.enabled)) {
    const index = enabled.indexOf(rule.beforeStepId);
    if (index < 0) throw new Error("A visual condition refers to a missing or disabled step");
    for (const outcome of [rule.onMatch, rule.onMismatch]) if (outcome.kind === "jump" && !enabled.slice(index + 1).includes(outcome.stepId)) throw new Error("Visual branches must point to a later enabled step");
  }
}
