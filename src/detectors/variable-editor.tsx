import { ValueFields } from "../flow-step-fields";
import { MAX_VARIABLE_NAME } from "../flow-steps";
import { comparisonsFor, variableComparisons, type VariableComparison, type VariableDetector } from "./variable";

export function VariableDetectorEditor({ detector, onChange }: { detector: VariableDetector; onChange: (detector: VariableDetector) => void }) {
  return <>
    <label className="field"><span>Variable to compare</span><input value={detector.name} maxLength={MAX_VARIABLE_NAME} onChange={(event) => onChange({ ...detector, name: event.target.value })} /></label>
    <label className="field"><span>Matches when the variable</span><select value={detector.comparison} onChange={(event) => onChange({ ...detector, comparison: event.target.value as VariableComparison })}>
      {comparisonsFor(detector.value).map((item) => <option key={item} value={item}>{variableComparisons[item]}</option>)}
    </select></label>
    <ValueFields value={detector.value} disabled={false} onChange={(value) => onChange({
      ...detector, value, comparison: comparisonsFor(value).includes(detector.comparison) ? detector.comparison : "equal",
    })} />
    <p className="playback-help">Playback stops with an error when the variable has no value yet, or holds text where a number is expected.</p>
  </>;
}
