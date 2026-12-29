import { useEffect, useState } from "react";
import type { ReactNode } from "react";
import { invoke } from "../ipc";
import { libraryEntryKey } from "../library-organization";
import type { MacroBundleSelection } from "../macro-bundle";
import { nativeSafetyStates } from "../platform-ux";
import type { CapabilityRequestKind } from "../types";
import { useApp, type Theme } from "./app-context";
import { goneWindows, needsWords, triggerTroubles } from "./readiness";
import { Chips, Dialog, DialogRow, Icon, PageTitle } from "./ui";
import { keyNames, plural, quoted, triggerWords } from "./words";
import type { Screen } from "./workspace";

function Page({ from, title, intro, children }: { from: Screen; title: string; intro?: string; children: ReactNode }) {
  const { state, store } = useApp();
  const macro = from.name === "macro" ? store.macro(from.id) : from.name === "inactive" ? state.inactive.find(({ storageKey }) => storageKey === from.storageKey) : null;
  // Two pages can lead to each other, and going back must not go in a circle.
  const back: Screen = macro || from.name === "files" ? from : { name: "home" };
  return <div className="scr">
    <header className="top"><button type="button" className="b" onClick={() => store.open(back)}><Icon name="back" />{macro ? `Back to ${macro.name}` : from.name === "files" ? "Files and settings" : "Your macros"}</button></header>
    <main className="page"><div className="col">
      <div><PageTitle>{title}</PageTitle>{intro && <p className="intro">{intro}</p>}</div>
      {children}
    </div></main>
  </div>;
}

interface Row { title: string; detail: string; state: "ready" | "needs" | "later" | "none"; tag?: string; actions?: { label: string; disabled?: boolean; run: () => void }[] }

function Rows({ title, rows }: { title: string; rows: Row[] }) {
  if (!rows.length) return null;
  return <section><h2>{title}</h2>
    {rows.map(({ title: name, detail, state, tag, actions = [] }) => <DialogRow key={name} title={name} detail={detail}>
      <span className={`tag${state === "needs" ? " n" : ""}`}><Icon name={state === "ready" ? "good" : state === "needs" ? "bad" : "none"} />{tag ?? (state === "ready" ? "Ready" : state === "needs" ? "Needs you" : "Can wait")}</span>
      {actions.map(({ label, disabled, run }) => <button key={label} type="button" className="b" aria-label={`${label}: ${name}`} disabled={disabled} onClick={run}>{label}</button>)}
    </DialogRow>)}
  </section>;
}

const PERMISSIONS: Record<CapabilityRequestKind, { title: string; where: string }> = {
  inputPosting: { title: "Click and type for you", where: "Turn on Auto Macro Clicker under Accessibility." },
  targetControl: { title: "Bring the right window to the front", where: "Turn on Auto Macro Clicker under Accessibility." },
  recording: { title: "Record what you do", where: "Turn it on under Input Monitoring. Only recording needs this." },
};

