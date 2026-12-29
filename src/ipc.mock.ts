import { parseTriggerMode, parseTriggerSchedule } from "./trigger-options";
import type { EventCallback, UnlistenFn } from "@tauri-apps/api/event";
import {loopProblem} from "./flow-steps";
import {parseVisualPlan,storedVisualPlan,validateVisualAttachments} from "./visual-conditions";
import type {Detection,Detector} from "./detectors";
import type {VisualKey,VisualRect,VisualReference,VisualRule} from "./visual-conditions";
import {
  createEmptyMacro,
  CURRENT_MACRO_SCHEMA_VERSION,
  SUPPORTED_GAMEPAD_BUTTONS,
} from "./macro-utils";
import {
  parseJsonWithMetadata,
  validateSchemaV2ImportForMock,
} from "./schema-v2-import-validation";
import { playbackAvailability, recordingAvailability } from "./capability-policy";
import { reportedEvents } from "./app/walk";
import { hypotheticalOutcomes, simulateMacroPreview, type HypotheticalOutcome } from "./macro-preview";
import { runConflict, runSettingsError } from "./run-settings";
import { parseShortcut, shortcutIdentity } from "./shortcut";
import { createSchemaV2DisplayTopology, schemaV2FiniteNumber, schemaV2JsonSafeU64, schemaV2U32 } from "./types";
import { macroBundleDigest, parseMacroBundleForMock, remapBundleEntry, validateBundleMetadata, type MacroBundle, type MacroBundleEntry, type MacroBundleImportResult, type MacroBundlePreview, type MacroBundleSelection } from "./macro-bundle";
import type {
  CapabilityRequestKind,
  EmergencyStopHotkeyStatus,
  EmergencyStopStatus,
  FinalCandidateGateState,
  FinalCandidateRecordingStatus,
  GamepadInfo,
  GamepadStatus,
  HotkeyRegistrationStatus,
  InactiveSchemaV2MacroSummary,
  InactiveSchemaV1MacroSummary,
  InspectedSchemaV2MacroProfile,
  InputStep,
  MacroImportInspection,
  MacroProfile,
  MacroVersion,
  PlaybackStatus,
  PlatformCapabilitySnapshot,
  PlatformSafetyStopStatus,
  RecordingEvent,
  RecordingEdit,
  RecordingStatus,
  RemovedMacro,
  RestoredMacro,
  RunEnded,
  RunEvent,
  RunOutcome,
  RunProgress,
  SchemaV2RestoreResult,
  SchemaV2UpgradeStatus,
  ScreenPickMode,
  ScreenSelection,
  TargetWindow,
  ScheduleStatus,
  TargetSelectionFailureKind,
  TargetSelectionOutcome,
  TriggerFired,
  TriggerHealthStatus,
  TriggerSpec,
} from "./types";

type CommandArgs = Record<string, unknown> | undefined;

const emergencyStopHotkey = "Ctrl+Alt+Esc";
let mockInactiveSchemaV1: (InactiveSchemaV1MacroSummary & { raw: string })[] = [];
if (new URLSearchParams(window.location.search).has("mockPersistMacros")) {
  mockInactiveSchemaV1 = JSON.parse(sessionStorage.getItem("mockInactiveSchemaV1") ?? "[]");
}
if (new URLSearchParams(window.location.search).has("mockForeignSchemaV1")) {
  mockInactiveSchemaV1.push({ storageKey: "mock-v1:legacy-windows", schemaVersion: 1, platform: "windows", id: "legacy-windows", name: "Legacy Windows macro", reason: "Windows-native schema v1 is read-only on this host", raw: JSON.stringify({ id: "legacy-windows", name: "Legacy Windows macro", target: { kind: "window", hwnd: 42, process_id: 99, exe_name: "editor.exe", title: "Editor" }, trigger: { kind: "manual" }, playback: { repeatCount: 1, durationMs: null, initialDelayMs: 0, repeatDelayMs: 0, timingMode: "recorded", fixedStepDelayMs: 40 }, steps: [{ type: "wait", id: "wait", enabled: true, delay_ms: 0, duration_ms: 123 }], notes: "Legacy", createdAt: "2026-01-01T00:00:00Z", updatedAt: "2026-01-01T00:00:00Z" }) });
}

function inspectMockV1(raw: string): MacroProfile {
  const profile = JSON.parse(raw);
  const target = profile.target;
  const steps = profile.steps.map((step: Record<string, unknown>) => {
    const { delay_ms, scan_code, duration_ms, ...canonical } = step;
    return { ...canonical, delayMs: step.delayMs ?? delay_ms, ...(step.type === "wait" ? { durationMs: step.durationMs ?? duration_ms } : {}), ...(["keyDown", "keyUp"].includes(String(step.type)) ? { scanCode: step.scanCode ?? scan_code, extended: step.extended ?? false } : {}) };
  });
  return { ...profile, schemaVersion: 1, target: target.kind === "window" ? { kind: "window", hwnd: target.hwnd, processId: target.processId ?? target.process_id, exeName: target.exeName ?? target.exe_name, exePath: target.exePath ?? target.exe_path ?? "", processStartedAt: target.processStartedAt ?? target.process_started_at ?? "", title: target.title } : target, steps };
}
const mockGamepadDeviceId = "GamepadId(0)";
const defaultEmergencyStopHotkeyStatus = {
  hotkey: emergencyStopHotkey,
  generation: 0,
  registered: true,
  error: null,
};

let mockMacros: MacroProfile[] = [
  {
    ...createEmptyMacro("Demo text click"),
    steps: [
      {
        type: "mouseMove",
        id: crypto.randomUUID(),
        enabled: true,
        delayMs: 120,
        x: 840,
        y: 420,
      },
      {
        type: "mouseDown",
        id: crypto.randomUUID(),
        enabled: true,
        delayMs: 30,
        button: "left",
        x: 840,
        y: 420,
      },
      {
        type: "mouseUp",
        id: crypto.randomUUID(),
        enabled: true,
        delayMs: 45,
        button: "left",
        x: 840,
        y: 420,
      },
      {
        type: "keyDown",
        id: crypto.randomUUID(),
        enabled: true,
        delayMs: 160,
        vk: 65,
        scanCode: 30,
        extended: false,
        label: "A",
      },
      {
        type: "keyUp",
        id: crypto.randomUUID(),
        enabled: true,
        delayMs: 22,
        vk: 65,
        scanCode: 30,
        extended: false,
        label: "A",
      },
    ],
  },
];
if (mockPersistMacrosEnabled()) {
  const persistedMacros = window.sessionStorage.getItem("mockMacros");
  if (persistedMacros) mockMacros = JSON.parse(persistedMacros) as MacroProfile[];
}
if (new URLSearchParams(window.location.search).has("mockInvalidStoredGamepad")) {
  mockMacros[0].trigger = {
    kind: "gamepadButton",
    device: null,
    button: "LaunchMissiles",
  };
}
if (new URLSearchParams(window.location.search).has("mockLegacyNamedGamepad")) {
  mockMacros[0].trigger = {
    kind: "gamepadButton",
    device: "Xbox Wireless Controller",
    button: "South",
  };
}
if (new URLSearchParams(window.location.search).has("mockHotkeyRegistrationFailure")) {
  mockMacros[0].trigger = { kind: "hotkey", combo: "Ctrl+Alt+P" };
}
if (new URLSearchParams(window.location.search).has("mockHotkeyLimit")) {
  for (let index = 0; index < 256; index += 1) {
    mockMacros.push({
      ...createEmptyMacro(`Bound hotkey ${index + 1}`),
      trigger: { kind: "hotkey", combo: "Ctrl+Shift+A" },
    });
  }
}
const mockSchemaV2UpgradeEnabled = new URLSearchParams(window.location.search).has(
  "mockSchemaV2Upgrade",
);
let mockPreV2Macros = mockSchemaV2UpgradeEnabled ? structuredClone(mockMacros) : null;
if (mockSchemaV2UpgradeEnabled) {
  mockMacros.unshift(createEmptyMacro("Post-upgrade local macro"));
}
const mockForeignSchemaV2Raw = JSON.stringify({
  schemaVersion: 2,
  platform: "macos",
  id: "mock-foreign-macos-v2",
  name: "MacBook editing macro",
  target: {
    kind: "window",
    platform: "macos",
    windowId: 42,
    processId: 1234,
    bundleId: "com.example.Editor",
    executablePath: "/Applications/Editor.app/Contents/MacOS/Editor",
    processStartedAt: "2026-08-19T00:00:00Z",
    userSessionId: "501",
    title: "Draft",
  },
  trigger: { kind: "manual" },
  playback: {
    repeatCount: 1,
    durationMs: null,
    initialDelayMs: 0,
    repeatDelayMs: 0,
    timingMode: "recorded",
    fixedStepDelayMs: 40,
  },
  steps: [
    {
      type: "keyDown",
      id: "key-down",
      enabled: true,
      delayMs: 0,
      key: { platform: "macos", keyCode: 0, label: "A" },
    },
    {
      type: "keyUp",
      id: "key-up",
      enabled: true,
      delayMs: 10,
      key: { platform: "macos", keyCode: 0, label: "A" },
    },
  ],
  notes: "Read-only on Windows",
  createdAt: "2026-08-19T00:00:00Z",
  updatedAt: "2026-08-19T00:00:00Z",
});
type MockInactiveSchemaV2 = InactiveSchemaV2MacroSummary & { raw: string };
const mockQuery = new URLSearchParams(window.location.search);
const mockSecondForeignSchemaV2Raw = JSON.stringify({
  ...(JSON.parse(mockForeignSchemaV2Raw) as Record<string, unknown>),
  id: "mock-second-macos-v2",
  name: "MacBook review macro",
  target: {
    ...(JSON.parse(mockForeignSchemaV2Raw).target as Record<string, unknown>),
    windowId: 84,
    title: "Review",
  },
});
let mockInactiveSchemaV2: MockInactiveSchemaV2[] = mockQuery.has("mockForeignSchemaV2")
  ? [
      {
        storageKey: "mock:mock-foreign-macos-v2",
        schemaVersion: 2,
        platform: "macos",
        id: "mock-foreign-macos-v2",
        name: "MacBook editing macro",
        reason: new URLSearchParams(window.location.search).get("mockPlatform") === "macos"
          ? "Schema v2 native actions are not enabled yet; inspection and export remain available."
          : "Created for macos; inactive on this windows host",
        raw: mockForeignSchemaV2Raw,
      },
      ...(mockQuery.has("mockMultipleForeignSchemaV2")
        ? [{
            storageKey: "mock:mock-second-macos-v2",
            schemaVersion: 2 as const,
            platform: "macos" as const,
            id: "mock-second-macos-v2",
            name: "MacBook review macro",
            reason: "Schema v2 native actions are not enabled yet; inspection and export remain available.",
            raw: mockSecondForeignSchemaV2Raw,
          }]
        : []),
    ]
  : [];
