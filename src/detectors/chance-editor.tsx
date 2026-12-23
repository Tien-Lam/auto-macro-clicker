import { useId } from "react";
import type { ChanceDetector } from "./chance";

export function ChanceDetectorEditor({ detector, onChange }: { detector: ChanceDetector; onChange: (detector: ChanceDetector) => void }) {
  const helpId = useId();
  return <>
    <label className="field"><span>Chance of a match (%)</span><input type="number" min="1" max="100" value={detector.percent} onChange={(event) => onChange({ ...detector, percent: Number(event.target.value) })} aria-describedby={helpId} /></label>
    <p id={helpId} className="playback-help">Decided again each time the macro reaches this step. Nothing on the screen is checked.</p>
  </>;
}
