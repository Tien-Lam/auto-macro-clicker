import { useEffect, useState } from "react";
import { Keyboard } from "lucide-react";
import { SUPPORTED_GAMEPAD_BUTTONS } from "./macro-utils";
import { hotkeyBlocksTyping } from "./shortcut";
import {
  MAX_SCHEDULE_INTERVAL_MS,
  MIN_SCHEDULE_INTERVAL_MS,
} from "./trigger-options";
import type { TriggerMode, TriggerSchedule, TriggerSpec } from "./types";

const TRIGGER_KINDS: Array<{ label: string; initial: TriggerSpec }> = [
  { label: "manual", initial: { kind: "manual" } },
  { label: "hotkey", initial: { kind: "hotkey", combo: "Ctrl+Alt+P" } },
  { label: "Gamepad", initial: { kind: "gamepadButton", device: null, button: "South" } },
  { label: "schedule", initial: { kind: "schedule", schedule: { kind: "every", intervalMs: 60_000 } } },
];

export function TriggerSettings({
  trigger,
  readonly,
  onChange,
}: {
  trigger: TriggerSpec;
  readonly: boolean;
  onChange: (trigger: TriggerSpec) => void;
}) {
  return (
    <>
      <div className="section-title">
        <Keyboard size={16} />
        Trigger
      </div>
      <div className="segmented segmented-pairs">
        {TRIGGER_KINDS.map(({ label, initial }) => (
          <button
            key={initial.kind}
            className={trigger.kind === initial.kind ? "active" : ""}
            aria-pressed={trigger.kind === initial.kind}
            disabled={readonly}
            onClick={() => onChange(initial)}
          >
            {label}
          </button>
        ))}
      </div>

      {trigger.kind === "hotkey" && (
        <>
          <label className="field">
            <span>Hotkey</span>
            <input
              value={trigger.combo}
              disabled={readonly}
              onChange={(event) => onChange({ ...trigger, combo: event.target.value })}
              placeholder="Ctrl+Alt+P"
              aria-describedby={hotkeyBlocksTyping(trigger.combo) ? "hotkey-typing-warning" : undefined}
            />
          </label>
          {hotkeyBlocksTyping(trigger.combo) && (
            <p id="hotkey-typing-warning" className="playback-help" role="status">
              While this hotkey is bound, {trigger.combo.trim()} will run the macro and will not type in any app.
              Add Ctrl, Alt or Win to avoid that.
            </p>
          )}
          <ModeField
            mode={trigger.mode}
            readonly={readonly}
            holdHelp="Runs until you let go of the last key in the hotkey, or until its runs are done. Other apps also see Ctrl, Alt and Shift while you hold them, so a single key such as F6 works best."
            onChange={(mode) => onChange(withMode(trigger, mode))}
          />
        </>
      )}

      {trigger.kind === "gamepadButton" && (
        <>
          <GamepadButtonField
            button={trigger.button}
            readonly={readonly}
            onChange={(button) => onChange({ ...trigger, device: null, button })}
          />
          <ModeField
            mode={trigger.mode}
            readonly={readonly}
            holdHelp="Runs until you let go of the button, the gamepad disconnects, or its runs are done."
            onChange={(mode) => onChange(withMode(trigger, mode))}
          />
        </>
      )}

      {trigger.kind === "schedule" && (
        <ScheduleFields
          schedule={trigger.schedule}
          readonly={readonly}
          onChange={(schedule) => onChange({ kind: "schedule", schedule })}
        />
      )}
    </>
  );
}

/** Leaves the field out for a start-only trigger, as version 1.1.0 did. */
function withMode<T extends { mode?: TriggerMode }>(trigger: T, mode: TriggerMode | undefined): T {
  const { mode: _previous, ...rest } = trigger;
  return (mode ? { ...rest, mode } : rest) as T;
}

