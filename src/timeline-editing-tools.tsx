import { useMemo, useState } from "react";
import { Copy, ClipboardPaste, Repeat, Undo2, Redo2 } from "lucide-react";
import { previewBulkTiming } from "./timeline-editing";
import type { InputStep } from "./types";

/** Input-only editing controls deliberately do not capture native state or visual references. */
export function TimelineEditingTools({ steps, selectedIds, disabled, canUndo, canRedo, canPaste,
  onUndo, onRedo, onCopy, onPaste, onDuplicate, onRepeat, onApplyTiming,
}: {
  steps: InputStep[]; selectedIds: ReadonlySet<string>; disabled: boolean;
  canUndo: boolean; canRedo: boolean; canPaste: boolean;
  onUndo: () => void; onRedo: () => void; onCopy: () => void; onPaste: () => void;
  onDuplicate: () => void; onRepeat: () => void; onApplyTiming: (steps: InputStep[]) => Promise<boolean>;
}) {
  const [timingOpen, setTimingOpen] = useState(false);
  const [kind, setKind] = useState<"scale" | "cap" | "set">("scale");
  const [fields, setFields] = useState<"delays" | "waits" | "both">("both");
  const [value, setValue] = useState("1");
  const preview = useMemo(() => {
    if (!timingOpen || selectedIds.size === 0) return null;
    try {
      if (!value.trim()) throw new Error("Enter a timing value.");
      return { result: previewBulkTiming(steps, selectedIds, { kind, fields, value: Number(value) }), error: null };
    } catch (error) {
      return { result: null, error: error instanceof Error ? error.message : String(error) };
    }
  }, [steps, selectedIds, kind, fields, value, timingOpen]);

  return <div className="timeline-editing-tools">
    <div className="button-row">
      <button className="icon-button" aria-label="Undo timeline edit" title="Undo timeline edit (Ctrl/Cmd+Z)" disabled={disabled || !canUndo} onClick={onUndo}><Undo2 size={16} /></button>
      <button className="icon-button" aria-label="Redo timeline edit" title="Redo timeline edit (Ctrl/Cmd+Shift+Z)" disabled={disabled || !canRedo} onClick={onRedo}><Redo2 size={16} /></button>
      <button className="secondary-button" disabled={disabled || !selectedIds.size} onClick={onCopy}><Copy size={14} /> Copy input</button>
      <button className="secondary-button" disabled={disabled || !canPaste} onClick={onPaste}><ClipboardPaste size={14} /> Paste input</button>
      <button className="secondary-button" disabled={disabled || !selectedIds.size} onClick={onDuplicate}>Duplicate input</button>
      <button className="secondary-button" disabled={disabled || !selectedIds.size} onClick={onRepeat}><Repeat size={14} /> Repeat in a loop</button>
      <button className="secondary-button" disabled={disabled || !selectedIds.size} aria-expanded={timingOpen} onClick={() => setTimingOpen(!timingOpen)}>Bulk timing</button>
    </div>
    <p className="inline-help">Input clipboard stays in this app session; visual conditions are not copied. Paste at the insertion cursor, after the selection, or at the end.</p>
    {timingOpen && <fieldset className="bulk-timing" disabled={disabled}>
      <legend>Preview timing for {selectedIds.size} selected steps</legend>
      <div className="button-row">
        <label className="field"><span>Timing operation</span><select value={kind} onChange={(event) => { const next = event.target.value as typeof kind; setKind(next); setValue(next === "scale" ? "1" : "100"); }}><option value="scale">Scale</option><option value="cap">Cap long pauses</option><option value="set">Set timing</option></select></label>
        <label className="field"><span>Timing fields</span><select value={fields} onChange={(event) => setFields(event.target.value as typeof fields)}><option value="both">Delays and waits</option><option value="delays">Input delays only</option><option value="waits">Wait durations only</option></select></label>
        <label className="field"><span>{kind === "scale" ? "Timing multiplier" : "Timing milliseconds"}</span><input type="number" min="0" step={kind === "scale" ? "0.1" : "1"} value={value} onChange={(event) => setValue(event.target.value)} /></label>
      </div>
      <p className="inline-help">Disabled steps are included. Recorded delays do not affect fixed-timing playback; Wait uses its duration, not its delay.</p>
      {preview?.error && <p className="field-error" role="alert">{preview.error}</p>}
      {preview?.result && <p role="status">{preview.result.changedCount} steps change · selected recorded timing {preview.result.beforeMs} ms → {preview.result.afterMs} ms</p>}
      <button className="primary-button" disabled={!preview?.result?.changedCount} onClick={() => { if (preview?.result) void onApplyTiming(preview.result.steps).then((saved) => { if (saved) setTimingOpen(false); }); }}>Apply timing</button>
    </fieldset>}
  </div>;
}