let mockRecording = false;
let mockRecordingMacroId: string | null = null;
let mockRecordingProfile: MacroProfile | null = null;
let mockRecordingSessionId: string | null = null;
let mockRecordingPreview: InputStep[] = [];
let mockRecordingEdit: RecordingEdit | null = null;
/** Set once a stop ended the recording but kept what it holds. */
let mockRecordingInterrupted: string | null = null;
/** Deleted macros and thrown-away recordings, newest first. */
let mockRemoved: Array<{ summary: RemovedMacro; profile: MacroProfile | null; raw: string | null; plan: unknown }> = [];
const mockVersions = new Map<string, Array<{ summary: MacroVersion; steps: InputStep[]; plan: unknown }>>();
let mockProgress: RunProgress = {
  macroId: null, runId: 0, startsInMs: null, completedRuns: 0, events: [], stepCounts: {},
};
/** What a recording leaves in a Mac macro. Without the option, the steps stay the same. */
function mockMacRecorded(profile: InspectedSchemaV2MacroProfile): InspectedSchemaV2MacroProfile {
  const kind = new URLSearchParams(window.location.search).get("mockMacRecording");
  if (!kind) return profile;
  return { ...profile, steps: kind === "empty" ? [] : [{ type: "wait", id: crypto.randomUUID(), enabled: true, delayMs: schemaV2JsonSafeU64(0), durationMs: schemaV2JsonSafeU64(777) }] };
}
let mockFinalCandidateRecording: FinalCandidateRecordingStatus = {
  active: false,
  draftRetained: false,
  sessionId: null,
  macroProfile: null,
  steps: [],
};
let mockGamepadRevision = 1;
if (mockPersistRecordingAcrossReloadEnabled()) {
  const persisted = window.sessionStorage.getItem("mockRecordingProfile");
  if (persisted) {
    mockRecordingProfile = JSON.parse(persisted) as MacroProfile;
    mockRecordingMacroId = mockRecordingProfile.id;
    mockRecordingSessionId =
      window.sessionStorage.getItem("mockRecordingSessionId") ?? crypto.randomUUID();
    mockRecordingPreview = JSON.parse(
      window.sessionStorage.getItem("mockRecordingPreview") ?? "[]",
    ) as InputStep[];
    mockRecordingEdit = JSON.parse(
      window.sessionStorage.getItem("mockRecordingEdit") ?? '{"kind":"replaceAll"}',
    ) as RecordingEdit;
    mockRecording = true;
    mockMacros[0] = { ...mockMacros[0], id: mockRecordingProfile.id };
  }
}
let mockEmergencyGeneration = 0;
let mockEmergencyStopPending = false;
let mockEmergencyStopFired = false;
let mockTriggerRevision = 1;
let mockTriggerHealth: TriggerHealthStatus = {
  revision: mockTriggerRevision,
  dispatchEnabled: !mockRecording,
  error: null,
};
let mockScheduleStatus: ScheduleStatus = {
  revision: 0,
  paused: new URLSearchParams(window.location.search).has("mockSchedulesPaused"),
  skips: [],
};
let mockLastTriggerRun = 0;
/** The one trigger run that may still start or is running. */
let mockTriggerRun: { id: number; macroId: string } | null = null;
let mockDelayedTriggerScheduled = false;
let mockPlayback: PlaybackStatus = { state: "idle", macroId: null };
let mockStoreUsesV2 =
  mockSchemaV2UpgradeEnabled ||
  new URLSearchParams(window.location.search).has("mockSchemaV2NoBackup") ||
  mockInactiveSchemaV2.length > 0;
let mockBackupAvailable = mockSchemaV2UpgradeEnabled;
let mockPlatformSafetyStopTriggered = false;
let mockPlaybackTimer: number | null = null;
let mockCapabilityRevision = 0;
let mockCleanupVerified = !new URLSearchParams(window.location.search).has(
  "mockCleanupUnverified",
);
let mockTargetListCalls = 0;
let mockPlatformSessionInactive = false;
const mockCapabilityRequestAttempts = {
  recording: false,
  inputPosting: false,
  targetControl: false,
};
const mockGrantedCapabilities = new Set<CapabilityRequestKind>();
const mockListeners = new Map<string, Set<EventCallback<unknown>>>();

function mockPlatformCapabilities(): PlatformCapabilitySnapshot {
  const query = new URLSearchParams(window.location.search);
  const permission = (name: "Recording" | "InputPosting" | "TargetControl") =>
    query.has(`mock${name}NotGranted`) &&
      !mockGrantedCapabilities.has(
        name === "Recording"
          ? "recording"
          : name === "InputPosting"
            ? "inputPosting"
            : "targetControl",
      )
      ? { state: "notGranted" as const, detail: `${name} permission is not granted.` }
      : { state: "available" as const, detail: null };
  const emergency = mockEmergencyStopHotkeyStatus();
  const snapshot: PlatformCapabilitySnapshot = {
    revision: mockCapabilityRevision,
    platform: query.get("mockPlatform") === "macos" ? "macos" : "windows",
    recording: permission("Recording"),
    inputPosting: permission("InputPosting"),
    targetControl: permission("TargetControl"),
    hotkeys: emergency.registered
      ? { state: "available", detail: null }
      : { state: "error", detail: emergency.error ?? "Emergency stop unavailable." },
    secureInput: query.has("mockSecureInputActive")
      ? { state: "active", detail: "Protected input is active." }
      : { state: "clear", detail: null },
    userSession: query.has("mockUserSessionInactive") || mockPlatformSessionInactive
      ? { state: "inactive", detail: "The user session is inactive." }
      : { state: "active", detail: null },
    inputCleanup: !mockCleanupVerified
      ? {
          state: "unverified",
          detail: "Held-input cleanup is unverified; retry cleanup before native work.",
        }
      : { state: "verified", detail: null },
    requestAttempts: { ...mockCapabilityRequestAttempts },
  };
  if (query.has("mockUnknownCapabilityState")) {
    return {
      ...snapshot,
      recording: { state: "futureAuthorizationState", detail: null },
    } as unknown as PlatformCapabilitySnapshot;
  }
  return snapshot;
}

export async function invoke<T>(command: string, args?: CommandArgs): Promise<T> {
  return mockInvoke<T>(command, args);
}

export async function listen<T>(
  event: string,
  callback: EventCallback<T>,
): Promise<UnlistenFn> {
  const callbacks = mockListeners.get(event) ?? new Set<EventCallback<unknown>>();
  callbacks.add(callback as EventCallback<unknown>);
  mockListeners.set(event, callbacks);
  return () => {
    callbacks.delete(callback as EventCallback<unknown>);
    if (callbacks.size === 0) {
      mockListeners.delete(event);
    }
  };
}

