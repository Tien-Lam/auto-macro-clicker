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
import { VisualConditionsPanel } from "./visual-conditions-panel";
import { MacroDiagnosticsPanel } from "./macro-diagnostics-panel";
import { MacroPreviewPanel } from "./macro-preview-panel";
import {
  nativeSafetyStates,
  schemaV2StepPresentation,
  schemaV2TargetLabel,
  schemaV2TriggerLabel,
  targetSelectionFailureLabel,
  validateMacosKeyCode,
} from "./platform-ux";
import { schemaV2U16 } from "./types";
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

function isMacTarget(target: TargetWindow): target is Extract<TargetWindow, { platform: "macos" }> {
  return "platform" in target && target.platform === "macos";
}

function copyProfile(profile: InspectedSchemaV2MacroProfile): InspectedSchemaV2MacroProfile {
  return structuredClone(profile);
}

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
          !candidateProfile?.active && candidateProfile?.macroProfile?.id === profile.id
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
    recovery.capture({ id: `macos:${summary.storageKey}`, kind: "macos", sourceId: summary.storageKey,
      sourceRevision: recoverySourceRevision(original), label: original.name, draft });
  }, [draft, original, draftChanged, summary.id, summary.storageKey, recovery.capture]);

  useEffect(() => {
    if (!finalCandidateGate.enabled) {
      candidateRecordingRef.current = null;
      setCandidateRecording(null);
      return;
    }
    let disposed = false;
    let unlisten: (() => void) | undefined;
    const applyStatus = (status: FinalCandidateRecordingStatus) => {
      if (!disposed) {
        editRevision.current += 1;
        setDraftEditBusy(false);
        candidateRecordingRef.current = status;
        setCandidateRecording(status);
        if (!status.active && status.macroProfile?.id === summary.id) {
          editRevision.current += 1;
          setEditHistory(createEditorHistory());
          setDraft(copyProfile(status.macroProfile));
          setDraftChanged(true);
        }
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
  }, [finalCandidateGate.enabled, onError, summary.id]);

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
        "The Mac target selection was invalidated by a permission or session transition. Explicitly reselect it.",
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
    ? "Target reselection is available only for a macOS profile on a Mac host."
    : capabilities.targetControl.state !== "available"
      ? (capabilities.targetControl.detail ?? "Target control permission is unavailable.")
      : capabilities.userSession.state !== "active"
        ? (capabilities.userSession.detail ?? "The active user session is unavailable.")
        : capabilities.secureInput.state !== "clear"
          ? (capabilities.secureInput.detail ?? "Secure Input prevents target selection.")
          : null;
  const nativeDisabledReason = summary.reason;
  const candidateEnabled = finalCandidateGate.enabled && localMacProfile;
  const localDevelopmentBuild = finalCandidateGate.gate === "macos-local-development";
  const validationBuildLabel = localDevelopmentBuild
    ? "Local macOS development build"
    : "Final Phase candidate";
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
      onStatus(`${label}. Not saved yet.`);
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
      onStatus("Draft input copied inside this app session; visual conditions are not copied.");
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
      if (candidateRecordingRef.current?.macroProfile?.id === saved.profile.id) {
        candidateRecordingRef.current = null;
        setCandidateRecording(null);
      }
      if (workspace === workspaceRevision.current) {
        savedStorageKey.current = saved.summary.storageKey;
        setOriginal(saved.profile);
        setDraft(copyProfile(saved.profile));
        setDraftChanged(false);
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
    if (externalBusy || (!candidateRecordingActive && recoveryNeedsTarget)) return;
    if (!draft || draftEditLock.current || candidatePendingRef.current || selectionPendingRef.current) return;
    candidatePendingRef.current = true;
    const workspace = workspaceRevision.current;
    setCandidatePending(true);
    try {
      const status = candidateRecordingActive
        ? await finishFinalCandidateMacosRecording(
            emergencyGeneration,
            candidateRecording?.sessionId ?? "",
          )
        : await startFinalCandidateMacosRecording(draft, emergencyGeneration);
      candidateRecordingRef.current = status;
      setCandidateRecording(status);
      if (!status.active && status.macroProfile?.id === draft.id && workspace === workspaceRevision.current) {
        editRevision.current += 1;
        setEditHistory(createEditorHistory());
        const recordedProfile = status.macroProfile;
        setDraft((current) => current?.id === recordedProfile.id ? copyProfile(recordedProfile) : current);
        setSelectedStepId(status.macroProfile.steps[0]?.id ?? null);
        setDraftChanged(true);
        onStatus("Recording added to the draft. Not saved yet.");
      } else {
        onStatus(`${validationBuildLabel} recording started.`);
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
    try {
      await playFinalCandidateMacosProfile(draft, emergencyGeneration);
      onStatus(`${validationBuildLabel} playback started.`);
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
      onStatus(`${validationBuildLabel} recording draft discarded.`);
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
        setSelectionError(`${targetSelectionFailureLabel(outcome.reason)} ${outcome.detail}`);
        return;
      }
      setSelectionId(outcome.selectionId);
      setRecoveryNeedsTarget(false);
      setDraft((current) => current ? {
        ...current,
        target: { kind: "window", ...outcome.target },
        updatedAt: new Date().toISOString(),
      } : current);
      setDraftChanged(true);
      onStatus(`Selected ${outcome.label}. Not saved yet.`);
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
        setSelectionError("Targets were refreshed. Explicitly reselect the exact Mac window.");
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
        key: { ...step.key, keyCode: schemaV2U16(parsed) },
      };
    });
    void commitDraftSteps(steps, "Mac key code updated");
    setKeyCodeError(null);
  };

  if (loadError) {
    return (
      <section className="inactive-workspace" aria-labelledby="inactive-macro-heading">
        <h2 id="inactive-macro-heading">{summary.name}</h2>
        <div className="status-alert" role="alert">{loadError}</div>
        <button className="secondary-button" onClick={() => onExportUnchanged().catch(onError)}>
          <Download size={16} /> Export unchanged
        </button>
      </section>
    );
  }

  if (!draft) {
    return (
      <section className="inactive-workspace" aria-label="Loading inactive schema v2 macro">
        <div className="operation-progress" role="status">
          <RefreshCw size={14} className="spin" /> Loading validated schema v2 inspection…
        </div>
      </section>
    );
  }

  return (
    <>
      <section className="main-panel schema-v2-main" aria-labelledby="inactive-macro-heading">
        {recoveryNeedsTarget && <p className="status-alert" role="status">Recovered unsaved draft. Explicitly reselect a Mac target before any native activity.</p>}
        <div className="toolbar">
          <div className="target-control">
            <Crosshair size={17} />
            <select
              ref={targetSelectRef}
              aria-label="Mac target window"
              aria-describedby="mac-target-help"
              value={selectionId}
              disabled={externalBusy || Boolean(targetDisabledReason) || selectionPending || draftEditPending}
              onChange={(event) => selectTarget(event.target.value)}
            >
              <option value="">Reselect exact Mac window…</option>
              {macTargets.map((target) => (
                <option key={target.targetId} value={target.targetId}>{target.label}</option>
              ))}
            </select>
            <button
              className="icon-button"
              onClick={() => refreshTargets().catch(onError)}
              aria-label="Refresh Mac targets"
              title="Refresh Mac targets"
              disabled={draftEditPending}
            >
              <RefreshCw size={16} />
            </button>
          </div>
          <div className="transport" aria-label="Inactive macro transport">
            <button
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
                  ? "inactive-native-reason"
                  : undefined
              }
              onClick={() => void toggleCandidateRecording()}
            >
              {candidateRecordingActive ? <Square size={16} /> : <Circle size={16} />}
              {candidateRecordingActive ? "Stop recording" : "Record"}
            </button>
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
              aria-describedby={!candidatePlaybackReady ? "inactive-native-reason" : undefined}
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
                <Ban size={16} /> Discard recording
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

        <div className="inactive-safety-note" role="status" aria-live="polite" aria-atomic="true">
          <Ban size={20} />
          <div>
            <strong>
              {candidateEnabled
                ? localDevelopmentBuild
                  ? "Local macOS development build · not distributable"
                  : "Undistributed Final Phase validation candidate"
                : "Native actions are disabled"}
            </strong>
            <p id="inactive-native-reason">
              {candidateEnabled
                ? "Native recording and explicitly selected-window playback are enabled for validation only. Global playback remains unavailable. This build is not release evidence."
                : nativeDisabledReason}
            </p>
            <p id="mac-target-help">
              Saved Mac targets are never trusted after launch. Refresh and explicitly reselect an
              opaque candidate; failures never switch this profile to Global mode.
            </p>
          </div>
        </div>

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
            <strong>Target:</strong><span>{selectionError}</span>
          </div>
        )}
        {candidateRecordingBlocksNative && !candidateRecordingOwnsDraft && (
          <div className="status-alert" role="alert">
            A {validationBuildLabel} recording for another macro is still active or retained.
            Return to that macro to finish or discard it.
          </div>
        )}

        <div className="timeline-header">
          <div>
            <span className="inactive-badge">Inactive schema v2 · {draft.platform}</span>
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
              <Download size={16} /> Export unchanged
            </button>
            <button
              className="secondary-button"
              disabled={externalBusy || !draftChanged || draftEditPending}
              aria-describedby={!draftChanged ? "draft-export-reason" : undefined}
              onClick={() => onExportDraft(draft)}
            >
              <Download size={16} /> Export draft
            </button>
          </div>
        </div>
        {!draftChanged && (
          <span id="draft-export-reason" className="visually-hidden">
            Change an advanced native field or explicitly reselect a target before exporting a draft.
          </span>
        )}

        <div className="timeline schema-v2-timeline" aria-label="Schema v2 timeline">
        <div className="timeline-editing-tools" aria-label="Draft editing">
          <div className="button-row">
            <button className="icon-button" aria-label="Undo draft timeline edit" title="Undo draft timeline edit (Ctrl/Cmd+Z)"
              disabled={draftEditingDisabled || !peekUndo(editHistory)} onClick={() => navigateDraftHistory("undo")}><Undo2 size={16} /></button>
            <button className="icon-button" aria-label="Redo draft timeline edit" title="Redo draft timeline edit (Ctrl/Cmd+Shift+Z)"
              disabled={draftEditingDisabled || !peekRedo(editHistory)} onClick={() => navigateDraftHistory("redo")}><Redo2 size={16} /></button>
            <button className="secondary-button" disabled={draftEditingDisabled || !selectedStep} onClick={() => void copyDraftInput()}>Copy draft input</button>
            <button className="secondary-button" disabled={draftEditingDisabled || !inputClipboard.length} onClick={() => void insertDraftInput(false)}>Paste draft input</button>
            <button className="secondary-button" disabled={draftEditingDisabled || !selectedStep} onClick={() => void insertDraftInput(true)}>Duplicate draft input</button>
            <button className="secondary-button" disabled={draftEditingDisabled || !draft.steps.length} aria-expanded={timingOpen} onClick={() => setTimingOpen(!timingOpen)}>Draft bulk timing</button>
          </div>
          <p className="inline-help">Edits stay in the draft until you save. Clipboard is app-local; visual conditions are not copied. Foreign profiles are read-only.</p>
          {draftEditPending && <p role="status">Validating draft input…</p>}
          {timingOpen && <fieldset className="bulk-timing" disabled={draftEditingDisabled}>
            <legend>Preview draft timing</legend>
            <label className="checkbox-field"><input type="checkbox" checked={timingAll} onChange={(event) => setTimingAll(event.target.checked)} /> Apply to all draft steps</label>
            <div className="button-row">
              <label className="field"><span>Draft timing operation</span><select value={timingKind} onChange={(event) => {
                const kind = event.target.value as BulkTimingChange["kind"];
                setTimingKind(kind); setTimingValue(kind === "scale" ? "1" : "100");
              }}><option value="scale">Scale</option><option value="cap">Cap long pauses</option><option value="set">Set timing</option></select></label>
              <label className="field"><span>Draft timing fields</span><select value={timingFields} onChange={(event) => setTimingFields(event.target.value as BulkTimingChange["fields"])}><option value="both">Delays and waits</option><option value="delays">Input delays only</option><option value="waits">Wait durations only</option></select></label>
              <label className="field"><span>{timingKind === "scale" ? "Draft timing multiplier" : "Draft timing milliseconds"}</span><input type="number" min="0" step={timingKind === "scale" ? "0.1" : "1"} value={timingValue} onChange={(event) => setTimingValue(event.target.value)} /></label>
            </div>
            <p className="inline-help">Disabled steps are included. Input delays apply only in recorded timing; waits use duration, never their delay metadata.</p>
            {timingPreview?.error && <p className="field-error" role="alert">{timingPreview.error}</p>}
            {timingPreview?.result && <p role="status">{timingPreview.result.changedCount} steps change · selected recorded timing {timingPreview.result.beforeMs} ms → {timingPreview.result.afterMs} ms</p>}
            <button className="primary-button" disabled={!timingPreview?.result?.changedCount} onClick={() => {
              if (timingPreview?.result) void commitDraftSteps(timingPreview.result.steps, "Bulk timing adjusted").then((changed) => { if (changed) setTimingOpen(false); });
            }}>Apply draft timing</button>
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
                aria-label={`Inspect step ${index + 1}: ${presentation.title}`}
              >
                <span className="step-index">{index + 1}</span>
                <span className="step-icon">
                  {keyStep ? <Keyboard size={18} /> : <MousePointer2 size={18} />}
                </span>
                <span className="step-copy">
                  <strong>{presentation.title}</strong>
                  <span>{presentation.detail}</span>
                </span>
                <span className={`support-badge ${presentation.support}`}>
                  {presentation.support}
                </span>
                {presentation.supportReason && (
                  <span className="step-support-reason">{presentation.supportReason}</span>
                )}
              </button>
            );
          })}
        </div>
      </section>

      <aside className="inspector schema-v2-inspector" tabIndex={0} aria-label="Schema v2 inspector">
        <div className="inspector-heading">
          <h2>Inspector</h2>
          <span>{draft.steps.length} steps</span>
        </div>
        {localMacProfile && (
          <label className="field">
            <span>Macro name</span>
            <input
              value={draft.name}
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
        <MacroDiagnosticsPanel macro={draft} onSelectStep={setSelectedStepId} />
        <MacroPreviewPanel macro={draft} onSelectStep={setSelectedStepId} resetToken={emergencyGeneration} />
        <dl className="inspection-list">
          <div><dt>Platform</dt><dd>{draft.platform}</dd></div>
          <div><dt>Schema</dt><dd>Version {draft.schemaVersion}</dd></div>
          <div><dt>Trigger</dt><dd>{schemaV2TriggerLabel(draft.trigger, draft.platform)}</dd></div>
          <div><dt>Target</dt><dd>{schemaV2TargetLabel(draft.target)}</dd></div>
        </dl>

        <div className="section-title"><Keyboard size={16} /> Selected step</div>
        {!selectedStep && <div className="empty-state">Select a timeline step to inspect it.</div>}
        {selectedStep && (() => {
          const presentation = schemaV2StepPresentation(selectedStep as SchemaV2InputStep, draft.platform);
          const macKey = (selectedStep.type === "keyDown" || selectedStep.type === "keyUp") &&
            selectedStep.key.platform === "macos" ? selectedStep.key : null;
          return (
            <div className="selected-step-inspection">
              <strong>{presentation.title}</strong>
              <p>{presentation.detail}</p>
              {presentation.supportReason && <p className="field-error">{presentation.supportReason}</p>}
              {macKey && (
                <details className="advanced-native-details" open={advancedKeyEdit}>
                  <summary>Advanced native identity</summary>
                  <p>Mac key identity is read-only until you explicitly edit the draft.</p>
                  {!advancedKeyEdit ? (
                    <>
                      <code>CGKeyCode {macKey.keyCode}</code>
                      <button
                        className="secondary-button"
                        disabled={draftEditingDisabled}
                        aria-describedby={!localMacProfile ? "foreign-key-edit-reason" : undefined}
                        onClick={beginAdvancedKeyEdit}
                      >
                        Edit draft key code
                      </button>
                      {!localMacProfile && (
                        <span id="foreign-key-edit-reason" className="inline-help">
                          Foreign-platform native identity remains read-only.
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
                        <button className="primary-button" disabled={draftEditingDisabled} onClick={applyAdvancedKeyEdit}>Apply to draft</button>
                      </div>
                    </div>
                  )}
                </details>
              )}
            </div>
          );
        })()}

        {draft.platform === "macos" && <VisualConditionsPanel macroKey={{platform:"macos",macroId:draft.id}} steps={draft.steps} target={{platform:"macos",target:draft.target}} disabled={candidatePending || Boolean(candidateRecording?.active) || playback.state!=="idle"} emergencyGeneration={emergencyGeneration} />}
        <label className="field fill">
          <span>Notes (read-only)</span>
          <textarea value={draft.notes} readOnly />
        </label>
        <p className="playback-help">
          {localMacProfile
            ? "Recordings and edits stay in the draft until you choose Save."
            : "This macro belongs to another platform, so it can only be viewed and exported."}
        </p>
      </aside>
    </>
  );
}
