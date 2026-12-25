import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, ReactNode } from "react";
import { syncLoopEnabled } from "../flow-steps";
import { simulateMacroPreview } from "../macro-preview";
import type { InputStep, MacroProfile } from "../types";
import type { VisualRule } from "../visual-conditions";
import { WindowedRows } from "../windowed-rows";
import { useApp } from "./app-context";
import { clickerSettings, setShownAsSteps } from "./clicker-view";
import { moveFocusInFlow, Row, rowId, type FlowActions, type RowMark } from "./flow";
import { copySteps, deleteSteps, flowProblems, flowRows, groupedIds, groupRecordedSteps, moveStep, withoutRule, withRule, type FlowProblem, type FlowRow } from "./flow-model";
import { PageContext, usePage, type PageDialog, type PageValue, type Selection, type WalkState } from "./page-context";
import { PageDialogs } from "./page-dialogs";
import { macroBlockers, recordBlocker, triggerTroubles, type Fix } from "./readiness";
import { SidePanel } from "./side-panel";
import { freeShortcut } from "./trigger-fields";
import { Icon } from "./ui";
import { walkMoves } from "./walk";
import { checkTitle, macroSentence, quoted, stepName, targetWords, type SentencePart } from "./words";
import { emptyPlan, errorText, type FlowPlace } from "./workspace";

/** From this many steps on, the page offers ways to find and shorten them. */
const MANY_STEPS = 10;
const CLOSE_ROWS_FROM = 60;
const STOP_KEYS = "Ctrl+Alt+Esc";