/** The mocked screen is one flat gray, the same as mocked captures. */
function mockColorDetection(detector: Extract<Detector, { kind: "pixel" | "bar" }>): Detection {
  const distance = (color: string) => Math.max(...[1, 3, 5].map((at) => Math.abs(parseInt(color.slice(at, at + 2), 16) - 100)));
  const matched = (place: VisualRect, reading: string): Detection => ({ result: "matched", place, similarityPercent: null, reading });
  if (detector.kind === "pixel") {
    const { x, y } = "rect" in detector.scope ? detector.scope.rect : { x: 0, y: 0 };
    return distance(detector.color) <= detector.tolerance ? matched({ x, y, width: 1, height: 1 }, "#646464") : { result: "notMatched", reading: "#646464" };
  }
  const filled = distance(detector.color); const empty = detector.emptyColor === undefined ? Infinity : distance(detector.emptyColor);
  const percent = Math.min(filled, empty) > detector.tolerance ? null : empty < filled ? 0 : 100;
  if (percent === null) return { result: "unreadable", reason: "the bar could not be measured because its fill color was not found where the bar starts, which shows #646464" };
  const meets = detector.comparison === "atLeast" ? percent >= detector.percent : percent <= detector.percent;
  return meets ? matched(detector.scope.rect, `${percent}%`) : { result: "notMatched", reading: `${percent}%` };
}
/** The mocked screen shows one line of text. */
function mockTextDetection(detector: Extract<Detector, { kind: "text" | "number" }>): Detection {
  const shown = "Bag full 73 / 100"; const place = { x: 4, y: 8, width: 60, height: 12 };
  if (detector.kind === "text") {
    const plain = (text: string) => text.toLowerCase().replace(/\s/g, "");
    return plain(shown).includes(plain(detector.text)) ? { result: "matched", place, similarityPercent: null, reading: shown } : { result: "notMatched", reading: shown };
  }
  const numbers = [73, 100]; const { position, comparison, value: limit } = detector;
  if (position === undefined) return { result: "unreadable", reason: "the area shows 2 numbers; choose which one to use or select a smaller area" };
  const number = numbers[position - 1];
  if (number === undefined) return { result: "unreadable", reason: "the area does not show enough numbers (2 found)" };
  const holds = { above: number > limit, atLeast: number >= limit, equal: number === limit, atMost: number <= limit, below: number < limit }[comparison];
  return holds ? { result: "matched", place, similarityPercent: null, reading: String(number) } : { result: "notMatched", reading: String(number) };
}
async function mockInvoke<T>(command: string, args?: CommandArgs): Promise<T> {
  // Opt-in browser-test evidence only; this module is never used in production.
  if (mockQuery.has("mockCommandAudit")) {
    const previous = JSON.parse(sessionStorage.getItem("mockCommandAudit") ?? "[]") as string[];
    sessionStorage.setItem("mockCommandAudit", JSON.stringify([...previous.slice(-999), command]));
  }
  if (
    mockEmergencyStopUnavailableEnabled() &&
    (command === "start_recording" || command === "play_macro")
  ) {
    throw new Error(
      `native input is disabled because emergency stop ${emergencyStopHotkey} is unavailable: already in use`,
    );
  }

  const emergencyStopDuringStartRecording =
    command === "start_recording" && mockEmergencyStopDuringStartRecordingEnabled();
  const emergencyStopDuringRecordingFinalization =
    !mockEmergencyStopFired && command === "finish_recording" &&
    (mockEmergencyStopDuringStopRecordingErrorFirstEnabled() ||
      mockEmergencyStopDuringPlaybackSaveEnabled());
  const emergencyStopDuringPlaybackSave =
    !mockEmergencyStopFired && command === "save_macro" && mockEmergencyStopDuringPlaybackSaveEnabled();

  if (
    emergencyStopDuringStartRecording ||
    emergencyStopDuringRecordingFinalization ||
    emergencyStopDuringPlaybackSave
  ) {
    mockEmergencyStopFired = true;
    window.setTimeout(() => {
      emitMockEmergencyStop(emergencyStopDuringStartRecording || mockRecording, mockPlayback);
    }, mockEmergencyStopDuringStopRecordingErrorFirstEnabled() ? 160 : 40);
  }

  const profileDelay = ["save_macro", "bind_trigger", "unbind_trigger"].includes(command)
    ? Number(new URLSearchParams(window.location.search).get("mockProfileMutationDelayMs") ?? 0)
    : 0;
  const commandDelay = Number.isFinite(profileDelay) && profileDelay > 0
    ? Math.min(profileDelay, 2_000) : 120;
  await new Promise((resolve) => window.setTimeout(resolve, commandDelay));

  switch (command) {
    case "export_macro_bundle": {
      const selections = args?.selections as MacroBundleSelection[];
      if (!Array.isArray(selections) || !selections.length) throw new Error("Select macros to export.");
      const entries = selections.map((selection, index) => {
        if ((!selection.macroId) === (!selection.storageKey)) throw new Error("Choose exactly one bundle source identity.");
        const active = selection.macroId ? mockMacros.find((macro) => macro.id === selection.macroId) : null;
        const inactive = selection.storageKey ? [...mockInactiveSchemaV2, ...mockInactiveSchemaV1].find((macro) => macro.storageKey === selection.storageKey) : null;
        if (!active && !inactive) throw new Error("Bundle export selection is stale; reload the library.");
        const macro = active ? structuredClone(active) : inactive!.schemaVersion === 1 ? inspectMockV1(inactive!.raw) : JSON.parse(inactive!.raw) as InspectedSchemaV2MacroProfile;
        const platform = macro.schemaVersion === 1 ? "windows" : (macro as InspectedSchemaV2MacroProfile).platform;
        const key = { platform, macroId: macro.id } as VisualKey;
        const raw = localStorage.getItem(`amc-visual:${platform}:${macro.id}`);
        const plan = storedVisualPlan(raw ? parseVisualPlan(JSON.parse(raw)) : { schemaVersion: 2, key, rules: [] });
        return { entryId: `entry-${index + 1}`, macro, visualConditions: plan, ...(selection.metadata ? { metadata: validateBundleMetadata(selection.metadata) } : {}) };
      });
      const bundle = { format: "auto-macro-clicker-bundle", bundleVersion: 1, entries };
      const raw = JSON.stringify(bundle, null, 2); await parseMacroBundleForMock(raw);
      return raw as T;
    }
    case "preview_macro_bundle": {
      const raw = args?.raw as string;
      const bundle = await parseMacroBundleForMock(raw);
      return { digest: await macroBundleDigest(raw), entries: bundle.entries.map((entry) => ({
        entryId: entry.entryId, name: entry.macro.name, macroId: entry.macro.id,
        schemaVersion: entry.macro.schemaVersion, platform: entry.visualConditions.key.platform,
        stepCount: entry.macro.steps.length, conditionCount: entry.visualConditions.rules.length,
        conflicts: [
          ...([...mockMacros, ...mockInactiveSchemaV2, ...mockInactiveSchemaV1].some((macro) => macro.id === entry.macro.id) ? ["A stored macro already uses this ID"] : []),
          ...([...mockMacros, ...mockInactiveSchemaV2, ...mockInactiveSchemaV1].some((macro) => macro.name === entry.macro.name) ? ["A stored macro already uses this name"] : []),
        ], inactive: entry.macro.schemaVersion === 2 || mockPlatformCapabilities().platform !== "windows",
        ...(entry.metadata ? { metadata: entry.metadata } : {}),
      })), warnings: ["Import creates new Manual copies and does not restore target authority. Window targets require reselection."] } satisfies MacroBundlePreview as T;
    }
    case "import_macro_bundle": {
      assertCurrentEmergencyGeneration(args);
      if (mockRecording || mockFinalCandidateRecording.active || mockPlayback.state !== "idle") throw new Error("Stop recording and playback before importing a bundle.");
      const raw = args?.raw as string; const bundle = await parseMacroBundleForMock(raw);
      if (args?.expectedDigest !== await macroBundleDigest(raw)) throw new Error("Bundle preview is stale; preview again before import.");
      const selected = args?.selectedEntryIds as string[];
      if (!Array.isArray(selected) || !selected.length || new Set(selected).size !== selected.length || selected.some((id) => !bundle.entries.some((entry) => entry.entryId === id))) throw new Error("Invalid bundle import selection.");
      assertCurrentEmergencyGeneration(args);
      if (mockRecording || mockFinalCandidateRecording.active || mockPlayback.state !== "idle") throw new Error("Stop recording and playback before importing a bundle.");
      const copies = bundle.entries.filter((entry) => selected.includes(entry.entryId)).map(remapBundleEntry);
      if (copies.some((entry) => entry.macro.schemaVersion === 2) && mockStoreUsesV2 && !mockBackupAvailable) throw new Error("The schema v2 recovery backup is unavailable; the active store is unchanged.");
      if (mockQuery.has("mockBundleImportFailure")) throw new Error("Bundle transaction failed; no macros or guards were imported.");
      // Write guards before publishing any copy. Roll back all local writes on failure.
      const keys: string[] = [];
      try {
        for (const copy of copies) {
          const key = `amc-visual:${copy.visualConditions.key.platform}:${copy.macro.id}`;
          if (localStorage.getItem(key) !== null) throw new Error("Bundle generated identity collision.");
          localStorage.setItem(key, JSON.stringify(storedVisualPlan(copy.visualConditions))); keys.push(key);
        }
        if (copies.some((copy) => copy.macro.schemaVersion === 2) && !mockStoreUsesV2) {
          mockPreV2Macros = structuredClone(mockMacros); mockBackupAvailable = true;
        }
        const next = copies.filter((copy) => copy.macro.schemaVersion === 1 && mockPlatformCapabilities().platform === "windows").map((copy) => copy.macro as MacroProfile);
        if (mockPersistMacrosEnabled()) sessionStorage.setItem("mockMacros", JSON.stringify([...next, ...mockMacros]));
        mockMacros = [...next, ...mockMacros];
      } catch (failure) {
        for (const key of keys) localStorage.removeItem(key);
        throw failure;
      }
      const imported = copies.map((copy) => {
        const inactive = copy.macro.schemaVersion === 2 || mockPlatformCapabilities().platform !== "windows";
        const storageKey = inactive ? `mock-v${copy.macro.schemaVersion}:${copy.macro.id}` : undefined;
        if (copy.macro.schemaVersion === 1 && inactive) {
          mockInactiveSchemaV1.push({ storageKey: storageKey!, schemaVersion: 1, platform: "windows", id: copy.macro.id, name: copy.macro.name, reason: "Windows-native schema v1 is read-only on this host", raw: JSON.stringify(copy.macro) });
        } else if (inactive) {
          const profile = copy.macro as InspectedSchemaV2MacroProfile;
          mockInactiveSchemaV2.push({ storageKey: storageKey!, schemaVersion: 2, platform: profile.platform, id: profile.id, name: profile.name, reason: "Bundle import is inactive; reselect the target before any native use.", raw: JSON.stringify(profile) });
          mockStoreUsesV2 = true;
        }
        return { entryId: copy.entryId, macroId: copy.macro.id, name: copy.macro.name, inactive, ...(storageKey ? { storageKey } : {}), ...(copy.metadata ? { metadata: copy.metadata } : {}) };
      });
      if (mockPersistMacrosEnabled()) sessionStorage.setItem("mockInactiveSchemaV1", JSON.stringify(mockInactiveSchemaV1));
      return { imported, message: `Imported ${imported.length} new Manual ${imported.length === 1 ? "copy" : "copies"} with saved visual guards. Window targets require reselection.` } satisfies MacroBundleImportResult as T;
    }
    case "get_visual_conditions": {
      const key=args?.key as VisualKey;
      const raw=localStorage.getItem(`amc-visual:${key.platform}:${key.macroId}`);
      return storedVisualPlan(raw?parseVisualPlan(JSON.parse(raw)):{schemaVersion:2,key,rules:[]}) as T;
    }
    case "save_visual_conditions": {
      if(mockPlayback.state!=="idle" || mockRecordingMacroId || mockFinalCandidateRecording.active) throw new Error("Stop recording and playback first");
      const plan=parseVisualPlan(args?.plan);
      const storageKey=`amc-visual:${plan.key.platform}:${plan.key.macroId}`;
      const previous=localStorage.getItem(storageKey);if(previous)parseVisualPlan(JSON.parse(previous));
      localStorage.setItem(storageKey,JSON.stringify(storedVisualPlan(plan))); return undefined as T;
    }
    case "visual_capture_permission":
      return !mockQuery.has("mockScreenCaptureDenied") as T;
    case "capture_visual_reference": {
      assertCurrentEmergencyGeneration(args);
      if(mockQuery.has("mockScreenCaptureDenied")) throw new Error("Screen Recording permission is required");
      const rect=args?.rect as {width:number;height:number};
      if(!Number.isInteger(rect.width)||!Number.isInteger(rect.height)||rect.width<1||rect.height<1||rect.width*rect.height>262144)throw new Error("Reference area exceeds limits");
      return mockPicture(rect.width, rect.height) as T;
    }
    case "test_visual_condition": {
      assertCurrentEmergencyGeneration(args);
      const {detector}=parseVisualPlan({schemaVersion:2,key:{platform:"windows",macroId:"preview"},rules:[args?.rule as VisualRule]}).rules[0];
      if(detector.kind==="variable") throw new Error("Variables have values only while a macro runs");
      if(detector.kind==="chance") return (detector.percent>=50?{result:"matched",place:null,similarityPercent:null,reading:null}:{result:"notMatched",reading:null}) satisfies Detection as T;
      if(mockQuery.has("mockScreenCaptureDenied")) throw new Error("Screen Recording permission is required; no condition outcome was taken");
      if(mockQuery.has("mockScreenCaptureFailure")) throw new Error("Screen capture failed; no condition outcome was taken");
      if(detector.kind==="pixel"||detector.kind==="bar") return mockColorDetection(detector) as T;
      if(detector.kind==="text"||detector.kind==="number") return mockTextDetection(detector) as T;
      const similarityPercent=mockQuery.has("mockVisualMismatch")?80:100;
      const {width,height}=detector.reference;
      return (similarityPercent>=detector.thresholdPercent?{result:"matched",place:{x:0,y:0,width,height},similarityPercent,reading:null}:{result:"notMatched",reading:null}) satisfies Detection as T;
    }
    case "pick_from_screen": {
      assertCurrentEmergencyGeneration(args);
      if (mockQuery.get("mockPlatform") === "macos") throw new Error("picking from the screen is available only on Windows");
      if (mockPlayback.state !== "idle" || mockRecordingMacroId || mockFinalCandidateRecording.active) throw new Error("Stop recording and playback first");
      if (mockQuery.has("mockScreenPickFailure")) throw new Error("cannot copy the desktop");
      if (mockQuery.has("mockScreenPickCancelled")) return null as T;
      if (mockQuery.has("mockScreenPickDelay")) await new Promise((resolve) => setTimeout(resolve, 500));
      const selections: Record<ScreenPickMode, ScreenSelection> = {
        point: { kind: "point", x: -1200, y: 340 },
        area: { kind: "area", rect: { x: -1200, y: 340, width: 80, height: 40 } },
        picture: { kind: "picture", rect: { x: -1200, y: 340, width: 80, height: 40 }, reference: mockPicture(80, 40) },
        color: { kind: "color", x: -1200, y: 340, red: 12, green: 200, blue: 90 },
      };
      const selection = selections[args?.mode as ScreenPickMode];
      if (!selection) throw new Error("unknown screen picker mode");
      return selection as T;
    }
    case "final_candidate_gate_state":
      return {
        enabled: mockQuery.has("mockFinalCandidate") || mockQuery.has("mockLocalDevelopment"),
        gate: mockQuery.has("mockLocalDevelopment")
          ? "macos-local-development"
          : mockQuery.has("mockFinalCandidate") ? "macos-final-candidate" : "disabled",
        nativeRecording: mockQuery.has("mockFinalCandidate") || mockQuery.has("mockLocalDevelopment"),
        selectedWindowPlayback: mockQuery.has("mockFinalCandidate") || mockQuery.has("mockLocalDevelopment"),
        globalPlayback: false,
        storageActivation: false,
      } satisfies FinalCandidateGateState as T;
    case "final_candidate_play_macos_profile": {
      if (!mockQuery.has("mockFinalCandidate") && !mockQuery.has("mockLocalDevelopment")) {
        throw new Error("Final Phase candidate native actions are disabled in this build");
      }
      const profile = args?.macroProfile as InspectedSchemaV2MacroProfile;
      if (profile.target.kind !== "window") throw new Error("Global playback is unavailable");
      mockPlayback = { state: "running", macroId: profile.id };
      emitMock("playback:state", mockPlayback);
      return mockPlayback as T;
    }
    case "final_candidate_start_macos_recording": {
      if (!mockQuery.has("mockFinalCandidate") && !mockQuery.has("mockLocalDevelopment")) {
        throw new Error("Final Phase candidate native actions are disabled in this build");
      }
      const profile = structuredClone(
        args?.macroProfile as InspectedSchemaV2MacroProfile,
      );
      mockFinalCandidateRecording = {
        active: true,
        draftRetained: false,
        sessionId: crypto.randomUUID(),
        macroProfile: profile,
        steps: profile.steps,
      };
      emitMock("final-candidate:recording-state", mockFinalCandidateRecording);
      if (mockQuery.get("mockMacRecording") === "interrupted") {
        window.setTimeout(() => {
          mockFinalCandidateRecording = { ...mockFinalCandidateRecording, active: false, draftRetained: true, macroProfile: mockMacRecorded(profile) };
          emitMock("final-candidate:recording-state", mockFinalCandidateRecording);
        }, 100);
      }
      return mockFinalCandidateRecording as T;
    }
    case "final_candidate_finish_macos_recording":
      mockFinalCandidateRecording = {
        ...mockFinalCandidateRecording,
        draftRetained: false,
        macroProfile: mockFinalCandidateRecording.macroProfile && !mockFinalCandidateRecording.draftRetained
          ? mockMacRecorded(mockFinalCandidateRecording.macroProfile) : mockFinalCandidateRecording.macroProfile,
        active: false,
        sessionId: null,
      };
      emitMock("final-candidate:recording-state", mockFinalCandidateRecording);
      return mockFinalCandidateRecording as T;
    case "final_candidate_discard_macos_recording":
      mockFinalCandidateRecording = {
        active: false,
        draftRetained: false,
        sessionId: null,
        macroProfile: null,
        steps: [],
      };
      emitMock("final-candidate:recording-state", mockFinalCandidateRecording);
      return mockFinalCandidateRecording as T;
    case "final_candidate_macos_recording_status":
      if (!mockQuery.has("mockFinalCandidate") && !mockQuery.has("mockLocalDevelopment")) {
        throw new Error("Final Phase candidate native actions are disabled in this build");
      }
      return mockFinalCandidateRecording as T;
    case "final_candidate_macos_pointer_position":
      if (!mockQuery.has("mockFinalCandidate") && !mockQuery.has("mockLocalDevelopment")) {
        throw new Error("Final Phase candidate native actions are disabled in this build");
      }
      return {
        space: "macosQuartzGlobalPoints", x: 512.25, y: 340,
        topology: await createSchemaV2DisplayTopology([{
          displayId: schemaV2U32(1), main: true, pixelsWide: schemaV2U32(3024), pixelsHigh: schemaV2U32(1964),
          bounds: { x: schemaV2FiniteNumber(0), y: schemaV2FiniteNumber(0), width: schemaV2FiniteNumber(1512), height: schemaV2FiniteNumber(982) },
          pointsToPixelsX: schemaV2FiniteNumber(2), pointsToPixelsY: schemaV2FiniteNumber(2),
        }]),
      } as T;
    case "list_macros":
      scheduleDelayedPreStopTrigger();
      schedulePostSignalTriggerDuringEmergencyStop();
      if (mockQuery.has("mockWakeWhileIdle") && !mockPlatformSafetyStopTriggered) {
        mockPlatformSafetyStopTriggered = true;
        window.setTimeout(() => emitMockPlatformSafetyStop(mockQuery.get("mockWakeWhileIdle") === "password"
          ? "Secure Event Input is active; protected input must not be observed" : "the system or session display woke and native work requires a fresh explicit start"), 300);
      }
      return structuredClone(mockMacros) as T;
    case "export_stored_macros": {
      const supported = JSON.stringify(mockMacros, null, 2);
      const supportedBody = supported.slice(1, -1).trim();
      const rawEntries = [...mockInactiveSchemaV2, ...mockInactiveSchemaV1].map((entry) => entry.raw);
      if (new URLSearchParams(window.location.search).has("mockUnsupportedStoredMacro")) {
        rawEntries.push(
          '{"schemaVersion":99,"id":"future-raw","huge":18446744073709551616}',
        );
      }
      const entries = [supportedBody, ...rawEntries].filter(Boolean);
      return `[\n${entries.join(",\n")}\n]` as T;
    }
    case "list_inactive_schema_v2":
      return mockInactiveSchemaV2.map(({ raw: _raw, ...summary }) =>
        structuredClone(summary)
      ) as T;
    case "list_inactive_schema_v1":
      return mockInactiveSchemaV1.map(({ raw: _raw, ...summary }) => structuredClone(summary)) as T;
    case "export_inactive_schema_v1": {
      const source = mockInactiveSchemaV1.find((entry) => entry.storageKey === args?.storageKey);
      if (!source) throw new Error("Inactive schema v1 source changed; reload the library.");
      return source.raw as T;
    }
    case "inspect_inactive_schema_v1": {
      const source = mockInactiveSchemaV1.find((entry) => entry.storageKey === args?.storageKey);
      if (!source) throw new Error("Inactive schema v1 source changed; reload the library.");
      return inspectMockV1(source.raw) as T;
    }
    case "export_inactive_schema_v2": {
      const storageKey = args?.storageKey as string;
      const entry = mockInactiveSchemaV2.find((item) => item.storageKey === storageKey);
      if (!entry) throw new Error("inactive macro selection is stale; reload the library");
      return entry.raw as T;
    }
    case "inspect_inactive_schema_v2": {
      const storageKey = args?.storageKey as string;
      const entry = mockInactiveSchemaV2.find((item) => item.storageKey === storageKey);
      if (!entry) throw new Error("inactive macro selection is stale; reload the library");
      await validateSchemaV2ImportForMock(entry.raw);
      return JSON.parse(entry.raw) as InspectedSchemaV2MacroProfile as T;
    }
    case "split_macro_import": {
      const { value } = parseJsonWithMetadata(args?.raw as string);
      if (!Array.isArray(value)) throw new Error("import must contain a list of macro profiles");
      return value.map((entry, index) => ({
        name: isMockRecord(entry) && typeof entry.name === "string" && entry.name.trim()
          ? entry.name
          : `Entry ${index + 1}`,
        raw: JSON.stringify(entry),
        unreadable: !isMockRecord(entry) || (entry.schemaVersion !== 2 && !isCompleteMockV1Profile(entry)),
      })) as T;
    }
    case "inspect_macro_import": {
      const raw = args?.raw as string;
      let value: unknown;
      let schemaVersionLexeme: string | undefined;
      try {
        const parsed = parseJsonWithMetadata(raw);
        value = parsed.value;
        schemaVersionLexeme = parsed.numberLexemes.find(
          (number) => number.path.length === 1 && number.path[0] === "schemaVersion",
        )?.raw;
      } catch (error) {
        if (!(error instanceof SyntaxError)) throw error;
        throw new Error("import is not valid JSON");
      }
      if (!isMockRecord(value)) throw new Error("import must contain one macro profile object");
      const schemaVersion = value.schemaVersion == null ? 1 : value.schemaVersion;
      if (
        (schemaVersionLexeme !== undefined && !/^(?:0|[1-9]\d*)$/.test(schemaVersionLexeme)) ||
        !Number.isInteger(schemaVersion) ||
        (schemaVersion as number) < 0 ||
        (schemaVersion as number) > 4_294_967_295
      ) {
        throw new Error("import schemaVersion must be an unsigned 32-bit integer");
      }
      return {
        schemaVersion: schemaVersion as number,
      } satisfies MacroImportInspection as T;
    }
    case "import_schema_v2": {
      if (mockRecording) throw new Error("stop or discard the active recording before importing a macro");
      if (mockPlayback.state !== "idle") {
        throw new Error("stop playback before importing a macro");
      }
      const raw = args?.raw as string;
      const summary = await validateSchemaV2ImportForMock(raw);
      if (
        mockMacros.some((macro) => macro.id === summary.id) ||
        mockInactiveSchemaV2.some((macro) => macro.id === summary.id)
      ) {
        throw new Error(`a stored macro already uses id '${summary.id}'`);
      }
      if (mockStoreUsesV2 && !mockBackupAvailable) {
        throw new Error(
          "the active store already contains schema v2 data but no protected pre-v2 backup; export the current store because a recovery backup cannot be reconstructed after the upgrade boundary",
        );
      }
      if (!mockStoreUsesV2) {
        mockPreV2Macros = structuredClone(mockMacros);
        mockBackupAvailable = true;
      }
      mockInactiveSchemaV2.push({
        ...summary,
        schemaVersion: 2,
        storageKey: `mock:${summary.id}`,
        reason: summary.platform === mockPlatformCapabilities().platform
          ? "Schema v2 playback and editing are not enabled yet"
          : `Created for ${summary.platform}; inactive on this ${mockPlatformCapabilities().platform} host`,
        raw,
      });
      mockStoreUsesV2 = true;
      return summary as T;
    }
    case "save_macos_macro":
    case "delete_macos_macro": {
      if (mockFinalCandidateRecording.active || mockFinalCandidateRecording.draftRetained || mockPlayback.state !== "idle") {
        throw new Error("stop recording and playback before changing macros");
      }
      const index = mockInactiveSchemaV2.findIndex((item) => item.storageKey === args?.storageKey);
      if (index < 0) throw new Error("inactive macro selection is stale; reload the library");
      const stored = mockInactiveSchemaV2[index];
      if (stored.platform !== "macos" || mockPlatformCapabilities().platform !== "macos") {
        throw new Error("only Mac macros on a Mac can be changed here");
      }
      if (mockFinalCandidateRecording.macroProfile?.id === stored.id) {
        mockFinalCandidateRecording = { ...mockFinalCandidateRecording, macroProfile: null, steps: [] };
      }
      if (command === "delete_macos_macro") {
        const { steps } = JSON.parse(stored.raw) as InspectedSchemaV2MacroProfile;
        if (steps.length) {
          mockRemoved.unshift({ profile: null, raw: stored.raw, plan: null, summary: { id: crypto.randomUUID(), kind: "macro", platform: "macos", name: stored.name, stepCount: steps.length, removedAtMs: Date.now() } });
        }
        mockInactiveSchemaV2.splice(index, 1);
        return { removed: true, warning: null } as T;
      }
      const profile = {
        ...structuredClone(args?.macroProfile as InspectedSchemaV2MacroProfile),
        createdAt: (JSON.parse(stored.raw) as InspectedSchemaV2MacroProfile).createdAt,
        updatedAt: new Date().toISOString(),
      };
      const raw = JSON.stringify(profile);
      const { id, name } = await validateSchemaV2ImportForMock(raw);
      if (id !== stored.id) throw new Error("the saved macro does not match the stored macro");
      // As in the native store, new contents get a new key.
      const entry = { ...stored, name, raw, storageKey: `mock:${crypto.randomUUID()}` };
      mockInactiveSchemaV2[index] = entry;
      const { raw: _raw, ...summary } = entry;
      return { summary, profile } as T;
    }
    case "schema_v2_upgrade_status": {
      const backupAvailable = mockBackupAvailable;
      return {
        backupAvailable,
        storeUsesV2: mockStoreUsesV2,
        backupPath: "C:\\Users\\Demo\\AppData\\Roaming\\auto-macro-clicker\\macros.pre-v2.json",
        message: mockStoreUsesV2 && backupAvailable
          ? "This store has crossed the one-way schema v2 boundary. Older app versions must not open it. Export current data before recovery; restoring replaces the active store with the protected pre-v2 copy."
          : mockStoreUsesV2
            ? "This store contains schema v2 data but its protected pre-v2 backup is unavailable. Do not open it with an older app version. Export the complete current store; automatic pre-v2 recovery is unavailable."
          : backupAvailable
            ? "The protected pre-v2 backup is retained. The active store does not currently contain schema v2 data; importing v2 again crosses the one-way upgrade boundary."
            : "Schema v2 has not changed this store. A protected pre-v2 backup will be created before the first v2 write.",
      } satisfies SchemaV2UpgradeStatus as T;
    }
    case "restore_pre_v2_backup": {
      if (new URLSearchParams(window.location.search).has("mockRestoreFailure")) {
        throw new Error("failed to restore the protected pre-v2 backup; the active store is unchanged");
      }
      if (!mockPreV2Macros) {
        throw new Error("protected pre-v2 backup is unavailable; the active store is unchanged");
      }
      for (const macro of mockMacros) if (macro.steps.length) keepMockRemoved("macro", macro);
      mockMacros = structuredClone(mockPreV2Macros);
      mockInactiveSchemaV2 = [];
      mockStoreUsesV2 = false;
      return {
        restoredProfiles: mockPreV2Macros.length,
        message:
          "Restored the protected pre-v2 store. The backup was retained; schema v2 data from the replaced active store is not downgrade-safe and must be recovered from a prior export if needed.",
        triggerWarning: null,
      } satisfies SchemaV2RestoreResult as T;
    }
    case "save_macro_with_conditions": {
      if (mockPlayback.state !== "idle" || mockRecording) throw new Error("Stop recording and playback first");
      const macroProfile = args?.macroProfile as MacroProfile;
      const plan = parseVisualPlan(args?.plan);
      if (plan.key.platform !== "windows" || plan.key.macroId !== macroProfile.id) throw new Error("the conditions belong to another macro");
      const saved = await mockInvoke<MacroProfile>("save_macro", { macroProfile });
      writeMockPlan(saved.id, storedVisualPlan(plan));
      return saved as T;
    }
    case "list_removed_macros":
      return structuredClone(mockRemoved.map(({ summary }) => summary)) as T;
    case "restore_removed_macro": {
      if (mockPlayback.state !== "idle" || mockRecording) throw new Error("Stop recording and playback first");
      const kept = mockRemoved.find(({ summary }) => summary.id === args?.id);
      if (!kept) throw new Error("this macro can no longer be brought back");
      mockRemoved = mockRemoved.filter((item) => item !== kept);
      if (!kept.profile) {
        const imported = await mockInvoke<{ id: string }>("import_schema_v2", { raw: kept.raw });
        return { platform: "macos", id: imported.id, triggerRemoved: false } satisfies RestoredMacro as T;
      }
      const profile = structuredClone(kept.profile);
      if (mockMacros.some((macro) => macro.id === profile.id)) profile.id = crypto.randomUUID();
      const triggerRemoved = profile.trigger.kind !== "manual" && mockMacros.some((macro) => JSON.stringify(macro.trigger) === JSON.stringify(profile.trigger));
      if (triggerRemoved) profile.trigger = { kind: "manual" };
      mockMacros.unshift(profile);
      persistMockMacros();
      if (kept.plan) writeMockPlan(profile.id, { ...(kept.plan as object), key: { platform: "windows", macroId: profile.id } });
      emitMockTriggerStatuses();
      return { platform: "windows", id: profile.id, triggerRemoved } satisfies RestoredMacro as T;
    }
    case "list_macro_versions":
      return structuredClone((mockVersions.get(args?.macroId as string) ?? []).map(({ summary }) => summary)) as T;
    case "restore_macro_version": {
      const macro = mockMacros.find((item) => item.id === args?.macroId);
      const version = mockVersions.get(args?.macroId as string)?.find(({ summary }) => summary.id === args?.versionId);
      if (!macro || !version) throw new Error("these earlier steps are no longer kept");
      keepMockVersion(macro);
      macro.steps = structuredClone(version.steps);
      macro.updatedAt = new Date().toISOString();
      writeMockPlan(macro.id, version.plan);
      persistMockMacros();
      return structuredClone(macro) as T;
    }
    case "playback_progress":
      return structuredClone(mockProgress) as T;
    case "carry_on_macro":
      if (mockPlayback.state === "waiting" && mockMacros.find(({ id }) => id === mockPlayback.macroId)?.target.kind === "window") setMockPlayback("running");
      return mockPlayback as T;
    case "save_macro": {
      if (mockRecording) {
        throw new Error("stop or discard the active recording before changing macros");
      }
      if (new URLSearchParams(window.location.search).has("mockStepMutationFailure")) {
        throw new Error("failed to persist the timeline update");
      }
      const macroProfile = args?.macroProfile as MacroProfile;
      // The demo macros stay runnable on the mocked Mac, but new ones are refused as in the native store.
      if (mockPlatformCapabilities().platform === "macos" && !mockMacros.some((item) => item.id === macroProfile.id)) {
        throw new Error(`macro '${macroProfile.name}' uses Windows-native schema version 1 and cannot be saved on this platform`);
      }
      assertMacroProfileAllowed(macroProfile);
      const next = { ...macroProfile, updatedAt: new Date().toISOString() };
      const index = mockMacros.findIndex((item) => item.id === next.id);
      if (index >= 0) {
        mockMacros[index] = next;
      } else {
        mockMacros.unshift(next);
      }
      persistMockMacros();
      emitMockTriggerStatuses();
      return structuredClone(next) as T;
    }
    case "delete_macro": {
      if (mockRecording) {
        throw new Error("stop or discard the active recording before changing macros");
      }
      const id = args?.id as string;
      if (mockPlayback.macroId === id) throw new Error("this macro is running; stop it before you delete it");
      const before = mockMacros.length;
      const deleted = mockMacros.find((item) => item.id === id);
      if (deleted?.steps.length) keepMockRemoved("macro", deleted);
      mockMacros = mockMacros.filter((item) => item.id !== id);
      const removed = mockMacros.length !== before;
      persistMockMacros();
      if (removed) {
        emitMockTriggerStatuses();
        if (!mockPreV2Macros?.some((item) => item.id === id)) localStorage.removeItem(`amc-visual:windows:${id}`);
      }
      return { removed, warning: null } as T;
    }
    case "start_recording": {
      const capability = recordingAvailability(mockPlatformCapabilities());
      if (!capability.available) throw new Error(capability.reason ?? "Recording is unavailable.");
      assertCurrentEmergencyGeneration(args);
      if (emergencyStopDuringStartRecording) {
        throw new Error("native input command was cancelled by emergency stop");
      }
      if (mockRecording || mockRecordingProfile) {
        throw new Error("recording is already active");
      }
      const macroProfile = args?.macroProfile as MacroProfile;
      assertCandidateTriggersCanRegister(macroProfile);
      if (mockStaleTriggerAfterRecordingPreflightEnabled()) {
        queueMockStaleTrigger("gamepad:South");
        throw new Error("recording hooks failed after trigger preflight");
      }
      const macroId = macroProfile.id;
      if (!mockMacros.some((macro) => macro.id === macroId)) {
        throw new Error(`macro '${macroId}' was not found`);
      }
      mockRecording = true;
      mockRecordingMacroId = macroId;
      mockRecordingProfile = structuredClone(macroProfile);
      mockRecordingEdit = (args?.recordingEdit as RecordingEdit | undefined) ?? {
        kind: "replaceAll",
      };
      mockRecordingSessionId = crypto.randomUUID();
      mockRecordingPreview = [];
      persistMockRecordingProfile();
      emitMockTriggerStatuses(false);
      scheduleMockRecordingPreview(mockRecordingSessionId);
      if (mockPermissionLossDuringRecordingEnabled()) {
        window.setTimeout(() => emitMockPermissionLoss(), 200);
      } else if (mockPlatformSafetyStopDuringRecordingEnabled()) {
        window.setTimeout(() => emitMockPlatformSafetyStop(), 200);
      }
      return {
        active: true,
        macroId,
        macroProfile: structuredClone(mockRecordingProfile),
        sessionId: mockRecordingSessionId,
        steps: [],
        edit: mockRecordingEdit,
      } as RecordingStatus as T;
    }
    case "finish_recording": {
      assertCurrentEmergencyGeneration(args);
      if (
        typeof args?.expectedRecordingSessionId !== "string" ||
        args.expectedRecordingSessionId !== mockRecordingSessionId
      ) {
        throw new Error("recording session changed; discard or finish the current recording explicitly");
      }
      if (emergencyStopDuringRecordingFinalization) {
        throw new Error("native input command was cancelled by emergency stop");
      }
      if (mockRecordingFinalizationFailureEnabled()) {
        throw new Error("failed to persist finalized recording");
      }
      const macroProfile = mockRecordingProfile;
      if (!mockRecording || !macroProfile || macroProfile.id !== mockRecordingMacroId) {
        throw new Error("recording profile is unavailable; discard the recording");
      }
      const captured = mockQuery.has("mockEmptyRecording") ? [] : mockRecordedSteps();
      if (captured.length && mockRecordingEdit?.kind !== "insert") keepMockVersion(macroProfile);
      const next: MacroProfile = {
        ...macroProfile,
        steps: captured.length
          ? applyMockRecordingEdit(macroProfile.steps, captured, mockRecordingEdit)
          : macroProfile.steps,
        updatedAt: new Date().toISOString(),
      };
      if (captured.length && !macroProfile.steps.length && macroProfile.target.kind === "global") {
        next.target = { kind: "window", hwnd: 1001, processId: 4242, exeName: "notepad.exe", exePath: "C:\\Windows\\System32\\notepad.exe", processStartedAt: "133700000000000001", title: "Untitled - Notepad" };
      }
      const plan = readMockPlan(next.id);
      const kept = plan.rules.filter((rule) => next.steps.some((step) => step.id === rule.beforeStepId));
      if (kept.length < plan.rules.length) writeMockPlan(next.id, storedVisualPlan({ ...plan, rules: kept }));
      const index = mockMacros.findIndex((item) => item.id === next.id);
      if (index >= 0) {
        mockMacros[index] = next;
      } else {
        mockMacros.unshift(next);
      }
      persistMockMacros();
      mockRecording = false;
      mockRecordingMacroId = null;
      mockRecordingProfile = null;
      mockRecordingSessionId = null;
      mockRecordingPreview = [];
      mockRecordingEdit = null;
      mockRecordingInterrupted = null;
      persistMockRecordingProfile();
      emitMockTriggerStatuses();
      return structuredClone(next) as T;
    }
    case "discard_recording":
      if (mockRecordingProfile && mockRecordingPreview.length) {
        keepMockRemoved("recording", {
          ...mockRecordingProfile, id: crypto.randomUUID(), name: "Thrown-away recording",
          steps: structuredClone(mockRecordingPreview), trigger: { kind: "manual" },
        });
      }
      mockRecordingInterrupted = null;
      mockRecording = false;
      mockRecordingMacroId = null;
      mockRecordingProfile = null;
      mockRecordingSessionId = null;
      mockRecordingPreview = [];
      mockRecordingEdit = null;
      persistMockRecordingProfile();
      emitMockTriggerStatuses();
      return {
        active: false,
        macroId: null,
        macroProfile: null,
        sessionId: null,
        steps: [],
      } as RecordingStatus as T;
    case "recording_status": {
      const status = {
        active: mockRecording || mockRecordingActiveHydrationEnabled(),
        macroId:
          mockRecordingMacroId ??
          (mockRecordingActiveHydrationEnabled() ? (mockMacros[0]?.id ?? null) : null),
        macroProfile:
          mockRecordingProfile ??
          (mockRecordingActiveHydrationEnabled()
              ? structuredClone(mockMacros[0] ?? null)
              : null),
        sessionId:
          mockRecordingSessionId ??
          (mockRecordingActiveHydrationEnabled() ? "mock-hydrated-recording" : null),
        steps: structuredClone(mockRecordingPreview),
        ...(mockRecordingEdit === null ? {} : { edit: mockRecordingEdit }),
        ...(mockRecordingInterrupted === null ? {} : { interruptedReason: mockRecordingInterrupted }),
      } satisfies RecordingStatus;
      return status as T;
    }
    case "play_macro": {
      if (args?.triggerRun !== undefined && args.triggerRun !== mockTriggerRun?.id) {
        return mockPlayback as T;
      }
      const profile=mockMacros.find((item)=>item.id===args?.id);
      if(profile){const raw=localStorage.getItem(`amc-visual:windows:${profile.id}`);if(raw)validateVisualAttachments(parseVisualPlan(JSON.parse(raw)),profile.steps);}
      const capability = playbackAvailability(mockPlatformCapabilities());
      if (!capability.available) throw new Error(capability.reason ?? "Playback is unavailable.");
      const conflict = profile && (runSettingsError(profile.playback) ?? runConflict(profile));
      if (conflict) throw new Error(conflict);
      assertCurrentEmergencyGeneration(args);
      assertCurrentTriggerRevision(args);
      if (mockRecording) {
        throw new Error("stop or discard the active recording before playback");
      }
      const id = args?.id as string;
      startMockRun(profile, id);

      if (
        mockPlatformSafetyStopDuringPlaybackEnabled() &&
        !mockPlatformSafetyStopTriggered
      ) {
        mockPlatformSafetyStopTriggered = true;
        window.setTimeout(() => emitMockPlatformSafetyStop(), 200);
      } else if (mockEmergencyStopDuringPlaybackRunEnabled()) {
        window.setTimeout(pressMockStopKeys, 40);
      } else if (mockShouldFailPlayback(id)) {
        window.setTimeout(() => endMockRun(
          "failed",
          "Target focus failed for Elevated Admin Tool (admin-tool.exe): Windows did not allow focus transfer. Windows may block focus changes for elevated, secure-desktop, or inactive apps. Bring the target to the foreground manually, use matching privileges with a normal target, and run again. Background input is not supported.",
        ), 80);
      }
      return mockPlayback as T;
    }
    case "pause_macro":
      if (mockPlayback.state !== "idle") setMockPlayback(mockPlayback.state === "paused" ? "running" : "paused");
      return mockPlayback as T;
    case "stop_macro":
      {
        const { macroId } = mockPlayback;
        if (new URLSearchParams(window.location.search).has("mockCleanupFailsOnStop")) {
          clearMockPlaybackTimer();
          mockCleanupVerified = false;
          setMockPlayback("stopping");
          return mockPlayback as T;
        }
        endMockRun("stopped");
        return { state: "stopping", macroId } satisfies PlaybackStatus as T;
      }
    case "playback_status":
      if (mockStalePlaybackHydrationEnabled()) {
        const staleStoppingResponse: PlaybackStatus = {
          state: "stopping",
          macroId: mockMacros[0]?.id ?? "macro-1",
        };
        mockPlayback = { state: "idle", macroId: null };
        emitMock("playback:state", mockPlayback);
        return staleStoppingResponse as T;
      }
      return mockPlayback as T;
    case "emergency_stop_hotkey":
      return mockEmergencyStopHotkeyStatus() as T;
    case "platform_capabilities": {
      const delayMs = Number(
        new URLSearchParams(window.location.search).get("mockCapabilityDelayMs") ?? 0,
      );
      if (Number.isFinite(delayMs) && delayMs > 0) {
        await new Promise((resolve) => window.setTimeout(resolve, Math.min(delayMs, 2_000)));
      }
      return mockPlatformCapabilities() as T;
    }
    case "retry_input_cleanup":
      mockCleanupVerified = true;
      mockCapabilityRevision += 1;
      mockPlayback = { state: "idle", macroId: null };
      emitMock("playback:state", mockPlayback);
      return mockPlatformCapabilities() as T;
    case "report_renderer_ready":
    case "finish_closing":
      return undefined as T;
    case "request_platform_capability": {
      const capability = args?.capability as CapabilityRequestKind;
      if (!(["recording", "inputPosting", "targetControl"] as const).includes(capability)) {
        throw new Error("unknown platform capability request");
      }
      if (mockCapabilityRequestAttempts[capability]) {
        return mockPlatformCapabilities() as T;
      }
      const query = new URLSearchParams(window.location.search);
      const requestDelayMs = Number(query.get("mockCapabilityRequestDelayMs") ?? 0);
      if (Number.isFinite(requestDelayMs) && requestDelayMs > 0) {
        await new Promise((resolve) =>
          window.setTimeout(resolve, Math.min(requestDelayMs, 2_000))
        );
      }
      if (capability === "targetControl" && query.has("mockRejectUnexpectedTargetRequest")) {
        throw new Error("target-control request was not expected after shared authorization");
      }
      mockCapabilityRequestAttempts[capability] = true;
      if (
        capability === "inputPosting" &&
        query.has("mockPostingGrantAlsoTargetControl")
      ) {
        mockGrantedCapabilities.add("inputPosting");
        mockGrantedCapabilities.add("targetControl");
      }
      mockCapabilityRevision += 1;
      const snapshot = mockPlatformCapabilities();
      emitMock("platform-capabilities:changed", snapshot);
      const grantFlag = capability === "recording"
        ? "mockGrantRecordingAfterRequest"
        : capability === "inputPosting"
          ? "mockGrantInputPostingAfterRequest"
          : "mockGrantTargetControlAfterRequest";
      if (new URLSearchParams(window.location.search).has(grantFlag)) {
        window.setTimeout(() => {
          mockGrantedCapabilities.add(capability);
          mockCapabilityRevision += 1;
          emitMock("platform-capabilities:changed", mockPlatformCapabilities());
        }, 25);
      }
      return snapshot as T;
    }
    case "open_platform_capability_settings": {
      const capability = args?.capability as CapabilityRequestKind;
      if (!(["recording", "inputPosting", "targetControl"] as const).includes(capability)) {
        throw new Error("unknown platform capability settings request");
      }
      return undefined as T;
    }
    case "trigger_health_status":
      return structuredClone(mockTriggerHealth) as T;
    case "schedule_status":
      return structuredClone(mockScheduleStatus) as T;
    case "allow_schedules":
      assertCurrentEmergencyGeneration(args);
      publishMockSchedules({ paused: false, skips: [] });
      return structuredClone(mockScheduleStatus) as T;
    case "list_targets":
      mockTargetListCalls += 1;
      if (new URLSearchParams(window.location.search).has("mockTargetListFailure")) {
        throw new Error("Target enumeration failed.");
      }
      if (
        new URLSearchParams(window.location.search).has("mockTargetRefreshFailure") &&
        mockTargetListCalls > 1
      ) {
        throw new Error("Target refresh failed.");
      }
      if (new URLSearchParams(window.location.search).has("mockMacTargets")) {
        return [
          {
            platform: "macos",
            targetId: "macos-target:7d9dbaf4b8284c42893a95a20d824d307d9dbaf4b8284c42893a95a20d824d30",
            label: "Editor · Window 1 · 1280×720 at 0,24",
          },
          {
            platform: "macos",
            targetId: "macos-target:56cd664867134323a660246e4962eb4556cd664867134323a660246e4962eb45",
            label: "Browser · Documentation · Window 1 · 1440×900 at 1280,0",
          },
        ] as TargetWindow[] as T;
      }
      return [
        {
          hwnd: 1001,
          processId: 4242,
          exeName: "notepad.exe",
          exePath: "C:\\Windows\\System32\\notepad.exe",
          processStartedAt: "133700000000000001",
          title: "Untitled - Notepad",
        },
        {
          hwnd: 1002,
          processId: 4555,
          exeName: "chrome.exe",
          exePath: "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
          processStartedAt: "133700000000000002",
          title: "Example target window",
        },
        {
          hwnd: 9001,
          processId: 9001,
          exeName: "admin-tool.exe",
          exePath: "C:\\Tools\\admin-tool.exe",
          processStartedAt: "133700000000000003",
          title: "Elevated Admin Tool",
        },
      ] as TargetWindow[] as T;
    case "select_macos_target": {
      const discoveryTargetId = args?.discoveryTargetId as string;
      const selectionDelayMs = Number(
        new URLSearchParams(window.location.search).get("mockTargetSelectionDelayMs") ?? 0,
      );
      if (Number.isFinite(selectionDelayMs) && selectionDelayMs > 0) {
        await new Promise((resolve) =>
          window.setTimeout(resolve, Math.min(selectionDelayMs, 2_000))
        );
      }
      const failure = new URLSearchParams(window.location.search).get(
        "mockTargetSelectionFailure",
      ) as TargetSelectionFailureKind | null;
      if (failure) {
        const details: Record<TargetSelectionFailureKind, string> = {
          staleTarget: "The selected macOS target became stale after a session transition.",
          missingTarget: "The selected macOS target is no longer available.",
          ambiguousTarget: "The selected macOS target matched more than one window.",
          focusRefused: "The selected application refused exact-window focus.",
          permissionLost: "Accessibility permission was lost during target selection.",
          protectedDestination: "The destination is protected by Secure Input.",
          unsupported: "macOS target selection is unsupported on this host.",
          backendError: "The native target backend failed.",
        };
        return {
          status: "rejected",
          reason: failure,
          detail: details[failure],
        } satisfies TargetSelectionOutcome as T;
      }
      const candidate = (await mockInvoke<TargetWindow[]>("list_targets")).find(
        (target) => "targetId" in target && target.targetId === discoveryTargetId,
      );
      if (!candidate || !("targetId" in candidate)) {
        return {
          status: "rejected",
          reason: "missingTarget",
          detail: "The selected macOS target is no longer available.",
        } satisfies TargetSelectionOutcome as T;
      }
      if (mockPlatformCapabilities().targetControl.state !== "available") {
        return {
          status: "rejected",
          reason: "permissionLost",
          detail: "Accessibility permission is not granted.",
        } satisfies TargetSelectionOutcome as T;
      }
      if (new URLSearchParams(window.location.search).has("mockSessionTransitionAfterTargetSelection")) {
        window.setTimeout(() => {
          mockPlatformSessionInactive = true;
          mockCapabilityRevision += 1;
          emitMock("platform-capabilities:changed", mockPlatformCapabilities());
        }, 200);
      }
      return {
        status: "selected",
        platform: "macos",
        selectionId: candidate.targetId,
        label: candidate.label,
        target: {
          platform: "macos",
          windowId: schemaV2U32(42, "windowId"),
          processId: schemaV2U32(1234, "processId"),
          bundleId: "com.example.Editor",
          executablePath: "/Applications/Editor.app/Contents/MacOS/Editor",
          processStartedAt: "2026-09-14T00:00:00Z",
          userSessionId: `mock-session:${crypto.randomUUID()}`,
          title: "Draft",
        },
      } satisfies TargetSelectionOutcome as T;
    }
    case "bind_trigger": {
      if (mockRecording) {
        throw new Error("stop or discard the active recording before changing macros");
      }
      const macroProfile = args?.macroProfile as MacroProfile;
      assertMacroProfileAllowed(macroProfile);
      const index = mockMacros.findIndex((item) => item.id === macroProfile.id);
      if (index < 0) throw new Error("macro not found");
      mockMacros[index] = structuredClone(macroProfile);
      emitMockTriggerStatuses();
      return structuredClone(mockMacros[index]) as T;
    }
    case "unbind_trigger": {
      if (mockRecording) {
        throw new Error("stop or discard the active recording before changing macros");
      }
      const macroProfile = args?.macroProfile as MacroProfile;
      const index = mockMacros.findIndex((item) => item.id === macroProfile.id);
      if (index < 0) throw new Error("macro not found");
      mockMacros[index] = { ...structuredClone(macroProfile), trigger: { kind: "manual" } };
      emitMockTriggerStatuses();
      return structuredClone(mockMacros[index]) as T;
    }
    case "list_hotkey_statuses":
      return mockHotkeyRegistrationStatuses() as T;
    case "gamepad_status":
      if (mockStaleGamepadHydrationEnabled()) {
        const stale = mockGamepadStatus();
        mockGamepadRevision += 1;
        emitMock("gamepad:status", {
          revision: mockGamepadRevision,
          availability: "unavailable",
          error: "gamepad support unavailable: late initialization failure",
          restartRequired: true,
          devices: [],
          registrations: [],
        } satisfies GamepadStatus);
        return stale as T;
      }
      {
        const status = mockGamepadStatus();
        if (mockReverseGamepadEventEnabled()) {
          window.setTimeout(() => {
            emitMock("gamepad:status", { ...status, revision: status.revision - 1 });
          }, 20);
        }
        return status as T;
      }
    default:
      throw new Error(`Unknown command: ${command}`);
  }
}

