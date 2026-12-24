import type { InputStep, MouseButton } from "./types";
import { combinedStepFields, isCombinedStep } from "./combined-steps";
import { loopProblem } from "./flow-steps";
import { validateInputStep } from "./macro-utils";

const TYPES = new Set(["keyDown", "keyUp", "mouseMove", "mouseDown", "mouseUp", "wheel", "wait"]);
const BUTTONS = new Set<MouseButton>(["left", "right", "middle", "x1", "x2"]);
const BASE_FIELDS = ["id", "type", "enabled", "delayMs"];

export interface TimelineInsertion {
  steps: InputStep[];
  selectedIds: Set<string>;
}

/** Copy uses an app-local clipboard, never system clipboard permissions. */
export function copySelectedInputSteps(
  steps: readonly InputStep[], selectedIds: ReadonlySet<string>,
): InputStep[] {
  const selected = steps.filter((step) => selectedIds.has(step.id));
  if (selected.length === 0) throw new Error("Select one or more steps to copy.");
  validateEditableInputSteps(selected);
  if (loopProblem(selected)) throw new Error("The selection contains only one end of a loop. Select the whole loop, or only steps inside it.");
  return selected.map((step) => ({ ...step }));
}

export function pasteInputSteps(
  steps: readonly InputStep[], index: number, clipboard: readonly InputStep[],
  idFactory: () => string = () => crypto.randomUUID(),
): TimelineInsertion {
  if (!Number.isInteger(index) || index < 0 || index > steps.length) {
    throw new Error("Choose a valid insertion point.");
  }
  if (clipboard.length === 0) throw new Error("Copy some steps before pasting.");
  validateEditableInputSteps(clipboard);
  const usedIds = new Set([...steps, ...clipboard].map((step) => step.id));
  const inserted = clipboard.map((step) => {
    const id = idFactory();
    if (typeof id !== "string" || !id.trim() || usedIds.has(id)) {
      throw new Error("A pasted step must have a fresh unique identifier.");
    }
    usedIds.add(id);
    return { ...step, id };
  });
  return {
    steps: [...steps.slice(0, index), ...inserted, ...steps.slice(index)],
    selectedIds: new Set(inserted.map((step) => step.id)),
  };
}

export function duplicateSelectedInputSteps(
  steps: readonly InputStep[], selectedIds: ReadonlySet<string>,
  idFactory: () => string = () => crypto.randomUUID(),
): TimelineInsertion {
  const clipboard = copySelectedInputSteps(steps, selectedIds);
  let insertionIndex = 0;
  steps.forEach((step, index) => {
    if (selectedIds.has(step.id)) insertionIndex = index + 1;
  });
  return pasteInputSteps(steps, insertionIndex, clipboard, idFactory);
}

export type BulkTimingChange = {
  kind: "scale" | "cap" | "set";
  value: number;
  fields: "delays" | "waits" | "both";
};

export interface BulkTimingPreview {
  steps: InputStep[];
  changedCount: number;
  beforeMs: number;
  afterMs: number;
}

/** Schema-v1 waits consume durationMs only. Never apply an extra delay to them. */
export function previewBulkTiming(
  steps: readonly InputStep[], selectedIds: ReadonlySet<string>, change: BulkTimingChange,
): BulkTimingPreview {
  validateBulkTimingChange(change);
  const selected = steps.filter((step) => selectedIds.has(step.id));
  if (selected.length === 0) throw new Error("Select one or more steps to adjust timing.");
  validateEditableInputSteps(selected);
  let changedCount = 0;
  let beforeMs = 0;
  let afterMs = 0;
  const adjusted = steps.map((step) => {
    if (!selectedIds.has(step.id)) return step;
    const value = step.type === "wait" ? step.durationMs : step.delayMs;
    const applies = step.type === "wait" ? change.fields !== "delays" : change.fields !== "waits";
    const next = applies ? transformTiming(value, change) : value;
    beforeMs = sumTiming(beforeMs, value);
    afterMs = sumTiming(afterMs, next);
    if (next === value) return step;
    changedCount += 1;
    return step.type === "wait" ? { ...step, durationMs: next } : { ...step, delayMs: next };
  });
  return { steps: adjusted, changedCount, beforeMs, afterMs };
}

export function validateBulkTimingChange(change: BulkTimingChange): void {
  if (!["scale", "cap", "set"].includes(change.kind) ||
      !["delays", "waits", "both"].includes(change.fields)) {
    throw new Error("Choose a supported timing operation and field.");
  }
  if (!Number.isFinite(change.value) || change.value < 0 ||
      (change.kind !== "scale" && !Number.isSafeInteger(change.value))) {
    throw new Error("Timing must be non-negative; milliseconds must be safe whole numbers.");
  }
}

export function transformTiming(value: number, change: BulkTimingChange): number {
  const result = change.kind === "scale" ? Math.round(value * change.value) :
    change.kind === "cap" ? Math.min(value, change.value) : change.value;
  if (!Number.isSafeInteger(result) || result < 0) {
    throw new Error("The timing adjustment exceeds the supported millisecond range.");
  }
  return result;
}

export function sumTiming(total: number, value: number): number {
  const result = total + value;
  if (!Number.isSafeInteger(result)) throw new Error("The selected total timing exceeds the supported range.");
  return result;
}

/** Do not coerce unknown clipboard behavior, fields, buttons, or numeric values. */
export function validateEditableInputSteps(steps: readonly InputStep[]): void {
  const ids = new Set<string>();
  for (const step of steps) {
    if (!step || (!TYPES.has(step.type) && !isCombinedStep(step))) throw new Error("Unsupported input step type.");
    if (typeof step.id !== "string" || !step.id.trim() || ids.has(step.id)) {
      throw new Error("Steps require non-empty unique identifiers.");
    }
    ids.add(step.id);
    if (typeof step.enabled !== "boolean" || !Number.isSafeInteger(step.delayMs) || step.delayMs < 0) {
      throw new Error("Input step enabled state and delay must be valid.");
    }
    const extraFields = isCombinedStep(step) ? combinedStepFields(step) : step.type === "wait" ? ["durationMs"] :
      step.type === "keyDown" || step.type === "keyUp" ? ["vk", "scanCode", "extended", "label"] :
        step.type === "wheel" ? ["x", "y", "delta"] :
          step.type === "mouseMove" ? ["x", "y"] : ["x", "y", "button"];
    const fields = new Set([...BASE_FIELDS, ...extraFields]);
    if (Object.keys(step).some((field) => !fields.has(field))) {
      throw new Error("Input step contains unsupported fields.");
    }
    if ((step.type === "keyDown" || step.type === "keyUp") &&
        (typeof step.label !== "string" || typeof step.extended !== "boolean")) {
      throw new Error("Key label and extended state must be valid.");
    }
    if ((step.type === "mouseDown" || step.type === "mouseUp") && !BUTTONS.has(step.button)) {
      throw new Error("Unsupported mouse button.");
    }
    if (step.type === "wait" && step.delayMs !== 0) {
      throw new Error("Schema-v1 wait steps use duration only and must have zero delay.");
    }
    const error = validateInputStep(step);
    if (error) throw new Error(error);
  }
}
