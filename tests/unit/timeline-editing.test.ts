import { describe, expect, it } from "vitest";
import { createInputStep } from "../../src/macro-utils";
import type { InputStep } from "../../src/types";
import {
  copySelectedInputSteps, pasteInputSteps, duplicateSelectedInputSteps,
  previewBulkTiming, validateEditableInputSteps,
} from "../../src/timeline-editing";

function fixtures(): InputStep[] {
  return [
    { ...createInputStep("keyDown"), id: "one", delayMs: 10 },
    { ...createInputStep("wait"), id: "two", durationMs: 100, enabled: false } as InputStep,
    { ...createInputStep("keyUp"), id: "three", delayMs: 30 },
  ];
}

describe("timeline copying and duplication", () => {
  it("copies noncontiguous selected steps in timeline order without mutating source", () => {
    const steps = fixtures();
    const copied = copySelectedInputSteps(steps, new Set(["three", "one", "stale"]));
    expect(copied.map((step) => step.id)).toEqual(["one", "three"]);
    copied[0].delayMs = 50;
    expect(steps[0].delayMs).toBe(10);
  });

  it("duplicates after the last selected step with fresh identifiers", () => {
    const steps = fixtures();
    let id = 0;
    const result = duplicateSelectedInputSteps(steps, new Set(["one", "three"]), () => `new-${id++}`);
    expect(result.steps.map((step) => step.id)).toEqual(["one", "two", "three", "new-0", "new-1"]);
    expect([...result.selectedIds]).toEqual(["new-0", "new-1"]);
    expect(steps).toHaveLength(3);
  });

  it("pastes typed snapshots at start/end preserving disabled state and timing", () => {
    const steps = fixtures();
    const clipboard = copySelectedInputSteps(steps, new Set(["two"]));
    const start = pasteInputSteps(steps, 0, clipboard, () => "new");
    expect(start.steps[0]).toEqual({ ...steps[1], id: "new" });
    expect(pasteInputSteps(steps, 3, clipboard, () => "new").steps[3].id).toBe("new");
    expect(clipboard[0].id).toBe("two");
  });

  it("rejects unknown behavior rather than converting clipboard data", () => {
    const step = fixtures()[0];
    const invalid = [
      { ...step, type: "futureInput" }, { ...step, enabled: "true" },
      { ...step, extended: "false" }, { ...step, label: null },
      { ...step, vk: 65_536 }, { ...step, scanCode: -1 },
      { ...step, delayMs: NaN }, { ...step, extraBehavior: true },
      { ...createInputStep("mouseDown"), button: "future" },
      { ...createInputStep("mouseMove"), x: 2_147_483_648 },
      { ...createInputStep("wheel"), delta: -2_147_483_649 },
      { ...createInputStep("wait"), delayMs: 1 },
      { ...createInputStep("wait"), durationMs: Infinity },
    ];
    for (const value of invalid) {
      expect(() => pasteInputSteps([], 0, [value as InputStep])).toThrow();
    }
    for (const type of ["keyDown", "keyUp", "mouseDown", "mouseUp", "mouseMove", "wheel", "wait"] as const) {
      expect(() => validateEditableInputSteps([createInputStep(type)])).not.toThrow();
    }
  });

  it("rejects empty selections, bad insertion points, and id collisions", () => {
    const steps = fixtures();
    expect(() => copySelectedInputSteps(steps, new Set())).toThrow("Select");
    expect(() => pasteInputSteps(steps, 0, [])).toThrow("Copy");
    for (const index of [-1, 4, 0.5, NaN]) {
      expect(() => pasteInputSteps(steps, index, [steps[0]])).toThrow("insertion");
    }
    for (const id of ["one", "", " "]) {
      expect(() => pasteInputSteps(steps, 0, [steps[0]], () => id)).toThrow("identifier");
    }
    expect(() => pasteInputSteps(steps, 0, [steps[0], steps[2]], () => "same")).toThrow("identifier");
    expect(() => pasteInputSteps([], 0, [steps[0]], () => "one")).toThrow("identifier");
    expect(() => pasteInputSteps([], 0, [steps[0], steps[0]])).toThrow("identifiers");
  });
});

describe("bulk timing preview", () => {
  it("scales delays and waits separately without double counting", () => {
    const steps = fixtures();
    const selected = new Set(steps.map((step) => step.id));
    const result = previewBulkTiming(steps, selected, { kind: "scale", value: 0.5, fields: "both" });
    expect(result.beforeMs).toBe(140);
    expect(result.afterMs).toBe(70);
    expect(result.changedCount).toBe(3);
    expect(result.steps.map((step) => step.type === "wait" ? step.durationMs : step.delayMs))
      .toEqual([5, 50, 15]);
    expect(result.steps[1].delayMs).toBe(0);
    expect(result.steps[1].enabled).toBe(false);
    expect(steps[0].delayMs).toBe(10);
    expect(previewBulkTiming(steps, selected, { kind: "set", value: 4, fields: "delays" }).afterMs).toBe(108);
    expect(previewBulkTiming(steps, selected, { kind: "set", value: 4, fields: "waits" }).afterMs).toBe(44);
  });

  it("caps only selected timing, retains untouched references, and rounds scale", () => {
    const steps = fixtures();
    const result = previewBulkTiming(steps, new Set(["three"]), { kind: "cap", value: 20, fields: "both" });
    expect(result.beforeMs).toBe(30);
    expect(result.afterMs).toBe(20);
    expect(result.changedCount).toBe(1);
    expect(result.steps[0]).toBe(steps[0]);
    expect(previewBulkTiming(steps, new Set(["one"]), { kind: "scale", value: 0.15, fields: "both" })
      .steps[0].delayMs).toBe(2);
    const noop = previewBulkTiming(steps, new Set(["one"]), { kind: "cap", value: 20, fields: "both" });
    expect(noop.changedCount).toBe(0);
    expect(noop.steps[0]).toBe(steps[0]);
  });

  it("rejects fractional milliseconds, nonfinite factors and arithmetic overflow", () => {
    const steps = fixtures();
    const selected = new Set(["one"]);
    for (const value of [-1, NaN, Infinity, 0.5, Number.MAX_SAFE_INTEGER + 1]) {
      expect(() => previewBulkTiming(steps, selected, { kind: "set", value, fields: "both" })).toThrow();
    }
    for (const value of [-1, NaN, Infinity]) {
      expect(() => previewBulkTiming(steps, selected, { kind: "scale", value, fields: "both" })).toThrow();
    }
    expect(() => previewBulkTiming(steps, selected, { kind: "scale", value: Number.MAX_SAFE_INTEGER, fields: "both" }))
      .toThrow("range");
    expect(() => previewBulkTiming(steps, new Set(["one", "three"]), { kind: "set", value: Number.MAX_SAFE_INTEGER, fields: "both" }))
      .toThrow("total");
    expect(() => previewBulkTiming(steps, new Set(), { kind: "set", value: 0, fields: "both" })).toThrow("Select");
    expect(() => previewBulkTiming(steps, selected, { kind: "set", value: 0, fields: "bogus" } as never)).toThrow("supported");
  });
});