function mockShouldFailPlayback(id: string): boolean {
  const macro = mockMacros.find((item) => item.id === id);
  return macro?.target.kind === "window" && macro.target.hwnd === 9001;
}

function emitMock<T>(event: string, payload: T) {
  for (const callback of mockListeners.get(event) ?? []) {
    callback({
      event,
      id: Date.now(),
      payload,
    });
  }
}

function mockStalePlaybackHydrationEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockStalePlaybackHydration");
}

function mockStaleGamepadHydrationEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockStaleGamepadHydration");
}

function mockReverseGamepadEventEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockReverseGamepadEvent");
}

function mockEmergencyStopDuringStartRecordingEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockEmergencyStopDuringStartRecording");
}

function mockEmergencyStopDuringStopRecordingErrorFirstEnabled(): boolean {
  return new URLSearchParams(window.location.search).has(
    "mockEmergencyStopDuringStopRecordingErrorFirst",
  );
}

function mockEmergencyStopUnavailableEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockEmergencyStopUnavailable");
}

function mockEmergencyStopDuringPlaybackSaveEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockEmergencyStopDuringPlaybackSave");
}

function mockEmergencyStopDuringPlaybackRunEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockEmergencyStopDuringPlaybackRun");
}

function mockPlatformSafetyStopDuringRecordingEnabled(): boolean {
  return new URLSearchParams(window.location.search).has(
    "mockPlatformSafetyStopDuringRecording",
  );
}

