import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { invoke } from "./ipc";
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
};
type DraftChange = Partial<VisualDraft> | ((draft: VisualDraft) => VisualDraft);
type DraftSession = {
  drafts: ReadonlyMap<string, VisualDraft>;
  load: (key: VisualKey) => void;
  update: (key: VisualKey, change: DraftChange) => void;
};
const DraftContext = createContext<DraftSession | null>(null);
const draftKey = (key: VisualKey) => JSON.stringify([key.platform, key.macroId]);
const emptyDraft = (): VisualDraft => ({
  plan: null, ruleId: "", area: { x: 0, y: 0, width: 64, height: 64 },
  busy: false, error: "", status: "", dirty: false,
});

/** Session-owned drafts survive workspace unmounts, but never implicitly save. */
export function VisualConditionsDraftProvider({ children }: { children: ReactNode }) {
  const [drafts, setDrafts] = useState<ReadonlyMap<string, VisualDraft>>(() => new Map());
  const loaded = useRef(new Set<string>());
  const update = useCallback((key: VisualKey, change: DraftChange) => {
    const id = draftKey(key);
    setDrafts((current) => {
      const draft = current.get(id) ?? emptyDraft();
      const next = new Map(current);
      next.set(id, typeof change === "function" ? change(draft) : { ...draft, ...change });
      return next;
    });
  }, []);
  const load = useCallback((key: VisualKey) => {
    const id = draftKey(key);
    if (loaded.current.has(id)) return;
    loaded.current.add(id);
    update(key, {});
    void invoke<unknown>("get_visual_conditions", { key }).then((raw) => {
      const plan = parseVisualPlan(raw);
      if (plan.key.platform !== key.platform || plan.key.macroId !== key.macroId) {
        throw new Error("Visual-condition key mismatch");
      }
      update(key, { plan, ruleId: plan.rules[0]?.id ?? "" });
    }).catch((error) => update(key, { error: String(error) }));
  }, [update]);
  const session = useMemo(() => ({ drafts, load, update }), [drafts, load, update]);
  return <DraftContext.Provider value={session}>{children}</DraftContext.Provider>;
}

export function useVisualConditionsDraft(key: VisualKey) {
  const session = useContext(DraftContext);
  if (!session) throw new Error("Visual conditions require an app-owned draft session");
  const { platform, macroId } = key;
  const { load, update } = session;
  useEffect(() => load({ platform, macroId }), [load, platform, macroId]);
  // Pending callbacks keep this key, even after another macro is selected.
  const updateDraft = useCallback((change: DraftChange) => {
    update({ platform, macroId }, change);
  }, [update, platform, macroId]);
  return [session.drafts.get(draftKey(key)) ?? emptyDraft(), updateDraft] as const;
}