function ModeField({
  mode,
  readonly,
  holdHelp,
  onChange,
}: {
  mode: TriggerMode | undefined;
  readonly: boolean;
  holdHelp: string;
  onChange: (mode: TriggerMode | undefined) => void;
}) {
  return (
    <>
      <label className="field">
        <span>When pressed</span>
        <select
          value={mode ?? "start"}
          disabled={readonly}
          aria-describedby={mode ? "trigger-mode-help" : undefined}
          onChange={(event) =>
            onChange(event.target.value === "start" ? undefined : event.target.value as TriggerMode)
          }
        >
          <option value="start">Start</option>
          <option value="toggle">Start, then stop on the next press</option>
          <option value="hold">Run while held</option>
        </select>
      </label>
      {mode && (
        <p id="trigger-mode-help" className="playback-help">
          {mode === "hold"
            ? holdHelp
            : "Press again to stop this macro, however it was started. A press while it is still stopping does nothing."}
        </p>
      )}
    </>
  );
}

function GamepadButtonField({
  button,
  readonly,
  onChange,
}: {
  button: string;
  readonly: boolean;
  onChange: (button: string) => void;
}) {
  const known = SUPPORTED_GAMEPAD_BUTTONS.some(
    (supported) => supported.toLowerCase() === button.toLowerCase(),
  );
  return (
    <label className="field">
      <span>Button</span>
      <select value={button} disabled={readonly} onChange={(event) => onChange(event.target.value)}>
        {!known && button && (
          <option value={button} disabled>
            Unsupported: {button}
          </option>
        )}
        {SUPPORTED_GAMEPAD_BUTTONS.map((supported) => (
          <option key={supported} value={supported}>
            {supported}
          </option>
        ))}
      </select>
    </label>
  );
}

function ScheduleFields({
  schedule,
  readonly,
  onChange,
}: {
  schedule: TriggerSchedule;
  readonly: boolean;
  onChange: (schedule: TriggerSchedule) => void;
}) {
  return (
    <>
      <label className="field">
        <span>Starts</span>
        <select
          value={schedule.kind}
          disabled={readonly}
          onChange={(event) =>
            onChange(event.target.value === "daily"
              ? { kind: "daily", time: "09:00" }
              : { kind: "every", intervalMs: 60_000 })
          }
        >
          <option value="every">At a regular interval</option>
          <option value="daily">Every day at a set time</option>
        </select>
      </label>
      {schedule.kind === "every" ? (
        <IntervalField
          intervalMs={schedule.intervalMs}
          readonly={readonly}
          onChange={(intervalMs) => onChange({ kind: "every", intervalMs })}
        />
      ) : (
        <label className="field">
          <span>Time</span>
          <input
            type="time"
            required
            value={schedule.time}
            disabled={readonly}
            onChange={(event) => onChange({ kind: "daily", time: event.target.value })}
          />
        </label>
      )}
      <p className="playback-help">
        Runs only while this app is open. A start is skipped, not delayed, if another macro is
        running or you are recording. After an emergency stop, nothing scheduled runs until you allow it.
      </p>
    </>
  );
}

function IntervalField({
  intervalMs,
  readonly,
  onChange,
}: {
  intervalMs: number;
  readonly: boolean;
  onChange: (intervalMs: number) => void;
}) {
  // Keeps an empty or partly typed number in the field.
  const [text, setText] = useState(String(intervalMs / 1_000));
  useEffect(() => {
    setText((current) => toMs(current) === intervalMs ? current : String(intervalMs / 1_000));
  }, [intervalMs]);
  return (
    <label className="field">
      <span>Every (seconds)</span>
      <input
        type="number"
        required
        min={MIN_SCHEDULE_INTERVAL_MS / 1_000}
        max={MAX_SCHEDULE_INTERVAL_MS / 1_000}
        step="any"
        value={text}
        disabled={readonly}
        onChange={(event) => {
          setText(event.target.value);
          onChange(toMs(event.target.value));
        }}
      />
    </label>
  );
}

/** An empty field becomes 0, which Bind and Save refuse. */
function toMs(seconds: string): number {
  return Math.round(Number(seconds) * 1_000);
}
