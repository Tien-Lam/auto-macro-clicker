import { useId, useMemo } from "react";
import { invoke } from "./ipc";
import { useSessionRecovery } from "./session-recovery-provider";
import { useVisualConditionsDraft } from "./visual-condition-drafts";
import { parseVisualPlan, validateVisualAttachments } from "./visual-conditions";
import type { VisualKey, VisualMatch, VisualOutcome, VisualPlan, VisualReference, VisualRule, VisualScope, VisualTarget } from "./visual-conditions";

function preview(reference: VisualReference): string {
  const canvas = document.createElement("canvas"); canvas.width = reference.width; canvas.height = reference.height;
  const context = canvas.getContext("2d"); if (!context) return "";
  const pixels = Uint8ClampedArray.from(atob(reference.rgbaBase64), (char) => char.charCodeAt(0));
  context.putImageData(new ImageData(pixels, reference.width, reference.height), 0, 0);
  return canvas.toDataURL("image/png");
}
function download(plan: VisualPlan) {
  const url = URL.createObjectURL(new Blob([JSON.stringify(plan, null, 2)], { type: "application/json" }));
  const anchor = document.createElement("a"); anchor.href = url; anchor.download = "visual-conditions.json"; anchor.click(); URL.revokeObjectURL(url);
}

export function VisualConditionsPanel({ macroKey, steps, target, disabled, emergencyGeneration }: {
  macroKey: VisualKey; steps: readonly { id: string; enabled: boolean }[]; target: VisualTarget; disabled: boolean; emergencyGeneration: number;
}) {
  const recovery = useSessionRecovery();
  const [{ plan, ruleId, area, busy, error, status, dirty }, updateDraft] = useVisualConditionsDraft(macroKey);
  const panelId = useId();
  const { platform, macroId } = macroKey;
  const rule = plan?.rules.find((item) => item.id === ruleId);
  const image = useMemo(() => rule ? preview(rule.reference) : "", [rule?.reference]);
  const locked = disabled || busy || !plan;
  const stepNumbers = new Map(steps.map((step, index) => [step.id, index + 1]));
  const enabled = steps.filter((step) => step.enabled);
  const forward = enabled.slice(enabled.findIndex((step) => step.id === rule?.beforeStepId) + 1);
  function patch(change: Partial<VisualRule>) {
    updateDraft((draft) => ({ ...draft, plan: draft.plan ? { ...draft.plan, rules: draft.plan.rules.map((item) => item.id === ruleId ? { ...item, ...change } : item) } : null, dirty: true, status: "" }));
  }
  async function perform(action: () => Promise<void>) {
    updateDraft({ busy: true, error: "", status: "" });
    try { await action(); } catch (error) { updateDraft({ error: error instanceof Error ? error.message : String(error) }); }
    finally { updateDraft({ busy: false }); }
  }
  async function captureReference() {
    const expectedEmergencyGeneration = emergencyGeneration;
    const reference = await invoke<VisualReference>("capture_visual_reference", { rect: area, target, expectedEmergencyGeneration });
    if (!plan) return;
    if (rule) {
      patch({ reference, scope: rule.scope.kind === "location" ? { kind: "location", rect: { ...area, width: reference.width, height: reference.height } } : rule.scope });
    } else {
      const attached = enabled.find((step) => !plan.rules.some((item) => item.beforeStepId === step.id));
      if (!attached) throw new Error("Add or enable an unconditioned timeline step first");
      const next: VisualRule = { id: crypto.randomUUID(), beforeStepId: attached.id, enabled: true, scope: { kind: "location", rect: area }, reference, thresholdPercent: 95, onMatch: { kind: "continue" }, onMismatch: { kind: "stop" } };
      const updated = parseVisualPlan({ ...plan, rules: [...plan.rules, next] }); updateDraft({ plan: updated, ruleId: next.id, dirty: true });
    }
    updateDraft({ status: "Reference captured locally. Save conditions to use it during playback." });
  }
  function changeScope(kind: VisualScope["kind"]) {
    if (!rule) return;
    patch({ scope: kind === "location" ? { kind, rect: { ...area, width: rule.reference.width, height: rule.reference.height } } : kind === "region" ? { kind, rect: area } : { kind } });
  }
  function outcomeControl(label: string, field: "onMatch" | "onMismatch") {
    if (!rule) return null;
    const outcome = rule[field];
    return <div className="stack">
      <label className="field"><span>{label}</span><select disabled={locked} value={outcome.kind} onChange={(event) => {
        const kind = event.target.value as VisualOutcome["kind"];
        patch({ [field]: kind === "jump" ? { kind, stepId: forward[0]?.id ?? "" } : { kind } });
      }}>
        <option value="continue">Continue action</option><option value="stop">Stop macro</option><option value="skip">Skip action</option><option value="jump" disabled={!forward.length}>Branch forward</option>
      </select></label>
      {outcome.kind === "jump" && <label className="field"><span>{label} branch destination</span><select disabled={locked} value={outcome.stepId} onChange={(event) => patch({ [field]: { kind: "jump", stepId: event.target.value } })}>
        {!forward.some((step) => step.id === outcome.stepId) && <option value={outcome.stepId}>Missing destination</option>}
        {forward.map((step) => <option key={step.id} value={step.id}>Step {stepNumbers.get(step.id)}</option>)}
      </select></label>}
    </div>;
  }
  let attachmentError = "";
  if (plan) { try { validateVisualAttachments(plan, [...steps]); } catch (error) { attachmentError = String(error); } }
  return <details className="visual-conditions">
    <summary>Visual conditions{plan ? ` (${plan.rules.length})` : ""}</summary>
    <p className="playback-help">Compare visible pixels before an action. References stay on this device. Mac capture uses one pixel per screen point; Windows uses desktop pixels. Matching does not scale images or recognize text.</p>
    {error && <p className="field-error" role="alert">{error}</p>}
    {attachmentError && <p className="field-error" role="alert">{attachmentError}. Retarget or remove the condition.</p>}
    <fieldset disabled={locked} className="visual-fields">
      <legend>Reference capture area</legend>
      <div className="two-column">{(["x", "y", "width", "height"] as const).map((field) => <label className="field" key={field}><span>{field === "x" || field === "y" ? `Capture ${field.toUpperCase()}` : `Capture ${field}`}</span><input type="number" min={field === "width" || field === "height" ? 1 : undefined} value={area[field]} onChange={(event) => updateDraft({ area: { ...area, [field]: Number(event.target.value) }, dirty: true })} /></label>)}</div>
      {platform === "macos" && <button className="secondary-button" type="button" onClick={() => void perform(async () => {
        const granted = await invoke<boolean>("visual_capture_permission", { request: true }); updateDraft({ status: granted ? "Screen-capture permission granted." : "Screen Recording access is not granted. Enable it in macOS settings and restart if requested." });
      })}>Request screen-capture permission</button>}
      <div className="button-row"><button type="button" className="secondary-button" onClick={() => void perform(captureReference)}>{rule ? "Recapture reference" : "Capture new condition"}</button>
        <button type="button" className="secondary-button" disabled={!rule || plan?.rules.length === 32} onClick={() => updateDraft({ ruleId: "", status: "Set the capture area, then capture a new condition." })}>New condition</button></div>
    </fieldset>
    {plan && plan.rules.length > 0 && <label className="field"><span>Condition</span><select disabled={locked} value={ruleId} onChange={(event) => updateDraft({ ruleId: event.target.value })}><option value="">New condition</option>{plan.rules.map((item, index) => <option key={item.id} value={item.id}>Condition {index + 1}</option>)}</select></label>}
    {rule && plan && <fieldset disabled={locked} className="visual-fields"><legend>Condition settings</legend>
      {image && <img className="visual-reference" src={image} alt="Captured visual reference" />}
      <label className="toggle"><input type="checkbox" checked={rule.enabled} onChange={(event) => patch({ enabled: event.target.checked })} />Enable condition</label>
      <label className="field"><span>Before action</span><select value={rule.beforeStepId} onChange={(event) => patch({ beforeStepId: event.target.value })}>
        {!enabled.some((step) => step.id === rule.beforeStepId) && <option value={rule.beforeStepId}>Missing or disabled step</option>}
        {enabled.map((step) => <option key={step.id} value={step.id}>Step {stepNumbers.get(step.id)}</option>)}
      </select></label>
      <label className="field"><span>Search scope</span><select value={rule.scope.kind} onChange={(event) => changeScope(event.target.value as VisualScope["kind"])}><option value="location">Fixed location</option><option value="region">Bounded region</option><option value="window">Selected visible window</option><option value="screen">Anywhere on screen</option></select></label>
      {(rule.scope.kind === "region" || rule.scope.kind === "location") && <>
        <p className="inline-help">Search bounds: {rule.scope.rect.x}, {rule.scope.rect.y}, {rule.scope.rect.width} × {rule.scope.rect.height}</p>
        <button className="secondary-button" type="button" onClick={() => changeScope(rule.scope.kind)}>Use capture area as search bounds</button>
      </>}
      <label className="field"><span>Minimum similarity (%)</span><input type="number" min="1" max="100" value={rule.thresholdPercent} onChange={(event) => patch({ thresholdPercent: Number(event.target.value) })} aria-describedby={`${panelId}-similarity`} /></label>
      <p id={`${panelId}-similarity`} className="playback-help">100 requires identical RGB pixels. Lower values allow more color difference. Search failures stop playback, regardless of mismatch behavior. Conditions cannot run while a synthetic input is held.</p>
      {outcomeControl("On match", "onMatch")}{outcomeControl("On mismatch", "onMismatch")}
      <div className="button-row"><button type="button" className="secondary-button" onClick={() => void perform(async () => {
        parseVisualPlan(plan); const expectedEmergencyGeneration = emergencyGeneration;
        const result = await invoke<VisualMatch>("test_visual_condition", { rule, target, expectedEmergencyGeneration });
        updateDraft({ status: result.matched ? `Match found${result.similarityPercent !== null ? ` (${result.similarityPercent.toFixed(1)}%)` : ""}. No input sent.` : "No match at this threshold. No input sent." });
      })}>Test current screen</button><button type="button" className="secondary-button" onClick={() => updateDraft({ plan: { ...plan, rules: plan.rules.filter((item) => item.id !== rule.id) }, ruleId: "", dirty: true })}>Remove condition</button></div>
    </fieldset>}
    <div className="button-row">
      <button className="primary-button" disabled={locked || !dirty || Boolean(attachmentError)} onClick={() => void perform(async () => {
        const next = parseVisualPlan(plan); validateVisualAttachments(next, [...steps]);
        await invoke("save_visual_conditions", { plan: next });
        recovery.remove(`visual:${platform}:${macroId}`);
        updateDraft({ dirty: false, sourcePlan: structuredClone(next), status: "Visual conditions saved." });
      })}>Save conditions</button>
      <button className="secondary-button" disabled={locked} onClick={() => { try { download(parseVisualPlan(plan)); } catch (error) { updateDraft({ error: String(error) }); } }}>Export conditions</button>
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
