import { expect, test, type Page } from "@playwright/test";
import type { MacroProfile } from "../../src/types";

const metadataKey = "amc-library-organization-v1";
const activeKey = (id: string) => `active:${JSON.stringify(id)}`;
const inactiveKey = (storageKey: string) => `inactive:${JSON.stringify(storageKey)}`;

function profile(id: string, name: string, count: number, updatedAt: string): MacroProfile {
  return {
    schemaVersion: 1, id, name, target: { kind: "global" }, trigger: { kind: "manual" },
    playback: { repeatCount: 1, durationMs: null, initialDelayMs: 0, repeatDelayMs: 0,
      timingMode: "recorded", fixedStepDelayMs: 40 },
    steps: Array.from({ length: count }, (_, index) => ({ type: "wait", id: `${id}-step-${index}`,
      enabled: true, delayMs: 0, durationMs: 20 + index })),
    notes: "Keep these notes", createdAt: "2025-01-01T00:00:00Z", updatedAt,
  };
}

const alpha = profile("library-alpha", "Alpha routine", 2, "2025-02-01T00:00:00Z");
const beta = profile("library-beta", "Beta routine", 3, "2026-02-01T00:00:00Z");

async function seed(page: Page, macros: MacroProfile[], metadata?: string, visualPlan?: unknown) {
  await page.addInitScript(({ macros: initialMacros, metadata: initialMetadata, visualPlan: initialPlan, key }) => {
    if (sessionStorage.getItem("library-features-seeded")) return;
    sessionStorage.setItem("library-features-seeded", "yes");
    sessionStorage.setItem("mockMacros", JSON.stringify(initialMacros));
    if (initialMetadata !== undefined) localStorage.setItem(key, initialMetadata);
    if (initialPlan !== undefined) {
      const plan = initialPlan as { key: { macroId: string; platform: string } };
      localStorage.setItem(`amc-visual:${plan.key.platform}:${plan.key.macroId}`, JSON.stringify(plan));
    }
  }, { macros, metadata, visualPlan, key: metadataKey });
}

test("favorites and normalized tags persist after reload and drive library filtering", async ({ page }) => {
  await seed(page, [alpha, beta]);
  await page.goto("/?mockPersistMacros=1");
  await page.locator(".macro-item", { hasText: "Alpha routine" }).click();
  await page.getByRole("button", { name: "Add Alpha routine to favorites" }).click();
  await page.getByRole("textbox", { name: "Tags", exact: true }).fill(" Work , work, Daily tasks ");
  await page.getByRole("button", { name: "Apply tags" }).click();
  await expect(page.getByRole("textbox", { name: "Tags", exact: true })).toHaveValue("Work, Daily tasks");
  await expect(page.getByText(/Ordinary macro JSON omits organization; complete bundles can optionally include it/)).toBeVisible();
  await page.getByRole("checkbox", { name: "Favorites only" }).check();
  await expect(page.locator(".macro-item")).toHaveCount(1);
  await expect(page.locator(".macro-item")).toContainText("Alpha routine");
  await page.getByPlaceholder("Search macros").fill("daily alpha");
  await expect(page.locator(".macro-item")).toHaveCount(1);
  await page.reload();
  await page.locator(".macro-item", { hasText: "Alpha routine" }).click();
  await expect(page.getByRole("button", { name: "Remove Alpha routine from favorites" })).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByRole("textbox", { name: "Tags", exact: true })).toHaveValue("Work, Daily tasks");
  await page.getByRole("checkbox", { name: "Favorites only" }).check();
  await page.getByPlaceholder("Search macros").fill("work");
  await expect(page.locator(".macro-item")).toHaveCount(1);
  const saved = await page.evaluate((key) => JSON.parse(localStorage.getItem(key)!), metadataKey);
  expect(saved.entries[activeKey(alpha.id)]).toEqual({ favorite: true, tags: ["Work", "Daily tasks"] });
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("mockMacros")!))).toEqual([alpha, beta]);
});