export function MacroPage({ macro }: { macro: MacroProfile }) {
  const { state, store } = useApp();
  const { steps, id } = macro;
  const loadedPlan = state.plans.get(id);
  const plan = useMemo(() => loadedPlan ?? emptyPlan(id), [loadedPlan, id]);
  const [selection, setSelection] = useState<Selection | null>(null);
  const [chosen, setChosenIds] = useState<ReadonlySet<string> | null>(null);
  const [moving, setMoving] = useState<string | null>(null);
  const [folded, setFolded] = useState<ReadonlySet<string>>(new Set());
  const [opened, setOpened] = useState<ReadonlySet<string>>(new Set());
  const [grouped, setGrouped] = useState(true);
  const [close, setClose] = useState<boolean | null>(null);
  const [dialog, setDialog] = useState<PageDialog | null>(null);
  const [walkAt, setWalkAt] = useState<Pick<WalkState, "at" | "choices"> | null>(null);
  const [find, setFind] = useState("");
  const [sheet, setSheet] = useState(false);
  const [, setViewRevision] = useState(0);
  const [reveal, setReveal] = useState<{ kind: "step" | "check"; id: string } | null>(null);
  const [focusPanel, setFocusPanel] = useState(0);
  const focusAfter = useRef<string | null>(null);
  const lastChosen = useRef<string | null>(null);

  const locked = store.locked || !loadedPlan;
  const clicker = clickerSettings(macro, plan);
  const rules = useMemo(() => new Map(plan.rules.map((rule) => [rule.beforeStepId, rule])), [plan]);
  const problems = useMemo(() => flowProblems(macro, loadedPlan ?? null), [macro, loadedPlan]);
  const allGroups = useMemo(() => groupRecordedSteps(steps, (step) => rules.has(step)), [steps, rules]);
  const groups = useMemo(() => grouped ? groupRecordedSteps(steps, (step) => rules.has(step), (step) => opened.has(step)) : [], [grouped, steps, rules, opened]);
  const rows = useMemo(() => flowRows(steps, { rules: plan.rules, groups, folded, playback: macro.playback }), [steps, plan, groups, folded, macro.playback]);
  const isMine = state.playback.macroId === id && state.playback.state !== "idle";

  const walk = useMemo((): WalkState | null => {
    if (!walkAt) return null;
    try {
      const preview = simulateMacroPreview(macro, plan, walkAt.choices, 1);
      const moves = walkMoves(preview, steps, plan.rules, walkAt.choices);
      return { ...walkAt, at: Math.min(walkAt.at, Math.max(0, moves.length - 1)), preview, moves, error: null };
    } catch (error) { return { ...walkAt, preview: null, moves: [], error: errorText(error) }; }
  }, [walkAt, macro, plan, steps]);

  const select = useCallback<PageValue["select"]>((next, { focus = false, reveal: show = false } = {}) => {
    setSelection(next);
    setMoving(null);
    setSheet(next !== null || focus);
    if (next === null && !focus) focusAfter.current = document.activeElement?.closest("#side") ? lastChosen.current : null;
    if (next && next.kind !== "word") {
      lastChosen.current = rowId(next.kind, next.id);
      if (show) setReveal({ kind: next.kind, id: next.id });
    } else if (next) lastChosen.current = `word-${next.id}`;
    if (focus) setFocusPanel((count) => count + 1);
  }, []);
  const edit: PageValue["edit"] = (change, label = null, mergeKey = null) => store.edit(id, change, { label, mergeKey });

  const value: PageValue = {
    macro, plan, rules, clicker, groups, problems, locked, selection, select, chosen, moving, setMoving, folded, dialog, setDialog, walk, edit,
    setChosen: (ids) => { setChosenIds(ids); setSelection(null); setSheet(ids !== null); setMoving(null); },
    toggleFold: (step) => setFolded((current) => new Set(current.has(step) ? [...current].filter((item) => item !== step) : [...current, step])),
    openGroup: (step) => setOpened((current) => new Set([...current, step])),
    showAsSteps: (on) => { setShownAsSteps(id, on); setViewRevision((count) => count + 1); },
    setWalk: (change) => setWalkAt((current) => change && { ...(current ?? { at: 0, choices: {} }), ...change }),
    editStep: (step: InputStep, field) => {
      const before = steps.find((item) => item.id === step.id);
      const next = steps.map((item) => item.id === step.id ? step : item);
      edit({ steps: before?.enabled === step.enabled ? next : syncLoopEnabled(next, step.id) }, null, `${step.id}:${field}`);
    },
    editRule: (rule: VisualRule, field) => { edit({ plan: withRule(plan, rule) }, null, `${rule.id}:${field}`); },
    insert: (at, added, label) => {
      setDialog(null);
      if (edit({ steps: [...steps.slice(0, at), ...added, ...steps.slice(at)] }, label)) select({ kind: "step", id: added[0].id }, { reveal: true, focus: true });
    },
    remove: (ids) => {
      const change = deleteSteps(steps, plan, ids);
      if (!edit({ steps: change.steps, plan: change.plan }, change.message)) return;
      setSelection(null);
      if (chosen) setChosenIds(new Set());
      focusAfter.current = change.focusId && rowId("step", change.focusId);
    },
    after: selection && selection.kind !== "word" ? afterStep(steps, groups, selection.id) : steps.length,
  };

  // Another screen can ask for one of the questions.
  useEffect(() => {
    if (!state.panelRequest) return;
    setWalkAt(null);
    setChosenIds(null);
    select({ kind: "word", id: state.panelRequest }, { focus: true });
    store.requestPanel(null);
  }, [state.panelRequest, select, store]);
  useEffect(() => { if (focusPanel) document.getElementById("side-title")?.focus({ preventScroll: true }); }, [focusPanel]);
  useEffect(() => {
    const wanted = focusAfter.current;
    if (!wanted) return;
    const target = document.getElementById(wanted)?.querySelector<HTMLElement>(".card") ?? document.getElementById(wanted) ?? document.querySelector<HTMLElement>("#flow .card, .tl .b");
    focusAfter.current = null;
    target?.focus();
  });
  // What runs, records or was just undone ends the choices that depend on the steps.
  useEffect(() => { if (locked) { setChosenIds(null); setMoving(null); setDialog(null); setWalkAt(null); } }, [locked]);

  // The strip can ask for the step where a run ended.
  const show = state.screen.name === "macro" ? state.screen.show : null;
  const showLatest = useRef<(place: FlowPlace) => void>(() => {});
  useEffect(() => { if (show) showLatest.current(show); }, [show]);

  function showProblem(problem: FlowProblem) {
    if (problem.orphanRuleId) return void edit({ plan: withoutRule(plan, problem.orphanRuleId) }, "Check removed");
    if (problem.at) showPlace(problem.at);
  }
  function showPlace({ stepId, part }: FlowPlace) {
    setFind("");
    setFolded(new Set());
    const at = steps.findIndex((step) => step.id === stepId);
    const inside = groups.find((group) => at > group.start && at <= group.end);
    if (inside) setOpened((current) => new Set([...current, steps[inside.start].id]));
    select({ kind: part, id: stepId }, { reveal: true, focus: true });
  }
  showLatest.current = showPlace;

  const closeRows = close ?? rows.length > CLOSE_ROWS_FROM;
  return <PageContext.Provider value={value}><div className="scr mac">
    <Header onMore={() => { setSelection(null); setSheet(true); }} />
    {walk ? <WalkControls walk={walk} /> : <Controls find={find} setFind={setFind} onProblem={showProblem} onNextFound={() => {
      const found = matchingRows(rows, find, value);
      const at = found.findIndex((row) => selection?.kind === row.kind && selection.id === row.stepId);
      const next = found[(at + 1) % found.length];
      if (next?.stepId && next.kind !== "gap") select({ kind: next.kind, id: next.stepId }, { reveal: true });
    }} />}
    <div className="work">
      <main className={`flow${closeRows && !moving ? " dense" : ""}`} id="flow"><div className="fcol">
        <Sentence />
        {!walk && !chosen && <Hints onProblem={showProblem} />}
        {!clicker && steps.length >= MANY_STEPS && !chosen && !walk && <div className="r views">
          {(allGroups.length > 0) && <button type="button" className="q" onClick={() => { setOpened(new Set()); setGrouped(!grouped); }}>{grouped ? "Show every recorded part" : "Show recorded parts as one"}</button>}
          <button type="button" className="q" onClick={() => setClose(!closeRows)}>{closeRows ? "More space" : "Less space"}</button>
          <FoldAll folded={folded} setFolded={setFolded} />
        </div>}
        {!clicker && !steps.length && <p className="empty">No steps yet. Record them, or add the first one.</p>}
        {!clicker && <FlowList rows={rows} find={find} isMine={isMine} reveal={reveal} onRevealed={() => setReveal(null)} />}
      </div></main>
      <aside className={`side${chosen ? " lean" : ""}${sheet || walk || chosen ? " open" : ""}`} id="side" aria-label="Details" onKeyDown={(event) => { if (event.key === "Escape" && !walk) { if (chosen) value.setChosen(null); else select(null); } }}><SidePanel /></aside>
    </div>
    <PageDialogs />
  </div></PageContext.Provider>;
}

