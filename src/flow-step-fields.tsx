import { useId, useState } from "react";
import { MAX_LOOP_PASSES, MAX_VARIABLE_NAME, type FlowStep } from "./flow-steps";
import type { InputStep, VariableValue } from "./types";

/** The step editor's fields for loops and variables. */
export function FlowStepFields({ step, disabled, onChange }: {
  step: FlowStep; disabled: boolean; onChange: (step: InputStep) => void;
}) {
  const help = useId();
  if (step.type === "loopEnd") {
    return <p className="playback-help step-editor-wide">
      To repeat until something happens, attach a visual condition to this step and choose Leave the loop as its outcome.
    </p>;
  }
  if (step.type === "loopStart") {
    return <>
      <label className="field">
        <span>Repeat at most (times)</span>
        <input type="number" min="1" max={MAX_LOOP_PASSES} value={step.count} disabled={disabled} aria-describedby={help}
          onChange={(event) => onChange({ ...step, count: Math.round(Number(event.target.value)) })} />
      </label>
      <p className="playback-help step-editor-wide" id={help}>
        The steps up to the end of the loop repeat. A wait on the end of the loop comes before every new pass. To stop earlier, attach a visual condition inside the loop and choose Leave the loop.
      </p>
    </>;
  }
  const { change } = step;
  return <>
    <label className="field">
      <span>Variable name</span>
      <input value={step.name} maxLength={MAX_VARIABLE_NAME} disabled={disabled} aria-describedby={help} onChange={(event) => onChange({ ...step, name: event.target.value })} />
    </label>
    <label className="field">
      <span>What to do</span>
      <select value={change.kind} disabled={disabled} onChange={(event) => onChange({ ...step, change: event.target.value === "add" ? { kind: "add", amount: 1 } : { kind: "set", value: 0 } })}>
        <option value="set">Set to a value</option>
        <option value="add">Add a number</option>
      </select>
    </label>
    {change.kind === "add"
      ? <NumberField key="amount" label="Amount to add" value={change.amount} disabled={disabled} onChange={(amount) => onChange({ ...step, change: { kind: "add", amount } })} />
      : <ValueFields value={change.value} disabled={disabled} onChange={(value) => onChange({ ...step, change: { kind: "set", value } })} />}
    <p className="playback-help step-editor-wide" id={help}>
      Variables start empty each time the macro starts and keep their values between its runs. Adding to an empty variable counts from 0, and a negative number subtracts. Text is saved in the macro as readable text, so do not enter passwords.
    </p>
  </>;
}

/** A number or text, chosen explicitly so that text such as "5" stays text. */
export function ValueFields({ value, disabled, onChange }: {
  value: VariableValue; disabled: boolean; onChange: (value: VariableValue) => void;
}) {
  return <>
    <label className="field">
      <span>Kind of value</span>
      <select value={typeof value === "string" ? "text" : "number"} disabled={disabled} onChange={(event) => onChange(event.target.value === "text" ? "" : 0)}>
        <option value="number">Number</option>
        <option value="text">Text</option>
      </select>
    </label>
    {typeof value === "string"
      ? <label className="field"><span>Value</span><input value={value} disabled={disabled} onChange={(event) => onChange(event.target.value)} /></label>
      : <NumberField label="Value" value={value} disabled={disabled} onChange={onChange} />}
  </>;
}

/** An empty field is not zero. Saving refuses it. */
const parsed = (text: string) => text.trim() === "" ? NaN : Number(text);

/** Keeps what is typed, so that a minus sign or a trailing point is not lost. */
function NumberField({ label, value, disabled, onChange }: {
  label: string; value: number; disabled: boolean; onChange: (value: number) => void;
}) {
  const [text, setText] = useState(String(value));
  const shown = Object.is(parsed(text), value) ? text : String(value);
  return <label className="field">
    <span>{label}</span>
    <input type="number" step="any" value={shown} disabled={disabled} onChange={(event) => { setText(event.target.value); onChange(parsed(event.target.value)); }} />
  </label>;
}
