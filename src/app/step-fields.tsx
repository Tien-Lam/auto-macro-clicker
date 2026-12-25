import { useState } from "react";
import { DEFAULT_CHAR_DELAY_MS, KEY_CHOICES, KEY_MODIFIERS, modifierLabel } from "../combined-steps";
import { MAX_LOOP_PASSES, variableNameProblem, variableNames, variableValueProblem } from "../flow-steps";
import { validateInputStep } from "../macro-utils";
import type { InputStep, VariableValue } from "../types";
import { usePage } from "./page-context";
import { PlaceFields } from "./pick-place";
import { CheckedField, Chips, NumberField, SecondsField, TextArea, Toggle } from "./ui";
import { BUTTON_CHOICES } from "./word-fields";
import { checkTitle, longTime } from "./words";

const WHEEL_LIMIT = 32_767;

/** The details of one step. The labels say what to choose, and the units are the ones people think in. */
export function StepFields({ step }: { step: InputStep }) {
  const { macro, rules, editStep, editRule, edit, plan, select, setDialog } = usePage();
  const rule = rules.get(step.id);
  const { playback } = macro;
  const change = (part: object) => editStep({ ...step, ...part } as InputStep, Object.keys(part).join());
  // Only a combination that can run is kept.
  const allowed = (part: object) => validateInputStep({ ...step, ...part } as InputStep);

  return <>
    {step.type === "loopEnd" && <p className="mut">Put a check here and choose “Leave the repeat” to stop when something happens.</p>}
    {"button" in step && <Chips label="Mouse button" value={step.button} choices={BUTTON_CHOICES} onChange={(button) => change({ button })} />}
    {step.type === "click" && <Chips label="How" value={step.clicks} choices={[{ value: 1, label: "Single" }, { value: 2, label: "Double" }]} onChange={(clicks) => change({ clicks })} />}
    {"x" in step && (rule?.matchPosition ? <p className="mut">It clicks where the check found its match, so the saved place {step.x}, {step.y} is not used.</p>
      : playback.useCurrentPosition && step.type !== "mouseMove" ? <p className="mut">It clicks where your pointer is. Change that under “About this macro”.</p>
        : <PlaceFields key={step.id} x={step.x} y={step.y} onChange={change} />)}
    {step.type === "wheel" && <NumberField label="Amount" min={-WHEEL_LIMIT} max={WHEEL_LIMIT} value={step.delta} onChange={(delta) => change({ delta })} help="120 is one notch. Minus scrolls down." />}
    {(step.type === "keyPress" || step.type === "keyDown" || step.type === "keyUp") && <KeyFields key={step.id} step={step} change={change} allowed={allowed} />}
    {step.type === "typeText" && <>
      <TextArea label="Text" value={step.text} onChange={(text) => change({ text })} help="Saved as readable text, so never put a password here." />
      <SecondsField label="Seconds after each letter" value={step.charDelayMs ?? DEFAULT_CHAR_DELAY_MS} onChange={(charDelayMs) => change({ charDelayMs })} />
    </>}
    {step.type === "wait" && <SecondsField label="Seconds" value={step.durationMs} onChange={(durationMs) => change({ durationMs })} />}
    {step.type === "loopStart" && <NumberField label="Times, at most" min={1} max={MAX_LOOP_PASSES} value={step.count} onChange={(count) => change({ count })} help="To stop earlier, put a check on a step inside and choose “Leave the repeat”." />}
    {step.type === "setVariable" && <ValueFields step={step} change={change} />}
    {step.type !== "wait" && <SecondsField label="Seconds to wait before" value={step.delayMs} onChange={(delayMs) => change({ delayMs })}
      help={playback.timingMode === "fixed" ? `Not used now. This macro waits ${longTime(playback.fixedStepDelayMs)} before every step.` : undefined} />}
    <h3>Check the screen first</h3>
    <p className="mut">{rule ? `${checkTitle(rule)}.` : "Look for something before this step, then do it, skip it, jump ahead or stop."}</p>
    <div className="chips"><button type="button" onClick={() => rule ? select({ kind: "check", id: step.id }, { reveal: true }) : setDialog({ name: "check", at: macro.steps.indexOf(step) })}>{rule ? "Change the check" : "Add a check"}</button></div>
    <Toggle label="This step is on" on={step.enabled} onChange={(enabled) => {
      if (!enabled && rule?.enabled) edit({ steps: macro.steps.map((item) => item.id === step.id ? { ...item, enabled } : item), plan: { ...plan, rules: plan.rules.map((item) => item.id === rule.id ? { ...item, enabled } : item) } }, "Step and its check turned off");
      else change({ enabled });
    }} />
    {step.enabled && rule && !rule.enabled && <Toggle label="Its check is on" on={false} onChange={(enabled) => editRule({ ...rule, enabled }, "enabled")} />}
  </>;
}

