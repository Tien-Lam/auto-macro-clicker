import { useId, useMemo } from "react";
import type { VisualRect, VisualReference, VisualScope } from "../visual-conditions";
import type { ImageDetector } from "./image";

function preview(reference: VisualReference): string {
  const canvas = document.createElement("canvas"); canvas.width = reference.width; canvas.height = reference.height;
  const context = canvas.getContext("2d"); if (!context) return "";
  const pixels = Uint8ClampedArray.from(atob(reference.rgbaBase64), (char) => char.charCodeAt(0));
  context.putImageData(new ImageData(pixels, reference.width, reference.height), 0, 0);
  return canvas.toDataURL("image/png");
}

export function ImageDetectorEditor({ detector, area, onChange }: { detector: ImageDetector; area: VisualRect; onChange: (detector: ImageDetector) => void }) {
  const helpId = useId();
  const { reference, scope } = detector;
  const image = useMemo(() => preview(reference), [reference]);
  function changeScope(kind: VisualScope["kind"]) {
    onChange({ ...detector, scope: kind === "location" ? { kind, rect: { ...area, width: reference.width, height: reference.height } } : kind === "region" ? { kind, rect: area } : { kind } });
  }
  return <>
    {image && <img className="visual-reference" src={image} alt="Captured visual reference" />}
    <label className="field"><span>Search scope</span><select value={scope.kind} onChange={(event) => changeScope(event.target.value as VisualScope["kind"])}><option value="location">Fixed location</option><option value="region">Bounded region</option><option value="window">Selected visible window</option><option value="screen">Anywhere on screen</option></select></label>
    {(scope.kind === "region" || scope.kind === "location") && <>
      <p className="inline-help">Search bounds: {scope.rect.x}, {scope.rect.y}, {scope.rect.width} × {scope.rect.height}</p>
      <button className="secondary-button" type="button" onClick={() => changeScope(scope.kind)}>Use capture area as search bounds</button>
    </>}
    <label className="field"><span>Minimum similarity (%)</span><input type="number" min="1" max="100" value={detector.thresholdPercent} onChange={(event) => onChange({ ...detector, thresholdPercent: Number(event.target.value) })} aria-describedby={helpId} /></label>
    <p id={helpId} className="playback-help">100 requires identical RGB pixels. Lower values allow more color difference.</p>
  </>;
}
