import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen, type EventCallback, type UnlistenFn } from "@tauri-apps/api/event";
import { createEmptyMacro } from "./macro-utils";
import type {
  EmergencyStopHotkeyStatus,
  EmergencyStopStatus,
  GamepadInfo,
  InputStep,
  MacroProfile,
  PlaybackStatus,
  RecordingStatus,
  TargetWindow,
  TriggerSpec,
} from "./types";

type CommandArgs = Record<string, unknown> | undefined;

const isTauri = "__TAURI_INTERNALS__" in window;
const emergencyStopHotkey = "Ctrl+Alt+Esc";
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
        label: "A",
      },
      {
        type: "keyUp",
        id: crypto.randomUUID(),
        enabled: true,
        delayMs: 22,
        vk: 65,
        scanCode: 30,
        label: "A",
      },
    ],
  },
];
let mockRecording = false;
let mockEmergencyGeneration = 0;
let mockDelayedTriggerScheduled = false;
let mockPlayback: PlaybackStatus = { state: "idle", macroId: null };
let mockPlaybackRunId = 0;
let mockPlaybackIdleTimer: number | null = null;
const mockListeners = new Map<string, Set<EventCallback<unknown>>>();

export async function invoke<T>(command: string, args?: CommandArgs): Promise<T> {
  if (isTauri) {
    return tauriInvoke<T>(command, args);
  }
  return mockInvoke<T>(command, args);
}

