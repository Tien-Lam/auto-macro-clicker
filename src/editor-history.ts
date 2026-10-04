/** Session-only, bounded edit history. Call stack transitions after a save succeeds. */
export interface EditorHistoryLimits {
  readonly maxEntries: number;
  readonly maxBytes: number;
}

export interface EditorHistoryEntry<T> {
  readonly before: T;
  readonly after: T;
  readonly label: string;
  readonly bytes: number;
}

export interface EditorHistory<T> {
  readonly past: readonly EditorHistoryEntry<T>[];
  readonly future: readonly EditorHistoryEntry<T>[];
  readonly bytes: number;
  readonly limits: EditorHistoryLimits;
}

export function createEditorHistory<T>(
  limits: Partial<EditorHistoryLimits> = {},
): EditorHistory<T> {
  const resolved = { maxEntries: 50, maxBytes: 8 * 1024 * 1024, ...limits };
  if (!Number.isSafeInteger(resolved.maxEntries) || resolved.maxEntries < 1 ||
      !Number.isSafeInteger(resolved.maxBytes) || resolved.maxBytes < 1) {
    throw new Error("History limits must be positive safe whole numbers.");
  }
  return Object.freeze({
    past: Object.freeze([]), future: Object.freeze([]), bytes: 0,
    limits: Object.freeze(resolved),
  });
}

/** JSON-compatible editor snapshots only; timestamps and native runtime state are excluded by callers. */
export function pushEditorHistory<T>(
  history: EditorHistory<T>, before: T, after: T, label = "Edit steps",
): EditorHistory<T> {
  const beforeJson = serialize(before);
  const afterJson = serialize(after);
  // A boundary move / same-value edit must not destroy the redo branch.
  if (beforeJson === afterJson) return history;
  const bytes = new TextEncoder().encode(beforeJson).length +
    new TextEncoder().encode(afterJson).length + new TextEncoder().encode(label).length;
  // An unretainable mutation breaks continuity with older entries. Do not expose
  // an undo action whose "after" snapshot is no longer the current timeline.
  if (bytes > history.limits.maxBytes) return createEditorHistory<T>(history.limits);
  const entry = Object.freeze({
    before: freezeSnapshot(JSON.parse(beforeJson) as T),
    after: freezeSnapshot(JSON.parse(afterJson) as T), label, bytes,
  });
  const past = [...history.past, entry];
  let retainedBytes = past.reduce((sum, item) => sum + item.bytes, 0);
  while (past.length > history.limits.maxEntries || retainedBytes > history.limits.maxBytes) {
    retainedBytes -= past.shift()!.bytes;
  }
  return Object.freeze({
    past: Object.freeze(past), future: Object.freeze([]), bytes: retainedBytes,
    limits: history.limits,
  });
}

export function peekUndo<T>(history: EditorHistory<T>): { snapshot: T; label: string } | null {
  const entry = history.past[history.past.length - 1];
  return entry ? { snapshot: entry.before, label: entry.label } : null;
}

export function peekRedo<T>(history: EditorHistory<T>): { snapshot: T; label: string } | null {
  const entry = history.future[history.future.length - 1];
  return entry ? { snapshot: entry.after, label: entry.label } : null;
}

export function commitUndo<T>(history: EditorHistory<T>): EditorHistory<T> {
  const entry = history.past[history.past.length - 1];
  if (!entry) return history;
  return Object.freeze({ ...history, past: Object.freeze(history.past.slice(0, -1)),
    future: Object.freeze([...history.future, entry]) });
}

export function commitRedo<T>(history: EditorHistory<T>): EditorHistory<T> {
  const entry = history.future[history.future.length - 1];
  if (!entry) return history;
  return Object.freeze({ ...history, past: Object.freeze([...history.past, entry]),
    future: Object.freeze(history.future.slice(0, -1)) });
}

function serialize<T>(snapshot: T): string {
  const json = JSON.stringify(snapshot, (_key, value: unknown) => {
    if (value === undefined || typeof value === "function" || typeof value === "symbol" ||
        typeof value === "bigint" || (typeof value === "number" && !Number.isFinite(value))) {
      throw new Error("Editor history requires JSON-compatible snapshots without invalid numbers.");
    }
    return value;
  });
  if (json === undefined) throw new Error("Editor history requires JSON-compatible snapshots.");
  return json;
}

function freezeSnapshot<T>(snapshot: T): T {
  if (snapshot !== null && typeof snapshot === "object") {
    for (const value of Object.values(snapshot)) freezeSnapshot(value);
    Object.freeze(snapshot);
  }
  return snapshot;
}
