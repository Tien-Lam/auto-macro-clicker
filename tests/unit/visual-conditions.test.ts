import { describe, expect, it } from "vitest";
import { parseVisualPlan, validateVisualAttachments } from "../../src/visual-conditions";
const plan = () => ({ schemaVersion: 1, key: { platform: "macos", macroId: "macro" }, rules: [{ id: "condition", beforeStepId: "a", enabled: true, scope: { kind: "screen" }, reference: { width: 1, height: 1, rgbaBase64: btoa(String.fromCharCode(100, 100, 100, 255)) }, thresholdPercent: 95, onMatch: { kind: "continue" }, onMismatch: { kind: "jump", stepId: "b" } }] });
describe("strict visual-condition companion contract", () => {
  it("allows valid forward branches and rejects missing, disabled and backward destinations", () => {
    const parsed = parseVisualPlan(plan());
    expect(() => validateVisualAttachments(parsed, [{ id: "a", enabled: true }, { id: "b", enabled: true }])).not.toThrow();
    expect(() => validateVisualAttachments(parsed, [{ id: "b", enabled: true }, { id: "a", enabled: true }])).toThrow(/later/);
    expect(() => validateVisualAttachments(parsed, [{ id: "a", enabled: false }, { id: "b", enabled: true }])).toThrow(/missing or disabled/);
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
