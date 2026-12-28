import {
  failClosedPlatformCapabilities, parsePlatformCapabilitySnapshot,
} from "../capability-policy";
import { openCapabilitySettingsRemediation } from "../capability-remediation";
import { loopProblem } from "../flow-steps";
import * as ipc from "../ipc";
import { newMacClicker } from "../mac-clicker";
import { classifyImportedMacroJson, createEmptyMacosMacro, createEmptyMacro, validateInputStep } from "../macro-utils";
import type { MacroBundleImportResult, MacroBundleSelection } from "../macro-bundle";
import { runSettingsError } from "../run-settings";
import { editorConfiguration, recoverableConfiguration, recoverySourceRevision, type ActiveRecovery, type RecoveryEntry } from "../session-recovery";
import type {
  CapabilityRequestKind, EmergencyStopHotkeyStatus, EmergencyStopStatus, FinalCandidateGateState, GamepadStatus, HotkeyRegistrationStatus,
  InactiveSchemaV1MacroSummary, InactiveSchemaV2MacroSummary, InputStep, MacroProfile, PlatformCapabilitySnapshot,
  PlatformSafetyStopStatus, PlaybackStatus, RecordingEdit, RecordingEvent, RecordingStatus, RemovedMacro, RunEnded, RunProgress,
  ScheduleStatus, SchemaV2RestoreResult, SchemaV2UpgradeStatus, TargetSpec, TargetWindow, TriggerFired, TriggerHealthStatus, TriggerSpec,
} from "../types";
import { parseVisualPlan, storedVisualPlan, type VisualPlan } from "../visual-conditions";
import type { ImportPreview } from "./imports";
import { plural, quoted, sessionChange } from "./words";

/**
 * Everything the app knows and does, without React. Changes to a macro are kept
 * in memory at once, protected against a crash, and saved a moment later.
 */

const SAVE_DELAY_MS = 400;
const PROTECT_DELAY_MS = 120;
/** Storing a protected change takes a moment. The engine closes the window after 2 seconds in any case. */
const PROTECT_BEFORE_CLOSING_MS = 200;
const RECORDED_STEPS_BATCH_MS = 50;
const PROGRESS_INTERVAL_MS = 200;
const HISTORY_LIMIT = 100;
/** Typing in one field within this time is one change to undo. */
const MERGE_WINDOW_MS = 1_500;
const MAX_EARLY_STEPS = 10_000;

export type InactiveMacro = InactiveSchemaV1MacroSummary | InactiveSchemaV2MacroSummary;
export interface FlowPlace { stepId: string; part: "step" | "check" }
export type Screen =
  | { name: "home" } | { name: "macro"; id: string; show?: FlowPlace | null } | { name: "inactive"; storageKey: string }
  | { name: "ready"; from: Screen } | { name: "files"; from: Screen; section?: string };

/** What undo brings back. The parts are never changed in place, so a snapshot costs almost nothing. */
interface Snapshot { name: string; target: TargetSpec; trigger: TriggerSpec; playback: MacroProfile["playback"]; steps: InputStep[]; plan: VisualPlan | null }
interface HistoryItem { snapshot: Snapshot; label: string | null; mergeKey: string | null; at: number }
export interface MacroHistory { past: readonly HistoryItem[]; future: readonly HistoryItem[] }

export interface SaveStatus { state: "saved" | "waiting" | "invalid" | "failed"; reason: string | null }
export interface RecordingState {
  macroId: string;
  sessionId: string | null;
  edit: RecordingEdit;
  steps: InputStep[];
  /** The macro was made for this recording and goes away if nothing is kept. */
  isNew: boolean;
  /** Why it stopped by itself. What was recorded waits to be kept or thrown away. */
  interrupted: string | null;
  pending: boolean;
}
export interface Toast { text: string; action?: { label: string; run: () => void } }
export interface LastRun extends RunEnded { name: string }

export interface WorkspaceState {
  hydrated: boolean;
  screen: Screen;
  macros: MacroProfile[];
  /** Macros that are kept only once they are changed or started. */
  fresh: ReadonlySet<string>;
  plans: ReadonlyMap<string, VisualPlan>;
  planErrors: ReadonlyMap<string, string>;
  histories: ReadonlyMap<string, MacroHistory>;
  saves: ReadonlyMap<string, SaveStatus>;
  inactive: InactiveMacro[];
  /** Null while the open windows are not known. */
  targets: TargetWindow[] | null;
  gamepad: GamepadStatus;
  hotkeys: HotkeyRegistrationStatus[];
  triggerHealth: TriggerHealthStatus;
  schedule: ScheduleStatus | null;
  capabilities: PlatformCapabilitySnapshot;
  pendingCapabilities: ReadonlySet<CapabilityRequestKind>;
  checkingNative: boolean;
  emergency: EmergencyStopHotkeyStatus;
  playback: PlaybackStatus;
  startPending: boolean;
  progress: RunProgress | null;
  lastRun: LastRun | null;
  recording: RecordingState | null;
  removed: RemovedMacro[];
  /** Copied steps, for this macro or another one. */
  clipboard: readonly InputStep[];
  /** Goes up when a macro may have got another earlier version. */
  versionsRevision: number;
  upgrade: SchemaV2UpgradeStatus | null;
  candidateGate: FinalCandidateGateState;
  /** Work that must finish before anything else changes. */
  busy: boolean;
  /** Recovered changes wait for the user to choose the window again. */
  targetRequired: ReadonlySet<string>;
  /** A part of the macro page that something else asks to open. */
  panelRequest: "window" | "trigger" | null;
  error: string | null;
  toast: Toast | null;
}

interface RecoverySession {
  active: ReadonlyMap<string, ActiveRecovery>;
  capture: (entry: RecoveryEntry) => void;
  remove: (id: string) => void;
  discard: (id: string) => void;
}
export type MacroChange = Partial<Omit<Snapshot, "plan">> & { plan?: VisualPlan };

export const errorText = (error: unknown): string => error instanceof Error ? error.message : String(error);
export const emptyPlan = (macroId: string): VisualPlan => ({ schemaVersion: 2, key: { platform: "windows", macroId }, rules: [] });

export function downloadFile(raw: string, name: string): void {
  const url = URL.createObjectURL(new Blob([raw], { type: "application/json" }));
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = name;
  document.body.append(anchor);
  anchor.click();
  anchor.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 0);
}
export const fileName = (name: string, kind: string) => `${name.replace(/[^a-z0-9]+/gi, "-").toLowerCase()}.${kind}.json`;

function mergeSteps(...groups: readonly (readonly InputStep[])[]): InputStep[] {
  return [...new Map(groups.flat().map((step) => [step.id, step])).values()];
}
const without = <Key, Value>(map: ReadonlyMap<Key, Value>, key: Key) => new Map([...map].filter(([item]) => item !== key));
const withEntry = <Key, Value>(map: ReadonlyMap<Key, Value>, key: Key, value: Value) => new Map(map).set(key, value);
const isInactiveRecordingError = (error: unknown) => /recording is not active/i.test(errorText(error));

const initialState: WorkspaceState = {
  hydrated: false, screen: { name: "home" }, macros: [], fresh: new Set(), plans: new Map(), planErrors: new Map(), histories: new Map(), saves: new Map(),
  inactive: [], targets: null,
  gamepad: { revision: 0, availability: "initializing", error: null, restartRequired: false, devices: [], registrations: [] },
  hotkeys: [], triggerHealth: { revision: 0, dispatchEnabled: false, error: "not loaded" }, schedule: null,
  capabilities: failClosedPlatformCapabilities("The app is still starting."), pendingCapabilities: new Set(), checkingNative: false,
  emergency: { hotkey: "Ctrl+Alt+Esc", generation: 0, registered: false, error: "not loaded" },
  playback: { state: "idle", macroId: null }, startPending: false, progress: null, lastRun: null, recording: null,
  removed: [], clipboard: [], versionsRevision: 0, upgrade: null,
  candidateGate: { enabled: false, gate: "final-candidate-disabled", nativeRecording: false, selectedWindowPlayback: false, globalPlayback: false, storageActivation: false },
  busy: false, targetRequired: new Set(), panelRequest: null, error: null, toast: null,
};

