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
declare const schemaV2FiniteNumberBrand: unique symbol;
const schemaV2DisplayTopologyBrand: unique symbol = Symbol("schemaV2DisplayTopology");
export type SchemaV2U16 = number & { readonly [schemaV2IntegerBrand]: "u16" };
export type SchemaV2U32 = number & { readonly [schemaV2IntegerBrand]: "u32" };
export type SchemaV2JsonSafeU64 = number & {
  readonly [schemaV2IntegerBrand]: "jsonSafeU64";
};
export type SchemaV2FiniteNumber = number & {
  readonly [schemaV2FiniteNumberBrand]: "finite";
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

export function schemaV2FiniteNumber(
  value: number,
  field = "schema v2 number",
): SchemaV2FiniteNumber {
  if (!Number.isFinite(value)) {
    throw new Error(`${field} must be a finite number.`);
  }
  return (Object.is(value, -0) ? 0 : value) as SchemaV2FiniteNumber;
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

export type SchemaV2MacosWindowIdentity = Omit<
  Extract<SchemaV2WindowTarget, { platform: "macos" }>,
  "kind"
>;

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

export type SchemaV2DisplayTopologyFingerprint = `sha256:${string}`;

export interface SchemaV2DisplayBounds {
  readonly x: SchemaV2FiniteNumber;
  readonly y: SchemaV2FiniteNumber;
  readonly width: SchemaV2FiniteNumber;
  readonly height: SchemaV2FiniteNumber;
}

export interface SchemaV2DisplaySnapshot {
  readonly displayId: SchemaV2U32;
  readonly main: boolean;
  readonly bounds: SchemaV2DisplayBounds;
  readonly pixelsWide: SchemaV2U32;
  readonly pixelsHigh: SchemaV2U32;
  readonly pointsToPixelsX: SchemaV2FiniteNumber;
  readonly pointsToPixelsY: SchemaV2FiniteNumber;
}

export interface SchemaV2DisplayTopology {
  readonly fingerprint: SchemaV2DisplayTopologyFingerprint;
  readonly displays: readonly SchemaV2DisplaySnapshot[];
  readonly [schemaV2DisplayTopologyBrand]: true;
}

function schemaV2F64Bits(value: number): string {
  const buffer = new ArrayBuffer(8);
  const view = new DataView(buffer);
  view.setFloat64(0, Object.is(value, -0) ? 0 : value, false);
  return view.getBigUint64(0, false).toString(16).padStart(16, "0");
}

async function schemaV2Sha256(value: string): Promise<string> {
  const digest = await globalThis.crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(value),
  );
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join(
    "",
  );
}

function validateSchemaV2Display(display: SchemaV2DisplaySnapshot): SchemaV2DisplaySnapshot {
  if (typeof display.main !== "boolean") {
    throw new Error("Display main must be a boolean.");
  }
  const displayId = schemaV2U32(display.displayId, "displayId");
  const pixelsWide = schemaV2U32(display.pixelsWide, "pixelsWide");
  const pixelsHigh = schemaV2U32(display.pixelsHigh, "pixelsHigh");
  const x = schemaV2FiniteNumber(display.bounds.x, "bounds.x");
  const y = schemaV2FiniteNumber(display.bounds.y, "bounds.y");
  const width = schemaV2FiniteNumber(display.bounds.width, "bounds.width");
  const height = schemaV2FiniteNumber(display.bounds.height, "bounds.height");
  const pointsToPixelsX = schemaV2FiniteNumber(
    display.pointsToPixelsX,
    "pointsToPixelsX",
  );
  const pointsToPixelsY = schemaV2FiniteNumber(
    display.pointsToPixelsY,
    "pointsToPixelsY",
  );
  if (width <= 0 || height <= 0) {
    throw new Error("Display bounds must have positive width and height.");
  }
  if (!Number.isFinite(x + width) || !Number.isFinite(y + height)) {
    throw new Error("Display bounds endpoints must remain finite.");
  }
  if (pixelsWide === 0 || pixelsHigh === 0) {
    throw new Error("Display pixel dimensions must be positive.");
  }
  if (pointsToPixelsX <= 0 || pointsToPixelsY <= 0) {
    throw new Error("Display point-to-pixel ratios must be positive.");
  }

  return Object.freeze({
    displayId,
    main: display.main,
    bounds: Object.freeze({ x, y, width, height }),
    pixelsWide,
    pixelsHigh,
    pointsToPixelsX,
    pointsToPixelsY,
  });
}

export async function createSchemaV2DisplayTopology(
  input: readonly SchemaV2DisplaySnapshot[],
  expectedFingerprint?: string,
): Promise<SchemaV2DisplayTopology> {
  if (input.length === 0) {
    throw new Error("Display topology must contain at least one display.");
  }
  const displays = input.map(validateSchemaV2Display).sort((left, right) => {
    return left.displayId - right.displayId;
  });
  if (displays.some((display, index) => index > 0 && displays[index - 1].displayId === display.displayId)) {
    throw new Error("Display topology contains a duplicate displayId.");
  }
  if (displays.filter((display) => display.main).length !== 1) {
    throw new Error("Display topology must contain exactly one main display.");
  }

  const canonical =
    "amc-display-topology-v1" +
    displays
      .map((display) => {
        return `|${[
          display.displayId,
          display.main ? 1 : 0,
          schemaV2F64Bits(display.bounds.x),
          schemaV2F64Bits(display.bounds.y),
          schemaV2F64Bits(display.bounds.width),
          schemaV2F64Bits(display.bounds.height),
          display.pixelsWide,
          display.pixelsHigh,
          schemaV2F64Bits(display.pointsToPixelsX),
          schemaV2F64Bits(display.pointsToPixelsY),
        ].join(":")}`;
      })
      .join("");
  const fingerprint = `sha256:${await schemaV2Sha256(canonical)}` as const;
  if (expectedFingerprint !== undefined && expectedFingerprint !== fingerprint) {
    throw new Error("Display topology fingerprint does not match its canonical display snapshot.");
  }

  const topology = {
    fingerprint,
    displays: Object.freeze(displays),
  } as Omit<SchemaV2DisplayTopology, typeof schemaV2DisplayTopologyBrand> &
    Partial<Pick<SchemaV2DisplayTopology, typeof schemaV2DisplayTopologyBrand>>;
  Object.defineProperty(topology, schemaV2DisplayTopologyBrand, { value: true });
  return Object.freeze(topology) as SchemaV2DisplayTopology;
}

export interface SchemaV2PointerPosition {
  readonly space: "macosQuartzGlobalPoints";
  readonly x: SchemaV2FiniteNumber;
  readonly y: SchemaV2FiniteNumber;
  readonly topology: SchemaV2DisplayTopology;
}

export type SchemaV2PointerMappingStatus =
  | "exact"
  | "outOfBounds"
  | "ambiguous"
  | "topologyChanged";

export type SchemaV2ScrollAxis = "vertical" | "horizontal";
export type SchemaV2ScrollUnit = "line" | "pixel";
export type SchemaV2MomentumPhase =
  | "none"
  | "began"
  | "changed"
  | "ended"
  | "cancelled"
  | "mayBegin";
export type SchemaV2ScrollPhase = SchemaV2MomentumPhase;

// Diagnostic metadata never authorizes dispatch; the native backend must still
// pass its current capability, destination, topology, and lifecycle gates.
export type SchemaV2ScrollSupport =
  | { status: "supported" }
  | { status: "unverified"; reason: string }
  | { status: "unsupported"; reason: string };

export interface SchemaV2ScrollDelta {
  readonly axis: SchemaV2ScrollAxis;
  readonly unit: SchemaV2ScrollUnit;
  readonly delta: SchemaV2FiniteNumber;
  readonly precise: boolean;
  readonly directionInvertedFromDevice: boolean;
  readonly phase: SchemaV2ScrollPhase;
  readonly momentumPhase: SchemaV2MomentumPhase;
  readonly support: SchemaV2ScrollSupport;
}

export type SchemaV2GamepadButton =
  | "South"
  | "East"
  | "North"
  | "West"
  | "C"
  | "Z"
  | "LeftTrigger"
  | "LeftTrigger2"
  | "RightTrigger"
  | "RightTrigger2"
  | "Select"
  | "Start"
  | "Mode"
  | "LeftThumb"
  | "RightThumb"
  | "DPadUp"
  | "DPadDown"
  | "DPadLeft"
  | "DPadRight"
  | "Unknown";

export type SchemaV2TriggerSpec =
  | { readonly kind: "manual" }
  | { readonly kind: "hotkey"; readonly combo: string }
  | {
      readonly kind: "gamepadButton";
      readonly device: string | null;
      readonly button: SchemaV2GamepadButton;
    };

export interface SchemaV2PlaybackConfig {
  readonly repeatCount: SchemaV2U32;
  readonly durationMs: SchemaV2JsonSafeU64 | null;
  readonly initialDelayMs: SchemaV2JsonSafeU64;
  readonly repeatDelayMs: SchemaV2JsonSafeU64;
  readonly timingMode: "recorded" | "fixed";
  readonly fixedStepDelayMs: SchemaV2JsonSafeU64;
  /** Left out when off. */
  readonly runUntilStopped?: boolean;
  /** Click where the pointer is instead of at the recorded position. Left out when off. */
  readonly useCurrentPosition?: boolean;
}

interface SchemaV2StepBase {
  readonly id: string;
  readonly enabled: boolean;
  readonly delayMs: SchemaV2JsonSafeU64;
}

type SchemaV2KeyStepFor<TPlatform extends MacroPlatform> = SchemaV2StepBase &
  (
    | { readonly type: "keyDown"; readonly key: SchemaV2NativeKeyFor<TPlatform> }
    | { readonly type: "keyUp"; readonly key: SchemaV2NativeKeyFor<TPlatform> }
  );

type SchemaV2MacosPointerStep = SchemaV2StepBase &
  (
    | { readonly type: "pointerMove"; readonly position: SchemaV2PointerPosition }
    | {
        readonly type: "buttonDown" | "buttonUp";
        readonly button: MouseButton;
        readonly position: SchemaV2PointerPosition;
      }
    | {
        readonly type: "scroll";
        readonly position: SchemaV2PointerPosition;
        readonly scroll: SchemaV2ScrollDelta;
      }
  );

export type SchemaV2InputStepFor<TPlatform extends MacroPlatform> =
  | SchemaV2KeyStepFor<TPlatform>
  | (TPlatform extends "macos" ? SchemaV2MacosPointerStep : never)
  | (SchemaV2StepBase & {
      readonly type: "wait";
      readonly durationMs: SchemaV2JsonSafeU64;
    });

export type SchemaV2InputStep =
  | SchemaV2InputStepFor<"windows">
  | SchemaV2InputStepFor<"macos">;

/**
 * Complete receive-only schema-v2 profile contract. The current renderer does
 * not construct or edit this shape; raw imports are validated by Rust and kept
 * inactive until the native runtime explicitly supports schema v2.
 */
export type SchemaV2MacroProfile<
  TPlatform extends MacroPlatform = MacroPlatform,
> = TPlatform extends MacroPlatform
  ? {
      readonly schemaVersion: typeof MACRO_SCHEMA_VERSION_V2;
      readonly platform: TPlatform;
      readonly id: string;
      readonly name: string;
      readonly target: SchemaV2TargetSpecFor<TPlatform>;
      readonly trigger: SchemaV2TriggerSpec;
      readonly playback: SchemaV2PlaybackConfig;
      readonly steps: readonly SchemaV2InputStepFor<TPlatform>[];
      readonly notes: string;
      readonly createdAt: string;
      readonly updatedAt: string;
    }
  : never;

/**
 * Renderer inspection shape returned only after Rust validates the complete,
 * platform-correlated profile. It is widened so draft updates can
 * be expressed without weakening the persisted schema contract above.
 */
export interface InspectedSchemaV2MacroProfile {
  readonly schemaVersion: typeof MACRO_SCHEMA_VERSION_V2;
  readonly platform: MacroPlatform;
  readonly id: string;
  readonly name: string;
  readonly target: SchemaV2TargetSpec;
  readonly trigger: SchemaV2TriggerSpec;
  readonly playback: SchemaV2PlaybackConfig;
  readonly steps: readonly SchemaV2InputStep[];
  readonly notes: string;
  readonly createdAt: string;
  readonly updatedAt: string;
}

export interface SavedMacosMacro {
  readonly summary: InactiveSchemaV2MacroSummary;
  readonly profile: InspectedSchemaV2MacroProfile;
}

export interface SchemaV2ImportSummary {
  readonly platform: MacroPlatform;
  readonly id: string;
  readonly name: string;
  readonly active: false;
}

export interface MacroImportInspection {
  readonly schemaVersion: number;
}

export interface InactiveSchemaV2MacroSummary {
  readonly storageKey: string;
  readonly schemaVersion: typeof MACRO_SCHEMA_VERSION_V2;
  readonly platform: MacroPlatform;
  readonly id: string;
  readonly name: string;
  readonly reason: string;
}

export interface InactiveSchemaV1MacroSummary {
  readonly storageKey: string;
  readonly schemaVersion: 1;
  readonly platform: "windows";
  readonly id: string;
  readonly name: string;
  readonly reason: string;
}

export type TriggerSpec =
  | { kind: "manual" }
  | { kind: "hotkey"; combo: string; mode?: TriggerMode }
  | { kind: "gamepadButton"; device?: string | null; button: string; mode?: TriggerMode }
  | { kind: "schedule"; schedule: TriggerSchedule };

/** Left out when the trigger only starts the macro, as in version 1.1.0. */
export type TriggerMode = "toggle" | "hold";

export type TriggerSchedule =
  | { kind: "every"; intervalMs: number }
  /** A local 24-hour time such as "09:30". */
  | { kind: "daily"; time: string };

export type TimingMode = "recorded" | "fixed";

export interface PlaybackConfig {
  repeatCount?: number | null;
  durationMs?: number | null;
  initialDelayMs: number;
  repeatDelayMs: number;
  timingMode: TimingMode;
  fixedStepDelayMs: number;
  /** The settings below are left out when unset; see `run-settings.ts`. */
  runUntilStopped?: boolean;
  /** Click where the pointer is instead of at the recorded position. */
  useCurrentPosition?: boolean;
  /** The longest random extra wait before each new key or button press. */
  randomDelayMs?: number;
  /** The furthest a click can land from its position. */
  randomRadiusPx?: number;
}

export type MouseButton = "left" | "right" | "middle" | "x1" | "x2";
export type KeyModifier = "ctrl" | "shift" | "alt" | "win";

/** What a variable of a running macro holds. */
export type VariableValue = number | string;
export type VariableChange = { kind: "set"; value: VariableValue } | { kind: "add"; amount: number };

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
    }
  | {
      type: "typeText";
      id: string;
      enabled: boolean;
      delayMs: number;
      text: string;
      /** Wait after each character. Left out for the default wait. */
      charDelayMs?: number;
    }
  | {
      type: "click";
      id: string;
      enabled: boolean;
      delayMs: number;
      button: MouseButton;
      clicks: 1 | 2;
      x: number;
      y: number;
    }
  | {
      type: "keyPress";
      id: string;
      enabled: boolean;
      delayMs: number;
      vk: number;
      scanCode: number;
      extended: boolean;
      label: string;
      modifiers: KeyModifier[];
    }
  | {
      type: "loopStart";
      id: string;
      enabled: boolean;
      delayMs: number;
      /** How many times the steps up to the matching loop end run at most. */
      count: number;
    }
  | {
      type: "loopEnd";
      id: string;
      enabled: boolean;
      delayMs: number;
    }
  | {
      type: "setVariable";
      id: string;
      enabled: boolean;
      delayMs: number;
      name: string;
      change: VariableChange;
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

export type TargetWindow =
  | {
      hwnd: number;
      processId: number;
      exeName: string;
      exePath: string;
      processStartedAt: string;
      title: string;
    }
  | {
      platform: "macos";
      targetId: string;
      label: string;
    };

export type PermissionCapabilityState = "available" | "notGranted" | "error";
export type HotkeyCapabilityState = "available" | "unavailable" | "error";
export type SecureInputState = "clear" | "active" | "unknown" | "error";
export type UserSessionState = "active" | "inactive" | "unknown" | "error";
export type RuntimePlatform = "windows" | "macos" | "unsupported";
export type InputCleanupState = "verified" | "unverified";

export interface CapabilityStatus<TState extends string> {
  state: TState;
  detail: string | null;
}

export type CapabilityRequestKind = "recording" | "inputPosting" | "targetControl";

export interface CapabilityRequestAttempts {
  recording: boolean;
  inputPosting: boolean;
  targetControl: boolean;
}

export interface PlatformCapabilitySnapshot {
  revision: number;
  platform: RuntimePlatform;
  recording: CapabilityStatus<PermissionCapabilityState>;
  inputPosting: CapabilityStatus<PermissionCapabilityState>;
  targetControl: CapabilityStatus<PermissionCapabilityState>;
  hotkeys: CapabilityStatus<HotkeyCapabilityState>;
  secureInput: CapabilityStatus<SecureInputState>;
  userSession: CapabilityStatus<UserSessionState>;
  inputCleanup: CapabilityStatus<InputCleanupState>;
  requestAttempts: CapabilityRequestAttempts;
}

export type TargetSelectionFailureKind =
  | "staleTarget"
  | "missingTarget"
  | "ambiguousTarget"
  | "focusRefused"
  | "permissionLost"
  | "protectedDestination"
  | "unsupported"
  | "backendError";

export type TargetSelectionOutcome =
  | {
      status: "selected";
      platform: "macos";
      selectionId: string;
      label: string;
      target: SchemaV2MacosWindowIdentity;
    }
  | {
      status: "rejected";
      reason: TargetSelectionFailureKind;
      detail: string;
    };

export interface GamepadInfo {
  id: string;
  name: string;
  power: string | null;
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

/** Waiting means that a window of this app is in front, so no input can be sent. */
export type PlaybackState = "idle" | "running" | "waiting" | "paused" | "stopping";

export interface PlaybackStatus {
  state: PlaybackState;
  macroId: string | null;
}

export interface RunEvent {
  /** A check is made before its step. The step itself may then be skipped. */
  kind: "step" | "check";
  stepId: string;
  /** The repeats around the step, outermost first. */
  passes: Array<{ pass: number; count: number }>;
  /** Which time the whole macro runs, from 1. */
  run: number;
  /** Time since the start of the run, without the start delay. */
  atMs: number;
}

export interface RunProgress {
  macroId: string | null;
  runId: number;
  /** Set while the start delay counts down. */
  startsInMs: number | null;
  completedRuns: number;
  /** The latest events, oldest first. The last one is where the run is. */
  events: RunEvent[];
  stepCounts: Record<string, number>;
}

export type RunOutcome = "finished" | "stopped" | "stoppedByCheck" | "failed";

/** Sent once when a run is over. */
export interface RunEnded {
  outcome: RunOutcome;
  error: string | null;
  /** False when a key or button could not be let go. */
  inputsReleased: boolean;
  progress: RunProgress;
}

/** A deleted macro or a thrown-away recording that can still be brought back. */
export interface RemovedMacro {
  id: string;
  kind: "macro" | "recording";
  platform: MacroPlatform;
  name: string;
  stepCount: number;
  removedAtMs: number;
}

export interface RestoredMacro {
  platform: MacroPlatform;
  id: string;
  /** Its shortcut, button or schedule belongs to another macro by now. */
  triggerRemoved: boolean;
}

/** The steps a macro had before a recording replaced them. */
export interface MacroVersion {
  id: string;
  savedAtMs: number;
  stepCount: number;
}

export interface FinalCandidateGateState {
  enabled: boolean;
  gate: string;
  nativeRecording: boolean;
  selectedWindowPlayback: boolean;
  globalPlayback: boolean;
  storageActivation: boolean;
}

export interface FinalCandidateRecordingStatus {
  active: boolean;
  draftRetained: boolean;
  sessionId: string | null;
  macroProfile: InspectedSchemaV2MacroProfile | null;
  steps: readonly SchemaV2InputStep[];
}

export interface RecordingStatus {
  active: boolean;
  macroId: string | null;
  macroProfile: MacroProfile | null;
  sessionId: string | null;
  steps: InputStep[];
  edit?: RecordingEdit;
  /** Why capture ended before the user finished it. The draft is kept. */
  interruptedReason?: string;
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
  /** Pass back to `play_macro`, so that a release or second press can end the run. */
  triggerRun?: number;
}

export interface ScheduleStatus {
  revision: number;
  /** A safety stop happened and the user has not allowed schedules since. */
  paused: boolean;
  /** The latest skipped start of each macro that has not started since. */
  skips: Array<{ macroId: string; reason: string; skippedAt: string }>;
}

export interface EmergencyStopStatus {
  hotkey: string;
  generation: number;
  recordingStopped: boolean;
  /** The recording ended but waits to be finished or thrown away. */
  recordingDraftRetained: boolean;
  triggerRestorationError: string | null;
  playback: PlaybackStatus;
}

export interface PlatformSafetyStopStatus {
  reason: string;
  generation: number;
  recordingStopped: boolean;
  recordingDraftRetained: boolean;
  triggerRestorationError: string | null;
  playback: PlaybackStatus;
}

export interface EmergencyStopHotkeyStatus {
  hotkey: string;
  generation: number;
  registered: boolean;
  error: string | null;
}

export type ScreenPickMode = "point" | "area" | "picture" | "color";

/** Desktop pixels, the same ones that steps and visual conditions use. */
export type ScreenSelection =
  | { kind: "point"; x: number; y: number }
  | { kind: "area"; rect: { x: number; y: number; width: number; height: number } }
  /** The pixels that were on the screen when the picker opened, without this app. */
  | { kind: "picture"; rect: { x: number; y: number; width: number; height: number }; reference: { width: number; height: number; rgbaBase64: string } }
  | { kind: "color"; x: number; y: number; red: number; green: number; blue: number };

export interface SchemaV2UpgradeStatus {
  backupAvailable: boolean;
  storeUsesV2: boolean;
  backupPath: string;
  message: string;
}

export interface SchemaV2RestoreResult {
  restoredProfiles: number;
  message: string;
  triggerWarning: string | null;
}
