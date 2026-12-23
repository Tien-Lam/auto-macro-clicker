import { describe, expect, it } from "vitest";
import { createEmptyMacro, createInputStep } from "../../src/macro-utils";
import { macroBundleDigest, parseMacroBundleForMock, remapBundleEntry, type MacroBundle, type MacroBundleEntry } from "../../src/macro-bundle";
import { emptyLibraryMetadata, libraryEntryKey, mergeImportedLibraryMetadata } from "../../src/library-organization";
import { storedVisualPlan } from "../../src/visual-conditions";
import type { MacroProfile } from "../../src/types";

function entry(id = "source"): MacroBundleEntry & { macro: MacroProfile } {
  const macro = { ...createEmptyMacro("Conditioned macro"), id, steps: [createInputStep("wait"), createInputStep("wait")] };
  return { entryId: id, macro, visualConditions: { schemaVersion: 2, key: { platform: "windows", macroId: id }, rules: [{
    id: "guard", beforeStepId: macro.steps[0].id, enabled: true, detector: { kind: "image", scope: { kind: "screen" },
    reference: { width: 1, height: 1, rgbaBase64: "AQID/w==" }, thresholdPercent: 95 },
    onMatch: { kind: "continue" }, onMismatch: { kind: "jump", stepId: macro.steps[1].id },
  }] }, metadata: { tags: ["Work"], favorite: true } };
}
const raw = (entries: MacroBundleEntry[] = [entry()]) => JSON.stringify({ format: "auto-macro-clicker-bundle", bundleVersion: 1, entries } satisfies MacroBundle);