function mockPermissionLossDuringRecordingEnabled(): boolean {
  return new URLSearchParams(window.location.search).has(
    "mockPermissionLossDuringRecording",
  );
}

function mockPlatformSafetyStopDuringPlaybackEnabled(): boolean {
  return new URLSearchParams(window.location.search).has(
    "mockPlatformSafetyStopDuringPlayback",
  );
}

function mockDelayedPreStopTriggerEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockDelayedPreStopTrigger");
}

function mockStaleTriggerAfterRecordingPreflightEnabled(): boolean {
  return new URLSearchParams(window.location.search).has(
    "mockStaleTriggerAfterRecordingPreflight",
  );
}

function mockEmergencyTriggerRestoreFailureEnabled(): boolean {
  return new URLSearchParams(window.location.search).has(
    "mockEmergencyTriggerRestoreFailure",
  );
}

function mockRecordingActiveHydrationEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockRecordingActiveHydration");
}

function mockPersistRecordingAcrossReloadEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockPersistRecordingAcrossReload");
}

function mockPersistMacrosEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockPersistMacros");
}

function persistMockMacros(): void {
  if (mockPersistMacrosEnabled()) {
    window.sessionStorage.setItem("mockMacros", JSON.stringify(mockMacros));
  }
}

function persistMockRecordingProfile(): void {
  if (!mockPersistRecordingAcrossReloadEnabled()) return;
  if (mockRecording && mockRecordingProfile) {
    window.sessionStorage.setItem(
      "mockRecordingProfile",
      JSON.stringify(mockRecordingProfile),
    );
    if (mockRecordingSessionId) {
      window.sessionStorage.setItem("mockRecordingSessionId", mockRecordingSessionId);
    }
    window.sessionStorage.setItem(
      "mockRecordingPreview",
      JSON.stringify(mockRecordingPreview),
    );
    window.sessionStorage.setItem(
      "mockRecordingEdit",
      JSON.stringify(mockRecordingEdit ?? { kind: "replaceAll" }),
    );
  } else {
    window.sessionStorage.removeItem("mockRecordingProfile");
    window.sessionStorage.removeItem("mockRecordingSessionId");
    window.sessionStorage.removeItem("mockRecordingPreview");
    window.sessionStorage.removeItem("mockRecordingEdit");
  }
}

