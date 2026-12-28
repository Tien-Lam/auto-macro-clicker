import { useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { listMacroVersions } from "../ipc";
import { libraryEntryKey, MAX_LIBRARY_TAGS, MAX_LIBRARY_TAG_LENGTH } from "../library-organization";
import { analyzeMacroDiagnostics } from "../macro-diagnostics";
import { hypotheticalOutcomes } from "../macro-preview";
import { describeValue, loopPlaces, variableNames, wrapInLoop } from "../flow-steps";
import { createInputStep } from "../macro-utils";
import { withPlayback } from "../run-settings";
import { readSimpleClicker } from "../simple-clicker";
import type { InputStep, MacroVersion, RunEvent, RunProgress } from "../types";
import { useApp } from "./app-context";
import { CheckFields } from "./check-fields";
import { copySteps, groupedIds, isWholeRange, withoutRule } from "./flow-model";
import { usePage } from "./page-context";
import { StepFields } from "./step-fields";
import { CheckedField, Chips, TextArea, Toggle } from "./ui";
import { passWords, WALK_END } from "./walk";
import { WORD_QUESTIONS, WordFields } from "./word-fields";
import { checkExits, checkTitle, extraSettings, outcomeWords, plural, quoted, settingSentence, shortTime, stepName, stepPlace } from "./words";

const LOG_LENGTH = 40;
const WALK_LOG_LENGTH = 9;

function Panel({ title, sub, onClose, actions, children }: { title: string; sub?: ReactNode; onClose?: () => void; actions?: ReactNode; children?: ReactNode }) {
  return <>
    <div className="sh"><div className="grow"><h2 id="side-title" tabIndex={-1}>{title}</h2>{sub && <p className="mut">{sub}</p>}</div>
      {onClose && <button type="button" className="b" onClick={onClose}>Done</button>}</div>
    {actions && <div className="chips">{actions}</div>}
    {children}
  </>;
}

/** The panel beside the steps. It shows one thing at a time: the last thing that was chosen, or the macro itself. */
export function SidePanel() {
  const { state } = useApp();
  const page = usePage();
  const { macro, rules, groups, selection, chosen, walk, locked, select } = page;
  const close = () => select(null);
  if (walk) return <WalkPanel />;
  if (chosen) return <ChosenPanel chosen={chosen} />;
  if (selection?.kind === "word") {
    if (!locked) return <WordPanel key={selection.id} id={selection.id} />;
  } else if (selection) {
    const index = macro.steps.findIndex(({ id }) => id === selection.id);
    const step = macro.steps[index];
    const rule = rules.get(selection.id);
    if (step && rule && selection.kind === "check") return <CheckPanel key={rule.id} step={step} index={index} />;
    const group = groups.find(({ start }) => start === index);
    if (step && group) return <Panel title={group.title} sub={`Steps ${group.start + 1} to ${group.end + 1}, ${group.detail}. Shown as one so the list stays short.`} onClose={close} actions={<>
      <button type="button" onClick={() => page.openGroup(step.id)}>Show each part</button>
      {!locked && <button type="button" onClick={() => page.setMoving(step.id)}>Move</button>}
      {!locked && <button type="button" onClick={() => page.remove(new Set(groupedIds(macro.steps, groups, step.id)))}>Delete</button>}
    </>} />;
    if (step) return <StepPanel key={step.id} step={step} index={index} />;
  }
  if (state.playback.macroId === macro.id && state.playback.state !== "idle") return <RunPanel />;
  return <AboutPanel key={macro.id} />;
}

function WordPanel({ id }: { id: keyof typeof WORD_QUESTIONS }) {
  const { macro, clicker, edit, select } = usePage();
  const extra = extraSettings(macro.playback, clicker !== null).find((setting) => setting.id === id);
  return <Panel title={WORD_QUESTIONS[id]} onClose={() => select(null)}>
    <WordFields id={id} />
    {extra && <div className="chips"><button type="button" onClick={() => { edit({ playback: withPlayback(macro.playback, extra.remove) }, `“${extra.offer}” taken out`); select(null); }}>Take this out</button></div>}
  </Panel>;
}

function StepPanel({ step, index }: { step: InputStep; index: number }) {
  const page = usePage();
  const { macro, rules, locked, folded } = page;
  const title = stepName(step, Boolean(rules.get(step.id)?.matchPosition));
  const sub = `Step ${index + 1} of ${macro.steps.length.toLocaleString("en-US")}`;
  const close = () => page.select(null);
  if (locked) return <Panel title={title} sub={[sub, stepPlace(step, macro.playback)].filter(Boolean).join(". ")} onClose={close} />;
  const repeat = step.type === "loopStart" || step.type === "loopEnd";
  return <Panel title={title} sub={sub} onClose={close} actions={<>
    {step.type === "loopStart" && <button type="button" onClick={() => page.toggleFold(step.id)}>{folded.has(step.id) ? "Unfold" : "Fold"}</button>}
    <button type="button" onClick={() => page.setMoving(step.id)}>Move</button>
    {!repeat && <button type="button" onClick={() => page.insert(index + 1, copySteps(macro.steps, new Set([step.id])), rules.has(step.id) ? "Step duplicated, without its check" : "Step duplicated")}>Duplicate</button>}
    <button type="button" onClick={() => page.remove(new Set([step.id]))}>{repeat ? "Remove the repeat, keep its steps" : "Delete"}</button>
  </>}><StepFields step={step} /></Panel>;
}

function CheckPanel({ step, index }: { step: InputStep; index: number }) {
  const { state } = useApp();
  const { macro, plan, rules, locked, select, edit, editRule } = usePage();
  const rule = rules.get(step.id)!;
  const names = [...new Set([...variableNames(macro.steps), ...plan.rules.flatMap(({ storeAs }) => storeAs ?? [])])];
  return <Panel title={checkTitle(rule)} sub={`Before step ${index + 1}, ${stepName(step, Boolean(rule.matchPosition))}.`} onClose={() => select(null)} actions={<>
    {!locked && <button type="button" onClick={() => { edit({ plan: withoutRule(plan, rule.id) }, "Check removed"); select({ kind: "step", id: step.id }, { focus: true }); }}>Remove check</button>}
    <button type="button" onClick={() => select({ kind: "step", id: step.id }, { reveal: true, focus: true })}>Go to the step</button>
  </>}>
    {locked ? checkExits(rule).map(({ field, label, outcome }) => <p key={field} className="mut">{label}: {outcomeWords(rule, outcome, macro.steps)}.</p>)
      : <CheckFields rule={rule} steps={macro.steps} names={names} nameOf={(at) => stepName(macro.steps[at])} target={{ platform: "windows", target: macro.target }} generation={state.emergency.generation} onChange={editRule} />}
  </Panel>;
}

function ChosenPanel({ chosen }: { chosen: ReadonlySet<string> }) {
  const { store } = useApp();
  const { macro, plan, rules, select, setChosen, setDialog, edit, insert, remove } = usePage();
  const { steps } = macro;
  const at = steps.flatMap(({ id }, index) => chosen.has(id) ? [index] : []);
  const count = at.length;
  const whole = isWholeRange(steps, chosen);
  const [first, last] = [at[0], at[count - 1]];
  const withChecks = steps.some(({ id }) => chosen.has(id) && rules.has(id));
  const allOff = at.every((index) => !steps[index].enabled);
  // Both ends of a repeat are on or off together.
  const ends = new Set(loopPlaces(steps).flatMap(({ partner }, index) => partner !== undefined && chosen.has(steps[index].id) ? [steps[index].id, steps[partner].id] : []));
  const isMeant = (id: string) => chosen.has(id) || ends.has(id);
  return <Panel title={count ? `${plural(count, "step")} selected` : "Choose the steps you want"} onClose={() => setChosen(null)}
    sub={!count ? "Hold Shift to take all steps in between." : whole ? "" : "To repeat, copy or record over steps, choose ones that follow each other, with whole repeats."}
    actions={count > 0 && <>
      <button type="button" disabled={!whole} onClick={() => {
        const start = { ...createInputStep("loopStart"), count: 3 } as InputStep;
        if (!edit({ steps: wrapInLoop(steps, at, start) }, "These steps now repeat up to 3 times")) return;
        setChosen(null);
        select({ kind: "step", id: start.id }, { reveal: true, focus: true });
      }}>Repeat these</button>
      <button type="button" disabled={!whole} onClick={() => { setChosen(null); void store.record({ macroId: macro.id, edit: { kind: "replaceRange", start: first, end: last + 1 } }); }}>Record over these</button>
      <button type="button" disabled={!whole} onClick={() => { insert(last + 1, copySteps(steps, chosen), `${plural(count, "step")} duplicated${withChecks ? ", without their checks" : ""}`); setChosen(null); }}>Duplicate</button>
      <button type="button" disabled={!whole} onClick={() => { store.copySteps(copySteps(steps, chosen)); setChosen(null); store.say(`${plural(count, "step")} copied${withChecks ? ", without their checks" : ""}. Paste adds them after the step you select, in any macro.`); }}>Copy</button>
      <button type="button" onClick={() => setDialog({ name: "timing" })}>Change waits</button>
      <button type="button" onClick={() => {
        // A check cannot stay on when its step is off.
        const nextPlan = allOff ? plan : { ...plan, rules: plan.rules.map((rule) => isMeant(rule.beforeStepId) ? { ...rule, enabled: false } : rule) };
        edit({ steps: steps.map((step) => isMeant(step.id) ? { ...step, enabled: allOff } : step), plan: nextPlan }, `${plural(count, "step")} turned ${allOff ? `on${plan.rules.some((rule) => isMeant(rule.beforeStepId) && !rule.enabled) ? ". Their checks are still off" : ""}` : "off"}`);
        setChosen(null);
      }}>{allOff ? "Turn on" : "Turn off"}</button>
      <button type="button" onClick={() => remove(chosen)}>Delete</button>
    </>} />;
}

// ---- while it runs, and after

const RUN_TITLES = {
  running: ["Running now", "The yellow step is the one it is on."], waiting: ["Waiting here", "It has not started the next step. Carrying on continues from the yellow step."],
  paused: ["Paused here", "Carrying on continues from the yellow step."], stopping: ["Stopping", "It lets go of all keys and buttons."],
} as const;

function RunPanel() {
  const { state } = useApp();
  const { clicker } = usePage();
  const { playback, progress } = state;
  if (playback.state === "idle") return null;
  const [title, sub] = RUN_TITLES[playback.state];
  return <Panel title={clicker && playback.state === "running" ? "Clicking now" : title} sub={clicker ? "Changes wait until it stops." : sub}>
    {!clicker && progress && <RunLog progress={progress} />}
  </Panel>;
}

function RunLog({ progress }: { progress: RunProgress }) {
  const { macro, rules } = usePage();
  const words = ({ kind, stepId, passes, run }: RunEvent) => {
    const step = macro.steps.find(({ id }) => id === stepId);
    const rule = rules.get(stepId);
    const what = kind === "check" && rule ? checkTitle(rule) : step ? stepName(step, Boolean(rule?.matchPosition)) : "A step that is gone now";
    const where = [run > 1 && `time ${run}`, passes.length > 0 && `repeat ${passWords(passes)}`].filter(Boolean).join(", ");
    return where ? `${what} (${where})` : what;
  };
  return <ol className="log" aria-label="What happened, the latest first">
    {progress.events.slice(-LOG_LENGTH).reverse().map((event, index) => <li key={`${event.atMs}:${index}`}><time>{shortTime(event.atMs)}</time><span>{words(event)}</span></li>)}
  </ol>;
}

// ---- walking through

function WalkPanel() {
  const { macro, plan, rules, walk, setWalk } = usePage();
  const { moves, at, choices, preview, error } = walk!;
  const move = moves[at];
  if (error || !move) return <Panel title="Nothing to walk through" sub={error ?? "All of its steps are off."} />;
  const step = macro.steps.find(({ id }) => id === move.stepId)!;
  const rule = move.part === "check" ? rules.get(move.stepId) : undefined;
  const exits = rule ? checkExits(rule) : [];
  const values = Object.entries(move.values);
  const isLast = at === moves.length - 1;
  // A remembered value decides by itself.
  const answers = rule && rule.detector.kind !== "variable" ? hypotheticalOutcomes(rule).filter((outcome) => outcome !== "captureFailure") : [];
  return <Panel title={rule ? checkTitle(rule) : stepName(step, Boolean(rules.get(step.id)?.matchPosition))}
    sub={`Move ${at + 1}, ${shortTime(move.atMs)} in${move.passes.length ? `, repeat ${passWords(move.passes)}` : ""}`}>
    {rule && answers.length > 0 && <Chips label="What if?" value={choices[rule.id] ?? null} help="Used each time this check comes up. Change it to follow the other way."
      onChange={(choice) => setWalk({ choices: { ...choices, [rule.id]: choice } })}
      choices={answers.map((value) => {
        const exit = exits.find(({ field }) => field === (value === "match" ? "onMatch" : value === "timeout" ? "onTimeout" : "onMismatch"))!;
        return { value, label: `${exit.label}, ${outcomeWords(rule, exit.outcome, macro.steps)}` };
      })} />}
    {(values.length > 0 || variableNames(macro.steps).length > 0 || plan.rules.some(({ storeAs }) => storeAs)) && <p className="mut">Remembered values: {values.map(([name, value]) => `${name} is ${value === null ? "what the check read" : describeValue(value)}`).join(", ") || "none yet"}.</p>}
    {isLast && preview && <p role="status">{WALK_END[preview.status]}</p>}
    <ol className="log" aria-label="Moves so far, the latest first">
      {moves.slice(Math.max(0, at + 1 - WALK_LOG_LENGTH), at + 1).reverse().map((item, index) => <li key={at - index}><time>{shortTime(item.atMs)}</time><span>{item.text}</span></li>)}
    </ol>
  </Panel>;
}

// ---- about the macro

function AboutPanel() {
  const { state, store, library } = useApp();
  const { macro, clicker, plan, locked, edit, select, setDialog, showAsSteps } = usePage();
  const { playback } = macro;
  const extras = extraSettings(playback, clicker !== null);
  const active = extras.filter((setting) => setting.active);
  const offers = extras.filter((setting) => !setting.active && (setting.id !== "between" || playback.runUntilStopped || (playback.repeatCount ?? 1) > 1));
  const key = libraryEntryKey({ kind: "active", id: macro.id });
  const { favorite, tags } = library.getMetadata(key);
  const readTags = (text: string) => text.split(",").map((tag) => tag.trim()).filter(Boolean);
  const lastRun = state.lastRun?.progress.macroId === macro.id && !clicker ? state.lastRun : null;
  const { estimatedTotalMs } = analyzeMacroDiagnostics(macro).duration;
  const isClicker = plan.rules.length === 0 && readSimpleClicker(macro) !== null;
  return <Panel title="About this macro" sub={!state.plans.has(macro.id) ? "You can look around, make a copy of the data under Files and settings, or delete it." : locked ? "You can look around. Changes wait until it ends." : clicker ? "Choose a marked word in the sentence to change it." : "Choose a marked word in the sentence, or a step, to change it."}>
    {lastRun && <section><h3>What happened in the last run</h3>{lastRun.error && <p>{lastRun.error}</p>}<RunLog progress={lastRun.progress} /></section>}
    {active.length > 0 && !clicker && <section><h3>More settings</h3>{locked ? <p className="mut">{active.map(settingSentence).join(" ")}</p>
      : <div className="chips">{active.map((setting) => <button key={setting.id} type="button" className="set" onClick={() => select({ kind: "word", id: setting.id }, { focus: true })}>{settingSentence(setting)}</button>)}</div>}</section>}
    {offers.length > 0 && !locked && <section><h3>{clicker ? "Add to the sentence" : "Add a setting"}</h3><div className="chips">{offers.map(({ id, offer, add }) => <button key={id} type="button" onClick={() => { edit({ playback: withPlayback(playback, add) }); select({ kind: "word", id }, { focus: true }); }}>{offer}</button>)}</div></section>}
    <section className="stack"><h3>For you</h3>
      <Toggle label="Favorite" on={favorite} onChange={(on) => library.setFavorite(key, on)} />
      <CheckedField label="Tags, with commas between" value={tags.join(", ")}
        read={(text) => readTags(text).length > MAX_LIBRARY_TAGS ? `Use at most ${MAX_LIBRARY_TAGS} tags.` : readTags(text).some((tag) => tag.length > MAX_LIBRARY_TAG_LENGTH) ? `A tag can have at most ${MAX_LIBRARY_TAG_LENGTH} characters.` : null}
        onChange={(text) => library.setTags(key, readTags(text))} />
      <TextArea label="Notes" value={macro.notes} disabled={locked} onChange={(notes) => store.setNotes(macro.id, notes)} />
    </section>
    {!clicker && <EarlierVersions />}
    <section><h3>This macro</h3>
      {!clicker && estimatedTotalMs !== null && macro.steps.some(({ enabled }) => enabled) && <p className="mut">Takes about {shortTime(estimatedTotalMs)}{plan.rules.length ? ", plus the time that checks need" : ""}.</p>}
      <div className="chips">
        {!locked && <button type="button" onClick={() => void store.duplicate(macro.id)}>Make a copy</button>}
        <button type="button" onClick={() => setDialog({ name: "export" })}>Export</button>
        {isClicker && <button type="button" onClick={() => showAsSteps(clicker !== null)}>{clicker ? "Show as steps" : "Show as a clicker"}</button>}
        <button type="button" disabled={locked && state.playback.macroId !== macro.id} onClick={() => void store.remove(macro.id)}>Delete macro</button>
      </div>
    </section>
  </Panel>;
}

function EarlierVersions() {
  const { state, store } = useApp();
  const { macro, locked } = usePage();
  const [versions, setVersions] = useState<MacroVersion[] | null>(null);
  const [failed, setFailed] = useState(false);
  const latest = useRef(0);
  useEffect(() => {
    const request = ++latest.current;
    listMacroVersions(macro.id).then((found) => { if (latest.current === request) { setVersions(found); setFailed(false); } }, () => { if (latest.current === request) setFailed(true); });
  }, [macro.id, state.versionsRevision]);
  const when = (ms: number) => new Date(ms).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });
  return <section><h3>Earlier versions</h3>
    <p className="mut">{failed ? "They can’t be read now." : versions?.length ? "Bringing one back keeps the steps you have now as another version." : "When a recording replaces steps, the old ones are kept here."}</p>
    {!locked && versions && versions.length > 0 && <div className="chips">{versions.map(({ id, savedAtMs, stepCount }) =>
      <button key={id} type="button" aria-label={`Bring back ${plural(stepCount, "step")} of ${quoted(macro.name)} from ${when(savedAtMs)}`} onClick={() => void store.restoreVersion(macro.id, id, when(savedAtMs))}>Bring back {plural(stepCount, "step")} from {when(savedAtMs)}</button>)}</div>}
  </section>;
}