type KeyStep = Extract<InputStep, { type: "keyPress" | "keyDown" | "keyUp" }>;

function KeyFields({ step, change, allowed }: { step: KeyStep; change: (part: object) => void; allowed: (part: object) => string | null }) {
  const [exact, setExact] = useState(false);
  const find = (text: string) => KEY_CHOICES.find(({ label }) => label.toLowerCase() === text.trim().toLowerCase());
  return <>
    <CheckedField label="Key" value={step.label} suggestions={KEY_CHOICES.map(({ label }) => label)} help="A letter, a digit, or a name such as Enter, Space or F5."
      read={(text) => {
        const key = find(text);
        return key ? allowed(key) : "Enter a letter, a digit, or a name such as Enter, Space or F5.";
      }}
      onChange={(text) => change({ ...find(text)! })} />
    {step.type === "keyPress" && <fieldset className="fld"><legend>Hold while pressing</legend>
      <div className="chips">{KEY_MODIFIERS.map((modifier) => {
        const on = step.modifiers.includes(modifier);
        const modifiers = on ? step.modifiers.filter((item) => item !== modifier) : KEY_MODIFIERS.filter((item) => item === modifier || step.modifiers.includes(item));
        const problem = on ? null : allowed({ modifiers });
        return <button key={modifier} type="button" className={on ? "on" : ""} aria-pressed={on} disabled={Boolean(problem)} title={problem ?? undefined} onClick={() => change({ modifiers })}>{modifierLabel(modifier)}</button>;
      })}</div>
    </fieldset>}
    {exact ? <>
      <NumberField label="Virtual key" min={0} max={65_535} value={step.vk} onChange={(vk) => change({ vk })} />
      <NumberField label="Scan code" min={0} max={65_535} value={step.scanCode} onChange={(scanCode) => change({ scanCode })} />
      <Toggle label="Extended key" on={step.extended} onChange={(extended) => change({ extended })} />
    </> : <div className="chips"><button type="button" onClick={() => setExact(true)}>Exact key codes</button></div>}
  </>;
}

export const readNumberValue = (text: string): string | null => /^[+-]?(\d+\.?\d*|\.\d+)$/.test(text.trim()) ? variableValueProblem(Number(text)) : "Enter a number, such as 50 or -2.5.";

/** A value that can be remembered: a number or text. */
export function RememberedValue({ value, onChange }: { value: VariableValue; onChange: (value: VariableValue) => void }) {
  return <>
    <Chips label="Kind of value" value={typeof value === "string"} choices={[{ value: false, label: "Number" }, { value: true, label: "Text" }]} onChange={(text) => onChange(text ? "text" : 0)} />
    {typeof value === "number" ? <CheckedField label="Value" inputMode="text" value={String(value)} read={readNumberValue} onChange={(text) => onChange(Number(text))} />
      : <CheckedField label="Value" value={value} read={variableValueProblem} onChange={onChange} />}
  </>;
}

function ValueFields({ step, change }: { step: Extract<InputStep, { type: "setVariable" }>; change: (part: object) => void }) {
  const { macro } = usePage();
  const { change: action } = step;
  return <>
    <CheckedField label="Name" value={step.name} read={variableNameProblem} suggestions={[...new Set(variableNames(macro.steps))]} onChange={(name) => change({ name })} />
    <Chips label="What to do" value={action.kind} choices={[{ value: "set", label: "Set it to" }, { value: "add", label: "Add to it" }]} onChange={(kind) => change({ change: kind === "add" ? { kind, amount: 1 } : { kind, value: 0 } })} />
    {action.kind === "add" ? <CheckedField label="Value" inputMode="text" value={String(action.amount)} read={readNumberValue} onChange={(text) => change({ change: { kind: "add", amount: Number(text) } })} />
      : <RememberedValue value={action.value} onChange={(value) => change({ change: { kind: "set", value } })} />}
    <p className="mut">Remembered values start empty each time the macro starts.</p>
  </>;
}
