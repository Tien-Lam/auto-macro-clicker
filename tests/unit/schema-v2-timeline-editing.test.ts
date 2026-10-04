import { describe, expect, it } from "vitest";
import fixture from "../../src-tauri/tests/fixtures/schema-v2-macos-profile.json";
import windowsFixture from "../../src-tauri/tests/fixtures/schema-v2-windows-profile.json";
import type { InspectedSchemaV2MacroProfile, SchemaV2InputStep } from "../../src/types";
import { schemaV2JsonSafeU64 } from "../../src/types";
import {
  copySchemaV2InputSteps, pasteSchemaV2InputSteps, previewSchemaV2BulkTiming, validateMacosDraftSteps,
} from "../../src/schema-v2-timeline-editing";

const profile = () => structuredClone(fixture) as unknown as InspectedSchemaV2MacroProfile;

describe("schema-v2 export-only timeline editing", () => {
  it("copies correlated native identities and nested pointer topology without aliasing", async () => {
    const source = profile();
    const pointer = source.steps.find((step) => step.type === "pointerMove")!;
    const copied = await copySchemaV2InputSteps(source, new Set([pointer.id]));
    expect(copied[0]).toEqual(pointer);
    expect(copied[0]).not.toBe(pointer);
    if (copied[0].type !== "pointerMove" || pointer.type !== "pointerMove") throw new Error("pointer fixture");
    expect(copied[0].position).not.toBe(pointer.position);
    expect(copied[0].position.topology.fingerprint).toBe(pointer.position.topology.fingerprint);
    const pasted = await pasteSchemaV2InputSteps(source, 1, copied, () => "fresh-pointer");
    expect(pasted.steps[1]).toEqual({ ...pointer, id: "fresh-pointer" });
    expect(pasted.selectedId).toBe("fresh-pointer");
    expect(source.steps).toHaveLength(fixture.steps.length);
    expect(source.target).toEqual(fixture.target);
  });

  it("rejects foreign profiles, malformed nested data, unknown behavior and stale topology", async () => {
    const source = profile();
    const key = source.steps[0];
    await expect(copySchemaV2InputSteps(windowsFixture as unknown as InspectedSchemaV2MacroProfile,
      new Set([windowsFixture.steps[0].id]))).rejects.toThrow("read-only");
    const malformed = [
      { ...key, type: "future" }, { ...key, unexpectedBehavior: true },
      { ...key, key: { platform: "windows", vk: 65, scanCode: 30, label: "A", extended: false } },
      { ...key, delayMs: Number.MAX_SAFE_INTEGER + 1 },
    ];
    for (const step of malformed) {
      await expect(pasteSchemaV2InputSteps(source, 0, [step as SchemaV2InputStep])).rejects.toThrow();
    }
    const pointer = structuredClone(source.steps.find((step) => step.type === "pointerMove")!);
    if (pointer.type !== "pointerMove") throw new Error("pointer fixture");
    const stale = { ...pointer, position: { ...pointer.position, topology: {
      ...pointer.position.topology, fingerprint: `sha256:${"0".repeat(64)}` as const,
    } } };
    await expect(pasteSchemaV2InputSteps(source, 0, [stale])).rejects.toThrow("fingerprint");
  });

  it("validates ids, insertion boundaries and empty selections without changing source", async () => {
    const source = profile();
    const copied = await copySchemaV2InputSteps(source, new Set([source.steps[0].id]));
    for (const id of [source.steps[0].id, "", " "]) {
      await expect(pasteSchemaV2InputSteps(source, 0, copied, () => id)).rejects.toThrow("identifiers");
    }
    await expect(copySchemaV2InputSteps(source, new Set())).rejects.toThrow("Select");
    await expect(pasteSchemaV2InputSteps(source, -1, copied)).rejects.toThrow("insertion");
    await expect(pasteSchemaV2InputSteps(source, 0, [])).rejects.toThrow("Copy");
    expect(source).toEqual(fixture);
  });

  it("edits delay/duration fields independently and never counts wait delay metadata", async () => {
    const source = profile();
    const wait = source.steps.find((step) => step.type === "wait")!;
    if (wait.type !== "wait") throw new Error("wait fixture");
    const steps: SchemaV2InputStep[] = [
      { ...source.steps[0], delayMs: schemaV2JsonSafeU64(10) },
      { ...wait, delayMs: schemaV2JsonSafeU64(999), durationMs: schemaV2JsonSafeU64(100) },
    ];
    const selection = new Set(steps.map((step) => step.id));
    const both = previewSchemaV2BulkTiming(steps, selection, { kind: "scale", value: 0.5, fields: "both" });
    expect(both.beforeMs).toBe(110);
    expect(both.afterMs).toBe(55);
    expect(both.changedCount).toBe(2);
    expect(both.steps[1].delayMs).toBe(999);
    await expect(validateMacosDraftSteps(source, both.steps)).resolves.toBeUndefined();
    const delayOnly = previewSchemaV2BulkTiming(steps, selection, { kind: "set", value: 7, fields: "delays" });
    expect(delayOnly.afterMs).toBe(107);
    expect(delayOnly.steps[1]).toBe(steps[1]);
    const waitOnly = previewSchemaV2BulkTiming(steps, selection, { kind: "cap", value: 30, fields: "waits" });
    expect(waitOnly.afterMs).toBe(40);
    expect(waitOnly.steps[0]).toBe(steps[0]);
  });

  it("rejects numeric overflow, invalid timing operations and absent selections", () => {
    const steps = profile().steps.slice(0, 2);
    const selected = new Set([steps[1].id]);
    expect(() => previewSchemaV2BulkTiming(steps, selected, { kind: "scale", value: 2, fields: "both" })).toThrow("range");
    expect(() => previewSchemaV2BulkTiming(steps, selected, { kind: "set", value: 0.5, fields: "both" })).toThrow("whole");
    expect(() => previewSchemaV2BulkTiming(steps, new Set(), { kind: "set", value: 0, fields: "both" })).toThrow("Select");
  });
});
