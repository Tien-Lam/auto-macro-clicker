import { useEffect, useMemo, useState } from "react";
import type { ReactNode } from "react";
import type { MacroProfile } from "../types";
import { useApp } from "./app-context";
import { clickerSettings } from "./clicker-view";
import { groupRecordedSteps } from "./flow-model";
import { Icon, type IconName } from "./ui";
import { passWords } from "./walk";
import { carryOnWords, checkTitle, keyNames, plural, quoted, targetWords } from "./words";
import type { LastRun } from "./workspace";

/** The time in which a click that was meant for something else could land on a new button. */
const GUARD_MS = 450;

interface Button { label: string; note?: string; name?: string; disabled?: boolean; run: () => void }
interface StripProps { kind?: "held" | "recg" | "fin" | "fail"; icon: IconName; title: string; children: ReactNode; keys?: boolean; guarded?: boolean; first?: Button; main: Button }

/** What runs or records now, on every screen, with its buttons always in the same place. */
export function RunStrip() {
  const { state } = useApp();
  if (state.playback.state !== "idle") return <Running key="run" />;
  if (state.recording) return <Recording key="record" />;
  return state.lastRun ? <Ended key={`ended-${state.lastRun.progress.runId}`} last={state.lastRun} /> : null;
}

function Strip({ kind, icon, title, children, keys = false, guarded = false, first, main }: StripProps) {
  const { state, mac } = useApp();
  const [ready, setReady] = useState(!guarded);
  useEffect(() => {
    const timer = window.setTimeout(() => setReady(true), GUARD_MS);
    return () => window.clearTimeout(timer);
  }, []);
  const button = ({ label, note, name, disabled, run }: Button, className: string) =>
    <button type="button" className={className} disabled={disabled} aria-disabled={!ready || undefined} aria-label={name} onClick={() => { if (ready) run(); }}><span>{label}</span>{note && <small>{note}</small>}</button>;
  return <section className={`bar${kind ? ` ${kind}` : ""}`} aria-label="What is happening now">
    <Icon name={icon} />
    <div><b role="status">{title}</b><span className="sub">{children}</span></div>
    {keys && state.emergency.registered && <span className="keys">or press <b>{keyNames("Ctrl+Alt+Esc", mac ? "macos" : "windows")}</b></span>}
    <div className="bt">{first && button(first, "alt")}{button(main, "halt")}</div>
  </section>;
}

const nameOf = (state: ReturnType<typeof useApp>["state"], id: string | null) => [...state.macros, ...state.inactive].find((macro) => macro.id === id)?.name ?? "A macro";

function Running() {
  const { state, store } = useApp();
  const { playback, progress } = state;
  if (playback.state === "idle") return null;
  const macro = store.macro(playback.macroId);
  const name = nameOf(state, playback.macroId);
  const event = progress?.events[progress.events.length - 1];
  const startsIn = progress?.startsInMs ?? null;
  const counting = playback.state === "running" && startsIn !== null && startsIn > 0;
  const stopping = playback.state === "stopping";
  const stuck = stopping && state.capabilities.inputCleanup.state !== "verified";
  const held = playback.state === "paused" || playback.state === "waiting";
  const title = counting ? `${name} starts in ${Math.ceil(startsIn / 1_000)}` : `${name} is ${playback.state}`;
  const clicker = macro && clickerSettings(macro, state.plans.get(macro.id));
  const place = clicker ? plural(progress?.completedRuns ?? 0, "click") : event && macro ? [
    `Step ${macro.steps.findIndex(({ id }) => id === event.stepId) + 1} of ${macro.steps.length.toLocaleString("en-US")}`,
    event.passes.length > 0 && `repeat ${passWords(event.passes)}`, event.run > 1 && `time ${event.run}`,
  ].filter(Boolean).join(", ") : "Starting";
  return <Strip kind={stuck ? "fail" : held ? "held" : undefined} icon={stuck ? "bad" : playback.state === "paused" ? "pause" : playback.state === "waiting" || counting ? "held" : stopping ? "stop" : "play"} title={title} keys={!stopping}
    first={{ label: playback.state === "paused" || store.canCarryOn ? "Carry on" : "Pause", disabled: stopping || counting, run: () => void store.pause() }}
    main={stuck ? { label: "Check again", disabled: state.checkingNative, run: () => void store.checkNative() } : { label: stopping ? "Stopping" : "Stop", note: name, name: `${stopping ? "Stopping" : "Stop"} ${name}`, disabled: stopping, run: () => void store.stop() }}>
    {stuck ? "A key or button may still be held down. Press it once, then check again." : stopping ? "Letting go of all keys and buttons." : counting ? (macro?.target.kind === "window" ? `It opens ${targetWords(macro.target)}.` : "Bring the right window to the front.")
      : macro ? `${place}. ${playback.state === "waiting" ? `It carries on when you ${carryOnWords(macro)}.` : inWords(macro, clicker !== null)}`
        : playback.state === "waiting" ? "It carries on when you go back to its window." : ""}
  </Strip>;
}
function inWords({ target, playback }: MacroProfile, clicker: boolean): string {
  if (target.kind === "window") return `In ${targetWords(target)}.`;
  return clicker && playback.useCurrentPosition ? "Under your pointer, in any window." : "In whichever window is in front.";
}

