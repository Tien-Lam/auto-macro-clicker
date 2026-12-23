import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { createEmptyMacro, createInputStep } from "../../src/macro-utils";
import { simulateMacroPreview, PREVIEW_MAX_EVENTS, PREVIEW_MAX_FINDINGS, PREVIEW_HELD_LABEL_LIMIT, previewStepDescription } from "../../src/macro-preview";
import type { Detector } from "../../src/detectors";
import type { HypotheticalOutcome } from "../../src/macro-preview";
import { schemaV2JsonSafeU64, schemaV2U32 } from "../../src/types";
import type { InputStep, InspectedSchemaV2MacroProfile, MacroProfile } from "../../src/types";
import type { VisualPlan, VisualRule } from "../../src/visual-conditions";

function macro(...steps: InputStep[]): MacroProfile {
  return { ...createEmptyMacro("Preview"), id: "preview", steps };
}
function step(type: InputStep["type"], id: string, delayMs = 0): InputStep {
  return { ...createInputStep(type), id, delayMs };
}
function wait(id: string, durationMs: number): InputStep {
  return { ...step("wait", id), type: "wait", durationMs };
}
function plan(profile: { id: string }, rules: VisualRule[] = []): VisualPlan {
  return { schemaVersion: 2, key: { platform: "windows", macroId: profile.id }, rules };
}
function image(rgbaBase64: string): Detector {
  return { kind: "image", scope: { kind: "screen" }, reference: { width: 1, height: 1, rgbaBase64 }, thresholdPercent: 100 };
}
function rule(beforeStepId: string, change: Partial<VisualRule> = {}): VisualRule {
  return { id: "guard", beforeStepId, enabled: true, detector: image("AQID/w=="),
    onMatch: { kind: "continue" }, onMismatch: { kind: "stop" }, ...change };
}

