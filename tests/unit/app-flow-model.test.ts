import { describe, expect, it } from "vitest";
import { copySteps, deleteSteps, flowProblems, flowRows, groupRecordedSteps, isWholeRange, jumpTargets, moveStep } from "../../src/app/flow-model";
import { createLoopEnd } from "../../src/flow-steps";
import { createEmptyMacro, createInputStep } from "../../src/macro-utils";
import type { InputStep } from "../../src/types";
import type { VisualOutcome, VisualPlan, VisualRule } from "../../src/visual-conditions";

const step = (type: Exclude<InputStep["type"], "loopEnd">, id: string, change: Record<string, unknown> = {}) => ({ ...createInputStep(type), delayMs: 0, ...change, id }) as InputStep;
const wait = (id: string, change: Record<string, unknown> = {}) => step("wait", id, change);
const loop = (id: string) => [step("loopStart", id, { count: 2 }), { ...createLoopEnd(), id: `${id}-end` } as InputStep] as const;
const key = (type: "keyDown" | "keyUp", vk: number, label: string, id = `${type}-${label}`) => step(type, id, { vk, label, scanCode: 1, extended: false });
const press = (character: string, at = 0) => [key("keyDown", character.charCodeAt(0), character, `d${at}`), key("keyUp", character.charCodeAt(0), character, `u${at}`)];
const check = (beforeStepId: string, onMatch: VisualOutcome, onMismatch: VisualOutcome = { kind: "stop" }): VisualRule =>
  ({ id: `check-${beforeStepId}`, beforeStepId, enabled: true, detector: { kind: "chance", percent: 50 }, onMatch, onMismatch });
const plan = (...rules: VisualRule[]): VisualPlan => ({ schemaVersion: 2, key: { platform: "windows", macroId: "macro" }, rules });
const ids = (steps: readonly { id: string }[] | null) => steps?.map(({ id }) => id);
const titles = (steps: InputStep[]) => groupRecordedSteps(steps).map(({ title, start, end }) => [title, start, end]);
const playback = createEmptyMacro("").playback;
const problems = (steps: InputStep[], ...rules: VisualRule[]) => flowProblems({ ...createEmptyMacro("Macro"), id: "macro", steps }, plan(...rules));

describe("recorded steps read as what the user did", () => {
  const down = (id: string, x = 10) => step("mouseDown", id, { x, y: 10, button: "left" });
  const up = (id: string, x = 10) => step("mouseUp", id, { x, y: 10, button: "left" });
  const move = (id: string, x = 10) => step("mouseMove", id, { x, y: 10 });

  it("joins clicks, double-clicks, drags and pointer paths", () => {
    expect(titles([down("a"), up("b")])).toEqual([["Click", 0, 1]]);
    expect(titles([down("a"), up("b"), down("c"), up("d")])).toEqual([["Double-click", 0, 3]]);
    expect(titles([down("a"), move("b", 50), up("c", 90)])).toEqual([["Drag", 0, 2]]);
    expect(titles([move("a"), move("b", 40)])).toEqual([["Move the pointer", 0, 1]]);
  });
  it("joins typed letters and shortcuts", () => {
    expect(titles([...press("H", 1), ...press("I", 2)])).toEqual([["Type “hi”", 0, 3]]);
    expect(titles([key("keyDown", 0x11, "Ctrl"), key("keyDown", 67, "C"), key("keyUp", 67, "C"), key("keyUp", 0x11, "Ctrl")])).toEqual([["Press Ctrl+C", 0, 3]]);
  });
  it("never hides a check, a step that is off or a key that stays down", () => {
    const click = [down("a"), up("b")];
    expect(groupRecordedSteps(click, (id) => id === "b")).toEqual([]);
    expect(groupRecordedSteps([click[0], { ...click[1], enabled: false }])).toEqual([]);
    expect(groupRecordedSteps([key("keyDown", 65, "A")])).toEqual([]);
    expect(groupRecordedSteps(click, () => false, (id) => id === "a")).toEqual([]);
  });
});

describe("rows of the flow", () => {
  const [start, end] = loop("loop");
  it("puts brackets around repeats and folds them", () => {
    const steps = [start, wait("inside"), end, wait("after")];
    const rows = flowRows(steps, { playback });
    expect(rows.filter(({ kind }) => kind === "step").map(({ rails }) => rails)).toEqual([["top"], [""], ["bottom"], []]);
    const folded = flowRows(steps, { playback, folded: new Set(["loop"]) }).filter((row) => row.kind === "step");
    expect(folded).toMatchObject([{ at: 0, end: 2, foldedSteps: 1, rails: ["both"] }, { at: 3 }]);
  });
  it("draws a track from a check to where it leads", () => {
    const rows = flowRows([wait("a"), wait("b"), wait("c")], { playback, rules: [check("a", { kind: "continue" }, { kind: "jump", stepId: "c" })] });
    expect(rows.filter(({ lanes }) => lanes[0]).map(({ key: name, lanes }) => [name, lanes[0]])).toEqual([
      ["check-a", "start"], ["step-a", "middle"], ["gap-b", "middle"], ["step-b", "middle"], ["gap-c", "end"],
    ]);
  });
});

