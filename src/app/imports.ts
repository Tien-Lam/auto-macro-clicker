import { previewMacroBundle, splitMacroImport } from "../ipc";
import { MAX_MACRO_BUNDLE_BYTES } from "../macro-bundle";
import { parseVisualPlan, type VisualPlan } from "../visual-conditions";
import { plural } from "./words";

export interface ImportRow { id: string; name: string; detail: string }
/** What a file holds, before anything is brought in. */
export type ImportPreview = { fileName: string; rows: ImportRow[]; warnings: string[] } & (
  | { kind: "bundle"; raw: string; digest: string }
  | { kind: "macros"; entries: { id: string; name: string; raw: string }[] }
  | { kind: "checks"; plan: VisualPlan }
);

const isObject = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === "object" && !Array.isArray(value);

function macroRow(id: string, value: unknown, fallbackName: string): ImportRow {
  const macro = isObject(value) ? value : {};
  const name = typeof macro.name === "string" && macro.name.trim() ? macro.name : fallbackName;
  const steps = Array.isArray(macro.steps) ? plural(macro.steps.length, "step") : "Steps can’t be read";
  const origin = macro.platform === "macos" ? "Made on a Mac." : "Its shortcut or schedule is not turned on.";
  return { id, name, detail: `${steps}. ${origin}` };
}

export async function readImport(file: File): Promise<ImportPreview> {
  if (file.size > MAX_MACRO_BUNDLE_BYTES) throw new Error("This file is too large to bring in.");
  const raw = await file.text();
  let value: unknown;
  try { value = JSON.parse(raw); } catch { throw new Error("This file is not a macro file. It can’t be read."); }
  const base = { fileName: file.name, warnings: [] as string[] };
  if (isObject(value) && value.format === "auto-macro-clicker-bundle") {
    const { digest, entries, warnings } = await previewMacroBundle(raw);
    return {
      ...base, warnings, kind: "bundle", raw, digest,
      rows: entries.map((entry) => ({
        id: entry.entryId, name: entry.name,
        detail: [
          `${plural(entry.stepCount, "step")}${entry.conditionCount ? `, ${plural(entry.conditionCount, "check")}` : ""}.`,
          entry.inactive ? `Made for ${entry.platform === "macos" ? "a Mac" : "another version"}, so you can only look at it and export it here.` : "",
          entry.conflicts.length ? "You have this one already, so both are kept." : "",
        ].filter(Boolean).join(" "),
      })),
    };
  }
  if (Array.isArray(value)) {
    const entries = await splitMacroImport(raw);
    if (!entries.length) throw new Error("There are no macros in this file.");
    const list = value;
    return {
      ...base, kind: "macros",
      entries: entries.flatMap((entry, index) => entry.unreadable ? [] : [{ id: String(index), name: entry.name, raw: entry.raw }]),
      rows: entries.flatMap((entry, index) => entry.unreadable ? [] : [macroRow(String(index), list[index], entry.name)]),
      warnings: [
        "This kind of file has no checks. To keep them, use “Export all” on the other computer.",
        ...entries.flatMap((entry) => entry.unreadable ? [`“${entry.name}” holds something this version can’t read, so it can’t be brought in.`] : []),
      ],
    };
  }
  if (isObject(value) && "rules" in value && "key" in value) {
    const plan = parseVisualPlan(value);
    if (plan.key.platform !== "windows") throw new Error("These checks were made on a Mac. They can’t be used here.");
    if (!plan.rules.length) throw new Error("There are no checks in this file.");
    return { ...base, kind: "checks", plan, rows: [] };
  }
  const row = macroRow("0", value, file.name);
  return { ...base, kind: "macros", rows: [row], entries: [{ id: "0", name: row.name, raw }] };
}
