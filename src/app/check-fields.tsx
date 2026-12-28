import { useId, useMemo, useState } from "react";
import type { ReactNode } from "react";
import { mapConditionOutcomes, MAX_MATCH_OFFSET, MAX_WAIT_MS, MIN_WAIT_INTERVAL_MS, skipsWholeClick, usesMatchedPlace, withMatchPosition, withWait } from "../condition-action";
import { describeDetection, detectorKinds, type Detection, type Detector } from "../detectors";
import type { BarDetector } from "../detectors/bar";
import type { ImageDetector } from "../detectors/image";
import { maxNumberPosition, numberComparisons, numberProblem, type NumberComparison, type NumberDetector } from "../detectors/number";
import type { PixelDetector } from "../detectors/pixel";
import { textProblem } from "../detectors/text";
import { comparisonsFor, variableComparisons, type VariableDetector } from "../detectors/variable";
import { variableNameProblem } from "../flow-steps";
import { invoke } from "../ipc";
import { pickedColor, ScreenPickButton } from "../screen-picker";
import type { VisualOutcome, VisualRect, VisualReference, VisualRule, VisualScope, VisualTarget } from "../visual-conditions";
import { useApp } from "./app-context";
import { enclosingLoopEnd, jumpTargets } from "./flow-model";
import { RememberedValue } from "./step-fields";
import { CheckedField, Chips, NumberField, SecondsField, Toggle } from "./ui";
import { checkExits, type OutcomeField } from "./words";

interface CheckStep { id: string; type: string; enabled: boolean }
export interface CheckFieldsProps {
  rule: VisualRule;
  steps: readonly CheckStep[];
  nameOf: (index: number) => string;
  /** Names that a step or another check remembers. */
  names: readonly string[];
  target: VisualTarget;
  generation: number;
  onChange: (rule: VisualRule, field: string) => void;
}
type Access = Pick<CheckFieldsProps, "target" | "generation">;

const PIXEL_MIN = -2_147_483_648;
const PIXEL_MAX = 2_147_483_647;
const MAX_SIDE = 16_000;
const FIRST_AREA: VisualRect = { x: 0, y: 0, width: 200, height: 100 };
const NEARBY_TARGETS = 8;

export function captureReference(rect: VisualRect, { target, generation }: Access): Promise<VisualReference> {
  return invoke<VisualReference>("capture_visual_reference", { rect, target, expectedEmergencyGeneration: generation });
}

