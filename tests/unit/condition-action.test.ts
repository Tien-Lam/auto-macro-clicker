import { describe, expect, it } from "vitest";
import { withMatchPosition, withWait, type VisualWait } from "../../src/condition-action";
import { createEmptyMacro, createInputStep } from "../../src/macro-utils";
import { parseMacroBundleForMock, remapBundleEntry } from "../../src/macro-bundle";
import { simulateMacroPreview } from "../../src/macro-preview";
import type { InputStep, MacroProfile } from "../../src/types";
import { parseVisualPlan, storedVisualPlan, validateVisualAttachments, type VisualPlan, type VisualRule } from "../../src/visual-conditions";

const wait: VisualWait = { until: "match", timeoutMs: 1_000, intervalMs: 250, onTimeout: { kind: "stop" } };
const centre = { offsetX: 0, offsetY: 0 };
const rule: VisualRule = {
  id: "r", beforeStepId: "a", enabled: true, onMatch: { kind: "continue" }, onMismatch: { kind: "stop" },
  detector: { kind: "image", scope: { kind: "screen" }, reference: { width: 1, height: 1, rgbaBase64: "AQID/w==" }, thresholdPercent: 95 },
};
function plan(item: unknown, platform = "windows"): VisualPlan {
  return parseVisualPlan({ schemaVersion: 2, key: { platform, macroId: "m" }, rules: [item] });
}
function step(type: InputStep["type"], id: string, change = {}): InputStep {
  return { ...createInputStep(type), id, delayMs: 0, ...change } as InputStep;
}
function macro(...steps: InputStep[]): MacroProfile { return { ...createEmptyMacro("Wait"), id: "m", steps }; }

describe("waiting and the matched place", () => {
  it("stores the new fields only when they are set", () => {
    expect(storedVisualPlan(plan(rule))).toMatchObject({ schemaVersion: 1 });
    expect(Object.keys(plan(rule).rules[0])).not.toEqual(expect.arrayContaining(["wait"]));
    for (const changed of [withWait(rule, wait), withMatchPosition(rule, centre), withMatchPosition(withWait(rule, wait), centre)]) {
      const stored = storedVisualPlan(plan(changed));
      expect(stored).toEqual({ schemaVersion: 2, key: { platform: "windows", macroId: "m" }, rules: [changed] });
      expect(() => parseVisualPlan({ ...(stored as object), schemaVersion: 1 })).toThrow();
    }
  });

  it("refuses combinations that would be ignored or have no place", () => {
    const go = { kind: "continue" }; const stop = { kind: "stop" };
    for (const change of [
      { wait: undefined }, { wait: null }, { matchPosition: null },
      { wait: { ...wait, timeoutMs: 0 } }, { wait: { ...wait, timeoutMs: 86_400_001 } }, { wait: { ...wait, intervalMs: 49 } },
      { wait: { ...wait, until: "later" } }, { wait: { ...wait, future: true } },
      { wait, onMismatch: { kind: "skip" } }, { wait: { ...wait, until: "noMatch" } },
      { matchPosition: { offsetX: 0 } }, { matchPosition: { offsetX: 0, offsetY: 32_768 } }, { matchPosition: { offsetX: 0.5, offsetY: 0 } },
      { matchPosition: centre, detector: { kind: "chance", percent: 50 } }, { matchPosition: centre, onMatch: stop }, { matchPosition: centre, onMismatch: go },
      { matchPosition: centre, wait: { ...wait, onTimeout: go } }, { matchPosition: centre, wait: { ...wait, until: "noMatch" }, onMatch: stop, onMismatch: go },
    ]) expect(() => plan({ ...rule, ...change }), JSON.stringify(change)).toThrow();
    expect(() => plan(withMatchPosition(rule, centre), "macos")).toThrow(/Windows only/);
    expect(() => plan(withWait(rule, wait), "macos")).not.toThrow();
  });

  it("only produces valid rules when settings are switched", () => {
    const gone = withWait(withMatchPosition({ ...rule, onMismatch: { kind: "continue" } }, centre), { ...wait, until: "noMatch" });
    expect(gone).toMatchObject({ onMatch: { kind: "stop" }, onMismatch: { kind: "continue" } });
    expect(gone).not.toHaveProperty("matchPosition");
    for (const next of [gone, withWait(gone, wait), withWait(gone, null), withMatchPosition(withWait(rule, { ...wait, onTimeout: { kind: "continue" } }), centre), withMatchPosition(withMatchPosition(rule, centre), null)]) expect(() => plan(next)).not.toThrow();
    expect(withWait(gone, wait)).toMatchObject({ onMatch: { kind: "continue" }, onMismatch: { kind: "stop" } });
  });

  it("allows the matched place only on steps that start at the pointer, and time-out branches only forward", () => {
    const at = plan(withMatchPosition(rule, centre));
    for (const type of ["mouseDown", "mouseMove", "wheel"] as const) expect(() => validateVisualAttachments(at, [step(type, "a")])).not.toThrow();
    for (const type of ["mouseUp", "keyDown", "wait"] as const) expect(() => validateVisualAttachments(at, [step(type, "a")])).toThrow(/matched place/);
    const late = plan(withWait(rule, { ...wait, onTimeout: { kind: "jump", stepId: "b" } }));
    expect(() => validateVisualAttachments(late, [step("wait", "a"), step("wait", "b")])).not.toThrow();
    expect(() => validateVisualAttachments(late, [step("wait", "b"), step("wait", "a")])).toThrow(/later/);
  });

  it("remaps a time-out branch in a bundle copy", async () => {
    const profile = macro(step("mouseDown", "a"), step("mouseUp", "b"));
    const waiting = plan(withMatchPosition(withWait(rule, { ...wait, onTimeout: { kind: "jump", stepId: "b" } }), centre));
    const bundle = await parseMacroBundleForMock(JSON.stringify({ format: "auto-macro-clicker-bundle", bundleVersion: 1, entries: [{ entryId: "one", macro: profile, visualConditions: waiting }] }));
    const copy = remapBundleEntry(bundle.entries[0]);
    expect(copy.visualConditions.rules[0]).toMatchObject({ matchPosition: centre, wait: { ...wait, onTimeout: { kind: "jump", stepId: copy.macro.steps[1].id } } });
  });
});

