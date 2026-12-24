import { Fragment, useRef, useState } from "react";
import { ConditionActionFields, outcomeLabels } from "./condition-action-fields";
import { describeDetection, detectorKindList, detectorKinds, type Detection, type Detector, type DetectorKind } from "./detectors";
import { DetectorEditor } from "./detectors/editor";
import { enabledLoops, isInsideLoop, loopProblem } from "./flow-steps";
import { invoke } from "./ipc";
import { ScreenPickButton } from "./screen-picker";
import { useSessionRecovery } from "./session-recovery-provider";
import { useVisualConditionsDraft } from "./visual-condition-drafts";
import { parseVisualPlan, storedVisualPlan, validateVisualAttachments } from "./visual-conditions";
import type { VisualKey, VisualOutcome, VisualPlan, VisualReference, VisualRule, VisualTarget } from "./visual-conditions";

function download(plan: VisualPlan) {
  const url = URL.createObjectURL(new Blob([JSON.stringify(storedVisualPlan(plan), null, 2)], { type: "application/json" }));
  const anchor = document.createElement("a"); anchor.href = url; anchor.download = "visual-conditions.json"; anchor.click(); URL.revokeObjectURL(url);
}

export function VisualConditionsPanel({ macroKey, steps, target, disabled, emergencyGeneration }: {
  macroKey: VisualKey; steps: readonly { id: string; type: string; enabled: boolean }[]; target: VisualTarget; disabled: boolean; emergencyGeneration: number;
}) {
  const recovery = useSessionRecovery();
  const [{ plan, ruleId, area, busy, error, status, dirty }, updateDraft] = useVisualConditionsDraft(macroKey);
  const [newKind, setNewKind] = useState<DetectorKind>("image");
  const { platform, macroId } = macroKey;
  const panel = useRef<HTMLDetailsElement>(null);
  const rule = plan?.rules.find((item) => item.id === ruleId);
  const kind = rule?.detector.kind ?? newKind;
  const locked = disabled || busy || !plan;
  const picker = platform === "windows" ? { disabled: locked, emergencyGeneration } : null;
  const stepNumbers = new Map(steps.map((step, index) => [step.id, index + 1]));
  const enabled = steps.filter((step) => step.enabled);
  const attachedIndex = enabled.findIndex((step) => step.id === rule?.beforeStepId);
  const insideLoop = attachedIndex >= 0 && !loopProblem(steps) && enabledLoops(steps).some((loop) => isInsideLoop(loop, attachedIndex));
  const stepName = (step: { id: string; type: string }) => `Step ${stepNumbers.get(step.id)}${step.type === "loopStart" ? " (start of loop)" : step.type === "loopEnd" ? " (end of loop)" : ""}`;
  const forward = enabled.slice(enabled.findIndex((step) => step.id === rule?.beforeStepId) + 1);
  function patch(change: Partial<VisualRule>) { updateRule((item) => ({ ...item, ...change })); }
  function updateRule(change: (rule: VisualRule) => VisualRule) {
    updateDraft((draft) => ({ ...draft, plan: draft.plan ? { ...draft.plan, rules: draft.plan.rules.map((item) => item.id === ruleId ? change(item) : item) } : null, dirty: true, status: "" }));
  }
  async function perform(action: () => Promise<void>) {
    updateDraft({ busy: true, error: "", status: "" });
    try { await action(); } catch (error) { updateDraft({ error: error instanceof Error ? error.message : String(error) }); }
    finally { updateDraft({ busy: false }); }
  }
  /** An entry marked as invalid is not in the plan, so the plan alone would look complete. */
  function checkedPlan() {
    if (panel.current?.querySelector('[aria-invalid="true"]')) throw new Error("Correct the marked entry first");
    return parseVisualPlan(plan);
  }
  async function captureReference() {
    const expectedEmergencyGeneration = emergencyGeneration;
    const reference = await invoke<VisualReference>("capture_visual_reference", { rect: area, target, expectedEmergencyGeneration });
    if (!plan) return;
    if (rule?.detector.kind === "image") {
      const { scope } = rule.detector;
      patch({ detector: { ...rule.detector, reference, scope: scope.kind === "location" ? { kind: "location", rect: { ...area, width: reference.width, height: reference.height } } : scope } });
    } else addCondition({ kind: "image", scope: { kind: "location", rect: area }, reference, thresholdPercent: 95 });
    updateDraft({ status: "Reference captured locally. Save conditions to use it during playback." });
  }
  function addCondition(detector: Detector) {
    if (!plan) return;
    const attached = enabled.find((step) => !plan.rules.some((item) => item.beforeStepId === step.id));
    if (!attached) throw new Error("Add or enable an unconditioned timeline step first");
    const next: VisualRule = { id: crypto.randomUUID(), beforeStepId: attached.id, enabled: true, detector, onMatch: { kind: "continue" }, onMismatch: { kind: "stop" } };
    updateDraft({ plan: parseVisualPlan({ ...plan, rules: [...plan.rules, next] }), ruleId: next.id, dirty: true });
  }
  function outcomeControl(label: string | undefined, field: "onMatch" | "onMismatch" | "onTimeout") {
    const outcome = field === "onTimeout" ? rule?.wait?.onTimeout : rule?.[field];
    if (!rule || !label || !outcome) return null;
    const change = (next: VisualOutcome) => updateRule((item) => field !== "onTimeout" ? { ...item, [field]: next } : item.wait ? { ...item, wait: { ...item.wait, onTimeout: next } } : item);
    return <div className="stack">
      <label className="field"><span>{label}</span><select disabled={locked} value={outcome.kind} onChange={(event) => {
        const kind = event.target.value as VisualOutcome["kind"];
        change(kind === "jump" ? { kind, stepId: forward[0]?.id ?? "" } : { kind });
      }}>
        <option value="continue" disabled={Boolean(rule.matchPosition)}>Continue action</option><option value="stop">Stop macro</option><option value="skip">Skip action</option><option value="jump" disabled={!forward.length}>Branch forward</option>
        {(insideLoop || outcome.kind === "exitLoop") && <option value="exitLoop" disabled={!insideLoop}>Leave the loop</option>}
      </select></label>
      {outcome.kind === "jump" && <label className="field"><span>{label} branch destination</span><select disabled={locked} value={outcome.stepId} onChange={(event) => change({ kind: "jump", stepId: event.target.value })}>
        {!forward.some((step) => step.id === outcome.stepId) && <option value={outcome.stepId}>Missing destination</option>}
        {forward.map((step) => <option key={step.id} value={step.id}>{stepName(step)}</option>)}
      </select></label>}
    </div>;
  }
  let attachmentError = "";
  if (plan) { try { validateVisualAttachments(plan, [...steps]); } catch (error) { attachmentError = String(error); } }
  return <details ref={panel} className="visual-conditions">
    <summary>Visual conditions{plan ? ` (${plan.rules.length})` : ""}</summary>
    <p className="playback-help">Check something before an action, then continue, skip it, branch or stop. References stay on this device. Mac capture uses one pixel per screen point; Windows uses desktop pixels. Picture matching does not scale images.</p>
    {error && <p className="field-error" role="alert">{error}</p>}
    {attachmentError && <p className="field-error" role="alert">{attachmentError}. Retarget or remove the condition.</p>}
    {!rule && <label className="field"><span>New condition checks</span><select disabled={locked} value={newKind} onChange={(event) => setNewKind(event.target.value as DetectorKind)}>
      {detectorKindList.filter((item) => platform === "windows" || (!detectorKinds[item].windowsOnly && item !== "variable")).map((item) => <option key={item} value={item}>{detectorKinds[item].label}</option>)}
    </select></label>}
    {!rule && detectorKinds[newKind].create && <button type="button" className="secondary-button" disabled={locked} onClick={() => void perform(async () => {
      const create = detectorKinds[newKind].create; if (!create) return;
      addCondition(create(area)); updateDraft({ status: "Condition added. Save conditions to use it during playback." });
    })}>Add condition</button>}
    {detectorKinds[kind].usesScreen && <fieldset disabled={locked} className="visual-fields">
      <legend>{kind === "image" ? "Reference capture area" : "Capture area"}</legend>
      <div className="two-column">{(["x", "y", "width", "height"] as const).map((field) => <label className="field" key={field}><span>{field === "x" || field === "y" ? `Capture ${field.toUpperCase()}` : `Capture ${field}`}</span><input type="number" min={field === "width" || field === "height" ? 1 : undefined} value={area[field]} onChange={(event) => updateDraft({ area: { ...area, [field]: Number(event.target.value) }, dirty: true })} /></label>)}</div>
      {picker && <ScreenPickButton mode="area" {...picker} onPick={({ rect }) => updateDraft({ area: rect, dirty: true, status: rect.width * rect.height > 262144
        ? "Area picked. A reference can have at most 262,144 pixels, so pick a smaller area to capture one, or use this area as search bounds."
        : "Area picked. Keep it uncovered by this window while you capture or test." })} />}
      {platform === "macos" && <button className="secondary-button" type="button" onClick={() => void perform(async () => {
        const granted = await invoke<boolean>("visual_capture_permission", { request: true }); updateDraft({ status: granted ? "Screen-capture permission granted." : "Screen Recording access is not granted. Enable it in macOS settings and restart if requested." });
      })}>Request screen-capture permission</button>}
      {kind === "image" && <button type="button" className="secondary-button" onClick={() => void perform(captureReference)}>{rule ? "Recapture reference" : "Capture new condition"}</button>}
    </fieldset>}
    <button type="button" className="secondary-button" disabled={locked || !rule || plan?.rules.length === 32} onClick={() => updateDraft({ ruleId: "", status: "Choose what the new condition checks." })}>New condition</button>
    {plan && plan.rules.length > 0 && <label className="field"><span>Condition</span><select disabled={locked} value={ruleId} onChange={(event) => updateDraft({ ruleId: event.target.value })}><option value="">New condition</option>{plan.rules.map((item, index) => <option key={item.id} value={item.id}>Condition {index + 1}</option>)}</select></label>}
    {rule && plan && <fieldset disabled={locked} className="visual-fields"><legend>Condition settings</legend>
      <p className="inline-help">Checks: {detectorKinds[rule.detector.kind].label}</p>
      <label className="toggle"><input type="checkbox" checked={rule.enabled} onChange={(event) => patch({ enabled: event.target.checked })} />Enable condition</label>
      <label className="field"><span>Before action</span><select value={rule.beforeStepId} onChange={(event) => patch({ beforeStepId: event.target.value })}>
        {!enabled.some((step) => step.id === rule.beforeStepId) && <option value={rule.beforeStepId}>Missing or disabled step</option>}
        {enabled.map((step) => <option key={step.id} value={step.id}>{stepName(step)}</option>)}
      </select></label>
      <DetectorEditor key={`${platform}:${macroId}:${rule.id}`} detector={rule.detector} area={area} picker={picker} onChange={(detector) => patch({ detector })} />
      <p className="playback-help">{detectorKinds[rule.detector.kind].usesScreen ? "Search failures stop playback, regardless of mismatch behavior. " : ""}Conditions cannot run while a synthetic input is held.</p>
      <ConditionActionFields rule={rule} platform={platform} stepType={enabled.find((step) => step.id === rule.beforeStepId)?.type} onChange={(next) => updateRule(() => next)} />
      {(["onMatch", "onMismatch", "onTimeout"] as const).map((field) => <Fragment key={field}>{outcomeControl(outcomeLabels(rule)[field], field)}</Fragment>)}
      <div className="button-row">{rule.detector.kind !== "variable" && <button type="button" className="secondary-button" onClick={() => void perform(async () => {
        checkedPlan(); const expectedEmergencyGeneration = emergencyGeneration;
        const result = await invoke<Detection>("test_visual_condition", { rule, target, expectedEmergencyGeneration });
        updateDraft({ status: describeDetection(rule.detector.kind, result) });
      })}>{detectorKinds[rule.detector.kind].usesScreen ? "Test current screen" : "Try once"}</button>}<button type="button" className="secondary-button" onClick={() => updateDraft({ plan: { ...plan, rules: plan.rules.filter((item) => item.id !== rule.id) }, ruleId: "", dirty: true })}>Remove condition</button></div>
    </fieldset>}
    <div className="button-row">
      <button className="primary-button" disabled={locked || !dirty || Boolean(attachmentError)} onClick={() => void perform(async () => {
        const next = checkedPlan(); validateVisualAttachments(next, [...steps]);
        await invoke("save_visual_conditions", { plan: storedVisualPlan(next) });
        recovery.remove(`visual:${platform}:${macroId}`);
        updateDraft({ dirty: false, sourcePlan: structuredClone(next), status: "Visual conditions saved." });
      })}>Save conditions</button>
      <button className="secondary-button" disabled={locked} onClick={() => { try { download(checkedPlan()); } catch (error) { updateDraft({ error: String(error) }); } }}>Export conditions</button>
    </div>
    <label className="field"><span>Import condition bundle</span><input type="file" accept="application/json,.json" disabled={locked} onChange={(event) => {
      const file = event.target.files?.[0]; event.target.value = ""; if (!file) return;
      void perform(async () => { if (file.size > 48000000) throw new Error("Condition bundle exceeds size limit"); const next = parseVisualPlan(JSON.parse(await file.text()));
        if (next.key.platform !== platform) throw new Error("Cannot import foreign-platform visual conditions");
        next.key = { platform, macroId }; updateDraft({ plan: next, ruleId: next.rules[0]?.id ?? "", dirty: true, status: "Imported into an unsaved draft. If macro import changed step IDs, retarget each Before action and branch destination, then save." }); });
    }} /></label>
    <p className="playback-help">Ordinary macro JSON and condition JSON are separate files. Complete library bundles include saved conditions, but never unsaved drafts.</p>
    <p role="status" aria-live="polite">{busy ? "Working…" : status}{dirty && !busy ? " Unsaved condition changes." : ""}</p>
  </details>;
}
