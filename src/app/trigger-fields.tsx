import { useState } from "react";
import type { KeyboardEvent } from "react";
import { SUPPORTED_GAMEPAD_BUTTONS } from "../macro-utils";
import { hotkeyBlocksTyping, isEmergencyStopShortcut, parseShortcut } from "../shortcut";
import { MAX_SCHEDULE_INTERVAL_MS, MIN_SCHEDULE_INTERVAL_MS, parseTriggerSchedule } from "../trigger-options";
import type { TargetSpec, TriggerMode, TriggerSpec } from "../types";
import { useApp } from "./app-context";
import { usePage } from "./page-context";
import { triggerTroubles } from "./readiness";
import { WindowChoice } from "./target-fields";
import { CheckedField, Chips, NumberField } from "./ui";
import type { Workspace } from "./workspace";
import { gamepadButtonName, quoted, stillStartsWords, triggerWords } from "./words";

type StartedByKey = Extract<TriggerSpec, { mode?: TriggerMode }>;

const NAMED_KEYS: Record<string, string> = {
  Escape: "Esc", " ": "Space", Enter: "Enter", Tab: "Tab", Backspace: "Backspace", Delete: "Delete", Insert: "Insert", Home: "Home", End: "End",
  PageUp: "PageUp", PageDown: "PageDown", ArrowLeft: "Left", ArrowRight: "Right", ArrowUp: "Up", ArrowDown: "Down",
};

/** The shortcut that is being pressed, or null while only Ctrl, Alt, Shift or Win is down or the key cannot be used. */
export function pressedShortcut(event: Pick<globalThis.KeyboardEvent, "key" | "keyCode" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey">): string | null {
  // The key code names the key. `key` would give the sign that Ctrl+Alt types on some keyboards.
  const letter = (event.keyCode >= 65 && event.keyCode <= 90) || (event.keyCode >= 48 && event.keyCode <= 57) ? String.fromCharCode(event.keyCode) : null;
  const key = letter ?? NAMED_KEYS[event.key] ?? (/^F\d{1,2}$/.test(event.key) ? event.key : null);
  if (!key) return null;
  return [event.ctrlKey && "Ctrl", event.altKey && "Alt", event.shiftKey && "Shift", event.metaKey && "Win", key].filter(Boolean).join("+");
}

/** The first plain key that no other macro uses. */
export function freeShortcut(store: Workspace, macroId: string): string | null {
  return ["F6", "F7", "F8", "F9", "F10"].find((combo) => !store.triggerOwner(macroId, { kind: "hotkey", combo })) ?? null;
}

const withMode = (trigger: StartedByKey, mode: TriggerMode | "start"): StartedByKey => {
  const { mode: _, ...rest } = trigger;
  return mode === "start" ? rest : { ...rest, mode };
};

function draftProblem(trigger: TriggerSpec): string | null {
  if (trigger.kind === "hotkey") {
    try {
      if (isEmergencyStopShortcut(parseShortcut(trigger.combo, "windows"))) return "Those are the stop keys. Pick others.";
    } catch { return trigger.combo ? "This shortcut can’t be used. Pick another one." : "Press the keys you want."; }
  }
  if (trigger.kind === "schedule") {
    try { parseTriggerSchedule(trigger.schedule); } catch { return "Enter a time first."; }
  }
  return null;
}

