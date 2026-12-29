import { DEFAULT_CHAR_DELAY_MS, modifierLabel, typedTextSummary } from "../combined-steps";
import { skipsWholeClick } from "../condition-action";
import { numberComparisons } from "../detectors/number";
import { describeVariableCheck } from "../detectors/variable";
import { describeValue } from "../flow-steps";
import type { MacClicker } from "../mac-clicker";
import type { readSimpleClicker } from "../simple-clicker";
import type {
  InputStep, MacroPlatform, MacroProfile, MouseButton, PlaybackConfig, TargetSpec, TriggerSpec,
} from "../types";
import type { VisualOutcome, VisualRule } from "../visual-conditions";

/** The plain words of the app: one place, so that every screen says the same thing. */

const decimals = (value: number) => String(Number(value.toFixed(2)));

export function plural(count: number, word: string): string {
  return `${count.toLocaleString("en-US")} ${word}${count === 1 ? "" : "s"}`;
}

export function quoted(text: string): string {
  return `“${text}”`;
}

/** What a Mac says when the screen, the user session or password typing changes, in plain words. While nothing runs, it is no news. */
const SESSION_CHANGES: readonly [native: string, words: string][] = [
  ["the active GUI session resigned", "another user signed in, or the screen was locked"],
  ["the active GUI session returned", "you came back after another user or a locked screen"],
  ["the system is preparing to sleep", "your Mac went to sleep"],
  ["the user session is preparing to log out or power off", "you are logging out or shutting down"],
  ["the session screens went to sleep", "the screen went to sleep"],
  ["the system or session display woke", "your Mac or its screen was asleep"],
  ["Secure Event Input", "an app is protecting what you type, such as a password"],
];
export function sessionChange(reason: string): string | null {
  return SESSION_CHANGES.find(([native]) => reason.startsWith(native))?.[1] ?? null;
}

/** A time that sits beside other times, such as "0.5 s". */
export function shortTime(ms: number): string {
  if (ms < 60_000) return `${decimals(ms / 1_000)} s`;
  const seconds = Math.round((ms % 60_000) / 1_000);
  return `${Math.floor(ms / 60_000)} min${seconds ? ` ${seconds} s` : ""}`;
}

/** A time inside a sentence, such as "1 second". */
export function longTime(ms: number): string {
  if (ms >= 60_000 && ms % 60_000 === 0) return plural(ms / 60_000, "minute");
  return ms === 1_000 ? "1 second" : `${decimals(ms / 1_000)} seconds`;
}

/** Key names as they are printed on this computer's keyboard. */
export function keyNames(combo: string, platform: MacroPlatform): string {
  if (platform !== "macos") return combo;
  return combo.replace(/\bCtrl\b/g, "Control").replace(/\bAlt\b/g, "Option").replace(/\bEsc\b/g, "Escape").replace(/\bWin\b/g, "Command");
}

const GAMEPAD_NAMES: Record<string, string> = {
  South: "A or Cross", East: "B or Circle", North: "Y or Triangle", West: "X or Square",
  LeftTrigger: "left shoulder", RightTrigger: "right shoulder", LeftTrigger2: "left trigger", RightTrigger2: "right trigger",
  Mode: "Home", LeftThumb: "left stick", RightThumb: "right stick",
  DPadUp: "up arrow", DPadDown: "down arrow", DPadLeft: "left arrow", DPadRight: "right arrow", Unknown: "unknown",
};
export function gamepadButtonName(button: string): string {
  return GAMEPAD_NAMES[button] ?? button;
}

/** What starts a macro, after "Start when" or "It starts when". */
export function triggerWords(trigger: TriggerSpec, who: "I" | "you" = "I"): string {
  switch (trigger.kind) {
    case "manual": return `${who} press Start here`;
    case "schedule": {
      const { schedule } = trigger;
      if (schedule.kind === "daily") return `it is ${schedule.time}, every day`;
      const single = schedule.intervalMs === 60_000 || schedule.intervalMs === 1_000;
      return `${longTime(schedule.intervalMs)} ${single ? "has" : "have"} passed, again and again`;
    }
    default: {
      const input = trigger.kind === "hotkey" ? trigger.combo
        : `the ${gamepadButtonName(trigger.button)} button on ${who === "I" ? "my" : "your"} gamepad`;
      if (trigger.mode === "hold") return `${who} hold ${input}, and stop when ${who} let go`;
      return `${who} press ${input}${trigger.mode === "toggle" ? ", and again to stop" : ""}`;
    }
  }
}