export class Workspace {
  private current = initialState;
  private readonly listeners = new Set<() => void>();
  /** What is on disk. */
  private readonly stored = new Map<string, { macro: MacroProfile; plan: VisualPlan | null }>();
  private readonly saveTimers = new Map<string, number>();
  private readonly protectTimers = new Map<string, number>();
  private saveQueue: Promise<unknown> = Promise.resolve();
  private toastTimer = 0;
  private progressTimer = 0;
  private session = 0;
  private loadRevision = 0;
  private playbackVersion = 0;
  private startVersion = 0;
  private recordingVersion = 0;
  private emergencyVersion = 0;
  private generation = 0;
  private readonly requestedCapabilities = new Set<CapabilityRequestKind>();
  private stepQueue: InputStep[] = [];
  private stepTimer = 0;
  private readonly earlySteps = new Map<string, InputStep[]>();
  private readonly appliedRecovery = new Set<string>();
  private recovery: RecoverySession | null = null;

  get state(): WorkspaceState { return this.current; }
  readonly getState = (): WorkspaceState => this.current;
  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  private set(change: Partial<WorkspaceState>): void {
    this.current = { ...this.current, ...change };
    for (const listener of this.listeners) listener();
  }

  // ---- messages

  say(text: string, action?: Toast["action"]): void {
    window.clearTimeout(this.toastTimer);
    this.set({ toast: { text, action } });
    this.toastTimer = window.setTimeout(() => this.set({ toast: null }), action ? 12_000 : 6_000);
  }
  closeToast(): void {
    window.clearTimeout(this.toastTimer);
    this.set({ toast: null });
  }
  readonly fail = (error: unknown): void => this.set({ error: errorText(error) });
  closeError(): void { this.set({ error: null }); }
  private async guarded(action: () => Promise<void>): Promise<void> {
    try { await action(); } catch (error) { this.fail(error); }
  }
  /** Runs one operation that nothing else may interrupt. */
  private async exclusive<T>(action: () => Promise<T>): Promise<T> {
    if (this.current.busy) throw new Error("Another change is still being finished. Try again in a moment.");
    this.set({ busy: true });
    try { return await action(); } finally { this.set({ busy: false }); }
  }

  // ---- looking around

  open(screen: Screen): void {
    const previous = this.current.screen;
    const { playback, fresh, macros } = this.current;
    if (previous.name === "macro" && (screen.name !== "macro" || screen.id !== previous.id)) {
      void this.flush(previous.id);
      const keeps = screen.name === "ready" || screen.name === "files" || playback.macroId === previous.id;
      if (fresh.has(previous.id) && !keeps) this.set({ macros: macros.filter(({ id }) => id !== previous.id), fresh: new Set([...fresh].filter((id) => id !== previous.id)) });
    }
    this.set({ screen });
    if (screen.name === "macro") {
      void this.loadPlan(screen.id);
      void this.refreshTargets(true);
    }
    if (screen.name === "ready" || screen.name === "home") void this.refreshTargets(true);
  }
  openMacro(id: string, show: FlowPlace | null = null): void { this.open({ name: "macro", id, show }); }
  requestPanel(panel: WorkspaceState["panelRequest"]): void { this.set({ panelRequest: panel }); }
  macro(id: string | null | undefined): MacroProfile | null {
    return this.current.macros.find((macro) => macro.id === id) ?? null;
  }
  /** Changes wait while anything runs, records or loads. */
  get locked(): boolean {
    const { hydrated, busy, recording, startPending, playback } = this.current;
    return !hydrated || busy || recording !== null || startPending || playback.state !== "idle";
  }
  freeName(name: string): string {
    const used = new Set([...this.current.macros, ...this.current.inactive].map((macro) => macro.name));
    let next = name;
    for (let count = 2; used.has(next); count += 1) next = `${name} ${count}`;
    return next;
  }

  /** Returns why the windows could not be listed, or null. */
  async refreshTargets(quiet = false): Promise<unknown> {
    try {
      const targets = await ipc.invoke<TargetWindow[]>("list_targets");
      this.set({ targets });
      if (!quiet) this.say(`Found ${plural(targets.length, "open window")}.`);
      return null;
    } catch (error) {
      this.set({ targets: null });
      if (!quiet) this.fail(error);
      return error;
    }
  }

  async loadPlan(id: string): Promise<VisualPlan | null> {
    const loaded = this.current.plans.get(id);
    if (loaded) return loaded;
    try {
      const plan = parseVisualPlan(await ipc.invoke("get_visual_conditions", { key: { platform: "windows", macroId: id } }));
      if (plan.key.platform !== "windows" || plan.key.macroId !== id) throw new Error("The checks of this macro belong to another one.");
      const raced = this.current.plans.get(id);
      if (raced) return raced;
      const source = this.stored.get(id);
      if (source) source.plan = plan;
      this.set({ plans: withEntry(this.current.plans, id, plan), planErrors: without(this.current.planErrors, id) });
      return plan;
    } catch (error) {
      this.set({ planErrors: withEntry(this.current.planErrors, id, errorText(error)) });
      return null;
    }
  }

  // ---- changing a macro

  private snapshot(macro: MacroProfile): Snapshot {
    const { name, target, trigger, playback, steps } = macro;
    return { name, target, trigger, playback, steps, plan: this.current.plans.get(macro.id) ?? null };
  }
  private replace(macro: MacroProfile, plan?: VisualPlan | null): void {
    const { macros, plans } = this.current;
    this.set({
      macros: macros.some(({ id }) => id === macro.id) ? macros.map((item) => item.id === macro.id ? macro : item) : [macro, ...macros],
      ...(plan ? { plans: withEntry(plans, macro.id, plan) } : {}),
    });
  }
  private remember(macro: MacroProfile, label: string | null, mergeKey: string | null = null): void {
    const history = this.current.histories.get(macro.id) ?? { past: [], future: [] };
    const last = history.past[history.past.length - 1];
    const now = Date.now();
    const merges = mergeKey !== null && last?.mergeKey === mergeKey && now - last.at < MERGE_WINDOW_MS;
    const past = merges ? [...history.past.slice(0, -1), { ...last, at: now }]
      : [...history.past.slice(1 - HISTORY_LIMIT), { snapshot: this.snapshot(macro), label, mergeKey, at: now }];
    this.set({ histories: withEntry(this.current.histories, macro.id, { past, future: [] }) });
  }

  /**
   * Changes a macro. A label is told to the user with an Undo button. A merge key
   * joins changes that follow each other quickly, such as typed letters.
   */
  edit(id: string, change: MacroChange, { label = null, mergeKey = null }: { label?: string | null; mergeKey?: string | null } = {}): boolean {
    const macro = this.macro(id);
    if (!macro || this.locked) return false;
    this.remember(macro, label, mergeKey);
    this.apply(macro, change);
    if (label) this.say(`${label}.`, { label: "Undo", run: () => this.undo(id) });
    return true;
  }
  private apply(macro: MacroProfile, { plan, ...change }: MacroChange & { notes?: string }): void {
    const { fresh, lastRun, targetRequired } = this.current;
    this.replace({ ...macro, ...change, updatedAt: new Date().toISOString() }, plan);
    this.set({
      fresh: fresh.has(macro.id) ? new Set([...fresh].filter((id) => id !== macro.id)) : fresh,
      ...(lastRun?.progress.macroId === macro.id && (change.steps || change.playback || plan) ? { lastRun: null } : {}),
      ...(change.target && targetRequired.has(macro.id) ? { targetRequired: new Set([...targetRequired].filter((id) => id !== macro.id)) } : {}),
    });
    this.changed(macro.id);
  }
  /** Notes are saved like everything else, but undo is for what the macro does. */
  setNotes(id: string, notes: string): void {
    const macro = this.macro(id);
    if (macro && !this.locked) this.apply(macro, { notes });
  }

