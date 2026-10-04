import { validateSchemaV2DraftCandidate } from "./schema-v2-import-validation";
import { schemaV2JsonSafeU64 } from "./types";
import type { InspectedSchemaV2MacroProfile, SchemaV2InputStep } from "./types";
import { sumTiming, transformTiming, validateBulkTimingChange, type BulkTimingChange } from "./timeline-editing";

/** Full correlated validation, not a native capability or storage authorization. */
export async function validateMacosDraftSteps(
  profile: InspectedSchemaV2MacroProfile, steps: readonly SchemaV2InputStep[],
): Promise<void> {
  if (profile.platform !== "macos") throw new Error("Foreign-platform drafts remain read-only.");
  await validateSchemaV2DraftCandidate(JSON.stringify({ ...profile, steps }));
}

export async function copySchemaV2InputSteps(
  profile: InspectedSchemaV2MacroProfile, selectedIds: ReadonlySet<string>,
): Promise<SchemaV2InputStep[]> {
  const selected = profile.steps.filter((step) => selectedIds.has(step.id));
  if (!selected.length) throw new Error("Select a draft step to copy.");
  await validateMacosDraftSteps(profile, selected);
  return structuredClone(selected);
}

export async function pasteSchemaV2InputSteps(
  profile: InspectedSchemaV2MacroProfile, index: number, clipboard: readonly SchemaV2InputStep[],
  idFactory: () => string = () => crypto.randomUUID(),
): Promise<{ steps: SchemaV2InputStep[]; selectedId: string }> {
  if (!Number.isInteger(index) || index < 0 || index > profile.steps.length) {
    throw new Error("Choose a valid draft insertion point.");
  }
  if (!clipboard.length) throw new Error("Copy a draft step before pasting.");
  await validateMacosDraftSteps(profile, clipboard);
  const usedIds = new Set([...profile.steps, ...clipboard].map((step) => step.id));
  const inserted = structuredClone(clipboard).map((step) => {
    const id = idFactory();
    if (typeof id !== "string" || !id.trim() || usedIds.has(id)) {
      throw new Error("Pasted draft steps need fresh unique identifiers.");
    }
    usedIds.add(id);
    return { ...step, id };
  });
  const steps = [...profile.steps.slice(0, index), ...inserted, ...profile.steps.slice(index)];
  await validateMacosDraftSteps(profile, steps);
  return { steps, selectedId: inserted[0].id };
}

/** Wait delay metadata is retained but ignored by native playback in both schemas. */
export function previewSchemaV2BulkTiming(
  steps: readonly SchemaV2InputStep[], selectedIds: ReadonlySet<string>, change: BulkTimingChange,
): { steps: SchemaV2InputStep[]; changedCount: number; beforeMs: number; afterMs: number } {
  validateBulkTimingChange(change);
  if (!steps.some((step) => selectedIds.has(step.id))) throw new Error("Select draft steps to adjust timing.");
  let changedCount = 0;
  let beforeMs = 0;
  let afterMs = 0;
  const adjusted = steps.map((step) => {
    if (!selectedIds.has(step.id)) return step;
    const value = schemaV2JsonSafeU64(step.type === "wait" ? step.durationMs : step.delayMs);
    const applies = step.type === "wait" ? change.fields !== "delays" : change.fields !== "waits";
    const next = schemaV2JsonSafeU64(applies ? transformTiming(value, change) : value);
    beforeMs = sumTiming(beforeMs, value);
    afterMs = sumTiming(afterMs, next);
    if (next === value) return step;
    changedCount += 1;
    return step.type === "wait" ? { ...step, durationMs: next } : { ...step, delayMs: next };
  });
  return { steps: adjusted, changedCount, beforeMs, afterMs };
}
