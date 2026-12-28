import { useMemo, useState } from "react";
import { libraryEntryKey, organizeLibrary, type LibrarySort } from "../library-organization";
import type { MacroProfile } from "../types";
import { useApp } from "./app-context";
import { clickerSettings, newClicker } from "./clicker-view";
import { recordBlocker, readyWords, startBlocker, windowState } from "./readiness";
import { RecoveryNotes } from "./recovery-notes";
import { Icon, PageTitle } from "./ui";
import { keyNames, listSentence, quoted } from "./words";
import type { InactiveMacro } from "./workspace";
import { createEmptyMacro } from "../macro-utils";

const SORTS: readonly { value: LibrarySort; label: string }[] = [
  { value: "recent", label: "last edited" }, { value: "name", label: "name" }, { value: "steps", label: "most steps" },
];
const MAX_TAG_FILTERS = 8;

export function Home() {
  const { state, store, library, mac, openImport } = useApp();
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<{ tag: string } | "all" | "favorites">("all");
  const [sort, setSort] = useState<LibrarySort>("recent");
  const { inactive, removed, playback, hydrated, schedule, recording } = state;
  // A new recording gets its place in the list when it is finished.
  const recordingNew = recording?.isNew ? recording.macroId : null;
  const macros = useMemo(() => state.macros.filter(({ id }) => id !== recordingNew), [state.macros, recordingNew]);
  const { metadata } = library;

  const entries = useMemo(() => organizeLibrary([
    ...macros.map((macro) => ({ kind: "active" as const, macro, key: libraryEntryKey({ kind: "active", id: macro.id }), name: macro.name, updatedAt: macro.updatedAt, stepCount: macro.steps.length })),
    ...inactive.map((macro) => ({ kind: "inactive" as const, macro, key: libraryEntryKey({ kind: "inactive", storageKey: macro.storageKey }), name: macro.name })),
  ], metadata, { query, sort, favoritesOnly: filter === "favorites" })
    .filter(({ key }) => typeof filter === "string" || library.getMetadata(key).tags.includes(filter.tag)), [macros, inactive, metadata, query, sort, filter]);
  const tags = useMemo(() => {
    const counts = new Map<string, number>();
    for (const { tags: names } of Object.values(metadata)) for (const name of names) counts.set(name, (counts.get(name) ?? 0) + 1);
    return [...counts].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).slice(0, MAX_TAG_FILTERS).map(([name]) => name);
  }, [metadata]);

  const busy = store.locked;
  const stopKeys = keyNames("Ctrl+Alt+Esc", mac ? "macos" : "windows");
  const cannotRecord = busy || recordBlocker(state) !== null;
  const paused = Boolean(schedule?.paused && macros.some((macro) => macro.trigger.kind === "schedule"));
  const isEmpty = hydrated && !macros.length && !inactive.length;

  // Only a Mac build that can play macros can click.
  const canClick = !mac || state.candidateGate.selectedWindowPlayback;
  const click = () => mac ? void store.createMacosClicker() : store.addFresh(newClicker(store.freeName("My clicker")));
  const record = () => void (mac ? store.createMacosMacro() : store.record(null));
  const more = <div className="r" style={isEmpty ? { justifyContent: "center" } : undefined}>
    {!mac && <button type="button" className="q" disabled={busy} onClick={() => store.addFresh(createEmptyMacro(store.freeName("New macro")))}>Build one step by step</button>}
    <button type="button" className="q" disabled={busy} onClick={openImport}>Import a file</button>
    {removed.length > 0 && <button type="button" className="q" onClick={() => store.open({ name: "files", from: { name: "home" }, section: "removed" })}>Recently removed</button>}
  </div>;

  return <div className="scr">
    <header className="top">
      <strong className="grow">Auto Macro Clicker</strong>
      <button type="button" className="q" onClick={() => store.open({ name: "ready", from: { name: "home" } })}>{readyWords(state)}</button>
      <button type="button" className="q" onClick={() => store.open({ name: "files", from: { name: "home" } })}>Files and settings</button>
    </header>
    <main className="page"><div className="col">
      {hydrated && !state.emergency.registered && <section className="note" role="status">
        <p><b>The stop keys aren’t working.</b> {mac ? "" : "Another app is using "}{mac ? state.emergency.error : `${stopKeys}.`} Start and Record stay off until they work, so you can always stop.</p>
        <button type="button" className="b" disabled={state.checkingNative} onClick={() => void store.checkNative()}>Check again</button>
      </section>}
      <RecoveryNotes />
      {paused && <section className="note ok" role="status">
        <p><b>Scheduled macros are paused.</b> You pressed the stop keys, so nothing starts by the clock until you allow it.</p>
        <button type="button" className="b" onClick={() => void store.allowSchedules()}>Allow them again</button>
      </section>}
      <SkippedStarts />
      {!hydrated ? <><PageTitle>Your macros</PageTitle><p role="status">Loading your macros.</p></> : isEmpty ? <>
        <PageTitle>What should your {mac ? "Mac" : "PC"} do for you?</PageTitle>
        <div className={`mouse${canClick ? "" : " single"}`}>
          {canClick && <button type="button" className="half lft" disabled={busy} onClick={click}><b>Click for me</b><span>Clicks one spot again and again until you stop it.</span></button>}
          <button type="button" className="half rgt" disabled={mac ? busy : cannotRecord} onClick={record}><b>Record what I do</b><span>Do it once. Play it back whenever you like.</span></button>
          {canClick && <div className="wheel" aria-hidden="true" />}
          <div className="palm"><div className="r" style={{ justifyContent: "center" }}>{stopKeys.split("+").map((key) => <kbd key={key}>{key}</kbd>)}</div><p>These keys together stop everything, from any app.</p></div>
        </div>
        {more}
      </> : <>
        <div className="r" style={{ justifyContent: "space-between" }}>
          <PageTitle>Your macros</PageTitle>
          <div className="r hb">
            {canClick && <button type="button" className="go" disabled={busy} onClick={click}>Click for me</button>}
            <button type="button" className="rec" disabled={mac ? busy : cannotRecord} onClick={record}>Record what I do</button>
          </div>
        </div>
        <div className="r">
          <input type="text" style={{ width: 190 }} aria-label="Find a macro" placeholder="Find a macro" value={query} onChange={(event) => setQuery(event.target.value)} />
          {([["all", "All"], ["favorites", "Favorites"]] as const).map(([value, label]) =>
            <button key={value} type="button" className={`b${filter === value ? " on" : ""}`} aria-pressed={filter === value} onClick={() => setFilter(value)}>{label}</button>)}
          {tags.map((tag) => {
            const on = typeof filter === "object" && filter.tag === tag;
            return <button key={tag} type="button" className={`b${on ? " on" : ""}`} aria-pressed={on} onClick={() => setFilter(on ? "all" : { tag })}>{tag}</button>;
          })}
          <button type="button" className="q" onClick={() => setSort(SORTS[(SORTS.findIndex(({ value }) => value === sort) + 1) % SORTS.length].value)}>Sorted by {SORTS.find(({ value }) => value === sort)!.label}</button>
        </div>
        <ul className="lst" aria-label="Macros">
          {entries.map((entry) => <li key={entry.key} className={entry.kind === "active" && playback.macroId === entry.macro.id ? "it now" : "it"}>
            <Star entryKey={entry.key} name={entry.name} />
            {entry.kind === "active" ? <MacroRow macro={entry.macro} schedulesPaused={paused} /> : <InactiveRow macro={entry.macro} />}
          </li>)}
        </ul>
        {!entries.length && <p>No macro matches. Clear the search or choose All.</p>}
        {library.error && <p className="note" role="alert">{library.error}</p>}
        {more}
        <p className="mut">{stopKeys} stops everything, from any app.</p>
      </>}
    </div></main>
  </div>;
}

