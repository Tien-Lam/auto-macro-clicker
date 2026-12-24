import {
  Ban,
  CheckSquare,
  ChevronDown,
  ChevronUp,
  Circle,
  Clock3,
  Crosshair,
  Download,
  Edit3,
  Import,
  Keyboard,
  ListRestart,
  Moon,
  MousePointer2,
  MousePointerClick,
  Pause,
  Play,
  Plus,
  RefreshCw,
  Repeat,
  Save,
  Search,
  Square,
  Sun,
  Trash2,
  Upload,
  Variable,
  X,
} from "lucide-react";
import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { CSSProperties, SetStateAction } from "react";
import {
  exportInactiveSchemaV2,
  exportInactiveSchemaV1,
  getFinalCandidateGateState,
  getPlatformCapabilities,
  deleteMacosMacro,
  importSchemaV2,
  inspectMacroImport,
  splitMacroImport,
  invoke,
  listen,
  listInactiveSchemaV2,
  listInactiveSchemaV1,
  openPlatformCapabilitySettings,
  reportRendererReady,
  requestPlatformCapability,
  retryInputCleanup,
} from "./ipc";
import type { DeleteMacroResult } from "./ipc";
import { InactiveSchemaV2Workspace } from "./inactive-schema-v2-workspace";
import { InactiveSchemaV1Workspace } from "./inactive-schema-v1-workspace";
import { MacroBundlePanel } from "./macro-bundle-panel";
import { VisualConditionsPanel } from "./visual-conditions-panel";
import { VisualConditionsDraftProvider } from "./visual-condition-drafts";
import { SessionRecoveryPanel, SessionRecoveryProvider, useSessionRecovery } from "./session-recovery-provider";
import { editorConfiguration, recoverableConfiguration, recoverySourceRevision } from "./session-recovery";
import { TimelineEditingTools } from "./timeline-editing-tools";
import { WindowedRows } from "./windowed-rows";
import { MacroDiagnosticsPanel } from "./macro-diagnostics-panel";
import { ScheduleNotice } from "./schedule-notice";
import { TriggerSettings } from "./trigger-settings";
import { MacroPreviewPanel } from "./macro-preview-panel";
import { withPlayback } from "./run-settings";
import { RunSettingsFields } from "./run-settings-fields";
import { applySimpleClicker } from "./simple-clicker";
import type { SimpleClicker } from "./simple-clicker";
import { SimpleClickerPanel } from "./simple-clicker-panel";
import { LibraryControls, LibraryMetadataEditor } from "./library-controls";
import { libraryEntryKey, organizeLibrary, useLibraryOrganization } from "./library-organization";
import { createEditorHistory, pushEditorHistory, peekUndo, peekRedo, commitUndo, commitRedo } from "./editor-history";
import { copySelectedInputSteps, pasteInputSteps, duplicateSelectedInputSteps } from "./timeline-editing";
import { parseVisualPlan, storedVisualPlan } from "./visual-conditions";
import { openCapabilitySettingsRemediation } from "./capability-remediation";
import { IssueAlert } from "./issue-alert";
import { NativeStateStrip } from "./native-state-strip";
import { ScreenPickButton } from "./screen-picker";
import {
  failClosedPlatformCapabilities,
  joinReasons,
  parsePlatformCapabilitySnapshot,
  playbackAvailability,
  recordingAvailability,
  targetAvailability,
} from "./capability-policy";
import { nativeSafetyStates, platformProductLabel } from "./platform-ux";
import { emergencyStopDisplay } from "./shortcut";
import {
  createEmptyMacosMacro,
  createEmptyMacro,
  createInputStep,
  indexesAreContiguous,
  insertInputSteps,
  moveSelectedInputSteps,
  classifyImportedMacroJson,
  selectedStepIndexes,
  stepMatchesFilter,
  stepDetail,
  stepTitle,
  targetLabel,
  triggerLabel,
  validateInputStep,
} from "./macro-utils";
import type { InputStepType } from "./macro-utils";
import { CombinedStepFields } from "./combined-step-fields";
import { isCombinedStep } from "./combined-steps";
import { createLoopEnd, isFlowStep, loopPlaces, loopProblem, syncLoopEnabled, withLoopPartners, wrapInLoop, type LoopPlace } from "./flow-steps";
import type {
  CapabilityRequestKind,
  EmergencyStopHotkeyStatus,
  EmergencyStopStatus,
  FinalCandidateGateState,
  GamepadStatus,
  HotkeyRegistrationStatus,
  InactiveSchemaV2MacroSummary,
  InspectedSchemaV2MacroProfile,
  InputStep,
  MacroProfile,
  PlaybackConfig,
  PlaybackStatus,
  PlatformCapabilitySnapshot,
  PlatformSafetyStopStatus,
  RecordingEvent,
  RecordingEdit,
  RecordingStatus,
  SchemaV2RestoreResult,
  SchemaV2UpgradeStatus,
  TargetSpec,
  TargetWindow,
  TriggerFired,
  TriggerHealthStatus,
  TriggerSpec,
} from "./types";

const clampMs = (value: string): number => {
  const parsed = Number(value);
  return Number.isFinite(parsed) && parsed >= 0 ? Math.min(Math.round(parsed), Number.MAX_SAFE_INTEGER) : 0;
};

const RECORDED_PREVIEW_BATCH_MS = 50;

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

/** The largest run count the backend can store. */
const U32_MAX = 4_294_967_295;

const clampRunCount = (value: string): number => {
  const parsed = Number(value);
  return Number.isFinite(parsed) ? Math.min(Math.max(1, Math.round(parsed)), U32_MAX) : 1;
};

const optionalPositiveMs = (value: string): number | null => {
  if (value.trim() === "") return null;
  const parsed = Number(value);
  return Number.isFinite(parsed) && parsed > 0 ? Math.min(Math.max(1, Math.round(parsed)), Number.MAX_SAFE_INTEGER) : null;
};

const recordingEditLabel = (edit: RecordingEdit): string => {
  if (edit.kind === "insert") return `inserting at step ${edit.index + 1}`;
  if (edit.kind === "replaceRange") {
    return edit.end - edit.start === 1
      ? `re-recording step ${edit.start + 1}`
      : `re-recording steps ${edit.start + 1}–${edit.end}`;
  }
  return "replacing the timeline";
};

const isWindowsTargetWindow = (
  target: TargetWindow,
): target is Extract<TargetWindow, { hwnd: number }> => "hwnd" in target;

const targetWindowValue = (target: TargetWindow): string =>
  isWindowsTargetWindow(target) ? String(target.hwnd) : target.targetId;

const targetWindowLabel = (target: TargetWindow): string =>
  isWindowsTargetWindow(target) ? `${target.title} · ${target.exeName}` : target.label;

