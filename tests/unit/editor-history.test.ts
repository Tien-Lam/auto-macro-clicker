import { describe, expect, it } from "vitest";
import {
  createEditorHistory, pushEditorHistory, peekUndo, peekRedo, commitUndo, commitRedo,
} from "../../src/editor-history";

describe("bounded editor history", () => {
  it("captures immutable independent snapshots and label", () => {
    const before = [{ id: "one", delayMs: 10 }];
    const after = [{ id: "one", delayMs: 20 }];
    const empty = createEditorHistory<typeof before>();
    const history = pushEditorHistory(empty, before, after, "Change timing");
    before[0].delayMs = 99;
    after.push({ id: "two", delayMs: 0 });
    expect(empty.past).toHaveLength(0);
    expect(peekUndo(history)).toEqual({ snapshot: [{ id: "one", delayMs: 10 }], label: "Change timing" });
    expect(Object.isFrozen(peekUndo(history)!.snapshot[0])).toBe(true);
    expect(peekRedo(commitUndo(history))!.snapshot).toEqual([{ id: "one", delayMs: 20 }]);
  });

  it("inspection leaves stacks untouched when persistence rejects", async () => {
    const history = pushEditorHistory(createEditorHistory<number[]>(), [1], [2]);
    const candidate = peekUndo(history);
    await expect(Promise.reject(new Error("write failed"))).rejects.toThrow("write failed");
    expect(peekUndo(history)).toEqual(candidate);
    expect(history.future).toHaveLength(0);
    const undone = commitUndo(history);
    expect(peekUndo(undone)).toBeNull();
    expect(peekRedo(undone)!.snapshot).toEqual([2]);
    expect(commitRedo(undone)).toEqual(history);
  });

  it("preserves redo for no-op but discards it after a new edit", () => {
    const first = pushEditorHistory(createEditorHistory<number[]>(), [1], [2]);
    const undone = commitUndo(first);
    expect(pushEditorHistory(undone, [1], [1])).toBe(undone);
    const branched = pushEditorHistory(undone, [1], [3]);
    expect(peekRedo(branched)).toBeNull();
    expect(peekUndo(branched)!.snapshot).toEqual([1]);
  });

  it("keeps count and encoded snapshot budget bounded across undo/redo", () => {
    let history = createEditorHistory<number>({ maxEntries: 2, maxBytes: 200 });
    history = pushEditorHistory(history, 0, 1);
    history = pushEditorHistory(history, 1, 2);
    history = pushEditorHistory(history, 2, 3);
    expect(history.past.map((entry) => entry.before)).toEqual([1, 2]);
    const undone = commitUndo(commitUndo(history));
    expect(undone.past).toHaveLength(0);
    expect(undone.future).toHaveLength(2);
    expect(undone.bytes).toBe(history.bytes);
    expect(commitUndo(undone)).toBe(undone);
    expect(commitRedo(history)).toBe(history);

    let tiny = createEditorHistory<string>({ maxEntries: 50, maxBytes: 25 });
    tiny = pushEditorHistory(tiny, "a", "b", "");
    tiny = pushEditorHistory(tiny, "b", "123456789", "");
    expect(tiny.bytes).toBeLessThanOrEqual(25);
    expect(tiny.past).toHaveLength(2);
    tiny = pushEditorHistory(tiny, "123456789", "0123456789", "");
    expect(tiny.past).toHaveLength(1);
    expect(tiny.bytes).toBe(23);
  });

  it("clears discontinuous history when a changed snapshot cannot fit", () => {
    const history = pushEditorHistory(createEditorHistory<string>({ maxBytes: 30 }), "a", "b");
    const oversized = pushEditorHistory(history, "b", "x".repeat(100));
    expect(oversized.past).toHaveLength(0);
    expect(oversized.future).toHaveLength(0);
    expect(oversized.bytes).toBe(0);
  });

  it("counts multibyte text correctly and rejects invalid limits", () => {
    const history = pushEditorHistory(createEditorHistory<string>(), "😀", "é", "");
    expect(history.bytes).toBe(10);
    for (const value of [0, -1, 1.5, NaN, Infinity, Number.MAX_SAFE_INTEGER + 1]) {
      expect(() => createEditorHistory({ maxBytes: value })).toThrow("limits");
      expect(() => createEditorHistory({ maxEntries: value })).toThrow("limits");
    }
    expect(() => pushEditorHistory(createEditorHistory<undefined>(), undefined, undefined))
      .toThrow("JSON-compatible");
    expect(() => pushEditorHistory(createEditorHistory<number[]>(), [0], [NaN])).toThrow("invalid numbers");
  });
});
