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
