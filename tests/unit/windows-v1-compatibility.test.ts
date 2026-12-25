import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import tauriWindowsConfig from "../../src-tauri/tauri.windows.conf.json";
import statusFixture from "../../src-tauri/tests/fixtures/ipc-v1-windows-status-contract.json";
import profileFixture from "../../src-tauri/tests/fixtures/schema-v1-windows-boundaries.json";
import { parseImportedMacroJson } from "../../src/macro-utils";
import type {
  CapabilityRequestKind,
  EmergencyStopHotkeyStatus,
  EmergencyStopStatus,
  GamepadAvailability,
  GamepadStatus,
  HotkeyCapabilityState,
  HotkeyRegistrationStatus,
  InputStep,
  InputCleanupState,
  MacroProfile,
  MouseButton,
  PermissionCapabilityState,
  PlatformCapabilitySnapshot,
  RuntimePlatform,
  PlatformSafetyStopStatus,
  PlaybackConfig,
  PlaybackStatus,
  RecordingEdit,
  RecordingEvent,
  RecordingStatus,
  SecureInputState,
  TargetWindow,
  TargetSelectionFailureKind,
  TargetSpec,
  ScheduleStatus,
  TriggerFired,
  TriggerHealthStatus,
  TriggerSpec,
  UserSessionState,
} from "../../src/types";

interface WindowsV1IpcStatusContract {
  targetWindow: TargetWindow;
  macosTargetWindow: TargetWindow;
  recordingStatuses: RecordingStatus[];
  recordingEvents: RecordingEvent[];
  playbackStatuses: PlaybackStatus[];
  triggerFired: TriggerFired;
  scheduleTriggerFired: TriggerFired;
  scheduleStatuses: ScheduleStatus[];
  emergencyStopStatus: EmergencyStopStatus;
  platformSafetyStopStatus: PlatformSafetyStopStatus;
  emergencyStopHotkeyStatuses: EmergencyStopHotkeyStatus[];
  hotkeyRegistrationStatuses: HotkeyRegistrationStatus[];
  gamepadStatus: GamepadStatus;
  triggerHealthStatuses: TriggerHealthStatus[];
  platformCapabilities: PlatformCapabilitySnapshot;
  triggers: TriggerSpec[];
  targets: TargetSpec[];
  playbackConfigs: PlaybackConfig[];
  recordingEdits: RecordingEdit[];
  mouseButtons: MouseButton[];
  permissionCapabilityStates: PermissionCapabilityState[];
  hotkeyCapabilityStates: HotkeyCapabilityState[];
  secureInputStates: SecureInputState[];
  userSessionStates: UserSessionState[];
  runtimePlatforms: RuntimePlatform[];
  inputCleanupStates: InputCleanupState[];
  targetSelectionFailureKinds: TargetSelectionFailureKind[];
  capabilityRequestKinds: CapabilityRequestKind[];
  gamepadAvailabilities: GamepadAvailability[];
}

const typedBoundarySteps = [
  {
    type: "keyDown",
    id: "v1-key-min",
    enabled: true,
    delayMs: 0,
    vk: 0,
    scanCode: 0,
    extended: false,
    label: "Minimum native key",
  },
  {
    type: "keyUp",
    id: "v1-key-max",
    enabled: true,
    delayMs: 9_007_199_254_740_991,
    vk: 65_535,
    scanCode: 65_535,
    extended: true,
    label: "Maximum native key",
  },
  {
    type: "mouseMove",
    id: "v1-pointer-bounds",
    enabled: true,
    delayMs: 1,
    x: -2_147_483_648,
    y: 2_147_483_647,
  },
  {
    type: "mouseDown",
    id: "v1-button-down",
    enabled: true,
    delayMs: 2,
    button: "x1",
    x: 2_147_483_647,
    y: -2_147_483_648,
  },
  {
    type: "mouseUp",
    id: "v1-button-up",
    enabled: false,
    delayMs: 3,
    button: "x2",
    x: -2_147_483_648,
    y: 2_147_483_647,
  },
  {
    type: "wheel",
    id: "v1-wheel-bounds",
    enabled: true,
    delayMs: 4,
    delta: -2_147_483_648,
    x: 2_147_483_647,
    y: -2_147_483_648,
  },
  {
    type: "wait",
    id: "v1-wait-max",
    enabled: true,
    delayMs: 0,
    durationMs: 9_007_199_254_740_991,
  },
] satisfies InputStep[];