  undo(id: string): void { this.travel(id, "past", "future"); }
  redo(id: string): void { this.travel(id, "future", "past"); }
  private travel(id: string, from: keyof MacroHistory, to: keyof MacroHistory): void {
    const macro = this.macro(id);
    const history = this.current.histories.get(id);
    const item = history?.[from][history[from].length - 1];
    if (!macro || !history || !item || this.locked) return;
    const { plan, ...change } = item.snapshot;
    // Another macro can have taken the shortcut in the meantime.
    if (this.triggerOwner(id, change.trigger)) change.trigger = { kind: "manual" };
    const histories = withEntry(this.current.histories, id, {
      ...history, [from]: history[from].slice(0, -1), [to]: [...history[to], { snapshot: this.snapshot(macro), label: item.label, mergeKey: null, at: 0 }],
    });
    this.closeToast();
    this.apply(macro, { ...change, ...(plan ? { plan } : {}) });
    this.set({ histories });
  }

  /** The other macro that already starts with this shortcut or button. */
  triggerOwner(id: string, trigger: TriggerSpec): MacroProfile | null {
    const same = (other: TriggerSpec) =>
      (trigger.kind === "hotkey" && other.kind === "hotkey" && other.combo.toLowerCase() === trigger.combo.toLowerCase()) ||
      (trigger.kind === "gamepadButton" && other.kind === "gamepadButton" && other.button === trigger.button && (!other.device || !trigger.device || other.device === trigger.device));
    return this.current.macros.find((macro) => macro.id !== id && same(macro.trigger)) ?? null;
  }

  /** Turns on what starts a macro. Returns what went wrong, and then the old start stays. */
  async turnOnTrigger(id: string, trigger: TriggerSpec, target?: TargetSpec): Promise<string | null> {
    const before = this.macro(id);
    if (!before || !this.edit(id, { trigger, ...(target ? { target } : {}) })) return "Changes wait until the run or recording ends.";
    let reason: string | null = null;
    if (!await this.flush(id)) reason = this.current.saves.get(id)?.reason ?? "It could not be saved.";
    else if (trigger.kind === "hotkey") {
      // It is saved even when Windows refuses the keys, and then it would look as if it were on.
      const hotkeys = await ipc.invoke<HotkeyRegistrationStatus[]>("list_hotkey_statuses").catch(() => this.current.hotkeys);
      this.set({ hotkeys });
      if (hotkeys.some(({ macroId, registered }) => macroId === id && !registered)) reason = `${trigger.combo} doesn’t work, because Windows or another app has it. Pick another one.`;
    }
    if (!reason) return null;
    const macro = this.macro(id);
    const history = this.current.histories.get(id);
    if (macro && history) {
      this.set({ histories: withEntry(this.current.histories, id, { ...history, past: history.past.slice(0, -1) }) });
      this.apply(macro, { trigger: before.trigger, target: before.target });
      await this.flush(id);
    }
    return reason;
  }

  // ---- saving

  private isChanged(id: string): boolean {
    const macro = this.macro(id);
    if (!macro || this.current.fresh.has(id)) return false;
    const source = this.stored.get(id);
    return !source || source.macro !== macro || (this.current.plans.get(id) ?? source.plan) !== source.plan;
  }
  private setSave(id: string, state: SaveStatus["state"], reason: string | null = null): void {
    this.set({ saves: withEntry(this.current.saves, id, { state, reason }) });
  }
  private changed(id: string): void {
    this.setSave(id, "waiting");
    window.clearTimeout(this.saveTimers.get(id));
    this.saveTimers.set(id, window.setTimeout(() => void this.save(id), SAVE_DELAY_MS));
    if (!this.protectTimers.has(id)) {
      this.protectTimers.set(id, window.setTimeout(() => { this.protectTimers.delete(id); this.protect(id); }, PROTECT_DELAY_MS));
    }
  }
  private save(id: string): Promise<boolean> {
    window.clearTimeout(this.saveTimers.get(id));
    const next = this.saveQueue.then(() => this.saveNow(id));
    this.saveQueue = next;
    return next;
  }
  /** Saves what is still open. False when the macro on disk is not the one on the screen. */
  async flush(id: string): Promise<boolean> {
    for (let attempt = 0; attempt < 5 && this.isChanged(id); attempt += 1) if (!await this.save(id)) return false;
    return !this.isChanged(id);
  }
  /** Why a macro cannot be saved as it stands, or null. */
  private saveProblem(macro: MacroProfile, plan: VisualPlan | null): string | null {
    if (this.current.targetRequired.has(macro.id)) return "choose its window again first";
    if (!macro.name.trim()) return "it needs a name";
    const settings = runSettingsError(macro.playback) ?? loopProblem(macro.steps);
    if (settings) return settings;
    for (const [index, step] of macro.steps.entries()) {
      const problem = validateInputStep(step);
      if (problem) return `step ${index + 1}: ${problem}`;
    }
    try { if (plan) parseVisualPlan(plan); } catch (error) { return errorText(error); }
    return null;
  }
  private async saveNow(id: string): Promise<boolean> {
    if (!this.isChanged(id)) return true;
    const macro = this.macro(id)!;
    const source = this.stored.get(id);
    const plan = this.current.plans.get(id) ?? null;
    const changedPlan = plan !== null && plan !== source?.plan ? plan : null;
    const problem = this.saveProblem(macro, changedPlan);
    if (problem) {
      this.setSave(id, "invalid", problem);
      return false;
    }
    try {
      const saved = changedPlan
        ? await ipc.saveMacroWithConditions(macro, storedVisualPlan(changedPlan))
        : await ipc.invoke<MacroProfile>("save_macro", { macroProfile: macro });
      const now = this.macro(id);
      if (!now) return true;
      this.stored.set(id, { macro: saved, plan });
      if (now === macro) this.replace(saved);
      if (this.isChanged(id)) this.changed(id);
      else {
        this.setSave(id, "saved");
        this.unprotect(id);
      }
      return true;
    } catch (error) {
      this.setSave(id, "failed", errorText(error));
      return false;
    }
  }
  async retrySave(id: string): Promise<void> { await this.flush(id); }
  /** The engine refuses to save while it uses the screen, so save before that, and again after it. */
  async whileUsingScreen<T>(action: () => Promise<T>): Promise<T> {
    await this.flushAll();
    try { return await action(); } finally { await this.flushAll(); }
  }
  private async flushAll(): Promise<void> {
    for (const { id } of this.current.macros) await this.flush(id);
  }

  /** The window is closing. Everything has stopped already, and the window goes away after this. */
  private async saveBeforeClosing(): Promise<void> {
    try {
      await this.flushAll();
      // What can't be saved as it stands is offered at the next start.
      const unsaved = this.current.macros.filter(({ id }) => this.isChanged(id));
      for (const { id } of unsaved) this.protect(id);
      if (unsaved.length) await new Promise((resolve) => window.setTimeout(resolve, PROTECT_BEFORE_CLOSING_MS));
    } finally { await ipc.finishClosing(); }
  }

