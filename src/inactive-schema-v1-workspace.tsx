import { useEffect, useState } from "react";
import { inspectInactiveSchemaV1 } from "./ipc";
import { IssueAlert } from "./issue-alert";
import { stepDetail, stepTitle, targetLabel } from "./macro-utils";
import { MacroPreviewPanel } from "./macro-preview-panel";
import type { InactiveSchemaV1MacroSummary, MacroProfile } from "./types";

/** Foreign Windows profiles are inspected only, never loaded into the active editor. */
export function InactiveSchemaV1Workspace({ summary, issue, disabled, onExport, onError, emergencyGeneration }: {
  summary: InactiveSchemaV1MacroSummary; issue: string | null; disabled: boolean;
  onExport: () => Promise<void>; onError: (error: unknown) => void;
  emergencyGeneration: number;
}) {
  const [profile, setProfile] = useState<MacroProfile | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let disposed = false;
    setProfile(null); setError("");
    void inspectInactiveSchemaV1(summary.storageKey).then((inspected) => {
      if (!disposed) setProfile(inspected);
    }).catch((failure) => { if (!disposed) setError(String(failure)); });
    return () => { disposed = true; };
  }, [summary.storageKey]);
  return <>
    <section className="main-panel" aria-labelledby="inactive-v1-heading">
      <div className="timeline-header">
        <div><span className="inactive-badge">Inactive schema v1 · windows</span><h2 id="inactive-v1-heading">{summary.name}</h2><p>{summary.reason}</p></div>
        <button className="secondary-button" disabled={disabled || !profile} onClick={() => void onExport().catch(onError)}>Export unchanged</button>
      </div>
      <p className="playback-help">Windows-native input is read-only on this host. Importing a bundle does not activate this profile, register its triggers, or authorize playback.</p>
      <IssueAlert issue={issue} />
      {error && <p className="field-error" role="alert">{error}</p>}
      <div className="timeline" tabIndex={0} aria-label="Read-only Windows timeline">
        {profile?.steps.map((step, index) => <div className="foreign-v1-step" key={step.id}><span>{index + 1}</span><div><strong>{stepTitle(step)}</strong><p>{stepDetail(step)} · {step.enabled ? "Enabled" : "Disabled"}</p></div></div>)}
        {!profile && !error && <p role="status">Loading read-only profile…</p>}
      </div>
    </section>
    <aside className="inspector" aria-label="Read-only Windows profile">
      <div className="inspector-heading"><h3>Read-only profile</h3></div>
      {profile && <MacroPreviewPanel macro={profile} resetToken={emergencyGeneration} />}
      {profile && <><p className="playback-help">{targetLabel(profile.target)}</p><label className="field"><span>Windows profile notes</span><textarea readOnly value={profile.notes} /></label></>}
    </aside>
  </>;
}
