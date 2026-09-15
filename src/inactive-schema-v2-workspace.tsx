import {
  Ban,
  Circle,
  Crosshair,
  Download,
  Keyboard,
  MousePointer2,
  Play,
  RefreshCw,
  Square,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";

import { inspectInactiveSchemaV2, selectMacosTarget } from "./ipc";
import { NativeStateStrip } from "./native-state-strip";
import {
  nativeSafetyStates,
  schemaV2StepPresentation,
  schemaV2TargetLabel,
  schemaV2TriggerLabel,
  targetSelectionFailureLabel,
  validateMacosKeyCode,
} from "./platform-ux";
import { schemaV2U16 } from "./types";
import type {
  CapabilityRequestKind,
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
  onRefreshTargets,
  onStopPlayback,
  onExportUnchanged,
  onExportDraft,
  onRetryNativeStatus,
  pendingCapabilityRequests,
  onRequestCapability,
  onOpenCapabilitySettings,
  onStatus,
  onError,
}: {
  summary: InactiveSchemaV2MacroSummary;
  targets: TargetWindow[];
  capabilities: PlatformCapabilitySnapshot;
  playback: PlaybackStatus;
  onRefreshTargets: () => Promise<void>;
  onStopPlayback: () => Promise<void>;
  onExportUnchanged: () => Promise<void>;
  onExportDraft: (profile: InspectedSchemaV2MacroProfile) => void;
  onRetryNativeStatus: () => void;
  pendingCapabilityRequests: ReadonlySet<CapabilityRequestKind>;
  onRequestCapability: (capability: CapabilityRequestKind) => Promise<unknown>;
  onOpenCapabilitySettings: (capability: CapabilityRequestKind) => Promise<void>;
  onStatus: (message: string) => void;
  onError: (error: unknown) => void;
}) {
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
  const selectionRevision = useRef(0);
  const targetSelectRef = useRef<HTMLSelectElement | null>(null);
  const restoreTargetFocus = useRef(false);

  useEffect(() => {
    selectionRevision.current += 1;
    let disposed = false;
    setOriginal(null);
    setDraft(null);
    setLoadError(null);
    setSelectionId("");
    setSelectionError(null);
    setSelectedStepId(null);
    setAdvancedKeyEdit(false);
    setDraftChanged(false);
    inspectInactiveSchemaV2(summary.storageKey)
      .then((profile) => {
        if (disposed) return;
        setOriginal(profile);
        setDraft(copyProfile(profile));
        setSelectedStepId(profile.steps[0]?.id ?? null);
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
    selectionRevision.current += 1;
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

  const selectTarget = async (nextSelectionId: string) => {
    if (!original || !draft || !nextSelectionId) return;
    const revision = ++selectionRevision.current;
    setSelectionPending(true);
    setSelectionError(null);
    try {
      const outcome = await selectMacosTarget(nextSelectionId);
      if (revision !== selectionRevision.current) return;
      if (outcome.status === "rejected") {
        setSelectionId("");
        setDraft({ ...draft, target: original.target });
        setSelectionError(`${targetSelectionFailureLabel(outcome.reason)} ${outcome.detail}`);
        return;
      }
      setSelectionId(outcome.selectionId);
      setDraft({
        ...draft,
        target: { kind: "window", ...outcome.target },
        updatedAt: new Date().toISOString(),
      });
      setDraftChanged(true);
      onStatus(`Selected ${outcome.label}. Stored data is unchanged until you export the draft.`);
    } catch (error) {
      if (revision === selectionRevision.current) onError(error);
    } finally {
      if (revision === selectionRevision.current) {
        restoreTargetFocus.current = true;
        setSelectionPending(false);
      }
    }
  };

  const refreshTargets = async () => {
    const revision = ++selectionRevision.current;
    await onRefreshTargets();
    if (revision === selectionRevision.current && original) {
      setSelectionId("");
      setDraft((current) => current ? { ...current, target: original.target } : current);
      setSelectionError("Targets were refreshed. Explicitly reselect the exact Mac window.");
    }
  };

  const beginAdvancedKeyEdit = () => {
    if (!selectedStep || (selectedStep.type !== "keyDown" && selectedStep.type !== "keyUp")) return;
    if (selectedStep.key.platform !== "macos") return;
    setKeyCodeDraft(String(selectedStep.key.keyCode));
    setKeyCodeError(null);
    setAdvancedKeyEdit(true);
  };

  const applyAdvancedKeyEdit = () => {
    if (!draft || !selectedStep) return;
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
    setDraft({ ...draft, steps, updatedAt: new Date().toISOString() });
    setDraftChanged(true);
    setAdvancedKeyEdit(false);
    setKeyCodeError(null);
    onStatus("Mac key code updated in the export-only draft; stored data is unchanged.");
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
        <div className="toolbar">
          <div className="target-control">
            <Crosshair size={17} />
            <select
              ref={targetSelectRef}
              aria-label="Mac target window"
              aria-describedby="mac-target-help"
              value={selectionId}
              disabled={Boolean(targetDisabledReason) || selectionPending}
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
            >
              <RefreshCw size={16} />
            </button>
          </div>
          <div className="transport" aria-label="Inactive macro transport">
            <button className="record-button" disabled aria-describedby="inactive-native-reason">
              <Circle size={16} /> Record
            </button>
            <button className="primary-button" disabled aria-describedby="inactive-native-reason">
              <Play size={16} /> Run
            </button>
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
            <strong>Native actions are disabled</strong>
            <p id="inactive-native-reason">{nativeDisabledReason}</p>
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
        {selectionError && (
          <div className="status-alert" role="alert" aria-live="assertive">
            <strong>Target:</strong><span>{selectionError}</span>
          </div>
        )}

        <div className="timeline-header">
          <div>
            <span className="inactive-badge">Inactive schema v2 · {draft.platform}</span>
            <h2 id="inactive-macro-heading">{draft.name}</h2>
            <p>{schemaV2TargetLabel(draft.target)}</p>
          </div>
          <div className="timeline-actions">
            <button className="secondary-button" onClick={() => onExportUnchanged().catch(onError)}>
              <Download size={16} /> Export unchanged
            </button>
            <button
              className="secondary-button"
              disabled={!draftChanged}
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
                  <p>Mac key identity is read-only until you explicitly edit an export-only draft.</p>
                  {!advancedKeyEdit ? (
                    <>
                      <code>CGKeyCode {macKey.keyCode}</code>
                      <button
                        className="secondary-button"
                        disabled={!localMacProfile}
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
                          aria-invalid={Boolean(keyCodeError)}
                          onChange={(event) => setKeyCodeDraft(event.target.value)}
                        />
                      </label>
                      {keyCodeError && <div className="field-error" role="alert">{keyCodeError}</div>}
                      <div className="button-row">
                        <button className="secondary-button" onClick={() => setAdvancedKeyEdit(false)}>Cancel</button>
                        <button className="primary-button" onClick={applyAdvancedKeyEdit}>Apply to draft</button>
                      </div>
                    </div>
                  )}
                </details>
              )}
            </div>
          );
        })()}

        <label className="field fill">
          <span>Notes (read-only)</span>
          <textarea value={draft.notes} readOnly />
        </label>
        <p className="playback-help">
          Stored bytes remain authoritative and unchanged. Draft edits can only be exported and
          re-imported through the strict native schema-v2 boundary.
        </p>
      </aside>
    </>
  );
}
