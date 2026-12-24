import { useEffect, useId, useState } from "react";
import { MAX_RANDOM_RADIUS_PX } from "./run-settings";
import { DEFAULT_SIMPLE_CLICKER, MIN_CLICK_INTERVAL_MS, readSimpleClicker } from "./simple-clicker";
import type { SimpleClicker } from "./simple-clicker";
import type { MacroProfile, MouseButton } from "./types";

const BUTTON_LABELS: Record<MouseButton, string> = { left: "Left", right: "Right", middle: "Middle", x1: "X1", x2: "X2" };

/** Number fields stay text while they are edited, so they can be cleared. */
interface Form {
  interval: string;
  button: MouseButton;
  doubleClick: boolean;
  atPointer: boolean;
  x: string;
  y: string;
  untilStopped: boolean;
  clicks: string;
  startDelay: string;
  randomDelay: string;
  randomRadius: string;
}

function formFor(clicker: SimpleClicker): Form {
  return {
    interval: String(clicker.intervalMs),
    button: clicker.button,
    doubleClick: clicker.doubleClick,
    atPointer: clicker.point === null,
    x: String(clicker.point?.x ?? 0),
    y: String(clicker.point?.y ?? 0),
    untilStopped: clicker.clicks === null,
    clicks: String(clicker.clicks ?? 100),
    startDelay: String(clicker.startDelayMs),
    randomDelay: String(clicker.randomDelayMs),
    randomRadius: String(clicker.randomRadiusPx),
  };
}

function wholeNumber(label: string, text: string, min: number, max: number): number {
  const value = Number(text);
  if (!text.trim() || !Number.isSafeInteger(value) || value < min || value > max) {
    throw new Error(max === Number.MAX_SAFE_INTEGER
      ? `${label} must be a whole number of at least ${min}.`
      : `${label} must be a whole number from ${min} to ${max}.`);
  }
  return value;
}

function parseForm(form: Form): SimpleClicker {
  const { MAX_SAFE_INTEGER } = Number;
  return {
    intervalMs: wholeNumber("Click every", form.interval, MIN_CLICK_INTERVAL_MS, MAX_SAFE_INTEGER),
    button: form.button,
    doubleClick: form.doubleClick,
    point: form.atPointer ? null : {
      x: wholeNumber("X", form.x, -2_147_483_648, 2_147_483_647),
      y: wholeNumber("Y", form.y, -2_147_483_648, 2_147_483_647),
    },
    clicks: form.untilStopped ? null : wholeNumber("Times to click", form.clicks, 1, 4_294_967_295),
    startDelayMs: wholeNumber("Clicker start delay", form.startDelay, 0, MAX_SAFE_INTEGER),
    randomDelayMs: wholeNumber("Random extra wait", form.randomDelay, 0, MAX_SAFE_INTEGER),
    randomRadiusPx: wholeNumber("Random distance", form.randomRadius, 0, MAX_RANDOM_RADIUS_PX),
  };
}