/** Everything about one check, in the order in which people think of it: what, where, how patient, and then what. */
export function CheckFields(props: CheckFieldsProps) {
  const { rule, steps, target, generation, names } = props;
  const { detector, wait, matchPosition } = rule;
  const windows = target.platform === "windows";
  const info = detectorKinds[detector.kind];
  const at = steps.findIndex((step) => step.id === rule.beforeStepId);
  // Without the wait or the place, a plain skip would leave the release of the click behind.
  const onChange: CheckFieldsProps["onChange"] = (next, field) => props.onChange(windows && steps[at]?.type === "mouseDown"
    ? mapConditionOutcomes(next, (outcome) => skipsWholeClick(rule, outcome) && !skipsWholeClick(next, outcome) ? { kind: "skipClick" } : outcome) : next, field);
  const change = (next: Detector, field: string) => onChange({ ...rule, detector: next }, field);
  const access = { target, generation };
  const canUsePlace = windows && info.reportsPlace && wait?.until !== "noMatch" && at >= 0 && usesMatchedPlace(steps[at].type);

  return <>
    {detector.kind === "image" && <ImageFields {...access} detector={detector} onChange={change} />}
    {detector.kind === "pixel" && <PixelFields {...access} detector={detector} onChange={change} />}
    {detector.kind === "bar" && <BarFields {...access} detector={detector} onChange={change} />}
    {detector.kind === "text" && <>
      <CheckedField label="Words to find" value={detector.text} read={(text) => textProblem(text) || null} onChange={(text) => change({ ...detector, text }, "text")} help="English letters, on one line. Capital letters make no difference. Reading happens on this PC." />
      <Chips label="Match" value={detector.wholeWords} choices={[{ value: true, label: "Whole words" }, { value: false, label: "Parts of words too" }]} onChange={(wholeWords) => change({ ...detector, wholeWords }, "whole")} />
      <ScopeFields {...access} scope={detector.scope} kinds={["region", "window", "screen"]} onChange={(scope) => change({ ...detector, scope: scope as typeof detector.scope }, "scope")} help="Small text beside much larger text can be missed, so a small area works best." />
    </>}
    {detector.kind === "number" && <NumberFields {...access} detector={detector} onChange={change} />}
    {detector.kind === "variable" && <VariableFields detector={detector} names={names} onChange={change} />}
    {detector.kind === "chance" && <NumberField label="Chance in %" min={1} max={100} value={detector.percent} onChange={(percent) => change({ ...detector, percent }, "percent")} help="Decided again each time." />}
    {detector.kind !== "variable" && <TryNow key={JSON.stringify(rule)} {...access} rule={rule} />}

    {detector.kind !== "variable" && detector.kind !== "chance" && <Chips label="How patient" value={wait?.until ?? "once"} onChange={(until) =>
      onChange(withWait(rule, until === "once" ? null : { timeoutMs: 10_000, intervalMs: 250, onTimeout: { kind: "stop" }, ...wait, until }), "wait")}
      choices={[{ value: "once", label: "Look once" }, { value: "match", label: ["image", "pixel", "text"].includes(detector.kind) ? "Wait until it is there" : "Wait until it is so" }, { value: "noMatch", label: ["image", "pixel", "text"].includes(detector.kind) ? "Wait until it is gone" : "Wait until it is no longer so" }]} />}
    {wait && <>
      <SecondsField label="Give up after … seconds" min={1} max={MAX_WAIT_MS} value={wait.timeoutMs} onChange={(timeoutMs) => onChange({ ...rule, wait: { ...wait, timeoutMs } }, "timeout")} />
      <SecondsField label="Look again every … seconds" min={MIN_WAIT_INTERVAL_MS} max={MAX_WAIT_MS} value={wait.intervalMs} onChange={(intervalMs) => onChange({ ...rule, wait: { ...wait, intervalMs } }, "interval")} />
    </>}

    <h3>Then</h3>
    {checkExits(rule).map(({ field, label, outcome }) => field === "onMatch" && matchPosition
      ? <p key={field} className="mut">{label}: click right there.</p>
      : <OutcomeFields key={field} {...props} onChange={onChange} at={at} field={field} label={label} outcome={outcome} />)}
    {info.usesScreen && <p className="mut">If the screen can’t be read at all, the macro stops.</p>}

    {(canUsePlace || matchPosition) && <Toggle label="Click exactly where it was found" on={Boolean(matchPosition)} onChange={(on) => onChange(withMatchPosition(rule, on ? { offsetX: 0, offsetY: 0 } : null), "place")}
      help={matchPosition ? "The middle of what was found. The rest of a click or double-click goes there too." : undefined} />}
    {matchPosition && <div className="two">
      <NumberField label="Shift across, in pixels" min={-MAX_MATCH_OFFSET} max={MAX_MATCH_OFFSET} value={matchPosition.offsetX} onChange={(offsetX) => onChange({ ...rule, matchPosition: { ...matchPosition, offsetX } }, "shiftX")} />
      <NumberField label="Shift down, in pixels" min={-MAX_MATCH_OFFSET} max={MAX_MATCH_OFFSET} value={matchPosition.offsetY} onChange={(offsetY) => onChange({ ...rule, matchPosition: { ...matchPosition, offsetY } }, "shiftY")} />
    </div>}
    {windows && info.reads && <CheckedField label="Remember what it read as" value={rule.storeAs ?? ""} help="Leave empty if you don’t need it. A later check can compare it." read={(name) => name ? variableNameProblem(name) : null} onChange={(name) => {
      const { storeAs: _, ...rest } = rule;
      onChange(name ? { ...rest, storeAs: name } : rest, "store");
    }} />}
    <Toggle label="This check is on" on={rule.enabled} onChange={(enabled) => onChange({ ...rule, enabled }, "enabled")} />
  </>;
}

