import { parseJsonWithoutDuplicateFields, validateSchemaV2DraftCandidate } from "./schema-v2-import-validation";
import { isEmergencyStopShortcut, parseShortcut, validateShortcutRegistration } from "./shortcut";
import { combinedStepFields, isCombinedStep } from "./combined-steps";
import { parseVisualPlan, storedVisualPlan } from "./visual-conditions";
import { parseTriggerMode, parseTriggerSchedule } from "./trigger-options";
import { SUPPORTED_GAMEPAD_BUTTONS, validateInputStep } from "./macro-utils";
import { RUN_SETTING_FIELDS, parseRunSettings } from "./run-settings";
import type { VisualPlan, VisualRect } from "./visual-conditions";
import type { InputStep, InspectedSchemaV2MacroProfile, MacroProfile } from "./types";

export const RECOVERY_KEY = "auto-macro-clicker-session-recovery";
export const RECOVERY_LIMIT = 2_000_000; // UTF-16 code units; at most 4 MB on disk.
export const RECOVERY_ENTRY_LIMIT = 24;
export type EditorConfiguration = Pick<MacroProfile, "name" | "notes" | "target" | "trigger" | "playback">;
type EntryBase = { id: string; sourceId: string; sourceRevision: string; label: string };
export type RecoveryEntry = EntryBase & (
  | { kind: "configuration"; draft: EditorConfiguration }
  | { kind: "timeline"; draft: InputStep[] }
  | { kind: "step"; draft: { step: InputStep; editor: { mode: "edit"; stepId: string } | { mode: "insert"; index: number } } }
  | { kind: "macos"; draft: InspectedSchemaV2MacroProfile }
  | { kind: "visual"; draft: { plan: VisualPlan; area: VisualRect; ruleId: string }; sourcePlan: VisualPlan }
);
export type ActiveRecovery = { entry: RecoveryEntry; restored: boolean; conflict: string | null };
export function editorConfiguration(profile: MacroProfile): EditorConfiguration {
  const { name, notes, target, trigger, playback } = profile;
  return structuredClone({ name, notes, target, trigger, playback });
}
/** A hotkey or schedule is briefly invalid while it is being typed. Keep the saved trigger
 *  in that case so every other edit to the macro stays recoverable. */
