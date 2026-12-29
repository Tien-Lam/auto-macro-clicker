import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { inspectInactiveSchemaV2, invoke } from "./ipc";
import { parseVisualPlan } from "./visual-conditions";
import type { MacroProfile } from "./types";
import { RECOVERY_KEY, encodeRecoverySnapshot, parseRecoverySnapshot, recoverySourceRevision, storedRecoveryDraft, validateRecoveryEntry } from "./session-recovery";
import type { ActiveRecovery, RecoveryEntry } from "./session-recovery";

type RecoverySession = {
  active: ReadonlyMap<string, ActiveRecovery>;
  pending: readonly RecoveryEntry[];
  warning: string;
  unavailable: boolean;
  capture: (entry: RecoveryEntry) => void;
  remove: (id: string) => void;
  /** Answers whether the change is back in its macro. */
  restore: (id: string) => Promise<boolean>;
  discard: (id: string) => void;
  /** Offers changes again that were just discarded. */
  offerAgain: (entries: readonly RecoveryEntry[]) => void;
  markConflict: (id: string, message: string) => void;
  protect: (id: string, protectedDraft: boolean) => void;
  revision: (id: string) => number;
};
const Context = createContext<RecoverySession | null>(null);

async function sourceConflict(entry: RecoveryEntry): Promise<string | null> {
  if (entry.kind === "macos") {
    try {
      const profile = await inspectInactiveSchemaV2(entry.sourceId);
      return profile.id === entry.draft.id && recoverySourceRevision(profile) === entry.sourceRevision ? null : "The stored macOS source changed.";
    } catch { return "The stored macOS source disappeared or cannot be inspected."; }
  }
  const macros = await invoke<MacroProfile[]>("list_macros");
  if (entry.kind === "configuration" || entry.kind === "timeline" || entry.kind === "step" || entry.draft.plan.key.platform === "windows") {
    const source = macros.find((macro) => macro.id === entry.sourceId);
    if (!source) return "The stored source macro was deleted.";
    if (recoverySourceRevision(source) !== entry.sourceRevision) return "The stored source macro changed.";
    if (entry.kind === "step" && (entry.draft.editor.mode === "edit" ? !source.steps.some((step) => step.id === entry.draft.step.id) : entry.draft.editor.index > source.steps.length)) return "The stored source timeline changed.";
  } else {
    const summaries = await invoke<{ id: string; storageKey: string }[]>("list_inactive_schema_v2");
    const summary = summaries.find((item) => item.id === entry.sourceId);
    if (!summary) return "The stored source macro was deleted.";
    const source = await inspectInactiveSchemaV2(summary.storageKey);
    if (recoverySourceRevision(source) !== entry.sourceRevision) return "The stored source macro changed.";
  }
  if (entry.kind === "visual") {
    const current = parseVisualPlan(await invoke("get_visual_conditions", { key: entry.draft.plan.key }));
    if (JSON.stringify(current) !== JSON.stringify(entry.sourcePlan)) return "The saved visual conditions changed.";
  }
  return null;
}

