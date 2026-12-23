import { describe, expect, it } from "vitest";
import { parseMacroBundleForMock } from "../../src/macro-bundle";
import { analyzeMacroDiagnostics } from "../../src/macro-diagnostics";
import { createEmptyMacro, parseImportedMacroJson, triggerLabel } from "../../src/macro-utils";
import {
  editorConfiguration,
  encodeRecoverySnapshot,
  parseRecoverySnapshot,
  recoverableConfiguration,
  recoverySourceRevision,
} from "../../src/session-recovery";
import type { RecoveryEntry } from "../../src/session-recovery";
import type { TriggerSpec } from "../../src/types";

const supported: TriggerSpec[] = [
  { kind: "hotkey", combo: "F6" },
  { kind: "hotkey", combo: "F6", mode: "toggle" },
  { kind: "gamepadButton", device: null, button: "South", mode: "hold" },
  { kind: "schedule", schedule: { kind: "every", intervalMs: 1_000 } },
  { kind: "schedule", schedule: { kind: "daily", time: "23:59" } },
];

const refused = [
  { kind: "hotkey", combo: "F6", mode: "start" },
  { kind: "hotkey", combo: "F6", mode: null },
  { kind: "gamepadButton", device: null, button: "South", mode: "Hold" },
  { kind: "schedule" },
  { kind: "schedule", schedule: { kind: "every", intervalMs: 999 } },
  { kind: "schedule", schedule: { kind: "every", intervalMs: 86_400_001 } },
  { kind: "schedule", schedule: { kind: "every", intervalMs: 1_000.5 } },
  { kind: "schedule", schedule: { kind: "every", intervalMs: 1_000, time: "09:30" } },
  { kind: "schedule", schedule: { kind: "daily", time: "9:30" } },
  { kind: "schedule", schedule: { kind: "daily", time: "24:00" } },
  { kind: "schedule", schedule: { kind: "weekly", time: "09:30" } },
];

function recovery(trigger: unknown): string {
  const macro = createEmptyMacro("Source");
  const entry = {
    kind: "configuration", id: `configuration:${macro.id}`, sourceId: macro.id,
    sourceRevision: recoverySourceRevision(macro), label: macro.name,
    draft: { ...editorConfiguration(macro), trigger },
  };
  return encodeRecoverySnapshot([entry as RecoveryEntry]);
}

function bundle(trigger: unknown): string {
  const macro = { ...createEmptyMacro("Source"), trigger };
  return JSON.stringify({
    format: "auto-macro-clicker-bundle", bundleVersion: 1,
    entries: [{
      entryId: "entry", macro,
      visualConditions: { schemaVersion: 1, key: { platform: "windows", macroId: macro.id }, rules: [] },
    }],
  });
}

describe("trigger modes and schedules", () => {
  it.each(supported)("keeps %j exactly in imports, bundles and recovery", async (trigger) => {
    expect(parseImportedMacroJson(JSON.stringify({ trigger })).trigger).toEqual(trigger);
    expect((await parseMacroBundleForMock(bundle(trigger))).entries[0].macro.trigger).toEqual(trigger);
    const [entry] = await parseRecoverySnapshot(recovery(trigger));
    expect(entry.kind === "configuration" && entry.draft.trigger).toEqual(trigger);
  });

  it.each(refused)("refuses %j in imports, bundles and recovery", async (trigger) => {
    expect(() => parseImportedMacroJson(JSON.stringify({ trigger }))).toThrow();
    await expect(parseMacroBundleForMock(bundle(trigger))).rejects.toThrow();
    await expect(parseRecoverySnapshot(recovery(trigger))).rejects.toThrow();
  });

  it("does not add a mode to a start-only trigger", () => {
    const { trigger } = parseImportedMacroJson(JSON.stringify({ trigger: { kind: "hotkey", combo: "F6" } }));
    expect(Object.keys(trigger)).toEqual(["kind", "combo"]);
  });

  it("keeps other edits recoverable while a schedule is only partly typed", () => {
    const source = createEmptyMacro("Source");
    const draft = {
      ...source, notes: "Unsaved",
      trigger: { kind: "schedule" as const, schedule: { kind: "every" as const, intervalMs: 0 } },
    };
    expect(recoverableConfiguration(draft, source)).toEqual({ ...editorConfiguration(source), notes: "Unsaved" });
    expect(analyzeMacroDiagnostics(draft).findings).toContainEqual(expect.objectContaining({
      code: "invalid-configuration", message: expect.stringContaining("schedule interval"),
    }));
  });

  it("names what the trigger does", () => {
    expect(supported.map(triggerLabel)).toEqual([
      "F6", "F6 (start and stop)", "South (hold)", "Every 1 s", "Daily at 23:59",
    ]);
    expect(triggerLabel({ kind: "schedule", schedule: { kind: "every", intervalMs: 5_400_000 } })).toBe("Every 90 min");
  });
});