function OutcomeFields({ rule, steps, nameOf, target, at, field, label, outcome, onChange }: CheckFieldsProps & { at: number; field: OutcomeField; label: string; outcome: VisualOutcome }) {
  const change = (next: VisualOutcome) => onChange(field === "onTimeout" ? { ...rule, wait: { ...rule.wait!, onTimeout: next } } : { ...rule, [field]: next }, field);
  const reachable = at < 0 ? [] : jumpTargets(steps, at);
  const indexOf = (id: string) => steps.findIndex((step) => step.id === id);
  // The end of a press or a path is rarely where a macro should go on.
  const nearby = reachable.filter(({ type }) => !["mouseMove", "mouseUp", "keyUp"].includes(type)).slice(0, NEARBY_TARGETS);
  const jump = outcome.kind === "jump" ? outcome.stepId : null;
  const chosen = jump === null ? -1 : indexOf(jump);
  if (chosen >= 0 && !nearby.some(({ id }) => id === jump)) nearby.push(steps[chosen]);
  // A press is only half of a click. Skipping it alone is offered where nothing else works, and kept where a macro has it.
  const press = steps[at]?.type === "mouseDown";
  const pressOnly = press && (target.platform !== "windows" || (outcome.kind === "skip" && !skipsWholeClick(rule, outcome)));
  const skips = [
    ...(press && target.platform === "windows" ? [{ value: "skipClick" as const, label: "Skip the whole click" }] : []),
    ...(pressOnly ? [{ value: "skip" as const, label: "Skip only the press" }] : press ? [] : [{ value: "skip" as const, label: "Skip this step" }]),
  ];
  const kind = outcome.kind === "skip" || outcome.kind === "skipClick" ? (press && !pressOnly ? "skipClick" : "skip") : outcome.kind;
  const inRepeat = at >= 0 && enclosingLoopEnd(steps, at) !== null;
  return <>
    <Chips label={label} value={kind} help={kind === "skip" && pressOnly ? "The button is still let go later, without having been pressed." : undefined} onChange={(kind) => change(kind === "jump" ? { kind, stepId: (nearby[1] ?? nearby[0] ?? reachable[0]).id } : { kind })}
      choices={[
        ...(rule.matchPosition ? [] : [{ value: "continue" as const, label: "Do this step" }]), ...skips,
        ...(reachable.length || jump ? [{ value: "jump" as const, label: "Jump ahead" }] : []), { value: "stop", label: "Stop the macro" },
        ...(inRepeat || outcome.kind === "exitLoop" ? [{ value: "exitLoop" as const, label: "Leave the repeat" }] : []),
      ]} />
    {jump !== null && <>
      <Chips label={`${label}: jump to`} value={jump} choices={nearby.map(({ id }) => ({ value: id, label: `${indexOf(id) + 1} ${nameOf(indexOf(id))}` }))} onChange={(stepId) => change({ kind: "jump", stepId })} />
      {reachable.length > nearby.length && <CheckedField label="Or the number of a step" inputMode="numeric" value={chosen < 0 ? "" : String(chosen + 1)}
        read={(text) => reachable.some(({ id }) => String(indexOf(id) + 1) === text.trim()) ? null : "Enter the number of a later step that is on, and not inside another repeat."}
        onChange={(text) => change({ kind: "jump", stepId: steps[Number(text) - 1].id })} />}
    </>}
  </>;
}

/** Looks once, now, without clicking or typing. */
function TryNow({ rule, target, generation }: Access & { rule: VisualRule }) {
  const { store } = useApp();
  const [result, setResult] = useState<{ text: string; failed: boolean } | null>(null);
  const [looking, setLooking] = useState(false);
  async function look() {
    if (looking) return;
    setLooking(true);
    try {
      setResult({ text: describeDetection(rule.detector.kind, await store.whileUsingScreen(() => invoke<Detection>("test_visual_condition", { rule, target, expectedEmergencyGeneration: generation }))), failed: false });
    } catch (error) {
      setResult({ text: error instanceof Error ? error.message : String(error), failed: true });
    } finally { setLooking(false); }
  }
  return <div>
    <button type="button" className="b" aria-disabled={looking} onClick={() => void look()}>{looking ? "Looking" : detectorKinds[rule.detector.kind].usesScreen ? "Check the screen now" : "Try it once"}</button>
    <p role={result?.failed ? "alert" : "status"} className={result?.failed ? "wrong" : "mut"}>{result?.text}</p>
  </div>;
}

