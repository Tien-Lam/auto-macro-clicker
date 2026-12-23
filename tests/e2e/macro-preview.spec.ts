import { expect, test, type Page } from "@playwright/test";
import { AxeBuilder } from "@axe-core/playwright";
import { createEmptyMacro, createInputStep } from "../../src/macro-utils";
import type { InputStep, MacroProfile } from "../../src/types";
import type { VisualPlan, VisualRule } from "../../src/visual-conditions";

function input(type: InputStep["type"], id: string): InputStep { return { ...createInputStep(type), id }; }
function profile(...steps: InputStep[]): MacroProfile { return { ...createEmptyMacro("Preview fixture"), id: "preview-fixture", steps }; }
function condition(beforeStepId: string, change: Partial<VisualRule> = {}): VisualRule {
  return { id: "preview-rule", beforeStepId, enabled: true, detector: { kind: "image", scope: { kind: "screen" },
    reference: { width: 1, height: 1, rgbaBase64: "AQID/w==" }, thresholdPercent: 100 },
    onMatch: { kind: "continue" }, onMismatch: { kind: "stop" }, ...change };
}
async function seed(page: Page, macro: MacroProfile, rules: VisualRule[] = []) {
  const plan: VisualPlan = { schemaVersion: 2, key: { platform: "windows", macroId: macro.id }, rules };
  await page.addInitScript(({ macro, plan }) => {
    sessionStorage.setItem("mockMacros", JSON.stringify([macro]));
    localStorage.setItem(`amc-visual:windows:${macro.id}`, JSON.stringify(plan));
  }, { macro, plan });
  await page.goto("/?mockPersistMacros=1&mockCommandAudit=1");
  await expect(page.getByRole("heading", { name: macro.name, exact: true })).toBeVisible();
}
async function openPreview(page: Page) {
  const panel = page.locator(".macro-preview");
  await expect(panel.getByRole("button", { name: "Build input-free preview", includeHidden: true })).toBeEnabled();
  await panel.locator(":scope > summary").click();
  await expect(panel).toHaveAttribute("open", "");
  return panel;
}
async function storageSnapshot(page: Page) {
  return page.evaluate(() => ({ local: { ...localStorage }, session: Object.fromEntries(Object.entries(sessionStorage).filter(([key]) => key !== "mockCommandAudit")) }));
}

test("steps through keyboard and pointer events with no native calls or data writes", async ({ page }) => {
  const macro = profile(input("mouseMove", "move"), input("keyDown", "down"), input("keyUp", "up"));
  await seed(page, macro);
  const panel = await openPreview(page);
  const before = await storageSnapshot(page);
  await page.evaluate(() => sessionStorage.setItem("mockCommandAudit", "[]"));
  await panel.getByRole("button", { name: "Build input-free preview" }).click();
  await expect(panel.getByRole("status")).toContainText("Configured scenario complete");
  await expect(panel.getByRole("region", { name: "Current preview event" })).toContainText("Windows desktop pixels");
  const next = panel.getByRole("button", { name: "Next preview event", exact: true });
  await next.focus(); await page.keyboard.press("Enter");
  await expect(panel.getByRole("region", { name: "Current preview event" })).toContainText("A down");
  await expect(panel.getByRole("region", { name: "Current preview event" })).toContainText("after event: A");
  await next.focus(); await page.keyboard.press("Enter");
  await expect(panel.getByRole("region", { name: "Current preview event" })).toContainText("after event: None");
  await panel.getByRole("button", { name: "Show current preview step" }).click();
  await expect(page.getByLabel("Select step 3", { exact: true })).toBeChecked();
  const calls = await page.evaluate(() => JSON.parse(sessionStorage.getItem("mockCommandAudit")!));
  expect(calls).toEqual([]);
  expect(await storageSnapshot(page)).toEqual(before);
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");
});

