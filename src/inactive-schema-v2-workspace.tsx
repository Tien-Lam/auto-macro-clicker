import {
  Ban,
  Circle,
  Crosshair,
  Download,
  Keyboard,
  MousePointer2,
  Play,
  RefreshCw,
  Save,
  Square,
  Trash2,
  Undo2,
  Redo2,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";

import {
  discardFinalCandidateMacosRecording,
  finishFinalCandidateMacosRecording,
  getFinalCandidateMacosRecordingStatus,
  inspectInactiveSchemaV2,
  listen,
  playFinalCandidateMacosProfile,
  saveMacosMacro,
  selectMacosTarget,
  startFinalCandidateMacosRecording,
} from "./ipc";
import { IssueAlert } from "./issue-alert";
import { NativeStateStrip } from "./native-state-strip";
import { useSessionRecovery } from "./session-recovery-provider";
import { recoverySourceRevision } from "./session-recovery";
import { MacChecksPanel } from "./mac-checks-panel";
import { MacProblemsPanel, MacWalkPanel } from "./mac-review-panels";
import {
  nativeSafetyStates,
  schemaV2StepPresentation,
  schemaV2TargetLabel,
  targetSelectionFailureLabel,
  validateMacosKeyCode,
  type SchemaV2StepSupport,
} from "./platform-ux";
import { MIN_UNTIL_STOPPED_DELAY_MS } from "./run-settings";
import { schemaV2JsonSafeU64, schemaV2U16, schemaV2U32 } from "./types";
import { shortTime } from "./app/words";
import { setShownAsSteps, shownAsSteps } from "./app/clicker-view";
import { applyMacClicker, macRunConflict, readMacClicker, withMacPlayback, type MacClicker } from "./mac-clicker";
import { MacClickerFields } from "./mac-clicker-fields";
import { macKeyName } from "./mac-keys";
import { createEditorHistory, pushEditorHistory, peekUndo, peekRedo, commitUndo, commitRedo } from "./editor-history";
import { copySchemaV2InputSteps, pasteSchemaV2InputSteps, previewSchemaV2BulkTiming, validateMacosDraftSteps } from "./schema-v2-timeline-editing";
import type { BulkTimingChange } from "./timeline-editing";
import type {
  CapabilityRequestKind,
  FinalCandidateGateState,
  FinalCandidateRecordingStatus,
  InactiveSchemaV2MacroSummary,
  InspectedSchemaV2MacroProfile,
  PlatformCapabilitySnapshot,
  PlaybackStatus,
  SchemaV2InputStep,
  TargetWindow,
} from "./types";

const MAX_SECONDS = 86_400;
const milliseconds = (seconds: number) => schemaV2JsonSafeU64(Math.round(seconds * 1_000));

/** A number that keeps what is typed, and is taken over once it is valid. */
function NumberField({ label, value, min, max, whole = false, onChange }: { label: string; value: number; min: number; max: number; whole?: boolean; onChange: (value: number) => void }) {
  const [typed, setTyped] = useState<string | null>(null);
  return <label className="field"><span>{label}</span>
    <input type="number" min={min} max={max} step={whole ? 1 : "any"} value={typed ?? value} onBlur={() => setTyped(null)} onChange={(event) => {
      setTyped(event.target.value);
      const next = event.target.valueAsNumber;
      if (next >= min && next <= max && (!whole || Number.isInteger(next))) onChange(next);
    }} /></label>;
}

function isMacTarget(target: TargetWindow): target is Extract<TargetWindow, { platform: "macos" }> {
  return "platform" in target && target.platform === "macos";
}

function copyProfile(profile: InspectedSchemaV2MacroProfile): InspectedSchemaV2MacroProfile {
  return structuredClone(profile);
}

const cannotRun = (support: SchemaV2StepSupport) => support === "foreign" || support === "unsupported";
/** Where a step happens and how long the macro waits before it. */
const stepDetail = (step: InspectedSchemaV2MacroProfile["steps"][number], place: string) =>
  [place, step.type !== "wait" && step.delayMs > 0 ? `after ${shortTime(step.delayMs)}` : "", step.enabled ? "" : "off"].filter(Boolean).join(", ");

const NOTHING_RECORDED = "Nothing was recorded, so the steps are as they were.";

/** Whether two versions differ in nothing but the window. */
function sameMacro(one: InspectedSchemaV2MacroProfile, other: InspectedSchemaV2MacroProfile): boolean {
  const content = ({ name, notes, trigger, playback, steps }: InspectedSchemaV2MacroProfile) => recoverySourceRevision([name, notes, trigger, playback, steps]);
  return content(one) === content(other);
}

/** The recording that is already in its macro. The native side keeps a copy until the
 * macro is saved, which must not come back over later changes when the page opens again. */
let takenRecording: string | null = null;

export function InactiveSchemaV2Workspace({
  summary,
  targets,
  capabilities,
  playback,
  finalCandidateGate,
  emergencyGeneration,
  onCandidateRecordingBlockedChange,
  onRefreshTargets,
  onStopPlayback,
  onExportUnchanged,
  onExportDraft,
  onSaved,
  onDelete,
  onRetryNativeStatus,
  pendingCapabilityRequests,
  onRequestCapability,
  onOpenCapabilitySettings,
  onBegin,
  onStatus,
  onError,
  externalBusy = false,
  issue,
}: {
  issue: string | null;
  summary: InactiveSchemaV2MacroSummary;
  targets: TargetWindow[];
  capabilities: PlatformCapabilitySnapshot;
  playback: PlaybackStatus;
  finalCandidateGate: FinalCandidateGateState;
  emergencyGeneration: number;
  onCandidateRecordingBlockedChange: (blocked: boolean) => void;
  onRefreshTargets: () => Promise<void>;
  onStopPlayback: () => Promise<void>;
  onExportUnchanged: () => Promise<void>;
  onExportDraft: (profile: InspectedSchemaV2MacroProfile) => void;
  /** Must update the library at once, so this workspace keeps its state. */
  onSaved: (previousKey: string, summary: InactiveSchemaV2MacroSummary) => void;
  onDelete: () => Promise<void>;
  onRetryNativeStatus: () => void;
  pendingCapabilityRequests: ReadonlySet<CapabilityRequestKind>;
  onRequestCapability: (capability: CapabilityRequestKind) => Promise<unknown>;
  onOpenCapabilitySettings: (capability: CapabilityRequestKind) => Promise<void>;
  /** A run or a recording is asked for, so an older error no longer matters. */
  onBegin: () => void;
  onStatus: (message: string) => void;
  onError: (error: unknown) => void;
  externalBusy?: boolean;
}) {
  const recovery = useSessionRecovery();
  const recoveryActiveRef = useRef(recovery.active);
  recoveryActiveRef.current = recovery.active;
  const appliedRecovery = useRef(new Set<string>());
  const restoredVisualTargets = useRef(new Set<string>());
  const [recoveryNeedsTarget, setRecoveryNeedsTarget] = useState(false);
  const [original, setOriginal] = useState<InspectedSchemaV2MacroProfile | null>(null);
  const [draft, setDraft] = useState<InspectedSchemaV2MacroProfile | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [selectionId, setSelectionId] = useState("");
  const [selectionPending, setSelectionPending] = useState(false);
  const [selectionError, setSelectionError] = useState<string | null>(null);
  const [selectedStepId, setSelectedStepId] = useState<string | null>(null);
  const [advancedKeyEdit, setAdvancedKeyEdit] = useState(false);
  const [keyCodeDraft, setKeyCodeDraft] = useState("");
  const [keyCodeError, setKeyCodeError] = useState<string | null>(null);
  const [draftChanged, setDraftChanged] = useState(false);
  const [candidateRecording, setCandidateRecording] =
    useState<FinalCandidateRecordingStatus | null>(null);
  const [candidatePending, setCandidatePending] = useState(false);
  const [draftEditPending, setDraftEditPending] = useState(false);
  const [editHistory, setEditHistory] = useState(() => createEditorHistory<readonly SchemaV2InputStep[]>());
  const [inputClipboard, setInputClipboard] = useState<SchemaV2InputStep[]>([]);
  const [timingOpen, setTimingOpen] = useState(false);
  const [timingAll, setTimingAll] = useState(false);
  const [timingKind, setTimingKind] = useState<BulkTimingChange["kind"]>("scale");
  const [timingFields, setTimingFields] = useState<BulkTimingChange["fields"]>("both");
  const [timingValue, setTimingValue] = useState("1");
  const [asSteps, setAsSteps] = useState(() => shownAsSteps().includes(summary.id));
  useEffect(() => setAsSteps(shownAsSteps().includes(summary.id)), [summary.id]);
  const editRevision = useRef(0);
  const draftEditLock = useRef(false);
  const candidatePendingRef = useRef(false);
  const selectionPendingRef = useRef<number | null>(null);
  const workspaceRevision = useRef(0);
  const savedStorageKey = useRef<string | null>(null);
  const setDraftEditBusy = (busy: boolean) => {
    draftEditLock.current = busy;
    setDraftEditPending(busy);
  };
  const candidateRecordingRef = useRef<FinalCandidateRecordingStatus | null>(null);
  const latest = useRef({ draft, editHistory });
  latest.current = { draft, editHistory };
  /** What a recording replaced, until the user keeps it or throws it away. */
  const beforeRecording = useRef<typeof latest.current | null>(null);
  const selectionRevision = useRef(0);
  const targetSelectRef = useRef<HTMLSelectElement | null>(null);
  const restoreTargetFocus = useRef(false);

  useEffect(() => {
    // Saving gives the same macro a new storage key. Keep its target and history.
    const justSaved = savedStorageKey.current === summary.storageKey;
    savedStorageKey.current = null;
    if (justSaved) return;
    workspaceRevision.current += 1;
    editRevision.current += 1;
    setEditHistory(createEditorHistory());
    setDraftEditBusy(false);
    setTimingOpen(false);
    selectionRevision.current += 1;
    selectionPendingRef.current = null;
    setSelectionPending(false);
    restoreTargetFocus.current = false;
    let disposed = false;
    setOriginal(null);
    setDraft(null);
    setLoadError(null);
    setSelectionId("");
    setSelectionError(null);
    setSelectedStepId(null);
    setAdvancedKeyEdit(false);
    setDraftChanged(false);
    setRecoveryNeedsTarget(false);
    inspectInactiveSchemaV2(summary.storageKey)
      .then((profile) => {
        if (disposed) return;
        const candidateProfile = candidateRecordingRef.current;
        const restoredDraft =
          !candidateProfile?.active && candidateProfile?.macroProfile?.id === profile.id && candidateProfile.macroProfile.steps.length
            ? candidateProfile.macroProfile
            : profile;
        const session = recoveryActiveRef.current.get(`macos:${summary.storageKey}`);
        const retained = session?.entry.kind === "macos" && !session.conflict && session.entry.sourceRevision === recoverySourceRevision(profile) ? session.entry.draft : restoredDraft;
        setOriginal(profile);
        setDraft(copyProfile(retained));
        setSelectedStepId(retained.steps[0]?.id ?? null);
        if (retained !== profile) { setDraftChanged(true); setRecoveryNeedsTarget(Boolean(session)); }
      })
      .catch((error) => {
        if (disposed) return;
        const message = error instanceof Error ? error.message : String(error);
        setLoadError(message);
        onError(error);
      });
    return () => {
      disposed = true;
    };
  }, [onError, summary.storageKey]);

  useEffect(() => {
    const id = `macos:${summary.storageKey}`;
    const visualId = `visual:macos:${summary.id}`;
    const visual = recovery.active.get(visualId);
    if (visual?.restored && !visual.conflict && !restoredVisualTargets.current.has(visualId)) {
      restoredVisualTargets.current.add(visualId); setSelectionId(""); setRecoveryNeedsTarget(true);
    }
    const item = recovery.active.get(id);
    if (original && !item && appliedRecovery.current.delete(id)) {
      editRevision.current += 1; selectionRevision.current += 1;
      setDraft(copyProfile(original)); setDraftChanged(false); setSelectionId(""); setRecoveryNeedsTarget(false);
      setEditHistory(createEditorHistory());
      return;
    }
    if (!original || original.id !== summary.id || item?.entry.kind !== "macos" || !item.restored || item.conflict || appliedRecovery.current.has(id) || item.entry.sourceRevision !== recoverySourceRevision(original)) return;
    appliedRecovery.current.add(id);
    editRevision.current += 1; selectionRevision.current += 1;
    setDraft(copyProfile(item.entry.draft)); setDraftChanged(true); setSelectionId("");
    setRecoveryNeedsTarget(true); setSelectedStepId(item.entry.draft.steps[0]?.id ?? null);
    setEditHistory(createEditorHistory());
  }, [original, recovery.active, summary.id, summary.storageKey]);

  useEffect(() => {
    if (!original || original.id !== summary.id || !draft || !draftChanged || draft.platform !== "macos") return;
    const id = `macos:${summary.storageKey}`;
    if (sameMacro(draft, original)) {
      // Everything was undone, so there is nothing to save or to offer after a restart.
      appliedRecovery.current.delete(id);
      recovery.remove(id);
      setDraftChanged(false);
      return;
    }
    recovery.capture({ id, kind: "macos", sourceId: summary.storageKey,
      sourceRevision: recoverySourceRevision(original), label: original.name, draft });
  }, [draft, original, draftChanged, summary.id, summary.storageKey, recovery.capture, recovery.remove]);

  /** Puts a finished recording into the macro, as a change that can be undone. Answers whether it has steps. */
  const takeRecording = (status: FinalCandidateRecordingStatus): boolean => {
    const recorded = status.macroProfile;
    if (!recorded?.steps.length) return false;
    const identity = recoverySourceRevision(recorded);
    if (identity === takenRecording) return true;
    takenRecording = identity;
    const before = latest.current;
    beforeRecording.current = status.draftRetained ? before : null;
    const history = before.draft?.id === recorded.id
      ? pushEditorHistory(before.editHistory, before.draft.steps, recorded.steps, "Recording") : createEditorHistory<readonly SchemaV2InputStep[]>();
    // The event and the answer to a press can both arrive before the next render.
    latest.current = { draft: copyProfile(recorded), editHistory: history };
    editRevision.current += 1;
    setEditHistory(history);
    setDraft(latest.current.draft);
    setSelectedStepId(recorded.steps[0].id);
    setDraftChanged(true);
    return true;
  };
  const takeRecordingRef = useRef(takeRecording);
  takeRecordingRef.current = takeRecording;

  useEffect(() => {
    if (!finalCandidateGate.enabled) {
      candidateRecordingRef.current = null;
      setCandidateRecording(null);
      return;
    }
    let disposed = false;
    let unlisten: (() => void) | undefined;
    const applyStatus = (received: FinalCandidateRecordingStatus) => {
      if (!disposed) {
        const old = !received.active && !received.draftRetained && received.macroProfile !== null &&
          recoverySourceRevision(received.macroProfile) === takenRecording;
        const status = old ? { ...received, macroProfile: null } : received;
        editRevision.current += 1;
        setDraftEditBusy(false);
        const wasRecording = candidateRecordingRef.current?.active ?? false;
        candidateRecordingRef.current = status;
        setCandidateRecording(status);
        const taken = !status.active && status.macroProfile?.id === summary.id && takeRecordingRef.current(status);
        // Without a press of Stop recording, the stop keys ended it.
        if (wasRecording && !status.active && !status.draftRetained && !candidatePendingRef.current) onStatus(taken ? "Your recording was kept. Not saved yet." : NOTHING_RECORDED);
      }
    };
    const connect = async () => {
      const stop = await listen<FinalCandidateRecordingStatus>(
        "final-candidate:recording-state",
        (event) => applyStatus(event.payload),
      );
      if (disposed) {
        stop();
        return;
      }
      unlisten = stop;
      try {
        applyStatus(await getFinalCandidateMacosRecordingStatus());
      } catch (error) {
        if (!disposed) {
          onError(error);
        }
      }
    };
    void connect().catch(onError);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [finalCandidateGate.enabled, onError, onStatus, summary.id]);

  useEffect(() => {
    editRevision.current += 1;
    setDraftEditBusy(false);
    setAdvancedKeyEdit(false);
  }, [emergencyGeneration]);

  useEffect(() => {
    editRevision.current += 1;
    setDraftEditBusy(false);
  }, [capabilities.targetControl.state, capabilities.userSession.state,
    capabilities.secureInput.state, capabilities.recording.state, capabilities.inputPosting.state]);

  useEffect(() => {
    onCandidateRecordingBlockedChange(
      Boolean(candidateRecording?.active || candidateRecording?.draftRetained),
    );
  }, [candidateRecording?.active, candidateRecording?.draftRetained, onCandidateRecordingBlockedChange]);

  useEffect(() => {
    selectionRevision.current += 1;
    selectionPendingRef.current = null;
    setSelectionPending(false);
    if (!selectionId || !original) return;
    if (
      capabilities.targetControl.state !== "available" ||
      capabilities.userSession.state !== "active"
    ) {
      setSelectionId("");
      setDraft((current) => current ? { ...current, target: original.target } : current);
      setSelectionError(
        "Something changed on your Mac, such as a permission or a locked screen. Choose the window again.",
      );
    }
  }, [capabilities.targetControl.state, capabilities.userSession.state, original, selectionId]);

  useEffect(() => {
    if (selectionPending || !restoreTargetFocus.current) return;
    restoreTargetFocus.current = false;
    targetSelectRef.current?.focus();
  }, [selectionPending]);

  const selectedStep = useMemo(
    () => draft?.steps.find((step) => step.id === selectedStepId) ?? null,
    [draft, selectedStepId],
  );
  const localMacProfile = draft?.platform === "macos" && capabilities.platform === "macos";
  const macTargets = targets.filter(isMacTarget);
  const targetDisabledReason = !localMacProfile
    ? "This macro was not made on a Mac."
    : capabilities.targetControl.state !== "available"
      ? (capabilities.targetControl.detail ?? "Your Mac does not let this app bring windows to the front yet.")
      : capabilities.userSession.state !== "active"
        ? (capabilities.userSession.detail ?? "Your screen is locked, or another user is signed in.")
        : capabilities.secureInput.state !== "clear"
          ? (capabilities.secureInput.detail ?? "An app is protecting what you type, so no window can be chosen now.")
          : null;
  const nativeDisabledReason = summary.reason;
  const candidateEnabled = finalCandidateGate.enabled && localMacProfile;
  const localDevelopmentBuild = finalCandidateGate.gate === "macos-local-development";
  const candidateCommonReady =
    capabilities.inputCleanup.state === "verified" &&
    capabilities.hotkeys.state === "available" &&
    capabilities.secureInput.state === "clear" &&
    capabilities.userSession.state === "active";
  const candidateRecordingReady =
    !externalBusy && !recoveryNeedsTarget &&
    candidateEnabled &&
    finalCandidateGate.nativeRecording &&
    capabilities.recording.state === "available" &&
    candidateCommonReady;
  const candidatePlaybackReady =
    !externalBusy && !recoveryNeedsTarget &&
    candidateEnabled &&
    finalCandidateGate.selectedWindowPlayback &&
    capabilities.inputPosting.state === "available" &&
    capabilities.targetControl.state === "available" &&
    candidateCommonReady;
  const candidateRecordingOwnsDraft = candidateRecording?.macroProfile?.id === draft?.id;
  const candidateRecordingActive =
    (candidateRecording?.active ?? false) && candidateRecordingOwnsDraft;
  const candidateRecordingBlocksNative =
    (candidateRecording?.active ?? false) || (candidateRecording?.draftRetained ?? false);
  const draftEditingDisabled = externalBusy || !localMacProfile || candidatePending || draftEditPending ||
    candidateRecordingBlocksNative || selectionPending || playback.state !== "idle";
  const timingSelection = useMemo(() => new Set(timingAll
    ? draft?.steps.map((step) => step.id) ?? [] : selectedStepId ? [selectedStepId] : []),
  [timingAll, draft?.steps, selectedStepId]);
  const timingPreview = useMemo(() => {
    if (!timingOpen || !draft || !timingSelection.size) return null;
    try {
      if (!timingValue.trim()) throw new Error("Enter a timing value.");
      return { result: previewSchemaV2BulkTiming(draft.steps, timingSelection,
        { kind: timingKind, fields: timingFields, value: Number(timingValue) }), error: null };
    } catch (error) {
      return { result: null, error: error instanceof Error ? error.message : String(error) };
    }
  }, [draft, timingSelection, timingKind, timingFields, timingValue, timingOpen]);

  // All history contains input steps only; undo cannot restore a stale target,
  // recording session, permission, or native playback state.
  const commitDraftSteps = async (
    steps: readonly SchemaV2InputStep[], label: string, selectedId = selectedStepId,
    historyDirection?: "undo" | "redo",
    ownedRevision?: number,
  ) => {
    if (!draft || !localMacProfile || candidatePendingRef.current || selectionPendingRef.current ||
        candidateRecordingRef.current?.active || candidateRecordingRef.current?.draftRetained ||
        playback.state !== "idle") return false;
    if (ownedRevision === undefined && (draftEditingDisabled || draftEditLock.current)) return false;
    if (ownedRevision !== undefined && ownedRevision !== editRevision.current) return false;
    const revision = ownedRevision ?? ++editRevision.current;
    const before = draft.steps;
    setDraftEditBusy(true);
    try {
      await validateMacosDraftSteps(draft, steps);
      if (revision !== editRevision.current) return false;
      setDraft((current) => current ? {
        ...current, steps: structuredClone(steps), updatedAt: new Date().toISOString(),
      } : current);
      setEditHistory((history) => historyDirection === "undo" ? commitUndo(history) :
        historyDirection === "redo" ? commitRedo(history) : pushEditorHistory(history, before, steps, label));
      setSelectedStepId(steps.some((step) => step.id === selectedId) ? selectedId : steps[0]?.id ?? null);
      setDraftChanged(true);
      setAdvancedKeyEdit(false);
      onStatus(original && sameMacro({ ...draft, steps: [...steps] }, original) ? `${label}. Nothing is left to save.` : `${label}. Not saved yet.`);
      return true;
    } catch (error) {
      if (revision === editRevision.current) onError(error);
      return false;
    } finally {
      if (revision === editRevision.current) setDraftEditBusy(false);
    }
  };

  const navigateDraftHistory = (direction: "undo" | "redo") => {
    const entry = direction === "undo" ? peekUndo(editHistory) : peekRedo(editHistory);
    if (entry) void commitDraftSteps(entry.snapshot, `${direction === "undo" ? "Undo" : "Redo"}: ${entry.label}`, selectedStepId, direction);
  };

  const copyDraftInput = async () => {
    if (!draft || draftEditingDisabled || draftEditLock.current || candidatePendingRef.current ||
        selectionPendingRef.current || !selectedStepId) return;
    const revision = ++editRevision.current;
    setDraftEditBusy(true);
    try {
      const copied = await copySchemaV2InputSteps(draft, new Set([selectedStepId]));
      if (revision !== editRevision.current) return;
      setInputClipboard(copied);
      onStatus("Copied. Its check is not copied.");
    } catch (error) {
      if (revision === editRevision.current) onError(error);
    } finally {
      if (revision === editRevision.current) setDraftEditBusy(false);
    }
  };

  const insertDraftInput = async (duplicate: boolean) => {
    if (!draft || draftEditingDisabled || draftEditLock.current || candidatePendingRef.current || selectionPendingRef.current) return;
    const revision = ++editRevision.current;
    setDraftEditBusy(true);
    try {
      const clipboard = duplicate ? await copySchemaV2InputSteps(draft, new Set(selectedStepId ? [selectedStepId] : [])) : inputClipboard;
      const index = selectedStepId ? draft.steps.findIndex((step) => step.id === selectedStepId) + 1 : draft.steps.length;
      const result = await pasteSchemaV2InputSteps(draft, index, clipboard);
      if (revision !== editRevision.current) return;
      await commitDraftSteps(result.steps, duplicate ? "Duplicate input" : "Paste input", result.selectedId, undefined, revision);
    } catch (error) {
      if (revision === editRevision.current) onError(error);
    } finally {
      if (revision === editRevision.current) setDraftEditBusy(false);
    }
  };

  useEffect(() => {
    const handleKey = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      if (draftEditingDisabled || (!event.ctrlKey && !event.metaKey) || event.altKey ||
          target?.closest("input, textarea, select, [contenteditable='true']")) return;
      if (event.key.toLowerCase() === "z") {
        const direction = event.shiftKey ? "redo" : "undo";
        if (direction === "undo" ? peekUndo(editHistory) : peekRedo(editHistory)) {
          event.preventDefault();
          navigateDraftHistory(direction);
        }
      }
    };
    window.addEventListener("keydown", handleKey);
    return () => window.removeEventListener("keydown", handleKey);
  });

  const saveDraft = async () => {
    if (!draft || !draftChanged || draftEditingDisabled || draftEditLock.current ||
        candidatePendingRef.current || selectionPendingRef.current) return;
    candidatePendingRef.current = true;
    setCandidatePending(true);
    const workspace = workspaceRevision.current;
    const storageKey = summary.storageKey;
    try {
      const saved = await saveMacosMacro(storageKey, {
        ...draft, name: draft.name.trim(),
      });
      appliedRecovery.current.delete(`macos:${storageKey}`);
      recovery.remove(`macos:${storageKey}`);
      const offer = recovery.pending.find(({ id }) => id === `macos:${storageKey}`);
      if (offer?.kind === "macos" && sameMacro(offer.draft, saved.profile)) recovery.discard(offer.id);
      if (candidateRecordingRef.current?.macroProfile?.id === saved.profile.id) {
        candidateRecordingRef.current = null;
        setCandidateRecording(null);
      }
      if (workspace === workspaceRevision.current) {
        savedStorageKey.current = saved.summary.storageKey;
        // The library changes the storage key at once. Without this, the page would
        // keep the saved macro as an unsaved change under its new key.
        flushSync(() => {
          setOriginal(saved.profile);
          setDraft(copyProfile(saved.profile));
          setDraftChanged(false);
        });
      }
      onSaved(storageKey, saved.summary);
      onStatus(`${saved.summary.name} saved`);
    } catch (error) {
      onError(error);
    } finally {
      candidatePendingRef.current = false;
      setCandidatePending(false);
    }
  };

  const toggleCandidateRecording = async () => {
    if (externalBusy || (!candidateRecordingBlocksNative && recoveryNeedsTarget)) return;
    if (!draft || draftEditLock.current || candidatePendingRef.current || selectionPendingRef.current) return;
    candidatePendingRef.current = true;
    onBegin();
    const workspace = workspaceRevision.current;
    setCandidatePending(true);
    try {
      const status = candidateRecordingActive || candidateRecording?.draftRetained
        ? await finishFinalCandidateMacosRecording(
            emergencyGeneration,
            candidateRecording?.sessionId ?? "",
          )
        : await startFinalCandidateMacosRecording(draft, emergencyGeneration);
      candidateRecordingRef.current = status;
      setCandidateRecording(status);
      if (status.active) {
        beforeRecording.current = null;
        onStatus("Recording. Your clicks and keys go into the macro.");
      } else if (status.macroProfile?.id === draft.id && workspace === workspaceRevision.current) {
        const taken = takeRecording(status);
        beforeRecording.current = null;
        onStatus(taken ? "Your recording is in the macro. Not saved yet." : NOTHING_RECORDED);
      }
    } catch (error) {
      onError(error);
    } finally {
      candidatePendingRef.current = false;
      setCandidatePending(false);
    }
  };

  const runCandidate = async () => {
    if (externalBusy || recoveryNeedsTarget) return;
    if (!draft || draftEditLock.current || candidatePendingRef.current || selectionPendingRef.current) return;
    candidatePendingRef.current = true;
    setCandidatePending(true);
    onBegin();
    try {
      await playFinalCandidateMacosProfile(draft, emergencyGeneration);
    } catch (error) {
      onError(error);
    } finally {
      candidatePendingRef.current = false;
      setCandidatePending(false);
    }
  };

  const discardCandidateRecording = async () => {
    if (draftEditLock.current || candidatePendingRef.current || selectionPendingRef.current) return;
    candidatePendingRef.current = true;
    setCandidatePending(true);
    try {
      const status = await discardFinalCandidateMacosRecording();
      candidateRecordingRef.current = status;
      setCandidateRecording(status);
      // The recorded steps are shown while the user decides, so the old ones have to come back.
      const before = beforeRecording.current;
      beforeRecording.current = null;
      if (before?.draft) {
        editRevision.current += 1;
        setEditHistory(before.editHistory);
        setDraft(copyProfile(before.draft));
        setSelectedStepId(before.draft.steps[0]?.id ?? null);
      }
      onStatus("The recording was thrown away.");
    } catch (error) {
      onError(error);
    } finally {
      candidatePendingRef.current = false;
      setCandidatePending(false);
    }
  };

  const selectTarget = async (nextSelectionId: string) => {
    if (externalBusy) return;
    if (!original || !draft || !nextSelectionId || draftEditLock.current ||
        candidatePendingRef.current || selectionPendingRef.current) return;
    const revision = ++selectionRevision.current;
    selectionPendingRef.current = revision;
    setSelectionPending(true);
    setSelectionError(null);
    try {
      const outcome = await selectMacosTarget(nextSelectionId);
      if (revision !== selectionRevision.current) return;
      if (outcome.status === "rejected") {
        setSelectionId("");
        setDraft((current) => current ? { ...current, target: original.target } : current);
        // The detail says more only when the reason is not known.
        setSelectionError([targetSelectionFailureLabel(outcome.reason), outcome.reason === "backendError" ? outcome.detail : ""].filter(Boolean).join(" "));
        return;
      }
      setSelectionId(outcome.selectionId);
      setRecoveryNeedsTarget(false);
      setDraft((current) => current ? {
        ...current,
        target: { kind: "window", ...outcome.target },
        updatedAt: new Date().toISOString(),
      } : current);
      // The window has to be chosen again each time, so this alone is nothing to save.
      onStatus(`It will run in ${outcome.label}.`);
    } catch (error) {
      if (revision === selectionRevision.current) onError(error);
    } finally {
      if (selectionPendingRef.current === revision) {
        selectionPendingRef.current = null;
        setSelectionPending(false);
        if (revision === selectionRevision.current) restoreTargetFocus.current = true;
      }
    }
  };

  const refreshTargets = async () => {
    if (externalBusy) return;
    if (draftEditLock.current || candidatePendingRef.current || selectionPendingRef.current) return;
    const revision = ++selectionRevision.current;
    selectionPendingRef.current = revision;
    setSelectionPending(true);
    try {
      await onRefreshTargets();
      if (revision === selectionRevision.current && original) {
        setSelectionId("");
        setDraft((current) => current ? { ...current, target: original.target } : current);
        setSelectionError(selectionId ? "The list is new. Choose the window again." : null);
      }
    } finally {
      if (selectionPendingRef.current === revision) {
        selectionPendingRef.current = null;
        setSelectionPending(false);
      }
    }
  };

  const beginAdvancedKeyEdit = () => {
    if (draftEditingDisabled) return;
    if (!selectedStep || (selectedStep.type !== "keyDown" && selectedStep.type !== "keyUp")) return;
    if (selectedStep.key.platform !== "macos") return;
    setKeyCodeDraft(String(selectedStep.key.keyCode));
    setKeyCodeError(null);
    setAdvancedKeyEdit(true);
  };

  const applyAdvancedKeyEdit = () => {
    if (!draft || !selectedStep || draftEditingDisabled) return;
    const parsed = keyCodeDraft.trim() === "" ? Number.NaN : Number(keyCodeDraft);
    const validation = validateMacosKeyCode(parsed);
    if (validation) {
      setKeyCodeError(validation);
      return;
    }
    const steps = draft.steps.map((step): SchemaV2InputStep => {
      if (step.id !== selectedStep.id || (step.type !== "keyDown" && step.type !== "keyUp")) {
        return step;
      }
      if (step.key.platform !== "macos") return step;
      return {
        ...step,
        // The old name belongs to the old key.
        key: { ...step.key, keyCode: schemaV2U16(parsed), label: `macOS key code ${parsed}` },
      };
    });
    void commitDraftSteps(steps, "Key changed");
    setKeyCodeError(null);
  };

  const changePlayback = (change: Partial<InspectedSchemaV2MacroProfile["playback"]>) => {
    setDraft((current) => current ? { ...current, playback: withMacPlayback(current.playback, change) } : current);
    setDraftChanged(true);
  };
  const changeClicker = (change: Partial<MacClicker>) => {
    if (draftEditingDisabled) return;
    editRevision.current += 1;
    // Undo brings back steps only, which would not fit the settings that changed with them.
    setEditHistory(createEditorHistory());
    setDraft((current) => {
      const clicker = current && readMacClicker(current);
      return clicker ? applyMacClicker(current, { ...clicker, ...change }) : current;
    });
    setDraftChanged(true);
  };
  const showAsSteps = (on: boolean) => {
    setShownAsSteps(summary.id, on);
    setAsSteps(on);
  };

  if (loadError) {
    return (
      <section className="inactive-workspace" aria-labelledby="inactive-macro-heading">
        <h2 id="inactive-macro-heading">{summary.name}</h2>
        <div className="status-alert" role="alert">{loadError}</div>
        <button className="secondary-button" onClick={() => onExportUnchanged().catch(onError)}>
          <Download size={16} /> Save to a file
        </button>
      </section>
    );
  }

  if (!draft) {
    return (
      <section className="inactive-workspace" aria-label="Opening the macro">
        <div className="operation-progress" role="status">
          <RefreshCw size={14} className="spin" /> Opening it.
        </div>
      </section>
    );
  }

  const isClicker = localMacProfile && readMacClicker(draft) !== null;
  const clicker = isClicker && !asSteps && !candidateRecordingActive ? readMacClicker(draft) : null;
  const conflict = macRunConflict(draft);

  return (
    <>
      <section className="main-panel schema-v2-main" aria-labelledby="inactive-macro-heading">
        {recoveryNeedsTarget && <p className="note ok" role="status">Your unsaved change is back. Choose the window again before you record or run it.</p>}
        <div className="toolbar">
          <div className="target-control">
            <Crosshair size={17} />
            <select
              ref={targetSelectRef}
              aria-label="Window to run in"
              aria-describedby="mac-target-help"
              value={selectionId}
              disabled={externalBusy || Boolean(targetDisabledReason) || selectionPending || draftEditPending}
              onChange={(event) => selectTarget(event.target.value)}
            >
              <option value="">Choose a window…</option>
              {macTargets.map((target) => (
                <option key={target.targetId} value={target.targetId}>{target.label}</option>
              ))}
            </select>
            <button
              className="icon-button"
              onClick={() => refreshTargets().catch(onError)}
              aria-label="Refresh the list of windows"
              title="Refresh the list of windows"
              disabled={draftEditPending}
            >
              <RefreshCw size={16} />
            </button>
          </div>
          <div className="transport" aria-label="Record and run">
            {!clicker && <button
              className="record-button"
              disabled={
                (!candidateRecordingActive && !candidateRecordingReady) ||
                candidatePending ||
                selectionPending ||
                draftEditPending ||
                playback.state !== "idle" ||
                ((candidateRecording?.active ?? false) && !candidateRecordingOwnsDraft) ||
                Boolean(candidateRecording?.draftRetained)
              }
              aria-describedby={
                !candidateRecordingActive && !candidateRecordingReady
                  ? "mac-target-help"
                  : undefined
              }
              onClick={() => void toggleCandidateRecording()}
            >
              {candidateRecordingActive ? <Square size={16} /> : <Circle size={16} />}
              {candidateRecordingActive ? "Stop recording" : "Record"}
            </button>}
            <button
              className="primary-button"
              disabled={
                !candidatePlaybackReady ||
                candidatePending ||
                selectionPending ||
                draftEditPending ||
                candidateRecordingBlocksNative ||
                playback.state !== "idle" ||
                !selectionId ||
                draft.target.kind !== "window"
              }
              aria-describedby={!candidatePlaybackReady ? "mac-target-help" : undefined}
              onClick={() => void runCandidate()}
            >
              <Play size={16} /> Run
            </button>
            {candidateRecording?.draftRetained && candidateRecordingOwnsDraft && (
              <button
                className="secondary-button"
                disabled={candidatePending}
                onClick={() => void discardCandidateRecording()}
              >
                <Ban size={16} /> Throw the recording away
              </button>
            )}
            {candidateRecording?.draftRetained && candidateRecordingOwnsDraft && (
              <button
                className="primary-button"
                disabled={candidatePending}
                onClick={() => void toggleCandidateRecording()}
              >
                Keep the recording
              </button>
            )}
            <button
              className="icon-button danger"
              onClick={() => onStopPlayback().catch(onError)}
              disabled={playback.state === "idle"}
              aria-label="Stop playback"
              title="Stop playback"
            >
              <Square size={16} />
            </button>
          </div>
        </div>

        {!candidateEnabled && (
          <div className="inactive-safety-note" role="status" aria-live="polite" aria-atomic="true">
            <Ban size={20} />
            <p id="mac-target-help">{nativeDisabledReason}</p>
          </div>
        )}
        <p id="mac-target-help" className="inline-help">
          {candidateEnabled && (localDevelopmentBuild ? "This is a test build. " : "This is a build for testing only. ")}
          Clicks and keys only go to the window you choose. Choose it again each time you open the app.
        </p>

        <NativeStateStrip
          states={nativeSafetyStates(capabilities, pendingCapabilityRequests)}
          onRetry={onRetryNativeStatus}
          onRequestCapability={(capability) => {
            void onRequestCapability(capability).catch(onError);
          }}
          onOpenCapabilitySettings={(capability) => {
            void onOpenCapabilitySettings(capability).catch(onError);
          }}
        />

        {targetDisabledReason && <p className="inline-help">{targetDisabledReason}</p>}
        <IssueAlert issue={issue} />
        {selectionError && (
          <div className="status-alert" role="alert" aria-live="assertive">
            <span>{selectionError}</span>
          </div>
        )}
        {candidateRecordingBlocksNative && !candidateRecordingOwnsDraft && (
          <div className="status-alert" role="alert">
            Another macro still has a recording that is not finished. Go back to it and keep the
            recording or throw it away.
          </div>
        )}

        <div className="timeline-header">
          <div>
            <h2 id="inactive-macro-heading">{draft.name}</h2>
            <p>{schemaV2TargetLabel(draft.target)}</p>
          </div>
          <div className="timeline-actions">
            {localMacProfile && <>
              <button
                className="primary-button"
                disabled={draftEditingDisabled || !draftChanged || !draft.name.trim()}
                onClick={() => void saveDraft()}
              >
                <Save size={16} /> Save
              </button>
              <button
                className="secondary-button danger"
                disabled={draftEditingDisabled}
                onClick={() => void onDelete()}
              >
                <Trash2 size={16} /> Delete
              </button>
            </>}
            <button className="secondary-button" disabled={externalBusy} onClick={() => onExportUnchanged().catch(onError)}>
              <Download size={16} /> Save to a file
            </button>
            <button
              className="secondary-button"
              disabled={externalBusy || !draftChanged || draftEditPending}
              aria-describedby={!draftChanged ? "draft-export-reason" : undefined}
              onClick={() => onExportDraft(draft)}
            >
              <Download size={16} /> Save the unsaved version to a file
            </button>
          </div>
        </div>
        {!draftChanged && (
          <span id="draft-export-reason" className="visually-hidden">
            Nothing has changed since you last saved.
          </span>
        )}

        {clicker ? <MacClickerFields clicker={clicker} disabled={draftEditingDisabled} resetToken={emergencyGeneration} onChange={changeClicker} onError={onError} onShowSteps={() => showAsSteps(true)} />
        : <div className="timeline schema-v2-timeline" aria-label="Steps">
        <div className="timeline-editing-tools" aria-label="Change the steps">
          <div className="button-row">
            {isClicker && <button className="secondary-button" onClick={() => showAsSteps(false)}>Show as a clicker</button>}
            <button className="icon-button" aria-label="Undo" title="Undo (Command+Z)"
              disabled={draftEditingDisabled || !peekUndo(editHistory)} onClick={() => navigateDraftHistory("undo")}><Undo2 size={16} /></button>
            <button className="icon-button" aria-label="Redo" title="Redo (Command+Shift+Z)"
              disabled={draftEditingDisabled || !peekRedo(editHistory)} onClick={() => navigateDraftHistory("redo")}><Redo2 size={16} /></button>
            <button className="secondary-button" disabled={draftEditingDisabled || !selectedStep} onClick={() => void copyDraftInput()}>Copy</button>
            <button className="secondary-button" disabled={draftEditingDisabled || !inputClipboard.length} onClick={() => void insertDraftInput(false)}>Paste</button>
            <button className="secondary-button" disabled={draftEditingDisabled || !selectedStep} onClick={() => void insertDraftInput(true)}>Duplicate</button>
            <button className="secondary-button" disabled={draftEditingDisabled || !draft.steps.length} aria-expanded={timingOpen} onClick={() => setTimingOpen(!timingOpen)}>Change the timing</button>
          </div>
          {draftEditPending && <p role="status">Checking the steps.</p>}
          {timingOpen && <fieldset className="bulk-timing" disabled={draftEditingDisabled}>
            <legend>Change the timing</legend>
            <label className="checkbox-field"><input type="checkbox" checked={timingAll} onChange={(event) => setTimingAll(event.target.checked)} /> All steps</label>
            <div className="button-row">
              <label className="field"><span>What to do</span><select value={timingKind} onChange={(event) => {
                const kind = event.target.value as BulkTimingChange["kind"];
                setTimingKind(kind); setTimingValue(kind === "scale" ? "1" : "100");
              }}><option value="scale">Make faster or slower</option><option value="cap">Shorten long waits</option><option value="set">Set every wait</option></select></label>
              <label className="field"><span>Which waits</span><select value={timingFields} onChange={(event) => setTimingFields(event.target.value as BulkTimingChange["fields"])}><option value="both">All waits</option><option value="delays">Only waits before a step</option><option value="waits">Only wait steps</option></select></label>
              <label className="field"><span>{timingKind === "scale" ? "Times as long" : "Milliseconds"}</span><input type="number" min="0" step={timingKind === "scale" ? "0.1" : "1"} value={timingValue} onChange={(event) => setTimingValue(event.target.value)} /></label>
            </div>
            {timingPreview?.error && <p className="field-error" role="alert">{timingPreview.error}</p>}
            {timingPreview?.result && <p role="status">{timingPreview.result.changedCount} steps change. They take {shortTime(timingPreview.result.afterMs)} instead of {shortTime(timingPreview.result.beforeMs)}.</p>}
            <button className="primary-button" disabled={!timingPreview?.result?.changedCount} onClick={() => {
              if (timingPreview?.result) void commitDraftSteps(timingPreview.result.steps, "Timing changed").then((changed) => { if (changed) setTimingOpen(false); });
            }}>Change it</button>
          </fieldset>}
        </div>

          {draft.steps.map((step, index) => {
            const presentation = schemaV2StepPresentation(step as SchemaV2InputStep, draft.platform);
            const keyStep = step.type === "keyDown" || step.type === "keyUp";
            return (
              <button
                key={step.id}
                className={`schema-v2-row ${selectedStepId === step.id ? "selected" : ""}`}
                onClick={() => {
                  setSelectedStepId(step.id);
                  setAdvancedKeyEdit(false);
                  setKeyCodeError(null);
                }}
                aria-label={`Step ${index + 1}: ${presentation.title}`}
              >
                <span className="step-index">{index + 1}</span>
                <span className="step-icon">
                  {keyStep ? <Keyboard size={18} /> : <MousePointer2 size={18} />}
                </span>
                <span className="step-copy">
                  <strong>{presentation.title}</strong>
                  <span>{stepDetail(step, presentation.detail)}</span>
                </span>
                {cannotRun(presentation.support) && <span className="support-badge unsupported">Can’t run here</span>}
                {cannotRun(presentation.support) && presentation.supportReason && (
                  <span className="step-support-reason">{presentation.supportReason}</span>
                )}
              </button>
            );
          })}
        </div>}
      </section>

      <aside className="inspector schema-v2-inspector" tabIndex={0} aria-label="About this macro">
        <div className="inspector-heading">
          <h2>About this macro</h2>
          {!clicker && <span>{draft.steps.length} steps</span>}
        </div>
        {localMacProfile && (
          <label className="field">
            <span>Macro name</span>
            <input
              value={draft.name}
              autoCorrect="off"
              autoCapitalize="none"
              spellCheck={false}
              disabled={draftEditingDisabled}
              aria-invalid={!draft.name.trim()}
              onChange={(event) => {
                const name = event.target.value;
                setDraft((current) => current ? { ...current, name } : current);
                setDraftChanged(true);
              }}
            />
          </label>
        )}
        <MacProblemsPanel macro={draft} onSelectStep={setSelectedStepId} />
        <MacWalkPanel macro={draft} onSelectStep={setSelectedStepId} resetToken={emergencyGeneration} />
        {localMacProfile && <fieldset disabled={draftEditingDisabled}>
          <legend>How it runs</legend>
          {!clicker && <label className="checkbox-field"><input type="checkbox" checked={Boolean(draft.playback.runUntilStopped)} onChange={(event) => changePlayback({ runUntilStopped: event.target.checked })} /> Run until I stop it</label>}
          {!clicker && !draft.playback.runUntilStopped && <NumberField label="How many times" value={draft.playback.repeatCount} min={1} max={4_294_967_295} whole
            onChange={(value) => changePlayback({ repeatCount: schemaV2U32(value) })} />}
          <NumberField label="Seconds before it starts" value={draft.playback.initialDelayMs / 1_000} min={0} max={MAX_SECONDS}
            onChange={(value) => changePlayback({ initialDelayMs: milliseconds(value) })} />
          {!clicker && <>
            <NumberField label="Seconds between two runs" value={draft.playback.repeatDelayMs / 1_000} min={draft.playback.runUntilStopped ? MIN_UNTIL_STOPPED_DELAY_MS / 1_000 : 0} max={MAX_SECONDS}
              onChange={(value) => changePlayback({ repeatDelayMs: milliseconds(value) })} />
            <label className="checkbox-field"><input type="checkbox" checked={Boolean(draft.playback.useCurrentPosition)} disabled={isClicker} aria-describedby={isClicker ? "clicker-place-help" : undefined} onChange={(event) => changePlayback({ useCurrentPosition: event.target.checked })} /> Click where my pointer is</label>
            {isClicker && <p id="clicker-place-help" className="inline-help">Press Show as a clicker to choose where it clicks.</p>}
            {draft.playback.durationMs !== null && <NumberField label="Minutes until it stops" value={draft.playback.durationMs / 60_000} min={1 / 60} max={MAX_SECONDS / 60}
              onChange={(value) => changePlayback({ durationMs: milliseconds(value * 60) })} />}
            {conflict && <p className="field-error" role="status">{conflict}</p>}
          </>}
        </fieldset>}

        {!clicker && <div className="section-title"><Keyboard size={16} /> Selected step</div>}
        {!clicker && !selectedStep && <div className="empty-state">Click a step to see more about it.</div>}
        {!clicker && selectedStep && (() => {
          const presentation = schemaV2StepPresentation(selectedStep as SchemaV2InputStep, draft.platform);
          const macKey = (selectedStep.type === "keyDown" || selectedStep.type === "keyUp") &&
            selectedStep.key.platform === "macos" ? selectedStep.key : null;
          return (
            <div className="selected-step-inspection">
              <strong>{presentation.title}</strong>
              <p>{stepDetail(selectedStep, presentation.detail)}</p>
              {cannotRun(presentation.support) && presentation.supportReason && <p className="field-error">{presentation.supportReason}</p>}
              {macKey && (
                <details className="advanced-native-details" open={advancedKeyEdit}>
                  <summary>Change the key</summary>
                  {!advancedKeyEdit ? (
                    <>
                      <p>{macKeyName(macKey)} has the Mac key code {macKey.keyCode}.</p>
                      <button
                        className="secondary-button"
                        disabled={draftEditingDisabled}
                        aria-describedby={!localMacProfile ? "foreign-key-edit-reason" : undefined}
                        onClick={beginAdvancedKeyEdit}
                      >
                        Change the key code
                      </button>
                      {!localMacProfile && (
                        <span id="foreign-key-edit-reason" className="inline-help">
                          This macro was not made on a Mac.
                        </span>
                      )}
                    </>
                  ) : (
                    <div className="stack">
                      <label className="field">
                        <span>Mac key code</span>
                        <input
                          autoFocus
                          type="number"
                          min="0"
                          max="65535"
                          value={keyCodeDraft}
                          disabled={draftEditingDisabled}
                          aria-invalid={Boolean(keyCodeError)}
                          onChange={(event) => setKeyCodeDraft(event.target.value)}
                        />
                      </label>
                      {keyCodeError && <div className="field-error" role="alert">{keyCodeError}</div>}
                      <div className="button-row">
                        <button className="secondary-button" onClick={() => setAdvancedKeyEdit(false)}>Cancel</button>
                        <button className="primary-button" disabled={draftEditingDisabled} onClick={applyAdvancedKeyEdit}>Change it</button>
                      </div>
                    </div>
                  )}
                </details>
              )}
            </div>
          );
        })()}

        {draft.platform === "macos" && <MacChecksPanel macroId={draft.id} steps={draft.steps} target={draft.target} disabled={candidatePending || Boolean(candidateRecording?.active) || playback.state!=="idle"} emergencyGeneration={emergencyGeneration} />}
        <label className="field fill">
          <span>Notes</span>
          <textarea value={draft.notes} readOnly />
        </label>
        <p className="playback-help">
          {localMacProfile
            ? "Nothing is kept until you press Save."
            : "This macro was not made on a Mac, so you can only look at it and save it to a file."}
        </p>
      </aside>
    </>
  );
}
