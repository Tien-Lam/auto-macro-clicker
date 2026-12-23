import type { VisualRect } from "../visual-conditions";
import { exact, integer, scope } from "./checks";
import { color, tolerance } from "./color";

export type BarDirection = "right" | "left" | "up" | "down";
export type BarComparison = "atLeast" | "atMost";
export type BarDetector = {
  kind: "bar"; scope: { kind: "region"; rect: VisualRect };
  /** The way the filled part grows. */
  direction: BarDirection;
  color: string;
  /** The color of the unfilled part. Left out when unset, and then an empty bar is unreadable. */
  emptyColor?: string;
  tolerance: number; comparison: BarComparison; percent: number;
};

export function parseBarDetector(value: unknown): BarDetector {
  const hasEmptyColor = value !== null && typeof value === "object" && "emptyColor" in value;
  exact(value, ["kind", "scope", "direction", "color", ...(hasEmptyColor ? ["emptyColor"] : []), "tolerance", "comparison", "percent"]);
  scope(value.scope); color(value.color); tolerance(value.tolerance); integer(value.percent, 0, 100);
  const detector = value as unknown as BarDetector;
  if (detector.scope.kind !== "region") throw new Error("A bar needs a fixed area");
  if (!["right", "left", "up", "down"].includes(detector.direction)) throw new Error("Unsupported bar direction");
  if (!["atLeast", "atMost"].includes(detector.comparison)) throw new Error("Unsupported bar comparison");
  if (hasEmptyColor) {
    color(value.emptyColor);
    if (value.emptyColor === value.color) throw new Error("The filled and empty colors of a bar must differ");
  }
  // The backend's field order. Restoring a draft compares the saved plan as text.
  const { kind, scope: area, direction, color: filled, emptyColor, tolerance: allowed, comparison, percent } = detector;
  return { kind, scope: area, direction, color: filled, ...(emptyColor !== undefined ? { emptyColor } : {}), tolerance: allowed, comparison, percent };
}