  /** Keeps unsaved changes where they survive a crash. */
  private protect(id: string): void {
    const macro = this.macro(id);
    const source = this.stored.get(id);
    if (!macro || !source || !this.recovery || !this.isChanged(id)) return;
    const base = { sourceId: id, sourceRevision: recoverySourceRevision(source.macro), label: source.macro.name };
    const configuration = recoverableConfiguration(macro, source.macro);
    if (JSON.stringify(configuration) !== JSON.stringify(editorConfiguration(source.macro))) {
      this.recovery.capture({ ...base, id: `configuration:${id}`, kind: "configuration", draft: configuration });
    } else this.recovery.remove(`configuration:${id}`);
    if (macro.steps !== source.macro.steps) this.recovery.capture({ ...base, id: `timeline:${id}`, kind: "timeline", draft: macro.steps });
    else this.recovery.remove(`timeline:${id}`);
    const plan = this.current.plans.get(id);
    if (plan && source.plan && plan !== source.plan) {
      this.recovery.capture({
        ...base, id: `visual:windows:${id}`, kind: "visual", sourcePlan: source.plan,
        draft: { plan, area: { x: 0, y: 0, width: 64, height: 64 }, ruleId: "" },
      });
    } else this.recovery.remove(`visual:windows:${id}`);
  }
  private unprotect(id: string): void {
    window.clearTimeout(this.protectTimers.get(id));
    this.protectTimers.delete(id);
    for (const kind of ["configuration", "timeline", "step"]) this.recovery?.remove(`${kind}:${id}`);
    this.recovery?.remove(`visual:windows:${id}`);
    for (const entry of [...this.appliedRecovery]) if (entry.endsWith(`:${id}`)) this.appliedRecovery.delete(entry);
  }

  /** Takes over changes that the user brings back after a crash. They are saved once the window is chosen again. */
  useRecovery(recovery: RecoverySession): void {
    this.recovery = recovery;
    if (!this.current.hydrated) return;
    for (const { entry, restored, conflict } of recovery.active.values()) {
      if (!restored || conflict || this.appliedRecovery.has(entry.id) || entry.kind === "macos") continue;
      if (entry.kind === "visual" && entry.draft.plan.key.platform !== "windows") continue;
      const macro = this.macro(entry.sourceId);
      const source = this.stored.get(entry.sourceId);
      if (!macro || !source || recoverySourceRevision(source.macro) !== entry.sourceRevision) continue;
      this.appliedRecovery.add(entry.id);
      this.remember(macro, null);
      if (entry.kind === "configuration") this.replace({ ...macro, ...structuredClone(entry.draft) });
      else if (entry.kind === "timeline") this.replace({ ...macro, steps: structuredClone(entry.draft) });
      else if (entry.kind === "visual") {
        source.plan = entry.sourcePlan;
        this.replace({ ...macro }, structuredClone(entry.draft.plan));
      } else {
        const { step, editor } = entry.draft;
        const steps = editor.mode === "edit" ? macro.steps.map((item) => item.id === step.id ? step : item)
          : [...macro.steps.slice(0, editor.index), step, ...macro.steps.slice(editor.index)];
        this.replace({ ...macro, steps });
      }
      this.set({ targetRequired: new Set([...this.current.targetRequired, macro.id]) });
      this.setSave(macro.id, "invalid", "choose its window again first");
      this.open({ name: "macro", id: macro.id });
    }
  }
  /** Goes back to what is on disk. */
  revert(id: string): void {
    const source = this.stored.get(id);
    if (!source || this.locked) return;
    window.clearTimeout(this.saveTimers.get(id));
    this.replace(source.macro, source.plan);
    this.set({
      targetRequired: new Set([...this.current.targetRequired].filter((item) => item !== id)), histories: without(this.current.histories, id),
    });
    for (const { entry } of this.recovery?.active.values() ?? []) if (entry.sourceId === id) this.recovery?.discard(entry.id);
    this.unprotect(id);
    this.setSave(id, "saved");
  }
  /** Says that the window in front, or the same window again, is what the user wants. */
  confirmTarget(id: string, target: TargetSpec): void {
    this.edit(id, { target: { ...target } }, { mergeKey: "target" });
  }

  // ---- making, copying and removing

  copySteps(steps: readonly InputStep[]): void { this.set({ clipboard: steps }); }

  /** Shows a macro that is kept only once it is changed or started. */
  addFresh(macro: MacroProfile): void {
    if (this.locked) return;
    this.set({ macros: [macro, ...this.current.macros], fresh: new Set([macro.id]), plans: withEntry(this.current.plans, macro.id, emptyPlan(macro.id)) });
    this.open({ name: "macro", id: macro.id });
  }
  private keepFresh(id: string): void {
    this.set({ fresh: new Set([...this.current.fresh].filter((item) => item !== id)) });
  }
  private async addStored(macro: MacroProfile, plan: VisualPlan): Promise<MacroProfile> {
    const saved = await ipc.saveMacroWithConditions(macro, storedVisualPlan(plan));
    this.stored.set(saved.id, { macro: saved, plan });
    this.replace(saved, plan);
    return saved;
  }
  duplicate(id: string): Promise<MacroProfile | null> {
    let copy: MacroProfile | null = null;
    return this.guarded(async () => {
      if (this.locked) return;
      this.keepFresh(id);
      const plan = await this.loadPlan(id);
      if (!plan) throw new Error("The checks of this macro can’t be read, so it can’t be copied.");
      const macro = this.macro(id)!;
      const now = new Date().toISOString();
      copy = await this.exclusive(async () => {
        const key = crypto.randomUUID();
        return this.addStored({ ...structuredClone(macro), id: key, name: this.freeName(`${macro.name} copy`), trigger: { kind: "manual" }, createdAt: now, updatedAt: now }, { ...plan, key: { platform: "windows", macroId: key } });
      });
      this.openMacro(copy.id);
      this.say("Copied, with its checks. The copy starts only from its Start button.");
    }).then(() => copy);
  }
  private forget(id: string): void {
    window.clearTimeout(this.saveTimers.get(id));
    this.unprotect(id);
    this.stored.delete(id);
    const { macros, fresh, plans, histories, saves, lastRun, screen } = this.current;
    this.set({
      macros: macros.filter((macro) => macro.id !== id), fresh: new Set([...fresh].filter((item) => item !== id)),
      plans: without(plans, id), histories: without(histories, id), saves: without(saves, id),
      ...(lastRun?.progress.macroId === id ? { lastRun: null } : {}), ...(screen.name === "macro" && screen.id === id ? { screen: { name: "home" } } : {}),
    });
  }
  async remove(id: string): Promise<void> {
    const macro = this.macro(id);
    if (!macro) return;
    if (this.current.playback.macroId === id) return this.say("It is running. Stop it before you delete it.");
    if (this.locked) return;
    if (this.current.fresh.has(id)) return this.forget(id);
    await this.guarded(async () => {
      await this.flush(id);
      const { warning } = await this.exclusive(() => ipc.invoke<ipc.DeleteMacroResult>("delete_macro", { id }));
      this.forget(id);
      if (warning) this.fail(warning);
      await this.sayRemoved(macro.name, macro.steps.length > 0);
    });
  }
  private async sayRemoved(name: string, kept: boolean, what = `${quoted(name)} deleted`): Promise<void> {
    await this.refreshRemoved();
    const [latest] = this.current.removed;
    if (kept && latest) this.say(`${what}. It stays under Recently removed for 30 days.`, { label: "Bring it back", run: () => void this.bringBack(latest.id) });
    else this.say(`${what}.`);
  }
  private async refreshRemoved(): Promise<void> {
    this.set({ removed: await ipc.listRemovedMacros() });
  }
  async bringBack(id: string): Promise<void> {
    if (this.locked) return;
    await this.guarded(async () => {
      const kept = this.current.removed.find((item) => item.id === id);
      const restored = await this.exclusive(async () => {
        const result = await ipc.restoreRemovedMacro(id);
        await this.reload();
        return result;
      });
      this.openStored(restored.platform, restored.id);
      const other = restored.triggerRemoved ? " Another macro uses its shortcut now, so it starts only from its Start button." : "";
      this.say(`${quoted(kept?.name ?? "The macro")} is back.${other}`);
    });
  }
  private openStored(platform: string, id: string): void {
    const inactive = this.current.inactive.find((item) => item.id === id && (platform !== "windows" || !this.macro(id)));
    if (inactive) this.open({ name: "inactive", storageKey: inactive.storageKey });
    else if (this.macro(id)) this.openMacro(id);
  }

