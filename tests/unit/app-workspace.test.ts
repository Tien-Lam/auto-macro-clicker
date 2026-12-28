import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { newClicker } from "../../src/app/clicker-view";
import { Workspace } from "../../src/app/workspace";
import { failClosedPlatformCapabilities } from "../../src/capability-policy";
import { createEmptyMacro, createInputStep } from "../../src/macro-utils";
import type { InputStep, MacroProfile } from "../../src/types";
import type { VisualPlan } from "../../src/visual-conditions";

const engine = vi.hoisted(() => ({
  macros: [] as unknown[], listeners: new Map<string, (event: { payload: unknown }) => void>(),
  calls: [] as { command: string; args: Record<string, unknown> }[], answers: {} as Record<string, (args: Record<string, unknown>) => unknown>,
}));
vi.mock("../../src/ipc", () => {
  const invoke = async (command: string, args: Record<string, unknown> = {}) => {
    engine.calls.push({ command, args });
    return engine.answers[command]?.(args);
  };
  return {
    invoke,
    listen: async (event: string, handle: (event: { payload: unknown }) => void) => { engine.listeners.set(event, handle); return () => engine.listeners.delete(event); },
    getPlatformCapabilities: async () => failClosedPlatformCapabilities("test"),
    listInactiveSchemaV1: async () => [], listInactiveSchemaV2: async () => [], listRemovedMacros: async () => [],
    getPlaybackProgress: async () => null,
    finishClosing: () => invoke("finish_closing"),
    getFinalCandidateGateState: async () => ({ enabled: false }),
    saveMacroWithConditions: (macroProfile: unknown, plan: unknown) => invoke("save_macro_with_conditions", { macroProfile, plan }),
  };
});

const wait = (id: string): InputStep => ({ ...createInputStep("wait"), id });
const clone = <T>(value: T): T => structuredClone(value);
let app: Workspace;
const send = (event: string, payload: unknown) => engine.listeners.get(event)!({ payload });
const saves = () => engine.calls.filter(({ command }) => command.startsWith("save_macro")).map(({ args }) => args.macroProfile as MacroProfile);
const macro = (id = "one") => app.macro(id)!;
const save = (id = "one") => app.state.saves.get(id);
const settle = () => vi.advanceTimersByTimeAsync(1_000);

beforeEach(async () => {
  vi.useFakeTimers();
  vi.stubGlobal("window", globalThis);
  engine.calls.length = 0;
  const one = { ...createEmptyMacro("One"), id: "one", steps: [wait("a"), wait("b")] };
  const two = { ...createEmptyMacro("Two"), id: "two", steps: [wait("c")], trigger: { kind: "hotkey" as const, combo: "F6" } };
  const store = (args: Record<string, unknown>) => clone(args.macroProfile);
  engine.answers = {
    list_macros: () => clone([one, two]), list_targets: () => [], gamepad_status: () => ({ revision: 1, availability: "ready", devices: [], registrations: [] }),
    list_hotkey_statuses: () => [], playback_status: () => ({ state: "idle", macroId: null }), recording_status: () => ({ active: false }),
    emergency_stop_hotkey: () => ({ hotkey: "Ctrl+Alt+Esc", generation: 4, registered: true, error: null }), trigger_health_status: () => ({ revision: 1, dispatchEnabled: true, error: null }),
    schedule_status: () => ({ revision: 1, paused: false, skips: [] }),
    get_visual_conditions: ({ key }) => ({ schemaVersion: 2, key, rules: [] }), save_macro: store, save_macro_with_conditions: store,
  };
  app = new Workspace();
  app.connect();
  await settle();
  expect(app.state.hydrated).toBe(true);
});
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

