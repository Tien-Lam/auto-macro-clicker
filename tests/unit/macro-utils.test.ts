import { describe, expect, it } from "vitest";
import {
  CURRENT_MACRO_SCHEMA_VERSION,
  UNVERSIONED_LEGACY_SCHEMA_VERSION,
  classifyImportedMacroJson,
  createEmptyMacro,
  createInputStep,
  indexesAreContiguous,
  insertInputSteps,
  moveSelectedInputSteps,
  parseImportedMacroJson,
  replaceInputSteps,
  stepMatchesFilter,
  stepDetail,
  stepTitle,
  targetLabel,
  triggerLabel,
  validateInputStep,
} from "../../src/macro-utils";

describe("macro utilities", () => {
  it("creates a default macro profile", () => {
    const macro = createEmptyMacro("Smoke");

    expect(macro.name).toBe("Smoke");
    expect(macro.schemaVersion).toBe(CURRENT_MACRO_SCHEMA_VERSION);
    expect(macro.target).toEqual({ kind: "global" });
    expect(macro.trigger).toEqual({ kind: "manual" });
    expect(macro.playback.repeatCount).toBe(1);
    expect(macro.steps).toEqual([]);
  });

  it("inserts, replaces, and moves stable step records", () => {
    const one = { ...createInputStep("wait"), id: "one" };
    const two = { ...createInputStep("wait"), id: "two" };
    const three = { ...createInputStep("wait"), id: "three" };
    const inserted = { ...createInputStep("mouseMove"), id: "inserted" };

    expect(insertInputSteps([one, three], 1, [two]).map((step) => step.id)).toEqual([
      "one", "two", "three",
    ]);
    expect(
      moveSelectedInputSteps([one, two, three], new Set(["two", "three"]), "up").map(
        (step) => step.id,
      ),
    ).toEqual(["two", "three", "one"]);
    expect(
      replaceInputSteps([one, two, three], new Set(["two"]), [inserted]).map(
        (step) => step.id,
      ),
    ).toEqual(["one", "inserted", "three"]);
  });

  it("rejects ambiguous range operations and filters searchable step attributes", () => {
    const one = { ...createInputStep("keyDown"), id: "one", label: "Space" };
    const two = { ...createInputStep("wait"), id: "two" };
    const three = { ...createInputStep("mouseMove"), id: "three" };

    expect(indexesAreContiguous([1, 2, 3])).toBe(true);
    expect(indexesAreContiguous([0, 2])).toBe(false);
    expect(() => moveSelectedInputSteps([one, two, three], new Set(["one", "three"]), "down"))
      .toThrow("contiguous");
    expect(stepMatchesFilter(one, "space")).toBe(true);
    expect(stepMatchesFilter(two, "wait")).toBe(true);
    expect(stepMatchesFilter(three, "keyboard")).toBe(false);
    if (three.type !== "mouseMove") throw new Error("expected mouse move fixture");
    expect(validateInputStep({ ...three, x: 2_147_483_648 })).toContain("32-bit");
  });

  it("formats step labels and details", () => {
    const step = {
      type: "keyDown",
      id: "step-1",
      enabled: true,
      delayMs: 20,
    vk: 65,
    scanCode: 30,
    extended: false,
    label: "A",
    } as const;

    expect(stepTitle(step)).toBe("Key down A");
    expect(stepDetail(step)).toBe("VK 65 / scan 30");
  });

  it("formats target and trigger labels", () => {
    expect(targetLabel({ kind: "global" })).toBe("Global");
    expect(triggerLabel({ kind: "hotkey", combo: "Ctrl+Alt+P" })).toBe("Ctrl+Alt+P");
  });

  it("reports invalid imported JSON with a friendly message", () => {
    expect(() => parseImportedMacroJson("{")).toThrow(
      "Import failed: the selected file is not valid JSON.",
    );
  });

  it("routes schema v2 raw JSON to the native validator without normalizing it", () => {
    const raw = '{"schemaVersion":2,"platform":"macos","id":"raw-v2"}';

    expect(classifyImportedMacroJson(raw)).toEqual({ kind: "schemaV2", raw });
    expect(() => parseImportedMacroJson(raw)).toThrow("native storage boundary");
  });

  it("normalizes legacy imported macros to the current schema", () => {
    const macro = parseImportedMacroJson(
      JSON.stringify({
        name: "Legacy",
        playback: { repeatCount: 3 },
        steps: [
          {
            type: "wait",
            durationMs: 250,
          },
        ],
      }),
    );

    expect(macro.schemaVersion).toBe(CURRENT_MACRO_SCHEMA_VERSION);
    expect(UNVERSIONED_LEGACY_SCHEMA_VERSION).toBe(1);
    expect(macro.name).toBe("Legacy");
    expect(macro.target).toEqual({ kind: "global" });
    expect(macro.trigger).toEqual({ kind: "manual" });
    expect(macro.playback.repeatCount).toBe(3);
    expect(macro.playback.repeatDelayMs).toBe(0);
    expect(macro.steps[0]).toMatchObject({
      type: "wait",
      enabled: true,
      delayMs: 0,
      durationMs: 250,
    });
  });

  it("keeps the values of legacy snake_case fields", () => {
    const macro = parseImportedMacroJson(
      JSON.stringify({
        target: { kind: "window", hwnd: 7, process_id: 42, exe_name: "app.exe", exe_path: "C:\\app.exe", process_started_at: "123", title: "App" },
        steps: [
          { type: "keyDown", delay_ms: 5000, vk: 65, scan_code: 30, label: "A" },
          { type: "wait", delay_ms: 0, duration_ms: 123000 },
        ],
      }),
    );

    expect(macro.target).toEqual({
      kind: "window", hwnd: 7, processId: 42, exeName: "app.exe", exePath: "C:\\app.exe", processStartedAt: "123", title: "App",
    });
    expect(macro.steps[0]).toMatchObject({ delayMs: 5000, scanCode: 30 });
    expect(macro.steps[1]).toMatchObject({ durationMs: 123000 });
  });

  it("normalizes playback timing to explicit runs and one Wait duration", () => {
    const macro = parseImportedMacroJson(
      JSON.stringify({
        playback: { repeatCount: null, durationMs: 0 },
        steps: [{ type: "wait", delayMs: 900, durationMs: 250 }],
      }),
    );

    expect(macro.playback.repeatCount).toBe(1);
    expect(macro.playback.durationMs).toBeNull();
    expect(macro.steps[0]).toMatchObject({
      type: "wait",
      delayMs: 0,
      durationMs: 250,
    });
  });

  it("rejects unsupported imported schema versions", () => {
    expect(() =>
      parseImportedMacroJson(
        JSON.stringify({
          schemaVersion: 99,
          name: "Future macro",
        }),
      ),
    ).toThrow("is not supported");
  });

  it("rejects unsupported imported step types", () => {
    expect(() =>
      parseImportedMacroJson(
        JSON.stringify({
          name: "Bad macro",
          steps: [{ type: "drag" }],
        }),
      ),
    ).toThrow("unsupported type 'drag'");
  });

  it("rejects unsupported imported hotkeys before save", () => {
    expect(() =>
      parseImportedMacroJson(
        JSON.stringify({
          trigger: { kind: "hotkey", combo: "Ctrl+Alt+Unsupported" },
        }),
      ),
    ).toThrow("hotkey 'Ctrl+Alt+Unsupported' is not supported");
  });

  it("rejects unsupported imported gamepad buttons before save", () => {
    expect(() =>
      parseImportedMacroJson(
        JSON.stringify({
          trigger: { kind: "gamepadButton", button: "LaunchMissiles" },
        }),
      ),
    ).toThrow("gamepad button 'LaunchMissiles' is not supported");
  });

  it("normalizes imported numbers to backend-safe ranges", () => {
    const macro = parseImportedMacroJson(
      JSON.stringify({
        playback: { repeatCount: 9_999_999_999 },
        steps: [
          {
            type: "keyDown",
            vk: 70_000,
            scanCode: 65_535,
            label: "Oversized",
          },
          {
            type: "mouseMove",
            x: -9_999_999_999,
            y: 9_999_999_999,
          },
        ],
      }),
    );

    expect(macro.playback.repeatCount).toBe(4_294_967_295);
    expect(macro.steps[0]).toMatchObject({
      vk: 65_535,
      scanCode: 65_535,
    });
    expect(macro.steps[1]).toMatchObject({
      x: -2_147_483_648,
      y: 2_147_483_647,
    });
  });

  it("rejects scan codes that do not fit the backend model", () => {
    expect(() =>
      parseImportedMacroJson(
        JSON.stringify({ steps: [{ type: "keyDown", vk: 65, scanCode: 65_536 }] }),
      ),
    ).toThrow("step 1 scanCode must be an integer from 0 to 65535");
  });

  it("rejects unknown target and trigger kinds instead of coercing them", () => {
    expect(() =>
      parseImportedMacroJson(JSON.stringify({ target: { kind: "foreground" } })),
    ).toThrow("target kind 'foreground' is not supported");
    expect(() =>
      parseImportedMacroJson(JSON.stringify({ trigger: { kind: "schedule" } })),
    ).toThrow("trigger kind 'schedule' is not supported");
  });

  it("rejects unknown timing modes instead of coercing them", () => {
    expect(() =>
      parseImportedMacroJson(
        JSON.stringify({ playback: { timingMode: "accelerated" } }),
      ),
    ).toThrow("timing mode 'accelerated' is not supported");
  });

  it("rejects missing and unknown imported mouse buttons", () => {
    expect(() =>
      parseImportedMacroJson(
        JSON.stringify({ steps: [{ type: "mouseDown", button: "primary" }] }),
      ),
    ).toThrow("mouse button 'primary' is not supported");
    expect(() =>
      parseImportedMacroJson(JSON.stringify({ steps: [{ type: "mouseUp" }] })),
    ).toThrow("mouse button 'undefined' is not supported");
  });

  it("rejects empty imported trigger bindings", () => {
    expect(() =>
      parseImportedMacroJson(JSON.stringify({ trigger: { kind: "hotkey", combo: "" } })),
    ).toThrow("hotkey trigger must include");
    expect(() =>
      parseImportedMacroJson(
        JSON.stringify({ trigger: { kind: "gamepadButton", button: "" } }),
      ),
    ).toThrow("gamepad trigger must include");
  });

  it("rejects non-string gamepad devices instead of broadening to any device", () => {
    expect(() =>
      parseImportedMacroJson(
        JSON.stringify({
          trigger: { kind: "gamepadButton", device: 123, button: "South" },
        }),
      ),
    ).toThrow("gamepad device must be a string or null");
  });

  it("preserves extended keys and defaults legacy keys to non-extended", () => {
    const macro = parseImportedMacroJson(
      JSON.stringify({
        steps: [
          { type: "keyDown", vk: 17, scanCode: 29, extended: true },
          { type: "keyUp", vk: 65, scanCode: 30 },
        ],
      }),
    );

    expect(macro.steps[0]).toMatchObject({ extended: true });
    expect(macro.steps[1]).toMatchObject({ extended: false });
  });

  it("preserves durable window identity and marks legacy targets for reselection", () => {
    const current = parseImportedMacroJson(
      JSON.stringify({
        target: {
          kind: "window",
          hwnd: 123,
          processId: 456,
          exeName: "editor.exe",
          exePath: "C:\\Apps\\editor.exe",
          processStartedAt: "133700000000000001",
          title: "Editor",
        },
      }),
    );
    expect(current.target).toMatchObject({
      exePath: "C:\\Apps\\editor.exe",
      processStartedAt: "133700000000000001",
    });

    const legacy = parseImportedMacroJson(
      JSON.stringify({
        target: {
          kind: "window",
          hwnd: 123,
          processId: 456,
          exeName: "editor.exe",
          title: "Editor",
        },
      }),
    );
    expect(legacy.target).toMatchObject({ exePath: "", processStartedAt: "" });
  });

  it("assigns fresh step ids during import normalization", () => {
    const macro = parseImportedMacroJson(
      JSON.stringify({
        steps: [
          { type: "wait", id: "same", durationMs: 100 },
          { type: "wait", id: "same", durationMs: 200 },
        ],
      }),
    );

    expect(macro.steps[0].id).not.toBe("same");
    expect(macro.steps[1].id).not.toBe("same");
    expect(macro.steps[0].id).not.toBe(macro.steps[1].id);
  });
});
