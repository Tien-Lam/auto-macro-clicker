import { useEffect, useState } from "react";
import { inspectInactiveSchemaV1, inspectInactiveSchemaV2 } from "../ipc";
import { schemaV2StepPresentation } from "../platform-ux";
import type { InspectedSchemaV2MacroProfile, MacroProfile, SchemaV2InputStep } from "../types";
import { WindowedRows } from "../windowed-rows";
import { useApp } from "./app-context";
import { Icon, PageTitle, TextArea } from "./ui";
import { plural, quoted, shortTime, stepName, stepPlace, targetWords } from "./words";
import { errorText, type InactiveMacro } from "./workspace";

interface ViewedStep { id: string; number: number; title: string; detail: string; delayMs: number; enabled: boolean }
interface Viewed { steps: ViewedStep[]; window: string; notes: string }

function viewed(profile: MacroProfile | InspectedSchemaV2MacroProfile): Viewed {
  const base = { notes: profile.notes };
  const common = ({ id, delayMs, enabled }: { id: string; delayMs: number; enabled: boolean }, index: number) => ({ id, delayMs, enabled, number: index + 1 });
  if (!("platform" in profile)) return { ...base, window: targetWords(profile.target), steps: profile.steps.map((step, index) => ({ ...common(step, index), title: stepName(step), detail: stepPlace(step, profile.playback) })) };
  return { ...base, window: "title" in profile.target && profile.target.title ? quoted(profile.target.title) : profile.target.kind === "global" ? "whichever window is in front" : "one window", steps: profile.steps.map((step, index) => ({ ...common(step, index), ...pick(schemaV2StepPresentation(step as SchemaV2InputStep, profile.platform)) })) };
}
const pick = ({ title, detail }: { title: string; detail: string }) => ({ title, detail });

/** A macro that this computer cannot run. It is kept unchanged, to look at and to export. */
export function ViewPage({ macro }: { macro: InactiveMacro }) {
  const { store, state } = useApp();
  const [content, setContent] = useState<Viewed | null>(null);
  const [error, setError] = useState("");
  const { storageKey, schemaVersion } = macro;
  useEffect(() => {
    let live = true;
    setContent(null);
    setError("");
    (schemaVersion === 1 ? inspectInactiveSchemaV1(storageKey) : inspectInactiveSchemaV2(storageKey))
      .then((profile) => { if (live) setContent(viewed(profile)); }, (reason) => { if (live) setError(errorText(reason)); });
    return () => { live = false; };
  }, [storageKey, schemaVersion]);
  const origin = macro.platform === "macos" ? "on a Mac" : state.capabilities.platform === "windows" ? "with another version" : "on Windows";
  return <div className="scr">
    <header className="top"><button type="button" className="b" onClick={() => store.open({ name: "home" })}><Icon name="back" />Your macros</button></header>
    <main className="page" id="page"><div className="col">
      <div><PageTitle>{macro.name}</PageTitle><p className="intro">This macro was made {origin}. You can look at its steps and export it, but not change or start it here.</p></div>
      <div className="r"><button type="button" className="b" onClick={() => void store.exportInactive(macro)}>Export it, unchanged</button></div>
      {error && <p className="note" role="alert">{error}</p>}
      {!content && !error && <p role="status">Opening it.</p>}
      {content && <>
        <p>{plural(content.steps.length, "step")} in {content.window}.</p>
        <ol className="lst" aria-label={`Steps of ${quoted(macro.name)}`}><WindowedRows items={content.steps} scrollRootSelector="#page" renderRow={(step) =>
          <li key={step.id} className={`it seen${step.enabled ? "" : " off"}`}><span className="num">{step.number}</span><span className="tx"><b>{step.title}</b>{step.detail && <small>{step.detail}</small>}</span>{step.delayMs > 0 && <span className="aft">after {shortTime(step.delayMs)}</span>}{!step.enabled && <span className="tag">Off</span>}</li>} /></ol>
        {content.notes && <TextArea label="Notes" value={content.notes} disabled onChange={() => {}} />}
      </>}
    </div></main>
  </div>;
}
