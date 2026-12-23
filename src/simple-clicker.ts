import { createInputStep } from "./macro-utils";
import { MIN_UNTIL_STOPPED_DELAY_MS, withPlayback } from "./run-settings";
import type { InputStep, MacroProfile, MouseButton } from "./types";

export const MIN_CLICK_INTERVAL_MS = MIN_UNTIL_STOPPED_DELAY_MS;

export interface SimpleClicker {
  intervalMs: number;
  button: MouseButton;
  doubleClick: boolean;
  /** Null clicks wherever the pointer is. */
  point: { x: number; y: number } | null;
  /** Null clicks until stopped. */
  clicks: number | null;
  startDelayMs: number;
  randomDelayMs: number;
  randomRadiusPx: number;
}

export const DEFAULT_SIMPLE_CLICKER: SimpleClicker = {
  intervalMs: 100,
  button: "left",
  doubleClick: false,
  point: null,
  clicks: null,
  // Time to move the pointer from Run to the place to click.
  startDelayMs: 3_000,
  randomDelayMs: 0,
  randomRadiusPx: 0,
};

/** Turns an ordinary macro into a clicker. Its name, target and trigger stay. */
export function applySimpleClicker(macro: MacroProfile, clicker: SimpleClicker): MacroProfile {
  const { x, y } = clicker.point ?? { x: 0, y: 0 };
  const types = clicker.doubleClick
    ? (["mouseDown", "mouseUp", "mouseDown", "mouseUp"] as const)
    : (["mouseDown", "mouseUp"] as const);
  // Keep step IDs where the step stays, so saved visual conditions stay attached.
  const reusable = readSimpleClicker(macro) ? macro.steps : [];
  const steps = types.map((type, index) => ({
    ...createInputStep(type),
    ...(reusable[index] ? { id: reusable[index].id } : {}),
    button: clicker.button,
    x,
    y,
  }) as InputStep);
  return {
    ...macro,
    steps,
    playback: withPlayback(macro.playback, {
      repeatCount: clicker.clicks ?? 1,
      runUntilStopped: clicker.clicks === null,
      useCurrentPosition: clicker.point === null,
      initialDelayMs: clicker.startDelayMs,
      repeatDelayMs: clicker.intervalMs,
      timingMode: "recorded",
      randomDelayMs: clicker.randomDelayMs,
      randomRadiusPx: clicker.randomRadiusPx,
    }),
  };
}

/** The clicker settings of a macro with exactly that shape, or null. */
export function readSimpleClicker({ playback, steps }: Pick<MacroProfile, "playback" | "steps">): SimpleClicker | null {
  if ((steps.length !== 2 && steps.length !== 4) || playback.timingMode !== "recorded") return null;
  const first = steps[0];
  if (first.type !== "mouseDown") return null;
  const matches = steps.every((step, index) =>
    step.type === (index % 2 === 0 ? "mouseDown" : "mouseUp") && step.enabled && step.delayMs === 0 &&
    step.button === first.button && step.x === first.x && step.y === first.y);
  if (!matches) return null;
  return {
    intervalMs: playback.repeatDelayMs,
    button: first.button,
    doubleClick: steps.length === 4,
    point: playback.useCurrentPosition ? null : { x: first.x, y: first.y },
    clicks: playback.runUntilStopped ? null : playback.repeatCount ?? 1,
    startDelayMs: playback.initialDelayMs,
    randomDelayMs: playback.randomDelayMs ?? 0,
    randomRadiusPx: playback.randomRadiusPx ?? 0,
  };
}