function applyMockRecordingEdit(
  original: InputStep[],
  captured: InputStep[],
  edit: RecordingEdit | null,
): InputStep[] {
  if (!edit || edit.kind === "replaceAll") return captured;
  if (edit.kind === "insert") {
    if (edit.index < 0 || edit.index > original.length) {
      throw new Error("choose a valid recording insertion point");
    }
    return [...original.slice(0, edit.index), ...captured, ...original.slice(edit.index)];
  }
  if (edit.start < 0 || edit.start >= edit.end || edit.end > original.length) {
    throw new Error("choose one valid contiguous range to re-record");
  }
  return [...original.slice(0, edit.start), ...captured, ...original.slice(edit.end)];
}

function mockRecordingFinalizationFailureEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockRecordingFinalizationFailure");
}

function mockHotkeyRegistrationStatuses(): HotkeyRegistrationStatus[] {
  const statuses = mockMacros
    .filter((macro) => macro.trigger.kind === "hotkey")
    .map((macro) => ({
      macroId: macro.id,
      combo: macro.trigger.kind === "hotkey" ? macro.trigger.combo : "",
      registered: true,
      error: null,
    }));
  if (
    mockHotkeyRegistrationFailureEnabled() ||
    mockNewHotkeyRegistrationFailureEnabled()
  ) {
    const first = statuses[0];
    if (!first) return [];
    return [
      {
        ...first,
        registered: false,
        error: "already registered by another application",
      },
      ...statuses.slice(1),
    ];
  }
  return statuses;
}

