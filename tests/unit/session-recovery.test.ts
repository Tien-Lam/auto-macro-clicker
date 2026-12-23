import { describe, expect, it } from "vitest";
import { createEmptyMacro, createInputStep } from "../../src/macro-utils";
import { RECOVERY_ENTRY_LIMIT, RECOVERY_LIMIT, editorConfiguration, encodeRecoverySnapshot, parseRecoverySnapshot, recoverableConfiguration, recoverySourceRevision } from "../../src/session-recovery";
import type { RecoveryEntry } from "../../src/session-recovery";

function configuration(): RecoveryEntry {
  const macro = createEmptyMacro("Source");
  return { kind: "configuration", id: `configuration:${macro.id}`, sourceId: macro.id,
    sourceRevision: recoverySourceRevision(macro), label: macro.name, draft: { ...editorConfiguration(macro), notes: "Unsaved" } };
}
describe("device-local unsaved recovery", () => {
  it("round trips validated configuration without generating new IDs or activation", async () => {
    const entry = configuration();
    expect(await parseRecoverySnapshot(encodeRecoverySnapshot([entry]))).toEqual([entry]);
  });
  it("reads a condition draft that 1.1.0 left behind", async () => {
    const plan = { schemaVersion: 1, key: { platform: "windows", macroId: "macro" }, rules: [{ id: "rule", beforeStepId: "a", enabled: true,
      scope: { kind: "screen" }, reference: { width: 1, height: 1, rgbaBase64: "AQID/w==" }, thresholdPercent: 95, onMatch: { kind: "continue" }, onMismatch: { kind: "stop" } }] };
    const entry = { id: "visual:windows:macro", sourceId: "macro", sourceRevision: recoverySourceRevision(createEmptyMacro("Source")), label: "windows macro macro", kind: "visual",
      draft: { plan, area: { x: 0, y: 0, width: 1, height: 1 }, ruleId: "rule" }, sourcePlan: { ...plan, rules: [] } };
    const [recovered] = await parseRecoverySnapshot(JSON.stringify({ version: 1, entries: [entry] }));
    if (recovered.kind !== "visual") throw new Error("Unexpected recovery kind");
    // Written back unchanged, so that 1.1.0 keeps access to the whole snapshot.
    expect(JSON.parse(encodeRecoverySnapshot([recovered])).entries).toEqual([entry]);
    expect(recovered.draft.plan.rules[0].detector.kind).toBe("image");
    expect(await parseRecoverySnapshot(encodeRecoverySnapshot([recovered]))).toEqual([recovered]);
  });
  it("rejects unknown/future fields, duplicate fields, corrupt JSON, and duplicate identities", async () => {
    const entry = configuration();
    for (const raw of ["{", '{"version":2,"entries":[]}', '{"version":1,"version":1,"entries":[]}', JSON.stringify({version:1,entries:[{...entry,recording:true}]}), JSON.stringify({version:1,entries:[entry,entry]})]) await expect(parseRecoverySnapshot(raw)).rejects.toThrow();
  });
  it("rejects unsupported behavior instead of coercing it", async () => {
    const entry = configuration();
    expect(entry.kind).toBe("configuration");
    if (entry.kind !== "configuration") return;
    for (const draft of [{...entry.draft,target:{kind:"background"}}, {...entry.draft,trigger:{kind:"hotkey",combo:"Ctrl+Alt+Esc"}}, {...entry.draft,playback:{...entry.draft.playback,repeatCount:0}}, {...entry.draft,target:{kind:"global",hwnd:123}}, {...entry.draft,notes:42}]) await expect(parseRecoverySnapshot(JSON.stringify({version:1,entries:[{...entry,draft}]}))).rejects.toThrow();
  });
  it("bounds payload size and draft count", async () => {
    expect(() => encodeRecoverySnapshot(Array.from({length:RECOVERY_ENTRY_LIMIT+1}, configuration))).toThrow();
    await expect(parseRecoverySnapshot(" ".repeat(RECOVERY_LIMIT+1))).rejects.toThrow(/limit/);
  });
  it("validates unsaved step editor state strictly", async () => {
    const source = configuration();
    const step = createInputStep("wait");
    const entry: RecoveryEntry = { ...source, kind:"step", id:`step:${source.sourceId}`, draft:{step,editor:{mode:"insert",index:0}} };
    expect(await parseRecoverySnapshot(encodeRecoverySnapshot([entry]))).toEqual([entry]);
    await expect(parseRecoverySnapshot(JSON.stringify({version:1,entries:[{...entry,draft:{step:{...step,type:"future"},editor:{mode:"insert",index:0}}}]}))).rejects.toThrow();
  });
  it("full source comparisons detect edits with reused timestamps and ignore property order", () => {
    const macro = createEmptyMacro();
    expect(recoverySourceRevision(macro)).not.toBe(recoverySourceRevision({...macro,notes:"changed"}));
    expect(recoverySourceRevision({a:1,b:{x:2,y:3}})).toBe(recoverySourceRevision({b:{y:3,x:2},a:1}));
  });
  it("keeps other edits recoverable while a hotkey is only partly typed", () => {
    const source = createEmptyMacro("Source");
    const draft = { ...source, notes: "Unsaved", trigger: { kind: "hotkey" as const, combo: "Ctrl+" } };
    expect(recoverableConfiguration(draft, source)).toEqual({ ...editorConfiguration(source), notes: "Unsaved" });
    const complete = { ...draft, trigger: { kind: "hotkey" as const, combo: "Ctrl+Alt+P" } };
    expect(recoverableConfiguration(complete, source)).toEqual(editorConfiguration(complete));
  });
});