test("sorts active and inactive library entries together and keeps unknown counts last", async ({ page }) => {
  await seed(page, [beta, alpha]);
  await page.goto("/?mockPersistMacros=1&mockForeignSchemaV2=1");
  const names = page.locator(".macro-item .macro-name");
  await page.getByRole("combobox", { name: "Sort library" }).selectOption("name");
  await expect(names).toHaveText(["Alpha routine", "Beta routine", "MacBook editing macro"]);
  await page.getByRole("combobox", { name: "Sort library" }).selectOption("recent");
  await expect(names).toHaveText(["Beta routine", "Alpha routine", "MacBook editing macro"]);
  await page.getByRole("combobox", { name: "Sort library" }).selectOption("steps");
  await expect(names).toHaveText(["Beta routine", "Alpha routine", "MacBook editing macro"]);
  await page.getByPlaceholder("Search macros").fill("macos");
  await expect(names).toHaveText(["MacBook editing macro"]);
});

test("active and inactive macros with the same embedded ID keep independent organization", async ({ page }) => {
  const sameId = profile("mock-foreign-macos-v2", "Active collision", 1, "2026-01-01T00:00:00Z");
  await seed(page, [sameId]);
  await page.goto("/?mockPersistMacros=1&mockForeignSchemaV2=1");
  await page.locator(".macro-item", { hasText: "Active collision" }).click();
  await page.getByRole("button", { name: "Add Active collision to favorites" }).click();
  await page.getByRole("textbox", { name: "Tags", exact: true }).fill("Local active");
  await page.getByRole("button", { name: "Apply tags" }).click();
  await page.getByRole("button", { name: "MacBook editing macro, inactive schema v2 macos macro" }).click();
  await expect(page.getByRole("button", { name: "Add MacBook editing macro to favorites" })).toHaveAttribute("aria-pressed", "false");
  await expect(page.getByRole("textbox", { name: "Tags", exact: true })).toHaveValue("");
  await page.getByRole("textbox", { name: "Tags", exact: true }).fill("Foreign archive");
  await page.getByRole("button", { name: "Apply tags" }).click();
  await page.getByRole("checkbox", { name: "Favorites only" }).check();
  await expect(page.locator(".macro-item")).toHaveCount(1);
  await expect(page.locator(".macro-item")).toContainText("Active collision");
  await page.getByRole("checkbox", { name: "Favorites only" }).uncheck();
  await page.getByPlaceholder("Search macros").fill("foreign archive");
  await expect(page.locator(".macro-item")).toHaveCount(1);
  await expect(page.locator(".macro-item")).toContainText("MacBook editing macro");
  await page.reload();
  const saved = await page.evaluate((key) => JSON.parse(localStorage.getItem(key)!), metadataKey);
  expect(saved.entries[activeKey(sameId.id)]).toEqual({ favorite: true, tags: ["Local active"] });
  expect(saved.entries[inactiveKey("mock:mock-foreign-macos-v2")]).toEqual({ favorite: false, tags: ["Foreign archive"] });
});

for (const [label, raw] of [["malformed", "{"], ["future", JSON.stringify({ version: 2, entries: { future: { retain: true } } })]]) {
  test(`preserves ${label} saved metadata and announces session-only changes`, async ({ page }) => {
    await seed(page, [alpha], raw);
    await page.goto("/?mockPersistMacros=1");
    await expect(page.getByRole("alert")).toContainText("saved data will not be overwritten");
    await page.getByRole("button", { name: "Add Alpha routine to favorites" }).click();
    await expect(page.getByRole("button", { name: "Remove Alpha routine from favorites" })).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByRole("alert")).toContainText("session-only");
    expect(await page.evaluate((key) => localStorage.getItem(key), metadataKey)).toBe(raw);
    await page.reload();
    await expect(page.getByRole("button", { name: "Add Alpha routine to favorites" })).toHaveAttribute("aria-pressed", "false");
    expect(await page.evaluate((key) => localStorage.getItem(key), metadataKey)).toBe(raw);
  });
}

test("storage write failures leave organization usable with an honest session-only warning", async ({ page }) => {
  await seed(page, [alpha]);
  await page.goto("/?mockPersistMacros=1");
  await expect(page.getByRole("button", { name: "Add Alpha routine to favorites" })).toBeEnabled();
  await page.evaluate((key) => {
    const original = Storage.prototype.setItem;
    Storage.prototype.setItem = function (storageKey, value) {
      if (storageKey === key) throw new DOMException("Quota reached", "QuotaExceededError");
      original.call(this, storageKey, value);
    };
  }, metadataKey);
  await page.getByRole("button", { name: "Add Alpha routine to favorites" }).click();
  await expect(page.getByRole("button", { name: "Remove Alpha routine from favorites" })).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByRole("alert")).toContainText("could not be saved on this device");
  await page.getByRole("checkbox", { name: "Favorites only" }).check();
  await expect(page.locator(".macro-item")).toHaveCount(1);
  expect(await page.evaluate((key) => localStorage.getItem(key), metadataKey)).toBeNull();
});

