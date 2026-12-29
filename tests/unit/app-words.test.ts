import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { newClicker } from "../../src/app/clicker-view";
import { checkExits, checkTitle, keyNames, listSentence, longTime, macroSentence, outcomeWords, sessionChange, shortTime, stepName, stillStartsWords, triggerWords } from "../../src/app/words";
import { createEmptyMacro, createInputStep } from "../../src/macro-utils";
import { readSimpleClicker } from "../../src/simple-clicker";
import type { MacroProfile, TargetSpec } from "../../src/types";
import type { VisualRule } from "../../src/visual-conditions";

const notepad: TargetSpec = { kind: "window", hwnd: 1, processId: 2, exeName: "notepad.exe", exePath: "C:\\notepad.exe", processStartedAt: "3", title: "Untitled - Notepad" };
const sentence = (macro: MacroProfile) => macroSentence(macro, readSimpleClicker(macro)).map(({ text }) => text).join("");
const line = (macro: MacroProfile, gone = false, paused = false) => {
  const { before, window, after } = listSentence(macro, readSimpleClicker(macro), gone, paused);
  return before + window + after;
};
const rule = (change: Partial<VisualRule>): VisualRule => ({
  id: "rule", beforeStepId: "step", enabled: true, detector: { kind: "pixel", scope: { kind: "screen" }, color: "#ff0000", tolerance: 0 },
  onMatch: { kind: "continue" }, onMismatch: { kind: "skip" }, ...change,
});

describe("the words of the app", () => {
  it("says times the way people do", () => {
    expect([0, 120, 1_000, 59_999, 60_000, 90_000].map(shortTime)).toEqual(["0 s", "0.12 s", "1 s", "60 s", "1 min", "1 min 30 s"]);
    expect([500, 1_000, 60_000, 120_000, 90_000].map(longTime)).toEqual(["0.5 seconds", "1 second", "1 minute", "2 minutes", "90 seconds"]);
  });

  it("describes a new clicker as one sentence, and marks that it clicks anywhere", () => {
    const macro = newClicker("My clicker");
    expect(sentence(macro)).toBe("Click the left button 10 times a second, where my pointer is, in any window, until I stop it. Start when I press Start here.");
    expect(macroSentence(macro, readSimpleClicker(macro)).find((part) => "word" in part && part.word === "window")).toMatchObject({ anywhere: true });
    expect(line(macro)).toBe("Clicks 10 times a second, where your pointer is, in any window. You start it here.");
  });

  it("names the chosen window, the repeats and what starts the macro", () => {
    const macro: MacroProfile = {
      ...createEmptyMacro("Report"), target: notepad, trigger: { kind: "hotkey", combo: "F8", mode: "toggle" },
      steps: [{ ...createInputStep("wait") }],
    };
    macro.playback = { ...macro.playback, repeatCount: 3, initialDelayMs: 2_000 };
    expect(sentence(macro)).toBe("Play these steps in “Untitled - Notepad” 3 times. Start when I press F8, and again to stop. With 1 more setting.");
    expect(line(macro)).toBe("Plays 1 step in “Untitled - Notepad” 3 times. Starts when you press F8, and again to stop.");
    expect(line(macro, true)).toContain("in “Untitled - Notepad”, which isn’t open.");
  });

  it("says when a schedule starts it and when schedules are paused", () => {
    const macro: MacroProfile = { ...createEmptyMacro("Backup"), trigger: { kind: "schedule", schedule: { kind: "every", intervalMs: 60_000 } } };
    expect(line(macro, false, true)).toContain("Starts every minute. Paused for now.");
    expect(triggerWords(macro.trigger)).toBe("1 minute has passed, again and again");
    expect(triggerWords({ kind: "gamepadButton", button: "South", mode: "hold" })).toBe("I hold the A or Cross button on my gamepad, and stop when I let go");
    expect(stillStartsWords({ kind: "hotkey", combo: "F6" })).toBe("F6 still starts it.");
  });

  it("uses the key names of a Mac on a Mac", () => {
    expect(keyNames("Ctrl+Alt+Esc", "macos")).toBe("Control+Option+Escape");
    expect(keyNames("Ctrl+Alt+Esc", "windows")).toBe("Ctrl+Alt+Esc");
  });

  it("lists only the ways out of a check that can happen", () => {
    const wait = (until: "match" | "noMatch") => rule({ wait: { until, timeoutMs: 5_000, intervalMs: 250, onTimeout: { kind: "stop" } } });
    const labels = (item: VisualRule) => checkExits(item).map(({ label }) => label);
    expect(labels(rule({}))).toEqual(["Found", "Not found"]);
    expect(labels(rule({ detector: { kind: "chance", percent: 50 } }))).toEqual(["Yes", "No"]);
    expect(labels(wait("match"))).toEqual(["Found", "After 5 s"]);
    expect(labels(wait("noMatch"))).toEqual(["Gone", "After 5 s"]);
    expect(checkTitle(wait("noMatch"))).toBe("Wait until the color is gone");
  });

  it("says whether a skip leaves the release of a click behind", () => {
    const words = (type: string, kind: "skip" | "skipClick", change: Partial<VisualRule> = {}) => outcomeWords(rule(change), { kind }, [{ id: "step", type }]);
    expect(words("mouseDown", "skip")).toBe("skip only the press");
    expect(words("mouseDown", "skipClick")).toBe("skip the whole click");
    expect(words("mouseDown", "skip", { matchPosition: { offsetX: 0, offsetY: 0 } })).toBe("skip the whole click");
    expect(words("click", "skip")).toBe("skip this step");
  });

  it("names steps by what they do", () => {
    expect(stepName({ ...createInputStep("click"), type: "click", clicks: 2 } as never)).toBe("Double-click");
    expect(stepName({ ...createInputStep("wheel"), delta: -120 } as never)).toBe("Scroll down");
    expect(stepName({ ...createInputStep("wait"), durationMs: 1_000 } as never)).toBe("Wait 1 second");
  });

  it("says in plain words why the Mac stopped everything, for each native text", () => {
    const native = readFileSync("src-tauri/src/macos_impl.rs", "utf8");
    const from = native.indexOf("let (reason, always_signal) = match event {");
    const reasons = [...native.slice(from, native.indexOf("let should_signal", from)).matchAll(/"([^"]+)"/g)].map(([, text]) => text);
    expect(reasons).toHaveLength(6);
    for (const reason of reasons) expect(sessionChange(reason), reason).not.toBeNull();
    const protectedTyping = /"(Secure Event Input is active; protected[^"]+)"/.exec(native)?.[1];
    expect(sessionChange(protectedTyping!)).toBe("an app is protecting what you type, such as a password");
    expect(sessionChange("macOS permission became unavailable: Accessibility")).toBeNull();
  });
});
