import { isModifierKey, pressedInput, waitsInsideStepMs } from "./combined-steps";
import { enabledLoops, isFlowStep, loopPlaces, loopProblem, LOOP_PASS_PAUSE_MS, plannedDelayMs } from "./flow-steps";
import { parseTriggerSchedule } from "./trigger-options";
import { SUPPORTED_GAMEPAD_BUTTONS, validateInputStep } from "./macro-utils";
import { randomDelaysPerRun, runConflict, runSettingsError } from "./run-settings";
import { validateShortcutRegistration } from "./shortcut";
import { macRunConflict } from "./mac-clicker";
import type { InputStep, InspectedSchemaV2MacroProfile, MacroProfile, SchemaV2InputStep } from "./types";

export type DiagnosticMacro = MacroProfile | InspectedSchemaV2MacroProfile;
export interface MacroDiagnostic {
  code: "unmatched-release" | "repeated-hold" | "held-modifier" | "held-at-end" | "invalid-step" | "invalid-configuration" | "empty-macro" | "loop";
  severity: "warning" | "info";
  message: string;
  /** Zero-based position in the complete timeline, including disabled steps. */
  stepIndex?: number;
  stepId?: string;
}
export interface MacroDurationEstimate {
  perRunMs: number | null;
  plannedActiveMs: number | null;
  estimatedTotalMs: number | null;
  /** Differs from `estimatedTotalMs` only when random waits are on. */
  longestTotalMs: number | null;
  /** True when only a stop ends the run, so there are no totals. */
  endless: boolean;
  stopAfterMs: number | null;
  /** Null when the macro runs until stopped. */
  repeatCount: number | null;
  notes: string[];
}
export interface MacroDiagnostics {
  findings: MacroDiagnostic[];
  duration: MacroDurationEstimate;
}

type AnyStep = InputStep | SchemaV2InputStep;
const MAX_SAFE_MS = BigInt(Number.MAX_SAFE_INTEGER);
const validMs = (value: number): boolean => Number.isSafeInteger(value) && value >= 0;
const safeNumber = (value: bigint): number | null => value <= MAX_SAFE_MS ? Number(value) : null;

export function heldInputAction(step: AnyStep): { identity: string; label: string; down: boolean } | null {
  if (step.type === "keyDown" || step.type === "keyUp") {
    if ("key" in step) {
      const key = step.key;
      return {
        identity: key.platform === "macos"
          ? `macos-key:${key.keyCode}`
          : `windows-key:${key.vk}:${key.scanCode}:${key.extended}`,
        label: key.label,
        down: step.type === "keyDown",
      };
    }
    return {
      identity: `windows-key:${step.vk}:${step.scanCode}:${step.extended}`,
      label: step.label,
      down: step.type === "keyDown",
    };
  }
  if (step.type === "mouseDown" || step.type === "mouseUp" || step.type === "buttonDown" || step.type === "buttonUp") {
    return { identity: `button:${step.button}`, label: `${step.button} mouse button`, down: step.type === "mouseDown" || step.type === "buttonDown" };
  }
  return null;
}

