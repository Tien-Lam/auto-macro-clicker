import { createContext, useContext } from "react";
import type { HypotheticalOutcome, MacroPreview } from "../macro-preview";
import type { InputStep, MacroProfile } from "../types";
import type { VisualPlan, VisualRule } from "../visual-conditions";
import type { FlowProblem, StepGroup } from "./flow-model";
import type { SimpleClickerSettings, WordId } from "./words";
import type { MacroChange } from "./workspace";
import type { WalkMove } from "./walk";

export type Selection = { kind: "word"; id: WordId } | { kind: "step" | "check"; id: string };
export type PageDialog = { name: "add"; at: number } | { name: "check"; at: number } | { name: "record"; at: number } | { name: "timing" } | { name: "export" };
export interface WalkState {
  at: number;
  choices: Record<string, HypotheticalOutcome>;
  preview: MacroPreview | null;
  moves: WalkMove[];
  error: string | null;
}

/** What the parts of a macro page share. */
export interface PageValue {
  macro: MacroProfile;
  plan: VisualPlan;
  rules: ReadonlyMap<string, VisualRule>;
  clicker: SimpleClickerSettings | null;
  groups: StepGroup[];
  problems: FlowProblem[];
  locked: boolean;
  selection: Selection | null;
  /** `reveal` scrolls to it, `focus` moves the keyboard to the panel. */
  select: (selection: Selection | null, options?: { focus?: boolean; reveal?: boolean }) => void;
  chosen: ReadonlySet<string> | null;
  setChosen: (ids: ReadonlySet<string> | null) => void;
  moving: string | null;
  setMoving: (id: string | null) => void;
  folded: ReadonlySet<string>;
  toggleFold: (id: string) => void;
  showAsSteps: (on: boolean) => void;
  openGroup: (id: string) => void;
  dialog: PageDialog | null;
  setDialog: (dialog: PageDialog | null) => void;
  walk: WalkState | null;
  setWalk: (change: Partial<Pick<WalkState, "at" | "choices">> | null) => void;
  /** Changes the macro. A label is shown with Undo. */
  edit: (change: MacroChange, label?: string | null, mergeKey?: string | null) => boolean;
  editStep: (step: InputStep, field: string) => void;
  editRule: (rule: VisualRule, field: string) => void;
  insert: (at: number, steps: InputStep[], label: string) => void;
  remove: (ids: ReadonlySet<string>) => void;
  /** The place after the selected step, or the end. */
  after: number;
}
export const PageContext = createContext<PageValue | null>(null);
export function usePage(): PageValue {
  const value = useContext(PageContext);
  if (!value) throw new Error("This part needs a macro page around it");
  return value;
}