const typedBoundaryProfile = {
  schemaVersion: 1,
  id: "windows-v1-boundaries",
  name: "Windows v1 native boundaries",
  target: {
    kind: "window",
    hwnd: 9_007_199_254_740_991,
    processId: 4_294_967_295,
    exeName: "boundary.exe",
    exePath: "C:\\Fixtures\\boundary.exe",
    processStartedAt: "133700000000000001",
    title: "Boundary target",
  },
  trigger: { kind: "gamepadButton", device: null, button: "DPadRight" },
  playback: {
    repeatCount: 4_294_967_295,
    durationMs: 9_007_199_254_740_991,
    initialDelayMs: 9_007_199_254_740_991,
    repeatDelayMs: 9_007_199_254_740_991,
    timingMode: "fixed",
    fixedStepDelayMs: 9_007_199_254_740_991,
  },
  steps: typedBoundarySteps,
  notes: "Automated compatibility fixture; never dispatch these synthetic boundary values.",
  createdAt: "2026-08-19T00:00:00.000000001Z",
  updatedAt: "2026-08-19T00:00:00.000000002Z",
} satisfies MacroProfile;

const typedStatusContract = {
  targetWindow: {
    hwnd: 4242,
    processId: 31_337,
    exeName: "notepad.exe",
    exePath: "C:\\Windows\\System32\\notepad.exe",
    processStartedAt: "133700000000000001",
    title: "Compatibility target",
  },
  macosTargetWindow: {
    platform: "macos",
    targetId: "macos-target:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    label: "Editor · Window 1 · 1280×720 at 0,24",
  },
  recordingStatuses: [
    {
      active: true,
      macroId: "macro-1",
      macroProfile: null,
      sessionId: "recording-session-1",
      steps: [
        {
          type: "wait",
          id: "preview-wait",
          enabled: true,
          delayMs: 0,
          durationMs: 25,
        },
      ],
      edit: { kind: "replaceRange", start: 1, end: 2 },
    },
    {
      active: false,
      macroId: null,
      macroProfile: typedBoundaryProfile,
      sessionId: null,
      steps: [],
    },
  ],
  recordingEvents: typedBoundarySteps.map((step, index) => ({
    sessionId: `recording-session-${index}`,
    step,
  })),
  playbackStatuses: [
    { state: "idle", macroId: null },
    { state: "running", macroId: "macro-1" },
    { state: "waiting", macroId: "macro-1" },
    { state: "paused", macroId: "macro-1" },
    { state: "stopping", macroId: "macro-1" },
  ],
  triggerFired: {
    macroId: "macro-1",
    source: "hotkey:Ctrl+Alt+P",
    generation: 7,
    triggerRevision: 12,
  },
  scheduleTriggerFired: {
    macroId: "macro-1",
    source: "schedule",
    generation: 7,
    triggerRevision: 12,
    triggerRun: 3,
  },
  scheduleStatuses: [
    { revision: 0, paused: true, skips: [] },
    {
      revision: 1,
      paused: false,
      skips: [{
        macroId: "macro-1",
        reason: "another macro was running or starting",
        skippedAt: "2026-12-23T09:30:00Z",
      }],
    },
  ],
  emergencyStopStatus: {
    hotkey: "Ctrl+Alt+Esc",
    generation: 8,
    recordingStopped: true,
    recordingDraftRetained: true,
    triggerRestorationError: null,
    playback: { state: "stopping", macroId: "macro-1" },
  },
  platformSafetyStopStatus: {
    reason: "the active GUI session resigned",
    generation: 9,
    recordingStopped: true,
    recordingDraftRetained: false,
    triggerRestorationError: null,
    playback: { state: "stopping", macroId: "macro-1" },
  },
  emergencyStopHotkeyStatuses: [
    {
      hotkey: "Ctrl+Alt+Esc",
      generation: 7,
      registered: true,
      error: null,
    },
    {
      hotkey: "Ctrl+Alt+Esc",
      generation: 8,
      registered: false,
      error: "already registered by another process",
    },
  ],
  hotkeyRegistrationStatuses: [
    {
      macroId: "macro-1",
      combo: "Ctrl+Alt+P",
      registered: true,
      error: null,
    },
    {
      macroId: "macro-2",
      combo: "Shift+Win+F12",
      registered: false,
      error: "already registered",
    },
  ],
  gamepadStatus: {
    revision: 4,
    availability: "available",
    error: null,
    restartRequired: false,
    devices: [
      {
        id: "GamepadId(0)",
        name: "Compatibility controller",
        power: null,
      },
    ],
    registrations: [
      {
        macroId: "macro-3",
        device: null,
        button: "South",
        registered: true,
        error: null,
      },
    ],
  },
  triggerHealthStatuses: [
    { revision: 12, dispatchEnabled: true, error: null },
    {
      revision: 13,
      dispatchEnabled: false,
      error: "persisted trigger restoration failed",
    },
  ],
  platformCapabilities: {
    revision: 9,
    platform: "windows",
    recording: { state: "available", detail: null },
    inputPosting: { state: "available", detail: null },
    targetControl: { state: "available", detail: null },
    hotkeys: { state: "unavailable", detail: "reserved shortcut unavailable" },
    secureInput: { state: "clear", detail: null },
    userSession: { state: "active", detail: null },
    inputCleanup: { state: "verified", detail: null },
    requestAttempts: {
      recording: false,
      inputPosting: true,
      targetControl: false,
    },
  },
  triggers: [
    { kind: "manual" },
    { kind: "hotkey", combo: "Ctrl+Alt+P" },
    { kind: "gamepadButton", device: null, button: "South" },
    { kind: "hotkey", combo: "F6", mode: "toggle" },
    { kind: "gamepadButton", device: null, button: "South", mode: "hold" },
    { kind: "schedule", schedule: { kind: "every", intervalMs: 60_000 } },
    { kind: "schedule", schedule: { kind: "daily", time: "09:30" } },
  ],
  targets: [
    { kind: "global" },
    {
      kind: "window",
      hwnd: 4242,
      processId: 31_337,
      exeName: "notepad.exe",
      exePath: "C:\\Windows\\System32\\notepad.exe",
      processStartedAt: "133700000000000001",
      title: "Compatibility target",
    },
  ],
  playbackConfigs: [
    {
      repeatCount: 1,
      durationMs: null,
      initialDelayMs: 0,
      repeatDelayMs: 0,
      timingMode: "recorded",
      fixedStepDelayMs: 40,
    },
    typedBoundaryProfile.playback,
  ],
  recordingEdits: [
    { kind: "replaceAll" },
    { kind: "insert", index: 3 },
    { kind: "replaceRange", start: 1, end: 2 },
  ],
  mouseButtons: ["left", "right", "middle", "x1", "x2"],
  permissionCapabilityStates: ["available", "notGranted", "error"],
  hotkeyCapabilityStates: ["available", "unavailable", "error"],
  secureInputStates: ["clear", "active", "unknown", "error"],
  userSessionStates: ["active", "inactive", "unknown", "error"],
  runtimePlatforms: ["windows", "macos", "unsupported"],
  inputCleanupStates: ["verified", "unverified"],
  targetSelectionFailureKinds: [
    "staleTarget",
    "missingTarget",
    "ambiguousTarget",
    "focusRefused",
    "permissionLost",
    "protectedDestination",
    "unsupported",
    "backendError",
  ],
  capabilityRequestKinds: ["recording", "inputPosting", "targetControl"],
  gamepadAvailabilities: ["initializing", "available", "unavailable"],
} satisfies WindowsV1IpcStatusContract;

