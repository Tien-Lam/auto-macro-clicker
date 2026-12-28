import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import {
  listen as tauriListen,
  type EventCallback,
  type UnlistenFn,
} from "@tauri-apps/api/event";
import type {
  CapabilityRequestKind,
  FinalCandidateGateState,
  FinalCandidateRecordingStatus,
  InactiveSchemaV2MacroSummary,
  InspectedSchemaV2MacroProfile,
  MacroImportInspection,
  MacroProfile,
  MacroVersion,
  RemovedMacro,
  RestoredMacro,
  RunProgress,
  SavedMacosMacro,
  SchemaV2PointerPosition,
  PlaybackStatus,
  PlatformCapabilitySnapshot,
  SchemaV2ImportSummary,
  TargetSelectionOutcome,
} from "./types";
import { parsePlatformCapabilitySnapshot } from "./capability-policy";
import type { MacroBundleImportResult, MacroBundlePreview, MacroBundleSelection } from "./macro-bundle";

type CommandArgs = Record<string, unknown> | undefined;
type ViteImportMeta = ImportMeta & { readonly env: { readonly DEV: boolean } };

export function exportMacroBundle(selections: MacroBundleSelection[]): Promise<string> {
  return invoke("export_macro_bundle", { selections });
}
export function previewMacroBundle(raw: string): Promise<MacroBundlePreview> {
  return invoke("preview_macro_bundle", { raw });
}
export function importMacroBundle(raw: string, selectedEntryIds: string[], expectedDigest: string, expectedEmergencyGeneration: number): Promise<MacroBundleImportResult> {
  return invoke("import_macro_bundle", { raw, selectedEntryIds, expectedDigest, expectedEmergencyGeneration });
}

function shouldUseBrowserMock(): boolean {
  return (import.meta as ViteImportMeta).env.DEV && !("__TAURI_INTERNALS__" in window);
}

export async function invoke<T>(command: string, args?: CommandArgs): Promise<T> {
  if (shouldUseBrowserMock()) {
    const mock = await import("./ipc.mock");
    return mock.invoke<T>(command, args);
  }

  return tauriInvoke<T>(command, args);
}

export async function listen<T>(
  event: string,
  callback: EventCallback<T>,
): Promise<UnlistenFn> {
  if (shouldUseBrowserMock()) {
    const mock = await import("./ipc.mock");
    return mock.listen(event, callback);
  }

  return tauriListen(event, callback);
}

export function listInactiveSchemaV2(): Promise<InactiveSchemaV2MacroSummary[]> {
  return invoke("list_inactive_schema_v2");
}

export function listInactiveSchemaV1(): Promise<import("./types").InactiveSchemaV1MacroSummary[]> {
  return invoke("list_inactive_schema_v1");
}

export function exportInactiveSchemaV1(storageKey: string): Promise<string> {
  return invoke("export_inactive_schema_v1", { storageKey });
}

export function inspectInactiveSchemaV1(storageKey: string): Promise<import("./types").MacroProfile> {
  return invoke("inspect_inactive_schema_v1", { storageKey });
}

export function importSchemaV2(raw: string): Promise<SchemaV2ImportSummary> {
  return invoke("import_schema_v2", { raw });
}

export function saveMacosMacro(
  storageKey: string,
  macroProfile: InspectedSchemaV2MacroProfile,
): Promise<SavedMacosMacro> {
  return invoke("save_macos_macro", { storageKey, macroProfile });
}

/** Where the pointer is now, with the screens as they are arranged now. */
export function finalCandidateMacosPointerPosition(): Promise<SchemaV2PointerPosition> {
  return invoke("final_candidate_macos_pointer_position");
}

export function deleteMacosMacro(storageKey: string): Promise<{ removed: boolean; warning: string | null }> {
  return invoke("delete_macos_macro", { storageKey });
}

export function exportInactiveSchemaV2(storageKey: string): Promise<string> {
  return invoke("export_inactive_schema_v2", { storageKey });
}

export function inspectInactiveSchemaV2(
  storageKey: string,
): Promise<InspectedSchemaV2MacroProfile> {
  return invoke("inspect_inactive_schema_v2", { storageKey });
}

export function inspectMacroImport(raw: string): Promise<MacroImportInspection> {
  return invoke("inspect_macro_import", { raw });
}

