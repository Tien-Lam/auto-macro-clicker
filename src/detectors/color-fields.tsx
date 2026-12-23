import { useId } from "react";

export function ColorField({ label, value, onChange }: { label: string; value: string; onChange: (color: string) => void }) {
  return <label className="field"><span>{label} ({value})</span><input type="color" value={value} onChange={(event) => onChange(event.target.value)} /></label>;
}
export function ToleranceField({ value, onChange }: { value: number; onChange: (tolerance: number) => void }) {
  const helpId = useId();
  return <>
    <label className="field"><span>Color tolerance (0–255)</span><input type="number" min="0" max="255" value={value} onChange={(event) => onChange(Number(event.target.value))} aria-describedby={helpId} /></label>
    <p id={helpId} className="playback-help">How far red, green and blue may each be from the color. 0 requires the exact color.</p>
  </>;
}