function pngDimensions(bytes: Buffer): [number, number] {
  expect(Array.from(bytes.subarray(0, 8))).toEqual([137, 80, 78, 71, 13, 10, 26, 10]);
  return [bytes.readUInt32BE(16), bytes.readUInt32BE(20)];
}

function validatePngBackedIco(bytes: Buffer): number[] {
  expect(bytes.length).toBeGreaterThanOrEqual(6);
  expect(bytes.readUInt16LE(0)).toBe(0);
  expect(bytes.readUInt16LE(2)).toBe(1);
  const count = bytes.readUInt16LE(4);
  expect(count).toBeGreaterThan(0);
  expect(bytes.length).toBeGreaterThanOrEqual(6 + count * 16);

  const dimensions: number[] = [];
  for (let index = 0; index < count; index += 1) {
    const entry = 6 + index * 16;
    const width = bytes[entry] === 0 ? 256 : bytes[entry];
    const height = bytes[entry + 1] === 0 ? 256 : bytes[entry + 1];
    expect(height).toBe(width);
    expect(bytes[entry + 2]).toBe(0);
    expect(bytes[entry + 3]).toBe(0);
    expect(bytes.readUInt16LE(entry + 4)).toBe(0);
    expect(bytes.readUInt16LE(entry + 6)).toBe(32);
    const imageSize = bytes.readUInt32LE(entry + 8);
    const imageOffset = bytes.readUInt32LE(entry + 12);
    expect(imageSize).toBeGreaterThan(8);
    expect(imageOffset).toBeGreaterThanOrEqual(6 + count * 16);
    expect(imageOffset + imageSize).toBeLessThanOrEqual(bytes.length);
    const image = bytes.subarray(imageOffset, imageOffset + imageSize);
    expect(Array.from(image.subarray(0, 8))).toEqual([137, 80, 78, 71, 13, 10, 26, 10]);
    expect(image.readUInt32BE(16)).toBe(width);
    expect(image.readUInt32BE(20)).toBe(height);
    dimensions.push(width);
  }

  return dimensions;
}