/** The place after a step, or after all the recorded parts that show as one step. */
function afterStep(steps: InputStep[], groups: PageValue["groups"], id: string): number {
  const ids = groupedIds(steps, groups, id);
  return steps.findIndex((step) => step.id === ids[ids.length - 1]) + 1;
}

function rowWords(row: FlowRow, { macro, rules }: PageValue): string {
  if (row.kind === "gap") return "";
  if (row.kind === "check") return checkTitle(row.rule);
  return row.group?.title ?? stepName(macro.steps[row.at], Boolean(rules.get(row.stepId)?.matchPosition));
}
function matchingRows(rows: FlowRow[], find: string, page: PageValue): FlowRow[] {
  const query = find.trim().toLowerCase();
  return query ? rows.filter((row) => rowWords(row, page).toLowerCase().includes(query)) : [];
}

// ---- the list

function FlowList({ rows, find, isMine, reveal, onRevealed }: { rows: FlowRow[]; find: string; isMine: boolean; reveal: { kind: "step" | "check"; id: string } | null; onRevealed: () => void }) {
  const { state } = useApp();
  const page = usePage();
  const { macro, groups, rules, locked, selection, select, chosen, setChosen, moving, setMoving, walk, setDialog, edit, remove } = page;
  const { steps } = macro;
  const anchor = useRef<string | null>(null);
  const latest = useRef(page);
  latest.current = page;

  const move = (id: string, to: number) => {
    const next = moveStep(steps, groups, id, to);
    setMoving(null);
    if (next) edit({ steps: next }, "Step moved");
  };
  const actions: FlowActions = {
    pick: (kind, id, { keyboard, range }) => {
      if (latest.current.walk) return;
      if (!chosen) return select({ kind, id }, { focus: keyboard });
      if (kind === "check") return;
      const own = groupedIds(steps, groups, id);
      const next = new Set(chosen);
      const from = steps.findIndex((step) => step.id === anchor.current);
      const to = steps.findIndex((step) => step.id === id);
      if (range && from >= 0) for (const step of steps.slice(Math.min(from, to), Math.max(from, to + own.length - 1) + 1)) next.add(step.id);
      else for (const item of own) { if (chosen.has(id)) next.delete(item); else next.add(item); }
      anchor.current = id;
      setChosen(next);
    },
    add: (at) => setDialog({ name: "add", at }),
    drop: (at) => { if (moving) move(moving, at); },
    lift: setMoving,
  };

  // Where a run or a walk is, or where the last run ended with a problem.
  const run = isMine ? state.progress : null;
  const ended = state.lastRun?.progress.macroId === macro.id ? state.lastRun : null;
  const runEvent = run?.events[run.events.length - 1];
  const walkMove = walk?.moves[walk.at];
  const here = walkMove ? { kind: walkMove.part, id: walkMove.stepId } : runEvent ? { kind: runEvent.kind, id: runEvent.stepId } : null;
  const endEvent = ended && (ended.outcome === "failed" || ended.outcome === "stoppedByCheck") ? ended.progress.events[ended.progress.events.length - 1] : undefined;
  const counts = (run ?? ended?.progress)?.stepCounts ?? {};
  const visited = useMemo(() => new Set(walk?.moves.slice(0, walk.at).map(({ stepId }) => stepId)), [walk]);
  const found = useMemo(() => find.trim() ? new Set(matchingRows(rows, find, latest.current).map(({ key }) => key)) : null, [rows, find]);
  const holds = (row: FlowRow, place: { kind: "step" | "check"; id?: string; stepId?: string } | null | undefined) => {
    const id = place?.id ?? place?.stepId;
    if (!place || row.kind === "gap" || row.kind !== place.kind) return false;
    return row.stepId === id || (row.kind === "step" && row.end > row.at && steps.slice(row.at, row.end + 1).some((step) => step.id === id));
  };
  const wanted = reveal ?? here;
  const wantedIndex = wanted ? rows.findIndex((row) => holds(row, wanted)) : -1;
  const wantedKey = wantedIndex >= 0 ? rows[wantedIndex].key : null;
  useEffect(() => {
    const row = wantedKey && document.getElementById(wantedKey);
    const root = document.getElementById("flow");
    if (!row || !root) return;
    const [place, view] = [row.getBoundingClientRect(), root.getBoundingClientRect()];
    const strip = document.querySelector(".bar")?.getBoundingClientRect().height ?? 0;
    if (place.top < view.top + 40 || place.bottom > view.bottom - strip - 40) root.scrollTop += place.top - view.top - view.height * .4;
    if (reveal) onRevealed();
  }, [wantedKey, reveal, onRevealed]);

  function mark(row: FlowRow): RowMark {
    if (row.kind === "gap") return { visited: row.stepId !== null && visited.has(row.stepId), dimmed: found !== null };
    const selected = selection?.kind === row.kind && selection.id === row.stepId;
    return {
      selected, live: holds(row, here), failed: holds(row, endEvent), visited: visited.has(row.stepId), count: row.kind === "step" ? counts[row.stepId] : undefined,
      chosen: chosen?.has(row.stepId), dimmed: found !== null && !found.has(row.key), moving: moving === row.stepId,
    };
  }
  function onKeyDown(event: KeyboardEvent<HTMLElement>) {
    if (event.key === "Escape" && moving) return setMoving(null);
    const id = document.activeElement?.closest(".row")?.id;
    const row = rows.find(({ key }) => key === id);
    if (row?.kind === "step" && !locked && !walk && !chosen) {
      if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
        event.preventDefault();
        return move(row.stepId, event.key === "ArrowUp" ? Math.max(0, row.at - 1) : Math.min(steps.length, row.end + 2));
      }
      if (event.key === "Delete") return remove(new Set(groupedIds(steps, groups, row.stepId)));
    }
    moveFocusInFlow(event);
  }
  const editable = !locked && !walk;
  return <div role="group" aria-label="Steps" onKeyDown={onKeyDown}>
    <WindowedRows items={rows} scrollRootSelector="#flow" revealIndex={wantedIndex >= 0 ? wantedIndex : undefined} renderRow={(row) =>
      <Row key={row.key} row={row} step={steps[row.at] ?? null} steps={steps} group={row.kind === "step" ? row.group : null} rule={row.stepId ? rules.get(row.stepId) ?? null : null}
        playback={macro.playback} mark={mark(row)} editable={editable && !chosen} canMoveHere={editable && moving !== null} choosing={chosen !== null} actions={actions} />} />
  </div>;
}

