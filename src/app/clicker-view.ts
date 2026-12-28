import { applySimpleClicker, readSimpleClicker, type SimpleClicker } from "../simple-clicker";
import type { MacroProfile } from "../types";
import type { VisualPlan } from "../visual-conditions";
import { createEmptyMacro } from "../macro-utils";
import type { SimpleClickerSettings } from "./words";

/** Which macros read as "click for me" instead of as a list of steps. */

const STORAGE_KEY = "amc-show-as-steps";

export function shownAsSteps(): string[] {
  try {
    const ids: unknown = JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? "[]");
    return Array.isArray(ids) ? ids.filter((id): id is string => typeof id === "string") : [];
  } catch { return []; }
}
export function setShownAsSteps(id: string, on: boolean): void {
  const others = shownAsSteps().filter((item) => item !== id);
  try { window.localStorage.setItem(STORAGE_KEY, JSON.stringify(on ? [...others, id] : others)); } catch { /* Only the view is lost. */ }
}

export function clickerSettings(macro: MacroProfile, plan?: VisualPlan): SimpleClickerSettings | null {
  const settings = plan?.rules.length ? null : readSimpleClicker(macro);
  return settings && !shownAsSteps().includes(macro.id) ? settings : null;
}

export function newClicker(name: string): MacroProfile {
  const { steps, playback } = applySimpleClicker(createEmptyMacro(name), {
    // The run waits until another app is in front, so no countdown is needed.
    startDelayMs: 0, intervalMs: 100, button: "left", doubleClick: false, point: null, clicks: null, randomDelayMs: 0, randomRadiusPx: 0,
  });
  return { ...createEmptyMacro(name), steps, playback };
}

export function changeClicker(macro: MacroProfile, change: Partial<SimpleClicker>): Pick<MacroProfile, "steps" | "playback"> {
  const { steps, playback } = applySimpleClicker(macro, { ...readSimpleClicker(macro)!, ...change });
  return { steps, playback };
}