test("hypothetical match, mismatch jump, and capture failure never check the screen", async ({ page }) => {
  const macro = profile(input("mouseMove", "first"), input("mouseMove", "middle"), input("mouseMove", "last"));
  await seed(page, macro, [condition("first", { onMismatch: { kind: "jump", stepId: "last" } })]);
  const panel = await openPreview(page);
  const build = panel.getByRole("button", { name: "Build input-free preview" });
  const outcome = panel.getByLabel("Hypothetical outcome for condition 1 (before step 1)");
  await page.evaluate(() => sessionStorage.setItem("mockCommandAudit", "[]"));
  await build.click();
  await expect(panel.getByRole("status")).toContainText("Awaiting hypothetical outcome");
  await outcome.selectOption("mismatch");
  await expect(panel.getByRole("region", { name: "Current preview event" })).toHaveCount(0);
  await build.click();
  await expect(panel.getByRole("status")).toContainText("Configured scenario complete");
  await panel.getByRole("button", { name: "Next preview event", exact: true }).click();
  await expect(panel.getByRole("region", { name: "Current preview event" })).toContainText("Step 3");
  await outcome.selectOption("captureFailure"); await build.click();
  await expect(panel.getByRole("status")).toContainText("Hypothetical capture failure");
  await expect(panel.getByRole("region", { name: "Current preview event" })).toContainText("no match/mismatch outcome");
  await outcome.selectOption("match"); await build.click();
  await expect(panel.getByRole("status")).toContainText("Configured scenario complete");
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("mockCommandAudit")!))).toEqual([]);
});

test("saved and unsaved visual sources are distinct and changing editor input invalidates the trace", async ({ page }) => {
  const macro = profile(input("mouseMove", "first"), input("mouseMove", "next"));
  await seed(page, macro, [condition("first")]);
  await page.getByText("Visual conditions (1)", { exact: true }).click();
  await page.getByRole("combobox", { name: "On mismatch", exact: true }).selectOption("skip");
  const originalPlan = await page.evaluate(() => localStorage.getItem("amc-visual:windows:preview-fixture"));
  const panel = await openPreview(page);
  await panel.getByLabel("Hypothetical outcome for condition 1 (before step 1)").selectOption("mismatch");
  await panel.getByRole("button", { name: "Build input-free preview" }).click();
  await expect(panel.getByRole("status")).toContainText("Hypothetical condition stop");
  await panel.getByLabel("Preview visual source").selectOption("draft");
  await expect(panel).toContainText("Current visual draft (unsaved)");
  await expect(panel.getByLabel("Hypothetical outcome for condition 1 (before step 1)")).toHaveValue("");
  await panel.getByLabel("Hypothetical outcome for condition 1 (before step 1)").selectOption("mismatch");
  await panel.getByRole("button", { name: "Build input-free preview" }).click();
  await expect(panel.getByRole("status")).toContainText("Configured scenario complete");
  await page.getByLabel("Name", { exact: true }).fill("Unsaved renamed preview");
  await expect(panel.getByRole("region", { name: "Current preview event" })).toHaveCount(0);
  expect(await page.evaluate(() => localStorage.getItem("amc-visual:windows:preview-fixture"))).toBe(originalPlan);
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("mockMacros")!)[0].name)).toBe("Preview fixture");
});

test("hypotheses use own properties even for prototype-shaped imported rule IDs", async ({ page }) => {
  const macro = profile(input("mouseMove", "first"));
  await seed(page, macro, [condition("first", { id: "__proto__" })]);
  const panel = await openPreview(page);
  const outcome = panel.getByLabel("Hypothetical outcome for condition 1 (before step 1)");
  await expect(outcome).toHaveValue("");
  await outcome.selectOption("match");
  await panel.getByRole("button", { name: "Build input-free preview" }).click();
  await expect(panel.getByRole("status")).toContainText("Configured scenario complete");
  await outcome.selectOption("");
  await panel.getByRole("button", { name: "Build input-free preview" }).click();
  await expect(panel.getByRole("status")).toContainText("Awaiting hypothetical outcome");
});

