import { describe, expect, it } from "vitest";
import { describeDetection } from "../../src/detectors";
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
