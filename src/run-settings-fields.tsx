import { MAX_RANDOM_RADIUS_PX, MIN_UNTIL_STOPPED_DELAY_MS, runConflict, runSettingsError } from "./run-settings";
import type { MacroProfile, PlaybackConfig } from "./types";

function clamp(text: string, max: number): number {
  const value = Math.round(Number(text));
  return Number.isFinite(value) ? Math.min(Math.max(0, value), max) : 0;
}

/** The optional run settings of any macro. All of them are off by default. */
export function RunSettingsFields({ macro, disabled, onPatch }: {
  macro: MacroProfile;
  disabled: boolean;
  onPatch: (patch: Partial<PlaybackConfig>) => void;
}) {
  const { playback } = macro;
  const problem = runSettingsError(playback) ?? runConflict(macro);
  return <fieldset className="visual-fields run-settings" disabled={disabled}>
    <legend>Run options</legend>
    <label className="toggle">
      <input type="checkbox" checked={Boolean(playback.runUntilStopped)} onChange={(event) => onPatch(event.target.checked
        ? { runUntilStopped: true, repeatDelayMs: Math.max(playback.repeatDelayMs, MIN_UNTIL_STOPPED_DELAY_MS) }
        : { runUntilStopped: false })} />
      Run until stopped
    </label>
    <label className="toggle">
      <input type="checkbox" checked={Boolean(playback.useCurrentPosition)} onChange={(event) => onPatch({ useCurrentPosition: event.target.checked })} />
      Click at the current pointer position
    </label>
    <div className="two-column">
      <label className="field">
        <span>Random wait up to (ms)</span>
        <input type="number" min="0" value={playback.randomDelayMs ?? 0} onChange={(event) => onPatch({ randomDelayMs: clamp(event.target.value, Number.MAX_SAFE_INTEGER) })} />
      </label>
      <label className="field">
        <span>Random distance (px)</span>
        <input type="number" min="0" max={MAX_RANDOM_RADIUS_PX} value={playback.randomRadiusPx ?? 0} onChange={(event) => onPatch({ randomRadiusPx: clamp(event.target.value, MAX_RANDOM_RADIUS_PX) })} />
      </label>
    </div>
    {problem && <p className="field-error" role="alert">{problem}</p>}
    <p className="playback-help">
      Random settings add variation. The wait is added before each new key or button press, and
      each click lands within the distance of its position. A press and its release, and both
      halves of a double click, stay together. With a selected target window, keep the whole
      distance inside that window: a click outside it stops the macro.
    </p>
  </fieldset>;
}
