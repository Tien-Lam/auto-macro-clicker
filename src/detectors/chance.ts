import { exact, integer } from "./checks";

export type ChanceDetector = { kind: "chance"; percent: number };

export function parseChanceDetector(value: unknown): ChanceDetector {
  exact(value, ["kind", "percent"]); integer(value.percent, 1, 100);
  return value as unknown as ChanceDetector;
}