function unavailableMockHotkeyIdentities(
  macros: MacroProfile[],
  includeCandidateOnlyFailure = false,
): Set<string> {
  if (
    !mockHotkeyRegistrationFailureEnabled() &&
    !(includeCandidateOnlyFailure && mockNewHotkeyRegistrationFailureEnabled())
  ) {
    return new Set();
  }
  const first = macros.find((macro) => macro.trigger.kind === "hotkey");
  if (!first || first.trigger.kind !== "hotkey") return new Set();
  return new Set([`${first.id}\u0000${hotkeyFingerprint(first.trigger.combo)}`]);
}

function mockGamepadStatus(): GamepadStatus {
  const unavailable = new URLSearchParams(window.location.search).has(
    "mockGamepadUnavailable",
  );
  const registrations = mockMacros.flatMap((macro) => {
    const trigger = macro.trigger;
    if (trigger.kind !== "gamepadButton") return [];
    const canonicalButton = SUPPORTED_GAMEPAD_BUTTONS.find(
      (button) => button.toLowerCase() === trigger.button.trim().toLowerCase(),
    );
    const error = !canonicalButton
      ? `unsupported gamepad button '${trigger.button}'`
      : trigger.device != null
        ? "device-specific gamepad triggers are not supported in V1; use any connected gamepad"
      : unavailable
        ? "gamepad support unavailable: mock initialization failure"
        : null;
    return [
      {
        macroId: macro.id,
        device: trigger.device ?? null,
        button: canonicalButton ?? trigger.button.trim(),
        registered: error === null,
        error,
      },
    ];
  });

  return {
    revision: mockGamepadRevision,
    availability: unavailable ? "unavailable" : "available",
    error: unavailable ? "gamepad support unavailable: mock initialization failure" : null,
    restartRequired: unavailable,
    devices: mockGamepadDevices(unavailable),
    registrations,
  };
}

function mockGamepadDevices(unavailable: boolean): GamepadInfo[] {
  if (
    unavailable ||
    new URLSearchParams(window.location.search).has("mockNoGamepads")
  ) {
    return [];
  }
  return [{ id: mockGamepadDeviceId, name: "Xbox Wireless Controller", power: "Wired" }];
}

function publishMockSchedules(change: Partial<ScheduleStatus>): void {
  mockScheduleStatus = { ...mockScheduleStatus, ...change, revision: mockScheduleStatus.revision + 1 };
  emitMock("schedule:status", structuredClone(mockScheduleStatus));
}

function requestMockTriggerRun(macroId: string, source: string): void {
  mockLastTriggerRun += 1;
  mockTriggerRun = { id: mockLastTriggerRun, macroId };
  emitMock("trigger:fired", {
    macroId,
    source,
    generation: mockEmergencyGeneration,
    triggerRevision: mockTriggerHealth.revision,
    triggerRun: mockLastTriggerRun,
  } satisfies TriggerFired);
}

function endMockTriggerRun(): void {
  mockTriggerRun = null;
  endMockRun("stopped");
}

function readMockPlan(macroId: string) {
  const raw = localStorage.getItem(`amc-visual:windows:${macroId}`);
  return parseVisualPlan(raw ? JSON.parse(raw) : { schemaVersion: 2, key: { platform: "windows", macroId }, rules: [] });
}

function writeMockPlan(macroId: string, plan: unknown): void {
  localStorage.setItem(`amc-visual:windows:${macroId}`, JSON.stringify(plan));
}

function keepMockRemoved(kind: RemovedMacro["kind"], profile: MacroProfile): void {
  mockRemoved.unshift({
    profile: structuredClone(profile), raw: null, plan: storedVisualPlan(readMockPlan(profile.id)),
    summary: { id: crypto.randomUUID(), kind, platform: "windows", name: profile.name, stepCount: profile.steps.length, removedAtMs: Date.now() },
  });
}

function keepMockVersion(profile: MacroProfile): void {
  if (!profile.steps.length) return;
  mockVersions.set(profile.id, [{
    steps: structuredClone(profile.steps), plan: storedVisualPlan(readMockPlan(profile.id)),
    summary: { id: crypto.randomUUID(), savedAtMs: Date.now(), stepCount: profile.steps.length },
  }, ...(mockVersions.get(profile.id) ?? [])]);
}

function setMockPlayback(state: PlaybackStatus["state"]): void {
  mockPlayback = { state, macroId: state === "idle" ? null : mockPlayback.macroId };
  emitMock("playback:state", mockPlayback);
}

/** The steps in the order a run reaches them, with every check found. */
function mockRunEvents(profile: MacroProfile): RunEvent[] {
  const plan = readMockPlan(profile.id);
  const choices: Record<string, HypotheticalOutcome> = {};
  for (const rule of plan.rules) {
    if (rule.enabled && rule.detector.kind !== "variable") choices[rule.id] = hypotheticalOutcomes(rule)[0];
  }
  return reportedEvents(simulateMacroPreview(profile, plan, choices).events, profile.steps).map(({ event: _, ...reported }) => reported);
}

/** A pretend run: one event at a time, so that tests and people can follow it. */
function startMockRun(profile: MacroProfile | undefined, macroId: string): void {
  clearMockPlaybackTimer();
  const events = profile ? mockRunEvents(profile) : [];
  const stepMs = Number(mockQuery.get("mockRunStepMs") ?? 60);
  const startsAt = Date.now() + (profile?.playback.initialDelayMs ?? 0);
  mockPlayback = { state: "running", macroId };
  mockProgress = { macroId, runId: mockProgress.runId + 1, startsInMs: startsAt - Date.now(), completedRuns: 0, events: [], stepCounts: {} };
  emitMock("playback:state", mockPlayback);
  let next = 0;
  mockPlaybackTimer = window.setInterval(() => {
    if (mockPlayback.state !== "running") return;
    const left = startsAt - Date.now();
    mockProgress = { ...mockProgress, startsInMs: left > 0 ? left : null };
    if (left > 0) return;
    const event = events[next++];
    if (!event) {
      if (!profile?.playback.runUntilStopped || !events.length) return endMockRun("finished");
      next = 0;
      mockProgress = { ...mockProgress, completedRuns: mockProgress.completedRuns + 1 };
      return;
    }
    const { stepCounts } = mockProgress;
    mockProgress = {
      ...mockProgress,
      completedRuns: Math.max(mockProgress.completedRuns, event.run - 1),
      events: [...mockProgress.events, event].slice(-60),
      stepCounts: event.kind === "check" ? stepCounts : { ...stepCounts, [event.stepId]: (stepCounts[event.stepId] ?? 0) + 1 },
    };
  }, stepMs);
}

function endMockRun(outcome: RunOutcome, error: string | null = null): void {
  if (mockPlayback.state === "idle") return;
  clearMockPlaybackTimer();
  const macro = mockMacros.find(({ id }) => id === mockPlayback.macroId);
  if (outcome === "finished") mockProgress = { ...mockProgress, completedRuns: Math.max(1, macro?.playback.repeatCount ?? 1) };
  emitMock("playback:ended", { outcome, error, inputsReleased: true, progress: structuredClone(mockProgress) } satisfies RunEnded);
  setMockPlayback("idle");
}

/** A gray picture, as if it were on the screen. */
function mockPicture(width: number, height: number): VisualReference {
  return { width, height, rgbaBase64: btoa(String.fromCharCode(100, 100, 100, 255).repeat(width * height)) };
}

/** The user looks at this app during a run. */
export function lookAtAppDuringMockRun(): void {
  if (mockPlayback.state === "running") setMockPlayback("waiting");
}

/** The emergency stop keys, which work from any app. */
export function pressMockStopKeys(): void {
  const { state } = mockPlayback;
  if (state !== "idle") setMockPlayback("stopping");
  emitMockEmergencyStop(mockRecording, mockPlayback);
  if (state !== "idle") window.setTimeout(() => endMockRun("stopped"), 40);
}

/** Browser tests call these in place of native keys and timers. */
export function pressMockTrigger(macroId: string): void {
  const trigger = mockMacros.find((macro) => macro.id === macroId)?.trigger;
  if (trigger?.kind !== "hotkey" && trigger?.kind !== "gamepadButton") return;
  if (trigger.mode === "toggle" && mockPlayback.macroId === macroId) endMockTriggerRun();
  else requestMockTriggerRun(macroId, trigger.kind === "hotkey" ? `hotkey:${trigger.combo}` : `gamepad:${trigger.button}`);
}

export function releaseMockTrigger(macroId: string): void {
  const trigger = mockMacros.find((macro) => macro.id === macroId)?.trigger;
  if (trigger && "mode" in trigger && trigger.mode === "hold" && mockTriggerRun?.macroId === macroId) {
    endMockTriggerRun();
  }
}

export function runMockSchedule(macroId: string): void {
  if (mockScheduleStatus.paused) return;
  const otherSkips = mockScheduleStatus.skips.filter((skip) => skip.macroId !== macroId);
  if (mockRecording || mockPlayback.state !== "idle") {
    publishMockSchedules({
      skips: [...otherSkips, {
        macroId,
        reason: "another macro was running or starting",
        skippedAt: new Date().toISOString(),
      }],
    });
    return;
  }
  if (otherSkips.length < mockScheduleStatus.skips.length) publishMockSchedules({ skips: otherSkips });
  requestMockTriggerRun(macroId, "schedule");
}