  async restoreVersion(macroId: string, versionId: string, when: string): Promise<void> {
    if (this.locked) return;
    await this.guarded(async () => {
      if (!await this.flush(macroId)) throw new Error("Finish the change that is not saved yet first.");
      const macro = this.macro(macroId)!;
      const saved = await this.exclusive(() => ipc.restoreMacroVersion(macroId, versionId));
      await this.takeOver(macro, saved, "Steps brought back");
      this.say(`The steps from ${when} are back.`, { label: "Undo", run: () => this.undo(macroId) });
    });
  }
  /** Shows a macro that the engine changed, so that undo can still go back. */
  private async takeOver(before: MacroProfile, saved: MacroProfile, label: string | null): Promise<void> {
    if (label) this.remember(before, label);
    this.set({ plans: without(this.current.plans, saved.id), versionsRevision: this.current.versionsRevision + 1 });
    this.stored.set(saved.id, { macro: saved, plan: null });
    this.replace(saved);
    this.setSave(saved.id, "saved");
    await this.loadPlan(saved.id);
  }

  // ---- running

  async start(id: string): Promise<void> {
    if (this.locked) return;
    const version = ++this.startVersion;
    this.closeToast();
    this.keepFresh(id);
    this.set({ startPending: true, lastRun: null, error: null });
    try {
      if (!await this.flush(id)) throw new Error(`It is not saved yet: ${this.current.saves.get(id)?.reason ?? "try again"}.`);
      if (this.startVersion !== version) return;
      await ipc.invoke<PlaybackStatus>("play_macro", { id, expectedEmergencyGeneration: this.generation });
    } catch (error) {
      if (this.startVersion === version) this.fail(`${quoted(this.macro(id)?.name ?? "The macro")} did not start. ${errorText(error)}`);
    } finally {
      if (this.startVersion === version) this.set({ startPending: false });
    }
  }
  async stop(): Promise<void> {
    this.startVersion += 1;
    this.set({ startPending: false });
    await this.guarded(async () => { await ipc.invoke("stop_macro"); });
  }
  /** A waiting run can only be sent back to a window that was chosen for it. */
  get canCarryOn(): boolean {
    const { state, macroId } = this.current.playback;
    return state === "waiting" && macroId !== null && this.macro(macroId)?.target.kind === "window";
  }
  /** Pauses a run, or goes on with one that is paused or waiting. */
  async pause(): Promise<void> {
    await this.guarded(async () => { await (this.canCarryOn ? ipc.carryOnMacro() : ipc.invoke("pause_macro")); });
  }
  closeLastRun(): void { this.set({ lastRun: null }); }

  /** When a macro was last running. The end of a run can arrive before the reason for it. */
  private lastActive = -Infinity;
  private setPlayback(playback: PlaybackStatus): void {
    const wasIdle = this.current.playback.state === "idle";
    if (!wasIdle || playback.state !== "idle") this.lastActive = Date.now();
    this.set({ playback });
    if (playback.state === "idle") {
      window.clearInterval(this.progressTimer);
      this.progressTimer = 0;
      this.set({ progress: null });
      for (const { id } of this.current.macros) if (this.isChanged(id)) void this.save(id);
      return;
    }
    if (wasIdle) this.set({ lastRun: null, progress: null });
    if (this.progressTimer) return;
    const read = () => {
      void ipc.getPlaybackProgress().then((progress) => {
        if (this.progressTimer && this.current.playback.state !== "idle" && progress.macroId === this.current.playback.macroId) this.set({ progress });
      }).catch(() => { /* The next read can still work, and the run does not depend on it. */ });
    };
    this.progressTimer = window.setInterval(read, PROGRESS_INTERVAL_MS);
    read();
  }

  // ---- recording

  private dropRecording(): void {
    window.clearTimeout(this.stepTimer);
    this.stepTimer = 0;
    this.stepQueue = [];
    this.earlySteps.clear();
    this.set({ recording: null });
  }
  /** Mouse movement can arrive a thousand times a second, so show it in batches. */
  private queueStep(step: InputStep): void {
    this.stepQueue.push(step);
    this.stepTimer ||= window.setTimeout(() => {
      this.stepTimer = 0;
      const steps = this.stepQueue.splice(0);
      const { recording } = this.current;
      if (recording) this.set({ recording: { ...recording, steps: [...recording.steps, ...steps] } });
    }, RECORDED_STEPS_BATCH_MS);
  }

  /** Records into a macro, or into a new one that is kept only when something was recorded. */
  async record(into: { macroId: string; edit: RecordingEdit } | null): Promise<void> {
    if (this.locked) return;
    const version = ++this.recordingVersion;
    this.closeToast();
    this.set({ error: null, lastRun: null, busy: true });
    let macro: MacroProfile | null = null;
    try {
      if (into) {
        this.keepFresh(into.macroId);
        if (!await this.flush(into.macroId)) throw new Error(`The macro is not saved yet: ${this.current.saves.get(into.macroId)?.reason ?? "try again"}.`);
        macro = this.macro(into.macroId);
        if (!macro) return;
      } else {
        const empty = createEmptyMacro(this.freeName("My recording"));
        macro = await this.addStored(empty, emptyPlan(empty.id));
      }
      const edit = into?.edit ?? { kind: "replaceAll" };
      this.set({ recording: { macroId: macro.id, sessionId: null, edit, steps: [], isNew: !into, interrupted: null, pending: true } });
      const status = await ipc.invoke<RecordingStatus>("start_recording", {
        macroProfile: macro, expectedEmergencyGeneration: this.generation, recordingEdit: edit,
      });
      if (this.recordingVersion !== version || !this.current.recording) return;
      const early = status.sessionId ? this.earlySteps.get(status.sessionId) ?? [] : [];
      this.earlySteps.clear();
      this.set({ recording: { ...this.current.recording, sessionId: status.sessionId, edit: status.edit ?? edit, steps: mergeSteps(status.steps ?? [], early), pending: false } });
    } catch (error) {
      if (this.recordingVersion !== version) return;
      this.dropRecording();
      this.fail(`Recording did not start. ${errorText(error)}`);
      if (!into && macro) await this.deleteQuietly(macro.id);
    } finally {
      this.set({ busy: false });
    }
  }
  private async deleteQuietly(id: string): Promise<void> {
    try { await ipc.invoke("delete_macro", { id }); } catch (error) { return this.fail(error); }
    this.forget(id);
  }

