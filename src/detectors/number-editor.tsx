import type { ScreenPickerAccess } from "../screen-picker";
import type { VisualRect } from "../visual-conditions";
import { AreaField } from "./area-field";
import { CheckedInput } from "./checked-input";
import { maxNumberPosition, numberComparisons, numberProblem, type DecimalMark, type NumberComparison, type NumberDetector } from "./number";

export function NumberDetectorEditor({ detector, area, picker, onChange }: { detector: NumberDetector; area: VisualRect; picker: ScreenPickerAccess; onChange: (detector: NumberDetector) => void }) {
  const { position, ...onlyNumber } = detector;
  const positionProblem = (text: string) => /^\d{1,2}$/.test(text.trim()) && Number(text) >= 1 ? "" : `Enter a whole number from 1 to ${maxNumberPosition}.`;
  return <>
    <AreaField label="Number area" rect={detector.scope.rect} area={area} picker={picker} onUse={(rect) => onChange({ ...detector, scope: { kind: "region", rect } })} />
    <label className="field"><span>Number to use</span><select value={position === undefined ? "only" : "position"} onChange={(event) => onChange(event.target.value === "only" ? onlyNumber : { ...detector, position: 1 })}><option value="only">The only one in the area</option><option value="position">One of several, by position</option></select></label>
    {position !== undefined && <CheckedInput label="Position, counted from the top left" numeric value={String(position)} problem={positionProblem} onChange={(text) => onChange({ ...detector, position: Number(text) })} />}
    <label className="field"><span>Decimal mark on screen</span><select value={detector.decimalMark} onChange={(event) => onChange({ ...detector, decimalMark: event.target.value as DecimalMark })}><option value="point">Point, as in 1,234.5</option><option value="comma">Comma, as in 1.234,5</option></select></label>
    <label className="field"><span>Match when the number is</span><select value={detector.comparison} onChange={(event) => onChange({ ...detector, comparison: event.target.value as NumberComparison })}>{Object.entries(numberComparisons).map(([value, label]) => <option key={value} value={value}>{label}</option>)}</select></label>
    <CheckedInput label="Compare with" numeric value={String(detector.value)} problem={numberProblem} onChange={(text) => onChange({ ...detector, value: Number(text) })} />
    <p className="playback-help">Cover only the number, or text of the same size. A missing or unclear number stops the macro; a condition that waits keeps trying until its time limit first. Very small digits can still be misread, above all in fonts with a slashed zero such as Consolas, so test the condition with the numbers you expect.</p>
  </>;
}
