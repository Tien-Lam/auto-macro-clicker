import { describe, expect, it } from "vitest";
import { conditionOutcomes, withMatchPosition, withWait } from "../../src/condition-action";
import { changeVariable, enabledLoops, loopPlaces, loopProblem, syncLoopEnabled, withLoopPartners, wrapInLoop } from "../../src/flow-steps";
import { parseMacroBundleForMock, remapBundleEntry } from "../../src/macro-bundle";
import { analyzeMacroDiagnostics } from "../../src/macro-diagnostics";
import { PREVIEW_MAX_EVENTS, simulateMacroPreview, type HypotheticalOutcome } from "../../src/macro-preview";
import { createEmptyMacro, createInputStep, moveSelectedInputSteps, normalizeImportedMacro, stepTitle, validateInputStep } from "../../src/macro-utils";
import { duplicateSelectedInputSteps } from "../../src/timeline-editing";
import { parseVisualPlan, storedVisualPlan, validateVisualAttachments, type VisualOutcome, type VisualPlan, type VisualRule } from "../../src/visual-conditions";
import type { InputStep, MacroProfile, VariableChange } from "../../src/types";

const base = (id: string) => ({ id, enabled: true, delayMs: 0 });
/** `3(` starts a loop, `)` ends it, `n+1` and `n=1` change a variable, and anything else moves the pointer. */
function steps(text: string): InputStep[] {
  const used = new Map<string, number>();
  return text.split(" ").map((word): InputStep => {
    const count = (used.get(word) ?? 0) + 1;
    used.set(word, count);
    const common = base(count === 1 ? word : `${word}${count}`);
    if (word.endsWith("(")) return { ...common, type: "loopStart", count: Number(word.slice(0, -1)) };
    if (word === ")") return { ...common, type: "loopEnd" };
    const change = /^(\w+)([+=])(-?\d+)$/.exec(word);
    if (change) return { ...common, type: "setVariable", name: change[1], change: change[2] === "+" ? { kind: "add", amount: Number(change[3]) } : { kind: "set", value: Number(change[3]) } };
    return { ...common, type: "mouseMove", x: 0, y: 0 };
  });
}
const macro = (text: string, change: Partial<MacroProfile["playback"]> = {}): MacroProfile => {
  const empty = createEmptyMacro("Loops");
  return { ...empty, id: "m", steps: steps(text), playback: { ...empty.playback, ...change } };
};
const rule = (before: string, comparison: string, value: number, onMatch: VisualOutcome, onMismatch: VisualOutcome = { kind: "continue" }) =>
  ({ id: `r-${before}`, beforeStepId: before, enabled: true, detector: { kind: "variable", name: "n", comparison, value }, onMatch, onMismatch }) as VisualRule;
const bar = (before: string): VisualRule => ({ id: `r-${before}`, beforeStepId: before, enabled: true, storeAs: "n", onMatch: { kind: "continue" }, onMismatch: { kind: "continue" },
  detector: { kind: "bar", scope: { kind: "region", rect: { x: 0, y: 0, width: 9, height: 9 } }, direction: "right", color: "#ff0000", tolerance: 0, comparison: "atLeast", percent: 50 } });
const plan = (...rules: VisualRule[]): VisualPlan => ({ schemaVersion: 2, key: { platform: "windows", macroId: "m" }, rules });
function preview(profile: MacroProfile, rules: VisualRule[] = [], choices: Record<string, HypotheticalOutcome> = {}) {
  const result = simulateMacroPreview(profile, plan(...rules), choices);
  return { ...result, moves: result.events.filter((event) => event.kind === "action").map((event) => event.stepId).join(" ") };
}