describe("saving by itself", () => {
  it("saves typed letters once, a moment later, as one change to undo", async () => {
    for (const name of ["N", "Ne", "New"]) app.edit("one", { name }, { mergeKey: "name" });
    expect(saves()).toEqual([]);
    expect(save()?.state).toBe("waiting");
    await settle();
    expect(saves().map(({ name }) => name)).toEqual(["New"]);
    expect(save()?.state).toBe("saved");
    app.undo("one");
    expect(macro().name).toBe("One");
    await settle();
    app.redo("one");
    expect(macro().name).toBe("New");
  });
  it("saves before the screen is used, and again what was refused meanwhile", async () => {
    let screenInUse = false;
    engine.answers.save_macro = (args) => {
      if (screenInUse) throw new Error("wait for the screen picker");
      return clone(args.macroProfile);
    };
    app.edit("one", { name: "Before" });
    const picked = await app.whileUsingScreen(async () => {
      expect(saves().map(({ name }) => name)).toEqual(["Before"]);
      screenInUse = true;
      app.edit("one", { name: "Meanwhile" });
      await settle();
      expect(save()?.state).toBe("failed");
      screenInUse = false;
      return "a place";
    });
    expect(picked).toBe("a place");
    expect(save()?.state).toBe("saved");
    expect(saves().map(({ name }) => name).pop()).toBe("Meanwhile");
  });
  it("saves what was refused also when the pick fails", async () => {
    await expect(app.whileUsingScreen(async () => {
      app.edit("two", { name: "Kept" });
      throw new Error("The picker did not open");
    })).rejects.toThrow("did not open");
    expect(save("two")?.state).toBe("saved");
  });
  it("saves at once when the window closes, and closes it only then", async () => {
    let finish = () => {};
    engine.answers.save_macro = (args) => new Promise((resolve) => { finish = () => resolve(clone(args.macroProfile)); });
    const closed = () => engine.calls.some(({ command }) => command === "finish_closing");
    app.edit("one", { name: "Last change" });
    send("app:closing", null);
    await vi.advanceTimersByTimeAsync(0);
    expect(saves().map(({ name }) => name)).toEqual(["Last change"]);
    expect(closed()).toBe(false);
    finish();
    await vi.advanceTimersByTimeAsync(0);
    expect(save()?.state).toBe("saved");
    expect(closed()).toBe(true);
  });
  it("closes also when a change can’t be saved, and keeps that change for the next start", async () => {
    const capture = vi.fn();
    app.useRecovery({ active: new Map(), capture, remove: vi.fn(), discard: vi.fn() });
    app.edit("one", { name: " " });
    app.edit("two", { name: "Fine" });
    send("app:closing", null);
    await vi.advanceTimersByTimeAsync(0);
    expect(saves().map(({ name }) => name)).toEqual(["Fine"]);
    expect(capture).toHaveBeenCalledWith(expect.objectContaining({ id: "configuration:one", draft: expect.objectContaining({ name: " " }) }));
    await settle();
    expect(engine.calls.filter(({ command }) => command === "finish_closing")).toHaveLength(1);
  });
  it("does not lose a change that is made while an older one is being saved", async () => {
    let finish = () => {};
    engine.answers.save_macro = (args) => new Promise((resolve) => { finish = () => resolve(clone(args.macroProfile)); });
    app.edit("one", { name: "First" });
    await vi.advanceTimersByTimeAsync(450);
    app.edit("one", { name: "Second" });
    finish();
    await vi.advanceTimersByTimeAsync(0);
    expect(macro().name).toBe("Second");
    expect(save()?.state).toBe("waiting");
    await vi.advanceTimersByTimeAsync(450);
    finish();
    await settle();
    expect(saves().map(({ name }) => name)).toEqual(["First", "Second"]);
    expect(save()?.state).toBe("saved");
  });
  it("keeps an unusable change on the screen, says why, and does not save it", async () => {
    app.edit("one", { name: " " });
    await settle();
    expect(saves()).toEqual([]);
    expect(save()).toEqual({ state: "invalid", reason: "it needs a name" });
    expect(await app.flush("one")).toBe(false);
  });
  it("tries again after a save that failed", async () => {
    const works = engine.answers.save_macro;
    engine.answers.save_macro = () => { throw new Error("The disk is full."); };
    app.edit("one", { name: "New" });
    await settle();
    expect(save()).toEqual({ state: "failed", reason: "The disk is full." });
    engine.answers.save_macro = works;
    await app.retrySave("one");
    expect(save()?.state).toBe("saved");
  });
  it("saves steps and checks together", async () => {
    app.openMacro("one");
    await settle();
    const plan: VisualPlan = { ...app.state.plans.get("one")!, rules: [{ id: "rule", beforeStepId: "a", enabled: true, detector: { kind: "chance", percent: 50 }, onMatch: { kind: "continue" }, onMismatch: { kind: "skip" } }] };
    app.edit("one", { plan }, { label: "Check added" });
    await settle();
    expect(engine.calls.filter(({ command }) => command.startsWith("save_macro")).map(({ command }) => command)).toEqual(["save_macro_with_conditions"]);
    app.state.toast!.action!.run();
    expect(app.state.plans.get("one")!.rules).toEqual([]);
  });
});