export async function listen<T>(
  event: string,
  callback: EventCallback<T>,
): Promise<UnlistenFn> {
  if (isTauri) {
    return tauriListen(event, callback);
  }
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

async function mockInvoke<T>(command: string, args?: CommandArgs): Promise<T> {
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
    command === "finish_recording" &&
    (mockEmergencyStopDuringStopRecordingEnabled() ||
      mockEmergencyStopDuringStopRecordingErrorFirstEnabled() ||
      mockEmergencyStopDuringPlaybackSaveEnabled());
  const emergencyStopDuringPlaybackSave =
    command === "save_macro" && mockEmergencyStopDuringPlaybackSaveEnabled();

  if (
    emergencyStopDuringStartRecording ||
    emergencyStopDuringRecordingFinalization ||
    emergencyStopDuringPlaybackSave
  ) {
    window.setTimeout(() => {
      const recordingWasActive = mockRecording;
      mockRecording = false;
      emitMockEmergencyStop(
        emergencyStopDuringStartRecording ||
          emergencyStopDuringRecordingFinalization ||
          recordingWasActive,
        mockPlayback,
      );
    }, mockEmergencyStopDuringStopRecordingErrorFirstEnabled() ? 160 : 40);
  }

  await new Promise((resolve) => window.setTimeout(resolve, 120));

  switch (command) {
    case "list_macros":
      scheduleDelayedPreStopTrigger();
      return structuredClone(mockMacros) as T;
    case "save_macro": {
      const macroProfile = args?.macroProfile as MacroProfile;
      assertTriggerIsAllowed(macroProfile.trigger);
      const next = { ...macroProfile, updatedAt: new Date().toISOString() };
      const index = mockMacros.findIndex((item) => item.id === next.id);
      if (index >= 0) {
        mockMacros[index] = next;
      } else {
        mockMacros.unshift(next);
      }
      return structuredClone(next) as T;
    }
    case "delete_macro": {
      const id = args?.id as string;
      const before = mockMacros.length;
      mockMacros = mockMacros.filter((item) => item.id !== id);
      return (mockMacros.length !== before) as T;
    }
    case "start_recording":
      assertCurrentEmergencyGeneration(args);
      if (emergencyStopDuringStartRecording) {
        throw new Error("native input command was cancelled by emergency stop");
      }
      mockRecording = true;
      return { active: true } as RecordingStatus as T;
    case "finish_recording": {
      assertCurrentEmergencyGeneration(args);
      if (emergencyStopDuringRecordingFinalization) {
        throw new Error("native input command was cancelled by emergency stop");
      }
      if (mockRecordingFinalizationFailureEnabled()) {
        throw new Error("failed to persist finalized recording");
      }
      mockRecording = false;
      const macroProfile = args?.macroProfile as MacroProfile;
      const next = {
        ...macroProfile,
        steps: mockRecordedSteps(),
        updatedAt: new Date().toISOString(),
      };
      const index = mockMacros.findIndex((item) => item.id === next.id);
      if (index >= 0) {
        mockMacros[index] = next;
      } else {
        mockMacros.unshift(next);
      }
      return structuredClone(next) as T;
    }
    case "stop_recording":
      mockRecording = false;
      return mockRecordedSteps() as T;
    case "discard_recording":
      mockRecording = false;
      return { active: false } as RecordingStatus as T;
    case "recording_status":
      return {
        active: mockRecording || mockRecordingActiveHydrationEnabled(),
      } as RecordingStatus as T;
    case "play_macro": {
      assertCurrentEmergencyGeneration(args);
      clearMockPlaybackIdleTimer();
      mockPlaybackRunId += 1;
      const runId = mockPlaybackRunId;
      mockPlayback = { state: "running", macroId: args?.id as string };
      emitMock("playback:state", mockPlayback);

      if (mockEmergencyStopDuringPlaybackRunEnabled()) {
        window.setTimeout(() => {
          if (runId !== mockPlaybackRunId) return;
          mockPlayback = { state: "stopping", macroId: args?.id as string };
          emitMock("playback:state", mockPlayback);
          emitMockEmergencyStop(false, mockPlayback);
        }, 40);
        mockPlaybackIdleTimer = window.setTimeout(() => {
          if (runId !== mockPlaybackRunId) return;
          mockPlayback = { state: "idle", macroId: null };
          emitMock("playback:state", mockPlayback);
          mockPlaybackIdleTimer = null;
        }, 80);
        return mockPlayback as T;
      }

      if (mockShouldFailPlayback(args?.id as string)) {
        emitMock(
          "error",
          "Target focus failed for Elevated Admin Tool (admin-tool.exe): Windows did not allow focus transfer. Windows may block focus changes for elevated, secure-desktop, or inactive apps. Bring the target to the foreground manually, run Auto Macro Clicker at the same privilege level as the target, or use Global target.",
        );
        mockPlaybackIdleTimer = window.setTimeout(() => {
          if (runId !== mockPlaybackRunId) return;
          mockPlayback = { state: "idle", macroId: null };
          emitMock("playback:state", mockPlayback);
          mockPlaybackIdleTimer = null;
        }, 80);
        return mockPlayback as T;
      }

      mockPlaybackIdleTimer = window.setTimeout(() => {
        if (runId !== mockPlaybackRunId) return;
        mockPlayback = { state: "idle", macroId: null };
        emitMock("playback:state", mockPlayback);
        mockPlaybackIdleTimer = null;
      }, 900);
      return mockPlayback as T;
    }
    case "pause_macro":
      mockPlayback = {
        ...mockPlayback,
        state: mockPlayback.state === "paused" ? "running" : "paused",
      };
      emitMock("playback:state", mockPlayback);
      return mockPlayback as T;
    case "stop_macro":
      {
        clearMockPlaybackIdleTimer();
        mockPlaybackRunId += 1;
        const staleStoppingResponse: PlaybackStatus = {
          state: "stopping",
          macroId: mockPlayback.macroId,
        };
        mockPlayback = { state: "idle", macroId: null };
        emitMock("playback:state", mockPlayback);
        return staleStoppingResponse as T;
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
    case "list_targets":
    case "refresh_targets":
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
    case "bind_trigger": {
      const id = args?.id as string;
      const trigger = args?.trigger as TriggerSpec;
      assertTriggerIsAllowed(trigger);
      const macro = mockMacros.find((item) => item.id === id);
      if (!macro) throw new Error("macro not found");
      macro.trigger = trigger;
      return structuredClone(macro) as T;
    }
    case "unbind_trigger": {
      const id = args?.id as string;
      const macro = mockMacros.find((item) => item.id === id);
      if (!macro) throw new Error("macro not found");
      macro.trigger = { kind: "manual" };
      return structuredClone(macro) as T;
    }
    case "list_gamepads":
      return [
        { id: "GamepadId(0)", name: "Xbox Wireless Controller", power: "Wired" },
      ] as GamepadInfo[] as T;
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

function mockEmergencyStopDuringStartRecordingEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockEmergencyStopDuringStartRecording");
}

function mockEmergencyStopDuringStopRecordingEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockEmergencyStopDuringStopRecording");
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

function mockDelayedPreStopTriggerEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockDelayedPreStopTrigger");
}

function mockRecordingActiveHydrationEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockRecordingActiveHydration");
}

function mockRecordingFinalizationFailureEnabled(): boolean {
  return new URLSearchParams(window.location.search).has("mockRecordingFinalizationFailure");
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
  if (args?.expectedEmergencyGeneration !== mockEmergencyGeneration) {
    throw new Error("native input command was cancelled by emergency stop");
  }
}

function emitMockEmergencyStop(
  recordingStopped: boolean,
  playback: PlaybackStatus,
): void {
  mockEmergencyGeneration += 1;
  emitMock("emergency-stop:fired", {
    hotkey: emergencyStopHotkey,
    generation: mockEmergencyGeneration,
    recordingStopped,
    playback,
  } satisfies EmergencyStopStatus);
}

function scheduleDelayedPreStopTrigger(): void {
  if (!mockDelayedPreStopTriggerEnabled() || mockDelayedTriggerScheduled) return;
  mockDelayedTriggerScheduled = true;
  const triggerGeneration = mockEmergencyGeneration;
  window.setTimeout(() => emitMockEmergencyStop(false, mockPlayback), 20);
  window.setTimeout(() => {
    emitMock("trigger:fired", {
      macroId: mockMacros[0]?.id ?? "macro-1",
      source: "hotkey:Ctrl+Alt+P",
      generation: triggerGeneration,
    });
  }, 40);
}

function clearMockPlaybackIdleTimer() {
  if (mockPlaybackIdleTimer !== null) {
    window.clearTimeout(mockPlaybackIdleTimer);
    mockPlaybackIdleTimer = null;
  }
}

function assertTriggerIsAllowed(trigger: TriggerSpec): void {
  if (trigger.kind === "hotkey" && sameHotkey(trigger.combo, emergencyStopHotkey)) {
    throw new Error(`${emergencyStopHotkey} is reserved for emergency stop`);
  }
}

function sameHotkey(left: string, right: string): boolean {
  return hotkeyFingerprint(left) === hotkeyFingerprint(right);
}

function hotkeyFingerprint(combo: string): string {
  const modifiers = new Set<string>();
  let key = "";

  for (const rawPart of combo.split("+")) {
    const part = rawPart.trim().toLowerCase();
    if (!part) continue;
    if (["ctrl", "control"].includes(part)) modifiers.add("ctrl");
    else if (["alt", "option"].includes(part)) modifiers.add("alt");
    else if (part === "shift") modifiers.add("shift");
    else if (["win", "windows", "meta", "cmd", "command"].includes(part)) modifiers.add("win");
    else key = part === "escape" ? "esc" : part;
  }

  return `${["ctrl", "alt", "shift", "win"].filter((item) => modifiers.has(item)).join("+")}+${key}`;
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