/** Stores draft data only. Native state and target authorization are deliberately absent. */
export function SessionRecoveryProvider({ children }: { children: ReactNode }) {
  const [active, setActive] = useState<ReadonlyMap<string, ActiveRecovery>>(() => new Map());
  const [pending, setPending] = useState<readonly RecoveryEntry[]>([]);
  const [warning, setWarning] = useState("");
  const [unavailable, setUnavailable] = useState(false);
  const activeRef = useRef(new Map<string, ActiveRecovery>());
  const pendingRef = useRef<RecoveryEntry[]>([]);
  const initialized = useRef(false);
  const preserved = useRef(false);
  const writeRevision = useRef(0);
  const operations = useRef(new Map<string, number>());
  const draftEpochs = useRef(new Map<string, number>());
  const lastValid = useRef(new Map<string, RecoveryEntry>());
  const protectedIds = useRef(new Set<string>());
  const protect = useCallback((id: string, protectedDraft: boolean) => {
    if (protectedDraft) protectedIds.current.add(id); else protectedIds.current.delete(id);
  }, []);
  const revision = useCallback((id: string) => draftEpochs.current.get(id) ?? 0, []);
  const persist = useCallback(() => {
    const revision = ++writeRevision.current;
    if (!initialized.current || preserved.current) return;
    const entries = [...pendingRef.current, ...[...activeRef.current.values()].filter((item) => !pendingRef.current.some((pending) => pending.id === item.entry.id)).map((item) => item.entry)];
    void (async () => {
      try {
        const valid: RecoveryEntry[] = [];
        const rejected: string[] = [];
        for (const entry of entries) {
          try {
            const checked = await validateRecoveryEntry(entry);
            lastValid.current.set(entry.id, checked);
            valid.push(checked);
          } catch (error) {
            // Keep the last version that could be stored, so a half-typed
            // field does not erase work that was already protected.
            const previous = lastValid.current.get(entry.id);
            if (previous) valid.push(previous);
            rejected.push(`${entry.label}: ${String(error)}`);
          }
        }
        const raw = encodeRecoverySnapshot(valid);
        if (revision !== writeRevision.current) return;
        window.localStorage.setItem(RECOVERY_KEY, raw);
        if (rejected.length) throw new Error(rejected.join("; "));
        setWarning([...activeRef.current.keys()].some((id) => pendingRef.current.some((entry) => entry.id === id))
          ? "A previous recovery offer exists for a source you are editing. The earlier snapshot was preserved; discard that offer to recover the new draft on restart." : "");
      } catch (error) {
        if (revision === writeRevision.current) setWarning(`Unsaved draft recovery could not be updated: ${String(error)}. Keep this session open or export drafts.`);
      }
    })();
  }, []);
  useEffect(() => {
    let disposed = false;
    void (async () => {
      try {
        const raw = window.localStorage.getItem(RECOVERY_KEY);
        const entries = raw === null ? [] : await parseRecoverySnapshot(raw);
        if (disposed) return;
        pendingRef.current = entries;
        setPending(entries);
      } catch (error) {
        if (disposed) return;
        preserved.current = true;
        setUnavailable(true);
        setWarning(`Recovery data is unavailable, corrupt, or unsupported and has been preserved unchanged: ${String(error)}. New drafts remain in this session only.`);
      }
      if (!disposed) { initialized.current = true; if (activeRef.current.size) persist(); }
    })();
    return () => { disposed = true; initialized.current = false; writeRevision.current += 1; };
  }, [persist]);
  const capture = useCallback((entry: RecoveryEntry) => {
    const previous = activeRef.current.get(entry.id);
    if (JSON.stringify(previous?.entry) === JSON.stringify(entry)) return;
    activeRef.current.set(entry.id, { entry: structuredClone(entry), restored: previous?.restored ?? false, conflict: previous?.conflict ?? null });
    setActive(new Map(activeRef.current));
    persist();
  }, [persist]);
  const remove = useCallback((id: string) => {
    if (!activeRef.current.delete(id)) return;
    lastValid.current.delete(id);
    setActive(new Map(activeRef.current)); persist();
  }, [persist]);
  const markConflict = useCallback((id: string, message: string) => {
    const previous = activeRef.current.get(id);
    if (!previous || previous.conflict === message) return;
    activeRef.current.set(id, { ...previous, conflict: message });
    setActive(new Map(activeRef.current));
  }, []);
  const discard = useCallback((id: string) => {
    operations.current.set(id, (operations.current.get(id) ?? 0) + 1);
    const wasPending = pendingRef.current.some((entry) => entry.id === id);
    pendingRef.current = pendingRef.current.filter((entry) => entry.id !== id);
    setPending([...pendingRef.current]);
    if (!wasPending) {
      draftEpochs.current.set(id, (draftEpochs.current.get(id) ?? 0) + 1);
      activeRef.current.delete(id);
    }
    setActive(new Map(activeRef.current)); persist();
  }, [persist]);
  const offerAgain = useCallback((entries: readonly RecoveryEntry[]) => {
    const missing = entries.filter(({ id }) => !pendingRef.current.some((entry) => entry.id === id));
    if (!missing.length) return;
    pendingRef.current = [...pendingRef.current, ...missing];
    setPending([...pendingRef.current]); persist();
  }, [persist]);
  const restore = useCallback(async (id: string) => {
    const entry = pendingRef.current.find((entry) => entry.id === id);
    if (!entry) return false;
    if (activeRef.current.has(id) || protectedIds.current.has(id)) { setWarning("This source already has a new unsaved draft or pending operation. Export it or discard the recovery offer first; recovery will not overwrite it."); return false; }
    const operation = (operations.current.get(id) ?? 0) + 1;
    operations.current.set(id, operation);
    try {
      const conflict = await sourceConflict(entry);
      if (operations.current.get(id) !== operation || !pendingRef.current.some((item) => item.id === id)) return false;
      if (activeRef.current.has(id) || protectedIds.current.has(id)) { setWarning("A new edit arrived during recovery. It was kept; retry after exporting it."); return false; }
      draftEpochs.current.set(id, (draftEpochs.current.get(id) ?? 0) + 1);
      activeRef.current.set(id, { entry, restored: true, conflict });
      setActive(new Map(activeRef.current));
      pendingRef.current = pendingRef.current.filter((entry) => entry.id !== id);
      setPending([...pendingRef.current]); persist();
      return !conflict;
    } catch (error) {
      if (operations.current.get(id) === operation) setWarning(`Recovery could not verify the source; the snapshot was kept: ${String(error)}`);
      return false;
    }
  }, [persist]);
  const session = useMemo(() => ({ active, pending, warning, unavailable, capture, remove, restore, discard, offerAgain, markConflict, protect, revision }), [active, pending, warning, unavailable, capture, remove, restore, discard, offerAgain, markConflict, protect, revision]);
  return <Context.Provider value={session}>{children}</Context.Provider>;
}
export function useSessionRecovery() {
  const session = useContext(Context);
  if (!session) throw new Error("Session recovery requires an app-owned provider");
  return session;
}
function exportDraft(entry: RecoveryEntry) {
  const url = URL.createObjectURL(new Blob([JSON.stringify(storedRecoveryDraft(entry.draft), null, 2)], { type: "application/json" }));
  const anchor = document.createElement("a"); anchor.href = url; anchor.download = "recovered-unsaved-draft.json"; anchor.click(); URL.revokeObjectURL(url);
}
export function SessionRecoveryPanel({ disabled }: { disabled: boolean }) {
  const { pending, active, warning, restore, discard } = useSessionRecovery();
  const conflicts = [...active.values()].filter((item) => item.conflict);
  const restored = [...active.values()].filter((item) => item.restored && !item.conflict);
  if (!pending.length && !conflicts.length && !restored.length && !warning) return null;
  return <section className="session-recovery" aria-labelledby="session-recovery-heading">
    <h2 id="session-recovery-heading">Unsaved draft recovery</h2>
    <p className="playback-help">Device-local drafts only. Restore does not save, bind triggers, authorize targets, or resume recording/playback.</p>
    {warning && <p className="field-error" role="alert">{warning}</p>}
    {pending.map((entry) => <div key={entry.id} className="recovery-entry">
      <p>{entry.label} · {entry.kind === "configuration" ? "Editor configuration" : entry.kind === "timeline" ? "Unsaved inline timeline edits" : entry.kind === "step" ? "Input step editor" : entry.kind === "macos" ? "Unsaved Mac macro" : "Visual conditions"}</p>
      <div className="button-row"><button className="secondary-button" disabled={disabled} onClick={() => void restore(entry.id)} aria-label={`Restore ${entry.kind} draft for ${entry.label}`}>Restore</button>
        <button className="secondary-button" disabled={disabled} onClick={() => discard(entry.id)} aria-label={`Discard ${entry.kind} draft for ${entry.label}`}>Discard</button></div>
    </div>)}
    {conflicts.map(({ entry, conflict }) => <div key={entry.id} className="recovery-entry">
      <p role="alert">{entry.label}: {conflict} Recovered as a detached, export-only draft; stored data will not be overwritten.</p>
      <div className="button-row"><button className="secondary-button" onClick={() => exportDraft(entry)}>Export recovered draft</button><button className="secondary-button" onClick={() => discard(entry.id)}>Discard recovered draft</button></div>
    </div>)}
    {restored.map(({ entry }) => <div key={entry.id} className="recovery-entry">
      <p>{entry.label} · Recovered unsaved {entry.kind} draft</p>
      <div className="button-row"><button className="secondary-button" onClick={() => exportDraft(entry)}>Export recovered draft</button>
        <button className="secondary-button" disabled={disabled} aria-label={`Discard recovered ${entry.kind} draft for ${entry.label}`} onClick={() => discard(entry.id)}>Discard recovered draft</button></div>
    </div>)}
  </section>;
}
