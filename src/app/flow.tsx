import { memo } from "react";
import type { DragEvent, KeyboardEvent, MouseEvent } from "react";
import type { InputStep, PlaybackConfig } from "../types";
import type { VisualRule } from "../visual-conditions";
import type { FlowRow, StepGroup } from "./flow-model";
import { Icon, type IconName } from "./ui";
import { checkExits, checkTitle, outcomeWords, plural, shortTime, stepName, stepPlace } from "./words";

/** The steps of a macro as a list from top to bottom, with brackets around repeats and tracks for the ways out of checks. */

export const STEP_ICONS: Record<InputStep["type"], IconName> = {
  click: "click", keyPress: "key", typeText: "text", wait: "wait", loopStart: "repeat", loopEnd: "repeat", setVariable: "value",
  mouseMove: "move", mouseDown: "click", mouseUp: "click", wheel: "wheel", keyDown: "key", keyUp: "key",
};
const NODE_KINDS: Partial<Record<InputStep["type"], string>> = { loopStart: "k-loop", loopEnd: "k-loop", setVariable: "k-var", wait: "k-wait" };
export const rowId = (kind: "step" | "check", id: string) => `${kind}-${id}`;

export interface RowMark {
  /** The run or the walk is here. */
  live?: boolean;
  /** The last run ended here with a problem. */
  failed?: boolean;
  visited?: boolean;
  count?: number;
  selected?: boolean;
  chosen?: boolean;
  dimmed?: boolean;
  moving?: boolean;
}

export interface FlowActions {
  pick: (kind: "step" | "check", id: string, how: { keyboard: boolean; range: boolean }) => void;
  add: (at: number) => void;
  drop: (at: number) => void;
  lift: (id: string | null) => void;
}

const railClass = { "": "rail", top: "rail cap", bottom: "rail bot", both: "rail cap bot" } as const;
const laneClass = { "": "lane", start: "lane s", middle: "lane m", end: "lane e" } as const;

/** A screen in small, with the place of a click. It is drawn for the main screen. */
function Place({ x, y }: { x: number; y: number }) {
  const { width, height } = window.screen;
  const ratio = window.devicePixelRatio || 1;
  const percent = (value: number, size: number) => `${Math.min(95, Math.max(5, (value / (size * ratio)) * 100))}%`;
  return <span className="thumb" aria-hidden="true"><i style={{ left: percent(x, width), top: percent(y, height) }} /></span>;
}