function FoldAll({ folded, setFolded }: { folded: ReadonlySet<string>; setFolded: (ids: ReadonlySet<string>) => void }) {
  const { macro } = usePage();
  const repeats = macro.steps.filter(({ type }) => type === "loopStart").map(({ id }) => id);
  if (!repeats.length) return null;
  const all = repeats.every((id) => folded.has(id));
  return <button type="button" className="q" onClick={() => setFolded(new Set(all ? [] : repeats))}>{all ? "Unfold repeats" : "Fold repeats"}</button>;
}

// ---- the top

function Header({ onMore }: { onMore: () => void }) {
  const { state, store } = useApp();
  const { macro, locked } = usePage();
  const history = state.histories.get(macro.id);
  const save = state.saves.get(macro.id);
  const label = history?.past[history.past.length - 1]?.label;
  const undo = label ? `Undo: ${label}` : "Undo";
  const status = save?.state === "invalid" || save?.state === "failed" ? `Not saved: ${save.reason}`
    : state.playback.state !== "idle" ? "Changes wait until the run ends" : state.fresh.has(macro.id) ? "Kept once you change or start it" : "Saved as you change it";
  return <header className="mh">
    <button type="button" className="b" aria-label="Back to your macros" onClick={() => store.open({ name: "home" })}><Icon name="back" /><span className="no-s">Your macros</span></button>
    <input className="name" type="text" aria-label="Name of this macro" value={macro.name} readOnly={locked} onChange={(event) => store.edit(macro.id, { name: event.target.value }, { mergeKey: "name" })} />
    <span className={`status${save?.state === "invalid" || save?.state === "failed" ? " wrong" : " mut no-s"}`} role="status">{status}</span>
    {save?.state === "failed" && <button type="button" className="b" onClick={() => void store.retrySave(macro.id)}>Try again</button>}
    <button type="button" className="b sq" disabled={locked || !history?.past.length} aria-label={undo} title={undo} onClick={() => store.undo(macro.id)}><Icon name="undo" /></button>
    <button type="button" className="b sq" disabled={locked || !history?.future.length} aria-label="Redo" title="Redo" onClick={() => store.redo(macro.id)}><Icon name="redo" /></button>
    <button type="button" className="b only-s" onClick={onMore}>More</button>
  </header>;
}