function Recording() {
  const { state, store } = useApp();
  const { steps, interrupted, isNew, macroId, pending, sessionId } = state.recording!;
  const moves = useMemo(() => steps.length - groupRecordedSteps(steps).reduce((extra, { start, end }) => extra + end - start, 0), [steps]);
  const into = isNew ? "" : `, for ${quoted(nameOf(state, macroId))}`;
  return <Strip key={interrupted ? "stopped" : "on"} kind="recg" icon="record" guarded title={interrupted ? "The recording was stopped" : pending && !sessionId ? "Starting to record" : "Recording"} keys={!interrupted}
    first={{ label: "Throw away", name: "Throw away the recording", disabled: pending, run: () => void store.throwAwayRecording() }}
    main={{ label: "Finish", note: "and keep it", name: "Finish the recording and keep it", disabled: pending, run: () => void store.finishRecording() }}>
    {interrupted ? `${interrupted.replace(/[.\s]*$/, "")}. What you did until then is still here: ${plural(moves, "move")}${into}.`
      : `${moves ? `${plural(moves, "move")} so far` : "Do it once, the way you want it played back"}${into}.`}
  </Strip>;
}

function Ended({ last }: { last: LastRun }) {
  const { state, store } = useApp();
  const { outcome, error, inputsReleased, progress, name } = last;
  const macro = store.macro(progress.macroId);
  const event = progress.events[progress.events.length - 1];
  const clicker = macro ? clickerSettings(macro, state.plans.get(macro.id)) !== null : false;
  const number = (macro?.steps.findIndex(({ id }) => id === event?.stepId) ?? -1) + 1;
  const began = progress.events.length > 0 || progress.completedRuns > 0;
  const rule = event?.kind === "check" ? state.plans.get(macro?.id ?? "")?.rules.find(({ beforeStepId }) => beforeStepId === event.stepId) : undefined;
  const bad = outcome === "failed" || outcome === "stoppedByCheck";
  const title = outcome === "finished" ? `${name} finished` : outcome === "failed" && !began ? `${name} could not start` : !began ? `${name} was stopped before it began` : `${name} stopped${clicker || !number ? "" : ` at step ${number}`}`;
  const clicks = plural(progress.completedRuns, "click");
  return <Strip kind={bad ? "fail" : "fin"} icon={outcome === "finished" ? "good" : bad ? "bad" : "stop"} guarded title={title}
    first={macro ? { label: bad && event ? "Show the step" : "Show it", run: () => store.openMacro(macro.id, event && !clicker ? { stepId: event.stepId, part: event.kind } : null) } : undefined}
    main={{ label: "OK", name: "OK, close this message", run: () => store.closeLastRun() }}>
    {error && `${error.replace(/[.\s]*$/, "").replace(/^./, (letter) => letter.toUpperCase())}. `}
    {outcome === "stoppedByCheck" && !error && `${rule ? `${checkTitle(rule)}: the answer was to stop.` : "A check stopped it."} `}
    {outcome === "stopped" && began && `You stopped it${clicker ? ` after ${clicks}` : ""}. `}
    {outcome === "finished" && clicker && `${clicks}. `}
    {!inputsReleased ? "A key or button may still be held down. Press it once to let it go." : began ? "All keys and buttons were let go." : "Nothing was clicked."}
    {outcome === "stopped" && state.schedule?.paused && state.macros.some(({ trigger }) => trigger.kind === "schedule") && " Schedules are paused too."}
  </Strip>;
}
