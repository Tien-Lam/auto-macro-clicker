import { describe, expect, it } from "vitest";
import { parseMacroBundleForMock } from "../../src/macro-bundle";
import { analyzeMacroDiagnostics } from "../../src/macro-diagnostics";
import { simulateMacroPreview } from "../../src/macro-preview";
import { createEmptyMacro, createInputStep, defaultPlayback, normalizeImportedMacro } from "../../src/macro-utils";
import { MAX_RANDOM_RADIUS_PX, randomDelaysPerRun, runConflict, runSettingsError, withPlayback } from "../../src/run-settings";
import { editorConfiguration, validateConfiguration } from "../../src/session-recovery";
import { applySimpleClicker, DEFAULT_SIMPLE_CLICKER, readSimpleClicker } from "../../src/simple-clicker";
import type { SimpleClicker } from "../../src/simple-clicker";
import type { InputStep, MacroProfile, PlaybackConfig } from "../../src/types";

const VERSION_1_1_0_FIELDS = ["repeatCount", "durationMs", "initialDelayMs", "repeatDelayMs", "timingMode", "fixedStepDelayMs"];

function macro(playback: Partial<PlaybackConfig>, ...steps: InputStep[]): MacroProfile {
  return { ...createEmptyMacro("Settings"), playback: { ...defaultPlayback(), ...playback }, steps };
}
function click(delayMs = 0, x = 0): InputStep[] {
  return (["mouseDown", "mouseUp"] as const).map((type) => ({ ...createInputStep(type), delayMs, x }) as InputStep);
}
const emptyPlan = (id: string) => ({ schemaVersion: 2 as const, key: { platform: "windows" as const, macroId: id }, rules: [] });

