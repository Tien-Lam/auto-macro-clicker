import { clickEnd, conditionOutcomes, describeMatchPosition, skipsWholeClick, type MatchPosition } from "./condition-action";
import { isCombinedStep, pressedInput, waitsInsideStepMs } from "./combined-steps";
import { compareVariable, describeVariableCheck } from "./detectors/variable";
import { changeVariable, describeValue, enabledLoops, flowStepDetail, flowStepTitle, isFlowStep, isInsideLoop, LOOP_PASS_PAUSE_MS, loopProblem, plannedDelayMs, type StepLoop } from "./flow-steps";
import { heldInputAction, type DiagnosticMacro } from "./macro-diagnostics";
import { stepDetail, stepTitle, validateInputStep } from "./macro-utils";
import { runConflict, runSettingsError } from "./run-settings";
import { macRunConflict } from "./mac-clicker";
import type { InputStep, SchemaV2InputStep, VariableValue } from "./types";
import { parseVisualPlan, validateVisualAttachments } from "./visual-conditions";
import type { VisualOutcome, VisualPlan, VisualRule } from "./visual-conditions";

export const PREVIEW_MAX_STEPS = 10_000;
export const PREVIEW_MAX_EVENTS = 2_000;
export const PREVIEW_MAX_RUNS = 50;
export const PREVIEW_MAX_FINDINGS = 100;
export const PREVIEW_HELD_LABEL_LIMIT = 32;
export type HypotheticalOutcome = "match" | "mismatch" | "timeout" | "captureFailure";
export type PreviewStatus = "complete" | "conditionStop" | "awaitingOutcome" | "captureFailure" | "heldGuardRefusal" | "variableError" | "durationLimit" | "truncated";
export type PreviewEventKind = "startDelay" | "stepDelay" | "condition" | "conditionWait" | "action" | "wait" | "loop" | "variable" | "repeatDelay" | "runEnd";
export interface PreviewEvent {
  kind: PreviewEventKind;
  run: number;
  stepId?: string;
  stepIndex?: number;
  ruleId?: string;
  description: string;
  /** Exact scheduled milliseconds, not measured elapsed or native delivery time. */
  startMs: string;
  endMs: string;
  held: string[];
  heldCount: number;
  /** The variables that have a value by now. Null stands for one that only a real check can read. */
  values?: Record<string, VariableValue | null>;
}
export interface PreviewFinding {
  code: "unreachable" | "unmatchedRelease" | "repeatedHold" | "heldAtRunEnd" | "heldAtTerminal" | "heldGuardRefusal";
  message: string;
  stepId?: string;
  stepIndex?: number;
  run?: number;
}
export interface MacroPreview {
  status: PreviewStatus;
  reason: string;
  events: PreviewEvent[];
  findings: PreviewFinding[];
  omittedFindings: number;
  elapsedMs: string;
  activeMs: string;
  /** Null when the macro runs until stopped. */
  configuredRuns: number | null;
  completedRuns: number;
  held: string[];
  heldCount: number;
  /** Only fully completed scenarios classify unvisited actions. */
  scenarioUnvisitedStepIds: string[];
  /** What the shown times and positions leave out. */
  notes: string[];
}
type Step = InputStep | SchemaV2InputStep;
const mouseButtons = new Set(["left", "right", "middle", "x1", "x2"]);
const validMs = (value: unknown): value is number => typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const validU16 = (value: unknown) => validMs(value) && value <= 65_535;

export function previewStepDescription(step: Step): string {
  if (step.type === "keyDown" || step.type === "keyUp") {
    const label = "key" in step ? step.key.label : step.label;
    return `${label.slice(0, 128)} ${step.type === "keyDown" ? "down" : "up"}`;
  }
  if (step.type === "wait") return `Wait ${step.durationMs} ms`;
  if ("position" in step) {
    const location = `${step.position.x}, ${step.position.y} Quartz global points (stored topology; not mapped to this desktop)`;
    if (step.type === "pointerMove") return `Move pointer to ${location}`;
    if (step.type === "scroll") return `Scroll ${step.scroll.axis} ${step.scroll.delta} ${step.scroll.unit} at ${location}`;
    return `${step.button} button ${step.type === "buttonDown" ? "down" : "up"} at ${location}`;
  }
  if (isFlowStep(step)) return `${flowStepTitle(step)}: ${flowStepDetail(step)}`;
  if (step.type === "keyPress") return stepTitle(step).slice(0, 128);
  if (step.type === "typeText") return `${stepTitle(step)}: ${stepDetail(step)}`;
  return `${stepTitle(step as InputStep)}: ${stepDetail(step as InputStep)} (Windows desktop pixels)`;
}

