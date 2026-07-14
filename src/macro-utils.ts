import type {
  InputStep,
  MacroProfile,
  MouseButton,
  PlaybackConfig,
  TargetSpec,
  TriggerSpec,
} from "./types";

export const CURRENT_MACRO_SCHEMA_VERSION = 1;
export const UNVERSIONED_LEGACY_SCHEMA_VERSION = 1;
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

export function parseImportedMacroJson(raw: string): MacroProfile {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    throw new Error("Import failed: the selected file is not valid JSON.");
  }

  return normalizeImportedMacro(parsed);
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
    repeatDelayMs: 250,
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
    processId: boundedInteger(value.processId, 0, 0, U32_MAX),
    exeName: stringValue(value.exeName, "unknown.exe"),
    exePath: stringValue(value.exePath, ""),
    processStartedAt: stringValue(value.processStartedAt, ""),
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
    return { kind: "hotkey", combo };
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
    };
  }

  throw new Error(`Import failed: trigger kind '${String(value.kind)}' is not supported.`);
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
  return {
    repeatCount: nullableBoundedInteger(value.repeatCount, defaults.repeatCount, U32_MAX),
    durationMs: nullableBoundedInteger(value.durationMs, defaults.durationMs, U64_JSON_MAX),
    initialDelayMs: boundedInteger(value.initialDelayMs, defaults.initialDelayMs, 0, U64_JSON_MAX),
    repeatDelayMs: boundedInteger(value.repeatDelayMs, defaults.repeatDelayMs, 0, U64_JSON_MAX),
    timingMode,
    fixedStepDelayMs: boundedInteger(
      value.fixedStepDelayMs,
      defaults.fixedStepDelayMs,
      0,
      U64_JSON_MAX,
    ),
  };
}

function normalizeSteps(value: unknown): InputStep[] {
  if (!Array.isArray(value)) {
    return [];
  }

  return value.map((step, index) => normalizeStep(step, index));
}

function normalizeStep(value: unknown, index: number): InputStep {
  if (!isRecord(value) || typeof value.type !== "string") {
    throw new Error(`Import failed: step ${index + 1} is not a supported input step.`);
  }

  const base = {
    id: crypto.randomUUID(),
    enabled: typeof value.enabled === "boolean" ? value.enabled : true,
    delayMs: boundedInteger(value.delayMs, 0, 0, U64_JSON_MAX),
  };

  switch (value.type) {
    case "keyDown":
    case "keyUp": {
      const scanCode = strictBoundedInteger(
        value.scanCode,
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
        type: "wait",
        durationMs: boundedInteger(value.durationMs, 500, 0, U64_JSON_MAX),
      };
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
  let keyCount = 0;

  for (const rawPart of combo.split("+")) {
    const part = rawPart.trim().toLowerCase();
    if (!part) continue;
    if (
      ["ctrl", "control", "alt", "option", "shift", "win", "windows", "meta", "cmd", "command"]
        .includes(part)
    ) {
      continue;
    }

    if (!isSupportedHotkeyKey(part)) {
      return false;
    }
    keyCount += 1;
  }

  return keyCount === 1;
}

function isSupportedHotkeyKey(key: string): boolean {
  if (/^[a-z0-9]$/.test(key)) {
    return true;
  }

  if (/^f\d{1,2}$/.test(key)) {
    const number = Number(key.slice(1));
    return number >= 1 && number <= 24;
  }

  return [
    "escape",
    "esc",
    "space",
    "enter",
    "return",
    "tab",
    "backspace",
    "delete",
    "del",
    "insert",
    "ins",
    "home",
    "end",
    "pageup",
    "pgup",
    "pagedown",
    "pgdn",
    "left",
    "right",
    "up",
    "down",
  ].includes(key);
}

function isSupportedGamepadButton(button: string): boolean {
  return SUPPORTED_GAMEPAD_BUTTONS.some(
    (supported) => supported.toLowerCase() === button.toLowerCase(),
  );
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
  }
}

export function stepDetail(step: InputStep): string {
  switch (step.type) {
    case "keyDown":
    case "keyUp":
      return `VK ${step.vk} / scan ${step.scanCode}`;
    case "mouseMove":
      return `${step.x}, ${step.y}`;
    case "mouseDown":
    case "mouseUp":
      return `${step.x}, ${step.y}`;
    case "wheel":
      return `${step.delta} at ${step.x}, ${step.y}`;
    case "wait":
      return `${step.durationMs} ms`;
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
      return trigger.combo || "Hotkey";
    case "gamepadButton":
      return trigger.button || "Gamepad";
  }
}

function capitalize(value: string): string {
  return value.slice(0, 1).toUpperCase() + value.slice(1);
}
