import { schemaV2JsonSafeU64, schemaV2U32 } from "./types";
import type {
  InputStep,
  InspectedSchemaV2MacroProfile,
  MacroProfile,
  MouseButton,
  PlaybackConfig,
  TargetSpec,
  TriggerMode,
  TriggerSpec,
} from "./types";
import {
  importCombinedStep,
  isCombinedStep,
  keyPressLabel,
  typedTextSummary,
  validateCombinedStep,
} from "./combined-steps";
import { flowStepDetail, flowStepTitle, loopProblem } from "./flow-steps";
import { parseRunSettings, runSettingsError } from "./run-settings";
import type { RunSettings } from "./run-settings";
import { parseShortcut } from "./shortcut";
import { parseTriggerMode, parseTriggerSchedule, scheduleLabel, triggerModeLabel } from "./trigger-options";

export const CURRENT_MACRO_SCHEMA_VERSION = 1;
export const UNVERSIONED_LEGACY_SCHEMA_VERSION = 1;
export type InputStepType = InputStep["type"];
const U16_MAX = 65_535;
const U32_MAX = 4_294_967_295;
const I32_MIN = -2_147_483_648;
const I32_MAX = 2_147_483_647;
const U64_JSON_MAX = Number.MAX_SAFE_INTEGER;
export const SUPPORTED_GAMEPAD_BUTTONS = [
  "South",
  "East",
  "North",
  "West",
  "C",
  "Z",
  "LeftTrigger",
  "LeftTrigger2",
  "RightTrigger",
  "RightTrigger2",
  "Select",
  "Start",
  "Mode",
  "LeftThumb",
  "RightThumb",
  "DPadUp",
  "DPadDown",
  "DPadLeft",
  "DPadRight",
  "Unknown",
] as const;

export function createEmptyMacro(name = "New macro"): MacroProfile {
  const now = new Date().toISOString();
  return {
    schemaVersion: CURRENT_MACRO_SCHEMA_VERSION,
    id: crypto.randomUUID(),
    name,
    target: { kind: "global" },
    trigger: { kind: "manual" },
    playback: defaultPlayback(),
    steps: [],
    notes: "",
    createdAt: now,
    updatedAt: now,
  };
}

/** An empty Mac macro. Macs cannot store the Windows format of `createEmptyMacro`. */
export function createEmptyMacosMacro(name = "New macro"): InspectedSchemaV2MacroProfile {
  const now = new Date().toISOString();
  return {
    schemaVersion: 2,
    platform: "macos",
    id: crypto.randomUUID(),
    name,
    // Run stays off until the user chooses a window.
    target: { kind: "global", platform: "macos" },
    trigger: { kind: "manual" },
    playback: {
      repeatCount: schemaV2U32(1),
      durationMs: null,
      initialDelayMs: schemaV2JsonSafeU64(0),
      repeatDelayMs: schemaV2JsonSafeU64(0),
      timingMode: "recorded",
      fixedStepDelayMs: schemaV2JsonSafeU64(0),
    },
    steps: [],
    notes: "",
    createdAt: now,
    updatedAt: now,
  };
}

export function createInputStep(type: InputStepType): InputStep {
  const common = {
    id: crypto.randomUUID(),
    enabled: true,
    delayMs: 0,
  };

  switch (type) {
    case "keyDown":
    case "keyUp":
      return { ...common, type, vk: 65, scanCode: 30, extended: false, label: "A" };
    case "mouseMove":
      return { ...common, type, x: 0, y: 0 };
    case "mouseDown":
    case "mouseUp":
      return { ...common, type, button: "left", x: 0, y: 0 };
    case "wheel":
      return { ...common, type, delta: 120, x: 0, y: 0 };
    case "wait":
      return { ...common, type, durationMs: 500 };
    case "typeText":
      return { ...common, type, text: "" };
    case "click":
      return { ...common, type, button: "left", clicks: 1, x: 0, y: 0 };
    case "keyPress":
      return { ...common, type, vk: 13, scanCode: 28, extended: false, label: "Enter", modifiers: [] };
    case "loopStart":
      return { ...common, type, count: 2 };
    case "loopEnd":
      return { ...common, type };
    case "setVariable":
      return { ...common, type, name: "counter", change: { kind: "add", amount: 1 } };
  }
}