/** What still starts the macro while another choice is not turned on yet. */
export function stillStartsWords(trigger: TriggerSpec): string {
  switch (trigger.kind) {
    case "manual": return "Only the Start button starts it now.";
    case "hotkey": return `${trigger.combo} still starts it.`;
    case "gamepadButton": return `The ${gamepadButtonName(trigger.button)} button on the gamepad still starts it.`;
    case "schedule": return "The schedule is still on.";
  }
}

/** The window title without the path or the counters that some apps put there is not known, so show it as it is. */
export function targetWords(target: TargetSpec, clicker = false): string {
  if (target.kind === "window") return quoted(target.title || target.exeName);
  return clicker ? "any window" : "whichever window is in front";
}

/** What a waiting run waits for: "It carries on when you …". */
export function carryOnWords({ target, playback }: MacroProfile): string {
  const window = target.kind === "window" ? targetWords(target) : null;
  // Clicks go where the pointer is, so being in front is not enough.
  if (playback.useCurrentPosition) return window ? `move the pointer into ${window}` : "go to another app and move the pointer into it";
  return window ? `go back to ${window}` : "go to another app";
}

export function buttonName(button: MouseButton): string {
  return button === "x1" || button === "x2" ? button.toUpperCase() : button;
}

export function stepName(step: InputStep, atFoundPlace = false): string {
  switch (step.type) {
    case "click": return `${step.clicks === 2 ? "Double-click" : "Click"}${atFoundPlace ? " where it was found" : ""}`;
    case "keyPress": return `Press ${[...step.modifiers.map(modifierLabel), step.label].join("+")}`;
    case "typeText": return `Type ${quoted(typedTextSummary(step.text))}`;
    case "wait": return `Wait ${longTime(step.durationMs)}`;
    case "loopStart": return `Repeat these up to ${plural(step.count, "time")}`;
    case "loopEnd": return "End of the repeat";
    case "setVariable": return step.change.kind === "add"
      ? `Add ${step.change.amount} to ${quoted(step.name)}`
      : `Set ${quoted(step.name)} to ${describeValue(step.change.value)}`;
    case "wheel": return `Scroll ${step.delta < 0 ? "down" : "up"}`;
    case "keyDown": return `Hold ${step.label} down`;
    case "keyUp": return `Let ${step.label} go`;
    case "mouseMove": return `Move the pointer${atFoundPlace ? " to where it was found" : ""}`;
    case "mouseDown": return `Hold the ${buttonName(step.button)} button down${atFoundPlace ? " where it was found" : ""}`;
    case "mouseUp": return `Let the ${buttonName(step.button)} button go`;
  }
}

export function stepPlace(step: InputStep, playback: PlaybackConfig, atFoundPlace = false): string {
  if (step.type === "loopStart") return "A check inside can leave earlier";
  if (!("x" in step)) return "";
  const button = "button" in step ? `${buttonName(step.button)} button` : "";
  if (atFoundPlace) return button;
  if (playback.useCurrentPosition && step.type !== "mouseMove") return `${button ? `${button}, ` : ""}where your pointer is`;
  return `${button ? `${button} at` : "to"} ${step.x}, ${step.y}`;
}

/** The time a step takes by itself, after the wait before it. */
export function insideStepMs(step: InputStep): number {
  if (step.type === "wait") return step.durationMs;
  return step.type === "typeText" ? [...step.text].length * (step.charDelayMs ?? DEFAULT_CHAR_DELAY_MS) : 0;
}

/** What a check looks for, as a noun, such as `the words “Next page”`. */
export function checkSubject({ detector, storeAs }: VisualRule): string {
  switch (detector.kind) {
    case "image": return "the picture";
    case "pixel": return "the color";
    case "text": return `the words ${quoted(detector.text)}`;
    case "bar": return `the bar is ${detector.comparison === "atMost" ? "at most" : "at least"} ${detector.percent}% full`;
    case "number": {
      const comparison = detector.comparison === "equal" ? "" : ` ${numberComparisons[detector.comparison].toLowerCase()}`;
      return `${storeAs ? quoted(storeAs) : "the number"} is${comparison} ${detector.value}`;
    }
    case "variable": return describeVariableCheck(detector).replace(detector.name, quoted(detector.name));
    case "chance": return `${detector.percent}% chance`;
  }
}

const looksForThings = (rule: VisualRule) => ["image", "pixel", "text"].includes(rule.detector.kind);

export function checkTitle(rule: VisualRule): string {
  const subject = checkSubject(rule);
  const thing = looksForThings(rule);
  if (rule.wait?.until === "match") return `Wait until ${subject}${thing ? " is there" : ""}`;
  if (rule.wait) return thing ? `Wait until ${subject} is gone` : `Wait until it is no longer true that ${subject}`;
  if (rule.detector.kind === "chance") return `Give it a ${subject}`;
  return thing ? `Look for ${subject}` : `Check if ${subject}`;
}

