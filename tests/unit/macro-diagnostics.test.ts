import { describe, expect, it } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { analyzeMacroDiagnostics, formatDiagnosticDuration } from "../../src/macro-diagnostics";
import { macFindings, MacProblemsPanel } from "../../src/mac-review-panels";
import { createEmptyMacro, createInputStep } from "../../src/macro-utils";
import { schemaV2JsonSafeU64, schemaV2U16, schemaV2U32 } from "../../src/types";
import type { InputStep, InspectedSchemaV2MacroProfile, MacroProfile } from "../../src/types";

function profile(...steps: InputStep[]): MacroProfile {
  return { ...createEmptyMacro("Diagnostics"), steps };
}
function key(type: "keyDown" | "keyUp", id: string): InputStep {
  return { ...createInputStep(type), id };
}
function macosProfile(): InspectedSchemaV2MacroProfile {
  const now = new Date().toISOString();
  return {
    schemaVersion: 2, platform: "macos", id: "mac", name: "Mac", notes: "", createdAt: now, updatedAt: now,
    target: { kind: "global", platform: "macos" }, trigger: { kind: "manual" },
    playback: { repeatCount: schemaV2U32(1), durationMs: null, initialDelayMs: schemaV2JsonSafeU64(0), repeatDelayMs: schemaV2JsonSafeU64(0), timingMode: "recorded", fixedStepDelayMs: schemaV2JsonSafeU64(40) },
    steps: [
      { id: "down", enabled: true, delayMs: schemaV2JsonSafeU64(5), type: "keyDown", key: { platform: "macos", keyCode: schemaV2U16(0), label: "A" } },
      { id: "up", enabled: true, delayMs: schemaV2JsonSafeU64(15), type: "keyUp", key: { platform: "macos", keyCode: schemaV2U16(0), label: "A" } },
    ],
  };
}

