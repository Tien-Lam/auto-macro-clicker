import { useId, useState } from "react";

/**
 * Keeps unfinished input such as "-" or "1," out of the condition, so that a draft
 * is always valid. An entry that cannot be used stays visible as invalid, which
 * blocks saving and testing, and the condition goes back to the value it had
 * before the edit, never to a part of what was typed. When the value changes in
 * another way, such as an import, the entry is dropped.
 */
export function CheckedInput({ label, value, problem, numeric, onChange }: {
  label: string; value: string; numeric?: boolean;
  /** Says what is wrong with an entry, or returns "" when it can be used. */
  problem: (text: string) => string;
  onChange: (text: string) => void;
}) {
  const errorId = useId();
  const [entry, setEntry] = useState<{ text: string; before: string; kept: string } | null>(null);
  const edit = entry?.kept === value ? entry : null;
  const error = edit ? problem(edit.text) : "";
  return <>
    <label className="field"><span>{label}</span><input type="text" inputMode={numeric ? "decimal" : undefined} value={edit?.text ?? value} aria-invalid={error ? true : undefined} aria-describedby={error ? errorId : undefined}
      onChange={(event) => {
        const text = event.target.value; const before = edit?.before ?? value;
        const next = problem(text) ? before : text;
        setEntry({ text, before, kept: numeric ? String(Number(next)) : next }); onChange(next);
      }} onBlur={() => { if (!error) setEntry(null); }} /></label>
    {error && <p id={errorId} className="field-error">{error}</p>}
  </>;
}
