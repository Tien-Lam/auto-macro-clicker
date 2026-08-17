export type TargetSpec =
  | { kind: "global" }
  | {
      kind: "window";
      hwnd: number;
      processId: number;
      exeName: string;
      exePath: string;
      processStartedAt: string;
      title: string;
    };

// Schema v2 contracts are deliberately not wired into persistence yet. The
// pre-v2 backup/migration and foreign-profile storage work must land first.
export const MACRO_SCHEMA_VERSION_V2 = 2 as const;
export type MacroPlatform = "windows" | "macos";
export const SCHEMA_V2_U16_MAX = 65_535;
export const SCHEMA_V2_U32_MAX = 4_294_967_295;
export const SCHEMA_V2_JSON_SAFE_U64_MAX = Number.MAX_SAFE_INTEGER;

declare const schemaV2IntegerBrand: unique symbol;
export type SchemaV2U16 = number & { readonly [schemaV2IntegerBrand]: "u16" };
export type SchemaV2U32 = number & { readonly [schemaV2IntegerBrand]: "u32" };
export type SchemaV2JsonSafeU64 = number & {
  readonly [schemaV2IntegerBrand]: "jsonSafeU64";
};

function schemaV2UnsignedInteger<T extends number>(
  value: number,
  max: number,
  field: string,
): T {
  if (!Number.isSafeInteger(value) || value < 0 || value > max) {
    throw new Error(`${field} must be a whole number from 0 to ${max}.`);
  }
  return value as T;
}

export function schemaV2U16(value: number, field = "native key code"): SchemaV2U16 {
  return schemaV2UnsignedInteger<SchemaV2U16>(value, SCHEMA_V2_U16_MAX, field);
}

export function schemaV2U32(value: number, field = "native identifier"): SchemaV2U32 {
  return schemaV2UnsignedInteger<SchemaV2U32>(value, SCHEMA_V2_U32_MAX, field);
}

export function schemaV2JsonSafeU64(
  value: number,
  field = "native identifier",
): SchemaV2JsonSafeU64 {
  return schemaV2UnsignedInteger<SchemaV2JsonSafeU64>(
    value,
    SCHEMA_V2_JSON_SAFE_U64_MAX,
    field,
  );
}

export type SchemaV2MacroOrigin =
  | { schemaVersion: typeof MACRO_SCHEMA_VERSION_V2; platform: "windows" }
  | { schemaVersion: typeof MACRO_SCHEMA_VERSION_V2; platform: "macos" };

export type SchemaV2WindowTarget =
  | {
      kind: "window";
      platform: "windows";
      hwnd: SchemaV2JsonSafeU64;
      processId: SchemaV2U32;
      exeName: string;
      exePath: string;
      processStartedAt: string;
      title: string;
    }
  | {
      kind: "window";
      platform: "macos";
      windowId: SchemaV2U32;
      processId: SchemaV2U32;
      bundleId: string;
      executablePath: string;
      processStartedAt: string;
      userSessionId: string;
      title: string;
    };

export type SchemaV2TargetSpec =
  | { kind: "global"; platform: MacroPlatform }
  | SchemaV2WindowTarget;

export type SchemaV2TargetSpecFor<TPlatform extends MacroPlatform> =
  | { kind: "global"; platform: TPlatform }
  | Extract<SchemaV2WindowTarget, { platform: TPlatform }>;

export type SchemaV2NativeKey =
  | {
      platform: "windows";
      vk: SchemaV2U16;
      scanCode: SchemaV2U16;
      extended: boolean;
      label: string;
    }
  | { platform: "macos"; keyCode: SchemaV2U16; label: string };

export type SchemaV2NativeKeyFor<TPlatform extends MacroPlatform> = Extract<
  SchemaV2NativeKey,
  { platform: TPlatform }
>;

export type TriggerSpec =
  | { kind: "manual" }
  | { kind: "hotkey"; combo: string }
  | { kind: "gamepadButton"; device?: string | null; button: string };

export type TimingMode = "recorded" | "fixed";

export interface PlaybackConfig {
  repeatCount?: number | null;
  durationMs?: number | null;
  initialDelayMs: number;
  repeatDelayMs: number;
  timingMode: TimingMode;
  fixedStepDelayMs: number;
}

export type MouseButton = "left" | "right" | "middle" | "x1" | "x2";

export type InputStep =
  | {
      type: "keyDown" | "keyUp";
      id: string;
      enabled: boolean;
      delayMs: number;
      vk: number;
      scanCode: number;
      extended: boolean;
      label: string;
    }
  | {
      type: "mouseMove";
      id: string;
      enabled: boolean;
      delayMs: number;
      x: number;
      y: number;
    }
  | {
      type: "mouseDown" | "mouseUp";
      id: string;
      enabled: boolean;
      delayMs: number;
      button: MouseButton;
      x: number;
      y: number;
    }
  | {
      type: "wheel";
      id: string;
      enabled: boolean;
      delayMs: number;
      delta: number;
      x: number;
      y: number;
    }
  | {
      type: "wait";
      id: string;
      enabled: boolean;
      delayMs: number;
      durationMs: number;
    };

export interface MacroProfile {
  schemaVersion: number;
  id: string;
  name: string;
  target: TargetSpec;
  trigger: TriggerSpec;
  playback: PlaybackConfig;
  steps: InputStep[];
  notes: string;
  createdAt: string;
  updatedAt: string;
}

export interface TargetWindow {
  hwnd: number;
  processId: number;
  exeName: string;
  exePath: string;
  processStartedAt: string;
  title: string;
}

export interface GamepadInfo {
  id: string;
  name: string;
  power?: string | null;
}

export type GamepadAvailability = "initializing" | "available" | "unavailable";

export interface GamepadRegistrationStatus {
  macroId: string;
  device: string | null;
  button: string;
  registered: boolean;
  error: string | null;
}

export interface GamepadStatus {
  revision: number;
  availability: GamepadAvailability;
  error: string | null;
  restartRequired: boolean;
  devices: GamepadInfo[];
  registrations: GamepadRegistrationStatus[];
}

export interface TriggerHealthStatus {
  revision: number;
  dispatchEnabled: boolean;
  error: string | null;
}

export interface HotkeyRegistrationStatus {
  macroId: string;
  combo: string;
  registered: boolean;
  error: string | null;
}

export type PlaybackState = "idle" | "running" | "paused" | "stopping";

export interface PlaybackStatus {
  state: PlaybackState;
  macroId?: string | null;
}

export interface RecordingStatus {
  active: boolean;
  macroId?: string | null;
  macroProfile?: MacroProfile | null;
  sessionId?: string | null;
  steps?: InputStep[];
  edit?: RecordingEdit | null;
}

export type RecordingEdit =
  | { kind: "replaceAll" }
  | { kind: "insert"; index: number }
  | { kind: "replaceRange"; start: number; end: number };

export interface RecordingEvent {
  sessionId: string;
  step: InputStep;
}

export interface TriggerFired {
  macroId: string;
  source: string;
  generation: number;
  triggerRevision: number;
}

export interface EmergencyStopStatus {
  hotkey: string;
  generation: number;
  recordingStopped: boolean;
  triggerRestorationError: string | null;
  playback: PlaybackStatus;
}

export interface EmergencyStopHotkeyStatus {
  hotkey: string;
  generation: number;
  registered: boolean;
  error?: string | null;
}
