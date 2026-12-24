import { useState } from "react";
import {
  DEFAULT_CHAR_DELAY_MS,
  KEY_CHOICES,
  KEY_MODIFIERS,
  MAX_TYPED_CHARACTERS,
  matchingKeyChoice,
  modifierLabel,
  type CombinedStep,
} from "./combined-steps";
import { FlowStepFields } from "./flow-step-fields";
import { isFlowStep } from "./flow-steps";
import type { InputStep, MouseButton } from "./types";

const integer = (value: string) => {
  const parsed = Number(value);
  return Number.isFinite(parsed) ? Math.round(parsed) : 0;
};

/** The step editor's fields for the steps added after 1.1.0. */
export function CombinedStepFields({ step, disabled, onChange }: {
  step: CombinedStep;
  disabled: boolean;
  onChange: (step: InputStep) => void;
}) {
  if (isFlowStep(step)) return <FlowStepFields step={step} disabled={disabled} onChange={onChange} />;
  if (step.type === "typeText") return <TypeTextFields step={step} disabled={disabled} onChange={onChange} />;
  if (step.type === "keyPress") return <KeyPressFields step={step} disabled={disabled} onChange={onChange} />;
  return (
    <>
      <label className="field">
        <span>Mouse button</span>
        <select value={step.button} disabled={disabled} onChange={(event) => onChange({ ...step, button: event.target.value as MouseButton })}>
          <option value="left">Left</option>
          <option value="right">Right</option>
          <option value="middle">Middle</option>
          <option value="x1">X1</option>
          <option value="x2">X2</option>
        </select>
      </label>
      <label className="field">
        <span>Clicks</span>
        <select value={step.clicks} disabled={disabled} onChange={(event) => onChange({ ...step, clicks: event.target.value === "2" ? 2 : 1 })}>
          <option value="1">Single</option>
          <option value="2">Double</option>
        </select>
      </label>
      <label className="field">
        <span>X coordinate</span>
        <input type="number" value={step.x} disabled={disabled} onChange={(event) => onChange({ ...step, x: integer(event.target.value) })} />
      </label>
      <label className="field">
        <span>Y coordinate</span>
        <input type="number" value={step.y} disabled={disabled} onChange={(event) => onChange({ ...step, y: integer(event.target.value) })} />
      </label>
    </>
  );
}

function TypeTextFields({ step, disabled, onChange }: {
  step: Extract<CombinedStep, { type: "typeText" }>;
  disabled: boolean;
  onChange: (step: InputStep) => void;
}) {
  const changeDelay = (value: string) => {
    const { charDelayMs: _, ...rest } = step;
    onChange(value === "" ? rest : { ...rest, charDelayMs: Math.max(0, integer(value)) });
  };
  return (
    <>
      <label className="field">
        <span>Wait after each character (ms)</span>
        <input type="number" min="0" placeholder={String(DEFAULT_CHAR_DELAY_MS)} value={step.charDelayMs ?? ""} disabled={disabled} onChange={(event) => changeDelay(event.target.value)} />
      </label>
      <label className="field step-editor-wide">
        <span>Text to type</span>
        <textarea value={step.text} maxLength={MAX_TYPED_CHARACTERS * 2} disabled={disabled} aria-describedby="type-text-help" onChange={(event) => onChange({ ...step, text: event.target.value })} />
      </label>
      <p className="playback-help step-editor-wide" id="type-text-help">
        A new line presses Enter and a tab presses Tab. Some apps lose characters when the wait is shorter than {DEFAULT_CHAR_DELAY_MS} ms. The text is saved in the macro as readable text, so do not enter passwords.
      </p>
    </>
  );
}

function KeyPressFields({ step, disabled, onChange }: {
  step: Extract<CombinedStep, { type: "keyPress" }>;
  disabled: boolean;
  onChange: (step: InputStep) => void;
}) {
  const [custom, setCustom] = useState(() => !matchingKeyChoice(step));
  const chooseKey = (label: string) => {
    const choice = KEY_CHOICES.find((item) => item.label === label);
    setCustom(!choice);
    // The scan code decides which key is sent, so the previous key's must not
    // stay behind when only the virtual key is changed.
    onChange({ ...step, ...(choice ?? { scanCode: 0, extended: false }) });
  };
  return (
    <>
      <label className="field">
        <span>Key</span>
        <select value={custom ? "" : step.label} disabled={disabled} onChange={(event) => chooseKey(event.target.value)}>
          {KEY_CHOICES.map(({ label }) => <option key={label} value={label}>{label}</option>)}
          <option value="">Other key</option>
        </select>
      </label>
      <fieldset className="key-modifiers step-editor-wide">
        <legend>Hold while pressing</legend>
        {KEY_MODIFIERS.map((modifier) => (
          <label className="toggle-field" key={modifier}>
            <input
              type="checkbox"
              checked={step.modifiers.includes(modifier)}
              disabled={disabled}
              onChange={(event) => onChange({
                ...step,
                modifiers: KEY_MODIFIERS.filter((item) => item === modifier ? event.target.checked : step.modifiers.includes(item)),
              })}
            />
            <span>{modifierLabel(modifier)}</span>
          </label>
        ))}
      </fieldset>
      {custom && (
        <>
          <label className="field">
            <span>Key label</span>
            <input value={step.label} disabled={disabled} onChange={(event) => onChange({ ...step, label: event.target.value })} />
          </label>
          <label className="field">
            <span>Virtual key</span>
            <input type="number" min="0" max="65535" value={step.vk} disabled={disabled} onChange={(event) => onChange({ ...step, vk: integer(event.target.value) })} />
          </label>
          <label className="field">
            <span>Scan code</span>
            <input type="number" min="0" max="65535" value={step.scanCode} disabled={disabled} onChange={(event) => onChange({ ...step, scanCode: integer(event.target.value) })} />
          </label>
          <label className="toggle-field editor-toggle">
            <input type="checkbox" checked={step.extended} disabled={disabled} onChange={(event) => onChange({ ...step, extended: event.target.checked })} />
            <span>Extended key</span>
          </label>
        </>
      )}
    </>
  );
}