export function insertInputSteps(
  steps: InputStep[],
  index: number,
  inserted: InputStep[],
): InputStep[] {
  if (!Number.isInteger(index) || index < 0 || index > steps.length) {
    throw new Error("Choose a valid insertion point.");
  }
  return [...steps.slice(0, index), ...inserted, ...steps.slice(index)];
}

export function replaceInputSteps(
  steps: InputStep[],
  selectedIds: ReadonlySet<string>,
  replacements: InputStep[],
): InputStep[] {
  const indexes = selectedStepIndexes(steps, selectedIds);
  if (indexes.length === 0) throw new Error("Select one or more steps to replace.");
  if (!indexesAreContiguous(indexes)) {
    throw new Error("Re-recording requires one contiguous selection.");
  }
  return [
    ...steps.slice(0, indexes[0]),
    ...replacements,
    ...steps.slice(indexes[indexes.length - 1] + 1),
  ];
}

export function moveSelectedInputSteps(
  steps: InputStep[],
  selectedIds: ReadonlySet<string>,
  direction: "up" | "down",
): InputStep[] {
  const indexes = selectedStepIndexes(steps, selectedIds);
  if (indexes.length === 0) return steps;
  if (!indexesAreContiguous(indexes)) {
    throw new Error("Select one contiguous range to move.");
  }

  const start = indexes[0];
  const end = indexes[indexes.length - 1];
  if ((direction === "up" && start === 0) || (direction === "down" && end === steps.length - 1)) {
    return steps;
  }

  const block = steps.slice(start, end + 1);
  if (direction === "up") {
    return [
      ...steps.slice(0, start - 1),
      ...block,
      steps[start - 1],
      ...steps.slice(end + 1),
    ];
  }
  return [
    ...steps.slice(0, start),
    steps[end + 1],
    ...block,
    ...steps.slice(end + 2),
  ];
}

export function selectedStepIndexes(
  steps: InputStep[],
  selectedIds: ReadonlySet<string>,
): number[] {
  const indexes: number[] = [];
  steps.forEach((step, index) => {
    if (selectedIds.has(step.id)) indexes.push(index);
  });
  return indexes;
}

export function indexesAreContiguous(indexes: number[]): boolean {
  return indexes.every((index, position) => position === 0 || index === indexes[position - 1] + 1);
}

export function stepMatchesFilter(step: InputStep, query: string): boolean {
  const needle = query.trim().toLowerCase();
  if (!needle) return true;
  const searchable = [
    step.type,
    stepTitle(step),
    stepDetail(step),
    step.enabled ? "enabled on" : "disabled off",
    `${step.delayMs} ms`,
  ];
  return searchable.some((value) => value.toLowerCase().includes(needle));
}