test("duplicates a macro with manual trigger, original target and steps, and only its saved visual plan", async ({ page }) => {
  const source: MacroProfile = { ...alpha, trigger: { kind: "hotkey", combo: "Ctrl+Alt+P" }, target: {
    kind: "window", hwnd: 1001, processId: 101, exeName: "notepad.exe", exePath: "C:\\Windows\\notepad.exe",
    processStartedAt: "2026-01-01T00:00:00Z", title: "Untitled - Notepad",
  } };
  const visualPlan = { schemaVersion: 1, key: { platform: "windows", macroId: source.id }, rules: [{
    id: "saved-condition", beforeStepId: source.steps[0].id, enabled: true,
    scope: { kind: "screen" }, reference: { width: 1, height: 1, rgbaBase64: "ZGRk/w==" },
    thresholdPercent: 91, onMatch: { kind: "continue" }, onMismatch: { kind: "stop" },
  }] };
  await seed(page, [source], undefined, visualPlan);
  await page.goto("/?mockPersistMacros=1");
  await page.getByText("Visual conditions (1)", { exact: true }).click();
  await page.getByLabel("Minimum similarity (%)").fill("83");
  await page.getByRole("button", { name: "Duplicate macro", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Alpha routine copy", exact: true })).toBeVisible();
  await expect(page.locator(".status-message")).toContainText("trigger is manual");
  const saved = await page.evaluate(() => JSON.parse(sessionStorage.getItem("mockMacros")!) as MacroProfile[]);
  expect(saved).toHaveLength(2);
  expect(saved.find((item) => item.id === source.id)).toEqual(source);
  const duplicate = saved.find((item) => item.id !== source.id)!;
  expect(duplicate.id).not.toBe(source.id);
  expect(duplicate.trigger).toEqual({ kind: "manual" });
  expect(duplicate.target).toEqual(source.target);
  expect(duplicate.steps).toEqual(source.steps);
  expect(duplicate.playback).toEqual(source.playback);
  expect(duplicate.notes).toBe(source.notes);
  const copiedPlan = await page.evaluate((id) => JSON.parse(localStorage.getItem(`amc-visual:windows:${id}`)!), duplicate.id);
  expect(copiedPlan).toEqual({ ...visualPlan, key: { platform: "windows", macroId: duplicate.id } });
  await page.reload();
  await page.locator(".macro-item", { hasText: "Alpha routine copy" }).click();
  await expect(page.getByRole("heading", { name: "Alpha routine copy", exact: true })).toBeVisible();
  await page.getByText("Visual conditions (1)", { exact: true }).click();
  await expect(page.getByLabel("Minimum similarity (%)")).toHaveValue("91");
});

test("refuses to expose a duplicate if copying its saved visual guards fails", async ({ page }) => {
  await seed(page, [alpha]);
  await page.goto("/?mockPersistMacros=1");
  await expect(page.getByRole("button", { name: "Duplicate macro", exact: true })).toBeEnabled();
  await page.evaluate(async () => {
    const modulePath = "/src/ipc.mock.ts";
    const mock = await import(modulePath);
    (window as Window & { __TAURI_INTERNALS__?: { invoke: (command: string, args?: Record<string, unknown>) => Promise<unknown> } })
      .__TAURI_INTERNALS__ = { invoke: async (command, args) => {
        if (command === "save_visual_conditions") throw new Error("Visual guards could not be saved");
        return mock.invoke(command, args);
      } };
  });
  await page.getByRole("button", { name: "Duplicate macro", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("Visual guards could not be saved");
  await expect(page.locator(".macro-item")).toHaveCount(1);
  await expect(page.getByRole("heading", { name: "Alpha routine", exact: true })).toBeVisible();
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("mockMacros")!))).toEqual([alpha]);
});
