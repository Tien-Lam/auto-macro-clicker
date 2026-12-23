import { integer } from "./checks";

/** Colors are stored as `#rrggbb` in lowercase, which is also what a color input gives. */
export function color(value: unknown): asserts value is string {
  if (typeof value !== "string" || !/^#[0-9a-f]{6}$/.test(value)) throw new Error("A color must be written as #rrggbb in lowercase");
}
/** How far red, green and blue may each be from the chosen color. */
export function tolerance(value: unknown): asserts value is number { integer(value, 0, 255); }
