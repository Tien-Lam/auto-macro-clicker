import { playbackAvailability, recordingAvailability } from "../capability-policy";
import type { MacroProfile, TargetSpec, TargetWindow } from "../types";
import type { FlowProblem } from "./flow-model";
import { plural, quoted } from "./words";
import type { WorkspaceState } from "./workspace";

/** What keeps a macro from starting, and what else needs the user. */

export type Fix =
  | { label: string; go: "checkStopKeys" | "readyPage" | "chooseWindow" | "retrySave" }
  | { label: string; go: "showProblem"; problem: FlowProblem };
export interface Blocker { text: string; fix?: Fix }

export type WindowState = "open" | "gone" | "unknown";
type WindowsTarget = Extract<TargetWindow, { hwnd: number }>;
export const isWindowsTarget = (target: TargetWindow): target is WindowsTarget => "hwnd" in target;
export const isSameWindow = (a: Extract<TargetSpec, { kind: "window" }>, b: WindowsTarget) =>
  a.hwnd === b.hwnd && a.processId === b.processId && a.processStartedAt === b.processStartedAt;

export function windowState(target: TargetSpec, targets: TargetWindow[] | null): WindowState {
  if (target.kind === "global") return "open";
  if (!targets) return "unknown";
  return targets.some((item) => isWindowsTarget(item) && isSameWindow(target, item)) ? "open" : "gone";
}

const stopKeysProblem = ({ emergency }: WorkspaceState): Blocker | null => emergency.registered ? null : {
  text: "Another app is using Ctrl+Alt+Esc, so nothing could stop it.", fix: { label: "Check again", go: "checkStopKeys" },
};

/** What keeps every macro from starting. */
export function startBlocker(state: WorkspaceState): Blocker | null {
  const stopKeys = stopKeysProblem(state);
  if (stopKeys) return stopKeys;
  const { available, reason } = playbackAvailability(state.capabilities);
  return available ? null : { text: reason ?? "This computer does not let the app click and type now.", fix: { label: "See what is wrong", go: "readyPage" } };
}
export function recordBlocker(state: WorkspaceState): Blocker | null {
  const stopKeys = stopKeysProblem(state);
  if (stopKeys) return stopKeys;
  const { available, reason } = recordingAvailability(state.capabilities);
  return available ? null : { text: reason ?? "This computer does not let the app record now.", fix: { label: "See what is wrong", go: "readyPage" } };
}

/** What keeps one macro from starting, the most important first. */
export function macroBlockers(state: WorkspaceState, macro: MacroProfile, problems: readonly FlowProblem[]): Blocker[] {
  const blockers: Blocker[] = [];
  const everything = startBlocker(state);
  if (everything) blockers.push(everything);
  const unreadable = state.planErrors.get(macro.id);
  if (unreadable) blockers.push({ text: `Its checks can’t be read, so it can’t be changed either: ${unreadable}` });
  const chooseWindow: Fix = { label: "Choose the window", go: "chooseWindow" };
  if (state.targetRequired.has(macro.id)) blockers.push({ text: "Your change is back, but not saved yet. Choose its window again to go on.", fix: chooseWindow });
  if (!macro.steps.some((step) => step.enabled)) blockers.push({ text: macro.steps.length ? "All of its steps are off." : "It has no steps yet." });
  const wrong = problems.filter(({ blocking }) => blocking);
  if (wrong.length) blockers.push({ text: wrong[0].message, fix: wrong[0].orphanRuleId ? { label: "Remove the check", go: "showProblem", problem: wrong[0] } : wrong[0].at ? { label: "Show it", go: "showProblem", problem: wrong[0] } : undefined });
  if (windowState(macro.target, state.targets) === "gone" && macro.target.kind === "window") blockers.push({ text: `${quoted(macro.target.title)} isn’t open.`, fix: chooseWindow });
  if (macro.trigger.kind === "schedule" && macro.target.kind === "global") blockers.push({ text: "Choose a window. A macro that the clock starts always needs one.", fix: chooseWindow });
  const save = state.saves.get(macro.id);
  if (!blockers.length && (save?.state === "failed" || save?.state === "invalid")) blockers.push({ text: `It is not saved: ${save.reason}.`, fix: save.state === "failed" ? { label: "Try again", go: "retrySave" } : undefined });
  return blockers;
}

export interface TriggerTrouble { macro: MacroProfile; text: string }
/** Shortcuts and buttons that are set but do not work. */
export function triggerTroubles({ hotkeys, gamepad, macros }: WorkspaceState): TriggerTrouble[] {
  return macros.flatMap((macro): TriggerTrouble[] => {
    const { trigger } = macro;
    if (trigger.kind === "hotkey") {
      const status = hotkeys.find((item) => item.macroId === macro.id);
      return status && !status.registered ? [{ macro, text: `${trigger.combo} for ${quoted(macro.name)} doesn’t work, because Windows or another app has it.` }] : [];
    }
    if (trigger.kind !== "gamepadButton" || gamepad.availability === "initializing") return [];
    const status = gamepad.registrations.find((item) => item.macroId === macro.id);
    if (status && !status.registered) return [{ macro, text: `The gamepad button for ${quoted(macro.name)} doesn’t work: ${status.error ?? "it is not available"}.` }];
    return gamepad.availability === "unavailable" ? [{ macro, text: `Gamepads don’t work now, so the button can’t start ${quoted(macro.name)}.` }] : [];
  });
}

export function goneWindows({ macros, targets }: WorkspaceState): Map<string, MacroProfile[]> {
  const gone = new Map<string, MacroProfile[]>();
  for (const macro of macros) {
    if (macro.target.kind !== "window" || windowState(macro.target, targets) !== "gone") continue;
    gone.set(macro.target.title, [...(gone.get(macro.target.title) ?? []), macro]);
  }
  return gone;
}

/** The words on the button that leads to "Is everything ready?". */
export function readyWords(state: WorkspaceState): string {
  if (!state.hydrated) return "Starting";
  const mac = state.capabilities.platform === "macos";
  if (startBlocker(state)) return "Not ready";
  const needs = goneWindows(state).size + triggerTroubles(state).length + (state.triggerHealth.error ? 1 : 0) + (mac && recordBlocker(state) ? 1 : 0);
  return needs ? "Something needs you" : "Ready";
}
export function needsWords(count: number): string {
  return count ? `${plural(count, "thing")} ${count === 1 ? "needs" : "need"} you` : "Everything is ready";
}

