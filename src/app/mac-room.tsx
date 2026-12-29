import { useCallback, useState } from "react";
import { InactiveSchemaV2Workspace } from "../inactive-schema-v2-workspace";
import { libraryEntryKey } from "../library-organization";
import type { InactiveSchemaV2MacroSummary } from "../types";
import { useApp } from "./app-context";
import { Icon } from "./ui";
import { downloadFile, fileName } from "./workspace";
import "../mac-workspace.css";

/** The editor of macros made on a Mac, on a Mac. */
export function MacRoom({ macro }: { macro: InactiveSchemaV2MacroSummary }) {
  const { state, store, library } = useApp();
  const [recording, setRecording] = useState(false);
  const say = useCallback((text: string) => store.say(text), [store]);
  return <div className="scr mac">
    <header className="mh"><button type="button" className="b" disabled={recording} onClick={() => store.open({ name: "home" })}><Icon name="back" />Your macros</button><h1 className="name">{macro.name}</h1>
      <button type="button" className="q" onClick={() => store.open({ name: "ready", from: state.screen })}>Is everything ready?</button></header>
    <div className="mac-room">
      <InactiveSchemaV2Workspace
        externalBusy={state.busy} issue={null} summary={macro} targets={state.targets ?? []} capabilities={state.capabilities} playback={state.playback}
        finalCandidateGate={state.candidateGate} emergencyGeneration={state.emergency.generation} pendingCapabilityRequests={state.pendingCapabilities}
        onCandidateRecordingBlockedChange={setRecording} onRefreshTargets={async () => { const error = await store.refreshTargets(true); if (error) throw error; }} onStopPlayback={() => store.stop()}
        onExportUnchanged={() => store.exportInactive(macro)}
        onExportDraft={(profile) => { downloadFile(JSON.stringify(profile, null, 2), fileName(profile.name, "macro")); store.say("Saved to a file."); }}
        onSaved={(previousKey, summary) => { store.macosMacroSaved(previousKey, summary); library.moveMetadata(libraryEntryKey({ kind: "inactive", storageKey: previousKey }), libraryEntryKey({ kind: "inactive", storageKey: summary.storageKey })); }}
        onDelete={async () => { await store.removeMacosMacro(macro); }}
        onRetryNativeStatus={() => void store.checkNative()} onRequestCapability={store.requestCapability} onOpenCapabilitySettings={store.openCapabilitySettings}
        onBegin={() => store.closeError()} onStatus={say} onError={store.fail} />
    </div>
  </div>;
}
