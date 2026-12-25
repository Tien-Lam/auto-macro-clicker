import { useEffect, useId, useRef, useState } from "react";
import { libraryEntryKey } from "../library-organization";
import { useApp } from "./app-context";
import { readImport, type ImportPreview } from "./imports";
import { Dialog } from "./ui";
import { plural, quoted } from "./words";
import { errorText } from "./workspace";

/** Chooses a file, shows what is in it, and brings in what the user wants. */
export function ImportDialog({ onClose }: { onClose: () => void }) {
  const { state, store, library } = useApp();
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set());
  const [into, setInto] = useState<string | null>(state.screen.name === "macro" ? state.screen.id : null);
  const [error, setError] = useState("");
  const [reading, setReading] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const id = useId();
  const latest = useRef(0);
  useEffect(() => () => { latest.current += 1; }, []);

  async function read(file: File) {
    const request = ++latest.current;
    setError("");
    setPreview(null);
    setReading(true);
    try {
      const found = await readImport(file);
      if (latest.current !== request) return;
      setPreview(found);
      setChosen(new Set(found.rows.map((row) => row.id)));
    } catch (reason) { if (latest.current === request) setError(errorText(reason)); } finally { if (latest.current === request) setReading(false); }
  }
  async function bringIn(found: ImportPreview) {
    onClose();
    const result = await store.importFile(found, chosen, into);
    const entries = result?.imported.flatMap(({ inactive, macroId, storageKey, metadata }) =>
      metadata && (!inactive || storageKey) ? [{ key: libraryEntryKey(inactive ? { kind: "inactive", storageKey: storageKey! } : { kind: "active", id: macroId }), metadata }] : []) ?? [];
    if (entries.length) library.importMetadata(entries);
  }
  const isChecks = preview?.kind === "checks";
  const title = !preview ? "Import a file" : isChecks ? `${plural(preview.plan.rules.length, "check")} in ${quoted(preview.fileName)}` : `${plural(preview.rows.length, "macro")} in ${quoted(preview.fileName)}`;
  return <Dialog title={title} onClose={onClose}
    note={isChecks ? "Choose the macro that gets them. Checks that fit no step come in turned off." : "Your own macros are never replaced, and nothing you bring in can start by itself."}>
    <div className="fld"><label htmlFor={id}>{preview ? "Another file" : "A file with macros or checks"}</label>
      <input ref={input} id={id} type="file" accept="application/json,.json" onChange={(event) => { const file = event.target.files?.[0]; if (file) void read(file); }} /></div>
    {reading && <p role="status">Reading the file.</p>}
    {error && <p role="alert" className="wrong">{error}</p>}
    {preview?.warnings.map((warning) => <p key={warning} className="mut">{warning}</p>)}
    {!isChecks && preview?.rows.map((row) => <label key={row.id} className="li tick">
      <input type="checkbox" checked={chosen.has(row.id)} onChange={() => setChosen(new Set(chosen.has(row.id) ? [...chosen].filter((item) => item !== row.id) : [...chosen, row.id]))} />
      <span className="grow"><b>{row.name}</b><span className="mut">{row.detail}</span></span></label>)}
    {isChecks && <div className="fld" role="group" aria-label="Which macro"><span>Which macro</span><div className="chips">{state.macros.map((macro) => <button key={macro.id} type="button" className={into === macro.id ? "on" : ""} aria-pressed={into === macro.id} onClick={() => setInto(macro.id)}>{macro.name}</button>)}</div></div>}
    {preview && <button type="button" className="go" disabled={store.locked || (isChecks ? !into : !chosen.size)} onClick={() => void bringIn(preview)}>{isChecks ? "Bring them in" : `Bring in ${plural(chosen.size, "macro")}`}</button>}
  </Dialog>;
}