/** Creates and edits an ordinary macro that clicks one place at an interval. */
export function SimpleClickerPanel({ macos, selected, disabled, onCreate, onUpdate }: {
  macos: boolean;
  selected: MacroProfile | null;
  disabled: boolean;
  onCreate: (clicker: SimpleClicker) => Promise<void>;
  onUpdate: (clicker: SimpleClicker) => Promise<void>;
}) {
  const current = selected && readSimpleClicker(selected);
  // Follow the selected clicker, also when the inspector or an undo changes it.
  const source = current ? JSON.stringify([selected.id, current]) : null;
  const [form, setForm] = useState(() => formFor(current ?? DEFAULT_SIMPLE_CLICKER));
  const [error, setError] = useState("");
  const errorId = useId();
  useEffect(() => {
    if (!source) return;
    setForm(formFor((JSON.parse(source) as [string, SimpleClicker])[1]));
    setError("");
  }, [source]);

  const patch = (change: Partial<Form>) => setForm((value) => ({ ...value, ...change }));
  const submit = async (action: (clicker: SimpleClicker) => Promise<void>) => {
    try {
      setError("");
      await action(parseForm(form));
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    }
  };
  const number = (label: string, field: "interval" | "x" | "y" | "clicks" | "startDelay" | "randomDelay" | "randomRadius", min?: number, max?: number) =>
    <label className="field">
      <span>{label}</span>
      <input type="number" min={min} max={max} step="1" value={form[field]} onChange={(event) => patch({ [field]: event.target.value })} />
    </label>;

  // Mac macros cannot follow the pointer or run until stopped, and need a recorded screen position.
  if (macos) return <details className="simple-clicker-panel">
    <summary>Simple clicker</summary>
    <p className="playback-help">The simple clicker is not available on a Mac yet. Record the clicks in a macro instead.</p>
  </details>;

  return <details className="simple-clicker-panel">
    <summary>Simple clicker</summary>
    <p className="playback-help">Clicks one place again and again without a recording. It is saved as an ordinary macro, so its target, trigger and steps can be edited as usual.</p>
    <fieldset className="visual-fields" disabled={disabled} aria-describedby={error ? errorId : undefined}>
      <legend>Clicker settings</legend>
      <div className="two-column">
        {number("Click every (ms)", "interval", MIN_CLICK_INTERVAL_MS)}
        <label className="field">
          <span>Click with</span>
          <select value={form.button} onChange={(event) => patch({ button: event.target.value as MouseButton })}>
            {Object.entries(BUTTON_LABELS).map(([button, label]) => <option key={button} value={button}>{label}</option>)}
          </select>
        </label>
        <label className="field">
          <span>Click type</span>
          <select value={form.doubleClick ? "double" : "single"} onChange={(event) => patch({ doubleClick: event.target.value === "double" })}>
            <option value="single">Single click</option>
            <option value="double">Double click</option>
          </select>
        </label>
        <label className="field">
          <span>Click at</span>
          <select value={form.atPointer ? "pointer" : "point"} onChange={(event) => patch({ atPointer: event.target.value === "pointer" })}>
            <option value="pointer">Current pointer</option>
            <option value="point">Fixed point</option>
          </select>
        </label>
        {!form.atPointer && number("Point X", "x")}
        {!form.atPointer && number("Point Y", "y")}
        <label className="field">
          <span>Stop</span>
          <select value={form.untilStopped ? "stopped" : "count"} onChange={(event) => patch({ untilStopped: event.target.value === "stopped" })}>
            <option value="stopped">When I stop it</option>
            <option value="count">After a set number</option>
          </select>
        </label>
        {!form.untilStopped && number(form.doubleClick ? "Times to double-click" : "Times to click", "clicks", 1)}
        {number("Clicker start delay (ms)", "startDelay", 0)}
        {number("Random extra wait (ms)", "randomDelay", 0)}
        {number("Random distance (px)", "randomRadius", 0, MAX_RANDOM_RADIUS_PX)}
      </div>
      <p className="playback-help">
        {form.atPointer
          ? "Use the start delay to move the pointer from Run to the place to click. "
          : "Keep the mouse still while it clicks: moving it can stop the run. "}
        Each click also takes time to check, so very short intervals run slower than set.
        Ctrl+Alt+Esc always stops clicking.
        {current && selected.playback.durationMs ? " The Stop after limit of this macro also ends it." : ""}
      </p>
      {error && <p className="field-error" role="alert" id={errorId}>{error}</p>}
      <div className="button-row">
        <button type="button" className="secondary-button" onClick={() => void submit(onCreate)}>Create clicker macro</button>
        {current && <button type="button" className="secondary-button" onClick={() => void submit(onUpdate)}>Update selected clicker</button>}
      </div>
    </fieldset>
  </details>;
}
