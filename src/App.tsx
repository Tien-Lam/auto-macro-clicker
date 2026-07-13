import {
  Ban,
  Circle,
  Clock3,
  Crosshair,
  Download,
  Gamepad2,
  Import,
  Keyboard,
  ListRestart,
  MousePointer2,
  MousePointerClick,
  Pause,
  Play,
  Plus,
  RefreshCw,
  Save,
  Search,
  Square,
  Trash2,
  Upload,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke, listen } from "./ipc";
import {
  createEmptyMacro,
  parseImportedMacroJson,
  SUPPORTED_GAMEPAD_BUTTONS,
  stepDetail,
  stepTitle,
  targetLabel,
  triggerLabel,
} from "./macro-utils";
import type {
  EmergencyStopHotkeyStatus,
  EmergencyStopStatus,
  GamepadInfo,
  GamepadStatus,
  HotkeyRegistrationStatus,
  InputStep,
  MacroProfile,
  PlaybackConfig,
  PlaybackStatus,
  RecordingEvent,
  RecordingStatus,
  TargetSpec,
  TargetWindow,
  TriggerFired,
  TriggerHealthStatus,
  TriggerSpec,
} from "./types";

const numberOrNull = (value: string): number | null => {
  if (value.trim() === "") return null;
  const parsed = Number(value);
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : null;
};

const clampMs = (value: string): number => {
  const parsed = Number(value);
  return Number.isFinite(parsed) && parsed >= 0 ? Math.round(parsed) : 0;
};

const errorMessage = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

const emergencyHotkeyUnavailableMessage = (status: EmergencyStopHotkeyStatus): string =>
  `Emergency stop unavailable: ${status.error ?? status.hotkey}`;

const unavailableHotkeysMessage = (statuses: HotkeyRegistrationStatus[]): string => {
  const failed = statuses.filter((status) => !status.registered);
  return `Global hotkey unavailable: ${failed
    .map((status) => `${status.combo} (${status.error ?? "registration failed"})`)
    .join(", ")}`;
};

const gamepadIssueMessage = (status: GamepadStatus): string | null => {
  if (status.availability === "unavailable") {
    return `${status.error ?? "Gamepad support is unavailable"}${
      status.restartRequired ? ". Restart the app to retry." : ""
    }`;
  }
  if (status.availability !== "available") return null;
  const failed = status.registrations.filter((registration) => !registration.registered);
  if (failed.length === 0) return null;
  return `Gamepad trigger unavailable: ${failed
    .map(
      (registration) =>
        `${registration.button} (${registration.error ?? "registration failed"})`,
    )
    .join(", ")}`;
};

const isRecordingInactiveError = (error: unknown): boolean =>
  errorMessage(error) === "recording is not active";

const mergeRecordingSteps = (...groups: InputStep[][]): InputStep[] => {
  const byId = new Map<string, InputStep>();
  for (const group of groups) {
    for (const step of group) byId.set(step.id, step);
  }
  return [...byId.values()];
};

type StatusKind = "info" | "error";

