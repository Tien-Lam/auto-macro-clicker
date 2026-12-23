import type { VisualScope } from "../visual-conditions";
import { exact, scope } from "./checks";
import { color, tolerance } from "./color";

/** A location scope is a single point, so its size is always 1 × 1. */
export type PixelDetector = { kind: "pixel"; scope: VisualScope; color: string; tolerance: number };

export function parsePixelDetector(value: unknown): PixelDetector {
  exact(value, ["kind", "scope", "color", "tolerance"]);
  scope(value.scope); color(value.color); tolerance(value.tolerance);
  const detector = value as unknown as PixelDetector;
  if (detector.scope.kind === "location" && (detector.scope.rect.width !== 1 || detector.scope.rect.height !== 1)) throw new Error("A color point must be 1 × 1 pixel");
  return detector;
}