// ---- where to look

function PickButton({ target, generation, ...props }: Access & Omit<Parameters<typeof ScreenPickButton>[0], "disabled" | "emergencyGeneration">) {
  return target.platform === "windows" ? <ScreenPickButton {...props} disabled={false} emergencyGeneration={generation} /> : null;
}

/** An area with the picker. The numbers are there for the keyboard, and for a Mac, which has no picker. */
function AreaFields({ label = "Pick the area on the screen", rect, onChange, ...access }: Access & { label?: string; rect: VisualRect; onChange: (rect: VisualRect) => void }) {
  const [typing, setTyping] = useState(access.target.platform === "macos");
  const side = (field: keyof VisualRect, name: string) => <NumberField label={name} min={field === "x" || field === "y" ? PIXEL_MIN : 1} max={field === "x" || field === "y" ? PIXEL_MAX : MAX_SIDE} value={rect[field]} onChange={(value) => onChange({ ...rect, [field]: value })} />;
  return <>
    <PickButton {...access} mode="area" label={label} onPick={(selection) => { if (selection.kind === "area") onChange(selection.rect); }} />
    {typing ? <div className="two">{side("x", "Left")}{side("y", "Top")}{side("width", "Width")}{side("height", "Height")}</div>
      : <p className="mut">{rect.width} by {rect.height} pixels at {rect.x}, {rect.y}. <button type="button" className="q" onClick={() => setTyping(true)}>Type the numbers</button></p>}
  </>;
}

const SCOPE_LABELS: Record<VisualScope["kind"], string> = { location: "At one spot", region: "In one area", window: "In the chosen window", screen: "Anywhere on the screen" };

/** `spot` is the size that "At one spot" needs. */
function ScopeFields({ scope, kinds, spot, help, onChange, ...access }: Access & { scope: VisualScope; kinds: readonly VisualScope["kind"][]; spot?: { width: number; height: number }; help?: ReactNode; onChange: (scope: VisualScope) => void }) {
  const [last, setLast] = useState(FIRST_AREA);
  const rect = "rect" in scope ? scope.rect : last;
  return <>
    <Chips label="Where to look" value={scope.kind} choices={kinds.map((kind) => ({ value: kind, label: SCOPE_LABELS[kind] }))} help={help} onChange={(kind) => {
      setLast(rect);
      onChange(kind === "location" ? { kind, rect: { ...rect, ...spot } } : kind === "region" ? { kind, rect: { ...rect, width: Math.max(rect.width, spot?.width ?? 1), height: Math.max(rect.height, spot?.height ?? 1) } } : { kind });
    }} />
    {scope.kind === "region" && <AreaFields {...access} rect={scope.rect} onChange={(next) => onChange({ kind: "region", rect: next })} />}
    {scope.kind === "location" && <div className="two">
      <NumberField label="Across" min={PIXEL_MIN} max={PIXEL_MAX} value={scope.rect.x} onChange={(x) => onChange({ kind: "location", rect: { ...scope.rect, x } })} />
      <NumberField label="Down" min={PIXEL_MIN} max={PIXEL_MAX} value={scope.rect.y} onChange={(y) => onChange({ kind: "location", rect: { ...scope.rect, y } })} />
    </div>}
    {(scope.kind === "screen" || scope.kind === "window") && <p className="mut">A smaller area is faster and safer.{scope.kind === "screen" && " This app counts too while it is visible."}</p>}
  </>;
}

// ---- what to look for

type FieldsOf<Kind extends Detector> = Access & { detector: Kind; onChange: (detector: Detector, field: string) => void };

