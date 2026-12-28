import { useState } from "react";
import { detectorKinds, detectorKindList, type DetectorKind } from "../detectors";
import { createLoopEnd } from "../flow-steps";
import { invoke } from "../ipc";
import { createInputStep, type InputStepType } from "../macro-utils";
import { previewBulkTiming, type BulkTimingChange } from "../timeline-editing";
import type { InputStep, ScreenSelection } from "../types";
import type { VisualRule } from "../visual-conditions";
import { useApp } from "./app-context";
import { copySteps, withRule } from "./flow-model";
import { usePage } from "./page-context";
import { recordBlocker } from "./readiness";
import { Chips, Dialog, DialogRow, NumberField } from "./ui";
import { keyNames, plural, quoted, shortTime, stepName } from "./words";
import { errorText } from "./workspace";

export const STEP_KINDS: Record<Exclude<InputStepType, "loopEnd">, string> = {
  click: "Click", keyPress: "Press a key", typeText: "Type text", wait: "Wait", loopStart: "Repeat some steps", setVariable: "Remember a value",
  mouseMove: "Move the pointer", mouseDown: "Hold a mouse button down", mouseUp: "Let a mouse button go", wheel: "Scroll", keyDown: "Hold a key down", keyUp: "Let a key go",
};
export const CHECK_KINDS: Record<DetectorKind, string> = {
  image: "A picture", pixel: "A color", bar: "How full a bar is", text: "Some words", number: "A number", variable: "A remembered value", chance: "Chance",
};
const FIRST_AREA = { x: 0, y: 0, width: 200, height: 100 };
const MAX_CHECKS = 32;

function middleOfScreen() {
  const ratio = window.devicePixelRatio || 1;
  return { x: Math.round(window.screen.width * ratio / 2), y: Math.round(window.screen.height * ratio / 2) };
}
function newSteps(type: InputStepType): InputStep[] {
  const step = createInputStep(type);
  switch (step.type) {
    case "loopStart": return [{ ...step, count: 3 }, createInputStep("wait"), createLoopEnd()];
    case "typeText": return [{ ...step, text: "Your text", delayMs: 100 }];
    case "wait": return [{ ...step, durationMs: 1_000 }];
    case "wheel": return [{ ...step, ...middleOfScreen(), delta: -120, delayMs: 100 }];
    case "click": case "mouseMove": case "mouseDown": case "mouseUp": return [{ ...step, ...middleOfScreen(), delayMs: 100 }];
    case "keyPress": case "keyDown": case "keyUp": return [{ ...step, delayMs: 100 }];
    default: return [step];
  }
}

export function PageDialogs() {
  const { dialog } = usePage();
  switch (dialog?.name) {
    case "add": return <AddDialog at={dialog.at} />;
    case "check": return <CheckDialog at={dialog.at} />;
    case "record": return <RecordDialog at={dialog.at} />;
    case "timing": return <TimingDialog />;
    case "export": return <ExportDialog />;
    default: return null;
  }
}

/** Puts a new check before a step. A picture has to be taken first. */
function CheckKinds({ at }: { at: number }) {
  const { state, store } = useApp();
  const { macro, plan, edit, select, setDialog } = usePage();
  const step = macro.steps[at];
  const access = { target: { platform: "windows" as const, target: macro.target }, generation: state.emergency.generation };
  function add(detector: VisualRule["detector"]) {
    const rule: VisualRule = { id: crypto.randomUUID(), beforeStepId: step.id, enabled: step.enabled, detector, ...(step.type === "loopEnd" ? { onMatch: { kind: "exitLoop" }, onMismatch: { kind: "continue" } } : { onMatch: { kind: "continue" }, onMismatch: { kind: step.type === "mouseDown" ? "skipClick" : "skip" } }) };
    if (edit({ plan: withRule(plan, rule) }, "Check added")) select({ kind: "check", id: step.id }, { reveal: true, focus: true });
  }
  async function choose(kind: DetectorKind) {
    setDialog(null);
    const { create } = detectorKinds[kind];
    if (create) return add(create(FIRST_AREA));
    try {
      const picture = await store.whileUsingScreen(() => invoke<Extract<ScreenSelection, { kind: "picture" }> | null>("pick_from_screen", { mode: "picture", expectedEmergencyGeneration: access.generation }));
      if (picture) add({ kind: "image", scope: { kind: "location", rect: picture.rect }, reference: picture.reference, thresholdPercent: 95 });
    } catch (error) { store.fail(`The picture was not taken. ${errorText(error)}`); }
  }
  if (plan.rules.length >= MAX_CHECKS) return <p>This macro has {MAX_CHECKS} checks, which is the most it can have.</p>;
  return <div className="chips">{detectorKindList.map((kind) => <button key={kind} type="button" onClick={() => void choose(kind)}>{CHECK_KINDS[kind]}</button>)}</div>;
}

function CheckDialog({ at }: { at: number }) {
  const { setDialog } = usePage();
  return <Dialog title="What should it look for?" note={`The check happens before step ${at + 1}. For a picture, you mark it on the screen.`} onClose={() => setDialog(null)}><CheckKinds at={at} /></Dialog>;
}

