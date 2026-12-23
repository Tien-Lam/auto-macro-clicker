import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { KEY_CHOICES, MAX_TYPED_CHARACTERS } from "../../src/combined-steps";
import { parseMacroBundleForMock } from "../../src/macro-bundle";
import { analyzeMacroDiagnostics } from "../../src/macro-diagnostics";
import { simulateMacroPreview } from "../../src/macro-preview";
import { createEmptyMacro, createInputStep, normalizeImportedMacro, stepDetail, stepMatchesFilter, stepTitle, validateInputStep } from "../../src/macro-utils";
import { editorConfiguration, encodeRecoverySnapshot, parseRecoverySnapshot, recoverySourceRevision, type RecoveryEntry } from "../../src/session-recovery";
import { duplicateSelectedInputSteps, previewBulkTiming, validateEditableInputSteps } from "../../src/timeline-editing";
import type { InputStep, MacroProfile } from "../../src/types";

const fixture = JSON.parse(readFileSync("src-tauri/tests/fixtures/schema-v1-combined-steps.json", "utf8"))[0] as MacroProfile;
type Of<T extends InputStep["type"]> = Extract<InputStep, { type: T }>;
const text = (change: Partial<Of<"typeText">> = {}): InputStep => ({ ...createInputStep("typeText") as Of<"typeText">, text: "abc", ...change });
const press = (change: Partial<Of<"keyPress">> = {}): InputStep => ({ ...createInputStep("keyPress") as Of<"keyPress">, ...change });
const macro = (...steps: InputStep[]): MacroProfile => ({ ...createEmptyMacro("Combined"), id: "combined", steps });
const plan = (profile: MacroProfile) => ({ schemaVersion: 2 as const, key: { platform: "windows" as const, macroId: profile.id }, rules: [] });