export function ReadyPage({ from }: { from: Screen }) {
  const { state, store, mac } = useApp();
  const { emergency, capabilities, pendingCapabilities, checkingNative, gamepad, schedule, macros, triggerHealth } = state;
  const stopKeys = keyNames("Ctrl+Alt+Esc", mac ? "macos" : "windows");
  const troubles = triggerTroubles(state);
  const gone = goneWindows(state);
  const check = { label: "Check again", disabled: checkingNative, run: () => void store.checkNative() };
  const [screenAccess, setScreenAccess] = useState<boolean | null>(null);
  const askScreen = (request: boolean) => invoke<boolean>("visual_capture_permission", { request }).then(setScreenAccess, (error) => { if (request) store.fail(error); });
  useEffect(() => { if (mac) void askScreen(false); }, [mac]);

  const needed: Row[] = [{
    title: `Stop keys, ${stopKeys}`, state: emergency.registered ? "ready" : "needs", actions: emergency.registered ? [] : [check],
    detail: emergency.registered ? "They stop everything, from any app." : `${mac ? `They don’t work now: ${emergency.error ?? "macOS did not accept them"}.` : "Another app is using them. Close it, then check again."} Start and Record stay off until this works.`,
  }];
  for (const item of nativeSafetyStates(capabilities, pendingCapabilities)) {
    if (item.id === "hotkeys") continue;
    const permission = item.capability && PERMISSIONS[item.capability];
    if (!permission || !item.capability) needed.push({ title: item.id === "secureInput" ? "Protected typing" : item.id === "userSession" ? "This computer is unlocked" : "All keys and buttons are let go", detail: item.detail, state: "needs", actions: [check] });
    else if (mac || item.state !== "ready") {
      const capability = item.capability;
      needed.push({
        title: permission.title, state: item.state === "ready" ? "ready" : "needs", tag: item.state === "requestPending" ? "Waiting for you" : undefined,
        detail: item.state === "ready" ? "Allowed." : mac ? `${permission.where} This page notices by itself. If nothing changes after you turned it on, close the app and open it again.` : item.detail,
        actions: item.state === "ready" ? [] : !mac ? [check] : item.state === "notGranted" ? [{ label: "Ask for it", run: () => void store.requestCapability(capability).catch(store.fail) }] : [{ label: "Open this setting", run: () => void store.openCapabilitySettings(capability).catch(store.fail) }],
      });
    }
  }
  const anywhere = macros.filter(({ target }) => target.kind === "global");
  const open = new Map<string, number>();
  for (const { target } of macros) if (target.kind === "window" && !gone.has(target.title)) open.set(target.title, (open.get(target.title) ?? 0) + 1);
  const windows: Row[] = mac ? [] : [
    ...[...gone].map(([title, list]): Row => ({ title: quoted(title), state: "needs", detail: `Not open, so ${list.length === 1 ? `${quoted(list[0].name)} can’t start` : `${plural(list.length, "macro")} can’t start`}. Open it and look again, or choose another window.`,
      actions: [{ label: "Look again", run: () => void store.refreshTargets() }, { label: "Choose another", disabled: store.locked, run: () => { store.openMacro(list[0].id); store.requestPanel("window"); } }] })),
    ...[...open].map(([title, count]): Row => ({ title: quoted(title), state: state.targets ? "ready" : "none", tag: state.targets ? undefined : "Not known", detail: `${state.targets ? "Open. " : ""}Used by ${plural(count, "macro")}.` })),
    ...(anywhere.length ? [{ title: "Whichever window is in front", state: "none", tag: "Your choice", detail: `${anywhere.map(({ name }) => quoted(name)).join(", ")}. Nothing checks where the clicks and keys land.` } satisfies Row] : []),
  ];
  const hotkeyTroubles = troubles.filter(({ macro }) => macro.trigger.kind === "hotkey");
  const gamepadTroubles = troubles.filter(({ macro }) => macro.trigger.kind === "gamepadButton");
  const choose = (id: string) => ({ label: "Choose another", disabled: store.locked, run: () => { store.openMacro(id); store.requestPanel("trigger"); } });
  const scheduled = macros.filter(({ trigger }) => trigger.kind === "schedule");
  const rest: Row[] = mac ? [
    { title: "Look at the screen", state: screenAccess ? "ready" : "later", detail: screenAccess ? "Allowed." : "Turn it on under Screen Recording. Only checks need this, so it can wait.", actions: screenAccess ? [] : [{ label: "Ask for it", run: () => void askScreen(true) }] },
  ] : [
    ...(hotkeyTroubles.length ? hotkeyTroubles.map(({ macro, text }): Row => ({ title: `Shortcut of ${quoted(macro.name)}`, detail: text, state: "needs", actions: [choose(macro.id)] }))
      : [{ title: "Shortcuts", state: "ready", detail: macros.some(({ trigger }) => trigger.kind === "hotkey") ? "All of them work." : "No macro uses one yet." } satisfies Row]),
    ...(triggerHealth.error ? [{ title: "Starting by shortcut, button or clock", detail: `${triggerHealth.error}. Only the Start button works now.`, state: "needs", actions: [check] } satisfies Row] : []),
    { title: "Schedules", state: schedule?.paused && scheduled.length ? "needs" : "ready", actions: schedule?.paused ? [{ label: "Allow them again", run: () => void store.allowSchedules() }] : [],
      detail: schedule?.paused ? "Paused, because you pressed the stop keys." : scheduled.length ? `On while this app is open. ${scheduled.map((macro) => `${quoted(macro.name)} starts when ${triggerWords(macro.trigger, "you")}`).join(". ")}.` : "No macro uses the clock yet." },
    ...(gamepadTroubles.length ? gamepadTroubles.map(({ macro, text }): Row => ({ title: `Gamepad button of ${quoted(macro.name)}`, detail: text, state: "needs", actions: [choose(macro.id)] })) : [{
      title: "Gamepad", state: gamepad.availability === "available" ? "ready" : "none", tag: gamepad.availability === "available" ? undefined : gamepad.availability === "initializing" ? "Starting" : "Not working",
      detail: gamepad.error ? `${gamepad.error}.${gamepad.restartRequired ? " Start this app again to fix it." : ""}` : gamepad.devices.length ? `${gamepad.devices.map(({ name }) => name).join(", ")} ${gamepad.devices.length === 1 ? "is" : "are"} connected.` : "None is connected.",
    } satisfies Row]),
  ];
  const count = [...needed, ...windows, ...rest].filter((row) => row.state === "needs").length;
  return <Page from={from} title={state.hydrated ? needsWords(count) : "Is everything ready?"} intro={!state.hydrated ? "The app is still starting." : count ? "Fix these here. Each one says what it holds back." : "Nothing stops your macros from starting."}>
    <Rows title="Needed before anything starts" rows={needed} />
    <Rows title="Windows your macros use" rows={windows} />
    <Rows title="The rest" rows={rest} />
  </Page>;
}