  async finishRecording(): Promise<void> {
    if (this.current.recording && !this.current.recording.sessionId) {
      await this.guarded(async () => this.showRecording(await ipc.invoke<RecordingStatus>("recording_status")));
    }
    const { recording } = this.current;
    if (!recording || recording.pending) return;
    const version = ++this.recordingVersion;
    this.set({ recording: { ...recording, pending: true } });
    const before = this.macro(recording.macroId);
    try {
      const saved = await ipc.invoke<MacroProfile>("finish_recording", {
        expectedEmergencyGeneration: this.generation, expectedRecordingSessionId: recording.sessionId,
      });
      if (this.recordingVersion !== version) return;
      this.dropRecording();
      await this.keepRecording(recording, before, saved);
    } catch (error) {
      if (this.recordingVersion === version) await this.reconcileRecording(error);
    }
  }
  private async keepRecording(recording: RecordingState, before: MacroProfile | null, saved: MacroProfile): Promise<void> {
    const old = new Set(before?.steps.map(({ id }) => id));
    const added = saved.steps.filter(({ id }) => !old.has(id)).length;
    if (!added) {
      if (recording.isNew) {
        await this.deleteQuietly(saved.id);
        this.open({ name: "home" });
      } else this.openMacro(saved.id);
      return this.say("Nothing was recorded, so nothing was changed.");
    }
    await this.takeOver(before ?? saved, saved, before && !recording.isNew ? "Recording kept" : null);
    this.openMacro(saved.id);
    const undo = { label: "Undo", run: () => this.undo(saved.id) };
    const window = saved.target.kind === "window" ? ` It plays in the window you recorded, ${quoted(saved.target.title)}.` : " You used more than one window, so it plays in whichever window is in front.";
    if (recording.isNew) this.say(`Saved.${window}`, { label: "Throw it away", run: () => void this.remove(saved.id) });
    else if (recording.edit.kind === "insert" || !old.size) this.say(`${plural(added, "recorded step")} added.`, undo);
    else this.say("Recording kept. The steps it replaced are under Earlier versions.", undo);
  }
  /** After a failed finish, shows what the recorder really holds. */
  private async reconcileRecording(error: unknown): Promise<void> {
    if (isInactiveRecordingError(error)) {
      this.dropRecording();
      return this.say("The recording had already ended.");
    }
    this.fail(`The recording is not saved yet. ${errorText(error)}`);
    try { this.showRecording(await ipc.invoke<RecordingStatus>("recording_status")); } catch {
      const { recording } = this.current;
      if (recording) this.set({ recording: { ...recording, pending: false } });
    }
  }
  private showRecording(status: RecordingStatus): void {
    const macroId = status.macroId ?? status.macroProfile?.id;
    if (!status.active || !macroId) return this.dropRecording();
    const { recording } = this.current;
    if (status.macroProfile && !this.macro(macroId)) this.replace(status.macroProfile);
    this.set({
      recording: {
        macroId, sessionId: status.sessionId, edit: status.edit ?? { kind: "replaceAll" }, interrupted: status.interruptedReason ?? null, pending: false,
        steps: mergeSteps(status.steps ?? [], recording?.steps ?? []),
        isNew: recording?.isNew ?? false,
      },
    });
  }
  async throwAwayRecording(): Promise<void> {
    const { recording } = this.current;
    if (!recording) return;
    const version = ++this.recordingVersion;
    this.set({ recording: { ...recording, pending: true } });
    try {
      await ipc.invoke("discard_recording");
    } catch (error) {
      if (this.recordingVersion === version) await this.reconcileRecording(error);
      return;
    }
    if (this.recordingVersion !== version) return;
    this.dropRecording();
    await this.guarded(async () => {
      if (recording.isNew) await this.deleteQuietly(recording.macroId);
      if (recording.steps.length) await this.sayRemoved("", true, "Recording thrown away");
      else this.say("Nothing was recorded.");
      if (recording.isNew) this.open({ name: "home" });
    });
  }

  // ---- this computer

  private applyCapabilities(capabilities: PlatformCapabilitySnapshot): void {
    if (capabilities.revision >= this.current.capabilities.revision) this.set({ capabilities });
  }
  private readCapabilities(): void {
    ipc.getPlatformCapabilities(this.current.capabilities.revision).then((snapshot) => this.applyCapabilities(snapshot)).catch(this.fail);
  }
  readonly requestCapability = async (capability: CapabilityRequestKind): Promise<PlatformCapabilitySnapshot> => {
    this.requestedCapabilities.add(capability);
    const pending = (on: boolean) => {
      const next = new Set(this.current.pendingCapabilities);
      if (on) next.add(capability); else next.delete(capability);
      this.set({ pendingCapabilities: next });
    };
    pending(true);
    try {
      const snapshot = await ipc.requestPlatformCapability(capability, this.current.capabilities.revision);
      this.applyCapabilities(snapshot);
      const { state, detail } = snapshot[capability];
      if (state !== "notGranted") this.requestedCapabilities.delete(capability);
      if (state === "available") this.say("Allowed. It works now.");
      else if (state === "error") this.fail(detail ?? "The request failed.");
      return snapshot;
    } catch (error) {
      this.requestedCapabilities.delete(capability);
      throw error;
    } finally {
      pending(false);
    }
  };
  readonly openCapabilitySettings = async (capability: CapabilityRequestKind): Promise<void> => {
    const destination = await openCapabilitySettingsRemediation(capability, ipc.openPlatformCapabilitySettings);
    this.say(`Turn on Auto Macro Clicker under ${destination}. This app notices by itself. If it does not, close it and open it again.`);
  };
  async checkNative(): Promise<void> {
    this.set({ checkingNative: true });
    await this.guarded(async () => {
      this.applyCapabilities(await ipc.retryInputCleanup(this.current.capabilities.revision));
      this.set({ emergency: await ipc.invoke<EmergencyStopHotkeyStatus>("emergency_stop_hotkey") });
      this.say(this.current.emergency.registered ? "Checked. The stop keys work." : "Checked. The stop keys still don’t work.");
    });
    this.set({ checkingNative: false });
  }
  async allowSchedules(): Promise<void> {
    await this.guarded(async () => {
      this.applySchedule(await ipc.invoke<ScheduleStatus>("allow_schedules", { expectedEmergencyGeneration: this.generation }));
    });
  }
  private applySchedule(schedule: ScheduleStatus | undefined): void {
    if (schedule && schedule.revision >= (this.current.schedule?.revision ?? -1)) this.set({ schedule });
  }

  // ---- files

  async exportMacro(id: string): Promise<void> {
    await this.guarded(async () => {
      if (this.current.fresh.has(id)) { this.keepFresh(id); this.changed(id); }
      if (!await this.flush(id)) throw new Error("It is not saved yet, so it can’t be exported.");
      const macro = this.macro(id)!;
      downloadFile(await ipc.exportMacroBundle([{ macroId: id }]), fileName(macro.name, "bundle"));
      this.say(`Saved ${quoted(macro.name)} to a file, with its checks and pictures.`);
    });
  }
  exportSteps(id: string): void {
    const macro = this.macro(id);
    if (!macro) return;
    downloadFile(JSON.stringify(macro, null, 2), fileName(macro.name, "macro"));
    this.say(`Saved the steps of ${quoted(macro.name)} to a file, without its checks.`);
  }
  async exportChecks(id: string): Promise<void> {
    const plan = await this.loadPlan(id);
    const macro = this.macro(id);
    if (!plan || !macro) return this.fail("The checks of this macro can’t be read.");
    downloadFile(JSON.stringify(storedVisualPlan(plan), null, 2), fileName(macro.name, "checks"));
    this.say(`Saved the checks of ${quoted(macro.name)} to a file.`);
  }
  async exportAll(selections: MacroBundleSelection[]): Promise<void> {
    await this.guarded(async () => {
      for (const { id } of this.current.macros) if (!await this.flush(id)) throw new Error(`${quoted(this.macro(id)!.name)} is not saved yet, so nothing was exported.`);
      downloadFile(await ipc.exportMacroBundle(selections), "macro-bundle.json");
      this.say(`Saved ${plural(selections.length, "macro")} to a file.`);
    });
  }
  async exportRaw(): Promise<void> {
    await this.guarded(async () => {
      downloadFile(await ipc.invoke<string>("export_stored_macros"), "auto-macro-clicker.macros.json");
      this.say("Saved everything to a file, exactly as it is stored.");
    });
  }
  async exportInactive({ schemaVersion, storageKey, name }: InactiveMacro): Promise<void> {
    await this.guarded(async () => {
      downloadFile(await (schemaVersion === 1 ? ipc.exportInactiveSchemaV1 : ipc.exportInactiveSchemaV2)(storageKey), fileName(name, "macro"));
      this.say(`Saved ${quoted(name)} to a file, unchanged.`);
    });
  }