/** The answers a condition can end with. A wait never ends on the answer it waits past. */
export function hypotheticalOutcomes({ wait }: VisualRule): HypotheticalOutcome[] {
  return [...(wait?.until === "noMatch" ? [] : ["match" as const]), ...(wait?.until === "match" ? [] : ["mismatch" as const]), ...(wait ? ["timeout" as const] : []), "captureFailure"];
}

function validatePreviewInput(macro: DiagnosticMacro, rawPlan: VisualPlan, choices: Readonly<Record<string, HypotheticalOutcome>>, maxRuns: number) {
  const v2 = "platform" in macro;
  if (macro.schemaVersion !== (v2 ? 2 : 1) || (v2 && !["windows", "macos"].includes(macro.platform))) throw new Error("Unsupported preview macro schema or platform.");
  if (!Array.isArray(macro.steps) || macro.steps.length > PREVIEW_MAX_STEPS) throw new Error(`Preview supports at most ${PREVIEW_MAX_STEPS} steps.`);
  if (!Number.isInteger(maxRuns) || maxRuns < 1 || maxRuns > PREVIEW_MAX_RUNS) throw new Error(`Preview run budget must be from 1 to ${PREVIEW_MAX_RUNS}.`);
  const config = macro.playback;
  const count = config.repeatCount ?? 1;
  if (!Number.isInteger(count) || count < (v2 ? 1 : 0) || count > 4_294_967_295 ||
      !validMs(config.initialDelayMs) || !validMs(config.repeatDelayMs) || !validMs(config.fixedStepDelayMs) ||
      !["recorded", "fixed"].includes(config.timingMode) ||
      (config.durationMs != null && (!validMs(config.durationMs) || (v2 && config.durationMs === 0)))) throw new Error("Correct invalid playback timing before building a preview.");
  if (!v2) {
    const error = runSettingsError(macro.playback) ?? runConflict(macro);
    if (error) throw new Error(error);
  } else {
    const error = macRunConflict(macro);
    if (error) throw new Error(error);
  }
  const ids = new Set<string>();
  const allSteps: readonly Step[] = macro.steps;
  for (const step of allSteps) {
    if (typeof step.id !== "string" || !step.id.trim() || step.id.length > 128 || ids.has(step.id) || typeof step.enabled !== "boolean" || !validMs(step.delayMs)) throw new Error("Preview requires unique step identities and valid enabled/delay fields.");
    ids.add(step.id);
    const types = v2 ? (macro.platform === "macos" ? ["keyDown", "keyUp", "pointerMove", "buttonDown", "buttonUp", "scroll", "wait"] : ["keyDown", "keyUp", "wait"]) : ["keyDown", "keyUp", "mouseMove", "mouseDown", "mouseUp", "wheel", "wait"];
    if (!types.includes(step.type) && (v2 || !isCombinedStep(step))) throw new Error("Unsupported input behavior in preview.");
    if (!v2) {
      const error = validateInputStep(step as InputStep);
      if (error) throw new Error(error);
    }
    if (step.type === "wait" && !validMs(step.durationMs)) throw new Error("Invalid preview wait duration.");
    if (step.type === "keyDown" || step.type === "keyUp") {
      if (v2 !== ("key" in step)) throw new Error("Preview key does not match its schema.");
      const key = "key" in step ? step.key : step;
      if (typeof key.label !== "string" || !key.label.trim() || key.label.length > 128) throw new Error("Invalid preview key label.");
      if (v2 && "platform" in key && key.platform !== macro.platform) throw new Error("Preview key belongs to another platform.");
      if ("keyCode" in key) {
        if (!v2 || macro.platform !== "macos" || key.platform !== "macos" || !validU16(key.keyCode)) throw new Error("Invalid macOS preview key.");
      } else if (!validU16(key.vk) || !validU16(key.scanCode) || typeof key.extended !== "boolean" || ("platform" in key && key.platform !== "windows")) throw new Error("Invalid Windows preview key.");
    }
    if ("button" in step && !mouseButtons.has(step.button)) throw new Error("Unsupported preview mouse button.");
    if ("position" in step) {
      if (step.position.space !== "macosQuartzGlobalPoints" || !Number.isFinite(step.position.x) || !Number.isFinite(step.position.y)) throw new Error("Invalid preview pointer position.");
      if (step.type === "scroll" && (!Number.isFinite(step.scroll.delta) || !["vertical", "horizontal"].includes(step.scroll.axis) || !["line", "pixel"].includes(step.scroll.unit))) throw new Error("Invalid preview scroll.");
    }
  }
  const problem = loopProblem(allSteps);
  if (problem) throw new Error(problem);
  const plan = parseVisualPlan(rawPlan);
  if (plan.key.macroId !== macro.id || plan.key.platform !== (v2 ? macro.platform : "windows")) throw new Error("Preview visual plan belongs to another macro or platform.");
  validateVisualAttachments(plan, [...macro.steps]);
  if (!v2 && macro.playback.useCurrentPosition && plan.rules.some(rule => rule.enabled && rule.matchPosition)) throw new Error("Clicking at the current pointer position cannot be combined with a condition that uses the matched place. Turn one of them off.");
  const rules = new Map(plan.rules.filter(rule => rule.enabled).map(rule => [rule.id, rule]));
  for (const [id, choice] of Object.entries(choices)) {
    const rule = rules.get(id);
    if (!rule || !hypotheticalOutcomes(rule).includes(choice)) throw new Error("Unsupported or stale hypothetical visual outcome.");
  }
  return { plan, count: macro.playback.runUntilStopped ? null : Math.max(1, count) };
}

