import type { ScreenPickerAccess } from "../screen-picker";
import type { VisualRect } from "../visual-conditions";
import { AreaField } from "./area-field";
import { CheckedInput } from "./checked-input";
import { textProblem, type TextDetector } from "./text";

export function TextDetectorEditor({ detector, area, picker, onChange }: { detector: TextDetector; area: VisualRect; picker: ScreenPickerAccess; onChange: (detector: TextDetector) => void }) {
  const { scope } = detector;
  function changeScope(kind: TextDetector["scope"]["kind"]) {
    onChange({ ...detector, scope: kind === "region" ? { kind, rect: area } : { kind } });
  }
  return <>
    <label className="field"><span>Look for the words</span><select value={scope.kind} onChange={(event) => changeScope(event.target.value as TextDetector["scope"]["kind"])}><option value="region">In an area</option><option value="window">In the selected visible window</option><option value="screen">Anywhere on screen</option></select></label>
    {scope.kind === "region" && <AreaField label="Area" rect={scope.rect} area={area} picker={picker} onUse={(rect) => onChange({ ...detector, scope: { kind: "region", rect } })} />}
    <CheckedInput label="Words" value={detector.text} problem={textProblem} onChange={(text) => onChange({ ...detector, text })} />
    <label className="toggle"><input type="checkbox" checked={detector.wholeWords} onChange={(event) => onChange({ ...detector, wholeWords: event.target.checked })} />Whole words only</label>
    <p className="playback-help">Capital letters and spaces make no difference. The words must be in English letters and on one line. A small area with text of one size works best: small text beside much larger text can be missed, and missed words count as not found. Keep that in mind when a mismatch continues or branches. Waiting until the words are gone needs two checks in a row without them.</p>
    <p className="playback-help">This app counts too if it is visible there, including the words above. Move it away before testing or running. Reading happens on this PC.</p>
  </>;
}
