import { pickedColor, ScreenPickButton, type ScreenPickerAccess } from "../screen-picker";
import type { VisualRect, VisualScope } from "../visual-conditions";
import { ColorField, ToleranceField } from "./color-fields";
import type { PixelDetector } from "./pixel";

export function PixelDetectorEditor({ detector, area, picker, onChange }: { detector: PixelDetector; area: VisualRect; picker: ScreenPickerAccess; onChange: (detector: PixelDetector) => void }) {
  const { scope } = detector;
  function changeScope(kind: VisualScope["kind"]) {
    onChange({ ...detector, scope: kind === "location" ? { kind, rect: { ...area, width: 1, height: 1 } } : kind === "region" ? { kind, rect: area } : { kind } });
  }
  return <>
    <label className="field"><span>Look for the color</span><select value={scope.kind} onChange={(event) => changeScope(event.target.value as VisualScope["kind"])}><option value="location">At one point</option><option value="region">Anywhere in an area</option><option value="window">Anywhere in the selected visible window</option><option value="screen">Anywhere on screen</option></select></label>
    {scope.kind === "location" && <p className="inline-help">Point: {scope.rect.x}, {scope.rect.y}</p>}
    {scope.kind === "region" && <p className="inline-help">Area: {scope.rect.x}, {scope.rect.y}, {scope.rect.width} × {scope.rect.height}</p>}
    {(scope.kind === "location" || scope.kind === "region") && <button className="secondary-button" type="button" onClick={() => changeScope(scope.kind)}>{scope.kind === "location" ? "Use capture X and Y as the point" : "Use capture area"}</button>}
    <ColorField label="Color" value={detector.color} onChange={(color) => onChange({ ...detector, color })} />
    {picker && <ScreenPickButton mode="color" label={scope.kind === "location" ? "Pick color and point on screen" : undefined} {...picker} onPick={(selection) => onChange({
      ...detector,
      color: pickedColor(selection),
      scope: scope.kind === "location" ? { kind: "location", rect: { x: selection.x, y: selection.y, width: 1, height: 1 } } : scope,
    })} />}
    <ToleranceField value={detector.tolerance} onChange={(tolerance) => onChange({ ...detector, tolerance })} />
    {scope.kind !== "location" && <p className="playback-help">This app counts too if it is visible there, including the color shown above. Move it away before testing or running, or use a smaller area.</p>}
    <p className="playback-help">Testing shows the color that was found{scope.kind === "location" ? "" : ", or the closest one if there is no match"}.</p>
  </>;
}
