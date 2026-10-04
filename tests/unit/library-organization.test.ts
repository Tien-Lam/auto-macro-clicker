import { describe, expect, it } from "vitest";
import {
  LIBRARY_METADATA_STORAGE_KEY,
  emptyLibraryMetadata,
  libraryEntryKey,
  loadLibraryMetadata,
  metadataForEntry,
  normalizeLibraryTags,
  organizeLibrary,
  parseLibraryMetadata,
  persistLibraryMetadata,
  serializeLibraryMetadata,
} from "../../src/library-organization";
import type { LibraryEntry, LibraryMetadata, LibraryOptions } from "../../src/library-organization";

const activeKey = (id: string) => libraryEntryKey({ kind: "active", id });
const inactiveKey = (storageKey: string) => libraryEntryKey({ kind: "inactive", storageKey });
const options: LibraryOptions = { query: "", sort: "name", favoritesOnly: false };

describe("device-local library organization", () => {
  it("keeps active IDs and inactive storage identities separate, including separator and JSON characters", () => {
    expect(activeKey("same")).not.toBe(inactiveKey("same"));
    expect(activeKey('inactive:foo"\\')).not.toBe(inactiveKey('active:foo"\\'));
    const metadata = emptyLibraryMetadata();
    metadata[activeKey("same")] = { favorite: true, tags: ["Work"] };
    metadata[inactiveKey("same")] = { favorite: false, tags: ["Archived"] };
    const restored = parseLibraryMetadata(serializeLibraryMetadata(metadata));
    expect(metadataForEntry(restored, activeKey("same"))).toEqual({ favorite: true, tags: ["Work"] });
    expect(metadataForEntry(restored, inactiveKey("same"))).toEqual({ favorite: false, tags: ["Archived"] });
  });

  it("normalizes whitespace, deduplicates case-insensitively, preserves the first display spelling", () => {
    expect(normalizeLibraryTags(["  Work  ", "work", " Two   words ", "", "Games"]))
      .toEqual(["Work", "Two words", "Games"]);
    expect(() => normalizeLibraryTags(["x".repeat(65)])).toThrow("64");
    expect(() => normalizeLibraryTags(Array.from({ length: 33 }, (_, i) => String(i))))
      .toThrow("32");
    expect(() => normalizeLibraryTags(["a,b"])).toThrow("commas");
    expect(() => normalizeLibraryTags(["a\0b"])).toThrow("control");
  });

  it("filters by all search words across name, existing descriptions and tags, and favorites", () => {
    const entries: LibraryEntry[] = [
      { key: activeKey("one"), name: "Alpha", searchText: "Ctrl+Alt+P" },
      { key: inactiveKey("two"), name: "Beta", searchText: "macos inactive" },
      { key: activeKey("three"), name: "Gamma" },
    ];
    const metadata = emptyLibraryMetadata();
    metadata[activeKey("one")] = { favorite: true, tags: ["Work"] };
    metadata[inactiveKey("two")] = { favorite: true, tags: ["Work", "Games"] };
    expect(organizeLibrary(entries, metadata, { ...options, query: "WORK beta" }))
      .toEqual([entries[1]]);
    expect(organizeLibrary(entries, metadata, { ...options, query: "macos games", favoritesOnly: true }))
      .toEqual([entries[1]]);
    expect(organizeLibrary(entries, metadata, { ...options, query: "ctrl+alt" })).toEqual([entries[0]]);
    expect(organizeLibrary(entries, metadata, { ...options, favoritesOnly: true }))
      .toEqual([entries[0], entries[1]]);
    expect(organizeLibrary(entries, metadata, { ...options, query: "missing" })).toEqual([]);
  });

  it("sorts combined active/inactive entries deterministically without mutating them", () => {
    const entries: LibraryEntry[] = [
      { key: activeKey("z"), name: "alpha", updatedAt: "2025-01-01", stepCount: 2 },
      { key: inactiveKey("b"), name: "Beta" },
      { key: activeKey("a"), name: "Alpha", updatedAt: "2026-01-01", stepCount: 7 },
      { key: inactiveKey("c"), name: "Gamma", updatedAt: "invalid", stepCount: NaN },
    ];
    const original = [...entries];
    expect(organizeLibrary(entries, emptyLibraryMetadata(), options).map((entry) => entry.key))
      .toEqual([activeKey("a"), activeKey("z"), inactiveKey("b"), inactiveKey("c")]);
    expect(organizeLibrary(entries, emptyLibraryMetadata(), { ...options, sort: "recent" }))
      .toEqual([entries[2], entries[0], entries[1], entries[3]]);
    expect(organizeLibrary(entries, emptyLibraryMetadata(), { ...options, sort: "steps" }))
      .toEqual([entries[2], entries[0], entries[1], entries[3]]);
    expect(entries).toEqual(original);
  });

  it("round-trips metadata without touching supplied macro records or adding schema behavior", () => {
    const macro = { id: "macro", schemaVersion: 99, unsupportedBehavior: "preserve" };
    const original = JSON.stringify(macro);
    const metadata = emptyLibraryMetadata();
    metadata[inactiveKey("unknown.json")] = { favorite: true, tags: ["Archive"] };
    const serialized = serializeLibraryMetadata(metadata);
    expect(JSON.parse(serialized)).toEqual({ version: 1, entries: metadata });
    expect(serialized).not.toContain("schemaVersion");
    expect(JSON.stringify(macro)).toBe(original);
    expect(Object.getPrototypeOf(parseLibraryMetadata(serialized))).toBe(null);
  });

  it.each([
    "{", "null", "[]", '{"version":2,"entries":{}}',
    '{"version":1,"entries":[],"future":true}',
    '{"version":1,"entries":{"__proto__":{"favorite":true,"tags":[]}}}',
    '{"version":1,"entries":{"active:\\"a\\"":{"favorite":"true","tags":[]}}}',
    '{"version":1,"entries":{"active:\\"a\\"":{"favorite":true,"tags":[42]}}}',
    '{"version":1,"entries":{"active:\\"a\\"":{"favorite":true,"tags":[],"future":true}}}',
  ])("rejects corrupt/unsupported metadata without making it writable: %s", (raw) => {
    expect(() => parseLibraryMetadata(raw)).toThrow();
    let writes = 0;
    const loaded = loadLibraryMetadata({ getItem: () => raw, setItem: () => { writes += 1; } });
    expect(loaded.writable).toBe(false);
    expect(loaded.error).toContain("will not be overwritten");
    expect(Object.keys(loaded.metadata)).toEqual([]);
    expect(writes).toBe(0);
  });

  it("handles missing data and unavailable/quota-limited storage gracefully", () => {
    expect(loadLibraryMetadata({ getItem: () => null, setItem: () => undefined }))
      .toEqual({ metadata: emptyLibraryMetadata(), error: null, writable: true });
    const unavailable = loadLibraryMetadata({
      getItem: () => { throw new Error("Denied"); }, setItem: () => undefined,
    });
    expect(unavailable.writable).toBe(false);
    expect(unavailable.error).toContain("session-only");
    expect(persistLibraryMetadata({ getItem: () => null, setItem: () => { throw new Error("Quota"); } },
      emptyLibraryMetadata())).toContain("session-only");
    let writtenKey = "";
    let writtenRaw = "";
    expect(persistLibraryMetadata({ getItem: () => null, setItem: (key, raw) => {
      writtenKey = key; writtenRaw = raw;
    } }, emptyLibraryMetadata())).toBeNull();
    expect(writtenKey).toBe(LIBRARY_METADATA_STORAGE_KEY);
    expect(parseLibraryMetadata(writtenRaw)).toEqual(emptyLibraryMetadata());
  });

  it("bounds metadata size and rejects noncanonical/empty keys", () => {
    expect(() => parseLibraryMetadata(" ".repeat(1_000_001))).toThrow("too large");
    for (const key of ["active:\"\"", "active: \"name\"", "inactive:42", "unrecognized:\"name\""]) {
      const metadata: LibraryMetadata = { [key]: { favorite: false, tags: [] } };
      expect(() => serializeLibraryMetadata(metadata)).toThrow("invalid entry");
    }
    expect(metadataForEntry(emptyLibraryMetadata(), "__proto__"))
      .toEqual({ favorite: false, tags: [] });
  });
});
