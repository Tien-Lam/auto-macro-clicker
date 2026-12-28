import { describe, expect, it } from "vitest";
import { applyMacClicker, macRunConflict, newMacClicker, readMacClicker, withMacPlayback, type MacClicker } from "../../src/mac-clicker";
import { analyzeMacroDiagnostics } from "../../src/macro-diagnostics";
import { validateSchemaV2DraftCandidate } from "../../src/schema-v2-import-validation";
import { createSchemaV2DisplayTopology, schemaV2FiniteNumber as finite, schemaV2JsonSafeU64, schemaV2U32, type SchemaV2PointerPosition } from "../../src/types";

async function place(x: number, displayId = 1): Promise<SchemaV2PointerPosition> {
  const topology = await createSchemaV2DisplayTopology([{
    displayId: schemaV2U32(displayId), main: true, bounds: { x: finite(0), y: finite(0), width: finite(800), height: finite(600) },
    pixelsWide: schemaV2U32(1600), pixelsHigh: schemaV2U32(1200), pointsToPixelsX: finite(2), pointsToPixelsY: finite(2),
  }]);
  return { space: "macosQuartzGlobalPoints", x: finite(x), y: finite(30.5), topology };
}

describe("the simple clicker on a Mac", () => {
  it("starts as a clicker that follows the pointer until it is stopped, and can be stored", async () => {
    const macro = newMacClicker("My clicker", await place(5));
    expect(macro.playback).toMatchObject({ runUntilStopped: true, useCurrentPosition: true, repeatDelayMs: 100 });
    await expect(validateSchemaV2DraftCandidate(JSON.stringify(macro))).resolves.toMatchObject({ platform: "macos" });
    expect(analyzeMacroDiagnostics(macro).duration.endless).toBe(true);
  });

  it("reads back every setting, and keeps the steps that stay", async () => {
    const macro = newMacClicker("My clicker", await place(5));
    const settings: MacClicker = { intervalMs: 250, button: "right", doubleClick: true, atPointer: false, place: await place(70.25, 2), clicks: 12, durationMs: 60_000 };
    const next = applyMacClicker(macro, settings);
    expect(readMacClicker(next)).toEqual(settings);
    expect(next.steps.slice(0, 2).map(({ id }) => id)).toEqual(macro.steps.map(({ id }) => id));
    expect(new Set(next.steps.map(({ id }) => id)).size).toBe(4);
    expect(Object.keys(next.playback)).not.toEqual(expect.arrayContaining(["runUntilStopped"]));
    await expect(validateSchemaV2DraftCandidate(JSON.stringify(next))).resolves.toBeTruthy();
  });

  it("does not take other macros for a clicker", async () => {
    const macro = newMacClicker("My clicker", await place(5));
    const [down, up] = macro.steps;
    expect(readMacClicker({ ...macro, steps: [down] })).toBeNull();
    expect(readMacClicker({ ...macro, steps: [down, { ...up, delayMs: schemaV2JsonSafeU64(4) }] })).toBeNull();
    expect(readMacClicker({ ...macro, steps: [down, { ...up, position: await place(6) } as typeof up] })).toBeNull();
    expect(readMacClicker({ ...macro, platform: "windows" })).toBeNull();
  });

  it("keeps a pause in runs without an end, and refuses settings that cannot work", async () => {
    const macro = newMacClicker("My clicker", await place(5));
    const fast = withMacPlayback(macro.playback, { repeatDelayMs: schemaV2JsonSafeU64(0) });
    expect(fast.repeatDelayMs).toBe(10);
    await expect(validateSchemaV2DraftCandidate(JSON.stringify({ ...macro, playback: { ...fast, repeatDelayMs: 9 } }))).rejects.toThrow("at least 10 ms");
    await expect(validateSchemaV2DraftCandidate(JSON.stringify({ ...macro, playback: { ...fast, useCurrentPosition: null } }))).rejects.toThrow();
    const move = { type: "pointerMove" as const, id: "move", enabled: true, delayMs: schemaV2JsonSafeU64(0), position: await place(9) };
    expect(macRunConflict({ ...macro, steps: [...macro.steps, move] })).toContain("move the pointer");
    expect(macRunConflict({ ...macro, steps: [] })).toContain("at least one step");
    expect(macRunConflict(macro)).toBeNull();
  });
});