function ColorFields({ label, value, onChange, onPick, ...access }: Access & { label: string; value: string; onChange: (color: string) => void; onPick?: (color: string, x: number, y: number) => void }) {
  const id = useId();
  return <div className="fld">
    <label htmlFor={id}>{label}, {value}</label>
    <input id={id} type="color" value={value} onChange={(event) => onChange(event.target.value)} />
    <PickButton {...access} mode="color" label={`Pick ${label.toLowerCase()} on the screen`} onPick={(selection) => {
      if (selection.kind !== "color") return;
      if (onPick) onPick(pickedColor(selection), selection.x, selection.y); else onChange(pickedColor(selection));
    }} />
  </div>;
}
const ToleranceField = ({ value, onChange }: { value: number; onChange: (tolerance: number) => void }) =>
  <NumberField label="The color may differ by" min={0} max={255} value={value} onChange={onChange} help="From 0, exactly this color, to 255. It counts for red, green and blue each." />;

function pictureUrl({ width, height, rgbaBase64 }: VisualReference): string {
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  canvas.getContext("2d")?.putImageData(new ImageData(Uint8ClampedArray.from(atob(rgbaBase64), (char) => char.charCodeAt(0)), width, height), 0, 0);
  return canvas.toDataURL("image/png");
}

function ImageFields({ detector, onChange, ...access }: FieldsOf<ImageDetector>) {
  const { store } = useApp();
  const { reference, scope } = detector;
  const picture = useMemo(() => pictureUrl(reference), [reference]);
  const [area, setArea] = useState<VisualRect>({ ...("rect" in scope ? scope.rect : FIRST_AREA), width: reference.width, height: reference.height });
  const [error, setError] = useState("");
  const keep = (rect: VisualRect, next: VisualReference) =>
    onChange({ ...detector, reference: next, scope: scope.kind === "location" ? { kind: "location", rect } : scope }, `picture:${rect.x}:${rect.y}`);
  async function take(rect: VisualRect) {
    setError("");
    try { keep(rect, await store.whileUsingScreen(() => captureReference(rect, access))); } catch (reason) { setError(reason instanceof Error ? reason.message : String(reason)); }
  }
  return <>
    <img className="kept" src={picture} alt="The picture to look for" />
    <p className="mut">It must appear at the same size.</p>
    <PickButton {...access} mode="picture" label="Take the picture again" onPick={(selection) => { if (selection.kind === "picture") keep(selection.rect, selection.reference); }} />
    {access.target.platform === "macos" && <><AreaFields {...access} rect={area} onChange={setArea} /><button type="button" className="b" onClick={() => void take(area)}>Take the picture again</button></>}
    {error && <p role="alert" className="wrong">{error}</p>}
    <NumberField label="How alike, in %" min={1} max={100} value={detector.thresholdPercent} onChange={(thresholdPercent) => onChange({ ...detector, thresholdPercent }, "alike")} />
    <ScopeFields {...access} scope={scope} kinds={["location", "region", "window", "screen"]} spot={reference} onChange={(next) => onChange({ ...detector, scope: next }, "scope")} />
  </>;
}

function PixelFields({ detector, onChange, ...access }: FieldsOf<PixelDetector>) {
  const { scope } = detector;
  return <>
    <ColorFields {...access} label="The color" value={detector.color} onChange={(color) => onChange({ ...detector, color }, "color")}
      onPick={(color, x, y) => onChange({ ...detector, color, scope: scope.kind === "location" ? { kind: "location", rect: { x, y, width: 1, height: 1 } } : scope }, "color")} />
    <ToleranceField value={detector.tolerance} onChange={(tolerance) => onChange({ ...detector, tolerance }, "tolerance")} />
    <ScopeFields {...access} scope={scope} kinds={["location", "region", "window", "screen"]} spot={{ width: 1, height: 1 }} onChange={(next) => onChange({ ...detector, scope: next }, "scope")} />
  </>;
}

