import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen, type EventCallback, type UnlistenFn } from "@tauri-apps/api/event";
import { createEmptyMacro } from "./macro-utils";
import type {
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
  await new Promise((resolve) => window.setTimeout(resolve, 120));

  switch (command) {
    case "list_macros":
      return structuredClone(mockMacros) as T;
    case "save_macro": {
      const macroProfile = args?.macroProfile as MacroProfile;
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
      mockRecording = true;
      return { active: true } as RecordingStatus as T;
    case "stop_recording":
      mockRecording = false;
      return mockRecordedSteps() as T;
    case "discard_recording":
      mockRecording = false;
      return { active: false } as RecordingStatus as T;
    case "recording_status":
      return { active: mockRecording } as RecordingStatus as T;
    case "play_macro":
      clearMockPlaybackIdleTimer();
      mockPlaybackRunId += 1;
      {
        const runId = mockPlaybackRunId;
        mockPlaybackIdleTimer = window.setTimeout(() => {
          if (runId !== mockPlaybackRunId) return;
          mockPlayback = { state: "idle", macroId: null };
          emitMock("playback:state", mockPlayback);
          mockPlaybackIdleTimer = null;
        }, 900);
      }
      mockPlayback = { state: "running", macroId: args?.id as string };
      emitMock("playback:state", mockPlayback);
      return mockPlayback as T;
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
    case "list_targets":
    case "refresh_targets":
      return [
        {
          hwnd: 1001,
          processId: 4242,
          exeName: "notepad.exe",
          title: "Untitled - Notepad",
        },
        {
          hwnd: 1002,
          processId: 4555,
          exeName: "chrome.exe",
          title: "Example target window",
        },
      ] as TargetWindow[] as T;
    case "bind_trigger": {
      const id = args?.id as string;
      const trigger = args?.trigger as TriggerSpec;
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

function clearMockPlaybackIdleTimer() {
  if (mockPlaybackIdleTimer !== null) {
    window.clearTimeout(mockPlaybackIdleTimer);
    mockPlaybackIdleTimer = null;
  }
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
