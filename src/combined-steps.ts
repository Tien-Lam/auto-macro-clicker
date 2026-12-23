import { FLOW_STEP_FIELDS, isFlowStep, validateFlowStep, type FlowStep } from "./flow-steps";
import type { InputStep, KeyModifier, MouseButton } from "./types";

/** The steps added after 1.1.0: those that make several inputs (typing text, a full click
 * and a key press), and those that make none (loops and variables). */
export type CombinedStep = Extract<InputStep, { type: "typeText" | "click" | "keyPress" }> | FlowStep;

export const MAX_TYPED_CHARACTERS = 10_000;
/** Mirrors the native default. Shorter waits lost characters in Notepad. */
export const DEFAULT_CHAR_DELAY_MS = 50;
export const KEY_MODIFIERS: readonly KeyModifier[] = ["ctrl", "shift", "alt", "win"];
const MOUSE_BUTTONS: readonly MouseButton[] = ["left", "right", "middle", "x1", "x2"];
const FIELDS: Record<CombinedStep["type"], readonly string[]> = {
  typeText: ["text"],
  click: ["button", "clicks", "x", "y"],
  keyPress: ["vk", "scanCode", "extended", "label", "modifiers"],
  ...FLOW_STEP_FIELDS,
};
/** The virtual keys that stand for a modifier: either side, then the left key. */
const MODIFIER_KEYS: Record<KeyModifier, { vks: number[]; scanCode: number; extended: boolean }> = {
  ctrl: { vks: [0x11, 0xa2], scanCode: 0x1d, extended: false },
  shift: { vks: [0x10, 0xa0], scanCode: 0x2a, extended: false },
  alt: { vks: [0x12, 0xa4], scanCode: 0x38, extended: false },
  win: { vks: [0x5b], scanCode: 0x5b, extended: true },
};

export function isCombinedStep(step: { type?: unknown }): step is CombinedStep {
  return typeof step.type === "string" && Object.prototype.hasOwnProperty.call(FIELDS, step.type);
}

/** The step's own fields. The optional one is listed only when it is present. */
export function combinedStepFields(step: CombinedStep): string[] {
  return [...FIELDS[step.type], ...(step.type === "typeText" && "charDelayMs" in step ? ["charDelayMs"] : [])];
}

const wholeNumber = (value: unknown, min: number, max: number): boolean =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= min && value <= max;

/** Mirrors the native checks. It does not trust the field types, so imports can use it too. */
export function validateCombinedStep(step: CombinedStep): string | null {
  if (isFlowStep(step)) return validateFlowStep(step);
  if (step.type === "typeText") {
    if (typeof step.text !== "string" || !step.text) return "Enter the text to type.";
    if ([...step.text].length > MAX_TYPED_CHARACTERS) {
      return `Text to type can have at most ${MAX_TYPED_CHARACTERS.toLocaleString("en-US")} characters.`;
    }
    if (/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]|\p{Surrogate}/u.test(step.text)) {
      return "Text to type contains an unsupported character.";
    }
    if (step.charDelayMs !== undefined && !wholeNumber(step.charDelayMs, 0, Number.MAX_SAFE_INTEGER)) {
      return "Wait after each character must be a non-negative whole number.";
    }
    return null;
  }
  if (step.type === "click") {
    if (!MOUSE_BUTTONS.includes(step.button)) return "Unsupported mouse button.";
    if (step.clicks !== 1 && step.clicks !== 2) return "A click step must click once or twice.";
    if (!wholeNumber(step.x, -2_147_483_648, 2_147_483_647) || !wholeNumber(step.y, -2_147_483_648, 2_147_483_647)) {
      return "Pointer coordinates must be whole numbers in the signed 32-bit range.";
    }
    return null;
  }
  if (typeof step.label !== "string" || !step.label.trim()) return "Key label is required.";
  if (!wholeNumber(step.vk, 0, 65_535) || !wholeNumber(step.scanCode, 0, 65_535)) {
    return "Virtual key and scan code must be whole numbers from 0 to 65535.";
  }
  if (typeof step.extended !== "boolean") return "Extended key must be on or off.";
  if (!Array.isArray(step.modifiers) || step.modifiers.some((modifier) => !KEY_MODIFIERS.includes(modifier))) {
    return "Unsupported key modifier.";
  }
  for (const [index, modifier] of step.modifiers.entries()) {
    const key = MODIFIER_KEYS[modifier];
    const isMainKey = step.scanCode === 0
      ? key.vks.includes(step.vk)
      : step.scanCode === key.scanCode && step.extended === key.extended;
    if (isMainKey || step.modifiers.indexOf(modifier) !== index) {
      return `${modifierLabel(modifier)} is used twice in a key press.`;
    }
  }
  const isEscape = step.scanCode === 0 ? step.vk === 0x1b : step.scanCode === 1 && !step.extended;
  if (isEscape && step.modifiers.includes("ctrl") && step.modifiers.includes("alt")) {
    return "Ctrl+Alt+Esc is reserved for emergency stop.";
  }
  return null;
}