  /** Brings in the chosen parts of a file. Nothing that comes in can start by itself. */
  async importFile(preview: ImportPreview, chosen: ReadonlySet<string>, intoMacroId: string | null): Promise<MacroBundleImportResult | null> {
    if (this.locked) return null;
    let bundle: MacroBundleImportResult | null = null;
    await this.guarded(async () => {
      const failures: string[] = [];
      const added: { platform: string; id: string }[] = [];
      if (preview.kind === "checks") {
        if (intoMacroId) await this.importChecks(preview.plan, intoMacroId);
        return;
      }
      await this.exclusive(async () => {
        if (preview.kind === "bundle") {
          bundle = await ipc.importMacroBundle(preview.raw, [...chosen], preview.digest, this.generation);
          added.push(...bundle.imported.map(({ macroId, inactive }) => ({ platform: inactive ? "other" : "windows", id: macroId })));
        } else {
          for (const entry of preview.entries.filter(({ id }) => chosen.has(id))) {
            try { added.push(await this.importEntry(entry.raw)); } catch (error) { failures.push(`${entry.name}: ${errorText(error)}`); }
          }
        }
        await this.reload();
      });
      if (failures.length) this.fail(`Not brought in: ${failures.join("; ")}`);
      if (!added.length) return;
      if (added.length === 1) this.openStored(added[0].platform, added[0].id);
      else this.open({ name: "home" });
      const mac = this.current.capabilities.platform === "macos";
      const usable = added.filter(({ id, platform }) => mac ? platform === "macos" : this.macro(id) !== null).length;
      this.say(`${plural(added.length, "macro")} brought in. ${!usable ? `You can only look at ${added.length === 1 ? "it" : "them"} and export ${added.length === 1 ? "it" : "them"} here.` : usable === 1 ? "Choose its window before you start it." : "Choose a window for each before you start it."}`);
    });
    return bundle;
  }
  private async importEntry(raw: string): Promise<{ platform: string; id: string }> {
    const { schemaVersion } = await ipc.inspectMacroImport(raw);
    if (schemaVersion === 2) {
      const { platform, id } = await ipc.importSchemaV2(raw);
      return { platform, id };
    }
    const imported = classifyImportedMacroJson(raw);
    if (imported.kind === "schemaV2") throw new Error("The file changed while it was read.");
    const saved = await ipc.invoke<MacroProfile>("save_macro", {
      macroProfile: { ...imported.profile, name: this.freeName(imported.profile.name), trigger: { kind: "manual" } },
    });
    return { platform: "windows", id: saved.id };
  }
  /** Checks that fit no step are put on the first free steps, turned off, for the user to look at. */
  private async importChecks(source: VisualPlan, macroId: string): Promise<void> {
    const macro = this.macro(macroId);
    const plan = await this.loadPlan(macroId);
    if (!macro || !plan) throw new Error("The checks of this macro can’t be read.");
    const taken = new Set(plan.rules.map((rule) => rule.beforeStepId));
    const rules = [...plan.rules];
    let placed = 0;
    for (const rule of source.rules) {
      const fits = macro.steps.some(({ id }) => id === rule.beforeStepId) && !taken.has(rule.beforeStepId);
      const step = fits ? rule.beforeStepId : macro.steps.find(({ id, type }) => !taken.has(id) && type !== "loopEnd")?.id;
      if (!step) break;
      taken.add(step);
      placed += 1;
      rules.push({ ...rule, id: crypto.randomUUID(), beforeStepId: step, enabled: rule.enabled && fits, ...(fits ? {} : { matchPosition: undefined }) });
    }
    if (rules.length > 32) throw new Error("A macro can have at most 32 checks.");
    if (!placed) throw new Error("This macro has no steps left to put the checks on.");
    this.openMacro(macroId);
    this.edit(macroId, { plan: parseVisualPlan(JSON.parse(JSON.stringify({ ...plan, rules }))) }, { label: `${plural(placed, "check")} brought in` });
  }

  async restoreBackup(): Promise<void> {
    if (this.locked) return;
    await this.guarded(async () => {
      const result = await this.exclusive(async () => {
        const restored = await ipc.invoke<SchemaV2RestoreResult>("restore_pre_v2_backup");
        this.stored.clear();
        this.set({ plans: new Map(), histories: new Map(), saves: new Map(), screen: { name: "home" } });
        await this.reload(true);
        return restored;
      });
      if (result.triggerWarning) this.fail(result.triggerWarning);
      this.say("The backup is restored. What you had is under Recently removed.");
    });
  }

  // ---- macros made on a Mac

  async createMacosMacro(): Promise<void> {
    if (this.locked) return;
    await this.guarded(async () => {
      const id = await this.exclusive(async () => {
        const created = await ipc.importSchemaV2(JSON.stringify(createEmptyMacosMacro(this.freeName("My recording"))));
        await this.reload();
        return created.id;
      });
      this.openStored("macos", id);
      this.say("Choose the window first, then press Record.");
    });
  }
  async createMacosClicker(): Promise<void> {
    if (this.locked) return;
    await this.guarded(async () => {
      const id = await this.exclusive(async () => {
        const created = await ipc.importSchemaV2(JSON.stringify(newMacClicker(this.freeName("My clicker"), await ipc.finalCandidateMacosPointerPosition())));
        await this.reload();
        return created.id;
      });
      this.openStored("macos", id);
      this.say("Choose the window first, then press Run.");
    });
  }
  macosMacroSaved(previousKey: string, summary: InactiveSchemaV2MacroSummary): void {
    const { inactive, screen } = this.current;
    this.set({
      inactive: inactive.map((item) => item.storageKey === previousKey ? summary : item),
      ...(screen.name === "inactive" && screen.storageKey === previousKey ? { screen: { ...screen, storageKey: summary.storageKey } } : {}),
    });
  }
  async removeMacosMacro({ storageKey, id, name }: InactiveMacro): Promise<boolean> {
    if (this.locked) return false;
    try {
      const { warning } = await this.exclusive(() => ipc.deleteMacosMacro(storageKey));
      this.recovery?.remove(`macos:${storageKey}`);
      this.recovery?.remove(`visual:macos:${id}`);
      this.set({ inactive: this.current.inactive.filter((item) => item.storageKey !== storageKey), screen: { name: "home" } });
      if (warning) this.fail(warning);
      const before = this.current.removed.length;
      await this.refreshRemoved();
      await this.sayRemoved(name, this.current.removed.length > before);
      return true;
    } catch (error) {
      this.fail(error);
      return false;
    }
  }

  // ---- loading and listening

  /** Reads the stored macros again and keeps changes that are not saved yet. */
  private async reload(discardChanges = false): Promise<void> {
    const [macros, v2, v1, removed] = await Promise.all([
      ipc.invoke<MacroProfile[]>("list_macros"), ipc.listInactiveSchemaV2(), ipc.listInactiveSchemaV1(), ipc.listRemovedMacros(),
    ]);
    const kept = new Set(discardChanges ? [] : this.current.macros.filter(({ id }) => this.current.fresh.has(id) || this.isChanged(id)).map(({ id }) => id));
    const { recording } = this.current;
    if (recording) kept.add(recording.macroId);
    const next = macros.map((macro) => {
      if (kept.has(macro.id)) return this.macro(macro.id)!;
      const known = this.stored.get(macro.id);
      this.stored.set(macro.id, { macro, plan: known?.plan ?? null });
      return macro;
    });
    const missing = this.current.macros.filter(({ id }) => kept.has(id) && !next.some((macro) => macro.id === id));
    this.set({ macros: [...missing, ...next], inactive: [...v2, ...v1], removed });
  }