/** What starts the macro. A choice counts only once it is turned on, so the old start never stops by surprise. */
export function TriggerFields() {
  const { state, store } = useApp();
  const { macro } = usePage();
  const [draft, setDraft] = useState<{ trigger: TriggerSpec; target: TargetSpec } | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [turningOn, setTurningOn] = useState(false);
  const { trigger, target } = draft ?? macro;
  const change = (next: TriggerSpec, window = target) => { setProblem(null); setDraft({ trigger: next, target: window }); };

  const isOn = JSON.stringify(trigger) === JSON.stringify(macro.trigger) && target === macro.target;
  const live = stillStartsWords(macro.trigger);
  const owner = isOn ? null : store.triggerOwner(macro.id, trigger);
  const scheduled = trigger.kind === "schedule";
  const needsWindow = scheduled && target.kind === "global";
  const wrong = isOn ? null : draftProblem(trigger);
  const free = freeShortcut(store, macro.id) ?? "Ctrl+Alt+1";
  const trouble = triggerTroubles(state).find((item) => item.macro.id === macro.id)?.text;
  const paused = scheduled && isOn && Boolean(state.schedule?.paused);

  const note = problem ? `${problem} ${live}`
    : owner ? `${quoted(owner.name)} already uses ${trigger.kind === "hotkey" ? trigger.combo : "that button"}. Pick another one. ${live}`
      : wrong ? `${wrong} ${live}`
        : needsWindow ? `Choose a window too. Nobody may be watching when the clock starts it. ${live}`
          : !isOn ? `Not on yet. ${live}`
            : trouble ?? (trigger.kind === "manual" ? "It starts only when you press Start."
              : paused ? "Paused, because you pressed the stop keys." : scheduled ? "On." : "On, from any app.");

  async function turnOn() {
    setTurningOn(true);
    const reason = await store.turnOnTrigger(macro.id, trigger, target === macro.target ? undefined : target);
    setTurningOn(false);
    setProblem(reason);
    if (reason) return;
    setDraft(null);
    store.say(trigger.kind === "manual" ? "Turned off. Only the Start button starts it now." : `On. It starts when ${triggerWords(trigger, "you")}.`);
  }
  function press(event: KeyboardEvent) {
    if (event.key === "Tab") return;
    event.preventDefault();
    event.stopPropagation();
    const combo = pressedShortcut(event.nativeEvent);
    if (combo && trigger.kind === "hotkey") change({ ...trigger, combo });
  }

  return <>
    <Chips label="Start with" value={trigger.kind} onChange={(kind) => change(
      kind === macro.trigger.kind ? macro.trigger : kind === "manual" ? { kind } : kind === "hotkey" ? { kind, combo: free, mode: "toggle" }
        : kind === "gamepadButton" ? { kind, device: null, button: "South", mode: "toggle" } : { kind, schedule: { kind: "daily", time: "09:00" } }, macro.target)}
      choices={[{ value: "manual", label: "The Start button here" }, { value: "hotkey", label: "A keyboard shortcut" }, { value: "gamepadButton", label: "A gamepad button" }, { value: "schedule", label: "The clock" }]} />
    {trigger.kind === "hotkey" && <>
      <Chips label="Shortcut" value={trigger.combo} onChange={(combo) => change({ ...trigger, combo })}
        choices={[...new Set([...(macro.trigger.kind === "hotkey" ? [macro.trigger.combo] : []), trigger.combo, free])].filter(Boolean).map((combo) => ({ value: combo, label: combo }))} />
      <label className="fld"><span>Or press the keys here</span><input type="text" readOnly value={trigger.combo} onKeyDown={press} /></label>
    </>}
    {trigger.kind === "gamepadButton" && <>
      <Chips label="Button" value={trigger.button} onChange={(button) => change({ ...trigger, device: null, button })}
        choices={SUPPORTED_GAMEPAD_BUTTONS.map((button) => ({ value: button as string, label: gamepadButtonName(button) }))} />
      <p className="mut">{state.gamepad.devices.length ? `Connected: ${state.gamepad.devices.map(({ name }) => name).join(", ")}.` : "No gamepad is connected now."}</p>
    </>}
    {(trigger.kind === "hotkey" || trigger.kind === "gamepadButton") && <Chips label="How it works" value={trigger.mode ?? "start"} onChange={(mode) => change(withMode(trigger, mode))}
      choices={[{ value: "toggle", label: "Press to start, again to stop" }, { value: "start", label: "Press to start" }, { value: "hold", label: "Run only while held" }]} />}
    {trigger.kind === "schedule" && <>
      <Chips label="How often" value={trigger.schedule.kind} onChange={(kind) => change({ kind: "schedule", schedule: kind === "daily" ? { kind, time: "09:00" } : { kind, intervalMs: 600_000 } })}
        choices={[{ value: "daily", label: "Every day" }, { value: "every", label: "Again and again" }]} />
      {trigger.schedule.kind === "daily"
        ? <CheckedField label="At" value={trigger.schedule.time} read={(time) => /^([01]\d|2[0-3]):[0-5]\d$/.test(time.trim()) ? null : "Enter a 24-hour time, such as 09:30 or 18:05."} onChange={(time) => change({ kind: "schedule", schedule: { kind: "daily", time: time.trim() } })} />
        : <NumberField label="Every … minutes" unit={60_000} min={MIN_SCHEDULE_INTERVAL_MS} max={MAX_SCHEDULE_INTERVAL_MS} value={trigger.schedule.intervalMs} onChange={(intervalMs) => change({ kind: "schedule", schedule: { kind: "every", intervalMs } })} />}
      {macro.target.kind === "global" && <WindowChoice label="In which window" target={target} onChange={(window) => change(trigger, window)} />}
    </>}
    <p className="mut" role="status">{note}
      {scheduled && " It only starts while this app is open, and is skipped if another macro is running."}
      {trigger.kind === "hotkey" && hotkeyBlocksTyping(trigger.combo) && " This key will no longer type anything while it is on."}</p>
    <div className="chips">
      {!isOn && !owner && !needsWindow && !wrong && <button type="button" className="pri" disabled={turningOn} onClick={() => void turnOn()}>
        {trigger.kind === "manual" ? "Use only the Start button" : trigger.kind === "hotkey" ? `Turn on ${trigger.combo}` : trigger.kind === "gamepadButton" ? `Turn on the ${gamepadButtonName(trigger.button)} button` : "Turn on this schedule"}
      </button>}
      {!isOn && <button type="button" onClick={() => { setDraft(null); setProblem(null); }}>Leave it as it was</button>}
      {paused && <button type="button" className="pri" onClick={() => void store.allowSchedules()}>Allow schedules again</button>}
    </div>
  </>;
}