export function validateInputStep(step: InputStep): string | null {
  if (step.type !== "wait" && (!Number.isSafeInteger(step.delayMs) || step.delayMs < 0)) {
    return "Wait before step must be a non-negative whole number.";
  }
  if (isCombinedStep(step)) return validateCombinedStep(step);
  if ((step.type === "keyDown" || step.type === "keyUp") && !step.label.trim()) {
    return "Key label is required.";
  }
  if ((step.type === "keyDown" || step.type === "keyUp") &&
      (!Number.isInteger(step.vk) || step.vk < 0 || step.vk > U16_MAX ||
       !Number.isInteger(step.scanCode) || step.scanCode < 0 || step.scanCode > U16_MAX)) {
    return "Virtual key and scan code must be whole numbers from 0 to 65535.";
  }
  if (step.type === "wait" && (!Number.isSafeInteger(step.durationMs) || step.durationMs < 0)) {
    return "Wait duration must be a non-negative whole number.";
  }
  if (step.type === "mouseMove" || step.type === "mouseDown" || step.type === "mouseUp" || step.type === "wheel") {
    if (!Number.isInteger(step.x) || step.x < I32_MIN || step.x > I32_MAX ||
        !Number.isInteger(step.y) || step.y < I32_MIN || step.y > I32_MAX) {
      return "Pointer coordinates must be whole numbers in the signed 32-bit range.";
    }
  }
  if (step.type === "wheel" &&
      (!Number.isInteger(step.delta) || step.delta < I32_MIN || step.delta > I32_MAX)) {
    return "Wheel delta must be a whole number in the signed 32-bit range.";
  }
  return null;
}

export function parseImportedMacroJson(raw: string): MacroProfile {
  const classified = classifyImportedMacroJson(raw);
  if (classified.kind === "schemaV2") {
    throw new Error(
      "Import failed: schema v2 profiles must be validated by the native storage boundary.",
    );
  }
  return classified.profile;
}

export type ClassifiedMacroImport =
  | { kind: "schemaV1"; profile: MacroProfile }
  | { kind: "schemaV2"; raw: string };

export function classifyImportedMacroJson(raw: string): ClassifiedMacroImport {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    throw new Error("Import failed: the selected file is not valid JSON.");
  }

  if (isRecord(parsed) && parsed.schemaVersion === 2) {
    return { kind: "schemaV2", raw };
  }
  return { kind: "schemaV1", profile: normalizeImportedMacro(parsed) };
}

export function normalizeImportedMacro(value: unknown): MacroProfile {
  if (!isRecord(value)) {
    throw new Error("Import failed: the file does not contain a macro profile.");
  }

  const schemaVersion = normalizeSchemaVersion(value.schemaVersion);
  const now = new Date().toISOString();
  const name = nonEmptyString(value.name, "Imported macro");

  return {
    schemaVersion,
    id: crypto.randomUUID(),
    name,
    target: normalizeTarget(value.target),
    trigger: normalizeTrigger(value.trigger),
    playback: normalizePlayback(value.playback),
    steps: normalizeSteps(value.steps),
    notes: typeof value.notes === "string" ? value.notes : "",
    createdAt: now,
    updatedAt: now,
  };
}

export function defaultPlayback(): PlaybackConfig {
  return {
    repeatCount: 1,
    durationMs: null,
    initialDelayMs: 0,
    repeatDelayMs: 0,
    timingMode: "recorded",
    fixedStepDelayMs: 40,
  };
}

function normalizeSchemaVersion(value: unknown): number {
  const sourceVersion =
    value == null ? UNVERSIONED_LEGACY_SCHEMA_VERSION : integerValue(value);

  if (sourceVersion !== CURRENT_MACRO_SCHEMA_VERSION) {
    throw new Error(
      `Import failed: macro schema version ${String(
        value,
      )} is not supported by this version of Auto Macro Clicker.`,
    );
  }

  return CURRENT_MACRO_SCHEMA_VERSION;
}

function normalizeTarget(value: unknown): TargetSpec {
  if (value == null) {
    return { kind: "global" };
  }
  if (!isRecord(value)) {
    throw new Error("Import failed: target is not a supported target specification.");
  }
  if (value.kind === "global") {
    return { kind: "global" };
  }
  if (value.kind !== "window") {
    throw new Error(`Import failed: target kind '${String(value.kind)}' is not supported.`);
  }

  return {
    kind: "window",
    hwnd: boundedInteger(value.hwnd, 0, 0, U64_JSON_MAX),
    processId: boundedInteger(aliased(value, "processId", "process_id"), 0, 0, U32_MAX),
    exeName: stringValue(aliased(value, "exeName", "exe_name"), "unknown.exe"),
    exePath: stringValue(aliased(value, "exePath", "exe_path"), ""),
    processStartedAt: stringValue(aliased(value, "processStartedAt", "process_started_at"), ""),
    title: stringValue(value.title, "Imported target"),
  };
}