export type OutcomeField = "onMatch" | "onMismatch" | "onTimeout";
export interface CheckExit { field: OutcomeField; label: string; outcome: VisualOutcome }

/** The ways out of a check that can really happen. */
export function checkExits(rule: VisualRule): CheckExit[] {
  const [yes, no] = looksForThings(rule) ? ["Found", "Not found"] : ["Yes", "No"];
  const exits: CheckExit[] = [];
  if (rule.wait?.until !== "noMatch") exits.push({ field: "onMatch", label: yes, outcome: rule.onMatch });
  if (rule.wait?.until !== "match") exits.push({ field: "onMismatch", label: rule.wait ? "Gone" : no, outcome: rule.onMismatch });
  if (rule.wait) exits.push({ field: "onTimeout", label: `After ${shortTime(rule.wait.timeoutMs)}`, outcome: rule.wait.onTimeout });
  return exits;
}

export function outcomeWords(rule: VisualRule, outcome: VisualOutcome, steps: readonly { id: string; type: string }[]): string {
  switch (outcome.kind) {
    case "continue": return "do this step";
    case "stop": return "stop the macro";
    case "skip":
    case "skipClick":
      if (steps.find((step) => step.id === rule.beforeStepId)?.type !== "mouseDown") return "skip this step";
      return skipsWholeClick(rule, outcome) ? "skip the whole click" : "skip only the press";
    case "exitLoop": return "leave the repeat";
    case "jump": {
      const index = steps.findIndex((step) => step.id === outcome.stepId);
      return index < 0 ? "jump to a missing step" : `jump to step ${index + 1}`;
    }
  }
}

export type WordId =
  | "kind" | "button" | "every" | "where" | "until" | "runs" | "window" | "trigger"
  | "countdown" | "unevenTime" | "unevenPlace" | "stopAfter" | "between" | "sameWait" | "pointer";
export type SentencePart = { text: string } | { word: WordId | "more"; text: string; anywhere?: boolean };
export type SimpleClickerSettings = NonNullable<ReturnType<typeof readSimpleClicker>>;

/** Settings that only show in the sentence once they are used. */
export interface ExtraSetting {
  id: WordId;
  /** Shown on the button that adds it. */
  offer: string;
  active: boolean;
  before: string;
  word: string;
  after: string;
  add: Partial<PlaybackConfig>;
  remove: Partial<PlaybackConfig>;
}

export function extraSettings(playback: PlaybackConfig, clicker: boolean): ExtraSetting[] {
  const settings: ExtraSetting[] = [
    { id: "countdown", offer: "A countdown", active: playback.initialDelayMs > 0, before: "Count down ", word: longTime(playback.initialDelayMs), after: " first.", add: { initialDelayMs: 5_000 }, remove: { initialDelayMs: 0 } },
    { id: "unevenTime", offer: "Uneven timing", active: Boolean(playback.randomDelayMs), before: "Add up to ", word: `${longTime(playback.randomDelayMs ?? 0)} at random`, after: clicker ? " to each wait." : " before each new key or click.", add: { randomDelayMs: 200 }, remove: { randomDelayMs: 0 } },
    { id: "unevenPlace", offer: "Uneven position", active: Boolean(playback.randomRadiusPx), before: "Land up to ", word: `${plural(playback.randomRadiusPx ?? 0, "pixel")} away`, after: " from the spot, at random.", add: { randomRadiusPx: 4 }, remove: { randomRadiusPx: 0 } },
  ];
  if (clicker) return settings;
  return [...settings,
    { id: "stopAfter", offer: "Stop after some time", active: Boolean(playback.durationMs), before: "Stop after ", word: longTime(playback.durationMs ?? 0), after: " at most.", add: { durationMs: 300_000 }, remove: { durationMs: null } },
    { id: "between", offer: "A pause between repeats", active: playback.repeatDelayMs > 0, before: "Pause ", word: longTime(playback.repeatDelayMs), after: " between repeats.", add: { repeatDelayMs: 1_000 }, remove: { repeatDelayMs: 0 } },
    { id: "sameWait", offer: "The same wait before every step", active: playback.timingMode === "fixed", before: "Ignore the recorded waits and wait ", word: longTime(playback.fixedStepDelayMs), after: " before every step.", add: { timingMode: "fixed", fixedStepDelayMs: playback.fixedStepDelayMs || 100 }, remove: { timingMode: "recorded" } },
    { id: "pointer", offer: "Click where my pointer is", active: Boolean(playback.useCurrentPosition), before: "Click ", word: "where my pointer is", after: " instead of the recorded places.", add: { useCurrentPosition: true }, remove: { useCurrentPosition: false } },
  ];
}

export function settingSentence({ before, word, after }: ExtraSetting): string {
  return `${before}${word}${after}`;
}

