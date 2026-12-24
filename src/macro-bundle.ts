import type { LibraryEntryMetadata } from "./library-organization";
import { normalizeLibraryTags } from "./library-organization";
import { combinedStepFields, isCombinedStep } from "./combined-steps";
import { loopProblem } from "./flow-steps";
import { validateInputStep } from "./macro-utils";
import { parseJsonWithMetadata, validateIntegerLexemes, validateSchemaV2ImportForMock } from "./schema-v2-import-validation";
import { RUN_SETTING_FIELDS, runSettingsError } from "./run-settings";
import { parseTriggerMode, parseTriggerSchedule } from "./trigger-options";
import { conditionOutcomes, mapConditionOutcomes } from "./condition-action";
import type { InputStep, InspectedSchemaV2MacroProfile, MacroProfile, PlaybackConfig } from "./types";
import { parseVisualPlan, validateVisualAttachments, type VisualPlan } from "./visual-conditions";

export const MAX_MACRO_BUNDLE_BYTES = 32 * 1024 * 1024;
export const MAX_MACRO_BUNDLE_ENTRIES = 128;
export interface MacroBundleSelection { macroId?: string; storageKey?: string; metadata?: LibraryEntryMetadata }
export interface MacroBundleEntry {
  entryId: string;
  macro: MacroProfile | InspectedSchemaV2MacroProfile;
  visualConditions: VisualPlan;
  metadata?: LibraryEntryMetadata;
}
export interface MacroBundle { format: "auto-macro-clicker-bundle"; bundleVersion: 1; entries: MacroBundleEntry[] }
export interface MacroBundlePreviewEntry {
  entryId: string; name: string; macroId: string; schemaVersion: number;
  platform: "windows" | "macos"; stepCount: number; conditionCount: number;
  conflicts: string[]; inactive: boolean; metadata?: LibraryEntryMetadata | null;
}
export interface MacroBundlePreview { digest: string; entries: MacroBundlePreviewEntry[]; warnings: string[] }
export interface MacroBundleImportResult {
  imported: { entryId: string; macroId: string; name: string; inactive: boolean; storageKey?: string | null; metadata?: LibraryEntryMetadata | null }[];
  message: string;
}

function record(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("Bundle fields must be objects.");
  return value as Record<string, unknown>;
}
function exact(value: unknown, required: string[], optional: string[] = []): Record<string, unknown> {
  const result = record(value);
  if (required.some((key) => !(key in result)) || Object.keys(result).some((key) => !required.includes(key) && !optional.includes(key))) {
    throw new Error("Macro bundle contains missing or unsupported fields.");
  }
  return result;
}
function identifier(value: unknown) {
  if (typeof value !== "string" || !value.trim() || value.length > 128) throw new Error("Invalid bundle identifier.");
  return value;
}
export function validateBundleMetadata(value: unknown): LibraryEntryMetadata {
  const entry = exact(value, ["tags", "favorite"]);
  if (typeof entry.favorite !== "boolean" || !Array.isArray(entry.tags) || entry.tags.some((tag) => typeof tag !== "string")) throw new Error("Invalid bundle library metadata.");
  const tags = normalizeLibraryTags(entry.tags);
  if (JSON.stringify(tags) !== JSON.stringify(entry.tags)) throw new Error("Bundle library tags must be normalized and unique.");
  return { favorite: entry.favorite, tags };
}

