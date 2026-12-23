import type { VisualRect } from "../visual-conditions";

/** Shared strict checks for stored condition data. Unknown or missing fields are refused. */
export function exact(value: unknown, keys: string[]): asserts value is Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value) || Object.keys(value).some((key) => !keys.includes(key)) || keys.some((key) => !(key in value))) throw new Error("Unsupported visual-condition fields");
}
export function integer(value: unknown, min: number, max: number): asserts value is number {
  if (typeof value !== "number" || !Number.isInteger(value) || value < min || value > max) throw new Error("Invalid visual-condition number");
}
export function rect(value: unknown): asserts value is VisualRect {
  exact(value, ["x", "y", "width", "height"]); integer(value.x, -2147483648, 2147483647); integer(value.y, -2147483648, 2147483647); integer(value.width, 1, 16000000); integer(value.height, 1, 16000000);
  if (value.width * value.height > 16000000 || value.x + value.width > 2147483647 || value.y + value.height > 2147483647) throw new Error("Capture area exceeds limits");
}
export function scope(value: unknown) {
  if (!value || typeof value !== "object") throw new Error("Invalid visual scope");
  const kind = (value as Record<string, unknown>).kind;
  const bounded = kind === "location" || kind === "region";
  exact(value, bounded ? ["kind", "rect"] : ["kind"]);
  if (bounded) rect(value.rect); else if (kind !== "window" && kind !== "screen") throw new Error("Unsupported visual scope");
}