describe("preview of waiting and the matched place", () => {
  const profile = macro(step("mouseDown", "a", { x: 11, y: 12 }), step("mouseMove", "move", { x: 21, y: 22 }), step("mouseUp", "up", { x: 31, y: 32 }), step("mouseMove", "after", { x: 41, y: 42 }));
  const waiting = withMatchPosition(withWait(rule, wait), { offsetX: 5, offsetY: -3 });

  it("shows the changed position until the button is released", () => {
    const result = simulateMacroPreview(profile, plan(waiting), { r: "match" });
    const actions = result.events.filter((event) => event.kind === "action").map((event) => event.description);
    expect(actions.slice(0, 3).every((text) => text.includes("matched place, 5, -3 pixels") && !/\b[123][12]\b/.test(text))).toBe(true);
    expect(actions[3]).toContain("41, 42");
    expect(result.events[0].description).toContain("after waiting up to 1000 ms");
    expect(result.activeMs).toBe("0");
  });

  it("counts a full time-out, takes its outcome, and respects the macro time limit", () => {
    const skip = plan(withWait(rule, { ...wait, onTimeout: { kind: "skip" } }));
    const result = simulateMacroPreview(profile, skip, { r: "timeout" });
    expect(result.activeMs).toBe("1000");
    expect(result.events.slice(0, 2).map((event) => event.kind)).toEqual(["conditionWait", "condition"]);
    expect(result.scenarioUnvisitedStepIds).toEqual(["a"]);
    const limited = { ...profile, playback: { ...profile.playback, durationMs: 400 } };
    expect(simulateMacroPreview(limited, skip, { r: "timeout" })).toMatchObject({ status: "durationLimit", activeMs: "400" });
  });

  it("refuses an answer that the wait never ends on", () => {
    expect(() => simulateMacroPreview(profile, plan(waiting), { r: "mismatch" })).toThrow(/stale/);
    expect(() => simulateMacroPreview(profile, plan(rule), { r: "timeout" })).toThrow(/stale/);
  });
});