/** Potential graph reachability only: no outcomes, native readiness, or pixels are inferred. */
function unreachableActions(steps: readonly { step: Step; index: number }[], rules: Map<string, VisualRule>, loops: readonly StepLoop[]): PreviewFinding[] {
  const positions = new Map(steps.map(({ step }, index) => [step.id, index]));
  const starts = new Map(loops.map((loop) => [loop.start, loop]));
  const ends = new Map(loops.map((loop) => [loop.end, loop]));
  const entered = new Set<number>();
  const actions = new Set<number>();
  const queue = steps.length ? [0] : [];
  for (let cursor = 0; cursor < queue.length; cursor++) {
    const index = queue[cursor];
    if (index >= steps.length || entered.has(index)) continue;
    entered.add(index);
    const rule = rules.get(steps[index].step.id);
    const back = ends.get(index);
    const go = () => { actions.add(index); queue.push(index + 1); if (back && back.count > 1) queue.push(back.start + 1); };
    if (!rule) { go(); continue; }
    for (const outcome of conditionOutcomes(rule)) {
      if (outcome.kind === "continue") go();
      if (outcome.kind === "skip" || outcome.kind === "skipClick") queue.push((starts.get(index)?.end ?? index) + 1);
      if (outcome.kind === "exitLoop") queue.push(loops.find((loop) => isInsideLoop(loop, index))!.end + 1);
      if (outcome.kind === "jump") queue.push(positions.get(outcome.stepId)!);
    }
  }
  return steps.flatMap(({ step, index }, position) => actions.has(position) ? [] : [{
    code: "unreachable" as const, stepId: step.id, stepIndex: index,
    message: "Action cannot be reached by any configured match/mismatch branch (ignoring timing limits and native failures). Its condition may still be evaluated.",
  }]);
}