describe("input-free macro preview", () => {
  it("models scheduler order and exact scheduled times without modifying inputs", () => {
    const profile = macro(step("keyDown", "down", 10), { ...wait("wait", 5), delayMs: 999 }, step("keyUp", "up", 7));
    profile.playback.initialDelayMs = 20;
    const conditions = plan(profile);
    const before = JSON.stringify([profile, conditions]);
    const result = simulateMacroPreview(profile, conditions);
    expect(result.status).toBe("complete");
    expect(result.events.map(event => [event.kind, event.startMs, event.endMs])).toEqual([
      ["startDelay", "0", "20"], ["stepDelay", "20", "30"], ["action", "30", "30"],
      ["wait", "30", "35"], ["stepDelay", "35", "42"], ["action", "42", "42"], ["runEnd", "42", "42"],
    ]);
    expect(result.events[2]).toMatchObject({ held: ["A"], heldCount: 1, stepIndex: 0 });
    expect(result.heldCount).toBe(0);
    expect(result.findings).toEqual([]);
    expect(JSON.stringify([profile, conditions])).toBe(before);
  });

  it("applies fixed delay to the first action but not Wait or disabled actions", () => {
    const profile = macro(step("mouseMove", "first", 999), wait("wait", 12), { ...step("mouseMove", "disabled"), enabled: false });
    profile.playback = { ...profile.playback, timingMode: "fixed", fixedStepDelayMs: 4 };
    const result = simulateMacroPreview(profile, plan(profile));
    expect(result.elapsedMs).toBe("16");
    expect(result.events.filter(event => event.kind === "stepDelay")).toHaveLength(1);
    expect(result.events.some(event => event.stepId === "disabled")).toBe(false);
  });

  it("pauses before a guard until an explicit hypothesis, after the attached delay", () => {
    const profile = macro(step("mouseMove", "first", 7));
    const result = simulateMacroPreview(profile, plan(profile, [rule("first")]));
    expect(result).toMatchObject({ status: "awaitingOutcome", elapsedMs: "7", completedRuns: 0 });
    expect(result.events.map(event => event.kind)).toEqual(["stepDelay", "condition"]);
    expect(result.scenarioUnvisitedStepIds).toEqual([]);
  });

  it.each(["match", "mismatch"] as const)("takes only the explicitly chosen %s outcome", choice => {
    const profile = macro(step("mouseMove", "first"), step("mouseMove", "next"));
    const result = simulateMacroPreview(profile, plan(profile, [rule("first")]), { guard: choice });
    expect(result.status).toBe(choice === "match" ? "complete" : "conditionStop");
    expect(result.events.filter(event => event.kind === "action")).toHaveLength(choice === "match" ? 2 : 0);
  });

  it("never turns capture failure into the configured mismatch continuation", () => {
    const profile = macro(step("mouseMove", "first"));
    const result = simulateMacroPreview(profile, plan(profile, [rule("first", { onMismatch: { kind: "continue" } })]), { guard: "captureFailure" });
    expect(result.status).toBe("captureFailure");
    expect(result.events.filter(event => event.kind === "action")).toHaveLength(0);
    expect(result.scenarioUnvisitedStepIds).toEqual([]);
  });

  it("skips the guarded action without spending its explicit Wait duration", () => {
    const profile = macro(wait("first", 900), step("mouseMove", "next", 5));
    const result = simulateMacroPreview(profile, plan(profile, [rule("first", { onMatch: { kind: "skip" } })]), { guard: "match" });
    expect(result.elapsedMs).toBe("5");
    expect(result.scenarioUnvisitedStepIds).toEqual(["first"]);
  });

  it("jumps forward, spending the guarded delay but not bypassed delays", () => {
    const profile = macro(step("mouseMove", "first", 3), wait("bypassed", 900), step("mouseMove", "last", 4));
    const result = simulateMacroPreview(profile, plan(profile, [rule("first", { onMismatch: { kind: "jump", stepId: "last" } })]), { guard: "mismatch" });
    expect(result.elapsedMs).toBe("7");
    expect(result.events.filter(event => event.kind === "action").map(event => event.stepId)).toEqual(["last"]);
    expect(result.scenarioUnvisitedStepIds).toEqual(["first", "bypassed"]);
  });

  it("distinguishes configured unreachable actions from scenario-only bypasses", () => {
    const profile = macro(step("mouseMove", "first"), step("mouseMove", "middle"), step("mouseMove", "last"));
    const outcome = { kind: "jump" as const, stepId: "last" };
    const result = simulateMacroPreview(profile, plan(profile, [rule("first", { onMatch: outcome, onMismatch: outcome })]), { guard: "match" });
    expect(result.findings.filter(item => item.code === "unreachable").map(item => item.stepId)).toEqual(["first", "middle"]);
    const alternate = simulateMacroPreview(profile, plan(profile, [rule("first", { onMismatch: outcome })]), { guard: "mismatch" });
    expect(alternate.findings.filter(item => item.code === "unreachable")).toEqual([]);
    expect(alternate.scenarioUnvisitedStepIds).toEqual(["first", "middle"]);
  });

  it("ignores a disabled visual rule without inferring or requiring its hypothesis", () => {
    const profile = macro(step("mouseMove", "first"));
    expect(simulateMacroPreview(profile, plan(profile, [rule("missing", { enabled: false })])).status).toBe("complete");
  });

  it("refuses guards while input is held, before any hypothetical capture outcome", () => {
    const profile = macro(step("keyDown", "down"), step("keyUp", "up", 4));
    const result = simulateMacroPreview(profile, plan(profile, [rule("up")]), { guard: "captureFailure" });
    expect(result).toMatchObject({ status: "heldGuardRefusal", elapsedMs: "4", held: ["A"] });
    expect(result.events[result.events.length - 1]?.description).toContain("refused");
    expect(result.findings.map(item => item.code)).toEqual(["heldGuardRefusal", "heldAtTerminal"]);
  });

  it("preserves native hold identity and carries held input between repeats", () => {
    const profile = macro(step("keyUp", "orphan"), step("keyDown", "down"));
    profile.playback.repeatCount = 2;
    const result = simulateMacroPreview(profile, plan(profile));
    expect(result.completedRuns).toBe(2);
    expect(result.events.filter(event => event.kind === "runEnd").map(event => event.heldCount)).toEqual([1, 1]);
    expect(result.findings.filter(item => item.code === "unmatchedRelease")).toHaveLength(1);
    expect(result.held).toEqual(["A"]);
    const up = step("keyUp", "up");
    if (up.type !== "keyUp") throw new Error("fixture");
    expect(simulateMacroPreview(macro(step("keyDown", "down"), { ...up, extended: true }), plan(profile)).heldCount).toBe(1);
  });

  it("flags repeated holds and releases mouse buttons regardless of coordinates", () => {
    const up = step("mouseUp", "up");
    if (up.type !== "mouseUp") throw new Error("fixture");
    const profile = macro(step("mouseDown", "down"), step("mouseDown", "again"), { ...up, x: 40, y: 50 });
    const result = simulateMacroPreview(profile, plan(profile));
    expect(result.findings.map(item => item.code)).toEqual(["repeatedHold"]);
    expect(result.heldCount).toBe(0);
  });

  it("matches Windows label-sensitive hold bookkeeping before a later visual guard", () => {
    const alias = inputKeyAlias();
    const profile = macro(step("keyDown", "down"), alias, step("keyUp", "up"), step("mouseMove", "guarded"));
    const result = simulateMacroPreview(profile, plan(profile, [rule("guarded")]), { guard: "match" });
    expect(result.status).toBe("heldGuardRefusal");
    expect(result.held).toEqual(["Alias A"]);
    expect(result.findings.some(item => item.message.includes("separate label entries"))).toBe(true);
    expect(result.events.some(event => event.kind === "action" && event.stepId === "guarded")).toBe(false);
  });

  it("caps active time after start delay and interrupts waits without claiming dispatch", () => {
    const profile = macro(wait("wait", 100));
    profile.playback = { ...profile.playback, initialDelayMs: 500, repeatCount: 3, repeatDelayMs: 10, durationMs: 120 };
    const result = simulateMacroPreview(profile, plan(profile));
    expect(result).toMatchObject({ status: "durationLimit", elapsedMs: "620", activeMs: "120", completedRuns: 1 });
    expect(result.events[result.events.length - 1]).toMatchObject({ kind: "wait", startMs: "610", endMs: "620", run: 2 });
    expect(result.events[result.events.length - 1]?.description).toContain("interrupted");
  });

  it("does not dispatch an action at the exact stop-after boundary", () => {
    const profile = macro(step("keyDown", "down", 10));
    profile.playback.durationMs = 10;
    const result = simulateMacroPreview(profile, plan(profile));
    expect(result.status).toBe("durationLimit");
    expect(result.events.some(event => event.kind === "action")).toBe(false);
    expect(result.heldCount).toBe(0);
  });

  it("interrupts between-run waits and preserves held state at terminal boundaries", () => {
    const profile = macro(step("keyDown", "down", 1));
    profile.playback = { ...profile.playback, repeatCount: 2, repeatDelayMs: 10, durationMs: 5 };
    const result = simulateMacroPreview(profile, plan(profile));
    expect(result).toMatchObject({ status: "durationLimit", activeMs: "5", completedRuns: 1, heldCount: 1 });
    expect(result.events[result.events.length - 1]?.kind).toBe("repeatDelay");
    expect(result.findings[result.findings.length - 1]?.code).toBe("heldAtTerminal");
  });

  it("bounds huge zero-time repeat counts instead of reporting completion", () => {
    const profile = macro(step("mouseMove", "first"));
    profile.playback.repeatCount = 4_294_967_295;
    const result = simulateMacroPreview(profile, plan(profile), {}, 3);
    expect(result).toMatchObject({ status: "truncated", completedRuns: 3, configuredRuns: 4_294_967_295 });
    expect(result.events).toHaveLength(6);
    expect(result.scenarioUnvisitedStepIds).toEqual([]);
  });

  it("bounds traces, findings, and held-state snapshots", () => {
    const profile = macro(...Array.from({ length: 3_000 }, (_, index) => {
      const key = step("keyDown", `down-${index}`);
      if (key.type !== "keyDown") throw new Error("fixture");
      return { ...key, vk: index, scanCode: index };
    }));
    const result = simulateMacroPreview(profile, plan(profile));
    expect(result.status).toBe("truncated");
    expect(result.events).toHaveLength(PREVIEW_MAX_EVENTS);
    expect(result.held).toHaveLength(PREVIEW_HELD_LABEL_LIMIT);
    expect(result.heldCount).toBe(PREVIEW_MAX_EVENTS);
    expect(result.events.every(event => event.held.length <= PREVIEW_HELD_LABEL_LIMIT)).toBe(true);
    const many = macro(...Array.from({ length: 3_000 }, (_, index) => step("keyUp", `up-${index}`)));
    const warnings = simulateMacroPreview(many, plan(many));
    expect(warnings.findings).toHaveLength(PREVIEW_MAX_FINDINGS);
    expect(warnings.omittedFindings).toBeGreaterThan(0);
  });

  it("retains exact integer totals above the JavaScript display range", () => {
    const profile = macro(wait("wait", Number.MAX_SAFE_INTEGER));
    profile.playback = { ...profile.playback, repeatCount: 2, initialDelayMs: Number.MAX_SAFE_INTEGER };
    expect(simulateMacroPreview(profile, plan(profile)).elapsedMs).toBe(String(BigInt(Number.MAX_SAFE_INTEGER) * 3n));
  });

  it("uses legacy repeat-count defaults and treats a zero duration as uncapped", () => {
    const profile = macro(wait("wait", 10));
    profile.playback.repeatCount = 0; profile.playback.durationMs = 0;
    expect(simulateMacroPreview(profile, plan(profile))).toMatchObject({ status: "complete", configuredRuns: 1, elapsedMs: "10" });
  });

  it("models empty runs, repeat delays, and zero-duration Wait events", () => {
    const profile = macro(); profile.playback.repeatCount = 2; profile.playback.repeatDelayMs = 3;
    expect(simulateMacroPreview(profile, plan(profile))).toMatchObject({ status: "complete", completedRuns: 2, elapsedMs: "3" });
    const zero = macro(wait("zero", 0));
    expect(simulateMacroPreview(zero, plan(zero)).events.map(event => event.kind)).toEqual(["wait", "runEnd"]);
  });

  it("rejects malformed timings, unknown behavior, duplicate identities, and over-budget inputs", () => {
    const profile = macro(step("mouseMove", "first"));
    for (const change of [{ repeatCount: -1 }, { repeatCount: 1.5 }, { initialDelayMs: Number.NaN }, { durationMs: -1 }, { timingMode: "future" }]) {
      const invalid = { ...profile, playback: { ...profile.playback, ...change } } as MacroProfile;
      expect(() => simulateMacroPreview(invalid, plan(profile))).toThrow();
    }
    expect(() => simulateMacroPreview({ ...profile, schemaVersion: 99 }, plan(profile))).toThrow(/schema/);
    expect(() => simulateMacroPreview({ ...profile, steps: [{ ...profile.steps[0], type: "future" } as unknown as InputStep] }, plan(profile))).toThrow(/Unsupported/);
    expect(() => simulateMacroPreview({ ...profile, steps: [...profile.steps, ...profile.steps] }, plan(profile))).toThrow(/identities/);
    expect(() => simulateMacroPreview({ ...profile, steps: Array(10_001).fill(profile.steps[0]) }, plan(profile))).toThrow(/at most/);
    expect(() => simulateMacroPreview(profile, plan(profile), {}, 0)).toThrow(/budget/);
    expect(() => simulateMacroPreview(profile, plan(profile), {}, 51)).toThrow(/budget/);
  });

  it("rejects stale choices, plan identity, invalid pixels, and backward/missing/disabled branches", () => {
    const profile = macro(step("mouseMove", "first"), { ...step("mouseMove", "disabled"), enabled: false });
    expect(() => simulateMacroPreview(profile, plan({ id: "other" }))).toThrow(/another/);
    expect(() => simulateMacroPreview(profile, plan(profile), { unknown: "match" })).toThrow(/stale/);
    expect(() => simulateMacroPreview(profile, plan(profile, [rule("first")]), { guard: "unknown" as HypotheticalOutcome })).toThrow(/Unsupported/);
    expect(() => simulateMacroPreview(profile, plan(profile, [rule("first", { detector: image("AAAAAA==") })]))).toThrow(/opaque/);
    for (const id of ["first", "missing", "disabled"]) expect(() => simulateMacroPreview(profile, plan(profile, [rule("first", { onMatch: { kind: "jump", stepId: id } })]))).toThrow(/later/);
    expect(() => simulateMacroPreview(profile, plan(profile, [rule("disabled")]))).toThrow(/disabled/);
  });

  it("supports Mac inspected profiles without mapping pointer coordinates or native activation", () => {
    const stored = JSON.parse(readFileSync("src-tauri/tests/fixtures/schema-v2-macos-profile.json", "utf8")) as InspectedSchemaV2MacroProfile;
    const profile = { ...stored, playback: { ...stored.playback, repeatCount: schemaV2U32(1), durationMs: null, initialDelayMs: schemaV2JsonSafeU64(0), repeatDelayMs: schemaV2JsonSafeU64(0), fixedStepDelayMs: schemaV2JsonSafeU64(40) } };
    const conditions: VisualPlan = { schemaVersion: 2, key: { platform: "macos", macroId: profile.id }, rules: [] };
    const result = simulateMacroPreview(profile, conditions);
    expect(result.status).toBe("complete");
    expect(result.events.some(event => event.description.includes("Quartz global points"))).toBe(true);
    expect(result.events.some(event => event.description.includes("not mapped"))).toBe(true);
    expect(previewStepDescription(profile.steps.find(item => item.type === "pointerMove")!)).toContain("Move pointer");
  });
});

function inputKeyAlias(): InputStep {
  const down = step("keyDown", "alias");
  if (down.type !== "keyDown") throw new Error("fixture");
  return { ...down, label: "Alias A" };
}