async function validateV1Macro(value: Record<string, unknown>) {
  exact(value, ["schemaVersion", "id", "name", "target", "trigger", "playback", "steps", "notes", "createdAt", "updatedAt"]);
  const target = record(value.target);
  let trigger = record(value.trigger);
  // The strict v2 check below knows only the options that version 1.1.0 had.
  if (trigger.kind === "schedule") {
    exact(trigger, ["kind", "schedule"]);
    parseTriggerSchedule(trigger.schedule);
    trigger = { kind: "manual" };
  } else if ((trigger.kind === "hotkey" || trigger.kind === "gamepadButton") && "mode" in trigger) {
    parseTriggerMode(trigger);
    const { mode: _mode, ...started } = trigger;
    trigger = started;
  }
  const playback = record(value.playback);
  if (!Array.isArray(value.steps)) throw new Error("Macro steps must be an array.");
  const runError = runSettingsError(playback as unknown as PlaybackConfig);
  if (runError) throw new Error(runError);
  if (playback.randomDelayMs === 0 || playback.randomRadiusPx === 0) throw new Error("Invalid playback random setting.");
  // Only schema version 1 has the optional run settings.
  const commonPlayback = Object.fromEntries(Object.entries(playback).filter(([field]) => !(RUN_SETTING_FIELDS as readonly string[]).includes(field)));
  const converted = [];
  for (const item of value.steps) {
    const step = record(item);
    const fields = ["type", "id", "enabled"];
    fields.push("delayMs");
    if (step.type === "wait") fields.push("durationMs");
    if (isCombinedStep(step)) fields.push(...combinedStepFields(step));
    else if (step.type === "keyDown" || step.type === "keyUp") fields.push("vk", "scanCode", "extended", "label");
    else if (step.type === "mouseMove") fields.push("x", "y");
    else if (step.type === "mouseDown" || step.type === "mouseUp") fields.push("button", "x", "y");
    else if (step.type === "wheel") fields.push("delta", "x", "y");
    else if (step.type !== "wait") throw new Error("Unsupported macro step type.");
    exact(step, fields); identifier(step.id);
    if (typeof step.delayMs !== "number" || !Number.isSafeInteger(step.delayMs) || step.delayMs < 0) throw new Error("Invalid bundle step delay.");
    if (typeof step.enabled !== "boolean") throw new Error("Invalid step enabled state.");
    if ("button" in step && !["left", "right", "middle", "x1", "x2"].includes(String(step.button))) throw new Error("Unsupported mouse button.");
    if ("extended" in step && typeof step.extended !== "boolean") throw new Error("Invalid extended key state.");
    if ("label" in step && typeof step.label !== "string") throw new Error("Invalid key label.");
    const error = validateInputStep(step as unknown as InputStep);
    if (error) throw new Error(error);
    converted.push(step.type === "keyDown" || step.type === "keyUp"
      ? { type: step.type, id: step.id, enabled: step.enabled, delayMs: step.delayMs, key: { platform: "windows", vk: step.vk, scanCode: step.scanCode, extended: step.extended, label: step.label } }
      : { type: "wait", id: step.id, enabled: step.enabled, delayMs: 0, durationMs: step.type === "wait" ? step.durationMs : step.delayMs });
  }
  const problem = loopProblem(value.steps as unknown as InputStep[]);
  if (problem) throw new Error(problem);
  // The same strict validator checks common contracts without normalizing away unknown behavior.
  if (target.kind === "window") {
    exact(target, ["kind", "hwnd", "processId", "exeName", "title"], ["exePath", "processStartedAt"]);
    for (const field of ["exePath", "processStartedAt"]) if (target[field] !== undefined && typeof target[field] !== "string") throw new Error("Invalid window identity field.");
  }
  await validateSchemaV2ImportForMock(JSON.stringify({ ...value, schemaVersion: 2, platform: "windows", target: target.kind === "window" ? { ...target, exePath: target.exePath || "legacy-unavailable", processStartedAt: target.processStartedAt || "legacy-unavailable", platform: "windows" } : { ...target, platform: "windows" }, trigger, playback: { ...commonPlayback, repeatCount: playback.repeatCount ?? 1, durationMs: playback.durationMs ?? null }, steps: converted }));
}