function everyWords(ms: number): string {
  return ms === 100 ? "10 times a second" : ms === 1_000 ? "once a second" : `every ${longTime(ms)}`;
}
function clickerEndWords({ clicks }: SimpleClickerSettings, { durationMs }: PlaybackConfig, who: "I" | "you"): string {
  if (durationMs) return `${longTime(durationMs)} ${durationMs === 60_000 || durationMs === 1_000 ? "has" : "have"} passed`;
  return clicks === null ? `${who} stop it` : `it has clicked ${plural(clicks, "time")}`;
}
function runsWords({ runUntilStopped, repeatCount }: PlaybackConfig, who: "I" | "you"): string {
  if (runUntilStopped) return `until ${who} stop it`;
  return (repeatCount ?? 1) > 1 ? plural(repeatCount!, "time") : "once";
}
const pointWords = (point: SimpleClickerSettings["point"], who: "I" | "you") =>
  point ? `at ${point.x}, ${point.y}` : `where ${who === "I" ? "my" : "your"} pointer is`;

/** The whole macro as one sentence. Every part with a word can be changed. */
export function macroSentence(macro: MacroProfile, clicker: SimpleClickerSettings | null): SentencePart[] {
  const { playback, target } = macro;
  const window: SentencePart = { word: "window", text: targetWords(target, clicker !== null), anywhere: target.kind === "global" };
  const start: SentencePart[] = [{ text: ". Start when " }, { word: "trigger", text: triggerWords(macro.trigger) }, { text: "." }];
  const extras = extraSettings(playback, clicker !== null).filter(({ active }) => active);
  if (clicker) {
    return [
      { word: "kind", text: clicker.doubleClick ? "Double-click" : "Click" }, { text: " the " },
      { word: "button", text: `${buttonName(clicker.button)} button` }, { text: " " },
      { word: "every", text: everyWords(clicker.intervalMs) }, { text: ", " },
      { word: "where", text: pointWords(clicker.point, "I") }, { text: ", in " }, window, { text: ", until " },
      { word: "until", text: clickerEndWords(clicker, playback, "I") }, ...start,
      ...extras.flatMap(({ id, before, word, after }): SentencePart[] => [{ text: ` ${before}` }, { word: id, text: word }, { text: after }]),
    ];
  }
  return [
    { text: "Play these steps in " }, window, { text: " " }, { word: "runs", text: runsWords(playback, "I") }, ...start,
    ...(extras.length ? [{ text: " With " }, { word: "more" as const, text: plural(extras.length, "more setting") }, { text: "." }] : []),
  ];
}

/** A clicker on a Mac. Its window is chosen above it. */
export function macClickerSentence({ doubleClick, button, intervalMs, atPointer, clicks, durationMs }: MacClicker): string {
  const end = [
    clicks !== null && `it has ${doubleClick ? "double-clicked" : "clicked"} ${plural(clicks, "time")}`,
    durationMs && `${longTime(durationMs)} ${durationMs === 60_000 || durationMs === 1_000 ? "has" : "have"} passed`,
  ].filter(Boolean).join(" or ") || "I stop it";
  return `${doubleClick ? "Double-click" : "Click"} the ${buttonName(button)} button ${everyWords(intervalMs)}, ${atPointer ? "where my pointer is" : "always at the same spot"}, until ${end}.`;
}

/** One line for a macro in the list. `window` is styled by itself, because it is what goes wrong most. */
export function listSentence(macro: MacroProfile, clicker: SimpleClickerSettings | null, windowGone: boolean, schedulesPaused: boolean): { before: string; window: string; after: string } {
  const { playback, target, trigger, steps } = macro;
  const runs = runsWords(playback, "you");
  const before = clicker
    ? `${clicker.doubleClick ? "Double-clicks" : "Clicks"} ${everyWords(clicker.intervalMs)}, ${pointWords(clicker.point, "you")}, in `
    : `Plays ${plural(steps.length, "step")}${windowGone ? ` ${runs}` : ""} in `;
  const end = clicker ? (clicker.clicks === null && !playback.durationMs ? "" : `, until ${clickerEndWords(clicker, playback, "you")}`) : ` ${runs}`;
  const start = trigger.kind === "manual" ? ". You start it here."
    : trigger.kind === "schedule"
      ? `. Starts ${trigger.schedule.kind === "daily" ? `every day at ${trigger.schedule.time}` : `every ${longTime(trigger.schedule.intervalMs).replace(/^1 /, "")}`}.${schedulesPaused ? " Paused for now." : ""}`
      : `. Starts when ${triggerWords(trigger, "you")}.`;
  return { before, window: targetWords(target, clicker !== null), after: `${windowGone ? ", which isn’t open" : end}${start}` };
}