export function recoverableConfiguration(draft: MacroProfile, source: MacroProfile): EditorConfiguration {
  const configuration = editorConfiguration(draft);
  try {
    if (configuration.trigger.kind === "hotkey") validateShortcutRegistration(configuration.trigger.combo, "windows");
    if (configuration.trigger.kind === "schedule") parseTriggerSchedule(configuration.trigger.schedule);
    return configuration;
  } catch {
    return { ...configuration, trigger: structuredClone(source.trigger) };
  }
}
/** Full canonical source identity detects changes even when a timestamp is reused. */
export function recoverySourceRevision(value: unknown): string {
  return JSON.stringify(value, (_key, nested) => nested && typeof nested === "object" && !Array.isArray(nested)
    ? Object.fromEntries(Object.entries(nested).sort(([left], [right]) => left.localeCompare(right))) : nested);
}
function exact(value: unknown, keys: string[], optional: readonly string[] = []): asserts value is Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value) || Object.keys(value).some((key) => !keys.includes(key) && !optional.includes(key)) || keys.some((key) => !Object.prototype.hasOwnProperty.call(value, key))) throw new Error("Unsupported recovery fields");
}
function text(value: unknown, limit = 512): asserts value is string {
  if (typeof value !== "string" || value.length > limit) throw new Error("Invalid recovery text");
}
function integer(value: unknown, min = 0, max = Number.MAX_SAFE_INTEGER) {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < min || value > max) throw new Error("Invalid recovery number");
}
export function validateConfiguration(value: unknown): asserts value is EditorConfiguration {
  exact(value, ["name", "notes", "target", "trigger", "playback"]);
  text(value.name, 4096); text(value.notes, 100_000);
  const target = value.target as Record<string, unknown>;
  exact(target, target?.kind === "global" ? ["kind"] : ["kind", "hwnd", "processId", "exeName", "exePath", "processStartedAt", "title"]);
  if (target.kind === "window") {
    integer(target.hwnd, 1); integer(target.processId, 1, 4294967295);
    for (const field of ["exeName", "exePath", "processStartedAt", "title"]) text(target[field], 4096);
  } else if (target.kind !== "global") throw new Error("Unsupported recovered target");
  const trigger = value.trigger as Record<string, unknown>;
  const mode = trigger && "mode" in trigger ? ["mode"] : [];
  exact(trigger, trigger?.kind === "manual" ? ["kind"] : trigger?.kind === "schedule" ? ["kind", "schedule"] : trigger?.kind === "hotkey" ? ["kind", "combo", ...mode] : ["kind", "device", "button", ...mode]);
  parseTriggerMode(trigger);
  if (trigger.kind === "hotkey") { text(trigger.combo); if (isEmergencyStopShortcut(parseShortcut(trigger.combo, "windows"))) throw new Error("Ctrl+Alt+Esc is reserved for emergency stop"); }
  else if (trigger.kind === "gamepadButton") {
    if (trigger.device !== null) text(trigger.device);
    text(trigger.button);
    if (!SUPPORTED_GAMEPAD_BUTTONS.some((button) => button === trigger.button)) throw new Error("Unsupported recovered gamepad button");
  } else if (trigger.kind === "schedule") parseTriggerSchedule(trigger.schedule);
  else if (trigger.kind !== "manual") throw new Error("Unsupported recovered trigger");
  exact(value.playback, ["repeatCount", "durationMs", "initialDelayMs", "repeatDelayMs", "timingMode", "fixedStepDelayMs"], RUN_SETTING_FIELDS);
  // A draft can hold an interval that is still being typed; saving checks it.
  parseRunSettings(value.playback);
  integer(value.playback.repeatCount, 1, 4294967295);
  if (value.playback.durationMs !== null) integer(value.playback.durationMs, 1);
  for (const field of ["initialDelayMs", "repeatDelayMs", "fixedStepDelayMs"]) integer(value.playback[field]);
  if (!["recorded", "fixed"].includes(String(value.playback.timingMode))) throw new Error("Unsupported recovered timing");
}
export async function validateRecoveryEntry(value: unknown): Promise<RecoveryEntry> {
  const kind = (value as Record<string, unknown> | null)?.kind;
  exact(value, ["id", "sourceId", "sourceRevision", "label", "kind", "draft", ...(kind === "visual" ? ["sourcePlan"] : [])]);
  for (const field of ["id", "sourceId", "label"]) text(value[field]);
  text(value.sourceRevision, RECOVERY_LIMIT);
  if (!value.id || !value.sourceId || !value.sourceRevision) throw new Error("Missing recovery identity");
  if (kind === "configuration") validateConfiguration(value.draft);
  else if (kind === "timeline") {
    if (!Array.isArray(value.draft) || value.draft.length > 10_000) throw new Error("Recovered timeline exceeds limits");
    const ids = new Set<string>();
    for (const step of value.draft) {
      await validateRecoveryEntry({ ...value, kind: "step", id: `step:${value.sourceId}`, draft: { step, editor: { mode: "edit", stepId: step?.id } } });
      if (ids.has(step.id)) throw new Error("Duplicate recovered step identity"); ids.add(step.id);
    }
  }
  else if (kind === "step") {
    exact(value.draft, ["step", "editor"]);
    const step = value.draft.step as InputStep;
    const fields: Record<string, string[]> = {
      keyDown: ["vk", "scanCode", "extended", "label"], keyUp: ["vk", "scanCode", "extended", "label"],
      mouseMove: ["x", "y"], mouseDown: ["button", "x", "y"], mouseUp: ["button", "x", "y"], wheel: ["x", "y", "delta"], wait: ["durationMs"],
    };
    const ownFields = step && isCombinedStep(step) ? combinedStepFields(step) : fields[step?.type];
    if (!ownFields) throw new Error("Unsupported recovered input step");
    exact(step, ["id", "type", "enabled", "delayMs", ...ownFields]);
    text(step.id, 128); integer(step.delayMs);
    if (!step.id || typeof step.enabled !== "boolean") throw new Error("Invalid recovered input step");
    if (step.type === "keyDown" || step.type === "keyUp") { text(step.label, 512); if (typeof step.extended !== "boolean") throw new Error("Invalid key extended flag"); }
    if ((step.type === "mouseDown" || step.type === "mouseUp") && !["left", "right", "middle", "x1", "x2"].includes(step.button)) throw new Error("Invalid recovered mouse button");
    // A text step starts out empty, which is a draft worth keeping but not a step to save.
    const error = validateInputStep(step.type === "typeText" && step.text === "" ? { ...step, text: " " } : step); if (error) throw new Error(error);
    const editor = value.draft.editor as Record<string, unknown>;
    exact(editor, editor?.mode === "edit" ? ["mode", "stepId"] : ["mode", "index"]);
    if (editor.mode === "edit") { text(editor.stepId, 128); if (editor.stepId !== step.id) throw new Error("Recovered step identity mismatch"); }
    else if (editor.mode === "insert") integer(editor.index, 0, 100_000);
    else throw new Error("Unsupported recovered editor mode");
  }
  else if (kind === "macos") {
    const profile = value.draft as InspectedSchemaV2MacroProfile;
    if (profile?.platform !== "macos" || profile.steps?.length > 10_000) throw new Error("Unsupported recovered profile");
    await validateSchemaV2DraftCandidate(JSON.stringify(profile));
  } else if (kind === "visual") {
    exact(value.draft, ["plan", "area", "ruleId"]);
    // Snapshots from 1.1.0 hold version 1 plans.
    value.draft.plan = parseVisualPlan(value.draft.plan); value.sourcePlan = parseVisualPlan(value.sourcePlan);
    text(value.draft.ruleId, 128);
    exact(value.draft.area, ["x", "y", "width", "height"]);
    integer(value.draft.area.x, -2147483648, 2147483647); integer(value.draft.area.y, -2147483648, 2147483647);
    integer(value.draft.area.width, 1, 16000000); integer(value.draft.area.height, 1, 16000000);
    if (Number(value.draft.area.width) * Number(value.draft.area.height) > 16000000) throw new Error("Recovered capture area exceeds limits");
  } else throw new Error("Unsupported recovery draft kind");
  const entry = value as unknown as RecoveryEntry;
  const expectedId = entry.kind === "visual" ? `visual:${entry.draft.plan.key.platform}:${entry.sourceId}` : `${entry.kind}:${entry.sourceId}`;
  if (entry.id !== expectedId || (entry.kind === "macos" && entry.draft.id === "") || (entry.kind === "visual" && (entry.sourceId !== entry.draft.plan.key.macroId || JSON.stringify(entry.sourcePlan.key) !== JSON.stringify(entry.draft.plan.key)))) throw new Error("Recovery identity mismatch");
  return entry;
}
export async function parseRecoverySnapshot(raw: string): Promise<RecoveryEntry[]> {
  if (raw.length > RECOVERY_LIMIT) throw new Error("Recovery snapshot exceeds the 4 MB device-local limit");
  const snapshot = parseJsonWithoutDuplicateFields(raw);
  exact(snapshot, ["version", "entries"]);
  if (snapshot.version !== 1) throw new Error("Unsupported recovery snapshot version");
  if (!Array.isArray(snapshot.entries) || snapshot.entries.length > RECOVERY_ENTRY_LIMIT) throw new Error("Recovery entry limit exceeded");
  const entries: RecoveryEntry[] = [];
  for (const entry of snapshot.entries) entries.push(await validateRecoveryEntry(entry));
  if (new Set(entries.map((entry) => entry.id)).size !== entries.length) throw new Error("Duplicate recovery identity");
  return entries;
}
/** Draft content as saved to a snapshot or file. 1.1.0 drops a whole snapshot over one plan it cannot read. */
export function storedRecoveryDraft(draft: RecoveryEntry["draft"]): unknown {
  return "plan" in draft ? { ...draft, plan: storedVisualPlan(draft.plan) } : draft;
}
export function encodeRecoverySnapshot(entries: readonly RecoveryEntry[]): string {
  if (entries.length > RECOVERY_ENTRY_LIMIT) throw new Error("At most 24 unsaved drafts can be recovered; export or discard a draft first");
  const raw = JSON.stringify({ version: 1, entries: entries.map((entry) => entry.kind === "visual"
    ? { ...entry, draft: storedRecoveryDraft(entry.draft), sourcePlan: storedVisualPlan(entry.sourcePlan) } : entry) });
  if (raw.length > RECOVERY_LIMIT) throw new Error("Recovery exceeds the 4 MB device-local limit; export large drafts before closing");
  return raw;
}
