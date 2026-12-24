import type { VisualRect } from "../visual-conditions";
import { exact, integer, scope } from "./checks";

export const numberComparisons = { above: "Above", atLeast: "At least", equal: "Equal to", atMost: "At most", below: "Below" };
export type NumberComparison = keyof typeof numberComparisons;
export type DecimalMark = "point" | "comma";
export type NumberDetector = {
  kind: "number"; scope: { kind: "region"; rect: VisualRect };
  /** Which number to use, counted from the top left. Left out when the area must show exactly one. */
  position?: number;
  decimalMark: DecimalMark; comparison: NumberComparison; value: number;
};
export const maxNumberPosition = 99;
/** Larger areas cannot be enlarged enough to read a number. The backend has the same limit. */
const readable = ({ width, height }: VisualRect) => (3 * width + 48) * (3 * height + 48) <= 24_000_000;
const usable = (value: number) => Number.isFinite(value) && Math.abs(value) <= 1e15;

/** Says why this entry cannot be compared with, or returns "". */
export function numberProblem(text: string): string {
  return /^[+-]?(\d+\.?\d{0,6}|\.\d{1,6})$/.test(text.trim()) && text.replace(/\D/g, "").length <= 15 ? "" : "Enter a number such as 50 or -2.5, with up to 15 digits and no thousands separators.";
}

export function parseNumberDetector(value: unknown): NumberDetector {
  const hasPosition = value !== null && typeof value === "object" && "position" in value;
  exact(value, ["kind", "scope", ...(hasPosition ? ["position"] : []), "decimalMark", "comparison", "value"]);
  scope(value.scope);
  if (hasPosition) integer(value.position, 1, maxNumberPosition);
  const { kind, scope: area, position, decimalMark, comparison, value: limit } = value as unknown as NumberDetector;
  if (area.kind !== "region") throw new Error("A number needs a fixed area");
  if (!readable(area.rect)) throw new Error("The area is too large to read a number from. Select a smaller area");
  if (decimalMark !== "point" && decimalMark !== "comma") throw new Error("Unsupported decimal mark");
  if (!Object.keys(numberComparisons).includes(comparison)) throw new Error("Unsupported number comparison");
  if (typeof limit !== "number" || !usable(limit)) throw new Error("Invalid number to compare with");
  // The backend's field order. Restoring a draft compares the saved plan as text.
  return { kind, scope: area, ...(position !== undefined ? { position } : {}), decimalMark, comparison, value: limit };
}