export function FilesPage({ from, section }: { from: Screen; section?: string }) {
  const { state, store, library, theme, setTheme, openImport } = useApp();
  const [confirming, setConfirming] = useState(false);
  const { macros, inactive, fresh, removed, upgrade } = state;
  useEffect(() => { if (section) document.getElementById(section)?.scrollIntoView(); }, [section]);
  const row = (title: string, detail: string, action: string, run: () => void, disabled = false) => <DialogRow key={title} title={title} detail={detail}><button type="button" className="b" aria-label={`${action}: ${title}`} disabled={disabled} onClick={run}>{action}</button></DialogRow>;
  function exportAll(withTags: boolean) {
    const add = (selection: MacroBundleSelection, key: string): MacroBundleSelection => withTags ? { ...selection, metadata: library.getMetadata(key) } : selection;
    void store.exportAll([
      ...macros.filter(({ id }) => !fresh.has(id)).map(({ id }) => add({ macroId: id }, libraryEntryKey({ kind: "active", id }))),
      ...inactive.map(({ storageKey }) => add({ storageKey }, libraryEntryKey({ kind: "inactive", storageKey }))),
    ]);
  }
  const nothing = !macros.length && !inactive.length;
  return <Page from={from} title="Files and settings">
    <section><h2>Files</h2>
      {row("Bring macros in", "You see what is in the file first. Your own macros are never replaced.", "Import a file", openImport, store.locked)}
      {row("Save all macros", "One file with every step, check and picture. It can show parts of your screen.", "Export all", () => exportAll(false), store.locked || nothing)}
      {row("Save all with tags and favorites", "For moving to another computer of your own.", "Export with tags", () => exportAll(true), store.locked || nothing)}
      {row("Save the raw data", "Exactly as stored, with anything this version can’t read.", "Export raw data", () => void store.exportRaw())}
      {upgrade?.backupAvailable && row("Go back to the backup", "Made before your macros moved to the newer format.", "Restore", () => setConfirming(true), store.locked)}
    </section>
    <section id="removed"><h2>Recently removed</h2>
      <p className="mut">{removed.length ? "Kept for 30 days." : "Nothing here. Deleted macros and thrown-away recordings are kept for 30 days."}</p>
      {removed.map(({ id, kind, name, stepCount, removedAtMs }) => <DialogRow key={id} title={name} detail={`${kind === "recording" ? "Thrown-away recording, " : ""}${plural(stepCount, "step")}, removed ${new Date(removedAtMs).toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}`}>
        <button type="button" className="b" aria-label={`Bring it back: ${name}`} disabled={store.locked} onClick={() => void store.bringBack(id)}>Bring it back</button></DialogRow>)}
    </section>
    <section><h2>Look</h2><Chips<Theme> label="Colors" hideLabel value={theme} onChange={setTheme} choices={[{ value: "light", label: "Light" }, { value: "dark", label: "Dark" }, { value: "oled", label: "Black" }]} /></section>
    <section><h2>Safety</h2>{row("Is everything ready?", "Stop keys, windows, shortcuts and permissions.", "See the list", () => store.open({ name: "ready", from: { name: "files", from, section: undefined } }))}</section>
    {confirming && <Dialog title="Go back to the backup?" note="It was made before your macros moved to the newer format." onClose={() => setConfirming(false)}>
      <DialogRow title="Restore the backup" detail="The macros you have now go to Recently removed."><button type="button" className="b" onClick={() => { setConfirming(false); void store.restoreBackup(); }}>Restore</button></DialogRow>
    </Dialog>}
  </Page>;
}