function emitMockTriggerStatuses(dispatchEnabled = true): void {
  mockGamepadRevision += 1;
  publishMockTriggerHealth(dispatchEnabled, null);
  emitMock("trigger:status", mockHotkeyRegistrationStatuses());
  emitMock("gamepad:status", mockGamepadStatus());
}

function publishMockTriggerHealth(dispatchEnabled: boolean, error: string | null): number {
  mockTriggerRevision += 1;
  mockTriggerHealth = {
    revision: mockTriggerRevision,
    dispatchEnabled,
    error,
  };
  emitMock("trigger:health", structuredClone(mockTriggerHealth));
  return mockTriggerRevision;
}

function mockHotkeyRegistrationFailureEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockHotkeyRegistrationFailure");
}

function mockNewHotkeyRegistrationFailureEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockNewHotkeyRegistrationFailure");
}

function mockEmergencyStopHotkeyStatus(): EmergencyStopHotkeyStatus {
  if (mockEmergencyStopUnavailableEnabled()) {
    return {
      hotkey: emergencyStopHotkey,
      generation: mockEmergencyGeneration,
      registered: false,
      error: `${emergencyStopHotkey} could not be registered: already in use`,
    };
  }

  return { ...defaultEmergencyStopHotkeyStatus, generation: mockEmergencyGeneration };
}

function assertCurrentEmergencyGeneration(args: CommandArgs): void {
  if (
    mockEmergencyStopPending ||
    args?.expectedEmergencyGeneration !== mockEmergencyGeneration
  ) {
    throw new Error("native input command was cancelled by emergency stop");
  }
}

function assertCurrentTriggerRevision(args: CommandArgs): void {
  const expected = args?.expectedTriggerRevision;
  if (expected == null) return;
  if (mockTriggerHealth.error) {
    throw new Error(`macro trigger is disabled: ${mockTriggerHealth.error}`);
  }
  if (!mockTriggerHealth.dispatchEnabled) {
    throw new Error("macro trigger was cancelled because trigger dispatch is not active");
  }
  if (expected !== mockTriggerHealth.revision) {
    throw new Error("macro trigger was cancelled because trigger configuration changed");
  }
}

function emitMockEmergencyStop(
  recordingStopped: boolean,
  playback: PlaybackStatus,
): void {
  mockEmergencyStopPending = true;
  mockEmergencyGeneration += 1;
  // What was recorded so far is kept, and the app then finishes it.
  const recordingDraftRetained = mockRecording;
  if (recordingDraftRetained) {
    mockRecordingInterrupted = "you pressed the stop keys";
  }
  const triggerRestorationError =
    recordingStopped && mockEmergencyTriggerRestoreFailureEnabled()
      ? "recording was discarded by emergency stop, but persisted triggers could not be restored: mock refresh failure"
      : null;
  if (triggerRestorationError) {
    publishMockTriggerHealth(false, triggerRestorationError);
  } else if (recordingStopped) {
    publishMockTriggerHealth(true, null);
  }
  emitMock("emergency-stop:fired", {
    hotkey: emergencyStopHotkey,
    generation: mockEmergencyGeneration,
    recordingStopped,
    recordingDraftRetained,
    triggerRestorationError,
    playback,
  } satisfies EmergencyStopStatus);
  publishMockSchedules({ paused: true });
  mockEmergencyStopPending = false;
}

function emitMockPlatformSafetyStop(reason = "the active GUI session resigned"): void {
  const recordingStopped = mockRecording;
  mockEmergencyStopPending = true;
  mockEmergencyGeneration += 1;
  endMockRun("stopped");
  mockRecording = false;
  mockRecordingMacroId = null;
  mockRecordingProfile = null;
  mockRecordingSessionId = null;
  mockRecordingPreview = [];
  mockRecordingEdit = null;
  persistMockRecordingProfile();
  publishMockTriggerHealth(true, null);
  mockPlatformSessionInactive = true;
  mockCapabilityRevision += 1;
  emitMock("platform-safety-stop:fired", {
    reason,
    generation: mockEmergencyGeneration,
    recordingStopped,
    recordingDraftRetained: false,
    triggerRestorationError: null,
    playback: mockPlayback,
  } satisfies PlatformSafetyStopStatus);
  publishMockSchedules({ paused: true });
  emitMock("platform-capabilities:changed", mockPlatformCapabilities());
  mockEmergencyStopPending = false;
  window.setTimeout(() => {
    mockPlatformSessionInactive = false;
    mockCapabilityRevision += 1;
    emitMock("platform-capabilities:changed", mockPlatformCapabilities());
  }, 40);
}

function emitMockPermissionLoss(): void {
  mockEmergencyStopPending = true;
  mockEmergencyGeneration += 1;
  endMockRun("stopped");
  emitMock("platform-safety-stop:fired", {
    reason: "macOS permission became unavailable: Input Monitoring permission is not granted",
    generation: mockEmergencyGeneration,
    recordingStopped: false,
    recordingDraftRetained: true,
    triggerRestorationError: null,
    playback: mockPlayback,
  } satisfies PlatformSafetyStopStatus);
  publishMockSchedules({ paused: true });
  mockEmergencyStopPending = false;
}

function schedulePostSignalTriggerDuringEmergencyStop(): void {
  const enabled = new URLSearchParams(window.location.search).has(
    "mockPostSignalTriggerDuringEmergencyStop",
  );
  if (!enabled || mockDelayedTriggerScheduled) return;
  mockDelayedTriggerScheduled = true;
  window.setTimeout(() => {
    mockEmergencyStopPending = true;
    mockEmergencyGeneration += 1;
    emitMock("trigger:fired", {
      macroId: mockMacros[0]?.id ?? "macro-1",
      source: "hotkey:Ctrl+Alt+P",
      generation: mockEmergencyGeneration,
      triggerRevision: mockTriggerHealth.revision,
    });
    window.setTimeout(() => {
      emitMock("emergency-stop:fired", {
        hotkey: emergencyStopHotkey,
        generation: mockEmergencyGeneration,
        recordingStopped: false,
        recordingDraftRetained: false,
        triggerRestorationError: null,
        playback: mockPlayback,
      } satisfies EmergencyStopStatus);
      publishMockSchedules({ paused: true });
      mockEmergencyStopPending = false;
    }, 1_000);
  }, 40);
}

function scheduleDelayedPreStopTrigger(): void {
  if (!mockDelayedPreStopTriggerEnabled() || mockDelayedTriggerScheduled) return;
  mockDelayedTriggerScheduled = true;
  const triggerGeneration = mockEmergencyGeneration;
  const triggerRevision = mockTriggerHealth.revision;
  window.setTimeout(() => emitMockEmergencyStop(false, mockPlayback), 20);
  window.setTimeout(() => {
    emitMock("trigger:fired", {
      macroId: mockMacros[0]?.id ?? "macro-1",
      source: "hotkey:Ctrl+Alt+P",
      generation: triggerGeneration,
      triggerRevision,
    });
  }, 40);
}

function queueMockStaleTrigger(source: string): void {
  const triggerGeneration = mockEmergencyGeneration;
  const staleRevision = publishMockTriggerHealth(true, null);
  window.setTimeout(() => {
    emitMock("trigger:fired", {
      macroId: mockMacros[0]?.id ?? "macro-1",
      source,
      generation: triggerGeneration,
      triggerRevision: staleRevision,
    });
  }, 20);
  publishMockTriggerHealth(true, null);
}

function clearMockPlaybackTimer() {
  if (mockPlaybackTimer !== null) {
    window.clearInterval(mockPlaybackTimer);
    mockPlaybackTimer = null;
  }
}

function assertCandidateTriggersCanRegister(macroProfile: MacroProfile): void {
  assertMacroProfileAllowed(macroProfile);
  const candidateMacros = mockMacros.some((item) => item.id === macroProfile.id)
    ? mockMacros.map((item) => (item.id === macroProfile.id ? macroProfile : item))
    : [...mockMacros, macroProfile];
  for (const candidate of candidateMacros) assertMacroProfileAllowed(candidate);

  const hotkeyCount = candidateMacros.filter(
    (candidate) => candidate.trigger.kind === "hotkey",
  ).length;
  if (hotkeyCount > 256) {
    throw new Error(
      `too many global hotkey triggers: ${hotkeyCount}; V1 supports at most 256`,
    );
  }
  const unavailableBefore = unavailableMockHotkeyIdentities(mockMacros);
  const newlyUnavailable = [
    ...unavailableMockHotkeyIdentities(candidateMacros, true),
  ].filter(
    (identity) => !unavailableBefore.has(identity),
  );
  if (newlyUnavailable.length > 0) {
    throw new Error(
      "some new or changed hotkeys could not be registered: already registered by another application",
    );
  }
}

function assertMacroProfileAllowed(macroProfile: MacroProfile): void {
  if (macroProfile.schemaVersion !== CURRENT_MACRO_SCHEMA_VERSION) {
    throw new Error(
      `macro '${macroProfile.name}' uses unsupported schema version ${macroProfile.schemaVersion}`,
    );
  }
  const problem = loopProblem(macroProfile.steps);
  if (problem) throw new Error(problem);
  const runError = runSettingsError(macroProfile.playback);
  if (runError) throw new Error(runError);
  assertTriggerIsAllowed(macroProfile.trigger);
}

function assertTriggerIsAllowed(trigger: TriggerSpec): void {
  if (trigger.kind === "manual") return;
  if (trigger.kind === "schedule") {
    parseTriggerSchedule(trigger.schedule);
    return;
  }
  parseTriggerMode(trigger);
  if (trigger.kind === "hotkey") {
    if (!trigger.combo.trim()) {
      throw new Error("hotkey trigger must include a key combination");
    }
    validateMockHotkey(trigger.combo);
    if (sameHotkey(trigger.combo, emergencyStopHotkey)) {
      throw new Error(`${emergencyStopHotkey} is reserved for emergency stop`);
    }
    return;
  }
  if (trigger.device != null && !trigger.device.trim()) {
    throw new Error("gamepad device must be non-empty or null");
  }
  if (!trigger.button.trim()) {
    throw new Error("gamepad trigger must include a button");
  }
  if (
    !SUPPORTED_GAMEPAD_BUTTONS.some(
      (button) => button.toLowerCase() === trigger.button.trim().toLowerCase(),
    )
  ) {
    throw new Error(`unsupported gamepad button '${trigger.button}'`);
  }
}

function validateMockHotkey(combo: string): void {
  parseShortcut(combo, "windows");
}

function sameHotkey(left: string, right: string): boolean {
  return hotkeyFingerprint(left) === hotkeyFingerprint(right);
}

function hotkeyFingerprint(combo: string): string {
  return shortcutIdentity(combo, "windows");
}

/** Mirrors the fields `MacroProfile` in `model.rs` requires and allows. */
function isCompleteMockV1Profile(entry: Record<string, unknown>): boolean {
  const required = ["id", "name", "target", "trigger", "playback", "steps", "notes", "createdAt", "updatedAt"];
  return required.every((field) => entry[field] !== undefined) &&
    Array.isArray(entry.steps) &&
    Object.keys(entry).every((field) => field === "schemaVersion" || required.includes(field));
}

function isMockRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function mockRecordedSteps(): InputStep[] {
  return [
    {
      type: "mouseMove",
      id: crypto.randomUUID(),
      enabled: true,
      delayMs: 80,
      x: 512,
      y: 320,
    },
    {
      type: "mouseDown",
      id: crypto.randomUUID(),
      enabled: true,
      delayMs: 30,
      button: "left",
      x: 512,
      y: 320,
    },
    {
      type: "mouseUp",
      id: crypto.randomUUID(),
      enabled: true,
      delayMs: 42,
      button: "left",
      x: 512,
      y: 320,
    },
  ];
}

function scheduleMockRecordingPreview(sessionId: string): void {
  if (mockQuery.has("mockEmptyRecording")) return;
  const steps = mockRecordedSteps();
  steps.forEach((step, index) => window.setTimeout(() => {
    if (!mockRecording || mockRecordingSessionId !== sessionId || mockRecordingInterrupted) return;
    mockRecordingPreview.push(step);
    persistMockRecordingProfile();
    emitMock("recording:event", { sessionId, step } satisfies RecordingEvent);
  }, 300 + index * 200));
}