describe("optional run settings", () => {
  it("leaves out settings that are off, so the 1.1.0 form is unchanged", () => {
    const on = withPlayback(defaultPlayback(), { runUntilStopped: true, useCurrentPosition: true, randomDelayMs: 5, randomRadiusPx: 6 });
    expect(on).toMatchObject({ runUntilStopped: true, useCurrentPosition: true, randomDelayMs: 5, randomRadiusPx: 6 });
    const off = withPlayback(on, { runUntilStopped: false, useCurrentPosition: false, randomDelayMs: 0, randomRadiusPx: 0 });
    expect(Object.keys(off)).toEqual(VERSION_1_1_0_FIELDS);
    expect(Object.keys(normalizeImportedMacro({ playback: defaultPlayback(), steps: [] }).playback)).toEqual(VERSION_1_1_0_FIELDS);
  });

  it("imports valid settings and refuses invalid ones", () => {
    const settings = { runUntilStopped: true, repeatDelayMs: 10, randomDelayMs: 20, randomRadiusPx: 3 };
    expect(normalizeImportedMacro({ playback: settings }).playback).toMatchObject(settings);
    for (const playback of [
      { runUntilStopped: "yes" }, { useCurrentPosition: 1 }, { randomDelayMs: -1 }, { randomDelayMs: 1.5 },
      { randomRadiusPx: MAX_RANDOM_RADIUS_PX + 1 }, { runUntilStopped: true, repeatDelayMs: 9 },
    ]) expect(() => normalizeImportedMacro({ playback }), JSON.stringify(playback)).toThrow(/Import failed/);
  });

  it("keeps settings in recovery drafts and refuses unknown fields", () => {
    const draft = editorConfiguration(macro({ randomDelayMs: 20, runUntilStopped: true }));
    expect(() => validateConfiguration(draft)).not.toThrow();
    for (const extra of [{ randomRadiusPx: "3" }, { randomSeed: 1 }]) {
      expect(() => validateConfiguration({ ...draft, playback: { ...draft.playback, ...extra } })).toThrow();
    }
  });

  it("checks settings in bundles as strictly as the backend", async () => {
    const bundle = (playback: Record<string, unknown>) => {
      const profile = macro(playback as Partial<PlaybackConfig>, ...click());
      return JSON.stringify({ format: "auto-macro-clicker-bundle", bundleVersion: 1, entries: [{ entryId: "one", macro: profile, visualConditions: { ...emptyPlan(profile.id), schemaVersion: 1 } }] });
    };
    await expect(parseMacroBundleForMock(bundle({ runUntilStopped: true, repeatDelayMs: 10, randomDelayMs: 5 }))).resolves.toBeTruthy();
    for (const playback of [{ runUntilStopped: true }, { randomDelayMs: 0 }, { randomRadiusPx: 5_000 }, { randomSeed: 1 }]) {
      await expect(parseMacroBundleForMock(bundle(playback)), JSON.stringify(playback)).rejects.toThrow();
    }
  });

  it("names settings and steps that cannot run together", () => {
    expect(runSettingsError(macro({ runUntilStopped: true, repeatDelayMs: 9 }).playback)).toMatch(/10 ms/);
    expect(runConflict(macro({ runUntilStopped: true }))).toMatch(/enabled step/);
    const move = createInputStep("mouseMove");
    expect(runConflict(macro({ useCurrentPosition: true }, move, ...click()))).toMatch(/Move pointer/);
    expect(runConflict(macro({ useCurrentPosition: true }, { ...move, enabled: false }, ...click()))).toBeNull();
    expect(analyzeMacroDiagnostics(macro({ useCurrentPosition: true }, move)).findings.map((item) => item.code)).toContain("invalid-configuration");
  });

  it("counts one random wait for each new press, not for held input or double clicks", () => {
    const count = (...steps: InputStep[]) => randomDelaysPerRun(macro({ randomDelayMs: 10 }, ...steps));
    expect(count(...click())).toBe(1);
    expect(count(...click(), ...click(100))).toBe(1);
    expect(count(...click(), ...click(100), ...click(100))).toBe(2);
    expect(count(...click(), ...click(501))).toBe(2);
    expect(count(...click(), ...click(0, 50))).toBe(2);
    expect(count(createInputStep("keyDown"), ...click(), createInputStep("keyUp"), createInputStep("mouseMove"))).toBe(1);
    const clickStep = (clicks: 1 | 2) => ({ ...createInputStep("click"), clicks }) as InputStep;
    expect(count(clickStep(1), clickStep(1), clickStep(1))).toBe(2);
    expect(count(clickStep(1), clickStep(2), clickStep(1))).toBe(3);
    expect(count(createInputStep("typeText"), createInputStep("keyPress"))).toBe(2);
    // A combined step releases a held key or button, and a random wait can split a double click.
    const key = { vk: 65, scanCode: 30, extended: false };
    expect(count({ ...createInputStep("keyDown"), ...key } as InputStep, { ...createInputStep("keyPress"), ...key } as InputStep, clickStep(1))).toBe(2);
    expect(count(click()[0], clickStep(1), createInputStep("keyPress"))).toBe(2);
    expect(count(clickStep(1), createInputStep("keyPress"), clickStep(1))).toBe(2);
    expect(randomDelaysPerRun(macro({ randomDelayMs: 501 }, clickStep(1), createInputStep("keyPress"), clickStep(1)))).toBe(3);
    expect(randomDelaysPerRun(macro({}, ...click()))).toBe(0);
  });

  it("counts the random waits of every loop pass", () => {
    const count = (...steps: InputStep[]) => randomDelaysPerRun(macro({ randomDelayMs: 10 }, ...steps));
    const loop = (passes: number, ...steps: InputStep[]) => [{ ...createInputStep("loopStart"), count: passes } as InputStep, ...steps, createInputStep("loopEnd")];
    const [down, up] = click();
    expect(count(...loop(3, ...click()))).toBe(3);
    expect(count(...loop(3, ...click(), ...loop(4, ...click(), ...click())), ...click(501))).toBe(16);
    expect(count(...loop(3, ...click()).map((step) => step.type === "loopEnd" ? { ...step, enabled: false } : step))).toBe(1);
    // The button is down only at the start of the first pass.
    expect(count(down, ...loop(3, up, createInputStep("keyPress")))).toBe(4);
    expect(count(createInputStep("keyDown"), ...loop(3, ...click()))).toBe(1);
    let deep: InputStep[] = click();
    for (let depth = 0; depth < 60; depth++) deep = loop(1_000_000, ...deep);
    expect(count(...deep)).toBe(Number.MAX_SAFE_INTEGER);
    expect(analyzeMacroDiagnostics(macro({ randomDelayMs: 10 }, ...deep)).duration.longestTotalMs).toBeNull();
    const { duration } = analyzeMacroDiagnostics(macro({ randomDelayMs: 10 }, ...loop(3, ...click())));
    expect(duration).toMatchObject({ estimatedTotalMs: 2, longestTotalMs: 32 });
  });
});