export default function App() {
  const [macros, setMacros] = useState<MacroProfile[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [targets, setTargets] = useState<TargetWindow[]>([]);
  const [gamepadStatus, setGamepadStatus] = useState<GamepadStatus>({
    revision: 0,
    availability: "initializing",
    error: null,
    restartRequired: false,
    devices: [],
    registrations: [],
  });
  const [hotkeyStatuses, setHotkeyStatuses] = useState<HotkeyRegistrationStatus[]>([]);
  const [triggerHealth, setTriggerHealth] = useState<TriggerHealthStatus>({
    revision: 0,
    dispatchEnabled: false,
    error: "not loaded",
  });
  const [query, setQuery] = useState("");
  const [recording, setRecording] = useState(false);
  const [recordingPending, setRecordingPending] = useState(false);
  const [playbackPending, setPlaybackPending] = useState(false);
  const [recordedPreview, setRecordedPreview] = useState<InputStep[]>([]);
  const [playback, setPlayback] = useState<PlaybackStatus>({
    state: "idle",
    macroId: null,
  });
  const [emergencyHotkey, setEmergencyHotkey] = useState<EmergencyStopHotkeyStatus>({
    hotkey: "Ctrl+Alt+Esc",
    generation: 0,
    registered: false,
    error: "not loaded",
  });
  const [status, setStatus] = useState("Ready");
  const [statusKind, setStatusKind] = useState<StatusKind>("info");
  const statusKindRef = useRef<StatusKind>("info");
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const playbackEventVersion = useRef(0);
  const playbackStartVersion = useRef(0);
  const recordingMutationVersion = useRef(0);
  const recordingMacroRef = useRef<MacroProfile | null>(null);
  const recordingSessionRef = useRef<string | null>(null);
  const recordingPreviewBuffer = useRef(new Map<string, InputStep[]>());
  const emergencyEventVersion = useRef(0);
  const gamepadRevision = useRef(0);
  const triggerHealthRevision = useRef(0);
  const emergencyGeneration = useRef(0);
  const emergencyStatusActive = useRef(false);
  const hotkeyStatusErrorActive = useRef(false);
  const gamepadStatusErrorActive = useRef(false);
  const triggerHealthErrorActive = useRef(false);

  const gamepads = gamepadStatus.devices;

  const persistentHealthIssue = useMemo(() => {
    if (!emergencyHotkey.registered && emergencyHotkey.error !== "not loaded") {
      return emergencyHotkeyUnavailableMessage(emergencyHotkey);
    }
    if (triggerHealth.error && triggerHealth.error !== "not loaded") {
      return `Macro triggers disabled: ${triggerHealth.error}`;
    }
    if (hotkeyStatuses.some((item) => !item.registered)) {
      return unavailableHotkeysMessage(hotkeyStatuses);
    }
    return gamepadIssueMessage(gamepadStatus);
  }, [emergencyHotkey, gamepadStatus, hotkeyStatuses, triggerHealth]);
  const visibleIssue = statusKind === "error" ? status : persistentHealthIssue;

  const showStatus = useCallback((message: string) => {
    emergencyStatusActive.current = false;
    statusKindRef.current = "info";
    setStatus(message);
    setStatusKind("info");
  }, []);

  const showError = useCallback((error: unknown) => {
    emergencyStatusActive.current = false;
    statusKindRef.current = "error";
    setStatus(errorMessage(error));
    setStatusKind("error");
  }, []);

  const selected = useMemo(
    () => macros.find((item) => item.id === selectedId) ?? macros[0] ?? null,
    [macros, selectedId],
  );

  const filteredMacros = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return macros;
    return macros.filter((macro) => {
      const haystack = `${macro.name} ${triggerLabel(macro.trigger)} ${targetLabel(
        macro.target,
      )}`.toLowerCase();
      return haystack.includes(needle);
    });
  }, [macros, query]);

  const setSelectedMacro = useCallback((next: MacroProfile) => {
    setMacros((items) => {
      const exists = items.some((item) => item.id === next.id);
      if (!exists) return [next, ...items];
      return items.map((item) => (item.id === next.id ? next : item));
    });
    setSelectedId(next.id);
  }, []);

  const patchSelected = useCallback(
    (updater: (macro: MacroProfile) => MacroProfile) => {
      if (!selected) return;
      setMacros((items) =>
        items.map((item) =>
          item.id === selected.id
            ? { ...updater(item), updatedAt: new Date().toISOString() }
            : item,
        ),
      );
    },
    [selected],
  );

  const refreshTargets = useCallback(async () => {
    const next = await invoke<TargetWindow[]>("refresh_targets");
    setTargets(next);
  }, []);

  const refreshGamepads = useCallback(async () => {
    const next = await invoke<GamepadStatus>("gamepad_status");
    if (next.revision < gamepadRevision.current) return;
    gamepadRevision.current = next.revision;
    setGamepadStatus(next);
    const issue = gamepadIssueMessage(next);
    if (issue) {
      gamepadStatusErrorActive.current = true;
      showError(issue);
    } else if (gamepadStatusErrorActive.current) {
      gamepadStatusErrorActive.current = false;
      showStatus("Gamepad support ready");
    }
  }, [showError, showStatus]);

  const load = useCallback(async () => {
    const playbackVersionBeforeLoad = playbackEventVersion.current;
    const recordingVersionBeforeLoad = recordingMutationVersion.current;
    const emergencyVersionBeforeLoad = emergencyEventVersion.current;
    const [
      loadedMacros,
      loadedTargets,
      loadedGamepadStatus,
      loadedHotkeyStatuses,
      loadedPlayback,
      loadedRecording,
      loadedEmergencyHotkey,
      loadedTriggerHealth,
    ] = await Promise.all([
      invoke<MacroProfile[]>("list_macros"),
      invoke<TargetWindow[]>("list_targets"),
      invoke<GamepadStatus>("gamepad_status"),
      invoke<HotkeyRegistrationStatus[]>("list_hotkey_statuses"),
      invoke<PlaybackStatus>("playback_status"),
      invoke<RecordingStatus>("recording_status"),
      invoke<EmergencyStopHotkeyStatus>("emergency_stop_hotkey"),
      invoke<TriggerHealthStatus>("trigger_health_status"),
    ]);
    const recordingMacro = loadedRecording.active
      ? (loadedRecording.macroProfile ??
        loadedMacros.find((macro) => macro.id === loadedRecording.macroId) ??
        null)
      : null;
    const hydratedMacros = recordingMacro
      ? loadedMacros.some((macro) => macro.id === recordingMacro.id)
        ? loadedMacros.map((macro) =>
            macro.id === recordingMacro.id ? recordingMacro : macro,
          )
        : [recordingMacro, ...loadedMacros]
      : loadedMacros;
    setMacros(hydratedMacros);
    setSelectedId(
      (current) => recordingMacro?.id ?? current ?? hydratedMacros[0]?.id ?? null,
    );
    setTargets(loadedTargets);
    if (loadedGamepadStatus.revision >= gamepadRevision.current) {
      gamepadRevision.current = loadedGamepadStatus.revision;
      setGamepadStatus(loadedGamepadStatus);
    }
    setHotkeyStatuses(loadedHotkeyStatuses);
    if (loadedTriggerHealth.revision >= triggerHealthRevision.current) {
      triggerHealthRevision.current = loadedTriggerHealth.revision;
      setTriggerHealth(loadedTriggerHealth);
    }
    if (playbackEventVersion.current === playbackVersionBeforeLoad) {
      setPlayback(loadedPlayback);
    }
    if (recordingMutationVersion.current === recordingVersionBeforeLoad) {
      setRecording(loadedRecording.active);
      recordingMacroRef.current = loadedRecording.active ? recordingMacro : null;
      recordingSessionRef.current = loadedRecording.active
        ? (loadedRecording.sessionId ?? null)
        : null;
      const bufferedPreview = loadedRecording.sessionId
        ? (recordingPreviewBuffer.current.get(loadedRecording.sessionId) ?? [])
        : [];
      recordingPreviewBuffer.current.clear();
      setRecordedPreview(
        loadedRecording.active
          ? mergeRecordingSteps(loadedRecording.steps ?? [], bufferedPreview)
          : [],
      );
      setRecordingPending(false);
      if (loadedRecording.active && statusKindRef.current !== "error") {
        showStatus("Recording");
      }
    }
    if (emergencyEventVersion.current === emergencyVersionBeforeLoad) {
      emergencyGeneration.current = loadedEmergencyHotkey.generation;
      setEmergencyHotkey(loadedEmergencyHotkey);
      if (!loadedEmergencyHotkey.registered) {
        hotkeyStatusErrorActive.current = false;
        showError(emergencyHotkeyUnavailableMessage(loadedEmergencyHotkey));
      } else if (loadedHotkeyStatuses.some((status) => !status.registered)) {
        hotkeyStatusErrorActive.current = true;
        showError(unavailableHotkeysMessage(loadedHotkeyStatuses));
      }
    }
  }, [showError, showStatus]);

  useEffect(() => {
    let disposed = false;
    const unlisteners: Array<() => void> = [];

    Promise.all([
      listen<RecordingEvent>("recording:event", (event) => {
        if (event.payload.sessionId === recordingSessionRef.current) {
          setRecordedPreview((items) => [...items, event.payload.step]);
          return;
        }
        const buffered = recordingPreviewBuffer.current.get(event.payload.sessionId) ?? [];
        if (buffered.length < 10_000) {
          recordingPreviewBuffer.current.set(event.payload.sessionId, [
            ...buffered,
            event.payload.step,
          ]);
        }
      }),
      listen<PlaybackStatus>("playback:state", (event) => {
        playbackEventVersion.current += 1;
        setPlayback(event.payload);
        if (event.payload.state === "idle" && emergencyStatusActive.current) return;
        if (event.payload.state !== "idle" || statusKindRef.current !== "error") {
          showStatus(`Playback ${event.payload.state}`);
        }
      }),
      listen<TriggerFired>("trigger:fired", async (event) => {
        showStatus(`Trigger fired from ${event.payload.source}`);
        try {
          await invoke<PlaybackStatus>("play_macro", {
            id: event.payload.macroId,
            expectedEmergencyGeneration: event.payload.generation,
            expectedTriggerRevision: event.payload.triggerRevision,
          });
        } catch (error) {
          showError(error);
        }
      }),
      listen<EmergencyStopStatus>("emergency-stop:fired", (event) => {
        emergencyEventVersion.current += 1;
        emergencyGeneration.current = Math.max(
          emergencyGeneration.current,
          event.payload.generation,
        );
        playbackStartVersion.current += 1;
        recordingMutationVersion.current += 1;
        setPlaybackPending(false);
        setRecording(false);
        setRecordingPending(false);
        recordingMacroRef.current = null;
        recordingSessionRef.current = null;
        recordingPreviewBuffer.current.clear();
        setRecordedPreview([]);
        if (event.payload.triggerRestorationError) {
          showError(event.payload.triggerRestorationError);
          emergencyStatusActive.current = false;
        } else {
          showStatus(
            event.payload.recordingStopped
              ? `Emergency stop: recording discarded (${event.payload.hotkey})`
              : `Emergency stop (${event.payload.hotkey})`,
          );
          emergencyStatusActive.current = true;
        }
      }),
      listen<EmergencyStopHotkeyStatus>("emergency-stop:status", (event) => {
        emergencyGeneration.current = Math.max(
          emergencyGeneration.current,
          event.payload.generation,
        );
        setEmergencyHotkey(event.payload);
        if (!event.payload.registered) {
          showError(emergencyHotkeyUnavailableMessage(event.payload));
        }
      }),
      listen<HotkeyRegistrationStatus[]>("trigger:status", (event) => {
        setHotkeyStatuses(event.payload);
        if (event.payload.some((status) => !status.registered)) {
          hotkeyStatusErrorActive.current = true;
          showError(unavailableHotkeysMessage(event.payload));
        } else if (hotkeyStatusErrorActive.current) {
          hotkeyStatusErrorActive.current = false;
          showStatus("Global hotkeys ready");
        }
      }),
      listen<GamepadStatus>("gamepad:status", (event) => {
        if (event.payload.revision < gamepadRevision.current) return;
        gamepadRevision.current = event.payload.revision;
        setGamepadStatus(event.payload);
        const issue = gamepadIssueMessage(event.payload);
        if (issue) {
          gamepadStatusErrorActive.current = true;
          showError(issue);
        } else if (gamepadStatusErrorActive.current) {
          gamepadStatusErrorActive.current = false;
          showStatus("Gamepad support ready");
        }
      }),
      listen<TriggerHealthStatus>("trigger:health", (event) => {
        if (event.payload.revision < triggerHealthRevision.current) return;
        triggerHealthRevision.current = event.payload.revision;
        setTriggerHealth(event.payload);
        if (event.payload.error) {
          triggerHealthErrorActive.current = true;
          showError(`Macro triggers disabled: ${event.payload.error}`);
        } else if (triggerHealthErrorActive.current && event.payload.dispatchEnabled) {
          triggerHealthErrorActive.current = false;
          showStatus("Macro triggers ready");
        }
      }),
      listen<string>("error", (event) => showError(event.payload)),
    ])
      .then((nextUnlisteners) => {
        if (disposed) {
          for (const unlisten of nextUnlisteners) unlisten();
          return;
        }

        unlisteners.push(...nextUnlisteners);
        load().catch(showError);
      })
      .catch((error) => {
        if (!disposed) showError(error);
      });

    return () => {
      disposed = true;
      for (const unlisten of unlisteners) unlisten();
    };
  }, [load, showError, showStatus]);

  const persistMacro = useCallback(
    async (macro: MacroProfile) => {
      try {
        const saved = await invoke<MacroProfile>("save_macro", { macroProfile: macro });
        setSelectedMacro(saved);
        showStatus("Saved");
        return saved;
      } catch (error) {
        showError(error);
        throw error;
      }
    },
    [setSelectedMacro, showError, showStatus],
  );

  const createMacro = async () => {
    const saved = await persistMacro(createEmptyMacro(`Macro ${macros.length + 1}`));
    setSelectedId(saved.id);
  };

  const deleteSelected = async () => {
    if (!selected) return;
    await invoke<boolean>("delete_macro", { id: selected.id });
    setMacros((items) => items.filter((item) => item.id !== selected.id));
    setSelectedId(null);
    showStatus("Deleted");
  };

  const toggleRecording = async () => {
    if (!selected) {
      await createMacro();
      return;
    }

    const mutation = ++recordingMutationVersion.current;
    setRecordingPending(true);
    try {
      if (!recording) {
        setRecordedPreview([]);
        recordingPreviewBuffer.current.clear();
        const recordingMacro = selected;
        const started = await invoke<RecordingStatus>("start_recording", {
          macroProfile: recordingMacro,
          expectedEmergencyGeneration: emergencyGeneration.current,
        });
        if (recordingMutationVersion.current !== mutation) return;
        recordingMacroRef.current = started.macroProfile ?? recordingMacro;
        recordingSessionRef.current = started.sessionId ?? null;
        const bufferedPreview = started.sessionId
          ? (recordingPreviewBuffer.current.get(started.sessionId) ?? [])
          : [];
        recordingPreviewBuffer.current.clear();
        setRecordedPreview(mergeRecordingSteps(started.steps ?? [], bufferedPreview));
        setRecording(true);
        showStatus("Recording");
        return;
      }

      const recordingMacro = recordingMacroRef.current;
      if (!recordingMacro) {
        throw new Error("recording destination is unavailable; discard the recording");
      }
      const saved = await invoke<MacroProfile>("finish_recording", {
        expectedEmergencyGeneration: emergencyGeneration.current,
      });
      setSelectedMacro(saved);
      if (recordingMutationVersion.current !== mutation) return;
      setRecording(false);
      recordingMacroRef.current = null;
      recordingSessionRef.current = null;
      recordingPreviewBuffer.current.clear();
      setRecordedPreview([]);
      showStatus(`Recorded ${saved.steps.length} events`);
    } catch (error) {
      if (recordingMutationVersion.current !== mutation) return;
      if (!recording) {
        recordingMacroRef.current = null;
        recordingSessionRef.current = null;
        recordingPreviewBuffer.current.clear();
      }
      if (recording) {
        try {
          const latest = await invoke<RecordingStatus>("recording_status");
          if (recordingMutationVersion.current !== mutation) return;
          setRecording(latest.active);
          recordingMacroRef.current = latest.active
            ? (latest.macroProfile ?? recordingMacroRef.current)
            : null;
          recordingSessionRef.current = latest.active ? (latest.sessionId ?? null) : null;
          if (latest.active) {
            setRecordedPreview((items) => mergeRecordingSteps(latest.steps ?? [], items));
          } else {
            recordingPreviewBuffer.current.clear();
            setRecordedPreview([]);
          }
        } catch {
          // Preserve the local state when authoritative reconciliation is unavailable.
        }
      }
      if (recording && isRecordingInactiveError(error)) {
        setRecording(false);
        recordingMacroRef.current = null;
        recordingSessionRef.current = null;
        recordingPreviewBuffer.current.clear();
        setRecordedPreview([]);
        showStatus("Recording stopped");
        return;
      }
      throw error;
    } finally {
      if (recordingMutationVersion.current === mutation) {
        setRecordingPending(false);
      }
    }
  };

  const discardRecording = async () => {
    const mutation = ++recordingMutationVersion.current;
    setRecordingPending(true);
    try {
      await invoke("discard_recording");
      if (recordingMutationVersion.current !== mutation) return;
      setRecording(false);
      recordingMacroRef.current = null;
      recordingSessionRef.current = null;
      recordingPreviewBuffer.current.clear();
      setRecordedPreview([]);
      showStatus("Recording discarded");
    } catch (error) {
      if (recordingMutationVersion.current !== mutation) return;
      try {
        const latest = await invoke<RecordingStatus>("recording_status");
        if (recordingMutationVersion.current !== mutation) return;
        setRecording(latest.active);
        recordingMacroRef.current = latest.active ? (latest.macroProfile ?? null) : null;
        recordingSessionRef.current = latest.active ? (latest.sessionId ?? null) : null;
        if (latest.active) {
          setRecordedPreview((items) => mergeRecordingSteps(latest.steps ?? [], items));
        } else {
          recordingPreviewBuffer.current.clear();
          setRecordedPreview([]);
        }
      } catch {
        // Preserve local state when authoritative reconciliation is unavailable.
      }
      if (isRecordingInactiveError(error)) {
        setRecording(false);
        recordingMacroRef.current = null;
        recordingSessionRef.current = null;
        recordingPreviewBuffer.current.clear();
        setRecordedPreview([]);
        showStatus("Recording discarded");
        return;
      }
      throw error;
    } finally {
      if (recordingMutationVersion.current === mutation) {
        setRecordingPending(false);
      }
    }
  };

  const playSelected = async () => {
    if (!selected) return;
    const mutation = ++playbackStartVersion.current;
    setPlaybackPending(true);
    try {
      const saved = await invoke<MacroProfile>("save_macro", { macroProfile: selected });
      if (playbackStartVersion.current !== mutation) return;
      setSelectedMacro(saved);
      showStatus("Saved");
      await invoke<PlaybackStatus>("play_macro", {
        id: saved.id,
        expectedEmergencyGeneration: emergencyGeneration.current,
      });
    } catch (error) {
      if (playbackStartVersion.current !== mutation) return;
      throw error;
    } finally {
      if (playbackStartVersion.current === mutation) {
        setPlaybackPending(false);
      }
    }
  };

  const pausePlayback = async () => {
    await invoke<PlaybackStatus>("pause_macro");
  };

  const stopPlayback = async () => {
    playbackStartVersion.current += 1;
    setPlaybackPending(false);
    await invoke<PlaybackStatus>("stop_macro");
  };

  const updatePlayback = (patch: Partial<PlaybackConfig>) => {
    patchSelected((macro) => ({
      ...macro,
      playback: { ...macro.playback, ...patch },
    }));
  };

  const updateTrigger = (trigger: TriggerSpec) => {
    patchSelected((macro) => ({ ...macro, trigger }));
  };

  const bindTrigger = async () => {
    if (!selected) return;
    try {
      const saved = await invoke<MacroProfile>("bind_trigger", {
        macroProfile: selected,
      });
      setSelectedMacro(saved);
      showStatus("Trigger bound");
    } catch (error) {
      showError(error);
    }
  };

  const unbindTrigger = async () => {
    if (!selected) return;
    try {
      const saved = await invoke<MacroProfile>("unbind_trigger", {
        macroProfile: selected,
      });
      setSelectedMacro(saved);
      showStatus("Trigger cleared");
    } catch (error) {
      showError(error);
    }
  };

  const updateTarget = (value: string) => {
    let target: TargetSpec = { kind: "global" };
    if (value !== "global") {
      const hwnd = Number(value);
      const targetWindow = targets.find((item) => item.hwnd === hwnd);
      if (targetWindow) {
        target = { kind: "window", ...targetWindow };
      }
    }
    patchSelected((macro) => ({ ...macro, target }));
  };

  const updateStep = (stepId: string, patch: Partial<InputStep>) => {
    patchSelected((macro) => ({
      ...macro,
      steps: macro.steps.map((step) =>
        step.id === stepId ? ({ ...step, ...patch } as InputStep) : step,
      ),
    }));
  };

  const deleteStep = (stepId: string) => {
    patchSelected((macro) => ({
      ...macro,
      steps: macro.steps.filter((step) => step.id !== stepId),
    }));
  };

  const addWaitStep = () => {
    patchSelected((macro) => ({
      ...macro,
      steps: [
        ...macro.steps,
        {
          type: "wait",
          id: crypto.randomUUID(),
          enabled: true,
          delayMs: 0,
          durationMs: 500,
        },
      ],
    }));
  };

  const exportSelected = () => {
    if (!selected) return;
    const blob = new Blob([JSON.stringify(selected, null, 2)], {
      type: "application/json",
    });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = `${selected.name.replace(/[^a-z0-9]+/gi, "-").toLowerCase()}.macro.json`;
    anchor.click();
    URL.revokeObjectURL(url);
  };

  const importMacro = async (file: File) => {
    const raw = await file.text();
    const imported = parseImportedMacroJson(raw);
    const saved = await persistMacro(imported);
    setSelectedId(saved.id);
  };

  const visibleSteps = recording ? recordedPreview : selected?.steps ?? [];
  const macroEditingLocked = recording || recordingPending;
  const targetValue =
    selected?.target.kind === "window" ? String(selected.target.hwnd) : "global";
  const triggerKind = selected?.trigger.kind ?? "manual";

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="brand-row">
          <div>
            <h1>Auto Macro Clicker</h1>
            <p>Windows macro recorder</p>
          </div>
          <button
            className="icon-button"
            onClick={createMacro}
            disabled={macroEditingLocked}
            aria-label="Create macro"
            title="Create macro"
          >
            <Plus size={18} />
          </button>
        </div>

        <label className="search-box">
          <Search size={16} />
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="Search macros"
          />
        </label>

        <div className="macro-list">
          {filteredMacros.map((macro) => (
            <button
              key={macro.id}
              className={`macro-item ${macro.id === selected?.id ? "selected" : ""}`}
              onClick={() => setSelectedId(macro.id)}
              disabled={macroEditingLocked}
            >
              <span className="macro-name">{macro.name}</span>
              <span className="macro-meta">
                {macro.steps.length} steps · {triggerLabel(macro.trigger)}
              </span>
            </button>
          ))}
          {filteredMacros.length === 0 && (
            <div className="empty-state">No macros match the current search.</div>
          )}
        </div>

        <div className="sidebar-actions">
          <button
            className="secondary-button"
            onClick={() => fileInputRef.current?.click()}
            disabled={macroEditingLocked}
          >
            <Upload size={16} />
            Import
          </button>
          <button className="secondary-button" onClick={exportSelected} disabled={!selected}>
            <Download size={16} />
            Export
          </button>
          <input
            ref={fileInputRef}
            className="hidden-input"
            type="file"
            accept="application/json,.json"
            disabled={macroEditingLocked}
            onChange={(event) => {
              const file = event.target.files?.[0];
              if (file) importMacro(file).catch(showError);
              event.currentTarget.value = "";
            }}
          />
        </div>
      </aside>

      <main className="workspace">
        <section className="main-panel">
          <div className="toolbar">
            <div className="target-control">
              <Crosshair size={17} />
              <select
                value={targetValue}
                onChange={(event) => updateTarget(event.target.value)}
                disabled={macroEditingLocked}
              >
                <option value="global">Global target</option>
                {targets.map((target) => (
                  <option key={target.hwnd} value={target.hwnd}>
                    {target.title} · {target.exeName}
                  </option>
                ))}
              </select>
              <button className="icon-button" onClick={refreshTargets} title="Refresh targets">
                <RefreshCw size={16} />
              </button>
            </div>

            <div className="transport">
              <button
                className={`record-button ${recording ? "active" : ""}`}
                onClick={() => toggleRecording().catch(showError)}
                disabled={
                  recordingPending ||
                  playbackPending ||
                  playback.state !== "idle" ||
                  (!recording && !emergencyHotkey.registered) ||
                  (!selected && recording)
                }
              >
                {recording ? <Square size={16} /> : <Circle size={16} />}
                {recording ? "Stop Rec" : "Record"}
              </button>
              {recording && (
                <button
                  className="secondary-button"
                  onClick={discardRecording}
                  disabled={recordingPending}
                >
                  <Ban size={16} />
                  Discard
                </button>
              )}
              <button
                className="primary-button"
                onClick={() => playSelected().catch(showError)}
                disabled={
                  !selected ||
                  visibleSteps.length === 0 ||
                  playback.state !== "idle" ||
                  recording ||
                  recordingPending ||
                  playbackPending ||
                  !emergencyHotkey.registered
                }
              >
                <Play size={16} />
                Run
              </button>
              <button
                className="icon-button"
                onClick={pausePlayback}
                disabled={!["running", "paused"].includes(playback.state)}
                title="Pause or resume"
              >
                <Pause size={16} />
              </button>
              <button
                className="icon-button danger"
                onClick={stopPlayback}
                disabled={!["running", "paused"].includes(playback.state)}
                title="Stop playback"
              >
                <Square size={16} />
              </button>
            </div>
          </div>

          {visibleIssue && (
            <div className="status-alert" role="alert" aria-live="assertive">
              <strong>Issue:</strong>
              {" "}
              <span>{visibleIssue}</span>
            </div>
          )}

          <div className="timeline-header">
            <div>
              <h2>{selected?.name ?? "No macro selected"}</h2>
              <p>{selected ? targetLabel(selected.target) : "Create or import a macro."}</p>
            </div>
            <div className="timeline-actions">
              <button
                className="secondary-button"
                onClick={addWaitStep}
                disabled={!selected || macroEditingLocked}
              >
                <Clock3 size={16} />
                Wait
              </button>
              <button
                className="secondary-button"
                onClick={() => selected && persistMacro(selected).catch(showError)}
                disabled={!selected || macroEditingLocked}
              >
                <Save size={16} />
                Save
              </button>
              <button
                className="icon-button danger"
                onClick={deleteSelected}
                disabled={!selected || macroEditingLocked}
              >
                <Trash2 size={16} />
              </button>
            </div>
          </div>

          <div className="timeline">
            {visibleSteps.map((step, index) => (
              <TimelineRow
                key={step.id}
                step={step}
                index={index}
                readonly={macroEditingLocked}
                onChange={(patch) => updateStep(step.id, patch)}
                onDelete={() => deleteStep(step.id)}
              />
            ))}
            {visibleSteps.length === 0 && (
              <div className="timeline-empty">
                <MousePointerClick size={28} />
                <span>Record input or add a wait step to start the timeline.</span>
              </div>
            )}
          </div>
        </section>

        <Inspector
          macro={selected}
          triggerKind={triggerKind}
          gamepads={gamepads}
          readonly={macroEditingLocked}
          onPatch={patchSelected}
          onPlaybackPatch={updatePlayback}
          onTriggerChange={updateTrigger}
          onBindTrigger={bindTrigger}
          onUnbindTrigger={unbindTrigger}
          onRefreshGamepads={refreshGamepads}
        />
      </main>

      <footer className="status-bar">
        <span>Playback: {playback.state}</span>
        <span>Recording: {recording ? "active" : "idle"}</span>
        <span className="status-target" title={selected ? targetLabel(selected.target) : "None"}>
          Target: {selected ? targetLabel(selected.target) : "None"}
        </span>
        <span title={emergencyHotkey.error ?? undefined}>
          Stop: {emergencyHotkey.registered ? emergencyHotkey.hotkey : "unavailable"}
        </span>
        <span
          title={hotkeyStatuses
            .filter((item) => !item.registered)
            .map((item) => `${item.combo}: ${item.error ?? "registration failed"}`)
            .join("\n") || undefined}
        >
          Hotkeys: {hotkeyStatuses.filter((item) => item.registered).length}/
          {hotkeyStatuses.length}
        </span>
        <span title={gamepadIssueMessage(gamepadStatus) ?? undefined}>
          Gamepads:{" "}
          {gamepadStatus.availability === "initializing"
            ? "checking"
            : gamepadStatus.availability === "unavailable"
              ? "unavailable"
              : gamepads.length}
          {gamepadStatus.registrations.length > 0 &&
            ` (${gamepadStatus.registrations.filter((item) => item.registered).length}/${
              gamepadStatus.registrations.length
            } triggers)`}
        </span>
        <span
          className={`status-message ${statusKind === "error" ? "error" : ""}`}
          role="status"
          title={status}
        >
          {statusKind === "error" ? "Issue reported" : status}
        </span>
      </footer>
    </div>
  );
}