  async load(): Promise<void> {
    const revision = ++this.loadRevision;
    const before = { playback: this.playbackVersion, recording: this.recordingVersion, emergency: this.emergencyVersion };
    const [capabilities, targets, gamepad, hotkeys, playback, recording, emergency, triggerHealth, upgrade, candidateGate, schedule] = await Promise.all([
      ipc.getPlatformCapabilities(),
      ipc.invoke<TargetWindow[]>("list_targets").catch(() => null),
      ipc.invoke<GamepadStatus>("gamepad_status"),
      ipc.invoke<HotkeyRegistrationStatus[]>("list_hotkey_statuses"),
      ipc.invoke<PlaybackStatus>("playback_status"),
      ipc.invoke<RecordingStatus>("recording_status"),
      ipc.invoke<EmergencyStopHotkeyStatus>("emergency_stop_hotkey"),
      ipc.invoke<TriggerHealthStatus>("trigger_health_status"),
      ipc.invoke<SchemaV2UpgradeStatus>("schema_v2_upgrade_status"),
      ipc.getFinalCandidateGateState(),
      ipc.invoke<ScheduleStatus>("schedule_status"),
      this.reload(),
    ]);
    if (revision !== this.loadRevision) return;
    this.set({ targets, hotkeys, upgrade, candidateGate });
    this.applyCapabilities(capabilities);
    this.applySchedule(schedule);
    if (gamepad.revision >= this.current.gamepad.revision) this.set({ gamepad });
    if (triggerHealth.revision >= this.current.triggerHealth.revision) this.set({ triggerHealth });
    if (this.emergencyVersion === before.emergency) {
      this.generation = emergency.generation;
      this.set({ emergency });
    }
    if (this.playbackVersion === before.playback) this.setPlayback(playback);
    if (this.recordingVersion === before.recording && recording.active) {
      this.showRecording(recording);
      const early = recording.sessionId ? this.earlySteps.get(recording.sessionId) : undefined;
      const now = this.current.recording;
      if (now && early) this.set({ recording: { ...now, steps: mergeSteps(now.steps, early) } });
      this.earlySteps.clear();
    }
    this.set({ hydrated: true });
    if (this.recovery) this.useRecovery(this.recovery);
  }

  private raiseGeneration(generation: number): void {
    this.emergencyVersion += 1;
    this.generation = Math.max(this.generation, generation);
    const { emergency } = this.current;
    this.set({ emergency: { ...emergency, generation: Math.max(emergency.generation, generation) } });
    // A start that was still on its way must not go on.
    this.startVersion += 1;
    this.recordingVersion += 1;
    this.set({ startPending: false });
  }

  private onEmergencyStop({ generation, recordingDraftRetained, triggerRestorationError }: EmergencyStopStatus): void {
    this.raiseGeneration(generation);
    if (triggerRestorationError) this.fail(triggerRestorationError);
    const { recording } = this.current;
    if (recording && recordingDraftRetained) {
      this.set({ recording: { ...recording, pending: false } });
      void this.finishRecording();
    } else if (recording) {
      this.dropRecording();
      if (recording.isNew) void this.deleteQuietly(recording.macroId);
    }
  }
  private onSafetyStop({ generation, playback, reason, recordingDraftRetained, recordingStopped, triggerRestorationError }: PlatformSafetyStopStatus): void {
    this.raiseGeneration(generation);
    this.playbackVersion += 1;
    const change = sessionChange(reason);
    const words = change ?? reason;
    const stopped = this.current.playback.state !== "idle" || Date.now() - this.lastActive < 5_000 || this.current.recording !== null || recordingStopped || recordingDraftRetained;
    this.setPlayback(playback);
    const { recording } = this.current;
    if (recordingDraftRetained && recording) {
      this.set({ recording: { ...recording, pending: false, interrupted: words } });
      // The stop can add steps that were never shown, so show what will really be kept.
      const { sessionId } = recording;
      ipc.invoke<RecordingStatus>("recording_status").then((latest) => {
        const now = this.current.recording;
        if (latest.active && now && sessionId && latest.sessionId === sessionId && now.sessionId === sessionId) this.set({ recording: { ...now, steps: latest.steps ?? [] } });
      }).catch(this.fail);
    } else if (recordingStopped) this.dropRecording();
    // Waking up while nothing runs is no news, and must not hide why a run ended before.
    if (change && !stopped) { if (triggerRestorationError) this.fail(triggerRestorationError); return; }
    this.fail(`Everything was stopped to be safe: ${words}.${triggerRestorationError ? ` ${triggerRestorationError}` : ""}`);
  }
  private onCapabilities(value: unknown): void {
    const snapshot = parsePlatformCapabilitySnapshot(value, this.current.capabilities.revision);
    const granted = [...this.requestedCapabilities].filter((capability) => snapshot[capability].state === "available");
    for (const capability of granted) this.requestedCapabilities.delete(capability);
    this.applyCapabilities(snapshot);
    if (!granted.length) return;
    this.set({ pendingCapabilities: new Set([...this.current.pendingCapabilities].filter((item) => !granted.includes(item))) });
    this.say("Allowed. It works now.");
  }

  /** Listens to the engine and loads everything. Returns a function that ends it. */
  connect(): () => void {
    const session = ++this.session;
    const live = () => this.session === session;
    const stops: (() => void)[] = [];
    const on = <T>(event: string, handle: (payload: T) => void) => ipc.listen<T>(event, ({ payload }) => { if (live()) handle(payload); });
    Promise.all([
      on<RecordingEvent>("recording:event", ({ sessionId, step }) => {
        if (sessionId === this.current.recording?.sessionId) return this.queueStep(step);
        // The first steps can arrive before the answer to Record does.
        const early = this.earlySteps.get(sessionId) ?? [];
        if (early.length < MAX_EARLY_STEPS) this.earlySteps.set(sessionId, [...early, step]);
      }),
      on<PlaybackStatus>("playback:state", (playback) => {
        this.playbackVersion += 1;
        this.setPlayback(playback);
        if (playback.state === "stopping" || playback.state === "idle") this.readCapabilities();
      }),
      on<RunEnded>("playback:ended", (ended) => {
        this.set({ lastRun: { ...ended, name: this.macro(ended.progress.macroId)?.name ?? "The macro" } });
      }),
      on<TriggerFired>("trigger:fired", ({ macroId, source, generation, triggerRevision, triggerRun }) => {
        void ipc.invoke("play_macro", {
          id: macroId, expectedEmergencyGeneration: generation, expectedTriggerRevision: triggerRevision, ...(triggerRun === undefined ? {} : { triggerRun }),
        }).catch((error) => {
          // The schedule itself reports a start that was skipped.
          if (source !== "schedule") this.fail(`${quoted(this.macro(macroId)?.name ?? "The macro")} did not start. ${errorText(error)}`);
        });
      }),
      on<EmergencyStopStatus>("emergency-stop:fired", (status) => this.onEmergencyStop(status)),
      on<PlatformSafetyStopStatus>("platform-safety-stop:fired", (status) => this.onSafetyStop(status)),
      on<EmergencyStopHotkeyStatus>("emergency-stop:status", (emergency) => {
        this.generation = Math.max(this.generation, emergency.generation);
        this.set({ emergency });
        this.readCapabilities();
      }),
      on<unknown>("platform-capabilities:changed", (value) => this.onCapabilities(value)),
      on<HotkeyRegistrationStatus[]>("trigger:status", (hotkeys) => this.set({ hotkeys })),
      on<GamepadStatus>("gamepad:status", (gamepad) => { if (gamepad.revision >= this.current.gamepad.revision) this.set({ gamepad }); }),
      on<TriggerHealthStatus>("trigger:health", (triggerHealth) => { if (triggerHealth.revision >= this.current.triggerHealth.revision) this.set({ triggerHealth }); }),
      on<ScheduleStatus>("schedule:status", (schedule) => this.applySchedule(schedule)),
      on<null>("app:closing", () => void this.saveBeforeClosing().catch(this.fail)),
      on<string>("error", this.fail),
    ]).then((listeners) => {
      if (!live()) return listeners.forEach((stop) => stop());
      stops.push(...listeners);
      return this.load();
    }).catch((error) => { if (live()) this.fail(error); });
    return () => {
      if (live()) this.session += 1;
      window.clearInterval(this.progressTimer);
      this.progressTimer = 0;
      stops.forEach((stop) => stop());
    };
  }
}