function Star({ entryKey, name }: { entryKey: string; name: string }) {
  const { library } = useApp();
  const { favorite } = library.getMetadata(entryKey);
  return <button type="button" className="b sq star" aria-pressed={favorite} aria-label={`Favorite: ${name}`} onClick={() => library.setFavorite(entryKey, !favorite)}><Icon name="star" filled={favorite} /></button>;
}

const RUN_WORDS = { running: "Running", waiting: "Waiting", paused: "Paused", stopping: "Stopping" } as const;

function MacroRow({ macro, schedulesPaused }: { macro: MacroProfile; schedulesPaused: boolean }) {
  const { state, store } = useApp();
  const { playback } = state;
  const gone = windowState(macro.target, state.targets) === "gone";
  const { before, window, after } = listSentence(macro, clickerSettings(macro, state.plans.get(macro.id)), gone, schedulesPaused);
  const running = playback.macroId === macro.id && playback.state !== "idle" ? RUN_WORDS[playback.state] : null;
  const name = macro.name.trim() || "Macro without a name";
  const save = state.saves.get(macro.id);
  const unsaved = save?.state === "invalid" || save?.state === "failed" ? save.reason : null;
  return <>
    <button type="button" className="main" onClick={() => store.openMacro(macro.id)}>
      <b>{name}</b>
      {unsaved && <span><b>Not saved:</b> {unsaved}.</span>}
      <span className="sen">{before}<i className={gone ? "gone" : macro.target.kind === "global" ? "any" : ""}>{window}</i>{after}</span>
    </button>
    {gone && !running
      ? <button type="button" className="b" aria-label={`Choose the window for ${name}`} disabled={store.locked} onClick={() => { store.openMacro(macro.id); store.requestPanel("window"); }}>Choose window</button>
      : <button type="button" className="go" aria-label={running ? `${running}: ${name}` : `Start ${name}`} disabled={store.locked || unsaved !== null || startBlocker(state) !== null || !macro.steps.some((step) => step.enabled)}
        onClick={() => void store.start(macro.id)}>{running ?? "Start"}</button>}
  </>;
}

function InactiveRow({ macro }: { macro: InactiveMacro }) {
  const { store, mac } = useApp();
  const usable = mac && macro.schemaVersion === 2 && macro.platform === "macos";
  const origin = macro.platform === "macos" ? "Made on a Mac" : mac ? "Made on Windows" : "Made with another version";
  return <button type="button" className="main" onClick={() => store.open({ name: "inactive", storageKey: macro.storageKey })}>
    <b>{macro.name}</b>
    <span className="sen">{usable ? "Open it to choose its window, record and start it." : `${origin}. You can look at it and export it.`}</span>
  </button>;
}

/** Says which scheduled starts did not happen, until the user has read it. */
function SkippedStarts() {
  const { state, store } = useApp();
  const [readUntil, setReadUntil] = useState("");
  const skips = (state.schedule?.skips ?? []).flatMap((skip) => {
    const macro = store.macro(skip.macroId);
    return macro && skip.skippedAt > readUntil ? [{ ...skip, name: macro.name }] : [];
  });
  if (!skips.length) return null;
  return <section className="note ok" role="status">
    <div className="grow">{skips.map((skip) => <p key={skip.macroId}>{quoted(skip.name)} did not start at {new Date(skip.skippedAt).toLocaleTimeString([], { timeStyle: "short" })}: {skip.reason}.</p>)}</div>
    <button type="button" className="b" onClick={() => setReadUntil(new Date().toISOString())}>OK</button>
  </section>;
}