function Controls({ find, setFind, onProblem, onNextFound }: { find: string; setFind: (find: string) => void; onProblem: (problem: FlowProblem) => void; onNextFound: () => void }) {
  const { state, store } = useApp();
  const { macro, clicker, locked, problems, chosen, setChosen, moving, setMoving, setDialog, setWalk, insert, after, select } = usePage();
  const { playback } = state;
  const mine = playback.macroId === macro.id && playback.state !== "idle";
  const blockers = macroBlockers(state, macro, problems);
  const [blocker] = blockers;
  const anywhere = macro.target.kind === "global";
  const run = playback.state === "idle" ? null : RUN_WORDS[playback.state];
  const runner = mine ? "It" : quoted(store.macro(playback.macroId)?.name ?? "Another macro");
  const chooseWindow = () => select({ kind: "word", id: "window" }, { focus: true });

  function fix(how: Fix) {
    if (how.go === "showProblem") onProblem(how.problem);
    else if (how.go === "checkStopKeys") void store.checkNative();
    else if (how.go === "readyPage") store.open({ name: "ready", from: state.screen });
    else if (how.go === "retrySave") void store.retrySave(macro.id);
    else chooseWindow();
  }
  return <div className="ctl">
    {run ? <Note kind="run" title={`${runner} ${run.title}`}>{run.text(store.macro(playback.macroId))}</Note>
      : state.recording ? <Note kind="run" title="You are recording.">Changes wait until the recording ends.</Note>
        : blocker ? <Note kind="no" title="Start is off.">{blocker.text} {blocker.fix && <button type="button" className="q" disabled={state.checkingNative} onClick={() => fix(blocker.fix!)}>{blocker.fix.label}</button>}</Note>
          : <p className="dest"><span>It {clicker ? "clicks" : "plays"} in <i className={anywhere ? "any" : ""}>{targetWords(macro.target, clicker !== null)}</i>{anywhere ? ", with nothing to check where it lands." : ", and stops if you switch to another app."} {STOP_KEYS} stops it.</span>
            <button type="button" className="q" disabled={locked} onClick={chooseWindow}>Change</button></p>}
    <div className="ct">
      <button type="button" className="go" disabled={locked || blocker !== undefined} onClick={() => void store.start(macro.id)}><Icon name="play" filled />{mine ? { running: "Running", waiting: "Waiting", paused: "Paused", stopping: "Stopping" }[playback.state as Exclude<typeof playback.state, "idle">] : state.startPending ? "Starting" : "Start"}</button>
      {!clicker && <>
        <button type="button" className="rec" disabled={locked || recordBlocker(state) !== null} onClick={() => macro.steps.length ? setDialog({ name: "record", at: after }) : void store.record({ macroId: macro.id, edit: { kind: "replaceAll" } })}><Icon name="record" filled />Record</button>
        <div className="tl">
          {moving ? <button type="button" className="b on" onClick={() => setMoving(null)}>Cancel the move</button> : <>
            <button type="button" className="b" disabled={locked} onClick={() => setDialog({ name: "add", at: after })}>Add a step</button>
            <button type="button" className={`b${chosen ? " on" : ""}`} aria-pressed={chosen !== null} disabled={locked || !macro.steps.length} onClick={() => setChosen(chosen ? null : new Set())}>{chosen ? "Done selecting" : "Select"}</button>
            {state.clipboard.length > 0 && <button type="button" className="b" disabled={locked} onClick={() => insert(after, copySteps(state.clipboard, new Set(state.clipboard.map(({ id }) => id))), "Pasted")}>Paste</button>}
            <button type="button" className="b" disabled={locked || !macro.steps.length} onClick={() => { setChosen(null); setWalk({ at: 0, choices: {} }); }}>Walk through</button>
          </>}
          {macro.steps.length >= MANY_STEPS && <input type="text" aria-label="Find a step" placeholder="Find a step" title="Press Enter to go to the next one" value={find} onChange={(event) => setFind(event.target.value)} onKeyDown={(event) => { if (event.key === "Enter") onNextFound(); }} />}
        </div>
      </>}
    </div>
  </div>;
}

