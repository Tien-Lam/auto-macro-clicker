import { storedRecoveryDraft, type RecoveryEntry } from "../session-recovery";
import { useApp } from "./app-context";
import { plural, quoted } from "./words";
import { downloadFile } from "./workspace";

const KINDS: Record<RecoveryEntry["kind"], string> = {
  configuration: "its settings", timeline: "its steps", step: "one step", visual: "its checks", macos: "the whole macro",
};
const exportDraft = (entry: RecoveryEntry) => downloadFile(JSON.stringify(storedRecoveryDraft(entry.draft), null, 2), "recovered-change.json");

/** Changes that were not saved when the app ended, with one offer for each macro. */
export function RecoveryNotes() {
  const { recovery, state, store } = useApp();
  const groups = new Map<string, RecoveryEntry[]>();
  for (const entry of recovery.pending) groups.set(entry.sourceId, [...(groups.get(entry.sourceId) ?? []), entry]);
  const throwAway = (entries: RecoveryEntry[], name: string) => {
    entries.forEach(({ id }) => recovery.discard(id));
    store.say(`The unsaved change to ${quoted(name)} was thrown away.`, { label: "Undo", run: () => recovery.offerAgain(entries) });
  };
  /** The Mac macro of a change. Its checks are kept under its id, and the rest under its storage key. */
  const macMacro = ({ kind, sourceId, draft }: RecoveryEntry) => kind === "macos" ? state.inactive.find(({ storageKey }) => storageKey === sourceId)
    : kind === "visual" && draft.plan.key.platform === "macos" ? state.inactive.find(({ id, platform }) => id === sourceId && platform === "macos") : undefined;
  const bringBack = async (entries: RecoveryEntry[]) => {
    let back = false;
    for (const { id } of entries) back = await recovery.restore(id) || back;
    const inactive = macMacro(entries[0]);
    if (back && inactive) store.open({ name: "inactive", storageKey: inactive.storageKey });
  };
  const conflicts = [...recovery.active.values()].filter(({ conflict }) => conflict);
  return <>
    {recovery.warning && <p className="note" role="alert">{recovery.warning}</p>}
    {[...groups].map(([sourceId, entries]) => {
      const name = macMacro(entries[0])?.name ?? store.macro(sourceId)?.name ?? (entries.some(({ kind }) => kind === "visual") ? "A macro" : entries[0].label);
      return <section key={sourceId} className="note ok" aria-label={`Unsaved change to ${name}`}>
        <p><b>{plural(entries.length, "change")} to {quoted(name)} {entries.length === 1 ? "was" : "were"} not saved</b> ({entries.map(({ kind }) => KINDS[kind]).join(", ")}). The app was shut down in the middle. Bringing it back does not start anything.</p>
        <button type="button" className="b" disabled={store.locked} onClick={() => void bringBack(entries)}>Bring it back</button>
        <button type="button" className="q" onClick={() => throwAway(entries, name)}>Throw it away</button>
      </section>;
    })}
    {conflicts.map(({ entry, conflict }) => <section key={entry.id} className="note" role="alert">
      <p><b>A change to {quoted(entry.label)} can’t be put back.</b> {conflict} You can still save it to a file.</p>
      <button type="button" className="b" onClick={() => exportDraft(entry)}>Export it</button>
      <button type="button" className="q" onClick={() => throwAway([entry], entry.label)}>Throw it away</button>
    </section>)}
  </>;
}
