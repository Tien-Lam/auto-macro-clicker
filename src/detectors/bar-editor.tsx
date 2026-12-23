import { useId } from "react";
import type { VisualRect } from "../visual-conditions";
import type { BarComparison, BarDetector, BarDirection } from "./bar";
import { ColorField, ToleranceField } from "./color-fields";

export function BarDetectorEditor({ detector, area, onChange }: { detector: BarDetector; area: VisualRect; onChange: (detector: BarDetector) => void }) {
  const emptyHelpId = useId();
  const { emptyColor, ...withoutEmptyColor } = detector;
  const { rect } = detector.scope;
  return <>
    <p className="inline-help">Bar area: {rect.x}, {rect.y}, {rect.width} × {rect.height}</p>
    <button className="secondary-button" type="button" onClick={() => onChange({ ...detector, scope: { kind: "region", rect: area } })}>Use capture area as the bar</button>
    <p className="playback-help">Cover only the inside of the bar, from its empty end to its full end.</p>
    <label className="field"><span>Bar fills towards</span><select value={detector.direction} onChange={(event) => onChange({ ...detector, direction: event.target.value as BarDirection })}><option value="right">The right</option><option value="left">The left</option><option value="up">The top</option><option value="down">The bottom</option></select></label>
    <ColorField label="Filled color" value={detector.color} onChange={(color) => onChange({ ...detector, color })} />
    <label className="toggle"><input type="checkbox" checked={emptyColor !== undefined} aria-describedby={emptyHelpId} onChange={(event) => onChange(event.target.checked ? { ...detector, emptyColor: detector.color === "#000000" ? "#ffffff" : "#000000" } : withoutEmptyColor)} />Also check the empty color</label>
    <p id={emptyHelpId} className="playback-help">Needed to read 0%, and to notice when something covers the empty part. Without it, a bar with no fill cannot be told from a missing bar, so the macro stops.</p>
    {emptyColor !== undefined && <ColorField label="Empty color" value={emptyColor} onChange={(color) => onChange({ ...detector, emptyColor: color })} />}
    <ToleranceField value={detector.tolerance} onChange={(tolerance) => onChange({ ...detector, tolerance })} />
    <label className="field"><span>Match when the bar is</span><select value={detector.comparison} onChange={(event) => onChange({ ...detector, comparison: event.target.value as BarComparison })}><option value="atLeast">At least this full</option><option value="atMost">At most this full</option></select></label>
    <label className="field"><span>Bar level (%)</span><input type="number" min="0" max="100" value={detector.percent} onChange={(event) => onChange({ ...detector, percent: Number(event.target.value) })} /></label>
  </>;
}