export const Row = memo(function Row({ row, step, steps, group, rule, playback, mark, editable, canMoveHere, choosing, actions }: {
  row: FlowRow; step: InputStep | null; steps: readonly InputStep[]; group: StepGroup | null; rule: VisualRule | null; playback: PlaybackConfig;
  mark: RowMark; editable: boolean; canMoveHere: boolean; choosing: boolean; actions: FlowActions;
}) {
  const className = ["row", mark.dimmed && "dim", mark.failed && "err", mark.live && "live", mark.visited && "vis", row.at === 0 && row.kind !== "gap" && "first",
    step && !(row.kind === "check" ? step.enabled && rule?.enabled : step.enabled) && row.kind !== "gap" && "off"].filter(Boolean).join(" ");
  const pick = (kind: "step" | "check") => (event: MouseEvent) => actions.pick(kind, row.stepId!, { keyboard: event.detail === 0, range: event.shiftKey });
  let content;
  if (row.kind === "gap") {
    const drop = (event: DragEvent) => { event.preventDefault(); actions.drop(row.at); };
    content = <>
      <div className="trk gt" style={{ minHeight: row.height }} />
      <div className="gap" onDragOver={canMoveHere ? (event) => event.preventDefault() : undefined} onDrop={canMoveHere ? drop : undefined}>
        {canMoveHere ? <button type="button" className="mv" aria-label={row.stepId ? `Move here, before step ${row.at + 1}` : "Move here, to the end"} onClick={() => actions.drop(row.at)}>Move here</button>
          : editable && <button type="button" className="pl" aria-label={row.stepId ? `Add a step before step ${row.at + 1}` : "Add a step at the end"} title={row.stepId ? `Add a step before step ${row.at + 1}` : "Add a step at the end"} onClick={() => actions.add(row.at)}><Icon name="plus" /></button>}
        {row.delayMs > 0 && <button type="button" className="dl" aria-label={`Waits ${shortTime(row.delayMs)} before step ${row.at + 1}`} disabled={!editable} onClick={pick("step")}>{shortTime(row.delayMs)}</button>}
      </div>
    </>;
  } else if (row.kind === "check") {
    content = <>
      <div className="trk"><div className="nd k-gate" aria-hidden="true"><span>?</span></div></div>
      <button type="button" className={`card g${mark.selected ? " sel" : ""}`} aria-pressed={choosing ? undefined : Boolean(mark.selected)} aria-current={mark.live ? "step" : undefined} disabled={choosing} onClick={pick("check")}>
        <span className="tx"><b>{checkTitle(row.rule)}</b><span className="exits">
          {checkExits(row.rule).map(({ field, label, outcome }) => <span key={field}><i className={outcome.kind === "stop" ? "st" : ""}>{label}:</i> {field === "onMatch" && row.rule.matchPosition ? "click right there" : outcomeWords(row.rule, outcome, steps)}</span>)}
        </span></span>
        {!row.rule.enabled && <span className="tag">Off</span>}
      </button>
    </>;
  } else {
    const last = row.end > row.at && row.foldedSteps === null ? `–${row.end + 1}` : "";
    const atFound = Boolean(rule?.matchPosition);
    const detail = row.foldedSteps !== null ? `${plural(row.foldedSteps, "step")} inside, folded` : group?.detail ?? stepPlace(step!, playback, atFound);
    const showsPlace = step && "x" in step && step.type !== "mouseMove" && !atFound && !playback.useCurrentPosition;
    const badge = choosing ? (mark.chosen ? "Selected" : null) : mark.moving ? "Moving" : (mark.count ?? 0) > 1 ? `×${mark.count!.toLocaleString("en-US")}` : step!.enabled ? null : "Off";
    content = <>
      <div className="trk"><div className={`nd ${NODE_KINDS[step!.type] ?? ""}`}><Icon name={STEP_ICONS[step!.type]} /></div></div>
      <button type="button" className={`card${mark.selected || mark.chosen ? " sel" : ""}`} aria-pressed={Boolean(choosing ? mark.chosen : mark.selected)} aria-current={mark.live ? "step" : undefined}
        draggable={editable && !choosing} onDragStart={(event) => { event.dataTransfer.setData("text/plain", row.stepId!); window.setTimeout(() => actions.lift(row.stepId), 0); }} onDragEnd={() => actions.lift(null)}
        onClick={pick("step")}>
        <span className="num">{row.at + 1}{last}</span>
        <span className="tx"><b>{group?.title ?? stepName(step!, atFound)}</b>{detail && <small>{detail}</small>}</span>
        {step!.delayMs > 0 && step!.type !== "wait" && playback.timingMode !== "fixed" && <span className="aft">after {shortTime(step!.delayMs)}</span>}
        {showsPlace && <Place x={step.x} y={step.y} />}
        {badge && <span className={`tag${mark.chosen || (mark.count ?? 0) > 1 ? " y" : ""}`}>{badge}</span>}
      </button>
    </>;
  }
  return <div className={className} id={row.kind === "gap" ? undefined : rowId(row.kind, row.stepId)}>
    {row.rails.map((rail, at) => <div key={at} className={railClass[rail]} />)}
    <div className={row.rails.length ? "inn d" : "inn"}>{content}</div>
    {row.lanes.map((lane, at) => <div key={at} className={laneClass[lane]} />)}
  </div>;
});

/** Up and Down go from card to card. */
export function moveFocusInFlow(event: KeyboardEvent<HTMLElement>): void {
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
  const cards = [...event.currentTarget.querySelectorAll<HTMLElement>(".card")];
  const at = cards.indexOf(document.activeElement as HTMLElement);
  if (at < 0) return;
  event.preventDefault();
  cards[at + (event.key === "ArrowDown" ? 1 : -1)]?.focus();
}
