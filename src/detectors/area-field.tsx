import { ScreenPickButton, type ScreenPickerAccess } from "../screen-picker";
import type { VisualRect } from "../visual-conditions";

/** Shows the area a condition reads, and says when the capture area above is a different one. */
export function AreaField({ label, rect, area, picker, onUse }: { label: string; rect: VisualRect; area: VisualRect; picker: ScreenPickerAccess; onUse: (rect: VisualRect) => void }) {
  const differs = (["x", "y", "width", "height"] as const).some((side) => rect[side] !== area[side]);
  return <>
    <p className="inline-help">{label}: {rect.x}, {rect.y}, {rect.width} × {rect.height}{differs ? ". The capture area above is different, and this condition does not use it yet." : ""}</p>
    {picker && <ScreenPickButton mode="area" label="Pick area to read on screen" {...picker} onPick={(selection) => onUse(selection.rect)} />}
    <button className="secondary-button" type="button" onClick={() => onUse(area)}>Use capture area</button>
  </>;
}