test("shows held-input guard refusal and does not pretend terminal cleanup occurred", async ({ page }) => {
  await seed(page, profile(input("keyDown", "down"), input("keyUp", "up")), [condition("up")]);
  const panel = await openPreview(page);
  await panel.getByLabel("Hypothetical outcome for condition 1 (before step 2)").selectOption("match");
  await panel.getByRole("button", { name: "Build input-free preview" }).click();
  await expect(panel.getByRole("status")).toContainText("Hypothetical held-input refusal");
  await expect(panel).toContainText("1 (no cleanup sent or verified)");
  await panel.locator(".preview-findings > summary").click();
  await expect(panel).toContainText("before capture or branching");
});

test("reports unreachable actions, truncation, and paginates bounded traces", async ({ page }) => {
  const macro = profile(...Array.from({ length: 30 }, (_, index) => input("mouseMove", `step-${index}`)));
  macro.playback.repeatCount = 100;
  await seed(page, macro, [condition("step-0", { onMatch: { kind: "jump", stepId: "step-2" }, onMismatch: { kind: "jump", stepId: "step-2" } })]);
  const panel = await openPreview(page);
  await panel.getByLabel("Preview run budget").fill("2");
  await panel.getByLabel("Hypothetical outcome for condition 1 (before step 1)").selectOption("match");
  await panel.getByRole("button", { name: "Build input-free preview" }).click();
  await expect(panel.getByRole("status")).toContainText("Preview truncated — not complete");
  await expect(panel).toContainText("2 of 100");
  await panel.locator(".preview-findings > summary").click();
  await expect(panel.getByText(/Action cannot be reached by any configured/)).toHaveCount(2);
  await panel.locator(".preview-trace > summary").click();
  await expect(panel.locator(".preview-trace li")).toHaveCount(25);
  await panel.getByRole("button", { name: "Next trace page" }).click();
  await expect(panel.locator(".preview-trace > summary")).toContainText("page 2");
  await expect(panel.getByRole("region", { name: "Current preview event" })).toContainText("Event 26");
});

test("corrupt stored guards block preview without a guard-free fallback", async ({ page }) => {
  const macro = profile(input("mouseMove", "first"));
  await page.addInitScript(macro => {
    sessionStorage.setItem("mockMacros", JSON.stringify([macro]));
    localStorage.setItem("amc-visual:windows:preview-fixture", '{"schemaVersion":99}');
  }, macro);
  await page.goto("/?mockPersistMacros=1&mockCommandAudit=1");
  await expect(page.getByRole("heading", { name: "Preview fixture", exact: true })).toBeVisible();
  const panel = page.locator(".macro-preview");
  await panel.locator(":scope > summary").click();
  await expect(panel.getByRole("alert")).toContainText("No guard-free fallback");
  await expect(panel.getByRole("button", { name: "Build input-free preview" })).toBeDisabled();
});

for (const host of ["macos", "windows"]) {
  test(`previews inactive Mac profiles read-only on ${host} without target selection`, async ({ page }) => {
    await page.goto(`/?mockPlatform=${host}&mockForeignSchemaV2=1&mockCommandAudit=1`);
    await page.getByRole("button", { name: "MacBook editing macro, inactive schema v2 macos macro", exact: true }).click();
    const panel = await openPreview(page);
    await page.evaluate(() => sessionStorage.setItem("mockCommandAudit", "[]"));
    await panel.getByRole("button", { name: "Build input-free preview" }).click();
    await expect(panel.getByRole("status")).toContainText("Configured scenario complete");
    await expect(panel).toContainText("Inactive profiles stay inactive");
    await expect(panel.getByRole("region", { name: "Current preview event" })).toContainText("Scheduled interval");
    expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("mockCommandAudit")!))).toEqual([]);
  });
}