/** Pure, bounded advisory model. No IPC, storage writes, timers, capture, or input dispatch. */
export function simulateMacroPreview(macro: DiagnosticMacro, rawPlan: VisualPlan, choices: Readonly<Record<string, HypotheticalOutcome>> = {}, maxRuns = PREVIEW_MAX_RUNS): MacroPreview {
  const { plan, count } = validatePreviewInput(macro, rawPlan, choices, maxRuns);
  const steps = macro.steps.map((step, index) => ({ step, index })).filter(({ step }) => step.enabled);
  const positions = new Map(steps.map(({ step }, index) => [step.id, index]));
  const rules = new Map(plan.rules.filter(rule => rule.enabled).map(rule => [rule.beforeStepId, rule]));
  const findings: PreviewFinding[] = [];
  let omittedFindings = 0;
  const finding = (item: PreviewFinding) => { if (findings.length < PREVIEW_MAX_FINDINGS) findings.push(item); else omittedFindings++; };
  const loops = enabledLoops(macro.steps);
  const loopStarts = new Map(loops.map((loop) => [loop.start, loop]));
  // Null stands for a value that only a real check can read.
  const variables = new Map<string, VariableValue | null>();
  unreachableActions(steps, rules, loops).forEach(finding);
  const { useCurrentPosition = false, randomDelayMs = 0, randomRadiusPx = 0 } = "platform" in macro ? {} : macro.playback;
  const notes = [
    ...(count === null ? [`This macro runs until stopped, so the preview shows only its first runs${macro.playback.durationMs ? " or the time up to the stop-after cap" : ""}.`] : []),
    ...(randomDelayMs ? [`Times are the shortest possible. A real run adds a random wait of 0 to ${randomDelayMs} ms before each new key or button press.`] : []),
    ...(randomRadiusPx ? [`Each click lands at a random point up to ${randomRadiusPx} pixels from the position shown.`] : []),
    ...(useCurrentPosition ? ["Clicks and scrolls happen wherever the pointer is at that moment."] : []),
  ];
  const describe = (step: Step) => useCurrentPosition && (step.type === "mouseDown" || step.type === "mouseUp" || step.type === "wheel" || step.type === "click")
    ? `${stepTitle(step)} at the current pointer position` : previewStepDescription(step);
  const events: PreviewEvent[] = [];
  const held = new Map<string, { identity: string; label: string }>();
  const heldLabels = () => { const labels: string[] = []; for (const entry of held.values()) { labels.push(entry.label); if (labels.length === PREVIEW_HELD_LABEL_LIMIT) break; } return labels; };
  // Like native playback, a press that is moved or skipped takes the rest of its click with it.
  let click: { press: number; position: MatchPosition | null; end: number | undefined } | null = null;
  const enabledSteps = steps.map(({ step }) => step);
  const stepTime = (step: Step) => step.type === "wait" ? step.durationMs : Number(waitsInsideStepMs(step)) + plannedDelayMs(step, macro.playback);
  const visited = new Set<string>();
  const config = macro.playback;
  const limit = config.durationMs ? BigInt(config.durationMs) : null;
  let elapsed = 0n;
  let active = 0n;
  let completedRuns = 0;
  let run = 1;
  const emit = (kind: PreviewEventKind, description: string, start: bigint, at?: { step: Step; index: number }, ruleId?: string) => {
    events.push({ kind, description, run, startMs: String(start), endMs: String(elapsed), held: heldLabels(), heldCount: held.size,
      ...(at ? { stepId: at.step.id, stepIndex: at.index } : {}), ...(ruleId ? { ruleId } : {}), ...(variables.size ? { values: Object.fromEntries(variables) } : {}) });
  };
  const finish = (status: PreviewStatus, reason: string): MacroPreview => {
    if (held.size) finding({ code: "heldAtTerminal", run, message: `${held.size} hypothetical held input(s) remain at this preview boundary. Native cleanup would be required; no release was sent or verified.` });
    return { status, reason, events, findings, omittedFindings, elapsedMs: String(elapsed), activeMs: String(active), configuredRuns: count, completedRuns,
      held: heldLabels(), heldCount: held.size, scenarioUnvisitedStepIds: status === "complete" || status === "conditionStop" ? steps.filter(({ step }) => !visited.has(step.id)).map(({ step }) => step.id) : [], notes };
  };
  const budget = () => events.length >= PREVIEW_MAX_EVENTS;
  const wait = (duration: number | bigint, kind: PreviewEventKind, description: string, at?: { step: Step; index: number }) => {
    const requested = BigInt(duration);
    const start = elapsed;
    const remaining = limit === null ? requested : limit - active;
    const spent = requested > remaining ? remaining : requested;
    active += spent; elapsed += spent;
    if (duration > 0) emit(kind, description + (spent < requested ? " (interrupted by stop-after cap)" : ""), start, at);
    return limit !== null && active >= limit;
  };
  if (config.initialDelayMs) {
    elapsed = BigInt(config.initialDelayMs);
    emit("startDelay", `Start delay ${config.initialDelayMs} ms (outside active-time cap)`, 0n);
  }
  for (run = 1; run <= Math.min(count ?? maxRuns, maxRuns); run++) {
    let cursor = 0;
    let activeLoops: { loop: StepLoop; pass: number }[] = [];
    if (click?.end !== undefined) click = null;
    while (cursor < steps.length) {
      if (budget()) return finish("truncated", `Preview event budget reached (${PREVIEW_MAX_EVENTS}); this is not the end of the macro.`);
      if (limit !== null && active >= limit) return finish("durationLimit", "Scheduled active-time stop-after cap reached; native processing overhead is not modeled.");
      const at = steps[cursor];
      const step = at.step;
      const delay = plannedDelayMs(step, config);
      activeLoops = activeLoops.filter(({ loop }) => isInsideLoop(loop, cursor));
      if (wait(delay, "stepDelay", `Wait before step ${at.index + 1}: ${delay} ms`, at)) return finish("durationLimit", "Scheduled active-time cap interrupted the wait before this action.");
      if (budget()) return finish("truncated", "Preview event budget reached before the next condition/action; later behavior is unknown.");
      const rule = rules.get(step.id);
      if (click?.end !== undefined && cursor > click.end) click = null;
      if (click && !click.position && "x" in step) {
        emit("action", `${stepTitle(step)} skipped together with its button press`, elapsed, at);
        cursor++; continue;
      }
      let position = click?.position;
      if (rule) {
        if (held.size) {
          emit("condition", "Condition refused: a hypothetical synthetic key or button is held", elapsed, at, rule.id);
          finding({ code: "heldGuardRefusal", run, stepId: step.id, stepIndex: at.index, message: "Native visual evaluation refuses held synthetic input before capture or branching. This scenario stops here." });
          return finish("heldGuardRefusal", "Visual evaluation would be refused while synthetic input is held.");
        }
        let choice: HypotheticalOutcome | undefined;
        const compared = rule.detector.kind === "variable" ? rule.detector : null;
        const current = compared ? variables.get(compared.name) : undefined;
        if (compared && current !== null) {
          const matches = compareVariable(compared, current);
          if (matches === null) {
            emit("condition", `${describeVariableCheck(compared)}: cannot be compared, because the variable ${current === undefined ? "has no value yet" : `is ${describeValue(current)}`}`, elapsed, at, rule.id);
            return finish("variableError", "Playback would stop with an error, because a variable cannot be compared.");
          }
          choice = matches ? "match" : "mismatch";
        } else choice = Object.prototype.hasOwnProperty.call(choices, rule.id) ? choices[rule.id] : undefined;
        if (!choice) {
          emit("condition", "Awaiting an explicitly hypothetical visual outcome; nothing was checked", elapsed, at, rule.id);
          return finish("awaitingOutcome", "Choose a hypothetical outcome for this condition and rebuild the scenario.");
        }
        if (choice === "captureFailure") {
          emit("condition", "Hypothetical capture failure: no match/mismatch outcome is taken", elapsed, at, rule.id);
          return finish("captureFailure", "A capture failure stops the scenario; it is not a mismatch.");
        }
        if (choice === "timeout") {
          if (wait(rule.wait!.timeoutMs, "conditionWait", `Wait for condition until its time limit: ${rule.wait!.timeoutMs} ms`, at)) return finish("durationLimit", "Scheduled active-time cap interrupted a waiting condition.");
          if (budget()) return finish("truncated", "Preview event budget reached before the condition outcome; later behavior is unknown.");
        }
        const outcome: VisualOutcome = choice === "match" ? rule.onMatch : choice === "timeout" ? rule.wait!.onTimeout : rule.onMismatch;
        const waited = rule.wait && choice !== "timeout" ? ` after waiting up to ${rule.wait.timeoutMs} ms (waiting time is unknown and not counted)` : "";
        if (choice === "match" && rule.matchPosition) position = rule.matchPosition;
        if (rule.storeAs !== undefined) variables.set(rule.storeAs, null);
        const result = compared && current !== null ? `${describeVariableCheck(compared)}: ${choice}, because it is ${describeValue(current!)}` : `Hypothetical ${choice}${waited}`;
        emit("condition", `${result}: ${outcome.kind === "exitLoop" ? "leave the loop" : outcome.kind === "skipClick" ? "skip the whole click" : outcome.kind}${outcome.kind === "jump" ? ` to step ${steps[positions.get(outcome.stepId)!].index + 1}` : ""}`, elapsed, at, rule.id);
        if (outcome.kind === "stop") return finish("conditionStop", "Hypothetical visual outcome stops the macro before its attached action.");
        if (outcome.kind === "skip" || outcome.kind === "skipClick") {
          const end = skipsWholeClick(rule, outcome) ? clickEnd(enabledSteps, cursor, (id) => rules.has(id), stepTime) : undefined;
          if (end !== undefined) click = { press: cursor, position: null, end };
          // Skipping a loop start skips its loop.
          cursor = (loopStarts.get(cursor)?.end ?? cursor) + 1; continue;
        }
        if (outcome.kind === "exitLoop") { cursor = activeLoops[activeLoops.length - 1].loop.end + 1; continue; }
        if (outcome.kind === "jump") { cursor = positions.get(outcome.stepId)!; continue; }
        if (budget()) return finish("truncated", "Preview event budget reached before the attached action; later behavior is unknown.");
      }
      visited.add(step.id);
      if (step.type === "wait") {
        if (wait(step.durationMs, "wait", `Explicit wait ${step.durationMs} ms`, at)) return finish("durationLimit", "Scheduled active-time cap interrupted an explicit wait.");
        if (!step.durationMs) emit("wait", "Explicit wait 0 ms", elapsed, at);
      } else if (step.type === "setVariable") {
        const before = variables.get(step.name);
        const unknown = before === null && step.change.kind === "add";
        const changed = changeVariable(before ?? undefined, step.change);
        if (!unknown && "problem" in changed) {
          emit("variable", `${previewStepDescription(step)}: the variable ${changed.problem}`, elapsed, at);
          return finish("variableError", "Playback would stop with an error, because a variable cannot be changed.");
        }
        variables.set(step.name, unknown || "problem" in changed ? null : changed.value);
        emit("variable", `${previewStepDescription(step)}${unknown ? " (its value depends on the screen)" : ""}`, elapsed, at);
      } else if (step.type === "loopStart") {
        const loop = loopStarts.get(cursor);
        if (loop) activeLoops.push({ loop, pass: 1 });
        emit("loop", loop ? `Loop starts: pass 1 of at most ${loop.count}` : "This loop is off; its steps run once", elapsed, at);
      } else if (step.type === "loopEnd") {
        const inner = activeLoops[activeLoops.length - 1];
        if (inner?.loop.end === cursor && inner.pass < inner.loop.count) {
          inner.pass++;
          if (wait(LOOP_PASS_PAUSE_MS, "loop", `Back to the start of the loop: pass ${inner.pass} of at most ${inner.loop.count}`, at)) return finish("durationLimit", "Scheduled active-time cap interrupted a loop.");
          // Like native playback, a skipped press is decided again in the next pass, and a moved
          // one keeps its place until its release. For a press inside the loop, that can now be an earlier step.
          click = click?.position && [...held.values()].some(({ identity }) => identity.startsWith("button:")) ? { ...click, end: click.press <= inner.loop.start ? click.end : undefined } : null;
          cursor = inner.loop.start + 1; continue;
        }
        emit("loop", "Loop ends", elapsed, at);
      } else {
        const action = heldInputAction(step);
        if (action) {
          if (action.down) {
            const heldIdentity = macro.schemaVersion === 1 && step.type === "keyDown" ? JSON.stringify([action.identity, action.label]) : action.identity;
            let repeated = false;
            for (const entry of held.values()) {
              if (entry.identity === action.identity) { repeated = true; break; }
            }
            if (repeated) finding({ code: "repeatedHold", run, stepId: step.id, stepIndex: at.index, message: `${action.label.slice(0, 128)} goes down again before release${step.type === "keyDown" ? " (may be intentional key repeat)" : ""}.${macro.schemaVersion === 1 && !held.has(heldIdentity) ? " Windows tracking retains separate label entries; a single up removes only one." : ""}` });
            // Match Windows v1's full HeldInput::Key equality, including label.
            // KeyUp removes only the first physical-identity match, as in Rust.
            if (!held.has(heldIdentity)) held.set(heldIdentity, { identity: action.identity, label: action.label.slice(0, 128) });
          } else {
            let match: string | undefined;
            for (const [identity, entry] of held) {
              if (entry.identity === action.identity) { match = identity; break; }
            }
            if (match !== undefined) held.delete(match);
            else finding({ code: "unmatchedRelease", run, stepId: step.id, stepIndex: at.index, message: `${action.label.slice(0, 128)} goes up without a matching earlier down in this scenario.` });
          }
        }
        const press = pressedInput(step);
        if (press) {
          for (const [identity, entry] of held) {
            if (entry.identity !== press.identity) continue;
            held.delete(identity);
            finding({ code: "repeatedHold", run, stepId: step.id, stepIndex: at.index, message: `${press.label.slice(0, 128)} is already held when this step presses it, and this step releases it.` });
            break;
          }
        }
        emit("action", position && "x" in step ? `${stepTitle(step)} at ${describeMatchPosition(position)}, not at its stored position` : describe(step), elapsed, at);
        if (step.type === "mouseDown" && rule?.matchPosition) click = { press: cursor, position: rule.matchPosition, end: clickEnd(enabledSteps, cursor, (id) => rules.has(id), stepTime) };
        else if (click?.end === undefined && ![...held.values()].some(({ identity }) => identity.startsWith("button:"))) click = null;
        const waits = waitsInsideStepMs(step);
        if (waits > 0n) {
          if (budget()) return finish("truncated", "Preview event budget reached while text is typed; later behavior is unknown.");
          if (wait(waits, "wait", `Waits after typed characters ${waits} ms`, at)) return finish("durationLimit", "Scheduled active-time cap interrupted typing.");
        }
      }
      cursor++;
    }
    if (budget()) return finish("truncated", "Preview event budget reached before run completion; later behavior is unknown.");
    completedRuns++;
    emit("runEnd", `Run ${run} completed in this hypothetical scenario; held input carries across repeats`, elapsed);
    if (held.size) finding({ code: "heldAtRunEnd", run, message: `${held.size} hypothetical input(s) remain held at the end of run ${run}; they are not automatically released between repeats.` });
    if (run === count) return finish("complete", "Configured scenario completed. No native input, capture, focus, cleanup, or readiness was tested.");
    if (run === maxRuns) return finish("truncated", count === null
      ? `Preview run budget reached (${maxRuns} runs); this macro runs until stopped.`
      : `Preview run budget reached (${maxRuns} of ${count}); this is not the end of the macro.`);
    if (budget()) return finish("truncated", "Preview event budget reached before the next repeat delay.");
    if (wait(config.repeatDelayMs, "repeatDelay", `Between-run delay ${config.repeatDelayMs} ms`)) return finish("durationLimit", "Scheduled active-time cap interrupted the between-run delay.");
  }
  return finish("complete", "Empty scenario completed; no native behavior was tested.");
}
