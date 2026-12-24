import { waitsInsideStepMs } from "./combined-steps";
import { enabledLoops, loopProblem, plannedDelayMs } from "./flow-steps";
import type { InputStep, MacroProfile, PlaybackConfig } from "./types";

/** These match `run_settings.rs`, which has the final say. */
export const MIN_UNTIL_STOPPED_DELAY_MS = 10;
export const MAX_RANDOM_RADIUS_PX = 1_000;
const DOUBLE_CLICK_TIME_MS = 500;
const DOUBLE_CLICK_DISTANCE_PX = 4;

export const RUN_SETTING_FIELDS = ["runUntilStopped", "useCurrentPosition", "randomDelayMs", "randomRadiusPx"] as const;
export type RunSettings = Pick<PlaybackConfig, (typeof RUN_SETTING_FIELDS)[number]>;

/**
 * Changes playback settings and leaves out every optional one that is off, so
 * a macro that does not use them keeps the form that version 1.1.0 wrote.
 */
export function withPlayback(playback: PlaybackConfig, patch: Partial<PlaybackConfig>): PlaybackConfig {
  const next = { ...playback, ...patch };
  for (const field of RUN_SETTING_FIELDS) if (!next[field]) delete next[field];
  return next;
}

/** Reads the optional settings of an imported or recovered macro, or refuses them. */
export function parseRunSettings(playback: Record<string, unknown>): RunSettings {
  const settings: RunSettings = {};
  for (const field of ["runUntilStopped", "useCurrentPosition"] as const) {
    const value = playback[field];
    if (value === undefined) continue;
    if (typeof value !== "boolean") throw new Error(`${field} must be true or false.`);
    if (value) settings[field] = true;
  }
  for (const [field, max] of [["randomDelayMs", Number.MAX_SAFE_INTEGER], ["randomRadiusPx", MAX_RANDOM_RADIUS_PX]] as const) {
    const value = playback[field];
    if (value === undefined || value === null) continue;
    if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0 || value > max) {
      throw new Error(`${field} must be a whole number from 0 to ${max}.`);
    }
    if (value) settings[field] = value;
  }
  return settings;
}

/** Why the settings cannot be saved, or null. */
export function runSettingsError(playback: PlaybackConfig): string | null {
  try {
    parseRunSettings({ ...playback });
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
  if (playback.runUntilStopped && playback.repeatDelayMs < MIN_UNTIL_STOPPED_DELAY_MS) {
    return `A macro that runs until stopped needs at least ${MIN_UNTIL_STOPPED_DELAY_MS} ms between runs.`;
  }
  return null;
}

/** Why the settings and the steps cannot run together, or null. */
export function runConflict(macro: Pick<MacroProfile, "playback" | "steps">): string | null {
  const enabled = macro.steps.filter((step) => step.enabled);
  if (macro.playback.runUntilStopped && enabled.length === 0) {
    return "A macro that runs until stopped needs at least one enabled step.";
  }
  if (macro.playback.useCurrentPosition && enabled.some((step) => step.type === "mouseMove")) {
    return "Clicking at the current pointer position cannot be combined with Move pointer steps. Disable those steps or turn the setting off.";
  }
  return null;
}

/**
 * How many random waits one run can have. Only a new key or button press gets
 * one: not a press while something is held, and not the rest of a double-click.
 * Loops count with all their passes.
 */
export function randomDelaysPerRun({ playback, steps }: Pick<MacroProfile, "playback" | "steps">): number {
  if (!playback.randomDelayMs || loopProblem(steps)) return 0;
  const enabled = steps.filter((step) => step.enabled);
  const loops = enabledLoops(steps).filter((loop) => loop.count > 1);
  const starts = new Map(loops.map((loop) => [loop.start, loop]));
  const ends = new Map(loops.map((loop) => [loop.end, loop]));
  // Nested loops can multiply past what a number holds.
  let times = 1n;
  let total = 0n;
  const held = new Set<string>();
  let count = 0;
  let now = 0;
  let lastPress: { button: string; x: number; y: number; at: number; count: number; completesDoubleClick: boolean } | null = null;
  for (const [index, step] of enabled.entries()) {
    const counted = count;
    const loop = starts.get(index);
    if (loop) {
      times *= BigInt(loop.count);
      // Every pass places its clicks anew. Input that a pass releases is held in the first pass only.
      lastPress = null;
      for (const inside of enabled.slice(loop.start, loop.end)) for (const input of releasedInputs(inside)) held.delete(input);
    }
    times /= BigInt(ends.get(index)?.count ?? 1);
    // A step that is a whole double-click never pairs with an earlier click.
    if (step.type === "click" && step.clicks === 2) lastPress = null;
    now += step.type === "wait" ? step.durationMs : plannedDelayMs(step, playback);
    if (step.type === "keyDown" || step.type === "keyUp") {
      const key = `${step.vk}:${step.scanCode}:${step.extended}`;
      if (step.type === "keyUp") held.delete(key);
      else {
        if (held.size === 0) count += 1;
        held.add(key);
      }
    } else if (step.type === "keyPress" || step.type === "typeText") {
      if (held.size === 0) count += 1;
      // A key press also releases the same key if it was held.
      if (step.type === "keyPress") held.delete(`${step.vk}:${step.scanCode}:${step.extended}`);
      now += Number(waitsInsideStepMs(step));
    } else if (step.type === "mouseUp") held.delete(step.button);
    else if (step.type === "mouseDown" || step.type === "click") {
      // Random waits since the last press can push this one out of the double-click time.
      const longestGapMs: number = lastPress === null ? 0 : now - lastPress.at + (count - lastPress.count) * playback.randomDelayMs;
      const repeatsClick: boolean = lastPress !== null && lastPress.button === step.button && !lastPress.completesDoubleClick && longestGapMs <= DOUBLE_CLICK_TIME_MS &&
        Math.abs(step.x - lastPress.x) <= DOUBLE_CLICK_DISTANCE_PX && Math.abs(step.y - lastPress.y) <= DOUBLE_CLICK_DISTANCE_PX;
      if (held.size === 0 && !repeatsClick) count += 1;
      if (step.type === "mouseDown") held.add(step.button);
      else held.delete(step.button);
      lastPress = { button: step.button, x: step.x, y: step.y, at: now, count, completesDoubleClick: repeatsClick || (step.type === "click" && step.clicks === 2) };
    }
    total += BigInt(count - counted) * times;
  }
  return total > BigInt(Number.MAX_SAFE_INTEGER) ? Number.MAX_SAFE_INTEGER : Number(total);
}

function releasedInputs(step: InputStep): string[] {
  if (step.type === "keyUp" || step.type === "keyPress") return [`${step.vk}:${step.scanCode}:${step.extended}`];
  return step.type === "mouseUp" || step.type === "click" ? [step.button] : [];
}
