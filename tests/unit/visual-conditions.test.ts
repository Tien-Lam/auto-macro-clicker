import { describe, expect, it } from "vitest";
import { describeDetection, detectorKinds } from "../../src/detectors";
import { parseVisualPlan, storedVisualPlan, validateVisualAttachments } from "../../src/visual-conditions";
const plan = () => ({ schemaVersion: 1, key: { platform: "macos", macroId: "macro" }, rules: [{ id: "condition", beforeStepId: "a", enabled: true, scope: { kind: "screen" }, reference: { width: 1, height: 1, rgbaBase64: btoa(String.fromCharCode(100, 100, 100, 255)) }, thresholdPercent: 95, onMatch: { kind: "continue" }, onMismatch: { kind: "jump", stepId: "b" } }] });
const chance = { id: "chance", beforeStepId: "b", enabled: true, detector: { kind: "chance", percent: 30 }, onMatch: { kind: "continue" }, onMismatch: { kind: "skip" } };
const chancePlan = () => ({ schemaVersion: 2, key: { platform: "windows", macroId: "macro" }, rules: [chance] });
describe("condition kinds and stored versions", () => {
  it("writes a plan from 1.1.0 back in the same form", () => {
    expect(JSON.stringify(storedVisualPlan(parseVisualPlan(plan())))).toBe(JSON.stringify(plan()));
    expect(storedVisualPlan(parseVisualPlan({ ...plan(), rules: [] }))).toEqual({ ...plan(), rules: [] });
  });
  it("writes version 2 for every rule once a new kind is used", () => {
    const mixed = parseVisualPlan(chancePlan()); mixed.rules.push(...parseVisualPlan(plan()).rules);
    const stored = storedVisualPlan(mixed) as ReturnType<typeof chancePlan>;
    expect(stored.schemaVersion).toBe(2);
    expect(stored.rules[1].detector.kind).toBe("image");
    expect(parseVisualPlan(stored)).toEqual(mixed);
  });
  it("refuses mixed versions, unknown kinds and fields, and an impossible chance", () => {
    const withDetector = (detector: unknown) => ({ ...chancePlan(), rules: [{ ...chance, detector }] });
    for (const value of [{ ...plan(), schemaVersion: 2 }, { ...chancePlan(), schemaVersion: 1 }, { ...chancePlan(), schemaVersion: 3 },
      withDetector({ kind: "future" }), withDetector({ kind: "chance", percent: 30, future: 1 }), withDetector(null),
      withDetector({ kind: "chance", percent: 0 }), withDetector({ kind: "chance", percent: 101 })]) expect(() => parseVisualPlan(value)).toThrow();
  });
  it("never describes an unreadable check as a mismatch", () => {
    expect(describeDetection("image", { result: "unreadable", reason: "no number" })).toBe("Could not tell: no number. A macro would stop here. No input sent.");
    expect(describeDetection("image", { result: "notMatched", reading: "12" })).toBe("No match at this threshold. Read: 12. No input sent.");
  });
});
describe("color and bar conditions", () => {
  const region = { kind: "region", rect: { x: -5, y: 10, width: 90, height: 4 } };
  const pixel = { kind: "pixel", scope: region, color: "#c80000", tolerance: 10 };
  const bar = { kind: "bar", scope: region, direction: "right", color: "#c80000", tolerance: 10, comparison: "atLeast", percent: 50 };
  const withDetector = (detector: unknown) => ({ ...chancePlan(), rules: [{ ...chance, detector }] });
  it("keeps the exact stored form, with the empty color only when it is set", () => {
    for (const detector of [pixel, { ...pixel, scope: { kind: "location", rect: { ...region.rect, width: 1, height: 1 } } }, { ...pixel, scope: { kind: "screen" } }, bar]) {
      expect(JSON.stringify(storedVisualPlan(parseVisualPlan(withDetector(detector))))).toBe(JSON.stringify(withDetector(detector)));
    }
  });
  it("refuses unknown fields and settings that cannot be checked", () => {
    for (const change of [{ future: 1 }, { color: "#C80000" }, { color: "red" }, { tolerance: 256 }, { tolerance: 0.5 }, { scope: { ...region, kind: "location" } }]) {
      for (const detector of [pixel, bar]) expect(() => parseVisualPlan(withDetector({ ...detector, ...change }))).toThrow();
    }
    for (const change of [{ scope: { kind: "screen" } }, { direction: "sideways" }, { comparison: "equals" }, { percent: 101 }, { emptyColor: null }, { emptyColor: undefined }, { emptyColor: bar.color }]) {
      expect(() => parseVisualPlan(withDetector({ ...bar, ...change }))).toThrow();
    }
  });
  it("writes a bar in the backend's field order after an edit adds the empty color", () => {
    const parsed = parseVisualPlan(withDetector({ ...bar, emptyColor: "#282828" })).rules[0].detector;
    expect(Object.keys(parsed)).toEqual(["kind", "scope", "direction", "color", "emptyColor", "tolerance", "comparison", "percent"]);
  });
  it("creates valid conditions from the entered area", () => {
    for (const kind of ["pixel", "bar"] as const) {
      const detector = detectorKinds[kind].create!(region.rect);
      expect(parseVisualPlan(withDetector(detector)).rules[0].detector).toEqual(detector);
    }
  });
  it("shows the color or percentage that was read", () => {
    expect(describeDetection("pixel", { result: "notMatched", reading: "#646464" })).toBe("Color not found. Read: #646464. No input sent.");
    expect(describeDetection("pixel", { result: "matched", place: { x: -5, y: 9, width: 1, height: 1 }, similarityPercent: null, reading: "#646464" })).toBe("Color found at -5, 9. Read: #646464. No input sent.");
    expect(describeDetection("bar", { result: "matched", place: region.rect, similarityPercent: null, reading: "63%" })).toBe("The bar is at this level. Read: 63%. No input sent.");
  });
});
describe("strict visual-condition companion contract", () => {
  it("allows valid forward branches and rejects missing, disabled and backward destinations", () => {
    const parsed = parseVisualPlan(plan());
    expect(() => validateVisualAttachments(parsed, [{ id: "a", type: "mouseDown", enabled: true }, { id: "b", type: "mouseDown", enabled: true }])).not.toThrow();
    expect(() => validateVisualAttachments(parsed, [{ id: "b", type: "mouseDown", enabled: true }, { id: "a", type: "mouseDown", enabled: true }])).toThrow(/later/);
    expect(() => validateVisualAttachments(parsed, [{ id: "a", type: "mouseDown", enabled: false }, { id: "b", type: "mouseDown", enabled: true }])).toThrow(/missing or disabled/);
  });
  it("rejects unknown versions and behavior, malformed or transparent references, and duplicate attachments", () => {
    expect(() => parseVisualPlan({ ...plan(), schemaVersion: 2 })).toThrow();
    expect(() => parseVisualPlan({ ...plan(), future: true })).toThrow();
    const candidate = plan(); candidate.rules[0].onMatch.kind = "future";
    expect(() => parseVisualPlan(candidate)).toThrow();
    const transparent = plan(); transparent.rules[0].reference.rgbaBase64 = btoa("aaaa");
    expect(() => parseVisualPlan(transparent)).toThrow(/opaque/);
    const duplicate = plan(); duplicate.rules.push({ ...duplicate.rules[0], id: "second" });
    expect(() => parseVisualPlan(duplicate)).toThrow(/Duplicate/);
    const size = plan(); size.rules[0].reference.width = 262145;
    expect(() => parseVisualPlan(size)).toThrow();
  });
  it("requires exact fixed-location dimensions and bounded thresholds", () => {
    const candidate = plan();
    expect(() => parseVisualPlan({ ...candidate, rules: [{ ...candidate.rules[0], scope: { kind: "location", rect: { x: -10, y: 0, width: 2, height: 1 } } }] })).toThrow(/size/);
    candidate.rules[0].thresholdPercent = 0; expect(() => parseVisualPlan(candidate)).toThrow();
  });
});