describe("what a change may not do", () => {
  it("changes nothing while a macro runs", () => {
    send("playback:state", { state: "running", macroId: "two" });
    expect(app.edit("one", { name: "New" })).toBe(false);
    app.undo("one");
    expect(macro().name).toBe("One");
  });
  it("keeps the old shortcut when the new one is refused", async () => {
    engine.answers.save_macro = () => { throw new Error("Another app has F9."); };
    expect(await app.turnOnTrigger("two", { kind: "hotkey", combo: "F9" })).toBe("Another app has F9.");
    expect(macro("two").trigger).toEqual({ kind: "hotkey", combo: "F6" });
    expect(app.state.histories.get("two")?.past).toEqual([]);
  });
  it("does not take a shortcut back from another macro on undo", async () => {
    await app.turnOnTrigger("two", { kind: "manual" });
    await app.turnOnTrigger("one", { kind: "hotkey", combo: "F6" });
    app.undo("two");
    expect(macro("two").trigger).toEqual({ kind: "manual" });
  });
  it("forgets a new macro that was never changed or started", async () => {
    app.addFresh({ ...newClicker("My clicker"), id: "fresh" });
    app.open({ name: "home" });
    expect(app.macro("fresh")).toBeNull();
    app.addFresh({ ...newClicker("My clicker"), id: "kept" });
    app.edit("kept", { name: "Mine" });
    app.open({ name: "home" });
    await settle();
    expect(app.macro("kept")?.name).toBe("Mine");
    expect(saves().map(({ id }) => id)).toEqual(["kept"]);
  });
});

describe("running and recording", () => {
  it("saves what is on the screen before it starts, and starts nothing after a failed save", async () => {
    app.edit("one", { name: "New" });
    await app.start("one");
    expect(engine.calls.map(({ command }) => command).filter((command) => ["save_macro", "play_macro"].includes(command))).toEqual(["save_macro", "play_macro"]);
    send("playback:state", { state: "idle", macroId: null });
    engine.calls.length = 0;
    engine.answers.save_macro = () => { throw new Error("no"); };
    app.edit("one", { name: "Newer" });
    await app.start("one");
    expect(engine.calls.some(({ command }) => command === "play_macro")).toBe(false);
  });
  it("does not start after the stop keys were pressed while it was still saving", async () => {
    let finish = () => {};
    engine.answers.save_macro = (args) => new Promise((resolve) => { finish = () => resolve(clone(args.macroProfile)); });
    app.edit("one", { name: "New" });
    const started = app.start("one");
    await vi.advanceTimersByTimeAsync(0);
    send("emergency-stop:fired", { generation: 5, recordingDraftRetained: false });
    finish();
    await started;
    expect(engine.calls.some(({ command }) => command === "play_macro")).toBe(false);
  });
  it("adds a recording to the steps, and undo takes it out again", async () => {
    engine.answers.start_recording = () => ({ active: true, sessionId: "session", steps: [] });
    engine.answers.finish_recording = () => ({ ...clone(macro()), steps: [wait("a"), wait("b"), wait("new")] });
    await app.record({ macroId: "one", edit: { kind: "insert", index: 2 } });
    send("recording:event", { sessionId: "session", step: wait("new") });
    send("recording:event", { sessionId: "an older one", step: wait("other") });
    await vi.advanceTimersByTimeAsync(60);
    expect(app.state.recording?.steps.map(({ id }) => id)).toEqual(["new"]);
    expect(app.edit("one", { name: "New" })).toBe(false);
    await app.finishRecording();
    expect(macro().steps.map(({ id }) => id)).toEqual(["a", "b", "new"]);
    app.undo("one");
    expect(macro().steps.map(({ id }) => id)).toEqual(["a", "b"]);
  });
  it("leaves no empty macro behind when nothing was recorded", async () => {
    engine.answers.start_recording = () => ({ active: true, sessionId: "session", steps: [] });
    engine.answers.finish_recording = () => clone(app.state.macros[0]);
    await app.record(null);
    const { macroId } = app.state.recording!;
    await app.finishRecording();
    expect(app.macro(macroId)).toBeNull();
    expect(engine.calls.filter(({ command }) => command === "delete_macro").map(({ args }) => args.id)).toEqual([macroId]);
  });
});