function AddDialog({ at }: { at: number }) {
  const { state, store } = useApp();
  const { macro, rules, insert, setDialog } = usePage();
  const step = macro.steps[at];
  const kinds = (title: string, types: Exclude<InputStepType, "loopEnd">[]) => <div className="fld" role="group" aria-label={title}><span>{title}</span>
    <div className="chips">{types.map((type) => <button key={type} type="button" onClick={() => insert(at, newSteps(type), type === "loopStart" ? "Repeat added" : "Step added")}>{STEP_KINDS[type]}</button>)}</div></div>;
  return <Dialog title={step ? `Add a step before step ${at + 1}` : macro.steps.length ? "Add a step at the end" : "What should it do first?"} onClose={() => setDialog(null)}>
    {kinds("Do something", ["click", "typeText", "keyPress", "wheel"])}
    {kinds("Wait, repeat or count", ["wait", "loopStart", "setVariable"])}
    {step && !rules.has(step.id) && <div className="fld" role="group" aria-label={`Check the screen before step ${at + 1}`}><span>Check the screen before step {at + 1}</span><CheckKinds at={at} /></div>}
    {kinds("Less common", ["keyDown", "keyUp", "mouseDown", "mouseUp", "mouseMove"])}
    <div className="fld" role="group" aria-label="Or show it"><span>Or show it</span><div className="chips">
      <button type="button" disabled={recordBlocker(state) !== null} onClick={() => { setDialog(null); void store.record({ macroId: macro.id, edit: { kind: "insert", index: at } }); }}>Record here</button>
      {state.clipboard.length > 0 && <button type="button" onClick={() => insert(at, copySteps(state.clipboard, new Set(state.clipboard.map(({ id }) => id))), "Pasted")}>Paste {plural(state.clipboard.length, "step")}</button>}
    </div></div>
  </Dialog>;
}

function RecordDialog({ at }: { at: number }) {
  const { store } = useApp();
  const { macro, setDialog } = usePage();
  const { steps } = macro;
  const record = (into: Parameters<typeof store.record>[0]) => { setDialog(null); void store.record(into); };
  const row = (title: string, detail: string, action: string, run: () => void) => <DialogRow title={title} detail={detail}><button type="button" className="b" onClick={run}>{action}</button></DialogRow>;
  return <Dialog title="Where should the recording go?" onClose={() => setDialog(null)}
    note={`${quoted(macro.name)} already has ${plural(steps.length, "step")}. ${keyNames("Ctrl+Alt+Esc", "windows")} finishes the recording and keeps it, from any app.`}>
    {row("At the end", "Everything you have stays.", "Record at the end", () => record({ macroId: macro.id, edit: { kind: "insert", index: steps.length } }))}
    {at > 0 && at < steps.length && row(`After step ${at}`, `${stepName(steps[at - 1])}. Everything you have stays.`, "Record after it", () => record({ macroId: macro.id, edit: { kind: "insert", index: at } }))}
    {row("As a new macro", "This one is left alone.", "Record a new macro", () => record(null))}
    {row("Instead of all steps", "The steps you have now are kept under Earlier versions.", "Record over all", () => record({ macroId: macro.id, edit: { kind: "replaceAll" } }))}
  </Dialog>;
}

function TimingDialog() {
  const { macro, chosen, edit, setChosen, setDialog } = usePage();
  const [kind, setKind] = useState<BulkTimingChange["kind"]>("scale");
  const [fields, setFields] = useState<BulkTimingChange["fields"]>("both");
  const [factor, setFactor] = useState(0.5);
  const [ms, setMs] = useState(500);
  const ids = chosen ?? new Set<string>();
  let result: ReturnType<typeof previewBulkTiming> | null = null;
  let problem = "";
  try { result = previewBulkTiming(macro.steps, ids, { kind, fields, value: kind === "scale" ? factor : ms }); } catch (error) { problem = errorText(error); }
  return <Dialog title={`Change waits on ${plural(ids.size, "step")}`} onClose={() => setDialog(null)}
    note={result ? `These waits take ${shortTime(result.beforeMs)} now and ${shortTime(result.afterMs)} after the change.` : problem}>
    <Chips label="How" value={kind} onChange={setKind} choices={[{ value: "scale", label: "Multiply" }, { value: "cap", label: "No longer than" }, { value: "set", label: "Set to" }]} />
    <Chips label="Which waits" value={fields} onChange={setFields} choices={[{ value: "both", label: "All of them" }, { value: "delays", label: "Before steps" }, { value: "waits", label: "Wait steps" }]} />
    {kind === "scale" ? <NumberField key="factor" label="Multiply by" whole={false} min={0} max={1_000} value={factor} onChange={setFactor} />
      : <NumberField key="ms" label="Seconds" unit={1_000} min={0} max={86_400_000} value={ms} onChange={setMs} />}
    <button type="button" className="go" disabled={!result?.changedCount} onClick={() => { if (result) edit({ steps: result.steps }, "Waits changed"); setDialog(null); setChosen(null); }}>Change waits</button>
  </Dialog>;
}

function ExportDialog() {
  const { store } = useApp();
  const { macro, setDialog } = usePage();
  const row = (title: string, detail: string, run: () => unknown) => <DialogRow title={title} detail={detail}><button type="button" className="b" aria-label={`Export: ${title}`} onClick={() => { setDialog(null); void run(); }}>Export</button></DialogRow>;
  return <Dialog title={`Export ${quoted(macro.name)}`} note="A file can show what you typed and parts of your screen. Share it only with people you trust." onClose={() => setDialog(null)}>
    {row("Complete file", "Steps, checks and pictures. Best for another computer.", () => store.exportMacro(macro.id))}
    {row("Steps only", "For version 1.1 and earlier, if it uses nothing newer.", () => store.exportSteps(macro.id))}
    {row("Checks only", "To use them in another macro.", () => store.exportChecks(macro.id))}
  </Dialog>;
}