describe("Windows v1 compatibility contracts", () => {
  it("keeps the shared IPC status and event fixture byte-for-shape exact", () => {
    expect(typedStatusContract).toEqual(statusFixture);
  });

  it("keeps Windows v1 native payloads while assigning fresh import identities", () => {
    const rawProfile = profileFixture[0];
    const parsed = parseImportedMacroJson(JSON.stringify(rawProfile));

    expect(parsed).toMatchObject({
      schemaVersion: rawProfile.schemaVersion,
      name: rawProfile.name,
      target: rawProfile.target,
      trigger: rawProfile.trigger,
      playback: rawProfile.playback,
      notes: rawProfile.notes,
    });
    expect(parsed.steps.map(({ id: _id, ...step }) => step)).toEqual(
      rawProfile.steps.map(({ id: _id, ...step }) => step),
    );
    expect(parsed.id).not.toBe(rawProfile.id);
    const importedStepIds = parsed.steps.map((step) => step.id);
    const storedStepIds = new Set(rawProfile.steps.map((step) => step.id));
    expect(new Set(importedStepIds).size).toBe(importedStepIds.length);
    expect(importedStepIds.every((id) => !storedStepIds.has(id))).toBe(true);
    expect(parsed.createdAt).toBe(parsed.updatedAt);
    expect(parsed.createdAt).not.toBe(rawProfile.createdAt);
  });

  it("keeps the NSIS bundle and checked-in Windows icon assets intact", () => {
    expect(tauriWindowsConfig.bundle.targets).toEqual(["nsis"]);
    expect(tauriWindowsConfig.bundle.windows.nsis).toMatchObject({
      installerIcon: "icons/icon.ico",
      uninstallerIcon: "icons/icon.ico",
      installMode: "currentUser",
      languages: ["English"],
      displayLanguageSelector: false,
    });
    expect(tauriWindowsConfig.bundle.icon).toEqual([
      "icons/32x32.png",
      "icons/128x128.png",
      "icons/128x128@2x.png",
      "icons/icon.ico",
    ]);

    const icon32 = readFileSync(new URL("../../src-tauri/icons/32x32.png", import.meta.url));
    const icon128 = readFileSync(new URL("../../src-tauri/icons/128x128.png", import.meta.url));
    const icon256 = readFileSync(
      new URL("../../src-tauri/icons/128x128@2x.png", import.meta.url),
    );
    expect(pngDimensions(icon32)).toEqual([32, 32]);
    expect(pngDimensions(icon128)).toEqual([128, 128]);
    expect(pngDimensions(icon256)).toEqual([256, 256]);

    const ico = readFileSync(new URL("../../src-tauri/icons/icon.ico", import.meta.url));
    expect(validatePngBackedIco(ico)).toEqual([32, 16, 24, 48, 64, 256]);
    const svg = readFileSync(
      new URL("../../src-tauri/icons/app-icon.svg", import.meta.url),
      "utf8",
    );
    expect(svg).toContain("<svg");
  });
});
