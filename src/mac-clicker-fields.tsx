import { useEffect, useRef, useState } from "react";
import { Chips, MAX_TIME_MS, NumberField, SecondsField } from "./app/ui";
import { macClickerSentence } from "./app/words";
import { finalCandidateMacosPointerPosition } from "./ipc";
import type { MacClicker } from "./mac-clicker";
import { MIN_CLICK_INTERVAL_MS } from "./simple-clicker";

const PLACE_COUNTDOWN_S = 5;
const MAX_CLICKS = 1_000_000_000;

/** The settings of a clicker on a Mac, in place of its steps. */
export function MacClickerFields({ clicker, disabled, resetToken, onChange, onError, onShowSteps }: {
  clicker: MacClicker; disabled: boolean;
  /** A new value ends a countdown, such as after the stop keys. */
  resetToken: number;
  onChange: (change: Partial<MacClicker>) => void; onError: (error: unknown) => void; onShowSteps: () => void;
}) {
  const [left, setLeft] = useState<number | null>(null);
  const latest = useRef({ onChange, onError });
  latest.current = { onChange, onError };
  useEffect(() => setLeft(null), [resetToken, disabled]);
  useEffect(() => {
    if (left === null) return;
    let stopped = false;
    const timer = window.setTimeout(() => {
      if (left > 1) return setLeft(left - 1);
      finalCandidateMacosPointerPosition().then((place) => {
        if (!stopped) latest.current.onChange({ place, atPointer: false });
      }, (error) => { if (!stopped) latest.current.onError(error); }).finally(() => { if (!stopped) setLeft(null); });
    }, 1_000);
    return () => { stopped = true; window.clearTimeout(timer); };
  }, [left]);

  const { intervalMs, clicks, durationMs, atPointer, place } = clicker;
  const choosing = left !== null;
  return <div className="mac-clicker">
    <p className="say">{macClickerSentence(clicker)}</p>
    <Chips label="Click or double-click" value={clicker.doubleClick} disabled={disabled} choices={[{ value: false, label: "Click" }, { value: true, label: "Double-click" }]} onChange={(doubleClick) => onChange({ doubleClick })} />
    <Chips label="Mouse button" value={clicker.button} disabled={disabled} choices={[{ value: "left", label: "Left" }, { value: "right", label: "Right" }, { value: "middle", label: "Middle" }]} onChange={(button) => onChange({ button })} />
    {clicker.button === "right" && <p className="mut">If a right-click opens a menu, the run ends, because the menu covers the window.</p>}
    <Chips label="How often" value={intervalMs} disabled={disabled} choices={[{ value: 100, label: "10 times a second" }, { value: 1_000, label: "Once a second" }, { value: 5_000, label: "Every 5 seconds" }, { value: 60_000, label: "Every minute" }]} onChange={(next) => onChange({ intervalMs: next })} />
    <SecondsField label="Or every … seconds" min={MIN_CLICK_INTERVAL_MS} value={intervalMs} disabled={disabled} onChange={(next) => onChange({ intervalMs: next })} help="Each click is checked first, so it can’t go much faster than about 15 times a second." />
    <Chips label="Where" value={choosing ? false : atPointer} disabled={disabled} choices={[{ value: true, label: "Where my pointer is" }, { value: false, label: "Always the same spot" }]}
      onChange={(pointer) => { if (pointer) { setLeft(null); onChange({ atPointer: true }); } else setLeft(PLACE_COUNTDOWN_S); }} />
    {choosing ? <div className="button-row">
      <p role="status">Point at the spot and keep the mouse there. It is taken in {left} {left === 1 ? "second" : "seconds"}.</p>
      <button type="button" className="secondary-button" onClick={() => setLeft(null)}>Cancel</button>
    </div> : atPointer
      ? <p className="mut">After you press Run, move the pointer onto the window you chose. The clicks start once it is there, go where the pointer goes, and end when it leaves the window. They can skip a moment while the mouse moves quickly.</p>
      : <>
        <div className="button-row">
          <p>The spot is {Math.round(place.x)} across and {Math.round(place.y)} down.</p>
          <button type="button" className="secondary-button" disabled={disabled} onClick={() => setLeft(PLACE_COUNTDOWN_S)}>Choose another spot</button>
        </div>
        <p className="mut">Keep the mouse still while it clicks, because moving it ends the run. To stop it, press Control+Option+Escape. Choose the spot again if you connect a screen or change how your screens are arranged.</p>
      </>}
    <Chips label="Until" value={clicks !== null ? "count" : durationMs ? "time" : "me"} disabled={disabled} choices={[{ value: "me", label: "I stop it" }, { value: "count", label: "A number of clicks" }, { value: "time", label: "Some time has passed" }]}
      onChange={(end) => onChange({ clicks: end === "count" ? 100 : null, durationMs: end === "time" ? 300_000 : null })} />
    {clicks !== null && <NumberField label={clicker.doubleClick ? "Double-clicks" : "Clicks"} min={1} max={Math.max(MAX_CLICKS, clicks)} value={clicks} disabled={disabled} onChange={(next) => onChange({ clicks: next })} />}
    {durationMs !== null && <NumberField label="Minutes" unit={60_000} min={1_000} max={Math.max(MAX_TIME_MS, durationMs)} value={durationMs} disabled={disabled} onChange={(next) => onChange({ durationMs: next })} />}
    <div className="button-row"><button type="button" className="secondary-button" onClick={onShowSteps}>Show as steps</button></div>
  </div>;
}
