import { useCallback, useRef, useState } from "react";

export const LIBRARY_METADATA_STORAGE_KEY = "amc-library-organization-v1";
const MAX_METADATA_ENTRIES = 10_000;
const MAX_METADATA_BYTES = 1_000_000;
export const MAX_LIBRARY_TAGS = 32;
export const MAX_LIBRARY_TAG_LENGTH = 64;

export interface LibraryEntryMetadata {
  favorite: boolean;
  tags: string[];
}

export type LibraryMetadata = Record<string, LibraryEntryMetadata>;
export type LibrarySort = "name" | "recent" | "steps";

export interface LibraryEntry {
  key: string;
  name: string;
  searchText?: string;
  updatedAt?: string;
  stepCount?: number;
}

export interface LibraryOptions {
  query: string;
  sort: LibrarySort;
  favoritesOnly: boolean;
}

export function libraryEntryKey(
  entry: { kind: "active"; id: string } | { kind: "inactive"; storageKey: string },
): string {
  // The inactive storage key, not its embedded macro ID, is its durable identity.
  return `${entry.kind}:${JSON.stringify(entry.kind === "active" ? entry.id : entry.storageKey)}`;
}

function validEntryKey(key: string): boolean {
  const match = /^(active|inactive):(.+)$/.exec(key);
  if (!match) return false;
  try {
    const identity: unknown = JSON.parse(match[2]);
    return typeof identity === "string" && identity.length > 0 &&
      identity.length <= 1_024 && `${match[1]}:${JSON.stringify(identity)}` === key;
  } catch {
    return false;
  }
}

export function normalizeLibraryTags(tags: readonly string[]): string[] {
  const unique = new Map<string, string>();
  for (const tag of tags) {
    if (typeof tag !== "string") throw new Error("Library tags must be text.");
    const normalized = tag.trim().replace(/\s+/g, " ");
    if (!normalized) continue;
    if (normalized.length > MAX_LIBRARY_TAG_LENGTH) {
      throw new Error(`Each library tag must be at most ${MAX_LIBRARY_TAG_LENGTH} characters.`);
    }
    if (normalized.includes(",") || /[\u0000-\u001f\u007f]/.test(normalized)) {
      throw new Error("Library tags cannot contain commas or control characters.");
    }
    const key = normalized.toLowerCase();
    if (!unique.has(key)) unique.set(key, normalized);
  }
  if (unique.size > MAX_LIBRARY_TAGS) {
    throw new Error(`Use at most ${MAX_LIBRARY_TAGS} library tags per macro.`);
  }
  return [...unique.values()];
}

export function emptyLibraryMetadata(): LibraryMetadata {
  return Object.create(null) as LibraryMetadata;
}

export function metadataForEntry(metadata: LibraryMetadata, key: string): LibraryEntryMetadata {
  return Object.prototype.hasOwnProperty.call(metadata, key)
    ? metadata[key] : { favorite: false, tags: [] };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

/** Reject unfamiliar/corrupt data rather than silently overwriting local organization. */
export function parseLibraryMetadata(raw: string | null): LibraryMetadata {
  if (raw === null) return emptyLibraryMetadata();
  if (raw.length > MAX_METADATA_BYTES) throw new Error("Saved library organization is too large.");
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    throw new Error("Saved library organization is not valid JSON.");
  }
  if (!isRecord(value) || value.version !== 1 || !isRecord(value.entries) ||
    Object.keys(value).some((key) => key !== "version" && key !== "entries")) {
    throw new Error("Saved library organization has an unsupported format.");
  }
  const entries = Object.entries(value.entries);
  if (entries.length > MAX_METADATA_ENTRIES) throw new Error("Too many saved library entries.");
  const metadata = emptyLibraryMetadata();
  for (const [key, entry] of entries) {
    if (!validEntryKey(key) || !isRecord(entry) || typeof entry.favorite !== "boolean" ||
      !Array.isArray(entry.tags) || entry.tags.length > MAX_LIBRARY_TAGS ||
      entry.tags.some((tag) => typeof tag !== "string") ||
      Object.keys(entry).some((field) => field !== "favorite" && field !== "tags")) {
      throw new Error("Saved library organization contains an invalid entry.");
    }
    metadata[key] = { favorite: entry.favorite, tags: normalizeLibraryTags(entry.tags) };
  }
  return metadata;
}

export function serializeLibraryMetadata(metadata: LibraryMetadata): string {
  const raw = JSON.stringify({ version: 1, entries: metadata });
  parseLibraryMetadata(raw);
  return raw;
}

/** Validate an entire import before updating organization; never overwrite old entries. */
export function mergeImportedLibraryMetadata(
  metadata: LibraryMetadata,
  entries: readonly { key: string; metadata: LibraryEntryMetadata }[],
): LibraryMetadata {
  const next = Object.assign(emptyLibraryMetadata(), metadata);
  const keys = new Set<string>();
  for (const entry of entries) {
    if (!validEntryKey(entry.key) || keys.has(entry.key) ||
      Object.prototype.hasOwnProperty.call(next, entry.key)) {
      throw new Error("Imported organization must use distinct new library identities.");
    }
    keys.add(entry.key);
    next[entry.key] = { favorite: entry.metadata.favorite, tags: normalizeLibraryTags(entry.metadata.tags) };
  }
  serializeLibraryMetadata(next);
  return next;
}