function BarFields({ detector, onChange, ...access }: FieldsOf<BarDetector>) {
  const { emptyColor, ...withoutEmptyColor } = detector;
  return <>
    <ColorFields {...access} label="Color of the full part" value={detector.color} onChange={(color) => onChange({ ...detector, color }, "color")} />
    <ToleranceField value={detector.tolerance} onChange={(tolerance) => onChange({ ...detector, tolerance }, "tolerance")} />
    <Chips label="It should be" value={detector.comparison} choices={[{ value: "atLeast", label: "At least" }, { value: "atMost", label: "At most" }]} onChange={(comparison) => onChange({ ...detector, comparison }, "comparison")} />
    <NumberField label="% full" min={0} max={100} value={detector.percent} onChange={(percent) => onChange({ ...detector, percent }, "percent")} />
    <Chips label="It fills" value={detector.direction} choices={[{ value: "right", label: "To the right" }, { value: "left", label: "To the left" }, { value: "up", label: "Up" }, { value: "down", label: "Down" }]} onChange={(direction) => onChange({ ...detector, direction }, "direction")} />
    <AreaFields {...access} label="Pick the bar on the screen" rect={detector.scope.rect} onChange={(rect) => onChange({ ...detector, scope: { kind: "region", rect } }, "scope")} />
    <p className="mut">Cover only the inside of the bar, from its empty end to its full end.</p>
    <Toggle label="Check the empty part too" on={emptyColor !== undefined} help="Without it, the macro stops when the bar is empty, and anything that covers the bar counts as empty."
      onChange={(on) => onChange(on ? { ...detector, emptyColor: detector.color === "#808080" ? "#404040" : "#808080" } : withoutEmptyColor, "empty")} />
    {emptyColor !== undefined && <ColorFields {...access} label="Color of the empty part" value={emptyColor} onChange={(color) => { if (color !== detector.color) onChange({ ...detector, emptyColor: color }, "emptyColor"); }} />}
  </>;
}

function NumberFields({ detector, onChange, ...access }: FieldsOf<NumberDetector>) {
  const { position, ...onlyNumber } = detector;
  return <>
    <Chips label="It should be" value={detector.comparison} choices={Object.entries(numberComparisons).map(([value, label]) => ({ value: value as NumberComparison, label }))} onChange={(comparison) => onChange({ ...detector, comparison }, "comparison")} />
    <CheckedField label="Number" inputMode="text" value={String(detector.value)} read={(text) => numberProblem(text) || null} onChange={(text) => onChange({ ...detector, value: Number(text) }, "value")} />
    <AreaFields {...access} rect={detector.scope.rect} onChange={(rect) => onChange({ ...detector, scope: { kind: "region", rect } }, "scope")} />
    <p className="mut">Cover only the number. Very small digits can be misread, so check it with the numbers you expect.</p>
    <Chips label="Which number" value={position === undefined} choices={[{ value: true, label: "The only one there" }, { value: false, label: "One of several" }]} onChange={(only) => onChange(only ? onlyNumber : { ...detector, position: 1 }, "position")} />
    {position !== undefined && <NumberField label="Counted from the top left" min={1} max={maxNumberPosition} value={position} onChange={(next) => onChange({ ...detector, position: next }, "position")} />}
    <Chips label="Written as" value={detector.decimalMark} choices={[{ value: "point", label: "1,234.5" }, { value: "comma", label: "1.234,5" }]} onChange={(decimalMark) => onChange({ ...detector, decimalMark }, "mark")} />
  </>;
}

function VariableFields({ detector, names, onChange }: { detector: VariableDetector; names: readonly string[]; onChange: (detector: Detector, field: string) => void }) {
  return <>
    <CheckedField label="Which value" value={detector.name} suggestions={names} read={variableNameProblem} onChange={(name) => onChange({ ...detector, name }, "name")}
      help={names.length ? `Remembered in this macro: ${names.join(", ")}.` : "No step remembers a value yet. Add “Remember a value” first."} />
    <Chips label="It should be" value={detector.comparison} choices={comparisonsFor(detector.value).map((value) => ({ value, label: variableComparisons[value].replace(/^is /, "").replace(/^./, (letter) => letter.toUpperCase()) }))} onChange={(comparison) => onChange({ ...detector, comparison }, "comparison")} />
    <RememberedValue value={detector.value} onChange={(value) => onChange({ ...detector, value, comparison: comparisonsFor(value).includes(detector.comparison) ? detector.comparison : "equal" }, "value")} />
  </>;
}