describe("strict complete macro bundles", () => {
  it("rejects native-invalid wait timing and integer JSON syntax without coercion", async () => {
    const value = entry(); value.macro.steps[0].delayMs = -1;
    await expect(parseMacroBundleForMock(raw([value]))).rejects.toThrow("delay");
    await expect(parseMacroBundleForMock(raw().replace('"schemaVersion":1', '"schemaVersion":1.0'))).rejects.toThrow("integer");
    await expect(parseMacroBundleForMock(raw().replace('"delayMs":0', '"delayMs":0e0'))).rejects.toThrow("integer");
  });

  it("accepts device-local Unicode tag bounds and gives copies bounded names and new timestamps", async () => {
    const value = entry(); value.metadata!.tags = ["仕事".repeat(32)];
    value.macro.name = "編".repeat(170); value.macro.createdAt = "2020-01-01T00:00:00Z"; value.macro.updatedAt = value.macro.createdAt;
    await expect(parseMacroBundleForMock(raw([value]))).resolves.toBeDefined();
    const copy = remapBundleEntry(value);
    expect(new TextEncoder().encode(copy.macro.name).byteLength).toBeLessThanOrEqual(512);
    expect(copy.macro.name.endsWith(" (imported)")).toBe(true);
    expect(copy.macro.createdAt).not.toBe(value.macro.createdAt);
    expect(copy.macro.createdAt).toBe(copy.macro.updatedAt);
    await expect(parseMacroBundleForMock(raw([copy]))).resolves.toBeDefined();
  });
  it("round-trips profiles, guards, full pixels and optional organization", async () => {
    const original = raw(); const parsed = await parseMacroBundleForMock(original);
    expect(JSON.stringify(parsed)).toBe(original);
    expect(parsed.entries[0].visualConditions.rules[0].detector).toMatchObject({ reference: { rgbaBase64: "AQID/w==" } });
    expect(parsed.entries[0].metadata).toEqual({ tags: ["Work"], favorite: true });
  });

  it("reads the condition form that 1.1.0 exports", async () => {
    const value = entry();
    const exported = JSON.parse(raw([value])); exported.entries[0].visualConditions = storedVisualPlan(value.visualConditions);
    expect(exported.entries[0].visualConditions.schemaVersion).toBe(1);
    expect(await parseMacroBundleForMock(JSON.stringify(exported))).toEqual(JSON.parse(raw([value])));
  });

  it("remaps macro, step, condition and branch IDs consistently without mutating source", async () => {
    const original = entry(); original.macro.trigger = { kind: "hotkey", combo: "Ctrl+Alt+P" };
    const saved = JSON.stringify(original); const copy = remapBundleEntry(original);
    expect(copy.macro.id).not.toBe(original.macro.id);
    expect(copy.macro.trigger).toEqual({ kind: "manual" });
    expect(copy.visualConditions.key.macroId).toBe(copy.macro.id);
    const rule = copy.visualConditions.rules[0];
    expect(rule.id).not.toBe("guard");
    expect(rule.beforeStepId).toBe(copy.macro.steps[0].id);
    expect(rule.onMismatch).toEqual({ kind: "jump", stepId: copy.macro.steps[1].id });
    expect(copy.visualConditions.rules[0].detector).toEqual(original.visualConditions.rules[0].detector);
    expect(JSON.stringify(original)).toBe(saved);
    await expect(parseMacroBundleForMock(raw([copy]))).resolves.toBeDefined();
  });

  it("retains window kind and display fields but never restores durable target authority", () => {
    const original = entry();
    original.macro.target = { kind: "window", hwnd: 42, processId: 99, exeName: "editor.exe", exePath: "C:\\editor.exe", processStartedAt: "started", title: "Editor" };
    const copy = remapBundleEntry(original);
    expect(copy.macro.target).toEqual({ kind: "window", hwnd: 42, processId: 99, exeName: "editor.exe", exePath: "", processStartedAt: "", title: "Editor" });
  });

  it("requires a saved guard plan even for unconditioned entries", async () => {
    const value = JSON.parse(raw()); delete value.entries[0].visualConditions;
    await expect(parseMacroBundleForMock(JSON.stringify(value))).rejects.toThrow("fields");
  });

  it.each([
    (value: ReturnType<typeof entry>) => { (value.macro as unknown as Record<string, unknown>).future = true; },
    (value: ReturnType<typeof entry>) => { (value.macro.steps[0] as unknown as Record<string, unknown>).future = true; },
    (value: ReturnType<typeof entry>) => { value.visualConditions.key.macroId = "different"; },
    (value: ReturnType<typeof entry>) => { value.visualConditions.rules[0].beforeStepId = "missing"; },
    (value: ReturnType<typeof entry>) => { value.metadata!.tags = ["Work", "work"]; },
    (value: ReturnType<typeof entry>) => { value.macro.schemaVersion = 99; },
    (value: ReturnType<typeof entry>) => { value.macro.steps[1].id = value.macro.steps[0].id; },
  ])("rejects unknown, mismatched or duplicate imported behavior", async (mutate) => {
    const value = entry(); mutate(value);
    await expect(parseMacroBundleForMock(raw([value]))).rejects.toThrow();
  });

  it("rejects invalid disabled guard branches, duplicates and future versions", async () => {
    const value = entry(); value.visualConditions.rules[0].enabled = false;
    value.visualConditions.rules[0].onMismatch = { kind: "jump", stepId: value.macro.steps[0].id };
    await expect(parseMacroBundleForMock(raw([value]))).rejects.toThrow("forward");
    await expect(parseMacroBundleForMock(raw([entry(), entry()]))).rejects.toThrow("Duplicate");
    await expect(parseMacroBundleForMock(raw().replace('"bundleVersion":1', '"bundleVersion":1,"bundleVersion":1'))).rejects.toThrow();
    await expect(parseMacroBundleForMock(raw().replace('"bundleVersion":1', '"bundleVersion":2'))).rejects.toThrow("version");
  });

  it("fingerprints exact bytes for stale-preview detection", async () => {
    const value = raw();
    expect(await macroBundleDigest(value)).toMatch(/^[0-9a-f]{64}$/);
    expect(await macroBundleDigest(`${value} `)).not.toBe(await macroBundleDigest(value));
  });

  it("imports metadata atomically into new namespaces and preserves existing entries", () => {
    const original = emptyLibraryMetadata(); const oldKey = libraryEntryKey({ kind: "active", id: "old" });
    original[oldKey] = { tags: ["Existing"], favorite: true };
    const newKey = libraryEntryKey({ kind: "inactive", storageKey: "new" });
    const next = mergeImportedLibraryMetadata(original, [{ key: newKey, metadata: { tags: ["Work"], favorite: false } }]);
    expect(next[oldKey]).toEqual(original[oldKey]); expect(original[newKey]).toBeUndefined();
    expect(() => mergeImportedLibraryMetadata(original, [{ key: newKey, metadata: { tags: ["Work"], favorite: false } }, { key: oldKey, metadata: { tags: [], favorite: false } }])).toThrow("new library");
    expect(Object.keys(original)).toEqual([oldKey]);
  });
});