function normalizeTrigger(value: unknown): TriggerSpec {
  if (value == null) {
    return { kind: "manual" };
  }
  if (!isRecord(value)) {
    throw new Error("Import failed: trigger is not a supported trigger specification.");
  }

  if (value.kind === "manual") {
    return { kind: "manual" };
  }

  if (value.kind === "hotkey") {
    const combo = stringValue(value.combo, "");
    if (!combo.trim()) {
      throw new Error("Import failed: hotkey trigger must include a key combination.");
    }
    if (!isSupportedHotkeyCombo(combo)) {
      throw new Error(`Import failed: hotkey '${combo}' is not supported.`);
    }
    return { kind: "hotkey", combo, ...importedMode(value) };
  }

  if (value.kind === "gamepadButton") {
    if (value.device !== undefined && value.device !== null && typeof value.device !== "string") {
      throw new Error("Import failed: gamepad device must be a string or null.");
    }
    if (typeof value.device === "string" && !value.device.trim()) {
      throw new Error("Import failed: gamepad device must be non-empty or null.");
    }
    const device = typeof value.device === "string" ? value.device.trim() : null;
    const button = stringValue(value.button, "").trim();
    if (!button) {
      throw new Error("Import failed: gamepad trigger must include a button.");
    }
    if (!isSupportedGamepadButton(button)) {
      throw new Error(`Import failed: gamepad button '${button}' is not supported.`);
    }
    return {
      kind: "gamepadButton",
      device,
      button,
      ...importedMode(value),
    };
  }

  if (value.kind === "schedule") {
    try {
      return { kind: "schedule", schedule: parseTriggerSchedule(value.schedule) };
    } catch (error) {
      throw new Error(`Import failed: ${error instanceof Error ? error.message : String(error)}`);
    }
  }

  throw new Error(`Import failed: trigger kind '${String(value.kind)}' is not supported.`);
}

function importedMode(trigger: Record<string, unknown>): { mode?: TriggerMode } {
  try {
    return parseTriggerMode(trigger);
  } catch (error) {
    throw new Error(`Import failed: ${error instanceof Error ? error.message : String(error)}`);
  }
}

function normalizePlayback(value: unknown): PlaybackConfig {
  const defaults = defaultPlayback();
  if (!isRecord(value)) {
    return defaults;
  }

  if (
    value.timingMode !== undefined &&
    value.timingMode !== "recorded" &&
    value.timingMode !== "fixed"
  ) {
    throw new Error(
      `Import failed: timing mode '${String(value.timingMode)}' is not supported.`,
    );
  }
  const timingMode = value.timingMode === "fixed" ? "fixed" : "recorded";
  const durationMs = nullableBoundedInteger(
    value.durationMs,
    defaults.durationMs,
    U64_JSON_MAX,
  );
  let runSettings: RunSettings;
  try {
    runSettings = parseRunSettings(value);
  } catch (error) {
    throw new Error(`Import failed: ${error instanceof Error ? error.message : String(error)}`);
  }
  const playback: PlaybackConfig = {
    repeatCount: boundedInteger(value.repeatCount, defaults.repeatCount ?? 1, 1, U32_MAX),
    durationMs: durationMs && durationMs > 0 ? durationMs : null,
    initialDelayMs: boundedInteger(value.initialDelayMs, defaults.initialDelayMs, 0, U64_JSON_MAX),
    repeatDelayMs: boundedInteger(value.repeatDelayMs, defaults.repeatDelayMs, 0, U64_JSON_MAX),
    timingMode,
    fixedStepDelayMs: boundedInteger(
      value.fixedStepDelayMs,
      defaults.fixedStepDelayMs,
      0,
      U64_JSON_MAX,
    ),
    ...runSettings,
  };
  const error = runSettingsError(playback);
  if (error) throw new Error(`Import failed: ${error}`);
  return playback;
}

