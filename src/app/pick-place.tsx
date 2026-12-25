import { ScreenPickButton } from "../screen-picker";
import { useApp } from "./app-context";
import { usePage } from "./page-context";
import { NumberField } from "./ui";

const PIXEL_MIN = -2_147_483_648;
const PIXEL_MAX = 2_147_483_647;

/** Two numbers and the picker for one place on the screen. */
export function PlaceFields({ x, y, onChange }: { x: number; y: number; onChange: (place: { x?: number; y?: number }) => void }) {
  const { state } = useApp();
  const { locked } = usePage();
  return <>
    <div className="two">
      <NumberField label="Across" value={x} min={PIXEL_MIN} max={PIXEL_MAX} onChange={(value) => onChange({ x: value })} />
      <NumberField label="Down" value={y} min={PIXEL_MIN} max={PIXEL_MAX} onChange={(value) => onChange({ y: value })} />
    </div>
    <ScreenPickButton mode="point" label="Pick it on the screen" disabled={locked} emergencyGeneration={state.emergency.generation} onPick={(place) => onChange({ x: place.x, y: place.y })} />
  </>;
}