function Note({ kind, title, children }: { kind: "run" | "no"; title: string; children: ReactNode }) {
  return <div className={`dest ${kind}`} role="status"><span><b>{title}</b> {children}</span></div>;
}
const goBackWords = (macro: MacroProfile | null) => macro?.target.kind === "window" ? `go back to ${quoted(macro.target.title)}` : "go to another app";
const RUN_WORDS: Record<"running" | "waiting" | "paused" | "stopping", { title: string; text: (macro: MacroProfile | null) => string }> = {
  running: { title: "is running.", text: () => "Changes wait until it ends." },
  waiting: { title: "is waiting, because you are in this app.", text: (macro) => `Look around as long as you like. It carries on when you ${goBackWords(macro)}${macro?.target.kind === "window" ? ", or press Carry on" : ""}.` },
  paused: { title: "is paused.", text: () => "You can look around. Changes wait until it ends." },
  stopping: { title: "is stopping.", text: () => "You can look around. Changes wait until it ends." },
};

function WalkControls({ walk }: { walk: WalkState }) {
  const { setWalk } = usePage();
  const next = useRef<HTMLButtonElement>(null);
  useEffect(() => next.current?.focus(), []);
  const atEnd = walk.at >= walk.moves.length - 1;
  return <div className="ctl">
    <p className="dest"><span>Walking through it. Nothing is clicked or typed.</span></p>
    <div className="ct">
      <button type="button" className="b" aria-disabled={walk.at === 0} onClick={() => { if (walk.at > 0) setWalk({ at: walk.at - 1 }); }}>Back</button>
      <button ref={next} type="button" className="b on" aria-disabled={atEnd} onClick={() => { if (!atEnd) setWalk({ at: walk.at + 1 }); }}>Next</button>
      <button type="button" className="b" onClick={() => setWalk(null)}>Finish</button>
    </div>
  </div>;
}