describe("static macro diagnostics", () => {
  it("accepts a balanced sequence without mutating the profile", () => {
    const macro = profile(key("keyDown", "down"), key("keyUp", "up"));
    const original = JSON.stringify(macro);
    expect(analyzeMacroDiagnostics(macro).findings).toEqual([]);
    expect(JSON.stringify(macro)).toBe(original);
  });

  it("reports unmatched releases, repeated holds, and held-at-end with timeline positions", () => {
    const macro = profile(key("keyUp", "orphan"), key("keyDown", "down"), key("keyDown", "repeat"));
    expect(analyzeMacroDiagnostics(macro).findings.map(({ code, stepId, stepIndex }) => ({ code, stepId, stepIndex }))).toEqual([
      { code: "unmatched-release", stepId: "orphan", stepIndex: 0 },
      { code: "repeated-hold", stepId: "repeat", stepIndex: 2 },
      { code: "held-at-end", stepId: "down", stepIndex: 1 },
    ]);
  });

  it("ignores disabled actions but preserves absolute step references", () => {
    const down = { ...key("keyDown", "disabled"), enabled: false };
    const findings = analyzeMacroDiagnostics(profile(down, key("keyUp", "up"))).findings;
    expect(findings).toHaveLength(1);
    expect(findings[0]).toMatchObject({ code: "unmatched-release", stepIndex: 1, stepId: "up" });
    expect(analyzeMacroDiagnostics(profile({ ...key("keyDown", "down"), enabled: true }, { ...key("keyUp", "disabled-up"), enabled: false })).findings[0].code).toBe("held-at-end");
  });

  it("matches Windows scan code and extended flag, not the presentation label", () => {
    const down = key("keyDown", "down");
    const up = key("keyUp", "up");
    if (up.type !== "keyUp") throw new Error("key fixture");
    expect(analyzeMacroDiagnostics(profile(down, { ...up, label: "renamed" })).findings).toEqual([]);
    expect(analyzeMacroDiagnostics(profile(down, { ...up, extended: true })).findings.map((item) => item.code)).toEqual(["unmatched-release", "held-at-end"]);
    expect(analyzeMacroDiagnostics(profile(down, { ...up, scanCode: 99 })).findings.map((item) => item.code)).toEqual(["unmatched-release", "held-at-end"]);
  });

  it("matches mouse holds by button even when release coordinates differ", () => {
    const down = createInputStep("mouseDown");
    const up = createInputStep("mouseUp");
    if (up.type !== "mouseUp") throw new Error("mouse fixture");
    expect(analyzeMacroDiagnostics(profile(down, { ...up, x: 400, y: 500 })).findings).toEqual([]);
    expect(analyzeMacroDiagnostics(profile(down, { ...up, button: "right" })).findings.map((item) => item.code)).toEqual(["unmatched-release", "held-at-end"]);
  });

  it("estimates recorded action waits plus explicit Wait durations, repeats, and start delay", () => {
    const macro = profile({ ...createInputStep("mouseMove"), delayMs: 20 }, { ...createInputStep("wait"), type: "wait", durationMs: 100, delayMs: 999 });
    macro.playback = { ...macro.playback, repeatCount: 3, initialDelayMs: 50, repeatDelayMs: 10 };
    expect(analyzeMacroDiagnostics(macro).duration).toMatchObject({ perRunMs: 120, plannedActiveMs: 380, estimatedTotalMs: 430, repeatCount: 3 });
  });

  it("uses fixed delays only for input actions, including the first action", () => {
    const macro = profile(createInputStep("mouseMove"), { ...createInputStep("wait"), type: "wait", durationMs: 100 });
    macro.playback = { ...macro.playback, timingMode: "fixed", fixedStepDelayMs: 40 };
    expect(analyzeMacroDiagnostics(macro).duration.perRunMs).toBe(140);
  });

  it("applies the active-time cap after start delay, not as a total wall-clock cap", () => {
    const macro = profile({ ...createInputStep("wait"), type: "wait", durationMs: 100 });
    macro.playback = { ...macro.playback, repeatCount: 3, initialDelayMs: 500, repeatDelayMs: 50, durationMs: 120 };
    expect(analyzeMacroDiagnostics(macro).duration).toMatchObject({ perRunMs: 100, plannedActiveMs: 400, estimatedTotalMs: 620, stopAfterMs: 120 });
    macro.playback.durationMs = 1_000;
    expect(analyzeMacroDiagnostics(macro).duration.estimatedTotalMs).toBe(900);
  });

  it("mirrors legacy zero/missing repeat and duration normalization", () => {
    const macro = profile(createInputStep("wait"));
    macro.playback.repeatCount = 0;
    macro.playback.durationMs = 0;
    expect(analyzeMacroDiagnostics(macro).duration).toMatchObject({ repeatCount: 1, stopAfterMs: null, estimatedTotalMs: 500 });
    macro.playback.repeatCount = null;
    expect(analyzeMacroDiagnostics(macro).duration.repeatCount).toBe(1);
  });

  it("does not round overflowed totals, but can still estimate a bounded active cap", () => {
    const macro = profile({ ...createInputStep("wait"), type: "wait", durationMs: Number.MAX_SAFE_INTEGER });
    macro.playback.repeatCount = 2;
    expect(analyzeMacroDiagnostics(macro).duration).toMatchObject({ perRunMs: Number.MAX_SAFE_INTEGER, plannedActiveMs: null, estimatedTotalMs: null });
    macro.playback.durationMs = 100;
    expect(analyzeMacroDiagnostics(macro).duration.estimatedTotalMs).toBe(100);
  });

  it("makes estimates unavailable for invalid scheduled timing and reports invalid fields", () => {
    const macro = profile({ ...createInputStep("mouseMove"), delayMs: -1 });
    expect(analyzeMacroDiagnostics(macro)).toMatchObject({ findings: [{ code: "invalid-step" }], duration: { perRunMs: null, estimatedTotalMs: null } });
    macro.playback.initialDelayMs = Number.NaN;
    expect(analyzeMacroDiagnostics(macro).findings.some((item) => item.code === "invalid-configuration")).toBe(true);
  });

  it("reports empty timelines, reserved/invalid triggers, and missing durable target identity", () => {
    const macro = profile();
    macro.trigger = { kind: "hotkey", combo: "Control+Alt+Escape" };
    macro.target = { kind: "window", hwnd: 1, processId: 2, exeName: "app", exePath: "", processStartedAt: "", title: "App" };
    expect(analyzeMacroDiagnostics(macro).findings.map((item) => item.code)).toEqual(["invalid-configuration", "invalid-configuration", "empty-macro"]);
    macro.trigger = { kind: "gamepadButton", button: "unsupported" };
    expect(analyzeMacroDiagnostics(macro).findings[0].message).toContain("gamepad");
    macro.trigger = { kind: "hotkey", combo: "Ctrl++P" };
    expect(analyzeMacroDiagnostics(macro).findings[0].message).toContain("empty");
  });

  it("does not present unknown schema profiles as runnable or silently normalize them", () => {
    const macro = { ...profile(createInputStep("wait")), schemaVersion: 99 };
    expect(analyzeMacroDiagnostics(macro).findings[0].message).toContain("unsupported schema");
    expect(macro.schemaVersion).toBe(99);
  });

  it("analyzes inspected schema-v2 Mac keys without activating or normalizing the draft", () => {
    const macro = macosProfile();
    const original = JSON.stringify(macro);
    expect(analyzeMacroDiagnostics(macro).findings).toEqual([]);
    expect(analyzeMacroDiagnostics(macro).duration.estimatedTotalMs).toBe(20);
    expect(JSON.stringify(macro)).toBe(original);
    const up = macro.steps[1];
    if (up.type !== "keyUp" || up.key.platform !== "macos") throw new Error("Mac fixture");
    expect(analyzeMacroDiagnostics({ ...macro, steps: [macro.steps[0], { ...up, key: { ...up.key, keyCode: schemaV2U16(1) } }] }).findings.map((item) => item.code)).toEqual(["unmatched-release", "held-at-end"]);
  });

  it("explains separately stored visual branches and timing uncertainty without claiming native readiness", () => {
    const { duration } = analyzeMacroDiagnostics(profile(createInputStep("wait")));
    expect(duration.notes.join(" ")).toContain("Visual conditions are stored separately");
    expect(duration.notes.join(" ")).toContain("input sequence");
    expect(duration.notes.join(" ")).toContain("pauses");
  });

  it("formats small, second, and minute estimates without dropping fractional seconds", () => {
    expect(formatDiagnosticDuration(null)).toBe("Unavailable");
    expect(formatDiagnosticDuration(12)).toBe("12 ms");
    expect(formatDiagnosticDuration(1_234)).toContain("1.234");
    expect(formatDiagnosticDuration(60_001)).toBe("1 min 0.001 s");
  });

  it("tells a Mac user in plain words what looks wrong", () => {
    const macro = macosProfile();
    const [down, up] = macro.steps;
    const again = { ...down, id: "again" };
    expect(macFindings({ ...macro, steps: [up, down, again] })).toEqual([
      { stepId: "up", stepIndex: 0, text: "A is let go, but nothing holds it down before." },
      { stepId: "down", stepIndex: 1, text: "A is still held down at the end." },
    ]);
    const html = renderToStaticMarkup(createElement(MacProblemsPanel, { macro: { ...macro, steps: [up] }, onSelectStep: () => {} }));
    expect(html).toContain("<summary>Things to look at (1)</summary>");
    expect(html).toContain("Show step 1");
    expect(html).not.toContain("role=\"alert\"");
  });
});