function normalizeSteps(value: unknown): InputStep[] {
  if (!Array.isArray(value)) {
    return [];
  }

  const steps = value.map((step, index) => normalizeStep(step, index));
  const problem = loopProblem(steps);
  if (problem) throw new Error(`Import failed: ${problem}`);
  return steps;
}

function normalizeStep(value: unknown, index: number): InputStep {
  if (!isRecord(value) || typeof value.type !== "string") {
    throw new Error(`Import failed: step ${index + 1} is not a supported input step.`);
  }

  const base = {
    id: crypto.randomUUID(),
    enabled: typeof value.enabled === "boolean" ? value.enabled : true,
    delayMs: boundedInteger(aliased(value, "delayMs", "delay_ms"), 0, 0, U64_JSON_MAX),
  };

  switch (value.type) {
    case "keyDown":
    case "keyUp": {
      const scanCode = strictBoundedInteger(
        aliased(value, "scanCode", "scan_code"),
        0,
        0,
        U16_MAX,
        `step ${index + 1} scanCode`,
      );
      return {
        ...base,
        type: value.type,
        vk: boundedInteger(value.vk, 0, 0, U16_MAX),
        scanCode,
        extended: value.extended === true,
        label: stringValue(value.label, `VK ${boundedInteger(value.vk, 0, 0, U16_MAX)}`),
      };
    }
    case "mouseMove":
      return {
        ...base,
        type: "mouseMove",
        x: boundedInteger(value.x, 0, I32_MIN, I32_MAX),
        y: boundedInteger(value.y, 0, I32_MIN, I32_MAX),
      };
    case "mouseDown":
    case "mouseUp":
      return {
        ...base,
        type: value.type,
        button: normalizeMouseButton(value.button),
        x: boundedInteger(value.x, 0, I32_MIN, I32_MAX),
        y: boundedInteger(value.y, 0, I32_MIN, I32_MAX),
      };
    case "wheel":
      return {
        ...base,
        type: "wheel",
        delta: boundedInteger(value.delta, 0, I32_MIN, I32_MAX),
        x: boundedInteger(value.x, 0, I32_MIN, I32_MAX),
        y: boundedInteger(value.y, 0, I32_MIN, I32_MAX),
      };
    case "wait":
      return {
        ...base,
        // Wait steps use durationMs as their only timing value. Keep the
        // legacy field at zero so schema-version 1 remains compatible.
        delayMs: 0,
        type: "wait",
        durationMs: boundedInteger(aliased(value, "durationMs", "duration_ms"), 500, 0, U64_JSON_MAX),
      };
    case "typeText":
    case "click":
    case "keyPress":
    case "loopStart":
    case "loopEnd":
    case "setVariable":
      try {
        return importCombinedStep({ ...value, type: value.type });
      } catch (error) {
        throw new Error(`Import failed: step ${index + 1} ${error instanceof Error ? error.message : String(error)}`);
      }
    default:
      throw new Error(`Import failed: step ${index + 1} has unsupported type '${value.type}'.`);
  }
}

function normalizeMouseButton(value: unknown): MouseButton {
  if (
    value === "left" ||
    value === "right" ||
    value === "middle" ||
    value === "x1" ||
    value === "x2"
  ) {
    return value;
  }
  throw new Error(`Import failed: mouse button '${String(value)}' is not supported.`);
}

function isSupportedHotkeyCombo(combo: string): boolean {
  try {
    parseShortcut(combo, "windows");
    return true;
  } catch {
    return false;
  }
}

function isSupportedGamepadButton(button: string): boolean {
  return SUPPORTED_GAMEPAD_BUTTONS.some(
    (supported) => supported.toLowerCase() === button.toLowerCase(),
  );
}

