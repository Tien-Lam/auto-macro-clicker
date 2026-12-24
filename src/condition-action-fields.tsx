import { useId } from "react";
import { MAX_MATCH_OFFSET, MAX_WAIT_MS, MIN_WAIT_INTERVAL_MS, usesMatchedPlace, withMatchPosition, withWait } from "./condition-action";
import { detectorKinds } from "./detectors";
import { MAX_VARIABLE_NAME } from "./flow-steps";
import type { VisualKey, VisualRule } from "./visual-conditions";

/** The outcomes to choose. A wait never ends on the answer it waits past, and a used match always continues. */
export function outcomeLabels({ wait, matchPosition }: VisualRule): { onMatch?: string; onMismatch?: string; onTimeout?: string } {
  return {
    ...(wait?.until !== "noMatch" && !matchPosition ? { onMatch: "On match" } : {}),
    ...(wait?.until !== "match" ? { onMismatch: wait ? "Once it no longer matches" : "On mismatch" } : {}),
    ...(wait ? { onTimeout: "On time-out" } : {}),
  };
}

function unavailableReason(rule: VisualRule, stepType: string | undefined): string {
  if (!detectorKinds[rule.detector.kind].reportsPlace) return "This kind of condition has no place on the screen.";
  if (rule.wait?.until === "noMatch") return "Something that no longer matches has no place on the screen.";
  if (stepType !== undefined && !usesMatchedPlace(stepType)) return "Attach the condition to a pointer move, button press, click or wheel action to use this.";
  return "";
}

/** Waiting, and using the matched place for the attached mouse action. */
export function ConditionActionFields({ rule, platform, stepType, onChange }: {
  rule: VisualRule; platform: VisualKey["platform"]; stepType: string | undefined; onChange: (rule: VisualRule) => void;
}) {
  const waitHelp = useId(); const placeHelp = useId(); const storeHelp = useId();
  const { wait, matchPosition } = rule;
  const reason = unavailableReason(rule, stepType);
  return <>
    {rule.detector.kind !== "variable" && <label className="field"><span>When to check</span><select value={wait?.until ?? "once"} aria-describedby={wait ? waitHelp : undefined} onChange={(event) => {
      const until = event.target.value;
      onChange(withWait(rule, until === "match" || until === "noMatch" ? { timeoutMs: 10_000, intervalMs: 250, onTimeout: { kind: "stop" }, ...wait, until } : null));
    }}><option value="once">Once</option><option value="match">Wait until it matches</option><option value="noMatch">Wait until it no longer matches</option></select></label>}
    {wait && <>
      <div className="two-column">
        <label className="field"><span>Time limit (ms)</span><input type="number" min="1" max={MAX_WAIT_MS} value={wait.timeoutMs} onChange={(event) => onChange(withWait(rule, { ...wait, timeoutMs: Number(event.target.value) }))} /></label>
        <label className="field"><span>Interval (ms)</span><input type="number" min={MIN_WAIT_INTERVAL_MS} max={MAX_WAIT_MS} value={wait.intervalMs} onChange={(event) => onChange(withWait(rule, { ...wait, intervalMs: Number(event.target.value) }))} /></label>
      </div>
      <p id={waitHelp} className="playback-help">Pausing or stopping the macro ends the wait and the run. The macro&apos;s own time limit ends it too.{platform === "windows" && " Skipping a button press skips its whole click or double-click."}</p>
    </>}
    {platform === "windows" && detectorKinds[rule.detector.kind].reads && <>
      <label className="field"><span>Keep what was read in a variable</span><input value={rule.storeAs ?? ""} maxLength={MAX_VARIABLE_NAME} placeholder="Not kept" aria-describedby={storeHelp} onChange={(event) => {
        const { storeAs: _, ...rest } = rule;
        onChange(event.target.value ? { ...rest, storeAs: event.target.value } : rest);
      }} /></label>
      <p id={storeHelp} className="playback-help">{detectorKinds[rule.detector.kind].reads === "number" ? "Keeps a number" : "Keeps text"} under this name, whatever the outcome. A later condition can compare it.</p>
    </>}
    {platform === "windows" && rule.detector.kind !== "variable" && <>
      <label className="toggle"><input type="checkbox" checked={Boolean(matchPosition)} disabled={Boolean(reason) && !matchPosition} aria-describedby={placeHelp} onChange={(event) => onChange(withMatchPosition(rule, event.target.checked ? { offsetX: 0, offsetY: 0 } : null))} />Use the matched place for this action</label>
      <p id={placeHelp} className="playback-help">{reason || (matchPosition
        ? "The action goes to the centre of the match plus the offset. The rest of a click or double-click goes there too, and pointer moves while the button is down. Only a match can continue."
        : "The action uses its recorded position.")}</p>
      {matchPosition && <div className="two-column">{(["offsetX", "offsetY"] as const).map((field) => <label className="field" key={field}><span>{field === "offsetX" ? "Offset X" : "Offset Y"}</span>
        <input type="number" min={-MAX_MATCH_OFFSET} max={MAX_MATCH_OFFSET} value={matchPosition[field]} onChange={(event) => onChange(withMatchPosition(rule, { ...matchPosition, [field]: Number(event.target.value) }))} /></label>)}</div>}
    </>}
  </>;
}
