import { useState } from "react";
import { CheckFields, captureReference } from "./app/check-fields";
import { withoutRule, withRule } from "./app/flow-model";
import { CHECK_KINDS } from "./app/page-dialogs";
import { Chips } from "./app/ui";
import { checkTitle } from "./app/words";
import { downloadFile, errorText } from "./app/workspace";
import { detectorKinds, detectorKindList, type DetectorKind } from "./detectors";
import { invoke } from "./ipc";
import { useSessionRecovery } from "./session-recovery-provider";
import { useVisualConditionsDraft } from "./visual-condition-drafts";
import { parseVisualPlan, storedVisualPlan, validateVisualAttachments, type VisualRule, type VisualTarget } from "./visual-conditions";

const MAC_KINDS = detectorKindList.filter((kind) => !detectorKinds[kind].windowsOnly && kind !== "variable");
const MAX_CHECKS = 32;

/** The checks of a macro on a Mac. They stay in a draft until they are saved. */
export function MacChecksPanel({ macroId, steps, target, disabled, emergencyGeneration }: {
  macroId: string; steps: readonly { id: string; type: string; enabled: boolean }[]; target: Extract<VisualTarget, { platform: "macos" }>["target"]; disabled: boolean; emergencyGeneration: number;
}) {
  const recovery = useSessionRecovery();
  const [{ plan, ruleId, area, busy, error, status, dirty }, update] = useVisualConditionsDraft({ platform: "macos", macroId });
  const [adding, setAdding] = useState<string | null>(null);
  const access = { target: { platform: "macos" as const, target }, generation: emergencyGeneration };
  const locked = disabled || busy || !plan;
  const rule = plan?.rules.find((item) => item.id === ruleId);
  const free = steps.filter((step) => step.enabled && !plan?.rules.some((item) => item.beforeStepId === step.id));
  const numberOf = (id: string) => steps.findIndex((step) => step.id === id) + 1;
  const before = free.some(({ id }) => id === adding) ? adding! : free[0]?.id;

  async function perform(action: () => Promise<void>) {
    update({ busy: true, error: "", status: "" });
    try { await action(); } catch (reason) { update({ error: errorText(reason) }); } finally { update({ busy: false }); }
  }
  const change = (next: VisualRule) => update((draft) => ({ ...draft, plan: draft.plan && withRule(draft.plan, next), ruleId: next.id, dirty: true, status: "" }));
  const add = (kind: DetectorKind) => perform(async () => {
    const { create } = detectorKinds[kind];
    const detector = create ? create(area) : { kind: "image" as const, scope: { kind: "location" as const, rect: area }, reference: await captureReference(area, access), thresholdPercent: 95 };
    change({ id: crypto.randomUUID(), beforeStepId: before!, enabled: true, detector, onMatch: { kind: "continue" }, onMismatch: { kind: "stop" } });
  });
  let problem = "";
  if (plan) try { validateVisualAttachments(plan, [...steps]); } catch (reason) { problem = errorText(reason); }

  return <details className="visual-conditions">
    <summary>Checks{plan ? ` (${plan.rules.length})` : ""}</summary>
    {error && <p className="wrong" role="alert">{error}</p>}
    {problem && <p className="wrong" role="alert">{problem}. Change or remove the check.</p>}
    {plan && plan.rules.length > 0 && <Chips label="Check" value={ruleId} disabled={locked} onChange={(id) => update({ ruleId: id })}
      choices={plan.rules.map((item) => ({ value: item.id, label: `Before step ${numberOf(item.beforeStepId) || "that is gone"}: ${checkTitle(item)}` }))} />}
    {rule && plan && <fieldset disabled={locked}><legend>{checkTitle(rule)}</legend>
      <CheckFields rule={rule} steps={steps} names={[]} nameOf={(at) => steps[at].type} {...access} onChange={change} />
      <button type="button" className="b" onClick={() => update({ plan: withoutRule(plan, rule.id), ruleId: "", dirty: true })}>Remove check</button>
    </fieldset>}
    {plan && plan.rules.length < MAX_CHECKS && before && <fieldset disabled={locked}><legend>Add a check</legend>
      <label className="fld"><span>Before step</span><select value={before} onChange={(event) => setAdding(event.target.value)}>{free.map(({ id }) => <option key={id} value={id}>{numberOf(id)}</option>)}</select></label>
      <div className="chips">{MAC_KINDS.map((kind) => <button key={kind} type="button" onClick={() => void add(kind)}>{CHECK_KINDS[kind]}</button>)}</div>
    </fieldset>}
    <div className="chips">
      <button type="button" className="pri" disabled={locked || !dirty || Boolean(problem)} onClick={() => void perform(async () => {
        const next = parseVisualPlan(plan);
        await invoke("save_visual_conditions", { plan: storedVisualPlan(next) });
        recovery.remove(`visual:macos:${macroId}`);
        update({ dirty: false, sourcePlan: structuredClone(next), status: "Checks saved." });
      })}>Save checks</button>
      <button type="button" disabled={locked || !plan.rules.length} onClick={() => { try { downloadFile(JSON.stringify(storedVisualPlan(parseVisualPlan(plan)), null, 2), "checks.json"); } catch (reason) { update({ error: errorText(reason) }); } }}>Export checks</button>
      <button type="button" disabled={locked} onClick={() => void perform(async () => {
        const granted = await invoke<boolean>("visual_capture_permission", { request: true });
        update({ status: granted ? "Your Mac lets this app look at the screen." : "Your Mac has not allowed this app to look at the screen. Turn it on under Screen Recording, and start the app again if macOS asks." });
      })}>Allow looking at the screen</button>
    </div>
    <label className="fld"><span>Import checks</span><input type="file" accept="application/json,.json" disabled={locked} onChange={(event) => {
      const file = event.target.files?.[0];
      event.target.value = "";
      if (file) void perform(async () => {
        const next = parseVisualPlan(JSON.parse(await file.text()));
        if (next.key.platform !== "macos") throw new Error("These checks were made on Windows. They can’t be used here.");
        update({ plan: { ...next, key: { platform: "macos", macroId } }, ruleId: next.rules[0]?.id ?? "", dirty: true, status: "Brought in, and not saved yet." });
      });
    }} /></label>
    <p role="status" className="mut">{busy ? "Working." : status}{dirty && !busy ? " Your checks are not saved yet." : ""}</p>
  </details>;
}
