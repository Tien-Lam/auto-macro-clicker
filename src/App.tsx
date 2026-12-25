import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { AppContext, type AppValue, type Theme } from "./app/app-context";
import { Home } from "./app/home";
import { ImportDialog } from "./app/import-dialog";
import { MacroPage } from "./app/macro-page";
import { MacRoom } from "./app/mac-room";
import { FilesPage, ReadyPage } from "./app/pages";
import { RunStrip } from "./app/run-strip";
import { ViewPage } from "./app/view-page";
import { Workspace } from "./app/workspace";
import { reportRendererReady } from "./ipc";
import { useLibraryOrganization } from "./library-organization";
import { SessionRecoveryProvider, useSessionRecovery } from "./session-recovery-provider";
import { VisualConditionsDraftProvider } from "./visual-condition-drafts";

const THEME_KEY = "auto-macro-clicker-theme";

function storedTheme(): Theme {
  try {
    const theme = window.localStorage.getItem(THEME_KEY);
    return theme === "dark" || theme === "oled" ? theme : "light";
  } catch { return "light"; }
}

export default function App() {
  return <SessionRecoveryProvider><VisualConditionsDraftProvider><Shell /></VisualConditionsDraftProvider></SessionRecoveryProvider>;
}

function Shell() {
  const [store] = useState(() => new Workspace());
  const state = useSyncExternalStore(store.subscribe, store.getState);
  const recovery = useSessionRecovery();
  const library = useLibraryOrganization();
  const [theme, setTheme] = useState(storedTheme);
  const [importing, setImporting] = useState(false);
  const { hydrated, screen, error, toast } = state;

  useEffect(() => store.connect(), [store]);
  useEffect(() => { store.useRecovery(recovery); }, [store, recovery, recovery.active]);
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    try { window.localStorage.setItem(THEME_KEY, theme); } catch { /* The choice lasts until the app closes. */ }
  }, [theme]);
  const reported = useRef(false);
  useEffect(() => {
    if (!hydrated || reported.current) return;
    const frame = window.requestAnimationFrame(() => {
      reported.current = true;
      void reportRendererReady().catch(store.fail);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [hydrated, store]);

  // Undo works on the whole macro, except while a text field has its own.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const { target } = event;
      const typing = target instanceof HTMLTextAreaElement || (target instanceof HTMLInputElement && !target.readOnly && target.type !== "checkbox" && target.type !== "color") || document.querySelector("[aria-modal]");
      if (event.key.toLowerCase() !== "z" || !(event.ctrlKey || event.metaKey) || event.altKey || typing || store.state.screen.name !== "macro") return;
      event.preventDefault();
      if (event.shiftKey) store.redo(store.state.screen.id); else store.undo(store.state.screen.id);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [store]);

  const mac = state.capabilities.platform === "macos";
  const openImport = useCallback(() => setImporting(true), []);
  const value = useMemo((): AppValue => ({ state, store, library, recovery, theme, setTheme, mac, openImport }), [state, store, library, recovery, theme, mac, openImport]);

  let page;
  if (screen.name === "macro") {
    const macro = store.macro(screen.id);
    page = macro ? <MacroPage key={macro.id} macro={macro} /> : <Home />;
  } else if (screen.name === "inactive") {
    const macro = state.inactive.find(({ storageKey }) => storageKey === screen.storageKey);
    page = !macro ? <Home /> : mac && macro.schemaVersion === 2 && macro.platform === "macos" ? <MacRoom key={macro.id} macro={macro} /> : <ViewPage key={macro.storageKey} macro={macro} />;
  } else if (screen.name === "ready") page = <ReadyPage from={screen.from} />;
  else if (screen.name === "files") page = <FilesPage from={screen.from} section={screen.section} />;
  else page = <Home />;

  return <AppContext.Provider value={value}><div className="app" data-ready={hydrated || undefined}>
    {error && <div className="alarm" role="alert"><p>{error}</p><button type="button" className="b" onClick={() => store.closeError()}>Close</button></div>}
    {page}
    <RunStrip />
    {importing && <ImportDialog onClose={() => setImporting(false)} />}
    {toast && <div className="toast" role="status"><span>{toast.text}</span>{toast.action && <button type="button" onClick={() => { store.closeToast(); toast.action!.run(); }}>{toast.action.label}</button>}</div>}
  </div></AppContext.Provider>;
}
