import { MAX_RANDOM_RADIUS_PX, MIN_UNTIL_STOPPED_DELAY_MS, withPlayback } from "../run-settings";
import type { MouseButton, PlaybackConfig } from "../types";
import { MIN_CLICK_INTERVAL_MS, type SimpleClicker } from "../simple-clicker";
import { useApp } from "./app-context";
import { changeClicker } from "./clicker-view";
import { usePage } from "./page-context";
import { PlaceFields } from "./pick-place";
import { TargetFields } from "./target-fields";
import { TriggerFields } from "./trigger-fields";
import { Chips, MAX_TIME_MS, NumberField, SecondsField } from "./ui";
import type { WordId } from "./words";

/** The questions behind the marked words of the sentence. */

export const WORD_QUESTIONS: Record<WordId, string> = {
  kind: "Single or double?", button: "Which mouse button?", every: "How often?", where: "Where should it click?", until: "When should it stop?",
  runs: "How many times?", window: "Which window should get the clicks and keys?", trigger: "What starts it?",
  countdown: "How long before it starts?", unevenTime: "How uneven should the timing be?", unevenPlace: "How far may it miss?",
  stopAfter: "Stop after how long?", between: "How long between repeats?", sameWait: "How long before each step?", pointer: "Ignore the recorded places?",
};
export const BUTTON_CHOICES: { value: MouseButton; label: string }[] = [
  { value: "left", label: "Left" }, { value: "right", label: "Right" }, { value: "middle", label: "Middle" }, { value: "x1", label: "X1" }, { value: "x2", label: "X2" },
];
const MAX_COUNT = 1_000_000_000;
const DEFAULT_LIMIT_MS = 300_000;

export function WordFields({ id }: { id: WordId }) {
  const { state } = useApp();
  const { macro, clicker, edit } = usePage();
  const { playback } = macro;
  const play = (change: Partial<PlaybackConfig>) => {
    // A run without an end needs a short pause, or stopping it could take long.
    const repeatDelayMs = change.runUntilStopped ? Math.max(playback.repeatDelayMs, MIN_UNTIL_STOPPED_DELAY_MS) : playback.repeatDelayMs;
    edit({ playback: withPlayback(playback, { repeatDelayMs, ...change }) }, null, `play:${Object.keys(change).join()}`);
  };
  const click = (change: Partial<SimpleClicker>, more?: Partial<PlaybackConfig>) => {
    const next = changeClicker(macro, change);
    edit({ ...next, playback: withPlayback(next.playback, more ?? {}) }, null, `click:${Object.keys(change).join()}`);
  };
  const limit = <NumberField label="Minutes" unit={60_000} min={1_000} max={Math.max(MAX_TIME_MS, playback.durationMs ?? 0)} value={playback.durationMs ?? 0} onChange={(durationMs) => play({ durationMs })}
    help={clicker ? undefined : "Time spent paused or waiting does not count."} />;

  if (clicker) switch (id) {
    case "kind": return <Chips label="Click" hideLabel value={clicker.doubleClick} choices={[{ value: false, label: "Click" }, { value: true, label: "Double-click" }]} onChange={(doubleClick) => click({ doubleClick })} />;
    case "button": return <Chips label="Button" hideLabel value={clicker.button} choices={BUTTON_CHOICES} onChange={(button) => click({ button })} />;
    case "every": return <>
      <Chips label="Speed" value={clicker.intervalMs} choices={[{ value: 100, label: "10 times a second" }, { value: 1_000, label: "Once a second" }, { value: 5_000, label: "Every 5 seconds" }, { value: 60_000, label: "Every minute" }]} onChange={(intervalMs) => click({ intervalMs })} />
      <SecondsField label="Or every … seconds" min={MIN_CLICK_INTERVAL_MS} value={clicker.intervalMs} onChange={(intervalMs) => click({ intervalMs })} help="Each click is checked first, so very short times run a little slower." />
    </>;
    case "where": return <>
      <Chips label="Place" hideLabel value={clicker.point === null} choices={[{ value: true, label: "Where my pointer is" }, { value: false, label: "Always the same spot" }]} onChange={(pointer) => click({ point: pointer ? null : { x: 0, y: 0 } })} />
      {clicker.point && <PlaceFields {...clicker.point} onChange={(place) => click({ point: { ...clicker.point!, ...place } })} />}
      {clicker.point && <p className="mut">Keep the mouse still while it clicks. Moving it can stop the run.</p>}
    </>;
    case "until": return <>
      <Chips label="Stop" hideLabel value={playback.durationMs ? "time" : clicker.clicks === null ? "me" : "count"} onChange={(end) =>
        click({ clicks: end === "count" ? 100 : null }, { durationMs: end === "time" ? DEFAULT_LIMIT_MS : null })}
        choices={[{ value: "me", label: "When I stop it" }, { value: "count", label: "After a number of clicks" }, { value: "time", label: "After some time" }]} />
      {playback.durationMs ? limit : clicker.clicks !== null && <NumberField label="Clicks" min={1} max={MAX_COUNT} value={clicker.clicks} onChange={(clicks) => click({ clicks })} />}
      <p className="mut">The stop keys always work, whatever you choose.</p>
    </>;
  }
  switch (id) {
    case "runs": {
      const count = playback.repeatCount ?? 1;
      return <>
        <Chips label="Play the steps" hideLabel value={playback.runUntilStopped ? "stop" : count > 1 ? "count" : "once"} onChange={(runs) => play({ runUntilStopped: runs === "stop", ...(runs === "stop" ? {} : { repeatCount: runs === "once" ? 1 : Math.max(2, count) }) })}
          choices={[{ value: "once", label: "Once" }, { value: "count", label: "A number of times" }, { value: "stop", label: "Until I stop it" }]} />
        {!playback.runUntilStopped && count > 1 && <NumberField label="Times" min={1} max={MAX_COUNT} value={count} onChange={(repeatCount) => play({ repeatCount })} />}
      </>;
    }
    case "window": return <TargetFields target={macro.target} unconfirmed={state.targetRequired.has(macro.id)} needsWindow={macro.trigger.kind === "schedule"} onChange={(target) => edit({ target }, null, "target")} />;
    case "trigger": return <TriggerFields key={JSON.stringify(macro.trigger)} />;
    case "countdown": return <SecondsField label="Seconds" value={playback.initialDelayMs} onChange={(initialDelayMs) => play({ initialDelayMs })} help="Gives you time to get the right window ready." />;
    case "unevenTime": return <SecondsField label="Up to … seconds" value={playback.randomDelayMs ?? 0} onChange={(randomDelayMs) => play({ randomDelayMs })} />;
    case "unevenPlace": return <NumberField label="Pixels" min={0} max={MAX_RANDOM_RADIUS_PX} value={playback.randomRadiusPx ?? 0} onChange={(randomRadiusPx) => play({ randomRadiusPx })} help="Keep the whole distance inside the window, or the macro can stop." />;
    case "stopAfter": return limit;
    case "between": return <SecondsField label="Seconds" min={playback.runUntilStopped ? MIN_UNTIL_STOPPED_DELAY_MS : 0} value={playback.repeatDelayMs} onChange={(repeatDelayMs) => play({ repeatDelayMs })} />;
    case "sameWait": return <SecondsField label="Seconds" value={playback.fixedStepDelayMs} onChange={(fixedStepDelayMs) => play({ fixedStepDelayMs })} />;
    case "pointer": return <p className="mut">Take this out to go back to the recorded places.</p>;
    default: return null;
  }
}