for (const theme of ["light", "dark", "oled"]) {
  test(`preview scenario, trace, and diagnostics preserve ${theme} accessibility at minimum size`, async ({ page }) => {
    await page.setViewportSize({ width: 1040, height: 680 });
    await page.addInitScript(theme => localStorage.setItem("auto-macro-clicker-theme", theme), theme);
    const macro = profile(input("mouseMove", "first"), input("mouseMove", "last"));
    await seed(page, macro, [condition("first")]);
    const panel = await openPreview(page);
    await panel.getByLabel("Hypothetical outcome for condition 1 (before step 1)").selectOption("match");
    await panel.getByRole("button", { name: "Build input-free preview" }).click();
    await panel.locator(".preview-trace > summary").click();
    await panel.locator(".preview-findings > summary").click();
    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"]).analyze();
    expect(results.violations.map(({ id, nodes }) => ({ id, targets: nodes.map(node => node.target) }))).toEqual([]);
    expect(await page.evaluate(() => [".sidebar", ".main-panel", ".inspector"].filter(selector => {
      const element = document.querySelector(selector)!; return element.scrollWidth > element.clientWidth + 1;
    }))).toEqual([]);
    for (const name of ["Record", "Run", "Stop playback"]) {
      const button = name === "Stop playback" ? page.getByTitle(name) : page.getByRole("button", { name, exact: true });
      await expect(button).toBeInViewport();
    }
    const next = panel.getByRole("button", { name: "Next preview event", exact: true });
    await next.focus(); await page.keyboard.press("Enter");
    await expect(panel.getByRole("region", { name: "Current preview event" })).toContainText("Event 2");
  });
}

for (const route of [
  { query: "", selection: null },
  { query: "mockForeignSchemaV2=1", selection: "MacBook editing macro, inactive schema v2 macos macro" },
  { query: "mockPlatform=macos&mockForeignSchemaV1=1", selection: "Legacy Windows macro, inactive schema v1 windows macro" },
]) {
  test(`injected emergency stop clears preview on ${route.selection ?? "the active editor"}`, async ({ page }) => {
    await page.goto(`/?mockEmergencyStopDuringStartRecording=1&mockCommandAudit=1&${route.query}`);
    if (route.selection) await page.getByRole("button", { name: route.selection, exact: true }).click();
    const panel = await openPreview(page);
    const before = await storageSnapshot(page);
    await page.evaluate(() => sessionStorage.setItem("mockCommandAudit", "[]"));
    await panel.getByRole("button", { name: "Build input-free preview" }).click();
    await expect(panel.getByRole("status")).toContainText("Configured scenario complete");
    expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("mockCommandAudit")!))).toEqual([]);
    expect(await storageSnapshot(page)).toEqual(before);
    // Existing fault injection emits an emergency event without starting input.
    // This is a mocked event stimulus, not an action taken by the preview.
    await page.evaluate(async () => {
      const modulePath = "/src/ipc.mock.ts";
      const mock = await import(modulePath);
      await mock.invoke("start_recording", { expectedEmergencyGeneration: 0 }).catch(() => undefined);
    });
    await expect(page.locator(".status-message")).toContainText("Emergency stop");
    await expect(panel.getByRole("region", { name: "Current preview event" })).toHaveCount(0);
    await expect(panel.locator(".preview-trace")).toHaveCount(0);
  });
}

test("switching macros and changing the run budget invalidate an existing scenario", async ({ page }) => {
  await page.goto("/");
  const panel = await openPreview(page);
  await panel.getByRole("button", { name: "Build input-free preview" }).click();
  await expect(panel.getByRole("status")).toContainText("Configured scenario complete");
  await panel.getByLabel("Preview run budget").fill("2");
  await expect(panel.getByRole("region", { name: "Current preview event" })).toHaveCount(0);
  await panel.getByRole("button", { name: "Build input-free preview" }).click();
  await expect(panel.getByRole("region", { name: "Current preview event" })).toHaveCount(1);
  await page.getByRole("button", { name: "Create macro", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Macro 2", exact: true })).toBeVisible();
  await expect(panel.getByRole("region", { name: "Current preview event" })).toHaveCount(0);
});