describe("estimates and previews of endless and random runs", () => {
  it("says that a run has no end, unless it has a time limit", () => {
    const endless = macro({ runUntilStopped: true, repeatDelayMs: 50, initialDelayMs: 200 }, ...click());
    const { duration } = analyzeMacroDiagnostics(endless);
    expect(duration).toMatchObject({ endless: true, repeatCount: null, estimatedTotalMs: null });
    expect(duration.notes[0]).toMatch(/no end/);
    expect(duration.notes.join()).not.toMatch(/safe display range/);
    endless.playback.durationMs = 1_000;
    expect(analyzeMacroDiagnostics(endless).duration).toMatchObject({ endless: false, repeatCount: null, estimatedTotalMs: 1_200, longestTotalMs: 1_200 });
  });

  it("gives the shortest and longest length of a random run", () => {
    const random = macro({ repeatCount: 3, repeatDelayMs: 10, randomDelayMs: 100 }, ...click(5));
    const { duration } = analyzeMacroDiagnostics(random);
    expect(duration).toMatchObject({ perRunMs: 10, estimatedTotalMs: 50, longestTotalMs: 350, endless: false });
    expect(duration.notes[0]).toMatch(/random/);
    random.playback.durationMs = 120;
    expect(analyzeMacroDiagnostics(random).duration).toMatchObject({ estimatedTotalMs: 50, longestTotalMs: 120 });
  });

  it("previews the first runs of an endless macro and names what is random", () => {
    const endless = macro({ runUntilStopped: true, repeatDelayMs: 50, useCurrentPosition: true, randomDelayMs: 30, randomRadiusPx: 4 }, ...click());
    const preview = simulateMacroPreview(endless, emptyPlan(endless.id), {}, 3);
    expect(preview).toMatchObject({ status: "truncated", configuredRuns: null, completedRuns: 3 });
    expect(preview.reason).toMatch(/until stopped/);
    expect(preview.notes).toHaveLength(4);
    expect(preview.events[0].description).toBe("Left button down at the current pointer position");
    const ordinary = macro({}, ...click());
    expect(simulateMacroPreview(ordinary, emptyPlan(ordinary.id)).notes).toEqual([]);
    expect(() => simulateMacroPreview(macro({ runUntilStopped: true }, ...click()), emptyPlan("x"))).toThrow(/10 ms/);
  });
});

describe("simple clicker", () => {
  const settings: SimpleClicker = { intervalMs: 25, button: "right", doubleClick: true, point: { x: -5, y: 70 }, clicks: 12, startDelayMs: 0, randomDelayMs: 8, randomRadiusPx: 2 };

  it("is an ordinary macro that reads back as the same settings", () => {
    for (const clicker of [settings, DEFAULT_SIMPLE_CLICKER]) {
      const profile = applySimpleClicker(createEmptyMacro("Clicker"), clicker);
      expect(readSimpleClicker(profile)).toEqual(clicker);
      expect(runSettingsError(profile.playback)).toBeNull();
      expect(runConflict(profile)).toBeNull();
      expect(analyzeMacroDiagnostics(profile).findings).toEqual([]);
    }
  });

  it("keeps the identity, trigger and remaining step IDs when it is updated", () => {
    const first = { ...applySimpleClicker(createEmptyMacro("Mine"), settings), trigger: { kind: "hotkey" as const, combo: "Ctrl+Alt+P" } };
    const next = applySimpleClicker(first, { ...settings, doubleClick: false });
    expect(next).toMatchObject({ id: first.id, name: "Mine", trigger: first.trigger });
    expect(next.steps.map((step) => step.id)).toEqual(first.steps.slice(0, 2).map((step) => step.id));
  });

  it("does not claim macros with other steps", () => {
    const profile = applySimpleClicker(createEmptyMacro(), settings);
    expect(readSimpleClicker({ ...profile, steps: profile.steps.slice(0, 3) })).toBeNull();
    expect(readSimpleClicker({ ...profile, steps: profile.steps.map((step, index) => index ? step : { ...step, delayMs: 4 }) })).toBeNull();
    expect(readSimpleClicker(createEmptyMacro())).toBeNull();
  });
});