describe("loops", () => {
  it("pairs whole loops only, and positions them among the enabled steps", () => {
    const nested = steps("a 2( b 3( c ) ) 4( )");
    expect(enabledLoops(nested)).toEqual([{ start: 3, end: 5, count: 3 }, { start: 1, end: 6, count: 2 }, { start: 7, end: 8, count: 4 }]);
    expect(loopPlaces(nested).map(({ depth }) => depth)).toEqual([0, 0, 1, 1, 2, 1, 0, 0, 0]);
    nested[0].enabled = false; nested[3].enabled = false;
    expect(enabledLoops(nested)[0]).toEqual({ start: 0, end: 4, count: 2 });
    for (const broken of ["2(", ")", ") 2(", "2( 2( )"]) expect(loopProblem(steps(broken)), broken).not.toBeNull();
  });

  it("edits a loop as a whole", () => {
    const looped = steps("a 2( b ) c");
    expect([...withLoopPartners(looped, new Set(["2(", "c"]))].sort()).toEqual([")", "2(", "c"]);
    expect(withLoopPartners(looped, new Set(["b"]))).toEqual(new Set(["b"]));
    const off = syncLoopEnabled(looped.map((step) => step.id === ")" ? { ...step, enabled: false } : step), ")");
    expect(off.map((step) => step.enabled)).toEqual([true, false, true, false, true]);
    const start = createInputStep("loopStart");
    expect(wrapInLoop(looped, [1, 2, 3], start).map((step) => step.type)).toEqual(["mouseMove", "loopStart", "loopStart", "mouseMove", "loopEnd", "loopEnd", "mouseMove"]);
    expect(() => wrapInLoop(looped, [2, 3], start)).toThrow("one end of a loop");
    expect(() => wrapInLoop(looped, [0, 2], start)).toThrow("contiguous");
    expect(() => duplicateSelectedInputSteps(looped, new Set([")"]))).toThrow("one end of a loop");
    expect(loopProblem(duplicateSelectedInputSteps(looped, new Set(["2(", "b", ")"])).steps)).toBeNull();
    // Moving the start past the end would turn the loop inside out.
    expect(loopProblem(moveSelectedInputSteps(moveSelectedInputSteps(looped, new Set(["2("]), "down"), new Set(["2("]), "down"))).not.toBeNull();
  });

  it("warns about input that is still held when the loop goes back", () => {
    const profile = macro("3( a )");
    profile.steps[1] = { ...createInputStep("keyDown"), id: "a" };
    profile.steps.push({ ...createInputStep("keyUp"), id: "up" });
    expect(analyzeMacroDiagnostics(profile).findings).toMatchObject([{ code: "repeated-hold", stepIndex: 1 }]);
    profile.steps = [{ ...base("outer"), type: "loopStart", count: 2 }, ...profile.steps.slice(0, 3), { ...base("outer-end"), type: "loopEnd" }, profile.steps[3]];
    expect(analyzeMacroDiagnostics(profile).findings).toHaveLength(1);
  });

  it("counts every pass in the duration", () => {
    const profile = macro("5( a 3( b ) )");
    profile.steps[1].delayMs = 10; profile.steps[3].delayMs = 100; profile.steps[4].delayMs = 1;
    // Outer 5 x (10 + 3 x (100 + 1) + 2 inner pauses) + 4 outer pauses.
    expect(analyzeMacroDiagnostics(profile).duration.perRunMs).toBe(5 * (10 + 303 + 2) + 4);
    expect(preview(profile).elapsedMs).toBe(String(5 * (10 + 303 + 2) + 4));
    const fixed = macro("5( n+1 a )", { timingMode: "fixed", fixedStepDelayMs: 7 });
    expect(analyzeMacroDiagnostics(fixed).duration.perRunMs).toBe(5 * 7 + 4);
    expect(preview(fixed).elapsedMs).toBe(String(5 * 7 + 4));
    fixed.steps[0].enabled = false;
    expect(analyzeMacroDiagnostics(fixed)).toMatchObject({ findings: [{ code: "loop", stepIndex: 3 }], duration: { perRunMs: 7 } });
  });
});

