import { describeValue, variableNameProblem, variableValueProblem } from "../flow-steps";
import type { VariableValue } from "../types";
import { exact } from "./checks";

export const variableComparisons = {
  equal: "is equal to", notEqual: "is not equal to",
  above: "is above", atLeast: "is at least", below: "is below", atMost: "is at most", contains: "contains",
} as const;
export type VariableComparison = keyof typeof variableComparisons;
export type VariableDetector = { kind: "variable"; name: string; comparison: VariableComparison; value: VariableValue };

/** The comparisons that make sense for a number, or for text. */
export function comparisonsFor(value: VariableValue): VariableComparison[] {
  return typeof value === "string" ? ["equal", "notEqual", "contains"] : ["equal", "notEqual", "above", "atLeast", "below", "atMost"];
}

export function parseVariableDetector(value: unknown): VariableDetector {
  exact(value, ["kind", "name", "comparison", "value"]);
  const { name, comparison, value: compared } = value as VariableDetector;
  const problem = variableNameProblem(name) ?? variableValueProblem(compared);
  if (problem) throw new Error(problem);
  if (!comparisonsFor(compared).includes(comparison)) throw new Error("Unsupported comparison of a variable");
  if (comparison === "contains" && compared === "") throw new Error("Enter the text that the variable contains");
  // The backend's field order. Restoring a draft compares the saved plan as text.
  return { kind: "variable", name, comparison, value: compared };
}

/** Null when playback would stop because the two cannot be compared. */
export function compareVariable({ comparison, value }: VariableDetector, current: VariableValue | undefined): boolean | null {
  if (typeof current !== typeof value) return null;
  const now = current as VariableValue;
  switch (comparison) {
    case "equal": return now === value;
    case "notEqual": return now !== value;
    case "contains": return String(now).includes(String(value));
    case "above": return now > value;
    case "atLeast": return now >= value;
    case "below": return now < value;
    case "atMost": return now <= value;
  }
}

export function describeVariableCheck({ name, comparison, value }: VariableDetector): string {
  return `${name} ${variableComparisons[comparison]} ${describeValue(value)}`;
}