function TimelineRow({
  step,
  index,
  readonly,
  onChange,
  onDelete,
}: {
  step: InputStep;
  index: number;
  readonly: boolean;
  onChange: (patch: Partial<InputStep>) => void;
  onDelete: () => void;
}) {
  const icon = step.type.startsWith("key") ? (
    <Keyboard size={18} />
  ) : step.type === "wait" ? (
    <Clock3 size={18} />
  ) : (
    <MousePointer2 size={18} />
  );

  return (
    <div className={`timeline-row ${!step.enabled ? "disabled" : ""}`}>
      <span className="step-index">{index + 1}</span>
      <span className="step-icon">{icon}</span>
      <div className="step-copy">
        <strong>{stepTitle(step)}</strong>
        <span>{stepDetail(step)}</span>
      </div>
      <label className="compact-field">
        <span>Delay</span>
        <input
          type="number"
          min="0"
          value={step.delayMs}
          disabled={readonly}
          onChange={(event) => onChange({ delayMs: clampMs(event.target.value) })}
        />
      </label>
      {"durationMs" in step && (
        <label className="compact-field">
          <span>Hold</span>
          <input
            type="number"
            min="0"
            value={step.durationMs}
            disabled={readonly}
            onChange={(event) => onChange({ durationMs: clampMs(event.target.value) } as Partial<InputStep>)}
          />
        </label>
      )}
      <label className="toggle-field">
        <input
          type="checkbox"
          checked={step.enabled}
          disabled={readonly}
          onChange={(event) => onChange({ enabled: event.target.checked })}
        />
        <span>On</span>
      </label>
      <button className="icon-button danger" onClick={onDelete} disabled={readonly}>
        <Trash2 size={16} />
      </button>
    </div>
  );
}