describe("the preview", () => {
  it("repeats loops and works out conditions on variables", () => {
    expect(preview(macro("a 2( b 3( c ) ) d")).moves).toBe("a b c c c b c c c d");
    const until = rule(")", "atLeast", 2, { kind: "exitLoop" });
    expect(preview(macro("2( n=0 9( a n+1 ) b )"), [until])).toMatchObject({ status: "complete", moves: "a a b a a b" });
    expect(preview(macro("n=1 3( a ) b"), [rule("3(", "equal", 1, { kind: "skip" })]).moves).toBe("b");
    expect(preview(macro("n=1 3( a ) b"), [rule(")", "equal", 1, { kind: "skip" })]).moves).toBe("a b");
    expect(preview(macro("n=0 3( n+1 a b ) c"), [rule("a", "equal", 2, { kind: "jump", stepId: ")" })]).moves).toBe("a b a b c");
    // Values carry over between runs.
    expect(preview(macro("n+1 a", { repeatCount: 9 }), [rule("a", "above", 2, { kind: "stop" })])).toMatchObject({ status: "conditionStop", moves: "a a" });
  });

  it("forgets a moved press that an earlier step of the next pass releases", () => {
    const profile = macro("2( x )");
    const mouse = (id: string, type: "mouseDown" | "mouseUp"): InputStep => ({ ...base(id), type, button: "left", x: 1, y: 1 });
    profile.steps.splice(1, 1, mouse("up", "mouseUp"), ...steps("move"), mouse("down", "mouseDown"));
    profile.steps.push(mouse("last", "mouseUp"));
    const place: VisualRule = { ...bar("down"), matchPosition: { offsetX: 0, offsetY: 0 }, onMismatch: { kind: "stop" } };
    const result = preview(profile, [place], { "r-down": "match" });
    const moved = result.events.filter((event) => event.kind === "action").map((event) => `${event.stepId}${event.description.includes("not at its stored") ? "*" : ""}`);
    expect(moved.join(" ")).toBe("up move down* up* move down* last*");
    // A press before the loop keeps its place for the whole double-click.
    profile.steps = [mouse("down", "mouseDown"), ...steps("2( n+1 )"), mouse("up", "mouseUp"), mouse("down2", "mouseDown"), mouse("up2", "mouseUp")];
    const both = preview(profile, [place], { "r-down": "match" }).events.filter((event) => event.kind === "action");
    expect(both.map((event) => event.description.includes("not at its stored"))).toEqual([true, true, true, true]);
  });

  it("asks for an outcome only when a value comes from the screen", () => {
    const rules = [bar("a"), rule("b", "below", 40, { kind: "exitLoop" })];
    const profile = macro("9( a b ) c");
    expect(preview(profile, rules, { "r-a": "match" }).status).toBe("awaitingOutcome");
    expect(preview(profile, rules, { "r-a": "match", "r-b": "match" }).moves).toBe("a c");
  });

  it("shows where playback would stop with an error", () => {
    expect(preview(macro("a n=1"), [rule("a", "equal", 1, { kind: "continue" })])).toMatchObject({ status: "variableError", moves: "" });
    const text = macro("n+1 a");
    text.steps.unshift({ ...base("text"), type: "setVariable", name: "n", change: { kind: "set", value: "1" } });
    expect(preview(text)).toMatchObject({ status: "variableError", moves: "" });
  });

  it("stays within its limits in an empty or huge loop", () => {
    for (const text of ["1000000( )", "1000000( 1000000( n+1 ) )"]) {
      const result = preview(macro(text));
      expect(result.status).toBe("truncated");
      expect(result.events.length).toBeLessThanOrEqual(PREVIEW_MAX_EVENTS);
    }
    expect(preview(macro("1000000( )", { durationMs: 5 })).status).toBe("durationLimit");
  });

  it("knows which steps loops and branches can reach", () => {
    const always = rule("a", "equal", 1, { kind: "exitLoop" }, { kind: "exitLoop" });
    const unreachable = (profile: MacroProfile, rules: VisualRule[]) => preview(profile, rules).findings.filter(({ code }) => code === "unreachable").map(({ stepId }) => stepId);
    expect(unreachable(macro("n=1 2( a b ) c"), [always])).toEqual(["a", "b", ")"]);
    expect(unreachable(macro("n=1 2( a b ) c"), [])).toEqual([]);
  });
});

describe("variables", () => {
  it("counts from zero without rounding drift", () => {
    let value: number | string | undefined;
    for (let index = 0; index < 10; index++) {
      const changed = changeVariable(value, { kind: "add", amount: 0.1 });
      value = "value" in changed ? changed.value : undefined;
    }
    expect(value).toBe(1);
    expect(changeVariable("1", { kind: "add", amount: 1 })).toHaveProperty("problem");
    expect(changeVariable(1e9, { kind: "add", amount: 1 })).toHaveProperty("problem");
  });

  it("refuses names, values and counts that the backend refuses", () => {
    const set = (name: string, change: unknown) => validateInputStep({ ...base("a"), type: "setVariable", name, change: change as VariableChange });
    expect(set("lives left", { kind: "set", value: "5" })).toBeNull();
    expect(set("n", { kind: "add", amount: -0.25 })).toBeNull();
    for (const name of ["", " n", "n ", "a\nb", "x".repeat(41)]) expect(set(name, { kind: "add", amount: 1 }), name).not.toBeNull();
    for (const change of [null, { kind: "set" }, { kind: "set", value: null }, { kind: "set", value: 1e-7 }, { kind: "set", value: 1e9 + 1 }, { kind: "set", value: NaN }, { kind: "set", value: "\u0000" }, { kind: "add", amount: "1" }, { kind: "add", amount: 1, value: 1 }, { kind: "run", value: 1 }]) {
      expect(set("n", change), JSON.stringify(change)).not.toBeNull();
    }
    for (const count of [0, 1.5, 1_000_001, NaN]) expect(validateInputStep({ ...base("a"), type: "loopStart", count }), String(count)).not.toBeNull();
  });
});