export interface MacroImportEntry {
  name: string;
  raw: string;
  /** Holds schema v1 data this version would have to drop. */
  unreadable: boolean;
}

export interface DeleteMacroResult {
  removed: boolean;
  warning: string | null;
}

/** Saves steps and their checks as one change. */
export function saveMacroWithConditions(macroProfile: MacroProfile, plan: unknown): Promise<MacroProfile> {
  return invoke("save_macro_with_conditions", { macroProfile, plan });
}

export function listRemovedMacros(): Promise<RemovedMacro[]> {
  return invoke("list_removed_macros");
}

export function restoreRemovedMacro(id: string): Promise<RestoredMacro> {
  return invoke("restore_removed_macro", { id });
}

export function listMacroVersions(macroId: string): Promise<MacroVersion[]> {
  return invoke("list_macro_versions", { macroId });
}

export function restoreMacroVersion(macroId: string, versionId: string): Promise<MacroProfile> {
  return invoke("restore_macro_version", { macroId, versionId });
}

export function getPlaybackProgress(): Promise<RunProgress> {
  return invoke("playback_progress");
}

/** Brings the chosen window to the front, so that a waiting run goes on. */
export function carryOnMacro(): Promise<PlaybackStatus> {
  return invoke("carry_on_macro");
}

/** Split an "Export all" list into its entries without re-encoding them. */
export function splitMacroImport(raw: string): Promise<MacroImportEntry[]> {
  return invoke("split_macro_import", { raw });
}

export async function getPlatformCapabilities(
  fallbackRevision = 0,
): Promise<PlatformCapabilitySnapshot> {
  return parsePlatformCapabilitySnapshot(
    await invoke<unknown>("platform_capabilities"),
    fallbackRevision,
  );
}

export async function retryInputCleanup(
  fallbackRevision = 0,
): Promise<PlatformCapabilitySnapshot> {
  return parsePlatformCapabilitySnapshot(
    await invoke<unknown>("retry_input_cleanup"),
    fallbackRevision,
  );
}

export async function requestPlatformCapability(
  capability: CapabilityRequestKind,
  fallbackRevision = 0,
): Promise<PlatformCapabilitySnapshot> {
  return parsePlatformCapabilitySnapshot(
    await invoke<unknown>("request_platform_capability", { capability }),
    fallbackRevision,
  );
}

export function openPlatformCapabilitySettings(
  capability: CapabilityRequestKind,
): Promise<void> {
  return invoke("open_platform_capability_settings", { capability });
}

export function selectMacosTarget(
  discoveryTargetId: string,
): Promise<TargetSelectionOutcome> {
  return invoke("select_macos_target", { discoveryTargetId });
}

export function reportRendererReady(): Promise<void> {
  return invoke("report_renderer_ready");
}

/** Closes the window for good, after `app:closing`. */
export function finishClosing(): Promise<void> {
  return invoke("finish_closing");
}

export function getFinalCandidateGateState(): Promise<FinalCandidateGateState> {
  return invoke("final_candidate_gate_state");
}

export function playFinalCandidateMacosProfile(
  macroProfile: InspectedSchemaV2MacroProfile,
  expectedEmergencyGeneration: number,
): Promise<PlaybackStatus> {
  return invoke("final_candidate_play_macos_profile", {
    macroProfile,
    expectedEmergencyGeneration,
  });
}

export function startFinalCandidateMacosRecording(
  macroProfile: InspectedSchemaV2MacroProfile,
  expectedEmergencyGeneration: number,
): Promise<FinalCandidateRecordingStatus> {
  return invoke("final_candidate_start_macos_recording", {
    macroProfile,
    expectedEmergencyGeneration,
  });
}

export function finishFinalCandidateMacosRecording(
  expectedEmergencyGeneration: number,
  expectedRecordingSessionId: string,
): Promise<FinalCandidateRecordingStatus> {
  return invoke("final_candidate_finish_macos_recording", {
    expectedEmergencyGeneration,
    expectedRecordingSessionId,
  });
}

export function discardFinalCandidateMacosRecording(): Promise<FinalCandidateRecordingStatus> {
  return invoke("final_candidate_discard_macos_recording");
}

export function getFinalCandidateMacosRecordingStatus(): Promise<FinalCandidateRecordingStatus> {
  return invoke("final_candidate_macos_recording_status");
}
