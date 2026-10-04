import { useEffect, useRef, useState } from "react";
import { exportMacroBundle, importMacroBundle, previewMacroBundle } from "./ipc";
import { MAX_MACRO_BUNDLE_BYTES, type MacroBundleImportResult, type MacroBundlePreview, type MacroBundleSelection } from "./macro-bundle";
import type { LibraryEntryMetadata } from "./library-organization";

export interface MacroBundleSource {
  key: string; name: string; selection: MacroBundleSelection; metadata: LibraryEntryMetadata;
}
export interface MacroBundlePanelProps {
  sources: readonly MacroBundleSource[];
  selectedKey: string | null;
  disabled: boolean;
  disabledReason?: string;
  emergencyGeneration: number;
  onBusyChange?: (busy: boolean) => void;
  onImported: (result: MacroBundleImportResult) => Promise<string | null | void>;
}

function downloadBundle(raw: string) {
  const url = URL.createObjectURL(new Blob([raw], { type: "application/json" }));
  const anchor = document.createElement("a");
  anchor.href = url; anchor.download = "macro-bundle.json"; anchor.click();
  URL.revokeObjectURL(url);
}

export function MacroBundlePanel(props: MacroBundlePanelProps) {
  const [busy, setBusy] = useState(false);
  const [includeMetadata, setIncludeMetadata] = useState(false);
  const [importMetadata, setImportMetadata] = useState(false);
  const [raw, setRaw] = useState("");
  const [preview, setPreview] = useState<MacroBundlePreview | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [error, setError] = useState(""); const [status, setStatus] = useState("");
  const current = useRef(props); current.current = props;
  const owner = useRef(0); const pending = useRef(false);
  useEffect(() => {
    owner.current += 1;
    setRaw(""); setPreview(null); setSelected(new Set());
    return () => { owner.current += 1; };
  }, [props.emergencyGeneration]);
  const locked = props.disabled || busy;

  async function perform(action: (owns: () => boolean) => Promise<void>) {
    if (pending.current || current.current.disabled) return;
    pending.current = true;
    const operation = ++owner.current;
    const generation = current.current.emergencyGeneration;
    const owns = () => owner.current === operation && current.current.emergencyGeneration === generation;
    setBusy(true); props.onBusyChange?.(true); setError(""); setStatus("");
    try { await action(owns); }
    catch (failure) { if (owns()) setError(failure instanceof Error ? failure.message : String(failure)); }
    finally {
      pending.current = false;
      setBusy(false); current.current.onBusyChange?.(false);
    }
  }
  async function exportSources(sources: readonly MacroBundleSource[], owns: () => boolean) {
    const output = await exportMacroBundle(sources.map((source) => ({
      ...source.selection, ...(includeMetadata ? { metadata: source.metadata } : {}),
    })));
    if (!owns()) return;
    downloadBundle(output); setStatus(`Exported ${sources.length} complete macro ${sources.length === 1 ? "bundle entry" : "bundle entries"}.`);
  }
  return <details className="macro-bundle-panel">
    <summary>Complete macro bundles</summary>
    <p className="playback-help">Transfer saved macro profiles and all saved visual guards together. Unsaved drafts are not exported. Existing macros are never overwritten; imported copies use Manual triggers and must reselect their window target. No input or permission requests are made.</p>
    {props.disabled && <p className="inline-help">{props.disabledReason ?? "Stop recording and playback and wait for configuration saves before using bundles."}</p>}
    {error && <p className="field-error" role="alert">{error}</p>}
    <fieldset disabled={locked} className="visual-fields"><legend>Export complete bundles</legend>
      <label className="toggle"><input type="checkbox" checked={includeMetadata} onChange={(event) => setIncludeMetadata(event.target.checked)} />Include device-local tags and favorites</label>
      <div className="button-row">
        <button type="button" className="secondary-button" disabled={!props.sources.some((source) => source.key === props.selectedKey)} onClick={() => void perform((owns) => exportSources(props.sources.filter((source) => source.key === props.selectedKey), owns))}>Export selected complete bundle</button>
        <button type="button" className="secondary-button" disabled={!props.sources.length} onClick={() => void perform((owns) => exportSources(props.sources, owns))}>Export all complete bundles</button>
      </div>
      <p className="inline-help">Unsupported stored entries are not bundled. Use the existing Export all recovery workflow to preserve unsupported raw data.</p>
    </fieldset>
    <label className="field"><span>Preview complete macro bundle</span>
      <input type="file" accept="application/json,.json" disabled={locked} onChange={(event) => {
        const file = event.target.files?.[0]; event.target.value = ""; if (!file) return;
        void perform(async (owns) => {
          setRaw(""); setPreview(null); setSelected(new Set());
          if (file.size > MAX_MACRO_BUNDLE_BYTES) throw new Error("Macro bundle exceeds the 32 MiB size limit.");
          const nextRaw = await file.text(); if (!owns()) return;
          const result = await previewMacroBundle(nextRaw); if (!owns()) return;
          setRaw(nextRaw); setPreview(result); setSelected(new Set(result.entries.map((entry) => entry.entryId)));
          setStatus("Bundle validated. Review conflicts and choose entries before importing new copies.");
        });
      }} />
    </label>
    {preview && <fieldset disabled={locked} className="visual-fields"><legend>Bundle import preview</legend>
      {preview.warnings.map((warning, index) => <p className="inline-help" key={index}>{warning}</p>)}
      <div className="button-row"><button className="secondary-button" type="button" onClick={() => setSelected(new Set(preview.entries.map((entry) => entry.entryId)))}>Select all bundle entries</button>
        <button className="secondary-button" type="button" onClick={() => setSelected(new Set())}>Clear bundle selection</button></div>
      {preview.entries.map((entry) => <div key={entry.entryId}>
        <label className="toggle"><input type="checkbox" checked={selected.has(entry.entryId)} onChange={(event) => {
          const next = new Set(selected); if (event.target.checked) next.add(entry.entryId); else next.delete(entry.entryId); setSelected(next);
        }} />{entry.name} — {entry.platform}, {entry.stepCount} steps, {entry.conditionCount} visual conditions{entry.inactive ? ", inactive" : ", Manual copy"}</label>
        <p className="inline-help">Source ID: {entry.macroId}. {entry.conflicts.length ? `Conflicts: ${entry.conflicts.join("; ")}. Imported with new identities; originals remain unchanged.` : "No existing identity or name conflicts."}</p>
        {entry.metadata && <p className="inline-help">Optional organization: {entry.metadata.favorite ? "favorite; " : ""}{entry.metadata.tags.join(", ") || "no tags"}</p>}
      </div>)}
      <label className="toggle"><input type="checkbox" checked={importMetadata} onChange={(event) => setImportMetadata(event.target.checked)} />Apply bundled tags and favorites on this device</label>
      <p className="playback-help">Import creates {selected.size} new {selected.size === 1 ? "copy" : "copies"}. Saved guards and references are imported in the same guarded transaction. Schema v2 stays inactive.</p>
      <div className="button-row"><button className="primary-button" type="button" disabled={!selected.size} onClick={() => void perform(async (owns) => {
        const result = await importMacroBundle(raw, [...selected], preview.digest, current.current.emergencyGeneration);
        // Always refresh committed data, even if emergency stop invalidated this panel operation.
        const applied = importMetadata ? result : { ...result, imported: result.imported.map(({ metadata: _metadata, ...entry }) => entry) };
        const warning = await current.current.onImported(applied);
        if (!owns()) return;
        setRaw(""); setPreview(null); setSelected(new Set()); setStatus(result.message);
        if (warning) setError(`Macros and guards were imported. ${warning}`);
      })}>Import selected as new copies</button>
        <button className="secondary-button" type="button" onClick={() => { owner.current += 1; setRaw(""); setPreview(null); setSelected(new Set()); setStatus("Bundle preview discarded; nothing imported."); }}>Cancel bundle import</button></div>
    </fieldset>}
    <p role="status" aria-live="polite">{busy ? "Working on complete macro bundle…" : status}</p>
  </details>;
}