/** Read-only advice about the configured timeline, never a native readiness gate. */
export function analyzeMacroDiagnostics(macro: DiagnosticMacro): MacroDiagnostics {
  const findings: MacroDiagnostic[] = [];
  const schemaV2 = "platform" in macro;
  if (!schemaV2 && macro.schemaVersion !== 1) {
    findings.push({ code: "invalid-configuration", severity: "warning", message: "This profile uses an unsupported schema version. Diagnostics do not make it runnable or convert stored data." });
  }
  const config = macro.playback;
  const configuredRepeats = config.repeatCount ?? 1;
  const validRepeats = Number.isInteger(configuredRepeats) && configuredRepeats >= (schemaV2 ? 1 : 0) && configuredRepeats <= 4_294_967_295;
  // Schema v1 native normalization explicitly maps absent/zero repeat counts to one.
  const repeatCount = validRepeats ? Math.max(1, configuredRepeats) : 1;
  const limit = config.durationMs ?? null;
  const validLimit = limit === null || (validMs(limit) && (!schemaV2 || limit > 0));
  const stopAfterMs = validLimit && limit !== null && limit > 0 ? limit : null;
  const validTiming = config.timingMode === "recorded" || config.timingMode === "fixed";
  let timingValid = validRepeats && validLimit && validTiming
    && validMs(config.initialDelayMs) && validMs(config.repeatDelayMs) && validMs(config.fixedStepDelayMs);
  if (!timingValid) {
    findings.push({ code: "invalid-configuration", severity: "warning", message: "Playback timing contains an invalid run count, delay, stop-after value, or timing mode. Correct the configuration before running." });
  }
  if (!schemaV2) {
    for (const message of [runSettingsError(macro.playback), runConflict(macro)]) {
      if (message) findings.push({ code: "invalid-configuration", severity: "warning", message });
    }
  } else {
    const message = macRunConflict(macro);
    if (message) findings.push({ code: "invalid-configuration", severity: "warning", message });
  }
  const untilStopped = Boolean(macro.playback.runUntilStopped);
  if (macro.trigger.kind === "hotkey") {
    try {
      validateShortcutRegistration(macro.trigger.combo, schemaV2 ? macro.platform : "windows");
    } catch (error) {
      findings.push({ code: "invalid-configuration", severity: "warning", message: `Trigger: ${error instanceof Error ? error.message : String(error)}.` });
    }
  }
  if (macro.trigger.kind === "schedule") {
    try {
      parseTriggerSchedule(macro.trigger.schedule);
    } catch (error) {
      findings.push({ code: "invalid-configuration", severity: "warning", message: `Trigger: ${error instanceof Error ? error.message : String(error)}.` });
    }
  }
  const gamepadButton = macro.trigger.kind === "gamepadButton" ? macro.trigger.button : null;
  if (gamepadButton !== null && !SUPPORTED_GAMEPAD_BUTTONS.some((button) => button.toLowerCase() === gamepadButton.toLowerCase())) {
    findings.push({ code: "invalid-configuration", severity: "warning", message: "The configured gamepad button is not supported." });
  }
  if (macro.target.kind === "window") {
    const missingIdentity = "exePath" in macro.target
      ? !macro.target.exePath.trim() || !macro.target.processStartedAt.trim()
      : !macro.target.executablePath.trim() || !macro.target.processStartedAt.trim() || !macro.target.userSessionId.trim();
    if (missingIdentity) findings.push({ code: "invalid-configuration", severity: "warning", message: "Selected target is missing durable process identity. Select the window again; runtime checks must still verify its identity and focus." });
  }

  const held = new Map<string, { label: string; modifier: boolean; stepId: string; stepIndex: number }>();
  let perRun = 0n;
  let enabledCount = 0;
  const wholeLoops = !loopProblem(macro.steps);
  if (!wholeLoops) findings.push({ code: "loop", severity: "warning", message: `${loopProblem(macro.steps)} The macro cannot run like this.` });
  const loops = wholeLoops ? enabledLoops(macro.steps) : [];
  const passes = new Map(loops.flatMap(({ start, end, count }) => [[start, count], [end, count]]));
  const places = loopPlaces(macro.steps);
  /** How often the step at hand runs in one run of the macro, when no condition leaves a loop. */
  let times = 1n;
  const heldAcrossPasses = new Set<string>();
  macro.steps.forEach((step, stepIndex) => {
    if (!step.enabled) return;
    const count = BigInt(passes.get(enabledCount) ?? 1);
    enabledCount += 1;
    const location = { stepIndex, stepId: step.id };
    const { partner } = places[stepIndex];
    if (partner !== undefined && !macro.steps[partner].enabled) findings.push({ ...location, code: "loop", severity: "warning", message: `Step ${partner + 1}, the other end of this loop, is off. The steps in the loop run once.` });
    const validation = !schemaV2 ? validateInputStep(step as InputStep) : null;
    if (validation) findings.push({ ...location, code: "invalid-step", severity: "warning", message: validation });
    // Native scheduling ignores delayMs on Wait steps in both schemas and modes.
    const wait = step.type === "wait" ? step.durationMs : plannedDelayMs(step, config);
    if (!validMs(wait)) {
      timingValid = false;
      if (!validation) findings.push({ ...location, code: "invalid-step", severity: "warning", message: "Scheduled wait must be a non-negative safe whole number." });
    } else {
      perRun += (BigInt(wait) + waitsInsideStepMs(step)) * times;
    }
    if (step.type === "loopStart") times *= count;
    if (step.type === "loopEnd") {
      times /= count;
      if (count > 1n && partner !== undefined) {
        for (const input of held.values()) {
          if (input.stepIndex <= partner || heldAcrossPasses.has(input.stepId)) continue;
          heldAcrossPasses.add(input.stepId);
          findings.push({ stepId: input.stepId, stepIndex: input.stepIndex, code: "repeated-hold", severity: "warning", message: `${input.label} is still held when the loop goes back. Check that the next pass releases it before it goes down again.` });
        }
      }
      perRun += (count - 1n) * BigInt(LOOP_PASS_PAUSE_MS) * times;
    }
    if (isFlowStep(step)) return;
    if (step.type === "typeText") {
      const modifiers = [...held.values()].filter(({ modifier }) => modifier).map(({ label }) => label);
      if (modifiers.length) findings.push({ ...location, code: "held-modifier", severity: "warning", message: `${modifiers.join(" and ")} is held while this step types. The app can treat the text, Enter or Tab as shortcuts. Release it first.` });
    }
    const press = pressedInput(step);
    if (press && held.delete(press.identity)) {
      findings.push({ ...location, code: "repeated-hold", severity: "warning", message: `${press.label} is already held when this step presses it, and this step releases it. Check the sequence.` });
    }
    const action = heldInputAction(step);
    if (!action) return;
    if (action.down) {
      if (held.has(action.identity)) {
        findings.push({ ...location, code: "repeated-hold", severity: "warning", message: `${action.label} goes down again before its matching up action.${step.type === "keyDown" ? " This may be intentional key repeat;" : ""} Check the sequence.` });
      } else {
        held.set(action.identity, { label: action.label, modifier: step.type === "keyDown" && "vk" in step && isModifierKey(step), ...location });
      }
    } else if (!held.delete(action.identity)) {
      findings.push({ ...location, code: "unmatched-release", severity: "warning", message: `${action.label} goes up without a matching earlier enabled down action.` });
    }
  });
  for (const input of held.values()) {
    findings.push({ stepId: input.stepId, stepIndex: input.stepIndex, code: "held-at-end", severity: "warning", message: `${input.label} has no matching enabled up action at the end of a run. It can stay held across repeats; native cleanup is still required when playback ends.` });
  }
  if (enabledCount === 0) findings.push({ code: "empty-macro", severity: "info", message: "No enabled steps. This macro will not send input." });

  let plannedActiveMs: number | null = null;
  let estimatedTotalMs: number | null = null;
  let longestTotalMs: number | null = null;
  const endless = untilStopped && stopAfterMs === null;
  const randomDelayMs = schemaV2 ? 0 : macro.playback.randomDelayMs ?? 0;
  if (timingValid && !validMs(randomDelayMs)) timingValid = false;
  const randomDelays = !schemaV2 && timingValid ? randomDelaysPerRun(macro) : 0;
  if (timingValid && untilStopped && stopAfterMs !== null) {
    estimatedTotalMs = longestTotalMs = safeNumber(BigInt(config.initialDelayMs) + BigInt(stopAfterMs));
  } else if (timingValid && !untilStopped) {
    const planned = perRun * BigInt(repeatCount) + BigInt(config.repeatDelayMs) * BigInt(repeatCount - 1);
    const longest = planned + BigInt(randomDelays) * BigInt(randomDelayMs) * BigInt(repeatCount);
    const total = (active: bigint) => safeNumber(BigInt(config.initialDelayMs) +
      (stopAfterMs !== null && active > BigInt(stopAfterMs) ? BigInt(stopAfterMs) : active));
    plannedActiveMs = safeNumber(planned);
    estimatedTotalMs = total(planned);
    longestTotalMs = total(longest);
  }
  return {
    findings,
    duration: {
      perRunMs: timingValid ? safeNumber(perRun) : null,
      plannedActiveMs,
      estimatedTotalMs,
      longestTotalMs,
      endless,
      stopAfterMs,
      repeatCount: untilStopped ? null : repeatCount,
      notes: [
        ...(endless ? ["This macro has no end. It runs until you stop it."] : []),
        ...(randomDelays > 0 ? [`The length is random: each run adds up to ${randomDelays} random ${randomDelays === 1 ? "wait" : "waits"} of 0 to ${randomDelayMs} ms. Per run is the shortest length.`] : []),
        "Estimate includes scheduled waits, start delay, and between-run delays; input dispatch, target activation, pauses, and cleanup add time.",
        "Stop after starts after the start delay and counts active playback time, not paused time; it may interrupt a step or run.",
        ...(loops.length ? ["Loops count with all their passes. A condition can leave a loop earlier."] : []),
        "Visual conditions are stored separately: matching, skipping, branching, or stopping can change the duration and input sequence. They are not analyzed here.",
        ...(timingValid && (safeNumber(perRun) === null || (!untilStopped && plannedActiveMs === null) || (!endless && (estimatedTotalMs === null || longestTotalMs === null))) ? ["Some totals exceed the safe display range; no rounded duration is shown for those totals."] : []),
      ],
    },
  };
}

export function formatDiagnosticDuration(milliseconds: number | null): string {
  if (milliseconds === null) return "Unavailable";
  if (milliseconds < 1_000) return `${milliseconds} ms`;
  if (milliseconds < 60_000) return `${(milliseconds / 1_000).toLocaleString(undefined, { maximumFractionDigits: 3 })} s`;
  const minutes = Math.floor(milliseconds / 60_000);
  const seconds = (milliseconds % 60_000) / 1_000;
  return `${minutes.toLocaleString()} min ${seconds.toLocaleString(undefined, { maximumFractionDigits: 3 })} s`;
}