describe("saved forms", () => {
  it("imports loops and variables unchanged, and refuses broken ones", () => {
    const profile = macro("2( n+1 n=5 )");
    const withoutIds = (items: InputStep[]) => items.map(({ id: _, ...step }) => step);
    const imported = normalizeImportedMacro(structuredClone(profile));
    expect(withoutIds(imported.steps)).toEqual(withoutIds(profile.steps));
    expect(imported.steps.map(stepTitle)).toEqual(["Repeat 2 times", "Change n", "Set n", "End of loop"]);
    expect(() => normalizeImportedMacro({ ...profile, steps: profile.steps.slice(1) })).toThrow("ends a loop");
    expect(() => normalizeImportedMacro({ ...profile, steps: [{ ...profile.steps[1], future: 1 }] })).toThrow("unsupported field");
  });

  it("writes version 2 only when a condition uses the new behaviour, and only for Windows", () => {
    const image: VisualRule = { ...bar("a"), detector: { kind: "image", scope: { kind: "screen" }, reference: { width: 1, height: 1, rgbaBase64: "AQID/w==" }, thresholdPercent: 95 } };
    delete image.storeAs;
    expect(storedVisualPlan(plan(image))).toMatchObject({ schemaVersion: 1 });
    const leaves = { ...image, onMismatch: { kind: "exitLoop" as const } };
    expect(storedVisualPlan(plan(leaves))).toMatchObject({ schemaVersion: 2 });
    const skips = { ...image, onMismatch: { kind: "skipClick" as const } };
    expect(storedVisualPlan(plan(skips))).toMatchObject({ schemaVersion: 2 });
    const old = storedVisualPlan(plan(image)) as { rules: object[] };
    for (const kind of ["exitLoop", "skipClick"]) expect(() => parseVisualPlan({ ...old, rules: [{ ...old.rules[0], onMismatch: { kind } }] })).toThrow();
    for (const item of [leaves, skips, bar("a"), rule("a", "equal", 1, { kind: "stop" })]) {
      expect(parseVisualPlan(plan(item)).rules).toEqual([item]);
      expect(() => parseVisualPlan({ ...plan(item), key: { platform: "macos", macroId: "m" } })).toThrow("Windows only");
    }
    expect(() => parseVisualPlan(plan({ ...image, storeAs: "n" }))).toThrow("reads nothing");
    expect(() => parseVisualPlan(plan(withWait(rule("a", "equal", 1, { kind: "continue" }), { until: "match", timeoutMs: 1000, intervalMs: 50, onTimeout: { kind: "stop" } })))).toThrow("cannot change while");
    // Changing the wait or the place keeps the variable.
    expect(withMatchPosition(withWait(bar("a"), null), { offsetX: 0, offsetY: 0 }).storeAs).toBe("n");
  });

  it("refuses branches into a loop, leaving without a loop and unset variables", () => {
    const list = steps("a n=1 2( b 2( c ) ) d");
    const check = (before: string, onMatch: VisualOutcome) => () => validateVisualAttachments(plan(rule(before, "equal", 1, onMatch)), list);
    for (const [before, stepId, allowed] of [["a", "2(", true], ["a", "b", false], ["a", ")2", false], ["2(", "b", false], ["b", "2(2", true], ["b", "c", false], ["b", ")2", true], ["c", ")", true], ["c", "d", true]] as const) {
      const run = check(before, { kind: "jump", stepId });
      if (allowed) expect(run, `${before} to ${stepId}`).not.toThrow(); else expect(run, `${before} to ${stepId}`).toThrow("into a loop");
    }
    for (const [before, allowed] of [["a", false], ["2(", false], ["b", true], [")2", true], ["d", false]] as const) {
      const run = check(before, { kind: "exitLoop" });
      if (allowed) expect(run, before).not.toThrow(); else expect(run, before).toThrow("inside a loop");
    }
    expect(() => validateVisualAttachments(plan(rule("a", "equal", 1, { kind: "stop" })), steps("a"))).toThrow("nothing sets it");
  });

  it("keeps loops and their conditions together in a bundle copy", async () => {
    const profile = macro("2( n+1 a )");
    profile.steps[1] = { ...base("half"), type: "setVariable", name: "n", change: { kind: "add", amount: 0.5 } };
    const raw = JSON.stringify({ format: "auto-macro-clicker-bundle", bundleVersion: 1, entries: [{ entryId: "e", macro: profile, visualConditions: plan(rule(")", "equal", 1, { kind: "exitLoop" })) }] });
    const bundle = await parseMacroBundleForMock(raw);
    const copy = remapBundleEntry(bundle.entries[0]);
    expect(() => validateVisualAttachments(copy.visualConditions, [...copy.macro.steps])).not.toThrow();
    expect(conditionOutcomes(copy.visualConditions.rules[0])[0]).toEqual({ kind: "exitLoop" });
    await expect(parseMacroBundleForMock(raw.replace('"type":"loopEnd"', '"type":"wait","durationMs":0'))).rejects.toThrow("has no end");
  });
});