describe("typing, click and key press steps", () => {
  it("imports the shared native fixture without changing the steps or adding unset fields", () => {
    const imported = normalizeImportedMacro(structuredClone(fixture));
    expect(imported.steps.map(({ id: _, ...step }) => step)).toEqual(fixture.steps.map(({ id: _, ...step }) => step));
    expect("charDelayMs" in imported.steps[0]).toBe(false);
    expect(imported.steps.map((step) => [stepTitle(step), stepDetail(step)])).toEqual([
      ["Type text", "Zoë 仕事 😀⏎⇥end"], ["Type text", "abc"],
      ["Right double click", "-10, 20"], ["Press Ctrl+Shift+C", "VK 67 / scan 0"],
    ]);
    expect(stepMatchesFilter(imported.steps[3], "ctrl+shift")).toBe(true);
  });

  it("refuses what the native validator refuses", () => {
    for (const [index, change] of [
      [0, { enabled: "false" }], [0, { enabled: undefined }], [2, { delayMs: -5 }], [2, { delayMs: "900" }], [3, { delayMs: undefined }],
      [0, { text: "" }], [0, { text: "bell \u0007" }], [0, { text: "\ud83d" }], [0, { speed: 1 }],
      [0, { text: "a".repeat(MAX_TYPED_CHARACTERS + 1) }], [1, { charDelayMs: -1 }], [1, { charDelayMs: null }],
      [2, { clicks: 3 }], [2, { button: "fourth" }], [2, { x: 0.5 }],
      [3, { modifiers: ["ctrl", "ctrl"] }], [3, { modifiers: ["hyper"] }], [3, { modifiers: undefined }],
      [3, { vk: 0x11 }], [3, { label: " " }], [3, { scanCode: 70_000 }],
      [3, { vk: 0x1b, scanCode: 1, modifiers: ["alt", "ctrl"] }], [3, { vk: 0x1b, modifiers: ["ctrl", "shift", "alt"] }],
    ] as [number, object][]) {
      const changed = structuredClone(fixture);
      Object.assign(changed.steps[index], change);
      expect(() => normalizeImportedMacro(changed), JSON.stringify(change).slice(0, 80)).toThrow(/^Import failed: step/);
    }
    expect(validateInputStep(text({ text: "😀".repeat(MAX_TYPED_CHARACTERS) }))).toBeNull();
  });

  it("offers only valid, distinct keys", () => {
    for (const choice of KEY_CHOICES) expect(validateInputStep(press(choice))).toBeNull();
    expect(new Set(KEY_CHOICES.map(({ label }) => label)).size).toBe(KEY_CHOICES.length);
    expect(new Set(KEY_CHOICES.map(({ vk }) => vk)).size).toBe(KEY_CHOICES.length);
  });

  it("supports timeline editing and refuses unknown fields there", () => {
    const steps = structuredClone(fixture.steps);
    const all = new Set(steps.map(({ id }) => id));
    expect(duplicateSelectedInputSteps(steps, all).steps).toHaveLength(8);
    expect(previewBulkTiming(steps, all, { kind: "set", value: 9, fields: "delays" }).steps.every(({ delayMs }) => delayMs === 9)).toBe(true);
    expect(() => validateEditableInputSteps([Object.assign(text(), { speed: 1 })])).toThrow("unsupported fields");
  });

  it("transfers in complete bundles and recovers from drafts, even an empty text", async () => {
    const bundle = { format: "auto-macro-clicker-bundle", bundleVersion: 1, entries: [{ entryId: "one", macro: fixture, visualConditions: plan(fixture) }] };
    expect(await parseMacroBundleForMock(JSON.stringify(bundle))).toEqual(bundle);
    const unknown = structuredClone(bundle);
    Object.assign(unknown.entries[0].macro.steps[2], { charDelayMs: 1 });
    await expect(parseMacroBundleForMock(JSON.stringify(unknown))).rejects.toThrow("unsupported fields");

    const source = { sourceId: fixture.id, sourceRevision: recoverySourceRevision(editorConfiguration(fixture)), label: fixture.name };
    const entries: RecoveryEntry[] = [
      { ...source, kind: "timeline", id: `timeline:${fixture.id}`, draft: fixture.steps },
      { ...source, kind: "step", id: `step:${fixture.id}`, draft: { step: createInputStep("typeText"), editor: { mode: "insert", index: 0 } } },
    ];
    expect(await parseRecoverySnapshot(encodeRecoverySnapshot(entries))).toEqual(entries);
  });

  it("counts the waits after characters in the estimate and the preview", () => {
    const profile = macro(text({ text: "a😀c", charDelayMs: 20, delayMs: 5 }));
    expect(analyzeMacroDiagnostics(profile).duration.perRunMs).toBe(65);
    const preview = simulateMacroPreview(profile, plan(profile));
    expect(preview.elapsedMs).toBe("65");
    expect(analyzeMacroDiagnostics(macro(text())).duration.perRunMs).toBe(150);
    expect(analyzeMacroDiagnostics(macro(text({ charDelayMs: 0 }))).duration.perRunMs).toBe(0);
    expect(preview.events.map(({ kind }) => kind)).toEqual(["stepDelay", "action", "wait", "runEnd"]);
    profile.playback.durationMs = 30;
    expect(simulateMacroPreview(profile, plan(profile))).toMatchObject({ status: "durationLimit", elapsedMs: "30" });
  });

  it("warns when text is typed while a modifier is held", () => {
    const alt = { ...createInputStep("keyDown"), vk: 0xa4, scanCode: 0x38, label: "Alt" } as InputStep;
    const codes = (...steps: InputStep[]) => analyzeMacroDiagnostics(macro(...steps)).findings.map(({ code, stepIndex }) => [code, stepIndex]);
    expect(codes(alt, text())).toEqual([["held-modifier", 1], ["held-at-end", 0]]);
    expect(codes(createInputStep("keyDown"), text())).toEqual([["held-at-end", 0]]);
  });

  it("reports a press of an input that is already held, and counts it as released", () => {
    const key = { vk: 13, scanCode: 28, extended: false, label: "Enter" };
    const held = { ...createInputStep("keyDown"), ...key } as InputStep;
    const profile = macro(held, press(key));
    expect(analyzeMacroDiagnostics(profile).findings.map(({ code, stepIndex }) => [code, stepIndex])).toEqual([["repeated-hold", 1]]);
    const preview = simulateMacroPreview(profile, plan(profile));
    expect(preview.findings.map(({ code }) => code)).toEqual(["repeatedHold"]);
    expect(preview.heldCount).toBe(0);
    const clean = macro(createInputStep("click"), press({ modifiers: ["ctrl"] }));
    expect(analyzeMacroDiagnostics(clean).findings).toEqual([]);
    expect(simulateMacroPreview(clean, plan(clean)).findings).toEqual([]);
  });
});
