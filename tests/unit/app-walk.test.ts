import { describe, expect, it } from "vitest";
import { walkMoves } from "../../src/app/walk";
import { createLoopEnd } from "../../src/flow-steps";
import { simulateMacroPreview } from "../../src/macro-preview";
import { createEmptyMacro, createInputStep } from "../../src/macro-utils";
import type { InputStep, RunEnded } from "../../src/types";
import type { VisualRule } from "../../src/visual-conditions";
import endedFixture from "../../src-tauri/tests/fixtures/ipc-run-ended-contract.json";

const wait = (id: string): InputStep => ({ ...createInputStep("wait"), id });
function walk(steps: InputStep[], rules: VisualRule[], choices: Record<string, "match" | "mismatch">) {
  const macro = { ...createEmptyMacro("Walk"), id: "walk", steps };
  const preview = simulateMacroPreview(macro, { schemaVersion: 2, key: { platform: "windows", macroId: "walk" }, rules }, choices, 1);
  return walkMoves(preview, steps, rules, choices);
}

describe("walking through a macro", () => {
  it("goes around a repeat and counts the passes", () => {
    const steps: InputStep[] = [{ ...createInputStep("loopStart"), id: "start", count: 2 } as InputStep, wait("inside"), { ...createLoopEnd(), id: "end" }, wait("after")];
    const moves = walk(steps, [], {});
    expect(moves.map(({ stepId }) => stepId)).toEqual(["start", "inside", "end", "inside", "end", "after"]);
    expect(moves.map(({ passes }) => passes[0]?.pass)).toEqual([undefined, 1, 1, 2, 2, undefined]);
  });
  it("follows the answer that the user picks for a check", () => {
    const rule: VisualRule = { id: "rule", beforeStepId: "a", enabled: true, detector: { kind: "chance", percent: 50 }, onMatch: { kind: "continue" }, onMismatch: { kind: "jump", stepId: "c" } };
    const steps = [wait("a"), wait("b"), wait("c")];
    expect(walk(steps, [rule], { rule: "match" }).map(({ stepId, part }) => `${part} ${stepId}`)).toEqual(["check a", "step a", "step b", "step c"]);
    const other = walk(steps, [rule], { rule: "mismatch" });
    expect(other.map(({ stepId, part }) => `${part} ${stepId}`)).toEqual(["check a", "step c"]);
    expect(other[0].text).toBe("Give it a 50% chance. No: jump to step 3.");
  });
  it("shows a recorded pointer path as one move", () => {
    const move = (id: string): InputStep => ({ ...createInputStep("mouseMove"), id });
    expect(walk([move("a"), move("b"), wait("c")], [], {}).map(({ stepId }) => stepId)).toEqual(["b", "c"]);
  });
});

it("reads the report that the engine sends when a run is over", () => {
  const ended = endedFixture as RunEnded;
  expect(Object.keys(ended).sort()).toEqual(["error", "inputsReleased", "outcome", "progress"]);
  expect(ended).toMatchObject({ outcome: "stoppedByCheck", inputsReleased: true });
  expect(ended.progress.events[0]).toEqual({ kind: "check", stepId: "step-1", passes: [{ pass: 2, count: 5 }], run: 2, atMs: 1250 });
});