/** Browser mock validation only; native storage always revalidates the raw bytes. */
export async function parseMacroBundleForMock(raw: string): Promise<MacroBundle> {
  if (new TextEncoder().encode(raw).byteLength > MAX_MACRO_BUNDLE_BYTES) throw new Error("Macro bundle exceeds size limit.");
  const parsed = parseJsonWithMetadata(raw);
  for (const number of parsed.numberLexemes) {
    if (number.path.join(".") === "bundleVersion" && number.raw !== "1") throw new Error("Unsupported bundle version.");
  }
  const bundle = exact(parsed.value, ["format", "bundleVersion", "entries"]);
  if (bundle.format !== "auto-macro-clicker-bundle" || bundle.bundleVersion !== 1) throw new Error("Unsupported macro bundle format or version.");
  if (!Array.isArray(bundle.entries) || !bundle.entries.length || bundle.entries.length > MAX_MACRO_BUNDLE_ENTRIES) throw new Error(`Bundle must contain 1–${MAX_MACRO_BUNDLE_ENTRIES} entries.`);
  const entryIds = new Set<string>(); const macroIds = new Set<string>();
  for (const item of bundle.entries) {
    const entry = exact(item, ["entryId", "macro", "visualConditions"], ["metadata"]);
    const entryId = identifier(entry.entryId);
    const macro = record(entry.macro); const macroId = identifier(macro.id);
    const index = bundle.entries.indexOf(item);
    const lexemes = parsed.numberLexemes.filter((number) => number.path[0] === "entries" && number.path[1] === index && number.path[2] === "macro")
      .map((number) => ({ ...number, path: number.path.slice(3) }));
    if (macro.schemaVersion === 1 && lexemes.some((number) => !/^steps\/\d+\/change\/(?:value|amount)$/.test(number.path.join("/")) && !/^-?(?:0|[1-9]\d*)$/.test(number.raw))) throw new Error("Bundle integer fields require integer JSON syntax.");
    if (macro.schemaVersion === 2) validateIntegerLexemes(lexemes);
    if (typeof macro.name !== "string" || !macro.name.trim() || new TextEncoder().encode(macro.name).byteLength > 512 ||
      typeof macro.notes !== "string" || new TextEncoder().encode(macro.notes).byteLength > 65_536) throw new Error("Bundle macro text exceeds limits.");
    const platform = macro.schemaVersion === 1 ? "windows" : macro.platform;
    const identity = `${platform}:${macroId}`;
    if (entryIds.has(entryId) || macroIds.has(identity)) throw new Error("Duplicate bundle entry or macro identity.");
    entryIds.add(entryId); macroIds.add(identity);
    if (!Array.isArray(macro.steps) || macro.steps.length > 10_000) throw new Error("Bundle macro exceeds step limit.");
    if (macro.schemaVersion === 1) await validateV1Macro(macro);
    else if (macro.schemaVersion === 2) await validateSchemaV2ImportForMock(JSON.stringify(macro));
    else throw new Error("Unsupported bundle macro schema version.");
    const plan = parseVisualPlan(entry.visualConditions); entry.visualConditions = plan;
    if (plan.key.macroId !== macroId || plan.key.platform !== platform) throw new Error("Visual-condition identity does not match its macro.");
    const steps = macro.steps as {id: string; type: string; enabled: boolean}[];
    validateVisualAttachments(plan, steps);
    const ids = new Set(steps.map((step) => step.id));
    for (const rule of plan.rules) {
      const index = steps.findIndex((step) => step.id === rule.beforeStepId);
      if (!ids.has(rule.beforeStepId) || conditionOutcomes(rule).some((outcome) => outcome.kind === "jump" && !steps.slice(index + 1).some((step) => step.id === outcome.stepId && (!rule.enabled || step.enabled)))) throw new Error("Visual condition refers to a missing or non-forward step.");
    }
    if (entry.metadata !== undefined) validateBundleMetadata(entry.metadata);
  }
  return bundle as unknown as MacroBundle;
}

export async function macroBundleDigest(raw: string): Promise<string> {
  const bytes = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(raw));
  return [...new Uint8Array(bytes)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

export function remapBundleEntry(entry: MacroBundleEntry): MacroBundleEntry {
  const copy = structuredClone(entry); const id = crypto.randomUUID();
  const stepIds = new Map(copy.macro.steps.map((step) => [step.id, crypto.randomUUID()]));
  const steps = copy.macro.steps.map((step) => ({ ...step, id: stepIds.get(step.id)! }));
  const platform = copy.macro.schemaVersion === 1 ? "windows" : (copy.macro as InspectedSchemaV2MacroProfile).platform;
  let target = copy.macro.target;
  if (target.kind === "window" && copy.macro.schemaVersion === 1) target = { ...target, exePath: "", processStartedAt: "" } as typeof target;
  if (target.kind === "window" && copy.macro.schemaVersion === 2 && platform === "macos") target = { ...target, userSessionId: `bundle-reselect:${crypto.randomUUID()}` } as typeof target;
  let name = "";
  for (const character of copy.macro.name) {
    if (new TextEncoder().encode(name + character).byteLength > 501) break;
    name += character;
  }
  const now = new Date().toISOString();
  copy.macro = { ...copy.macro, id, name: `${name} (imported)`, createdAt: now, updatedAt: now, trigger: { kind: "manual" }, target, steps } as MacroProfile | InspectedSchemaV2MacroProfile;
  copy.visualConditions.key = { platform, macroId: id };
  copy.visualConditions.rules = copy.visualConditions.rules.map((rule) => ({ ...mapConditionOutcomes(rule, (outcome) => outcome.kind === "jump" ? { kind: "jump", stepId: stepIds.get(outcome.stepId)! } : outcome), id: crypto.randomUUID(), beforeStepId: stepIds.get(rule.beforeStepId)! }));
  return copy;
}