describe("changing steps", () => {
  const [start, end] = loop("loop");
  it("removes both ends of a repeat and keeps what is inside", () => {
    const change = deleteSteps([start, wait("inside"), end], plan(), new Set(["loop"]));
    expect(ids(change.steps)).toEqual(["inside"]);
    expect(change.message).toBe("Repeat removed, its steps are kept");
  });
  it("sends a jump to the next step that is left, and says so", () => {
    const change = deleteSteps([wait("a"), wait("b"), wait("c")], plan(check("a", { kind: "jump", stepId: "b" })), new Set(["b"]));
    expect(change.plan.rules[0].onMatch).toEqual({ kind: "jump", stepId: "c" });
    expect(change.message).toBe("Step deleted. Step 1 now jumps to step 2");
  });
  it("keeps Start off when a jump has nowhere left to go", () => {
    const change = deleteSteps([wait("a"), wait("b")], plan(check("a", { kind: "jump", stepId: "b" })), new Set(["b"]));
    expect(change.message).toContain("has nowhere to jump to");
    expect(problems(change.steps, ...change.plan.rules).some(({ blocking }) => blocking)).toBe(true);
  });
  it("removes the check of a deleted step and says so", () => {
    const change = deleteSteps([wait("a"), wait("b")], plan(check("a", { kind: "continue" })), new Set(["a"]));
    expect(change.plan.rules).toEqual([]);
    expect(change.message).toBe("Step deleted. The check for 50% chance went with it");
    expect(change.focusId).toBe("b");
  });
  it("moves a repeat as a whole and changes nothing when it stays in place", () => {
    const steps = [start, wait("inside"), end, wait("after")];
    expect(ids(moveStep(steps, [], "loop-end", 4))).toEqual(["after", "loop", "inside", "loop-end"]);
    expect(moveStep(steps, [], "loop", 2)).toBeNull();
    expect(ids(moveStep(steps, [], "after", 0))).toEqual(["after", "loop", "inside", "loop-end"]);
  });
  it("copies steps in order with new ids", () => {
    const copies = copySteps([wait("a"), wait("b", { durationMs: 7 }), wait("c")], new Set(["c", "b"]));
    expect(copies.map((item) => item.type === "wait" && item.durationMs)[0]).toBe(7);
    expect(copies.some(({ id }) => ["b", "c"].includes(id))).toBe(false);
  });
  it("knows which steps can be repeated together", () => {
    const steps = [start, wait("inside"), end, wait("after")];
    expect(isWholeRange(steps, new Set(["loop", "inside", "loop-end"]))).toBe(true);
    expect(isWholeRange(steps, new Set(["loop", "inside"]))).toBe(false);
    expect(isWholeRange(steps, new Set(["inside", "after"]))).toBe(false);
  });
});

describe("problems in plain words", () => {
  const [start, end] = loop("loop");
  it("lets a check jump only forward and not into a repeat", () => {
    expect(ids(jumpTargets([wait("a"), start, wait("inside"), end, wait("off", { enabled: false }), wait("b")], 0))).toEqual(["loop", "b"]);
  });
  it("names the step, the answer and what is wrong with it", () => {
    expect(problems([wait("a"), wait("b")], check("b", { kind: "jump", stepId: "a" }))).toMatchObject([
      { message: "Step 2: “Yes” leads to step 1, which it cannot reach. Choose another way.", blocking: true, at: { stepId: "b", part: "check" } },
    ]);
    expect(problems([wait("a")], check("a", { kind: "exitLoop" }))[0].message).toBe("Step 1: “Yes” leaves a repeat, but no repeat is around it. Choose another way.");
  });
  it("finds checks without a step, on a step that is off, and without a value", () => {
    expect(problems([wait("a")], check("gone", { kind: "continue" }))).toMatchObject([{ orphanRuleId: "check-gone", blocking: true }]);
    expect(problems([wait("a", { enabled: false }), wait("b")], check("a", { kind: "continue" }))[0].message).toContain("the step is off but its check is on");
    const counter: VisualRule = { ...check("a", { kind: "continue" }), detector: { kind: "variable", name: "counter", comparison: "equal", value: 1 } };
    expect(problems([wait("a")], counter)[0].message).toBe("Step 1: nothing remembers a value called “counter”.");
  });
  it("warns about a key that stays down without keeping Start off", () => {
    expect(problems([key("keyDown", 65, "A")])).toMatchObject([{ blocking: false, message: expect.stringContaining("still held down at the end") }]);
  });
  it("finds nothing wrong with a plain macro", () => {
    expect(problems([start, wait("inside"), end], check("inside", { kind: "exitLoop" }, { kind: "continue" }))).toEqual([]);
  });
});
