import { createEmptyMacosMacro } from "./macro-utils";
import { MIN_UNTIL_STOPPED_DELAY_MS } from "./run-settings";
import { schemaV2JsonSafeU64, schemaV2U32 } from "./types";
import type { InspectedSchemaV2MacroProfile, MouseButton, SchemaV2InputStep, SchemaV2PlaybackConfig, SchemaV2PointerPosition } from "./types";

/** The simple clicker of a Mac macro. Like `simple-clicker.ts`, it is an ordinary macro with a certain shape. */
export interface MacClicker {
  intervalMs: number;
  button: MouseButton;
  doubleClick: boolean;
  /** Click wherever the pointer is. The place is kept, but not used. */
  atPointer: boolean;
  /** A Mac stores each place with the arrangement of the screens. */
  place: SchemaV2PointerPosition;
  /** Null clicks until stopped, or until the time is over. */
  clicks: number | null;
  durationMs: number | null;
}

type MacMacro = InspectedSchemaV2MacroProfile;

/** Changes playback settings and leaves out the optional ones that are off. */
export function withMacPlayback(playback: SchemaV2PlaybackConfig, change: Partial<SchemaV2PlaybackConfig>): SchemaV2PlaybackConfig {
  const { runUntilStopped, useCurrentPosition, ...rest } = { ...playback, ...change };
  return {
    ...rest,
    ...(runUntilStopped ? { runUntilStopped, repeatDelayMs: schemaV2JsonSafeU64(Math.max(rest.repeatDelayMs, MIN_UNTIL_STOPPED_DELAY_MS)) } : {}),
    ...(useCurrentPosition ? { useCurrentPosition } : {}),
  };
}

/** The clicker settings of a Mac macro with exactly that shape, or null. */
export function readMacClicker({ platform, playback, steps }: Pick<MacMacro, "platform" | "playback" | "steps">): MacClicker | null {
  if (platform !== "macos" || (steps.length !== 2 && steps.length !== 4) || playback.timingMode !== "recorded") return null;
  const first = steps[0];
  if (first.type !== "buttonDown") return null;
  const place = JSON.stringify(first.position);
  const matches = steps.every((step, index) =>
    step.type === (index % 2 === 0 ? "buttonDown" : "buttonUp") && step.enabled && step.delayMs === 0 &&
    step.button === first.button && JSON.stringify(step.position) === place);
  if (!matches) return null;
  return {
    intervalMs: playback.repeatDelayMs,
    button: first.button,
    doubleClick: steps.length === 4,
    atPointer: Boolean(playback.useCurrentPosition),
    place: first.position,
    clicks: playback.runUntilStopped ? null : playback.repeatCount,
    durationMs: playback.durationMs,
  };
}

/** Turns a Mac macro into a clicker. Its name, window and start delay stay. */
export function applyMacClicker(macro: MacMacro, clicker: MacClicker): MacMacro {
  // Steps that stay keep their ID, so saved checks stay attached.
  const reusable = readMacClicker(macro) ? macro.steps : [];
  const steps = Array.from({ length: clicker.doubleClick ? 4 : 2 }, (_, index): SchemaV2InputStep => ({
    type: index % 2 === 0 ? "buttonDown" : "buttonUp",
    id: reusable[index]?.id ?? crypto.randomUUID(),
    enabled: true,
    delayMs: schemaV2JsonSafeU64(0),
    button: clicker.button,
    position: clicker.place,
  }));
  return {
    ...macro,
    steps,
    playback: withMacPlayback(macro.playback, {
      repeatCount: schemaV2U32(clicker.clicks ?? 1),
      runUntilStopped: clicker.clicks === null,
      useCurrentPosition: clicker.atPointer,
      durationMs: clicker.durationMs === null ? null : schemaV2JsonSafeU64(clicker.durationMs),
      repeatDelayMs: schemaV2JsonSafeU64(clicker.intervalMs),
      timingMode: "recorded",
    }),
  };
}

export function newMacClicker(name: string, place: SchemaV2PointerPosition): MacMacro {
  return applyMacClicker(createEmptyMacosMacro(name), {
    intervalMs: 100, button: "left", doubleClick: false, atPointer: true, place, clicks: null, durationMs: null,
  });
}

/** Why the run settings and the steps cannot run together, or null. The Mac player refuses the same. */
export function macRunConflict({ playback, steps }: Pick<MacMacro, "playback" | "steps">): string | null {
  const enabled = steps.filter((step) => step.enabled);
  if (playback.runUntilStopped && !enabled.length) return "A macro that runs until stopped needs at least one step that is on.";
  if (playback.useCurrentPosition && enabled.some((step) => step.type === "pointerMove")) {
    return "This macro clicks where your pointer is, so it can’t also move the pointer. Turn that setting off, or take out the steps that move the pointer.";
  }
  return null;
}