export function organizeLibrary<T extends LibraryEntry>(
  entries: readonly T[],
  metadata: LibraryMetadata,
  options: LibraryOptions,
): T[] {
  const words = options.query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const filtered = entries.filter((entry) => {
    const organization = metadataForEntry(metadata, entry.key);
    if (options.favoritesOnly && !organization.favorite) return false;
    const haystack = `${entry.name} ${entry.searchText ?? ""} ${organization.tags.join(" ")}`
      .toLowerCase();
    return words.every((word) => haystack.includes(word));
  });
  const timestamp = (entry: LibraryEntry): number => {
    const parsed = entry.updatedAt ? Date.parse(entry.updatedAt) : NaN;
    return Number.isFinite(parsed) ? parsed : 0;
  };
  const steps = (entry: LibraryEntry): number =>
    typeof entry.stepCount === "number" && Number.isSafeInteger(entry.stepCount) &&
    entry.stepCount >= 0 ? entry.stepCount : -1;
  return filtered.sort((left, right) => {
    const primary = options.sort === "recent"
      ? timestamp(right) - timestamp(left)
      : options.sort === "steps" ? steps(right) - steps(left) : 0;
    return primary || left.name.localeCompare(right.name, undefined, { sensitivity: "base" }) ||
      left.key.localeCompare(right.key);
  });
}

export interface LibraryMetadataStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export interface LoadedLibraryMetadata {
  metadata: LibraryMetadata;
  error: string | null;
  writable: boolean;
}

export function loadLibraryMetadata(storage: LibraryMetadataStorage): LoadedLibraryMetadata {
  try {
    return {
      metadata: parseLibraryMetadata(storage.getItem(LIBRARY_METADATA_STORAGE_KEY)),
      error: null,
      writable: true,
    };
  } catch (error) {
    return {
      metadata: emptyLibraryMetadata(),
      error: `${error instanceof Error ? error.message : "Library organization is unavailable."} ` +
        "Organization changes will be session-only; saved data will not be overwritten.",
      writable: false,
    };
  }
}

export function persistLibraryMetadata(
  storage: LibraryMetadataStorage,
  metadata: LibraryMetadata,
): string | null {
  try {
    storage.setItem(LIBRARY_METADATA_STORAGE_KEY, serializeLibraryMetadata(metadata));
    return null;
  } catch {
    return "Library organization could not be saved on this device. Changes are session-only.";
  }
}

export function useLibraryOrganization() {
  const [loaded] = useState<LoadedLibraryMetadata>(() => {
    try {
      return loadLibraryMetadata(window.localStorage);
    } catch {
      return {
        metadata: emptyLibraryMetadata(),
        error: "Library organization storage is unavailable. Changes are session-only.",
        writable: false,
      };
    }
  });
  const [metadata, setMetadata] = useState(loaded.metadata);
  const [error, setError] = useState(loaded.error);
  const currentMetadata = useRef(metadata);
  const update = useCallback((key: string, change: (entry: LibraryEntryMetadata) => LibraryEntryMetadata | null) => {
    if (!validEntryKey(key)) {
      setError("This macro does not have a valid library identity.");
      return false;
    }
    try {
      const next: LibraryMetadata = Object.assign(emptyLibraryMetadata(), currentMetadata.current);
      const entry = change(metadataForEntry(next, key));
      if (entry && (entry.favorite || entry.tags.length > 0)) next[key] = entry;
      else delete next[key];
      // Enforce the same bounds for updates as for persisted data.
      serializeLibraryMetadata(next);
      currentMetadata.current = next;
      setMetadata(next);
      if (loaded.writable) {
        setError(persistLibraryMetadata({
          getItem: (storageKey) => window.localStorage.getItem(storageKey),
          setItem: (storageKey, value) => window.localStorage.setItem(storageKey, value),
        }, next));
      } else setError(loaded.error);
      return true;
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Library organization could not be updated.");
      return false;
    }
  }, [loaded.error, loaded.writable]);
  return {
    metadata,
    error,
    getMetadata: (key: string) => metadataForEntry(metadata, key),
    setFavorite: (key: string, favorite: boolean) => update(key, (entry) => ({ ...entry, favorite })),
    setTags: (key: string, tags: readonly string[]) => update(key, (entry) => ({
      ...entry, tags: normalizeLibraryTags(tags),
    })),
    moveMetadata: (from: string, to: string) => {
      const entry = metadataForEntry(currentMetadata.current, from);
      if (from === to || (!entry.favorite && entry.tags.length === 0)) return;
      if (update(to, () => entry)) update(from, () => null);
    },
    removeMetadata: (key: string) => update(key, () => null),
    importMetadata: (entries: readonly { key: string; metadata: LibraryEntryMetadata }[]): string | null => {
      try {
        const next = mergeImportedLibraryMetadata(currentMetadata.current, entries);
        currentMetadata.current = next;
        setMetadata(next);
        const warning = loaded.writable ? persistLibraryMetadata({
          getItem: (key) => window.localStorage.getItem(key),
          setItem: (key, value) => window.localStorage.setItem(key, value),
        }, next) : loaded.error;
        setError(warning);
        return warning;
      } catch (failure) {
        const warning = failure instanceof Error ? failure.message : "Imported library organization could not be updated.";
        setError(warning);
        return warning;
      }
    },
  };
}