/** Reads a step from an import, with a new ID. Nothing else is corrected or filled in. */
export function importCombinedStep(
  value: Record<string, unknown> & { type: CombinedStep["type"] },
): CombinedStep {
  const source = value as unknown as CombinedStep;
  const fields = combinedStepFields(source);
  const known = new Set(["type", "id", "enabled", "delayMs", ...fields]);
  const unknown = Object.keys(value).find((field) => !known.has(field));
  if (unknown !== undefined) throw new Error(`has unsupported field '${unknown}'`);
  if (typeof value.enabled !== "boolean") throw new Error("must have an 'enabled' value of true or false");
  if (!wholeNumber(value.delayMs, 0, Number.MAX_SAFE_INTEGER)) {
    throw new Error("must have a 'delayMs' value that is a non-negative whole number");
  }
  const base = { id: crypto.randomUUID(), enabled: value.enabled, delayMs: value.delayMs };
  const step = { ...base, type: value.type, ...Object.fromEntries(fields.map((field) => [field, value[field]])) } as CombinedStep;
  const error = validateCombinedStep(step);
  if (error) throw new Error(`is not valid: ${error}`);
  return step;
}

/** Whether a held key changes what typed text does, on either side of the keyboard. */
export function isModifierKey(step: { vk: number; scanCode: number }): boolean {
  return step.scanCode === 0
    ? [0x10, 0x11, 0x12, 0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0x5b, 0x5c].includes(step.vk)
    : [0x1d, 0x2a, 0x36, 0x38, 0x5b, 0x5c].includes(step.scanCode);
}

export function modifierLabel(modifier: KeyModifier): string {
  return modifier.slice(0, 1).toUpperCase() + modifier.slice(1);
}

export function keyPressLabel(step: Extract<InputStep, { type: "keyPress" }>): string {
  return [...step.modifiers.map(modifierLabel), step.label].join("+");
}

export function typedTextSummary(text: string): string {
  const characters = [...text.replace(/\n/g, "⏎").replace(/\t/g, "⇥")];
  return characters.length > 80 ? `${characters.slice(0, 80).join("")}…` : characters.join("");
}

/** The planned waits inside a step, after its own wait before the step. */
export function waitsInsideStepMs(step: { type: string }): bigint {
  if (step.type !== "typeText") return 0n;
  const { text, charDelayMs = DEFAULT_CHAR_DELAY_MS } = step as Extract<InputStep, { type: "typeText" }>;
  if (!wholeNumber(charDelayMs, 0, Number.MAX_SAFE_INTEGER)) return 0n;
  return BigInt(charDelayMs) * BigInt([...text].length);
}

/** The key or button that a press releases again, as `heldInputAction` identifies it. */
export function pressedInput(step: { type: string }): { identity: string; label: string } | null {
  if (step.type === "click") {
    const { button } = step as Extract<InputStep, { type: "click" }>;
    return { identity: `button:${button}`, label: `${button} mouse button` };
  }
  if (step.type === "keyPress") {
    const { vk, scanCode, extended, label } = step as Extract<InputStep, { type: "keyPress" }>;
    return { identity: `windows-key:${vk}:${scanCode}:${extended}`, label };
  }
  return null;
}

export interface KeyChoice { label: string; vk: number; scanCode: number; extended: boolean }

const named = (label: string, vk: number, scanCode: number, extended = false): KeyChoice =>
  ({ label, vk, scanCode, extended });
/**
 * Letters and digits have no scan code, so that Windows finds them on the
 * keyboard layout in use. The other keys are in the same place on every layout.
 */
export const KEY_CHOICES: readonly KeyChoice[] = [
  named("Enter", 0x0d, 0x1c), named("Tab", 0x09, 0x0f), named("Esc", 0x1b, 0x01),
  named("Space", 0x20, 0x39), named("Backspace", 0x08, 0x0e), named("Delete", 0x2e, 0x53, true),
  named("Insert", 0x2d, 0x52, true), named("Home", 0x24, 0x47, true), named("End", 0x23, 0x4f, true),
  named("PageUp", 0x21, 0x49, true), named("PageDown", 0x22, 0x51, true),
  named("Left", 0x25, 0x4b, true), named("Right", 0x27, 0x4d, true),
  named("Up", 0x26, 0x48, true), named("Down", 0x28, 0x50, true),
  ...Array.from({ length: 12 }, (_, index) =>
    named(`F${index + 1}`, 0x70 + index, index < 10 ? 0x3b + index : 0x57 + index - 10)),
  ...[..."ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"].map((label) => named(label, label.charCodeAt(0), 0)),
];

export function matchingKeyChoice(step: KeyChoice): KeyChoice | undefined {
  return KEY_CHOICES.find((choice) => choice.vk === step.vk && choice.scanCode === step.scanCode &&
    choice.extended === step.extended && choice.label === step.label);
}