function Inspector({
  macro,
  triggerKind,
  gamepads,
  readonly,
  onPatch,
  onPlaybackPatch,
  onTriggerChange,
  onBindTrigger,
  onUnbindTrigger,
  onRefreshGamepads,
}: {
  macro: MacroProfile | null;
  triggerKind: TriggerSpec["kind"];
  gamepads: GamepadInfo[];
  readonly: boolean;
  onPatch: (updater: (macro: MacroProfile) => MacroProfile) => void;
  onPlaybackPatch: (patch: Partial<PlaybackConfig>) => void;
  onTriggerChange: (trigger: TriggerSpec) => void;
  onBindTrigger: () => void;
  onUnbindTrigger: () => void;
  onRefreshGamepads: () => void;
}) {
  if (!macro) {
    return (
      <aside className="inspector">
        <h2>Inspector</h2>
        <div className="empty-state">Select a macro to edit playback and triggers.</div>
      </aside>
    );
  }

  const hotkeyCombo = macro.trigger.kind === "hotkey" ? macro.trigger.combo : "";
  const gamepadDevice = macro.trigger.kind === "gamepadButton" ? macro.trigger.device ?? "" : "";
  const gamepadButton = macro.trigger.kind === "gamepadButton" ? macro.trigger.button : "";
  const gamepadDeviceKnown =
    !gamepadDevice || gamepads.some((gamepad) => gamepad.id === gamepadDevice);
  const gamepadButtonKnown = SUPPORTED_GAMEPAD_BUTTONS.some(
    (button) => button.toLowerCase() === gamepadButton.toLowerCase(),
  );

  return (
    <aside className="inspector">
      <div className="inspector-heading">
        <h2>Inspector</h2>
        <span>{macro.steps.length} steps</span>
      </div>

      <label className="field">
        <span>Name</span>
        <input
          value={macro.name}
          disabled={readonly}
          onChange={(event) =>
            onPatch((item) => ({
              ...item,
              name: event.target.value,
            }))
          }
        />
      </label>

      <div className="section-title">
        <Keyboard size={16} />
        Trigger
      </div>
      <div className="segmented">
        {(["manual", "hotkey", "gamepadButton"] as const).map((kind) => (
          <button
            key={kind}
            className={triggerKind === kind ? "active" : ""}
            disabled={readonly}
            onClick={() => {
              if (kind === "manual") onTriggerChange({ kind: "manual" });
              if (kind === "hotkey") onTriggerChange({ kind: "hotkey", combo: "Ctrl+Alt+P" });
              if (kind === "gamepadButton") {
                onTriggerChange({ kind: "gamepadButton", device: null, button: "South" });
              }
            }}
          >
            {kind === "gamepadButton" ? "Gamepad" : kind}
          </button>
        ))}
      </div>

      {triggerKind === "hotkey" && (
        <label className="field">
          <span>Hotkey</span>
          <input
            value={hotkeyCombo}
            disabled={readonly}
            onChange={(event) => onTriggerChange({ kind: "hotkey", combo: event.target.value })}
            placeholder="Ctrl+Alt+P"
          />
        </label>
      )}

      {triggerKind === "gamepadButton" && (
        <div className="stack">
          <label className="field">
            <span>Device</span>
            <select
              value={gamepadDevice}
              disabled={readonly}
              onChange={(event) =>
                onTriggerChange({
                  kind: "gamepadButton",
                  device: event.target.value || null,
                  button: gamepadButton || "South",
                })
              }
            >
              <option value="">Any connected gamepad</option>
              {!gamepadDeviceKnown && (
                <option value={gamepadDevice} disabled>
                  Unavailable: {gamepadDevice}
                </option>
              )}
              {gamepads.map((gamepad) => (
                <option key={gamepad.id} value={gamepad.id}>
                  {gamepad.name}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            <span>Button</span>
            <select
              value={gamepadButton}
              disabled={readonly}
              onChange={(event) =>
                onTriggerChange({
                  kind: "gamepadButton",
                  device: gamepadDevice || null,
                  button: event.target.value,
                })
              }
            >
              {!gamepadButtonKnown && gamepadButton && (
                <option value={gamepadButton} disabled>
                  Unsupported: {gamepadButton}
                </option>
              )}
              {SUPPORTED_GAMEPAD_BUTTONS.map((button) => (
                <option key={button} value={button}>
                  {button}
                </option>
              ))}
            </select>
          </label>
          <button className="secondary-button" onClick={onRefreshGamepads} disabled={readonly}>
            <Gamepad2 size={16} />
            Refresh
          </button>
        </div>
      )}

      <div className="button-row">
        <button className="secondary-button" onClick={onBindTrigger} disabled={readonly}>
          <Save size={16} />
          Bind
        </button>
        <button className="secondary-button" onClick={onUnbindTrigger} disabled={readonly}>
          <Ban size={16} />
          Clear
        </button>
      </div>

      <div className="section-title">
        <ListRestart size={16} />
        Playback
      </div>
      <div className="two-column">
        <label className="field">
          <span>Repeat</span>
          <input
            type="number"
            min="0"
            value={macro.playback.repeatCount ?? ""}
            disabled={readonly}
            onChange={(event) => onPlaybackPatch({ repeatCount: numberOrNull(event.target.value) })}
          />
        </label>
        <label className="field">
          <span>Duration</span>
          <input
            type="number"
            min="0"
            value={macro.playback.durationMs ?? ""}
            disabled={readonly}
            onChange={(event) => onPlaybackPatch({ durationMs: numberOrNull(event.target.value) })}
          />
        </label>
        <label className="field">
          <span>Initial delay</span>
          <input
            type="number"
            min="0"
            value={macro.playback.initialDelayMs}
            disabled={readonly}
            onChange={(event) => onPlaybackPatch({ initialDelayMs: clampMs(event.target.value) })}
          />
        </label>
        <label className="field">
          <span>Repeat delay</span>
          <input
            type="number"
            min="0"
            value={macro.playback.repeatDelayMs}
            disabled={readonly}
            onChange={(event) => onPlaybackPatch({ repeatDelayMs: clampMs(event.target.value) })}
          />
        </label>
      </div>

      <label className="field">
        <span>Timing</span>
        <select
          value={macro.playback.timingMode}
          disabled={readonly}
          onChange={(event) =>
            onPlaybackPatch({ timingMode: event.target.value as PlaybackConfig["timingMode"] })
          }
        >
          <option value="recorded">Recorded timing</option>
          <option value="fixed">Fixed per step</option>
        </select>
      </label>

      {macro.playback.timingMode === "fixed" && (
        <label className="field">
          <span>Fixed delay</span>
          <input
            type="number"
            min="0"
            value={macro.playback.fixedStepDelayMs}
            disabled={readonly}
            onChange={(event) => onPlaybackPatch({ fixedStepDelayMs: clampMs(event.target.value) })}
          />
        </label>
      )}

      <label className="field fill">
        <span>Notes</span>
        <textarea
          value={macro.notes}
          disabled={readonly}
          onChange={(event) =>
            onPatch((item) => ({
              ...item,
              notes: event.target.value,
            }))
          }
        />
      </label>
    </aside>
  );
}