const downloadJson = (raw: string, filename: string) => {
  const blob = new Blob([raw], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = filename;
  anchor.click();
  URL.revokeObjectURL(url);
};

type StatusKind = "info" | "error";
type Theme = "light" | "dark" | "oled";
type StepEditorContext =
  | { mode: "edit"; stepId: string }
  | { mode: "insert"; index: number };

const disabledFinalCandidateGate: FinalCandidateGateState = {
  enabled: false,
  gate: "disabled",
  nativeRecording: false,
  selectedWindowPlayback: false,
  globalPlayback: false,
  storageActivation: false,
};

export default function App() {
  return <SessionRecoveryProvider><VisualConditionsDraftProvider><Workbench /></VisualConditionsDraftProvider></SessionRecoveryProvider>;
}

function Workbench() {
  const [bundleBusy, setBundleBusy] = useState(false);
  const bundleBusyRef = useRef(false);
  const recovery = useSessionRecovery();
  const { capture: captureRecovery, remove: removeRecovery, markConflict } = recovery;
  const recoveryActiveRef = useRef(recovery.active);
  recoveryActiveRef.current = recovery.active;
  const storedProfiles = useRef(new Map<string, MacroProfile>());
  const appliedRecovery = useRef(new Set<string>());
  const restoredVisualTargets = useRef(new Set<string>());
  const [recoveryTargetRequired, setRecoveryTargetRequired] = useState<ReadonlySet<string>>(() => new Set());
  const [macros, setMacros] = useState<MacroProfile[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [inactiveSchemaV2, setInactiveSchemaV2] = useState<(InactiveSchemaV2MacroSummary | import("./types").InactiveSchemaV1MacroSummary)[]>([]);
  const [selectedInactiveKey, setSelectedInactiveKey] = useState<string | null>(null);
  const [targets, setTargets] = useState<TargetWindow[]>([]);
  const [workspaceHydrated, setWorkspaceHydrated] = useState(false);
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
  const [stepQuery, setStepQuery] = useState("");
  const [selectedStepIds, setSelectedStepIds] = useState<Set<string>>(new Set());
  const [stepEditor, setStepEditor] = useState<StepEditorContext | null>(null);
  const [stepDraft, setStepDraft] = useState<InputStep | null>(null);
  const stepEditorSourceId = useRef<string | null>(null);
  const restoredStepIds = useRef(new Set<string>());
  const [stepEditorError, setStepEditorError] = useState<string | null>(null);
  const [stepSavePending, setStepSavePending] = useState(false);
  const stepMutationPending = useRef(false);
  const [timelineHistory, setTimelineHistory] = useState(() => createEditorHistory<InputStep[]>());
  const [inputClipboard, setInputClipboard] = useState<InputStep[]>([]);
  const library = useLibraryOrganization();
  const [librarySort, setLibrarySort] = useState<"name" | "recent" | "steps">("recent");
  const [favoritesOnly, setFavoritesOnly] = useState(false);
  const [activeInsertionIndex, setActiveInsertionIndex] = useState<number | null>(null);
  const [recordingEdit, setRecordingEdit] = useState<RecordingEdit>({ kind: "replaceAll" });
  const [theme, setTheme] = useState<Theme>(() => {
    const stored = window.localStorage.getItem("auto-macro-clicker-theme");
    if (stored === "light" || stored === "dark" || stored === "oled") return stored;
    return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  });
  const [recording, setRecording] = useState(false);
  const [recordingInterruptedReason, setRecordingInterruptedReason] = useState<string | null>(null);
  const [recordingPending, setRecordingPending] = useState(false);
  const [candidateRecordingBlocked, setCandidateRecordingBlocked] = useState(false);
  const [playbackPending, setPlaybackPending] = useState(false);
  const [recordedPreview, updateRecordedPreview] = useState<InputStep[]>([]);
  const recordedStepQueue = useRef<InputStep[]>([]);
  const recordedStepTimer = useRef<number | null>(null);
  /** Mouse movement can arrive a thousand times a second, so draw it in batches. */
  const queueRecordedStep = useCallback((step: InputStep) => {
    recordedStepQueue.current.push(step);
    recordedStepTimer.current ??= window.setTimeout(() => {
      const queued = recordedStepQueue.current;
      recordedStepQueue.current = [];
      recordedStepTimer.current = null;
      updateRecordedPreview((items) => [...items, ...queued]);
    }, RECORDED_PREVIEW_BATCH_MS);
  }, []);
  /** Replace the preview. An updater still sees steps that are queued but not drawn. */
  const setRecordedPreview = useCallback((next: SetStateAction<InputStep[]>) => {
    if (recordedStepTimer.current !== null) window.clearTimeout(recordedStepTimer.current);
    recordedStepTimer.current = null;
    const queued = recordedStepQueue.current;
    recordedStepQueue.current = [];
    updateRecordedPreview(typeof next === "function" ? (items) => next([...items, ...queued]) : next);
  }, []);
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
  const [platformCapabilities, setPlatformCapabilities] = useState<PlatformCapabilitySnapshot>(() =>
    failClosedPlatformCapabilities("Native capabilities have not loaded yet."),
  );
  const [finalCandidateGate, setFinalCandidateGate] = useState<FinalCandidateGateState>(
    disabledFinalCandidateGate,
  );
  const [status, setStatus] = useState("Ready");
  const [statusKind, setStatusKind] = useState<StatusKind>("info");
  const [schemaV2Upgrade, setSchemaV2Upgrade] = useState<SchemaV2UpgradeStatus | null>(null);
  const [restorePending, setRestorePending] = useState(false);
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
  const capabilityRevision = useRef(0);
  const pendingCapabilityRequests = useRef(new Set<CapabilityRequestKind>());
  const [pendingCapabilityState, setPendingCapabilityState] = useState<
    Set<CapabilityRequestKind>
  >(new Set());
  const [nativeStatusPending, setNativeStatusPending] = useState(false);
  const workspaceLoadRevision = useRef(0);
  const rendererReadyReported = useRef(false);
  const emergencyGeneration = useRef(0);
  const emergencyStatusActive = useRef(false);
  const hotkeyStatusErrorActive = useRef(false);
  const gamepadStatusErrorActive = useRef(false);
  const triggerHealthErrorActive = useRef(false);

  const gamepads = gamepadStatus.devices;
  const recordCapability = useMemo(
    () => recordingAvailability(platformCapabilities),
    [platformCapabilities],
  );
  const runCapability = useMemo(
    () => playbackAvailability(platformCapabilities),
    [platformCapabilities],
  );
  const targetCapability = useMemo(
    () => targetAvailability(platformCapabilities),
    [platformCapabilities],
  );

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

  const selectedInactive = useMemo(
    () => inactiveSchemaV2.find((item) => item.storageKey === selectedInactiveKey) ?? null,
    [inactiveSchemaV2, selectedInactiveKey],
  );
  const selected = useMemo(() => {
    if (selectedInactive) return null;
    return macros.find((item) => item.id === selectedId) ?? macros[0] ?? null;
  }, [macros, selectedId, selectedInactive]);
  const recoveredTargetUnsafe = Boolean(selected && recoveryTargetRequired.has(selected.id));

  useEffect(() => {
    if (!workspaceHydrated) return;
    for (const id of [...appliedRecovery.current]) {
      if (recovery.active.has(id)) continue;
      const sourceId = id.slice(id.indexOf(":") + 1);
      const source = storedProfiles.current.get(sourceId);
      appliedRecovery.current.delete(id);
      if (source) setMacros((items) => items.map((macro) => macro.id === sourceId
        ? id.startsWith("timeline:") ? { ...macro, steps: structuredClone(source.steps) } : { ...macro, ...editorConfiguration(source) } : macro));
      if (![...recovery.active.values()].some((item) => item.entry.sourceId === sourceId && item.restored && !item.conflict)) {
        setRecoveryTargetRequired((current) => { const next = new Set(current); next.delete(sourceId); return next; });
      }
    }
    for (const { entry, restored, conflict } of recovery.active.values()) {
      if (entry.kind === "visual" && entry.draft.plan.key.platform === "windows" && restored && !conflict && !restoredVisualTargets.current.has(entry.id)) {
        restoredVisualTargets.current.add(entry.id);
        setRecoveryTargetRequired((current) => new Set([...current, entry.sourceId]));
      }
      if ((entry.kind !== "configuration" && entry.kind !== "timeline") || !restored || conflict || appliedRecovery.current.has(entry.id)) continue;
      const source = storedProfiles.current.get(entry.sourceId);
      if (!source || recoverySourceRevision(source) !== entry.sourceRevision) continue;
      appliedRecovery.current.add(entry.id);
      setMacros((items) => items.map((macro) => macro.id === source.id ? entry.kind === "configuration" ? { ...macro, ...structuredClone(entry.draft) } : { ...macro, steps: structuredClone(entry.draft) } : macro));
      setRecoveryTargetRequired((current) => new Set([...current, source.id]));
      setSelectedInactiveKey(null); setSelectedId(source.id);
    }
  }, [recovery.active, workspaceHydrated]);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    window.localStorage.setItem("auto-macro-clicker-theme", theme);
  }, [theme]);

  useEffect(() => {
    setSelectedStepIds(new Set());
    setStepEditor(null);
    setStepDraft(null);
    setStepEditorError(null);
    setStepQuery("");
    setActiveInsertionIndex(null);
    setTimelineHistory(createEditorHistory<InputStep[]>());
  }, [selected?.id]);

  // Keep editor drafts in the app-owned session when a workspace is switched.
  useEffect(() => {
    if (!selected || selected.id !== stepEditorSourceId.current || !stepDraft || !stepEditor) return;
    const source = storedProfiles.current.get(selected.id);
    if (!source) return;
    if (stepEditor.mode === "edit" && JSON.stringify(source.steps.find((step) => step.id === stepDraft.id)) === JSON.stringify(stepDraft)) {
      removeRecovery(`step:${selected.id}`); return;
    }
    captureRecovery({ id: `step:${selected.id}`, kind: "step", sourceId: selected.id, sourceRevision: recoverySourceRevision(source),
      label: source.name, draft: { step: stepDraft, editor: stepEditor } });
  }, [selected, stepDraft, stepEditor, captureRecovery, removeRecovery]);

  useEffect(() => {
    if (!selected || !workspaceHydrated) return;
    const item = recovery.active.get(`step:${selected.id}`);
    if (!item && restoredStepIds.current.delete(selected.id)) {
      stepEditorSourceId.current = null;
      setStepDraft(null); setStepEditor(null);
      if (![...recovery.active.values()].some((draft) => draft.entry.sourceId === selected.id && draft.restored && !draft.conflict)) {
        setRecoveryTargetRequired((current) => { const next = new Set(current); next.delete(selected.id); return next; });
      }
      return;
    }
    if (stepEditor) return;
    if (item?.entry.kind !== "step" || item.conflict) return;
    const source = storedProfiles.current.get(selected.id);
    if (!source || recoverySourceRevision(source) !== item.entry.sourceRevision) return;
    stepEditorSourceId.current = selected.id;
    if (item.restored && !restoredStepIds.current.has(selected.id)) {
      restoredStepIds.current.add(selected.id);
      setRecoveryTargetRequired((current) => new Set([...current, selected.id]));
      return;
    }
    if (recoveryTargetRequired.has(selected.id)) return;
    setStepDraft(structuredClone(item.entry.draft.step)); setStepEditor(item.entry.draft.editor);
  }, [selected?.id, workspaceHydrated, recovery.active, recoveryTargetRequired]);

  useEffect(() => {
    setActiveInsertionIndex((current) =>
      current !== null && current <= (selected?.steps.length ?? 0) ? current : null,
    );
    setSelectedStepIds((current) => {
      const available = new Set(selected?.steps.map((step) => step.id) ?? []);
      return new Set([...current].filter((id) => available.has(id)));
    });
  }, [selected?.steps]);

  const libraryEntries = useMemo(() => organizeLibrary([
    ...macros.map((macro) => ({ kind: "active" as const, profile: macro, key: libraryEntryKey({ kind: "active", id: macro.id }), name: macro.name,
      searchText: `${triggerLabel(macro.trigger)} ${targetLabel(macro.target)}`, updatedAt: macro.updatedAt, stepCount: macro.steps.length })),
    ...inactiveSchemaV2.map((macro) => ({ kind: "inactive" as const, profile: macro, key: libraryEntryKey({ kind: "inactive", storageKey: macro.storageKey }), name: macro.name,
      searchText: `${macro.platform} ${macro.reason}` })),
  ], library.metadata, { query, sort: librarySort, favoritesOnly }), [macros, inactiveSchemaV2, query, library.metadata, librarySort, favoritesOnly]);
  const selectedLibraryKey = selectedInactive
    ? libraryEntryKey({ kind: "inactive", storageKey: selectedInactive.storageKey })
    : selected ? libraryEntryKey({ kind: "active", id: selected.id }) : null;

  const setSelectedMacro = useCallback((next: MacroProfile) => {
    storedProfiles.current.set(next.id, structuredClone(next));
    removeRecovery(`configuration:${next.id}`);
    removeRecovery(`timeline:${next.id}`);
    setMacros((items) => {
      const exists = items.some((item) => item.id === next.id);
      if (!exists) return [next, ...items];
      return items.map((item) => (item.id === next.id ? next : item));
    });
    setSelectedInactiveKey(null);
    setSelectedId(next.id);
  }, [removeRecovery]);

  const patchSelected = useCallback(
    (updater: (macro: MacroProfile) => MacroProfile) => {
      if (!selected) return;
      const next = { ...updater(selected), updatedAt: new Date().toISOString() };
      const source = storedProfiles.current.get(selected.id);
      const recoverable = source && recoverableConfiguration(next, source);
      if (source && recoverable && JSON.stringify(editorConfiguration(source)) !== JSON.stringify(recoverable)) {
        captureRecovery({ id: `configuration:${selected.id}`, kind: "configuration", sourceId: selected.id, sourceRevision: recoverySourceRevision(source), label: source.name, draft: recoverable });
      } else removeRecovery(`configuration:${selected.id}`);
      if (source && JSON.stringify(source.steps) !== JSON.stringify(next.steps)) {
        captureRecovery({ id: `timeline:${selected.id}`, kind: "timeline", sourceId: selected.id, sourceRevision: recoverySourceRevision(source), label: source.name, draft: next.steps });
      } else removeRecovery(`timeline:${selected.id}`);
      setMacros((items) =>
        items.map((item) =>
          item.id === selected.id
            ? next
            : item,
        ),
      );
    },
    [selected, captureRecovery, removeRecovery],
  );

  const applyPlatformCapabilities = useCallback((snapshot: PlatformCapabilitySnapshot) => {
    if (snapshot.revision < capabilityRevision.current) return;
    capabilityRevision.current = snapshot.revision;
    setPlatformCapabilities(snapshot);
  }, []);

  // The ref also keeps answered requests that are still waiting for a grant. Only
  // unanswered ones are shown as pending, so change just the named capabilities.
  const showCapabilityPending = useCallback((capabilities: CapabilityRequestKind[], pending: boolean) => {
    setPendingCapabilityState((current) => {
      const next = new Set(current);
      for (const capability of capabilities) {
        if (pending) next.add(capability);
        else next.delete(capability);
      }
      return next;
    });
  }, []);

  const requestCapability = useCallback(
    async (capability: CapabilityRequestKind) => {
      pendingCapabilityRequests.current.add(capability);
      showCapabilityPending([capability], true);
      let snapshot: PlatformCapabilitySnapshot;
      try {
        snapshot = await requestPlatformCapability(capability, capabilityRevision.current);
      } catch (error) {
        pendingCapabilityRequests.current.delete(capability);
        showCapabilityPending([capability], false);
        throw error;
      }
      applyPlatformCapabilities(snapshot);
      showCapabilityPending([capability], false);
      const authoritative = snapshot[capability];
      if (authoritative.state === "available") {
        pendingCapabilityRequests.current.delete(capability);
        showStatus("Native access is available.");
      } else if (authoritative.state === "error") {
        pendingCapabilityRequests.current.delete(capability);
        showError(authoritative.detail ?? "The native permission request failed.");
      } else {
        showStatus(
          authoritative.detail ??
            "Access was requested. Native work remains disabled until preflight reports available.",
        );
      }
      return snapshot;
    },
    [applyPlatformCapabilities, showCapabilityPending, showError, showStatus],
  );

  const refreshTargets = useCallback(async () => {
    const next = await invoke<TargetWindow[]>("list_targets");
    setTargets(next);
    showStatus("Targets refreshed");
  }, [showStatus]);

  const openCapabilitySettings = useCallback(
    async (capability: CapabilityRequestKind) => {
      await openCapabilitySettingsRemediation(capability, openPlatformCapabilitySettings);
      showStatus(
        capability === "recording"
          ? "Opened Input Monitoring settings. Restart Auto Macro Clicker if macOS still reports access unavailable after the change."
          : "Opened Accessibility settings. Access is rechecked automatically; restart Auto Macro Clicker if macOS still reports it unavailable.",
      );
    },
    [showStatus],
  );

  const retryNativeStatus = useCallback(async () => {
    setNativeStatusPending(true);
    try {
      const snapshot = await retryInputCleanup(capabilityRevision.current);
      applyPlatformCapabilities(snapshot);
      showStatus("Native cleanup verified.");
    } catch (error) {
      showError(error);
    } finally {
      setNativeStatusPending(false);
    }
  }, [applyPlatformCapabilities, showError, showStatus, markConflict]);

  const load = useCallback(async () => {
    const loadRevision = ++workspaceLoadRevision.current;
    setWorkspaceHydrated(false);
    const playbackVersionBeforeLoad = playbackEventVersion.current;
    const recordingVersionBeforeLoad = recordingMutationVersion.current;
    const emergencyVersionBeforeLoad = emergencyEventVersion.current;
    const [
      capabilityLoad,
      loadedMacros,
      loadedInactiveSchemaV2,
      loadedGamepadStatus,
      loadedHotkeyStatuses,
      loadedPlayback,
      loadedRecording,
      loadedEmergencyHotkey,
      loadedTriggerHealth,
      loadedSchemaV2Upgrade,
      loadedFinalCandidateGate,
    ] = await Promise.all([
      getPlatformCapabilities().then(async (capabilities) => {
        try {
          const targets = await invoke<TargetWindow[]>("list_targets");
          return { capabilities, targets, targetError: null };
        } catch (error) {
          return { capabilities, targets: [], targetError: errorMessage(error) };
        }
      }),
      invoke<MacroProfile[]>("list_macros"),
      Promise.all([listInactiveSchemaV2(), listInactiveSchemaV1()]).then(([v2, v1]) => [...v2, ...v1]),
      invoke<GamepadStatus>("gamepad_status"),
      invoke<HotkeyRegistrationStatus[]>("list_hotkey_statuses"),
      invoke<PlaybackStatus>("playback_status"),
      invoke<RecordingStatus>("recording_status"),
      invoke<EmergencyStopHotkeyStatus>("emergency_stop_hotkey"),
      invoke<TriggerHealthStatus>("trigger_health_status"),
      invoke<SchemaV2UpgradeStatus>("schema_v2_upgrade_status"),
      getFinalCandidateGateState(),
    ]);
    if (loadRevision !== workspaceLoadRevision.current) {
      return { inactiveSchemaV2: loadedInactiveSchemaV2 };
    }
    const loadedPlatformCapabilities = capabilityLoad.capabilities;
    const loadedTargets = capabilityLoad.targets;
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
    storedProfiles.current = new Map(loadedMacros.map((macro) => [macro.id, structuredClone(macro)]));
    const carried = hydratedMacros.map((macro) => {
      const item = recoveryActiveRef.current.get(`configuration:${macro.id}`);
      if (item?.entry.kind !== "configuration" || item.conflict) return macro;
      if (item.entry.sourceRevision !== recoverySourceRevision(macro)) {
        markConflict(item.entry.id, "The stored source macro changed while the workspace reloaded.");
        return macro;
      }
      return { ...macro, ...structuredClone(item.entry.draft) };
    });
    const carriedWithTimeline = carried.map((macro) => {
      const item = recoveryActiveRef.current.get(`timeline:${macro.id}`);
      const source = loadedMacros.find((source) => source.id === macro.id);
      if (item?.entry.kind !== "timeline" || item.conflict || !source) return macro;
      if (item.entry.sourceRevision !== recoverySourceRevision(source)) { markConflict(item.entry.id, "The stored source timeline changed while the workspace reloaded."); return macro; }
      return { ...macro, steps: structuredClone(item.entry.draft) };
    });
    for (const item of recoveryActiveRef.current.values()) {
      if ((item.entry.kind === "configuration" || item.entry.kind === "timeline" || item.entry.kind === "step") && !loadedMacros.some((macro) => macro.id === item.entry.sourceId)) markConflict(item.entry.id, "The stored source macro was deleted.");
    }
    setMacros(carriedWithTimeline);
    setTimelineHistory(createEditorHistory<InputStep[]>());
    setInactiveSchemaV2(loadedInactiveSchemaV2);
    setSelectedInactiveKey((current) =>
      current && loadedInactiveSchemaV2.some((macro) => macro.storageKey === current)
        ? current
        : hydratedMacros.length === 0
          ? (loadedInactiveSchemaV2[0]?.storageKey ?? null)
          : null,
    );
    setSelectedId(
      (current) =>
        recordingMacro?.id ??
        (current && hydratedMacros.some((macro) => macro.id === current)
          ? current
          : hydratedMacros[0]?.id ?? null),
    );
    setTargets(loadedTargets);
    applyPlatformCapabilities(loadedPlatformCapabilities);
    setFinalCandidateGate(loadedFinalCandidateGate);
    setSchemaV2Upgrade(loadedSchemaV2Upgrade);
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
      setRecordingInterruptedReason(
        loadedRecording.active ? (loadedRecording.interruptedReason ?? null) : null,
      );
      setRecordingEdit(loadedRecording.edit ?? { kind: "replaceAll" });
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
    setWorkspaceHydrated(true);
    if (capabilityLoad.targetError && statusKindRef.current !== "error") {
      showError(`Target discovery failed: ${capabilityLoad.targetError}`);
    }
    return { inactiveSchemaV2: loadedInactiveSchemaV2 };
  }, [applyPlatformCapabilities, showError, showStatus]);

  useEffect(() => {
    if (!workspaceHydrated || rendererReadyReported.current) return;
    const frame = window.requestAnimationFrame(() => {
      if (rendererReadyReported.current) return;
      rendererReadyReported.current = true;
      reportRendererReady().catch(showError);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [showError, workspaceHydrated]);

  useEffect(() => {
    let disposed = false;
    const unlisteners: Array<() => void> = [];

    Promise.all([
      listen<RecordingEvent>("recording:event", (event) => {
        if (event.payload.sessionId === recordingSessionRef.current) {
          queueRecordedStep(event.payload.step);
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
        if (event.payload.state === "stopping" || event.payload.state === "idle") {
          getPlatformCapabilities(capabilityRevision.current)
            .then(applyPlatformCapabilities)
            .catch(showError);
        }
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
            ...(event.payload.triggerRun === undefined ? {} : { triggerRun: event.payload.triggerRun }),
          });
        } catch (error) {
          // The schedule notice reports this until a scheduled run starts.
          if (event.payload.source === "schedule") return;
          showError(error);
        }
      }),
      listen<EmergencyStopStatus>("emergency-stop:fired", (event) => {
        emergencyEventVersion.current += 1;
        emergencyGeneration.current = Math.max(
          emergencyGeneration.current,
          event.payload.generation,
        );
        setEmergencyHotkey((current) => ({
          ...current,
          generation: Math.max(current.generation, event.payload.generation),
        }));
        playbackStartVersion.current += 1;
        recordingMutationVersion.current += 1;
        setPlaybackPending(false);
        setRecording(false);
        setRecordingInterruptedReason(null);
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
      listen<PlatformSafetyStopStatus>("platform-safety-stop:fired", (event) => {
        emergencyEventVersion.current += 1;
        emergencyGeneration.current = Math.max(
          emergencyGeneration.current,
          event.payload.generation,
        );
        setEmergencyHotkey((current) => ({
          ...current,
          generation: Math.max(current.generation, event.payload.generation),
        }));
        playbackEventVersion.current += 1;
        playbackStartVersion.current += 1;
        recordingMutationVersion.current += 1;
        setPlayback(event.payload.playback);
        setPlaybackPending(false);
        setRecordingPending(false);
        if (event.payload.recordingDraftRetained) {
          setRecording(true);
          setRecordingInterruptedReason(event.payload.reason);
          // The stop can add steps that were never previewed, so show the
          // draft that will really be saved.
          const session = recordingSessionRef.current;
          invoke<RecordingStatus>("recording_status")
            .then((latest) => {
              if (latest.active && session && latest.sessionId === session && recordingSessionRef.current === session) {
                setRecordedPreview(latest.steps ?? []);
              }
            })
            .catch(showError);
        } else if (event.payload.recordingStopped) {
          setRecording(false);
          setRecordingInterruptedReason(null);
          recordingMacroRef.current = null;
          recordingSessionRef.current = null;
          recordingPreviewBuffer.current.clear();
          setRecordedPreview([]);
        }
        emergencyStatusActive.current = false;
        showError(
          event.payload.triggerRestorationError
            ? `Native safety stop: ${event.payload.reason}. ${event.payload.triggerRestorationError}`
            : `Native safety stop: ${event.payload.reason}`,
        );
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
        getPlatformCapabilities(capabilityRevision.current)
          .then(applyPlatformCapabilities)
          .catch(showError);
      }),
      listen<PlatformCapabilitySnapshot>("platform-capabilities:changed", (event) => {
        const snapshot = parsePlatformCapabilitySnapshot(
          event.payload,
          capabilityRevision.current,
        );
        const granted = [...pendingCapabilityRequests.current].filter(
          (capability) => snapshot[capability].state === "available",
        );
        for (const capability of granted) {
          pendingCapabilityRequests.current.delete(capability);
        }
        if (granted.length > 0) {
          showCapabilityPending(granted, false);
        }
        applyPlatformCapabilities(snapshot);
        if (granted.length > 0) {
          showStatus(
            `${granted.map((capability) =>
              capability === "recording"
                ? "Recording"
                : capability === "inputPosting"
                  ? "Input posting"
                  : "Target control"
            ).join(" and ")} access is available.`,
          );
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
  }, [applyPlatformCapabilities, load, showError, showStatus]);

  const persistProfileCommand = useCallback(
    async (command: "save_macro" | "bind_trigger" | "unbind_trigger", macro: MacroProfile, message: string) => {
      if (bundleBusyRef.current) throw new Error("Wait for the complete bundle operation to finish.");
      if (recoveryTargetRequired.has(macro.id)) throw new Error("Explicitly reselect a target before saving or binding a recovered draft.");
      if (stepMutationPending.current) throw new Error("Wait for the current macro change to finish.");
      stepMutationPending.current = true;
      setStepSavePending(true);
      try {
        const saved = await invoke<MacroProfile>(command, { macroProfile: macro });
        setSelectedMacro(saved);
        showStatus(message);
        return saved;
      } catch (error) {
        showError(error);
        throw error;
      } finally {
        stepMutationPending.current = false;
        setStepSavePending(false);
      }
    },
    [setSelectedMacro, showError, showStatus, recoveryTargetRequired],
  );
  const persistMacro = (macro: MacroProfile) => persistProfileCommand("save_macro", macro, "Saved");

  const createMacosMacro = async () => {
    if (bundleBusyRef.current || stepMutationPending.current) return;
    stepMutationPending.current = true;
    setStepSavePending(true);
    try {
      const count = inactiveSchemaV2.filter((macro) => macro.platform === "macos").length;
      const profile = createEmptyMacosMacro(`Macro ${count + 1}`);
      const { id } = await importSchemaV2(JSON.stringify(profile));
      const loaded = await load();
      setSelectedId(null);
      setSelectedInactiveKey(loaded.inactiveSchemaV2.find((macro) => macro.id === id)?.storageKey ?? null);
      showStatus(`${profile.name} created. Choose a window, then record.`);
    } catch (error) {
      showError(error);
    } finally {
      stepMutationPending.current = false;
      setStepSavePending(false);
    }
  };

  const macosMacroSaved = (previousKey: string, summary: InactiveSchemaV2MacroSummary) => {
    library.moveMetadata(
      libraryEntryKey({ kind: "inactive", storageKey: previousKey }),
      libraryEntryKey({ kind: "inactive", storageKey: summary.storageKey }),
    );
    setInactiveSchemaV2((items) => items.map((item) => item.storageKey === previousKey ? summary : item));
    setSelectedInactiveKey((current) => current === previousKey ? summary.storageKey : current);
  };

  const deleteSelectedMacosMacro = async () => {
    if (!selectedInactive || bundleBusyRef.current || stepMutationPending.current) return;
    const { id, name, storageKey } = selectedInactive;
    if (!window.confirm(`Delete the macro "${name}"? This cannot be undone.`)) return;
    stepMutationPending.current = true;
    setStepSavePending(true);
    try {
      const { warning } = await deleteMacosMacro(storageKey);
      library.removeMetadata(libraryEntryKey({ kind: "inactive", storageKey }));
      setInactiveSchemaV2((items) => items.filter((item) => item.storageKey !== storageKey));
      setSelectedInactiveKey(null);
      removeRecovery(`macos:${storageKey}`);
      removeRecovery(`visual:macos:${id}`);
      if (warning) showError(warning);
      else showStatus("Deleted");
    } catch (error) {
      showError(error);
    } finally {
      stepMutationPending.current = false;
      setStepSavePending(false);
    }
  };

  const createMacro = async () => {
    if (platformCapabilities.platform === "macos") {
      await createMacosMacro();
      return;
    }
    const saved = await persistMacro(createEmptyMacro(`Macro ${macros.length + 1}`));
    setSelectedInactiveKey(null);
    setSelectedId(saved.id);
  };

  const createClicker = async (clicker: SimpleClicker) => {
    const saved = await persistMacro(applySimpleClicker(createEmptyMacro(`Clicker ${macros.length + 1}`), clicker));
    setSelectedInactiveKey(null);
    setSelectedId(saved.id);
  };

  const updateClicker = async (clicker: SimpleClicker) => {
    if (!selected) return;
    await persistMacro(applySimpleClicker(selected, clicker));
    // Undo restores only steps. Old steps with new run settings could click the wrong place.
    setTimelineHistory(createEditorHistory<InputStep[]>());
  };

  const deleteSelected = async () => {
    if (!selected || stepMutationPending.current) return;
    if (!window.confirm(`Delete the macro "${selected.name}"? This cannot be undone.`)) return;
    stepMutationPending.current = true;
    setStepSavePending(true);
    try {
      const result = await invoke<DeleteMacroResult>("delete_macro", { id: selected.id });
      setMacros((items) => items.filter((item) => item.id !== selected.id));
      setSelectedId(null);
      if (result.warning) showError(result.warning);
      else showStatus("Deleted");
    } catch (error) { showError(error); }
    finally {
      stepMutationPending.current = false;
      setStepSavePending(false);
    }
  };

  const duplicateMacro = async () => {
    if (!selected || recoveredTargetUnsafe || stepMutationPending.current || macroEditingLocked || playback.state !== "idle") return;
    stepMutationPending.current = true;
    setStepSavePending(true);
    let copiedConditionsKey: { platform: "windows"; macroId: string } | null = null;
    try {
      const duplicate = structuredClone(selected);
      const now = new Date().toISOString();
      duplicate.id = crypto.randomUUID();
      duplicate.name = `${selected.name} copy`;
      duplicate.trigger = { kind: "manual" };
      duplicate.createdAt = now;
      duplicate.updatedAt = now;
      // Save references first: a visible duplicate must never lack its saved visual guards.
      const plan = parseVisualPlan(await invoke("get_visual_conditions", { key: { platform: "windows", macroId: selected.id } }));
      if (plan.key.platform !== "windows" || plan.key.macroId !== selected.id) throw new Error("Visual-condition key mismatch.");
      await invoke("save_visual_conditions", { plan: storedVisualPlan({ ...plan, key: { platform: "windows", macroId: duplicate.id } }) });
      copiedConditionsKey = { platform: "windows", macroId: duplicate.id };
      const saved = await invoke<MacroProfile>("save_macro", { macroProfile: duplicate });
      setSelectedMacro(saved);
      showStatus("Macro duplicated with saved visual conditions; trigger is manual. Unsaved condition drafts are not copied.");
    } catch (error) {
      if (copiedConditionsKey) {
        try { await invoke("save_visual_conditions", { plan: { schemaVersion: 1, key: copiedConditionsKey, rules: [] } }); }
        catch (cleanupError) { showError(`${errorMessage(error)} Unused copied visual references could not be removed: ${errorMessage(cleanupError)}`); return; }
      }
      showError(error);
    } finally {
      stepMutationPending.current = false;
      setStepSavePending(false);
    }
  };

  const toggleRecording = async (requestedEdit: RecordingEdit = { kind: "replaceAll" }) => {
    if (bundleBusyRef.current && !recording) return;
    if (recoveredTargetUnsafe) { showError("Explicitly reselect a target before recording a recovered draft."); return; }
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
          recordingEdit: requestedEdit,
        });
        if (recordingMutationVersion.current !== mutation) return;
        recordingMacroRef.current = started.macroProfile ?? recordingMacro;
        recordingSessionRef.current = started.sessionId ?? null;
        const bufferedPreview = started.sessionId
          ? (recordingPreviewBuffer.current.get(started.sessionId) ?? [])
          : [];
        recordingPreviewBuffer.current.clear();
        setRecordedPreview(mergeRecordingSteps(started.steps ?? [], bufferedPreview));
        setRecordingEdit(started.edit ?? requestedEdit);
        setRecording(true);
        setRecordingInterruptedReason(null);
        showStatus("Recording");
        return;
      }

      const recordingMacro = recordingMacroRef.current;
      if (!recordingMacro) {
        throw new Error("recording destination is unavailable; discard the recording");
      }
      const expectedRecordingSessionId = recordingSessionRef.current;
      if (!expectedRecordingSessionId) {
        throw new Error("recording session is unavailable; discard the recording");
      }
      const saved = await invoke<MacroProfile>("finish_recording", {
        expectedEmergencyGeneration: emergencyGeneration.current,
        expectedRecordingSessionId,
      });
      setTimelineHistory((history) => pushEditorHistory(history, recordingMacro.steps, saved.steps, "Apply recorded input"));
      setSelectedMacro(saved);
      if (recordingMutationVersion.current !== mutation) return;
      setRecording(false);
      setRecordingInterruptedReason(null);
      recordingMacroRef.current = null;
      recordingSessionRef.current = null;
      recordingPreviewBuffer.current.clear();
      setRecordedPreview([]);
      showStatus(
        recordingInterruptedReason
          ? `Saved the first ${recordedPreview.length} events. Recording stopped early: ${recordingInterruptedReason}`
          : `Recorded ${recordedPreview.length} events`,
      );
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
        setRecordingInterruptedReason(null);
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

  const recordOrRequestAccess = async (
    requestedEdit: RecordingEdit = { kind: "replaceAll" },
  ) => {
    if (!recording && !recordCapability.available) {
      if (
        recordCapability.request &&
        !platformCapabilities.requestAttempts[recordCapability.request]
      ) {
        await requestCapability(recordCapability.request);
      } else {
        showError(recordCapability.reason ?? "Recording is unavailable.");
      }
      return;
    }
    await toggleRecording(requestedEdit);
  };

  const discardRecording = async () => {
    const mutation = ++recordingMutationVersion.current;
    setRecordingPending(true);
    try {
      await invoke("discard_recording");
      if (recordingMutationVersion.current !== mutation) return;
      setRecording(false);
      setRecordingInterruptedReason(null);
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
        setRecordingInterruptedReason(null);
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
    if (bundleBusyRef.current) throw new Error("Wait for the complete bundle operation to finish.");
    if (recoveredTargetUnsafe) throw new Error("Explicitly reselect a target before running a recovered draft.");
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

  const playOrRequestAccess = async () => {
    if (!runCapability.available) {
      let snapshot = platformCapabilities;
      let requested = false;
      for (const capability of ["inputPosting", "targetControl"] as const) {
        if (
          snapshot[capability].state === "notGranted" &&
          !snapshot.requestAttempts[capability]
        ) {
          snapshot = await requestCapability(capability);
          requested = true;
        }
      }
      if (!requested) {
        showError(runCapability.reason ?? "Playback is unavailable.");
      }
      return;
    }
    await playSelected();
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
      playback: withPlayback(macro.playback, patch),
    }));
  };

  const updateTrigger = (trigger: TriggerSpec) => {
    patchSelected((macro) => ({ ...macro, trigger }));
  };

  const bindTrigger = async () => {
    if (!selected) return;
    try {
      await persistProfileCommand("bind_trigger", selected, "Trigger bound");
    } catch (error) {
      showError(error);
    }
  };

  const unbindTrigger = async () => {
    if (!selected) return;
    try {
      await persistProfileCommand("unbind_trigger", selected, "Trigger cleared");
    } catch (error) {
      showError(error);
    }
  };

  const updateTarget = (value: string) => {
    let target: TargetSpec = { kind: "global" };
    if (value !== "global") {
      const targetWindow = targets.find((item) => targetWindowValue(item) === value);
      if (targetWindow && isWindowsTargetWindow(targetWindow)) {
        target = { kind: "window", ...targetWindow };
      }
    }
    patchSelected((macro) => ({ ...macro, target }));
    if (selected) setRecoveryTargetRequired((current) => { const next = new Set(current); next.delete(selected.id); return next; });
  };

  const updateStep = (stepId: string, patch: Partial<InputStep>) => {
    if (!selected || stepMutationPending.current || macroEditingLocked) return;
    const steps = syncLoopEnabled(selected.steps.map((step) =>
        step.id === stepId ? ({ ...step, ...patch } as InputStep) : step,
    ), stepId);
    setTimelineHistory((history) => pushEditorHistory(history, selected.steps, steps, "Edit step"));
    patchSelected((macro) => ({ ...macro, steps }));
  };

  const commitSteps = async (steps: InputStep[], successMessage: string, historyAction?: "undo" | "redo"): Promise<boolean> => {
    if (recoveredTargetUnsafe) { showError("Explicitly reselect a target before saving recovered changes."); return false; }
    if (!selected || stepMutationPending.current || macroEditingLocked || playbackPending || playback.state !== "idle") return false;
    stepMutationPending.current = true;
    setStepSavePending(true);
    setStepEditorError(null);
    try {
      const saved = await invoke<MacroProfile>("save_macro", {
        macroProfile: { ...selected, steps, updatedAt: new Date().toISOString() },
      });
      setTimelineHistory((history) => historyAction === "undo" ? commitUndo(history)
        : historyAction === "redo" ? commitRedo(history)
        : pushEditorHistory(history, selected.steps, saved.steps, successMessage));
      setSelectedMacro(saved);
      showStatus(successMessage);
      return true;
    } catch (error) {
      const message = errorMessage(error);
      setStepEditorError(`${message} Your original timeline is unchanged; retry when ready.`);
      showError(error);
      return false;
    } finally {
      stepMutationPending.current = false;
      setStepSavePending(false);
    }
  };

  const undoTimeline = () => {
    const entry = peekUndo(timelineHistory);
    if (entry) void commitSteps(entry.snapshot, "Timeline edit undone", "undo");
  };
  const redoTimeline = () => {
    const entry = peekRedo(timelineHistory);
    if (entry) void commitSteps(entry.snapshot, "Timeline edit redone", "redo");
  };
  const copyInput = () => {
    if (!selected) return;
    try {
      setInputClipboard(copySelectedInputSteps(selected.steps, selectedStepIds));
      showStatus("Input steps copied within this app session. Visual conditions are not copied.");
    } catch (error) { showError(error); }
  };
  const pasteInput = async () => {
    if (!selected) return;
    try {
      const indexes = selectedStepIndexes(selected.steps, selectedStepIds);
      const index = activeInsertionIndex ?? (indexes.length ? indexes[indexes.length - 1] + 1 : selected.steps.length);
      const result = pasteInputSteps(selected.steps, index, inputClipboard);
      if (await commitSteps(result.steps, "Input steps pasted")) setSelectedStepIds(new Set(result.selectedIds));
    } catch (error) { showError(error); }
  };
  const duplicateInput = async () => {
    if (!selected) return;
    try {
      const result = duplicateSelectedInputSteps(selected.steps, selectedStepIds);
      if (await commitSteps(result.steps, "Input steps duplicated")) setSelectedStepIds(new Set(result.selectedIds));
    } catch (error) { showError(error); }
  };

  const openStepEditor = (step: InputStep) => {
    stepEditorSourceId.current = selected?.id ?? null;
    setStepEditor({ mode: "edit", stepId: step.id });
    setStepDraft(structuredClone(step));
    setStepEditorError(null);
  };

  const openInsertEditor = (index: number, type: InputStepType = "wait") => {
    stepEditorSourceId.current = selected?.id ?? null;
    setActiveInsertionIndex(null);
    setStepEditor({ mode: "insert", index });
    setStepDraft(createInputStep(type));
    setStepEditorError(null);
  };

  const closeStepEditor = () => {
    if (selected) removeRecovery(`step:${selected.id}`);
    setStepEditor(null);
    setStepDraft(null);
    setStepEditorError(null);
  };

  useEffect(() => {
    if (!stepEditor) return;
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !stepSavePending) closeStepEditor();
    };
    window.addEventListener("keydown", closeOnEscape);
    return () => window.removeEventListener("keydown", closeOnEscape);
  }, [stepEditor, stepSavePending]);

  const saveStepDraft = async () => {
    if (!selected || !stepDraft || !stepEditor) return;
    const validation = validateInputStep(stepDraft);
    if (validation) {
      setStepEditorError(validation);
      return;
    }
    const steps = stepEditor.mode === "insert"
      ? insertInputSteps(selected.steps, stepEditor.index, [stepDraft, ...(stepDraft.type === "loopStart" ? [createLoopEnd()] : [])])
      : syncLoopEnabled(selected.steps.map((step) => step.id === stepEditor.stepId ? stepDraft : step), stepDraft.id);
    if (await commitSteps(steps, stepEditor.mode === "insert" ? "Step inserted" : "Step saved")) {
      setSelectedStepIds(new Set([stepDraft.id]));
      closeStepEditor();
    }
  };

  const toggleStepSelection = (stepId: string, selectedState: boolean) => {
    setSelectedStepIds((current) => {
      const next = new Set(current);
      if (selectedState) next.add(stepId);
      else next.delete(stepId);
      return next;
    });
  };

  const moveSelection = async (direction: "up" | "down") => {
    if (!selected) return;
    if (stepQuery.trim()) {
      setStepEditorError("Clear the step filter before reordering so the destination is unambiguous.");
      return;
    }
    try {
      const next = moveSelectedInputSteps(selected.steps, selectedStepIds, direction);
      if (next !== selected.steps) await commitSteps(next, `Selected steps moved ${direction}`);
    } catch (error) {
      setStepEditorError(errorMessage(error));
    }
  };

  const repeatSelection = async () => {
    if (!selected) return;
    try {
      const start = createInputStep("loopStart");
      if (await commitSteps(wrapInLoop(selected.steps, selectedStepIndexes(selected.steps, selectedStepIds), start), "Loop added")) openStepEditor(start);
    } catch (error) { showError(error); }
  };

  const deleteSteps = async (chosen: ReadonlySet<string>) => {
    if (!selected || chosen.size === 0) return;
    const ids = withLoopPartners(selected.steps, chosen);
    const label = ids.size > chosen.size ? "the selection with both ends of its loop (the steps inside stay)" : ids.size === 1 ? "this step" : `${ids.size} selected steps`;
    if (!window.confirm(`Delete ${label}? This saves immediately; Undo can restore it in this editing session.`)) return;
    const next = selected.steps.filter((step) => !ids.has(step.id));
    if (await commitSteps(next, ids.size === 1 ? "Step deleted" : `${ids.size} steps deleted`)) {
      setSelectedStepIds(new Set());
      if (stepEditor?.mode === "edit" && ids.has(stepEditor.stepId)) closeStepEditor();
    }
  };

  const startInsertRecording = (index: number) => {
    closeStepEditor();
    recordOrRequestAccess({ kind: "insert", index }).catch(showError);
  };

  const startRerecording = () => {
    if (!selected) return;
    const indexes = selectedStepIndexes(selected.steps, selectedStepIds);
    if (indexes.length === 0 || !indexesAreContiguous(indexes)) {
      setStepEditorError("Select one contiguous range to re-record.");
      return;
    }
    const range = new Set(indexes);
    if (loopProblem(selected.steps.filter((_, index) => !range.has(index)))) {
      setStepEditorError("The selection contains only one end of a loop. Select the whole loop, or only steps inside it.");
      return;
    }
    recordOrRequestAccess({
      kind: "replaceRange",
      start: indexes[0],
      end: indexes[indexes.length - 1] + 1,
    }).catch(showError);
  };

  const exportSelected = async () => {
    if (selectedInactive) {
      const raw = await (selectedInactive.schemaVersion === 1 ? exportInactiveSchemaV1 : exportInactiveSchemaV2)(selectedInactive.storageKey);
      downloadJson(
        raw,
        `${selectedInactive.name.replace(/[^a-z0-9]+/gi, "-").toLowerCase()}.macro.json`,
      );
      showStatus(`Inactive schema v${selectedInactive.schemaVersion} macro exported without rewriting it`);
      return;
    }
    if (selected) {
      downloadJson(
        JSON.stringify(selected, null, 2),
        `${selected.name.replace(/[^a-z0-9]+/gi, "-").toLowerCase()}.macro.json`,
      );
    }
  };

  const exportAllStored = async () => {
    const raw = await invoke<string>("export_stored_macros");
    downloadJson(raw, "auto-macro-clicker.macros.json");
    showStatus("All stored macros exported");
  };

  const exportSchemaV2Draft = (profile: InspectedSchemaV2MacroProfile) => {
    downloadJson(
      JSON.stringify(profile, null, 2),
      `${profile.name.replace(/[^a-z0-9]+/gi, "-").toLowerCase()}.draft.macro.json`,
    );
    showStatus("Draft exported");
  };

  const importMacro = async (file: File) => {
    const raw = await file.text();
    if (!raw.trimStart().startsWith("[")) {
      await importMacroProfile(raw);
      return;
    }
    // "Export all" writes a list. Import each entry on its own so that one
    // unsupported macro cannot block or alter the others.
    const entries = await splitMacroImport(raw);
    if (entries.length === 0) throw new Error("Import failed: the selected file contains no macros.");
    let imported = 0;
    const failures: string[] = [];
    // Keep other macro changes out until the whole list is done.
    setBundleBusy(true);
    try {
      for (const entry of entries) {
        try {
          if (entry.unreadable) throw new Error("it contains data this version does not support");
          await importMacroProfile(entry.raw, true);
          imported += 1;
        } catch (error) {
          failures.push(`${entry.name}: ${errorMessage(error)}`);
        }
      }
    } finally {
      setBundleBusy(false);
    }
    const summary = `Imported ${imported} of ${entries.length} macros`;
    // The list has no visual conditions, and the originals may still exist, so
    // a copy must not take over a trigger.
    const note = "Triggers are set to Manual, and visual conditions are not part of this file";
    if (failures.length) showError(`${summary}. Not imported: ${failures.join("; ")}. ${note}.`);
    else showStatus(`${summary}. ${note}.`);
  };

  const importMacroProfile = async (raw: string, resetTrigger = false) => {
    let inspection;
    try {
      inspection = await inspectMacroImport(raw);
    } catch (error) {
      try {
        JSON.parse(raw);
      } catch {
        throw new Error("Import failed: the selected file is not valid JSON.");
      }
      throw error;
    }
    if (inspection.schemaVersion === 2) {
      const summary = await importSchemaV2(raw);
      const loaded = await load();
      const inactive = loaded.inactiveSchemaV2.find((macro) => macro.id === summary.id);
      setSelectedId(null);
      setSelectedInactiveKey(inactive?.storageKey ?? null);
      showStatus(
        `${summary.name} imported as inactive schema v2 data; playback and editing remain disabled`,
      );
      return;
    }
    const imported = classifyImportedMacroJson(raw);
    if (imported.kind === "schemaV2") {
      throw new Error("Import classification changed while processing schema v2 JSON.");
    }
    // A file must not start sending input by itself.
    const scheduled = imported.profile.trigger.kind === "schedule";
    const saved = await persistMacro(
      resetTrigger || scheduled ? { ...imported.profile, trigger: { kind: "manual" } } : imported.profile,
    );
    if (scheduled && !resetTrigger) showStatus("Imported without its schedule. Set one under Trigger to turn it on.");
    // Import replaces the whole profile, not just the reversible step editor.
    setTimelineHistory(createEditorHistory<InputStep[]>());
    setSelectedInactiveKey(null);
    setSelectedId(saved.id);
  };

  const restorePreV2Backup = async () => {
    if (
      !window.confirm(
        "Restore the protected pre-v2 backup? This replaces the current macro store. Export current data first if you may need schema v2 entries later.",
      )
    ) {
      return;
    }

    setRestorePending(true);
    try {
      const result = await invoke<SchemaV2RestoreResult>("restore_pre_v2_backup");
      await load();
      if (result.triggerWarning) showError(result.message);
      else showStatus(result.message);
    } catch (error) {
      showError(error);
    } finally {
      setRestorePending(false);
    }
  };

  const timelineSteps = recording ? recordedPreview : selected?.steps ?? [];
  const stepLoops = useMemo(() => loopPlaces(timelineSteps), [timelineSteps]);
  const visibleStepEntries = timelineSteps
    .map((step, index) => ({ step, index }))
    .filter(({ step }) => recording || stepMatchesFilter(step, stepQuery));
  const selectedIndexes = selected ? selectedStepIndexes(selected.steps, selectedStepIds) : [];
  const selectionIsContiguous = selectedIndexes.length > 0 && indexesAreContiguous(selectedIndexes);
  const canMoveUp = selectionIsContiguous && selectedIndexes[0] > 0 && !stepQuery.trim();
  const canMoveDown = selectionIsContiguous &&
    selectedIndexes[selectedIndexes.length - 1] < (selected?.steps.length ?? 0) - 1 &&
    !stepQuery.trim();
  const macroEditingLocked =
    bundleBusy || !workspaceHydrated || recording || recordingPending || candidateRecordingBlocked || stepSavePending;
  const timelineEditingLocked = recoveredTargetUnsafe || macroEditingLocked || playbackPending || playback.state !== "idle";
  useEffect(() => {
    const onHistoryKey = (event: KeyboardEvent) => {
      const element = event.target;
      if (element instanceof HTMLElement && (element.closest("input, textarea, select, [contenteditable]"))) return;
      if (timelineEditingLocked || stepEditor || !selected || event.altKey || !(event.ctrlKey || event.metaKey)) return;
      if (event.key.toLowerCase() === "z") {
        if (!(event.shiftKey ? peekRedo(timelineHistory) : peekUndo(timelineHistory))) return;
        event.preventDefault();
        if (event.shiftKey) redoTimeline(); else undoTimeline();
      }
    };
    window.addEventListener("keydown", onHistoryKey);
    return () => window.removeEventListener("keydown", onHistoryKey);
  });
  const targetValue =
    selected?.target.kind === "window" ? String(selected.target.hwnd) : "global";
  const showWindowsTargetPolicy = platformCapabilities.platform === "windows";
  const targetPolicyDescription = showWindowsTargetPolicy ? "target-playback-policy" : undefined;
  const nextTheme: Theme = theme === "light" ? "dark" : theme === "dark" ? "oled" : "light";
  const nextThemeLabel = nextTheme === "oled" ? "OLED" : nextTheme;
  const capabilityIssues = [...new Set([
    recordCapability.reason,
    runCapability.reason,
    targetCapability.reason,
  ].filter((reason): reason is string => Boolean(reason)))];
  const nativeStates = nativeSafetyStates(platformCapabilities, pendingCapabilityState);
  const attemptedCapabilityRequest = Object.values(platformCapabilities.requestAttempts).some(
    Boolean,
  );
  const canRequestRecording = recordCapability.request !== null &&
    !platformCapabilities.requestAttempts[recordCapability.request];
  const canRequestRun = (["inputPosting", "targetControl"] as const).some(
    (capability) =>
      platformCapabilities[capability].state === "notGranted" &&
      !platformCapabilities.requestAttempts[capability],
  );
  const targetControlDisabled = macroEditingLocked || !targetCapability.available;
  const recordControlDisabled =
    recoveredTargetUnsafe ||
    candidateRecordingBlocked ||
    recordingPending ||
    playbackPending ||
    stepSavePending ||
    playback.state !== "idle" ||
    (!recording && !emergencyHotkey.registered && !canRequestRecording) ||
    (!recording && !recordCapability.available && !canRequestRecording) ||
    (!selected && recording);
  const runControlDisabled =
    recoveredTargetUnsafe ||
    candidateRecordingBlocked ||
    !selected ||
    timelineSteps.length === 0 ||
    playback.state !== "idle" ||
    recording ||
    recordingPending ||
    playbackPending ||
    stepSavePending ||
    (!emergencyHotkey.registered && !canRequestRun) ||
    (!runCapability.available && !canRequestRun);
  const targetControlDisabledReason = macroEditingLocked
    ? "Target selection is unavailable while the workspace is loading or recording."
    : targetCapability.reason ?? "Target control is unavailable.";
  const recordControlDisabledReason = recording
    ? "Recording is being finalized."
    : recordCapability.reason ?? "Record is unavailable in the current native state.";
  const runControlDisabledReason = runCapability.reason ??
    "Run requires a selected macro with steps while recording and playback are idle.";
  const capabilityRemediations: Array<{
    capability: CapabilityRequestKind;
    label: string;
  }> = [];
  if (
    platformCapabilities.recording.state === "notGranted" &&
    platformCapabilities.requestAttempts.recording
  ) {
    capabilityRemediations.push({ capability: "recording", label: "Input Monitoring" });
  }
  if (
    (platformCapabilities.inputPosting.state === "notGranted" &&
      platformCapabilities.requestAttempts.inputPosting) ||
    (platformCapabilities.targetControl.state === "notGranted" &&
      platformCapabilities.requestAttempts.targetControl)
  ) {
    capabilityRemediations.push({
      capability: platformCapabilities.requestAttempts.inputPosting
        ? "inputPosting"
        : "targetControl",
      label: "Accessibility",
    });
  }

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="brand-row">
          <div>
            <h1>Auto Macro Clicker</h1>
            <p>{platformProductLabel(platformCapabilities.platform)}</p>
          </div>
          <div className="brand-actions">
            <button
              className="icon-button"
              onClick={() => setTheme(nextTheme)}
              aria-label={`Use ${nextThemeLabel} theme`}
              title={`Use ${nextThemeLabel} theme`}
            >
              {theme === "light" && <Moon size={17} />}
              {theme === "dark" && <Circle size={16} fill="currentColor" />}
              {theme === "oled" && <Sun size={17} />}
            </button>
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
        </div>

        <label className="search-box">
          <Search size={16} />
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="Search macros"
          />
        </label>

        <LibraryControls sort={librarySort} onSortChange={setLibrarySort} favoritesOnly={favoritesOnly} onFavoritesOnlyChange={setFavoritesOnly} />
        <SessionRecoveryPanel disabled={macroEditingLocked || playback.state !== "idle" || candidateRecordingBlocked} />
        {library.error && <p className="field-error" role="alert">{library.error}</p>}
        <div className="macro-list" role="group" aria-label="Macro list" tabIndex={0}>
          {libraryEntries.map((entry) => {
            if (entry.kind === "active") {
              const macro = entry.profile;
              return (
            <button
              key={entry.key}
              className={`macro-item ${macro.id === selected?.id ? "selected" : ""}`}
              onClick={() => {
                setSelectedInactiveKey(null);
                setSelectedId(macro.id);
              }}
              disabled={macroEditingLocked}
            >
              <span className="macro-name">{library.getMetadata(entry.key).favorite ? "★ " : ""}{macro.name}</span>
              <span className="macro-meta">
                {macro.steps.length} steps · {triggerLabel(macro.trigger)}
              </span>
              {library.getMetadata(entry.key).tags.length > 0 && <span className="macro-meta">{library.getMetadata(entry.key).tags.join(" · ")}</span>}
            </button>
              );
            }
            const inactive = entry.profile;
            return (
            <button
              key={entry.key}
              className={`macro-item inactive ${
                inactive.storageKey === selectedInactive?.storageKey ? "selected" : ""
              }`}
              onClick={() => {
                setSelectedId(null);
                setSelectedInactiveKey(inactive.storageKey);
              }}
              disabled={macroEditingLocked || playback.state !== "idle"}
              aria-label={`${inactive.name}, inactive schema v${inactive.schemaVersion} ${inactive.platform} macro`}
            >
              <span className="macro-name">{library.getMetadata(entry.key).favorite ? "★ " : ""}{inactive.name}</span>
              <span className="macro-meta">
                Inactive · schema v{inactive.schemaVersion} · {inactive.platform}
              </span>
              {library.getMetadata(entry.key).tags.length > 0 && <span className="macro-meta">{library.getMetadata(entry.key).tags.join(" · ")}</span>}
            </button>
            );
          })}
          {libraryEntries.length === 0 && (
            <div className="empty-state">No macros match the current search.</div>
          )}
        </div>

        {selectedLibraryKey && <LibraryMetadataEditor key={selectedLibraryKey} entryKey={selectedLibraryKey}
          name={selected?.name ?? selectedInactive?.name ?? "Macro"}
          metadata={library.getMetadata(selectedLibraryKey)} disabled={macroEditingLocked}
          onFavoriteChange={(favorite) => library.setFavorite(selectedLibraryKey, favorite)}
          onTagsChange={(tags) => library.setTags(selectedLibraryKey, tags)} />}

        <SimpleClickerPanel macos={platformCapabilities.platform === "macos"} selected={selected} onCreate={createClicker} onUpdate={updateClicker}
          disabled={timelineEditingLocked || restorePending || Boolean(stepEditor)} />

        <MacroBundlePanel sources={[
          ...macros.map((macro) => { const key = libraryEntryKey({ kind: "active", id: macro.id }); return { key, name: macro.name, selection: { macroId: macro.id }, metadata: library.getMetadata(key) }; }),
          ...inactiveSchemaV2.map((macro) => { const key = libraryEntryKey({ kind: "inactive", storageKey: macro.storageKey }); return { key, name: macro.name, selection: { storageKey: macro.storageKey }, metadata: library.getMetadata(key) }; }),
        ]} selectedKey={selectedLibraryKey}
          disabled={!workspaceHydrated || recording || recordingPending || candidateRecordingBlocked || stepSavePending || playbackPending || playback.state !== "idle" || restorePending || Boolean(stepEditor)}
          disabledReason="Stop native work, close the step editor, and wait for configuration saves before using complete bundles."
          emergencyGeneration={emergencyHotkey.generation}
          onBusyChange={(busy) => { bundleBusyRef.current = busy; setBundleBusy(busy); }}
          onImported={async (result) => {
            await load();
            const entries = result.imported.flatMap((entry) => entry.metadata && (!entry.inactive || entry.storageKey)
              ? [{ key: libraryEntryKey(entry.inactive ? { kind: "inactive", storageKey: entry.storageKey! } : { kind: "active", id: entry.macroId }), metadata: entry.metadata }] : []);
            return entries.length ? library.importMetadata(entries) : null;
          }} />

        <div className="sidebar-actions">
          <button
            className="secondary-button"
            onClick={() => fileInputRef.current?.click()}
            disabled={macroEditingLocked || playback.state !== "idle"}
          >
            <Upload size={16} />
            Import
          </button>
          <button
            className="secondary-button"
            onClick={() => exportSelected().catch(showError)}
            disabled={!selected && !selectedInactive}
          >
            <Download size={16} />
            Export
          </button>
          <button
            className="secondary-button"
            onClick={() => exportAllStored().catch(showError)}
          >
            <Download size={16} />
            Export all
          </button>
          <input
            ref={fileInputRef}
            aria-label="Import macro JSON"
            className="hidden-input"
            type="file"
            accept="application/json,.json"
            disabled={macroEditingLocked || playback.state !== "idle"}
            onChange={(event) => {
              const file = event.target.files?.[0];
              if (file) importMacro(file).catch(showError);
              event.currentTarget.value = "";
            }}
          />
        </div>

        {schemaV2Upgrade && (schemaV2Upgrade.storeUsesV2 || schemaV2Upgrade.backupAvailable) && (
          <section className="storage-recovery" aria-labelledby="storage-recovery-heading">
            <div>
              <strong id="storage-recovery-heading">Schema v2 recovery</strong>
              <p>{schemaV2Upgrade.message}</p>
              {schemaV2Upgrade.backupAvailable && (
                <p className="storage-recovery-path" title={schemaV2Upgrade.backupPath}>
                  Backup: {schemaV2Upgrade.backupPath}
                </p>
              )}
            </div>
            {schemaV2Upgrade.backupAvailable && (
              <button
                className="secondary-button"
                onClick={() => restorePreV2Backup().catch(showError)}
                disabled={
                  restorePending || macroEditingLocked || playback.state !== "idle"
                }
              >
                <RefreshCw size={15} className={restorePending ? "spin" : undefined} />
                {restorePending ? "Restoring…" : "Restore pre-v2 backup"}
              </button>
            )}
          </section>
        )}
      </aside>

      <main className="workspace">
        <ScheduleNotice
          macros={macros}
          emergencyGeneration={emergencyHotkey.generation}
          onError={showError}
        />
        {selectedInactive?.schemaVersion === 1 ? (
          <InactiveSchemaV1Workspace summary={selectedInactive} issue={visibleIssue} disabled={bundleBusy} onExport={exportSelected} onError={showError} emergencyGeneration={emergencyHotkey.generation} />
        ) : selectedInactive ? (
          <InactiveSchemaV2Workspace
            externalBusy={bundleBusy || stepSavePending}
            issue={visibleIssue}
            summary={selectedInactive}
            targets={targets}
            capabilities={platformCapabilities}
            playback={playback}
            finalCandidateGate={finalCandidateGate}
            emergencyGeneration={emergencyHotkey.generation}
            onCandidateRecordingBlockedChange={setCandidateRecordingBlocked}
            onRefreshTargets={refreshTargets}
            onStopPlayback={stopPlayback}
            onExportUnchanged={exportSelected}
            onExportDraft={exportSchemaV2Draft}
            onSaved={macosMacroSaved}
            onDelete={deleteSelectedMacosMacro}
            onRetryNativeStatus={() => void retryNativeStatus()}
            pendingCapabilityRequests={pendingCapabilityState}
            onRequestCapability={requestCapability}
            onOpenCapabilitySettings={openCapabilitySettings}
            onStatus={showStatus}
            onError={showError}
          />
        ) : (
          <>
        <section className="main-panel">
          {recoveredTargetUnsafe && <div className="status-alert" role="status">
            Recovered unsaved draft. Stored data is unchanged. Explicitly reselect a target before Save, Record, Run, or trigger binding.
            <button className="secondary-button" disabled={macroEditingLocked} onClick={() => updateTarget("global")}>Use global target for recovered draft</button>
          </div>}
          <div className="toolbar">
            <div className="target-control">
              <Crosshair size={17} />
              <select
                aria-label="Target window"
                aria-describedby={[
                  targetPolicyDescription,
                  targetControlDisabled ? "target-control-disabled-reason" : undefined,
                ].filter(Boolean).join(" ") || undefined}
                value={targetValue}
                onChange={(event) => updateTarget(event.target.value)}
                disabled={targetControlDisabled}
              >
                <option value="global">Global target</option>
                {selected?.target.kind === "window" && !targets.some((target) => targetWindowValue(target) === targetValue) && (
                  <option value={targetValue} disabled>Saved window, not listed now: {selected.target.title || selected.target.exeName}</option>
                )}
                {targets.map((target) => (
                  <option
                    key={targetWindowValue(target)}
                    value={targetWindowValue(target)}
                    disabled={!isWindowsTargetWindow(target)}
                  >
                    {targetWindowLabel(target)}
                  </option>
                ))}
              </select>
              <button
                className="icon-button"
                onClick={() => refreshTargets().catch(showError)}
                title="Refresh targets"
                aria-label="Refresh targets"
              >
                <RefreshCw size={16} />
              </button>
            </div>

            <div className="transport">
              <button
                className={`record-button ${recording ? "active" : ""}`}
                onClick={() => recordOrRequestAccess().catch(showError)}
                disabled={recordControlDisabled}
                aria-describedby={recordControlDisabled ? "record-control-disabled-reason" : undefined}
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
                onClick={() => playOrRequestAccess().catch(showError)}
                disabled={runControlDisabled}
                aria-describedby={[
                  targetPolicyDescription,
                  runControlDisabled ? "run-control-disabled-reason" : undefined,
                ].filter(Boolean).join(" ") || undefined}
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
                disabled={playback.state === "idle"}
                title="Stop playback"
              >
                <Square size={16} />
              </button>
            </div>
          </div>

          {showWindowsTargetPolicy && (
            <p id="target-playback-policy" className="target-playback-policy">
              <strong>Configured policy — {targetValue === "global" ? "Global" : "Selected window"}:</strong>{" "}
              {targetValue === "global"
                ? `Keyboard follows the foreground window; pointer actions use ${selected?.playback.useCurrentPosition ? "the current pointer position" : "recorded screen coordinates"}. No selected-window protection.`
                : "Brings the target forward at run start (restores minimized windows where Windows permits). Identity and foreground are checked before input; focus loss or identity change stops playback without refocusing."}{" "}
              No background input. Target edits do not retarget an active run.
            </p>
          )}

          {targetControlDisabled && (
            <span id="target-control-disabled-reason" className="visually-hidden">
              {targetControlDisabledReason}
            </span>
          )}
          {recordControlDisabled && (
            <span id="record-control-disabled-reason" className="visually-hidden">
              {recordControlDisabledReason}
            </span>
          )}
          {runControlDisabled && (
            <span id="run-control-disabled-reason" className="visually-hidden">
              {runControlDisabledReason}
            </span>
          )}

          {capabilityIssues.length > 0 && (
            <div className="capability-alert" role="status" aria-live="polite">
              <div>
                <strong>Native controls unavailable:</strong>{" "}
                <span>{joinReasons(capabilityIssues)}</span>
                {attemptedCapabilityRequest && (
                  <span> Access was requested; authoritative preflight still controls availability.</span>
                )}
              </div>
              {capabilityRemediations.map(({ capability, label }) => (
                <button
                  key={`settings-${label}`}
                  className="secondary-button"
                  onClick={() => openCapabilitySettings(capability).catch(showError)}
                >
                  Open {label} settings
                </button>
              ))}
              {capabilityRemediations.length > 0 && (
                <span>
                  Permission changes are rechecked automatically. Restart Auto Macro Clicker if
                  macOS still reports access unavailable after you change a setting.
                </span>
              )}
            </div>
          )}

          <NativeStateStrip
            states={nativeStates}
            onRetry={() => void retryNativeStatus()}
            retryPending={nativeStatusPending}
          />

          <IssueAlert issue={visibleIssue} />

          <div className="timeline-header">
            <div>
              <h2>{selected?.name ?? "No macro selected"}</h2>
              <p>{selected ? targetLabel(selected.target) : "Create or import a macro."}</p>
            </div>
            <div className="timeline-actions">
              <button className="secondary-button" disabled={!selected || timelineEditingLocked} onClick={() => void duplicateMacro()}>Duplicate macro</button>
              <button
                className="secondary-button"
                onClick={() => selected && persistMacro(selected).catch(showError)}
                disabled={!selected || macroEditingLocked || stepSavePending || recoveredTargetUnsafe}
              >
                <Save size={16} />
                Save
              </button>
              <button
                className="icon-button danger"
                onClick={deleteSelected}
                disabled={!selected || macroEditingLocked}
                aria-label="Delete macro"
                title="Delete macro"
              >
                <Trash2 size={16} />
              </button>
            </div>
          </div>

          {recording && (
            <div className="recording-context" role="status">
              <Circle size={14} fill="currentColor" />
              {recordingInterruptedReason
                ? `Capture stopped: ${recordingInterruptedReason}. Finish to keep the captured draft or discard it.`
                : `Capturing input · ${recordingEditLabel(recordingEdit)}. Stop to apply or discard to keep the original timeline.`}
            </div>
          )}

          {!recording && selected && (
            <div className="step-tools" aria-label="Step editing tools">
              <label className="step-filter">
                <Search size={15} />
                <input
                  value={stepQuery}
                  onChange={(event) => {
                    setStepQuery(event.target.value);
                    setActiveInsertionIndex(null);
                  }}
                  placeholder="Search steps"
                  aria-label="Search steps"
                />
                {stepQuery && (
                  <button className="clear-button" onClick={() => setStepQuery("")} aria-label="Clear step search">
                    <X size={14} />
                  </button>
                )}
              </label>
              <button
                className="icon-button"
                onClick={() => {
                  const visibleIds = visibleStepEntries.map(({ step }) => step.id);
                  const allSelected = visibleIds.length > 0 && visibleIds.every((id) => selectedStepIds.has(id));
                  setSelectedStepIds((current) => {
                    const next = new Set(current);
                    visibleIds.forEach((id) => allSelected ? next.delete(id) : next.add(id));
                    return next;
                  });
                }}
                title="Toggle visible step selection"
                aria-label="Toggle visible step selection"
              >
                <CheckSquare size={16} />
              </button>
              <span className="selection-count">{selectedStepIds.size} selected</span>
              <button className="icon-button" onClick={() => moveSelection("up")} disabled={!canMoveUp || timelineEditingLocked} title="Move selection up" aria-label="Move selection up">
                <ChevronUp size={17} />
              </button>
              <button className="icon-button" onClick={() => moveSelection("down")} disabled={!canMoveDown || timelineEditingLocked} title="Move selection down" aria-label="Move selection down">
                <ChevronDown size={17} />
              </button>
              <button
                className="secondary-button"
                aria-label="Replace selected input"
                onClick={startRerecording}
                disabled={
                  !selectionIsContiguous ||
                  timelineEditingLocked ||
                  (!recordCapability.available && !canRequestRecording)
                }
              >
                <ListRestart size={15} /> Re-record
              </button>
              <button className="secondary-button danger-text" onClick={() => deleteSteps(selectedStepIds)} disabled={selectedStepIds.size === 0 || timelineEditingLocked}>
                <Trash2 size={15} /> Delete
              </button>
            </div>
          )}

          {stepEditor && stepDraft && (
            <StepEditor
              context={stepEditor}
              step={stepDraft}
              error={stepEditorError}
              pending={stepSavePending}
              onChange={setStepDraft}
              onSave={() => saveStepDraft().catch(showError)}
              onCancel={closeStepEditor}
              onTypeChange={(type) => setStepDraft(createInputStep(type))}
              onRecord={stepEditor.mode === "insert"
                ? () => startInsertRecording(stepEditor.index)
                : undefined}
              recordingAvailable={recordCapability.available || canRequestRecording}
              totalSteps={selected?.steps.length ?? 0}
              screenPickerAvailable={platformCapabilities.platform === "windows"}
              emergencyGeneration={emergencyHotkey.generation}
            />
          )}

          {!stepEditor && stepSavePending && (
            <div className="operation-progress" role="status">
              <RefreshCw size={14} /> Saving timeline change…
            </div>
          )}

          {!stepEditor && stepEditorError && (
            <div className="operation-error" role="alert">
              <span>{stepEditorError}</span>
              <button className="clear-button" onClick={() => setStepEditorError(null)} aria-label="Dismiss step error"><X size={14} /></button>
            </div>
          )}

          <div className="timeline" tabIndex={0} aria-label="Macro timeline">
            {!recording && selected && <TimelineEditingTools key={selected.id} steps={selected.steps} selectedIds={selectedStepIds}
              disabled={timelineEditingLocked || Boolean(stepEditor)} canUndo={Boolean(peekUndo(timelineHistory))} canRedo={Boolean(peekRedo(timelineHistory))} canPaste={inputClipboard.length > 0}
              onUndo={undoTimeline} onRedo={redoTimeline} onCopy={copyInput} onPaste={() => void pasteInput()} onDuplicate={() => void duplicateInput()} onRepeat={() => void repeatSelection()}
              onApplyTiming={(steps) => commitSteps(steps, "Bulk timing applied")} />}
            <WindowedRows items={visibleStepEntries} scrollRootSelector=".timeline" renderRow={({ step, index }) => (
              <Fragment key={step.id}>
                {!recording && !stepQuery.trim() && (
                  <StepInsertionCursor
                    index={index}
                    totalSteps={selected?.steps.length ?? 0}
                    active={activeInsertionIndex === index}
                    disabled={!selected || macroEditingLocked || stepSavePending}
                    onActivate={() => setActiveInsertionIndex(index)}
                    onInsert={() => openInsertEditor(index)}
                  />
                )}
                <TimelineRow
                  step={step}
                  index={index}
                  loop={stepLoops[index]}
                  readonly={timelineEditingLocked}
                  selected={selectedStepIds.has(step.id)}
                  onSelect={(checked) => toggleStepSelection(step.id, checked)}
                  onChange={(patch) => updateStep(step.id, patch)}
                  onEdit={() => openStepEditor(step)}
                  onDelete={() => deleteSteps(new Set([step.id]))}
                />
              </Fragment>
            )} />
            {selected && !recording && !stepQuery.trim() && (
              <StepInsertionCursor
                index={selected.steps.length}
                totalSteps={selected.steps.length}
                active={activeInsertionIndex === selected.steps.length}
                disabled={macroEditingLocked || stepSavePending}
                onActivate={() => setActiveInsertionIndex(selected.steps.length)}
                onInsert={() => openInsertEditor(selected.steps.length)}
              />
            )}
            {visibleStepEntries.length === 0 && (
              <div className="timeline-empty">
                <MousePointerClick size={28} />
                <span>
                  {stepQuery.trim()
                    ? "No steps match this search. Clear the filter to see the full timeline."
                    : "Use the insertion cursor to add the first step."}
                </span>
              </div>
            )}
          </div>
        </section>

        <Inspector
          macro={selected}
          emergencyGeneration={emergencyHotkey.generation}
          readonly={macroEditingLocked || recoveredTargetUnsafe}
          onPatch={patchSelected}
          onPlaybackPatch={updatePlayback}
          onTriggerChange={updateTrigger}
          onBindTrigger={bindTrigger}
          onUnbindTrigger={unbindTrigger}
          onSelectDiagnosticStep={(id) => { setStepQuery(""); setSelectedStepIds(new Set([id])); }}
        />
          </>
        )}
      </main>

      <footer className="status-bar">
        <span>Playback: {playback.state}</span>
        <span>Recording: {recording ? "active" : "idle"}</span>
        <span
          className="status-target"
          title={selectedInactive?.reason ?? (selected ? targetLabel(selected.target) : "None")}
        >
          Target: {selectedInactive ? `Inactive (${selectedInactive.platform})` : selected ? targetLabel(selected.target) : "None"}
        </span>
        <span title={emergencyHotkey.error ?? undefined}>
          Stop: {emergencyHotkey.registered
            ? emergencyStopDisplay(
                platformCapabilities.platform === "macos" ? "macos" : "windows",
              )
            : "unavailable"}
        </span>
        <span title={capabilityIssues.join("\n") || undefined}>
          Native: {recordCapability.available && runCapability.available ? "ready" : "limited"}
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

function StepInsertionCursor({
  index,
  totalSteps,
  active,
  disabled,
  onActivate,
  onInsert,
}: {
  index: number;
  totalSteps: number;
  active: boolean;
  disabled: boolean;
  onActivate: () => void;
  onInsert: () => void;
}) {
  const location = index === totalSteps ? "at end" : `before step ${index + 1}`;

  return (
    <div
      className={`step-insertion-cursor ${active ? "active" : ""}`}
      data-index={index}
    >
      <button
        className="step-insertion-hit-area"
        type="button"
        disabled={disabled}
        aria-label={`Place insertion cursor ${location}`}
        title={`Click to place insertion cursor ${location}`}
        onClick={onActivate}
        onFocus={onActivate}
      />
      <button
        className="step-insertion-button"
        type="button"
        disabled={disabled}
        tabIndex={active ? 0 : -1}
        aria-hidden={!active}
        onClick={(event) => {
          event.stopPropagation();
          onInsert();
        }}
        aria-label={`Add step ${location}`}
        title={`Add step ${location}`}
      >
        <Plus size={12} />
      </button>
      <span className="step-insertion-line" aria-hidden="true" />
    </div>
  );
}

function TimelineRow({
  step,
  index,
  loop,
  readonly,
  selected,
  onSelect,
  onChange,
  onEdit,
  onDelete,
}: {
  step: InputStep;
  index: number;
  loop?: LoopPlace;
  readonly: boolean;
  selected: boolean;
  onSelect: (selected: boolean) => void;
  onChange: (patch: Partial<InputStep>) => void;
  onEdit: () => void;
  onDelete: () => void;
}) {
  const icon = step.type.startsWith("key") || step.type === "typeText" ? (
    <Keyboard size={18} />
  ) : isFlowStep(step) ? (
    step.type === "setVariable" ? <Variable size={18} /> : <Repeat size={18} />
  ) : step.type === "wait" ? (
    <Clock3 size={18} />
  ) : (
    <MousePointer2 size={18} />
  );

  return (
    <div className={`timeline-row ${!step.enabled ? "disabled" : ""} ${selected ? "selected" : ""}`}>
      <label className="step-select" title={`Select step ${index + 1}`}>
        <input
          type="checkbox"
          checked={selected}
          disabled={readonly}
          onChange={(event) => onSelect(event.target.checked)}
          aria-label={`Select step ${index + 1}`}
        />
      </label>
      <span className="step-index">{index + 1}</span>
      <span className="step-icon">{icon}</span>
      <div className="step-copy" style={loop?.depth ? { "--loop-depth": Math.min(loop.depth, 4) } as CSSProperties : undefined}>
        <strong>{stepTitle(step)}</strong>
        <span>{step.type === "loopEnd" && loop?.partner !== undefined ? `Goes back to step ${loop.partner + 1}` : stepDetail(step)}</span>
      </div>
      {step.type !== "wait" && (
        <label className="compact-field delay-field">
          <span>Before (ms)</span>
          <input
            type="number"
            min="0"
            value={step.delayMs}
            disabled={readonly}
            aria-label={`Wait before step ${index + 1} (ms)`}
            onChange={(event) => onChange({ delayMs: clampMs(event.target.value) })}
          />
        </label>
      )}
      {step.type === "wait" && (
        <label className="compact-field duration-field">
          <span>Duration (ms)</span>
          <input
            type="number"
            min="0"
            value={step.durationMs}
            disabled={readonly}
            aria-label={`Wait duration for step ${index + 1} (ms)`}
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
      <button className="icon-button edit-step-button" onClick={onEdit} disabled={readonly} title="Edit step" aria-label={`Edit step ${index + 1}`}>
        <Edit3 size={15} />
      </button>
      <button
        className="icon-button danger delete-step-button"
        onClick={onDelete}
        disabled={readonly}
        aria-label={`Delete step ${index + 1}`}
        title={`Delete step ${index + 1}`}
      >
        <Trash2 size={16} />
      </button>
    </div>
  );
}

function StepEditor({
  context,
  step,
  error,
  pending,
  onChange,
  onSave,
  onCancel,
  onTypeChange,
  onRecord,
  recordingAvailable,
  totalSteps,
  screenPickerAvailable,
  emergencyGeneration,
}: {
  context: StepEditorContext;
  step: InputStep;
  error: string | null;
  pending: boolean;
  onChange: (step: InputStep) => void;
  onSave: () => void;
  onCancel: () => void;
  onTypeChange: (type: InputStepType) => void;
  onRecord?: () => void;
  recordingAvailable: boolean;
  totalSteps: number;
  screenPickerAvailable: boolean;
  emergencyGeneration: number;
}) {
  const patch = (next: Partial<InputStep>) => onChange({ ...step, ...next } as InputStep);
  const integer = (value: string) => {
    const parsed = Number(value);
    return Number.isFinite(parsed) ? Math.round(parsed) : 0;
  };

  const location = context.mode === "insert"
    ? context.index === totalSteps
      ? "Add at end"
      : `Add before step ${context.index + 1}`
    : "Edit selected step";

  return (
    <div className="step-editor-backdrop" onMouseDown={pending ? undefined : onCancel}>
    <section
      className="step-editor"
      role="dialog"
      aria-modal="true"
      aria-label={context.mode === "insert" ? "Add step" : "Edit step"}
      onMouseDown={(event) => event.stopPropagation()}
    >
      <div className="step-editor-heading">
        <div>
          <span>{location}</span>
          <strong>{stepTitle(step)}</strong>
        </div>
        <button className="icon-button" onClick={onCancel} disabled={pending} aria-label="Close step editor"><X size={16} /></button>
      </div>
      <div className="step-editor-grid">
        {context.mode === "insert" && (
          <label className="field">
            <span>Step type</span>
            <select
              aria-label="Step type"
              value={step.type}
              disabled={pending}
              autoFocus
              onChange={(event) => onTypeChange(event.target.value as InputStepType)}
            >
              <option value="wait">Wait</option>
              <option value="typeText">Type text</option>
              <option value="click">Click</option>
              <option value="keyPress">Key press</option>
              <option value="loopStart">Repeat steps (loop)</option>
              <option value="setVariable">Set or change a variable</option>
              <option value="keyDown">Key down</option>
              <option value="keyUp">Key up</option>
              <option value="mouseMove">Mouse move</option>
              <option value="mouseDown">Mouse down</option>
              <option value="mouseUp">Mouse up</option>
              <option value="wheel">Mouse wheel</option>
            </select>
          </label>
        )}
        {step.type !== "wait" && (
          <label className="field">
            <span>Wait before step (ms)</span>
            <input type="number" min="0" value={step.delayMs} disabled={pending} onChange={(event) => patch({ delayMs: clampMs(event.target.value) })} />
          </label>
        )}
        <label className="toggle-field editor-toggle">
          <input type="checkbox" checked={step.enabled} disabled={pending} onChange={(event) => patch({ enabled: event.target.checked })} />
          <span>Enabled</span>
        </label>

        {isCombinedStep(step) && <CombinedStepFields key={step.id} step={step} disabled={pending} onChange={onChange} />}

        {(step.type === "keyDown" || step.type === "keyUp") && (
          <>
            <label className="field">
              <span>Key label</span>
              <input value={step.label} disabled={pending} onChange={(event) => patch({ label: event.target.value })} />
            </label>
            <label className="field">
              <span>Virtual key</span>
              <input type="number" min="0" max="65535" value={step.vk} disabled={pending} onChange={(event) => patch({ vk: integer(event.target.value) } as Partial<InputStep>)} />
            </label>
            <label className="field">
              <span>Scan code</span>
              <input type="number" min="0" max="65535" value={step.scanCode} disabled={pending} onChange={(event) => patch({ scanCode: integer(event.target.value) } as Partial<InputStep>)} />
            </label>
            <label className="toggle-field editor-toggle">
              <input type="checkbox" checked={step.extended} disabled={pending} onChange={(event) => patch({ extended: event.target.checked } as Partial<InputStep>)} />
              <span>Extended key</span>
            </label>
          </>
        )}

        {(step.type === "mouseMove" || step.type === "mouseDown" || step.type === "mouseUp" || step.type === "wheel") && (
          <>
            <label className="field">
              <span>X coordinate</span>
              <input type="number" value={step.x} disabled={pending} onChange={(event) => patch({ x: integer(event.target.value) } as Partial<InputStep>)} />
            </label>
            <label className="field">
              <span>Y coordinate</span>
              <input type="number" value={step.y} disabled={pending} onChange={(event) => patch({ y: integer(event.target.value) } as Partial<InputStep>)} />
            </label>
          </>
        )}

        {"x" in step && screenPickerAvailable && (
          <ScreenPickButton
            mode="point"
            disabled={pending}
            emergencyGeneration={emergencyGeneration}
            onPick={({ x, y }) => patch({ x, y } as Partial<InputStep>)}
          />
        )}

        {(step.type === "mouseDown" || step.type === "mouseUp") && (
          <label className="field">
            <span>Mouse button</span>
            <select value={step.button} disabled={pending} onChange={(event) => patch({ button: event.target.value } as Partial<InputStep>)}>
              <option value="left">Left</option>
              <option value="right">Right</option>
              <option value="middle">Middle</option>
              <option value="x1">X1</option>
              <option value="x2">X2</option>
            </select>
          </label>
        )}

        {step.type === "wheel" && (
          <label className="field">
            <span>Wheel delta</span>
            <input type="number" value={step.delta} disabled={pending} onChange={(event) => patch({ delta: integer(event.target.value) } as Partial<InputStep>)} />
          </label>
        )}

        {step.type === "wait" && (
          <label className="field">
            <span>Wait duration (ms)</span>
            <input type="number" min="0" value={step.durationMs} disabled={pending} onChange={(event) => patch({ durationMs: clampMs(event.target.value) } as Partial<InputStep>)} />
          </label>
        )}
      </div>
      {error && <div className="field-error" role="alert">{error}</div>}
      <div className="step-editor-actions">
        {context.mode === "insert" && onRecord && (
          <button
            className="secondary-button record-here-button"
            onClick={onRecord}
            disabled={pending || !recordingAvailable}
            title={recordingAvailable ? undefined : "Emergency stop must be available before recording"}
          >
            <Circle size={14} /> Record input here
          </button>
        )}
        <button className="secondary-button" onClick={onCancel} disabled={pending}>Cancel</button>
        <button className="primary-button" onClick={onSave} disabled={pending}>
          <Save size={15} /> {pending ? "Saving…" : "Save step"}
        </button>
      </div>
    </section>
    </div>
  );
}

function Inspector({
  macro,
  emergencyGeneration,
  readonly,
  onPatch,
  onPlaybackPatch,
  onTriggerChange,
  onBindTrigger,
  onUnbindTrigger,
  onSelectDiagnosticStep,
}: {
  macro: MacroProfile | null;
  emergencyGeneration: number;
  readonly: boolean;
  onPatch: (updater: (macro: MacroProfile) => MacroProfile) => void;
  onPlaybackPatch: (patch: Partial<PlaybackConfig>) => void;
  onTriggerChange: (trigger: TriggerSpec) => void;
  onBindTrigger: () => void;
  onUnbindTrigger: () => void;
  onSelectDiagnosticStep: (id: string) => void;
}) {
  if (!macro) {
    return (
      <aside className="inspector" tabIndex={0}>
        <h2>Inspector</h2>
        <div className="empty-state">Select a macro to edit playback and triggers.</div>
      </aside>
    );
  }

  return (
    <aside className="inspector" tabIndex={0}>
      <div className="inspector-heading">
        <h2>Inspector</h2>
        <span>{macro.steps.length} steps</span>
      </div>
      <MacroDiagnosticsPanel macro={macro} onSelectStep={onSelectDiagnosticStep} />
      <MacroPreviewPanel macro={macro} onSelectStep={onSelectDiagnosticStep} resetToken={emergencyGeneration} />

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

      <TriggerSettings trigger={macro.trigger} readonly={readonly} onChange={onTriggerChange} />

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
      <p className="playback-help">
        Each action waits before it runs. A down action stays held until its matching up action.
        Wait steps have one duration and no separate before-step delay.
      </p>
      <div className="two-column">
        <label className="field">
          <span>Runs</span>
          <input
            type="number"
            min="1"
            value={macro.playback.repeatCount ?? 1}
            disabled={readonly || macro.playback.runUntilStopped}
            onChange={(event) => onPlaybackPatch({ repeatCount: clampRunCount(event.target.value) })}
          />
        </label>
        <label className="field">
          <span>Stop after (ms)</span>
          <input
            type="number"
            min="1"
            placeholder="No limit"
            value={macro.playback.durationMs ?? ""}
            disabled={readonly}
            onChange={(event) => onPlaybackPatch({ durationMs: optionalPositiveMs(event.target.value) })}
          />
        </label>
        <label className="field">
          <span>Start delay (ms)</span>
          <input
            type="number"
            min="0"
            value={macro.playback.initialDelayMs}
            disabled={readonly}
            onChange={(event) => onPlaybackPatch({ initialDelayMs: clampMs(event.target.value) })}
          />
        </label>
        <label className="field">
          <span>Between runs (ms)</span>
          <input
            type="number"
            min="0"
            value={macro.playback.repeatDelayMs}
            disabled={readonly}
            onChange={(event) => onPlaybackPatch({ repeatDelayMs: clampMs(event.target.value) })}
          />
        </label>
      </div>
      <p className="playback-help">
        Stop after is optional active playback time. It starts after the start delay, includes
        action waits, Wait steps, and between-run waits, and does not count paused time.
      </p>
      <RunSettingsFields macro={macro} disabled={readonly} onPatch={onPlaybackPatch} />

      <label className="field">
        <span>Action timing</span>
        <select
          value={macro.playback.timingMode}
          disabled={readonly}
          onChange={(event) =>
            onPlaybackPatch({ timingMode: event.target.value as PlaybackConfig["timingMode"] })
          }
        >
          <option value="recorded">Use recorded waits</option>
          <option value="fixed">Use one wait for every action</option>
        </select>
      </label>

      {macro.playback.timingMode === "fixed" && (
        <label className="field">
          <span>Wait before each action (ms)</span>
          <input
            type="number"
            min="0"
            value={macro.playback.fixedStepDelayMs}
            disabled={readonly}
            onChange={(event) => onPlaybackPatch({ fixedStepDelayMs: clampMs(event.target.value) })}
          />
        </label>
      )}

      <VisualConditionsPanel macroKey={{platform:"windows",macroId:macro.id}} steps={macro.steps} target={{platform:"windows",target:macro.target}} disabled={readonly} emergencyGeneration={emergencyGeneration} />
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
