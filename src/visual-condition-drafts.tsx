import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { invoke } from "./ipc";
import { useSessionRecovery } from "./session-recovery-provider";
import { inspectInactiveSchemaV2, listInactiveSchemaV2 } from "./ipc";
import type { MacroProfile } from "./types";
import { recoverySourceRevision } from "./session-recovery";
import { parseVisualPlan } from "./visual-conditions";
import type { VisualKey, VisualPlan, VisualRect } from "./visual-conditions";

type VisualDraft = {
  plan: VisualPlan | null;
  ruleId: string;
  area: VisualRect;
  busy: boolean;
  error: string;
  status: string;
  dirty: boolean;
  sourcePlan: VisualPlan | null;
  sourceRevision: string;
};
type DraftChange = Partial<VisualDraft> | ((draft: VisualDraft) => VisualDraft);
type DraftSession = {
  drafts: ReadonlyMap<string, VisualDraft>;
  load: (key: VisualKey) => void;
  update: (key: VisualKey, change: DraftChange) => void;
  revision: (id: string) => number;
};
const DraftContext = createContext<DraftSession | null>(null);
const draftKey = (key: VisualKey) => JSON.stringify([key.platform, key.macroId]);
const emptyDraft = (): VisualDraft => ({
  plan: null, ruleId: "", area: { x: 0, y: 0, width: 64, height: 64 },
  busy: false, error: "", status: "", dirty: false, sourcePlan: null, sourceRevision: "",
});

const samePlan = (one: VisualPlan | null, other: VisualPlan | null) =>
  one !== null && other !== null && recoverySourceRevision(one) === recoverySourceRevision(other);

/** Session-owned drafts survive workspace unmounts, but never implicitly save. */
export function VisualConditionsDraftProvider({ children }: { children: ReactNode }) {
  const recovery = useSessionRecovery();
  const appliedRecovery = useRef(new Set<string>());
  const appliedEpochs = useRef(new Map<string, number>());
  const [drafts, setDrafts] = useState<ReadonlyMap<string, VisualDraft>>(() => new Map());
  const loaded = useRef(new Set<string>());
  const captured = useRef(new Set<string>());
  const update = useCallback((key: VisualKey, change: DraftChange) => {
    const id = draftKey(key);
    setDrafts((current) => {
      const draft = current.get(id) ?? emptyDraft();
      const changed = typeof change === "function" ? change(draft) : { ...draft, ...change };
      const next = new Map(current);
      // Adding a check and removing it again leaves nothing to save.
      next.set(id, changed.dirty && samePlan(changed.plan, changed.sourcePlan) ? { ...changed, dirty: false } : changed);
      return next;
    });
  }, []);
  const load = useCallback((key: VisualKey) => {
    const id = draftKey(key);
    if (loaded.current.has(id)) return;
    loaded.current.add(id);
    update(key, {});
    void (async () => {
      const raw = await invoke<unknown>("get_visual_conditions", { key });
      const plan = parseVisualPlan(raw);
      if (plan.key.platform !== key.platform || plan.key.macroId !== key.macroId) {
        throw new Error("Visual-condition key mismatch");
      }
      const sourceRevision = key.platform === "windows"
        ? await (async () => { const source = (await invoke<MacroProfile[]>("list_macros")).find((macro) => macro.id === key.macroId); return source ? recoverySourceRevision(source) : ""; })()
        : await (async () => {
          const summary = (await listInactiveSchemaV2()).find((macro) => macro.id === key.macroId);
          return summary ? recoverySourceRevision(await inspectInactiveSchemaV2(summary.storageKey)) : "";
        })();
      update(key, (current) => current.dirty ? current : { ...current, plan, sourcePlan: structuredClone(plan), sourceRevision, ruleId: plan.rules[0]?.id ?? "" });
    })().catch((error) => update(key, { error: String(error) }));
  }, [update]);
  useEffect(() => {
    for (const id of [...appliedRecovery.current]) {
      if (recovery.active.has(id)) continue;
      appliedRecovery.current.delete(id);
      if (recovery.revision(id) === appliedEpochs.current.get(id)) continue;
      const [, platform, macroId] = id.split(":");
      if (platform !== "windows" && platform !== "macos") continue;
      const key = { platform, macroId } as VisualKey;
      update(key, (draft) => ({ ...draft, plan: draft.sourcePlan ? structuredClone(draft.sourcePlan) : null,
        dirty: false, busy: false, error: "", status: "The unsaved checks were thrown away. The saved ones are as they were.", ruleId: draft.sourcePlan?.rules[0]?.id ?? "" }));
    }
    for (const { entry, restored, conflict } of recovery.active.values()) {
      // The store of the app looks after Windows macros.
      if (entry.kind !== "visual" || entry.draft.plan.key.platform === "windows" || !restored || conflict || appliedRecovery.current.has(entry.id)) continue;
      appliedRecovery.current.add(entry.id);
      appliedEpochs.current.set(entry.id, recovery.revision(entry.id));
      loaded.current.add(draftKey(entry.draft.plan.key));
      update(entry.draft.plan.key, { ...entry.draft, sourcePlan: entry.sourcePlan, sourceRevision: entry.sourceRevision, dirty: true, busy: false, error: "", status: "Your checks are back." });
    }
  }, [recovery.active, recovery.revision, update]);
  useEffect(() => {
    for (const draft of drafts.values()) {
      if (draft.plan) recovery.protect(`visual:${draft.plan.key.platform}:${draft.plan.key.macroId}`, draft.busy || draft.dirty);
      if (draft.plan && !draft.dirty) {
        const id = `visual:${draft.plan.key.platform}:${draft.plan.key.macroId}`;
        // Only what was kept from here: a change just brought back is not in this draft yet.
        if (captured.current.delete(id)) recovery.remove(id);
      }
      if (!draft.dirty || !draft.plan || !draft.sourcePlan || !draft.sourceRevision) continue;
      const key = draft.plan.key;
      captured.current.add(`visual:${key.platform}:${key.macroId}`);
      recovery.capture({ id: `visual:${key.platform}:${key.macroId}`, kind: "visual", sourceId: key.macroId, sourceRevision: draft.sourceRevision,
        label: `${key.platform} macro ${key.macroId}`, sourcePlan: draft.sourcePlan,
        draft: { plan: draft.plan, ruleId: draft.ruleId, area: draft.area } });
    }
  }, [drafts, recovery.capture, recovery.protect, recovery.remove]);
  const session = useMemo(() => ({ drafts, load, update, revision: recovery.revision }), [drafts, load, update, recovery.revision]);
  return <DraftContext.Provider value={session}>{children}</DraftContext.Provider>;
}

export function useVisualConditionsDraft(key: VisualKey) {
  const session = useContext(DraftContext);
  if (!session) throw new Error("Visual conditions require an app-owned draft session");
  const { platform, macroId } = key;
  const { load, update, revision } = session;
  const id = `visual:${platform}:${macroId}`;
  const expectedRevision = revision(id);
  useEffect(() => load({ platform, macroId }), [load, platform, macroId]);
  // Pending callbacks keep this key, even after another macro is selected.
  const updateDraft = useCallback((change: DraftChange) => {
    if (revision(id) !== expectedRevision) return;
    update({ platform, macroId }, change);
  }, [update, platform, macroId, expectedRevision, id, revision]);
  return [session.drafts.get(draftKey(key)) ?? emptyDraft(), updateDraft] as const;
}