/** The macro as one sentence. A sign after a word stays on the same line as the word. */
function Sentence() {
  const { state } = useApp();
  const { macro, clicker, locked, selection, select, walk } = usePage();
  const parts: SentencePart[] = [...macroSentence(macro, clicker)];
  if (macro.trigger.kind === "schedule" && state.schedule?.paused) parts.push({ text: " (Paused for now.)" });
  const sign = (at: number) => { const next = parts[at + 1]; return "word" in parts[at] && next && !("word" in next) && /^[.,]/.test(next.text) ? next.text[0] : ""; };
  return <p className={clicker ? "say xl" : "say sm"}>{parts.map((part, at) => {
    if (!("word" in part)) return <span key={at}>{at > 0 && sign(at - 1) ? part.text.slice(1) : part.text}</span>;
    const { word } = part;
    const on = selection?.kind === "word" && selection.id === word;
    return <span key={word} className="gl"><button type="button" id={`word-${word}`} className={`chip${on ? " on" : ""}${part.anywhere ? " any" : ""}`} aria-pressed={word === "more" ? undefined : on} disabled={locked || walk !== null}
      onClick={(event) => word === "more" ? select(null, { focus: true }) : select({ kind: "word", id: word }, { focus: event.detail === 0 })}>{part.text}</button>{sign(at)}</span>;
  })}</p>;
}

/** At most one offer and one warning, so that they get read. */
function Hints({ onProblem }: { onProblem: (problem: FlowProblem) => void }) {
  const { state, store } = useApp();
  const { macro, clicker, locked, problems, selection, select } = usePage();
  if (locked) return null;
  const trouble = triggerTroubles(state).find((item) => item.macro.id === macro.id);
  const free = freeShortcut(store, macro.id);
  const warnings = problems.filter(({ blocking }) => !blocking);
  const choosingTrigger = selection?.kind === "word" && selection.id === "trigger";
  return <>
    {trouble && !choosingTrigger && <div className="note" role="status"><p>{trouble.text}</p><button type="button" className="b" onClick={() => select({ kind: "word", id: "trigger" }, { focus: true })}>Choose another way to start</button></div>}
    {clicker && macro.trigger.kind === "manual" && free && !choosingTrigger && <div className="note ok"><p>A clicker is easiest with a shortcut. {free} would start and stop it from any app.</p>
      <button type="button" className="b" onClick={() => void store.turnOnTrigger(macro.id, { kind: "hotkey", combo: free, mode: "toggle" }).then((problem) => problem ? store.fail(problem) : store.say(`On. ${free} starts and stops it.`))}>Turn on {free}</button></div>}
    {!clicker && warnings.length > 0 && <div className="note ok" role="status"><p>{warnings.length > 1 && `Look at ${warnings.length} things before you start. `}{warnings[0].message}</p>
      {warnings[0].at && <button type="button" className="b" onClick={() => onProblem(warnings[0])}>Show the step</button>}</div>}
  </>;
}
