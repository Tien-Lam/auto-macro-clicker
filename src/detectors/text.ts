import type { VisualRect, VisualScope } from "../visual-conditions";
import { exact, scope } from "./checks";

/** Capital letters and spaces in `text` make no difference. */
export type TextDetector = { kind: "text"; scope: { kind: "region"; rect: VisualRect } | { kind: "window" | "screen" }; text: string; wholeWords: boolean };
const maxTextLength = 200;
/** What the English reader can produce. Other letters would never be found. */
const readable = /^[ -~£€¥¢§©®™°éÉ«»‘’“”–—]*$/;

/** Says why these words cannot be looked for, or returns "". */
export function textProblem(text: string): string {
  return !text.trim() || [...text].length > maxTextLength || !readable.test(text) ? `Enter the words to look for, in one line of up to ${maxTextLength} English letters, digits and common symbols.` : "";
}

export function parseTextDetector(value: unknown): TextDetector {
  exact(value, ["kind", "scope", "text", "wholeWords"]);
  scope(value.scope);
  if (typeof value.text !== "string" || textProblem(value.text)) throw new Error("Invalid words to look for");
  if (typeof value.wholeWords !== "boolean") throw new Error("Invalid whole-words setting");
  const { kind, scope: area, text, wholeWords } = value as unknown as TextDetector;
  if ((area as VisualScope).kind === "location") throw new Error("Words need an area, a window or the screen");
  // The backend's field order. Restoring a draft compares the saved plan as text.
  return { kind, scope: area, text, wholeWords };
}