/**
 * Older files spell some fields in snake_case, and the backend still reads
 * them (the serde aliases in `model.rs`). Ignoring them here would replace a
 * recorded delay or target identity with a default.
 */
function aliased(value: Record<string, unknown>, field: string, legacyField: string): unknown {
  return value[field] === undefined ? value[legacyField] : value[field];
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function stringValue(value: unknown, fallback: string): string {
  return typeof value === "string" ? value : fallback;
}

function nonEmptyString(value: unknown, fallback: string): string {
  return typeof value === "string" && value.trim() ? value : fallback;
}

function integerValue(value: unknown): number | null {
  return typeof value === "number" && Number.isInteger(value) ? value : null;
}

function boundedInteger(value: unknown, fallback: number, min: number, max: number): number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    return fallback;
  }

  return Math.min(max, Math.max(min, Math.round(value)));
}

function strictBoundedInteger(
  value: unknown,
  fallback: number,
  min: number,
  max: number,
  field: string,
): number {
  if (value === undefined) return fallback;
  if (
    typeof value !== "number" ||
    !Number.isInteger(value) ||
    value < min ||
    value > max
  ) {
    throw new Error(`Import failed: ${field} must be an integer from ${min} to ${max}.`);
  }
  return value;
}

function nullableBoundedInteger(
  value: unknown,
  fallback: number | null | undefined,
  max: number,
): number | null {
  if (value === undefined) {
    return fallback ?? null;
  }

  if (value === null) {
    return null;
  }

  return boundedInteger(value, fallback ?? 0, 0, max);
}

export function stepTitle(step: InputStep): string {
  switch (step.type) {
    case "keyDown":
      return `Key down ${step.label}`;
    case "keyUp":
      return `Key up ${step.label}`;
    case "mouseMove":
      return "Move pointer";
    case "mouseDown":
      return `${capitalize(step.button)} button down`;
    case "mouseUp":
      return `${capitalize(step.button)} button up`;
    case "wheel":
      return step.delta > 0 ? "Wheel up" : "Wheel down";
    case "wait":
      return "Wait";
    case "typeText":
      return "Type text";
    case "click":
      return `${capitalize(step.button)} ${step.clicks === 2 ? "double click" : "click"}`;
    case "keyPress":
      return `Press ${keyPressLabel(step)}`;
    case "loopStart":
    case "loopEnd":
    case "setVariable":
      return flowStepTitle(step);
  }
}

export function stepDetail(step: InputStep): string {
  switch (step.type) {
    case "keyDown":
    case "keyUp":
    case "keyPress":
      return `VK ${step.vk} / scan ${step.scanCode}`;
    case "mouseMove":
      return `${step.x}, ${step.y}`;
    case "mouseDown":
    case "mouseUp":
    case "click":
      return `${step.x}, ${step.y}`;
    case "wheel":
      return `${step.delta} at ${step.x}, ${step.y}`;
    case "wait":
      return `${step.durationMs} ms`;
    case "typeText":
      return typedTextSummary(step.text);
    case "loopStart":
    case "loopEnd":
    case "setVariable":
      return flowStepDetail(step);
  }
}

export function targetLabel(target: TargetSpec): string {
  if (target.kind === "global") {
    return "Global";
  }
  return `${target.title} · ${target.exeName}`;
}

export function triggerLabel(trigger: TriggerSpec): string {
  switch (trigger.kind) {
    case "manual":
      return "Manual";
    case "hotkey":
      return `${trigger.combo || "Hotkey"}${triggerModeLabel(trigger.mode)}`;
    case "gamepadButton":
      return `${trigger.button || "Gamepad"}${triggerModeLabel(trigger.mode)}`;
    case "schedule":
      return scheduleLabel(trigger.schedule);
  }
}

function capitalize(value: string): string {
  return value.slice(0, 1).toUpperCase() + value.slice(1);
}
