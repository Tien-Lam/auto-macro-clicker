import { useId } from "react";
import { pickedColor, ScreenPickButton, type ScreenPickerAccess } from "../screen-picker";
import type { VisualRect } from "../visual-conditions";
import type { BarComparison, BarDetector, BarDirection } from "./bar";
import { ColorField, ToleranceField } from "./color-fields";

export function BarDetectorEditor({ detector, area, picker, onChange }: { detector: BarDetector; area: VisualRect; picker: ScreenPickerAccess; onChange: (detector: BarDetector) => void }) {
  const emptyHelpId = useId();
  const { emptyColor, ...withoutEmptyColor } = detector;
  const { rect } = detector.scope;
  return <>
    <p className="inline-help">Bar area: {rect.x}, {rect.y}, {rect.width} × {rect.height}</p>
    {picker && <ScreenPickButton mode="area" label="Pick bar on screen" {...picker} onPick={({ rect }) => onChange({ ...detector, scope: { kind: "region", rect } })} />}
    <button className="secondary-button" type="button" onClick={() => onChange({ ...detector, scope: { kind: "region", rect: area } })}>Use capture area as the bar</button>
    <p className="playback-help">Cover only the inside of the bar, from its empty end to its full end. Leave out any border.</p>
    <label className="field"><span>Bar fills towards</span><select value={detector.direction} onChange={(event) => onChange({ ...detector, direction: event.target.value as BarDirection })}><option value="right">The right</option><option value="left">The left</option><option value="up">The top</option><option value="down">The bottom</option></select></label>
    <ColorField label="Filled color" value={detector.color} onChange={(color) => onChange({ ...detector, color })} />
    {picker && <ScreenPickButton mode="color" label="Pick filled color on screen" {...picker} onPick={(selection) => onChange({ ...detector, color: pickedColor(selection) })} />}
    <label className="toggle"><input type="checkbox" checked={emptyColor !== undefined} aria-describedby={emptyHelpId} onChange={(event) => onChange(event.target.checked ? { ...detector, emptyColor: detector.color === "#808080" ? "#404040" : "#808080" } : withoutEmptyColor)} />Also check the empty color</label>
    <p id={emptyHelpId} className="playback-help">Choose the color of the unfilled part. Without it, the macro stops when the bar is empty, and anything covering the bar counts as empty, so the level can read too low. A cover in the empty color is never noticed.</p>
    {emptyColor !== undefined && <ColorField label="Empty color" value={emptyColor} onChange={(color) => onChange({ ...detector, emptyColor: color })} />}
    {emptyColor !== undefined && picker && <ScreenPickButton mode="color" label="Pick empty color on screen" {...picker} onPick={(selection) => onChange({ ...detector, emptyColor: pickedColor(selection) })} />}
    <ToleranceField value={detector.tolerance} onChange={(tolerance) => onChange({ ...detector, tolerance })} />
    <label className="field"><span>Match when the bar is</span><select value={detector.comparison} onChange={(event) => onChange({ ...detector, comparison: event.target.value as BarComparison })}><option value="atLeast">At least this full</option><option value="atMost">At most this full</option></select></label>
    <label className="field"><span>Bar level (%)</span><input type="number" min="0" max="100" value={detector.percent} onChange={(event) => onChange({ ...detector, percent: Number(event.target.value) })} /></label>
  </>;
}
