import { readFile } from "node:fs/promises";
import { expect, test, type Page } from "@playwright/test";
import { AxeBuilder } from "@axe-core/playwright";

async function openMacDraft(page: Page, candidate = false) {
  await page.goto(`/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1${candidate ? "&mockLocalDevelopment=1" : ""}`);
  await page.getByRole("button", { name: "MacBook editing macro, inactive schema v2 macos macro" }).click();
  await expect(page.getByRole("heading", { name: "MacBook editing macro" })).toBeVisible();
}

async function downloadProfile(page: Page, name: "Export draft" | "Export unchanged") {
  const pending = page.waitForEvent("download");
  await page.getByRole("button", { name, exact: true }).click();
  const path = await (await pending).path();
  return JSON.parse(await readFile(path!, "utf8"));
}

test("Mac draft supports copy, paste, duplicate and keyboard history without changing stored data", async ({ page }) => {
  await openMacDraft(page);
  const rows = page.locator(".schema-v2-row");
  const count = await rows.count();
  await page.getByRole("button", { name: "Copy draft input", exact: true }).click();
  await expect(page.getByRole("button", { name: "Paste draft input", exact: true })).toBeEnabled();
  await page.getByRole("button", { name: "Paste draft input", exact: true }).click();
  await expect(rows).toHaveCount(count + 1);
  const pasted = await downloadProfile(page, "Export draft");
  expect(pasted.steps[1].id).not.toBe(pasted.steps[0].id);
  expect(pasted.steps[1].key).toEqual(pasted.steps[0].key);
  await page.getByRole("button", { name: "Duplicate draft input", exact: true }).click();
  await expect(rows).toHaveCount(count + 2);
  await page.getByRole("button", { name: "Undo draft timeline edit" }).focus();
  await page.keyboard.press("Control+z");
  await expect(rows).toHaveCount(count + 1);
  await page.keyboard.press("Control+Shift+z");
  await expect(rows).toHaveCount(count + 2);
  const unchanged = await downloadProfile(page, "Export unchanged");
  expect(unchanged.steps).toHaveLength(count);
  await page.reload();
  await page.getByRole("button", { name: "MacBook editing macro, inactive schema v2 macos macro" }).click();
  await expect(rows).toHaveCount(count);
  await expect(page.getByRole("button", { name: "Undo draft timeline edit" })).toBeDisabled();
});

test("Mac draft bulk timing previews all selected fields and preserves target across undo", async ({ page }) => {
  await openMacDraft(page);
  await page.getByRole("button", { name: "Draft bulk timing", exact: true }).click();
  await page.getByLabel("Apply to all draft steps").check();
  await page.getByLabel("Draft timing operation").selectOption("set");
  await page.getByLabel("Draft timing milliseconds").fill("25");
  await expect(page.getByRole("button", { name: "Apply draft timing" })).toBeEnabled();
  await page.getByRole("button", { name: "Apply draft timing" }).click();
  const adjusted = await downloadProfile(page, "Export draft");
  expect(adjusted.steps.every((step: { type: string; delayMs: number; durationMs?: number }) =>
    step.type === "wait" ? step.durationMs === 25 : step.delayMs === 25)).toBe(true);
  const target = page.getByRole("combobox", { name: "Mac target window" });
  const targetId = await target.locator("option", { hasText: "Editor · Window 1" }).getAttribute("value");
  await target.selectOption(targetId!);
  await page.getByRole("button", { name: "Undo draft timeline edit" }).click();
  await expect(target).toHaveValue(targetId!);
  const restored = await downloadProfile(page, "Export draft");
  expect(restored.target.kind).toBe("window");
  expect(restored.steps.some((step: { delayMs: number }) => step.delayMs !== 25)).toBe(true);
});

test("foreign drafts stay read-only and native recording locks draft editing and resets history", async ({ page }) => {
  await page.goto("/?mockForeignSchemaV2=1");
  await page.getByRole("button", { name: "MacBook editing macro, inactive schema v2 macos macro" }).click();
  for (const name of ["Copy draft input", "Paste draft input", "Duplicate draft input", "Draft bulk timing"]) {
    await expect(page.getByRole("button", { name, exact: true })).toBeDisabled();
  }
  await openMacDraft(page, true);
  await page.getByRole("button", { name: "Duplicate draft input", exact: true }).click();
  await expect(page.getByRole("button", { name: "Undo draft timeline edit" })).toBeEnabled();
  await page.getByRole("button", { name: "Record", exact: true }).click();
  await expect(page.getByRole("button", { name: "Duplicate draft input", exact: true })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Undo draft timeline edit" })).toBeDisabled();
  await page.getByRole("button", { name: "Stop recording", exact: true }).click();
  await expect(page.getByRole("button", { name: "Duplicate draft input", exact: true })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Undo draft timeline edit" })).toBeDisabled();
});

test("switching Mac drafts releases old target selection without a stale response unlocking a newer request", async ({ page }) => {
  await page.goto("/?mockPlatform=macos&mockForeignSchemaV2=1&mockMultipleForeignSchemaV2=1&mockMacTargets=1&mockTargetSelectionDelayMs=1000");
  await page.getByRole("button", { name: "MacBook editing macro, inactive schema v2 macos macro" }).click();
  const target = page.getByRole("combobox", { name: "Mac target window" });
  const targetId = await target.locator("option", { hasText: "Editor · Window 1" }).getAttribute("value");
  await target.selectOption(targetId!);
  await page.getByRole("button", { name: "MacBook review macro, inactive schema v2 macos macro" }).click();
  await expect(page.getByRole("heading", { name: "MacBook review macro" })).toBeVisible();
  await expect(target).toBeEnabled();
  await expect(page.getByRole("button", { name: "Copy draft input", exact: true })).toBeEnabled();
  // The old request resolves between the new request's start and completion.
  await page.waitForTimeout(300);
  await target.selectOption(targetId!);
  await expect(target).toBeDisabled();
  await page.waitForTimeout(750);
  await expect(target).toBeDisabled();
  await expect(target).toBeEnabled();
  await expect(target).toHaveValue(targetId!);
  await expect(page.getByRole("button", { name: "Copy draft input", exact: true })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Undo draft timeline edit" })).toBeDisabled();
});

test("expanded Mac bulk timing stays scrollable above the native footer at minimum size in all themes", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: 1040, height: 680 });
  await openMacDraft(page, true);
  const record = page.getByRole("button", { name: "Record", exact: true });
  const recordBefore = await record.boundingBox();
  await page.getByRole("button", { name: "Draft bulk timing", exact: true }).click();
  await page.getByLabel("Apply to all draft steps").check();
  await page.getByLabel("Draft timing multiplier").fill("2");
  const apply = page.getByRole("button", { name: "Apply draft timing", exact: true });
  await expect(apply).toBeEnabled();
  for (const theme of ["light", "dark", "oled"] as const) {
    if (theme !== "light") await page.getByRole("button", { name: `Use ${theme === "oled" ? "OLED" : theme} theme` }).click();
    await apply.scrollIntoViewIfNeeded();
    const bounds = await page.evaluate(() => {
      const timeline = document.querySelector(".schema-v2-timeline")!;
      const footer = document.querySelector(".status-bar")!;
      const timelineBounds = timeline.getBoundingClientRect();
      const footerBounds = footer.getBoundingClientRect();
      return {
        timelineBottom: timelineBounds.bottom, footerTop: footerBounds.top,
        documentWidth: document.documentElement.scrollWidth,
        viewportWidth: window.innerWidth,
        scrollable: timeline.scrollHeight > timeline.clientHeight,
      };
    });
    expect(bounds.scrollable).toBe(true);
    expect(bounds.timelineBottom).toBeLessThanOrEqual(bounds.footerTop);
    expect(bounds.documentWidth).toBeLessThanOrEqual(bounds.viewportWidth);
    const applyBounds = await apply.boundingBox();
    expect(applyBounds!.y + applyBounds!.height).toBeLessThanOrEqual(bounds.footerTop);
    const recordAfter = await record.boundingBox();
    expect(recordAfter!.y).toBe(recordBefore!.y);
    await record.focus();
    await expect(record).toBeFocused();
    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"]).analyze();
    expect(results.violations.map((item) => ({ id: item.id, targets: item.nodes.map((node) => node.target) }))).toEqual([]);
  }
});

const macMacro = (page: Page, name: string) =>
  page.getByRole("button", { name: `${name}, inactive schema v2 macos macro` });

test("a Mac macro is saved, renamed and kept with its tags and target", async ({ page }) => {
  await page.goto("/?mockPlatform=macos&mockForeignSchemaV2=1&mockMultipleForeignSchemaV2=1&mockMacTargets=1&mockLocalDevelopment=1");
  await macMacro(page, "MacBook editing macro").click();
  await page.getByRole("button", { name: /favorite/i }).first().click();
  await expect(macMacro(page, "MacBook editing macro")).toContainText("★");
  const save = page.getByRole("button", { name: "Save", exact: true });
  await expect(save).toBeDisabled();

  const target = page.getByRole("combobox", { name: "Mac target window" });
  const window = await target.locator("option", { hasText: "Editor · Window 1" }).getAttribute("value");
  await target.selectOption(window!);
  await page.getByRole("button", { name: "Record", exact: true }).click();
  await page.getByRole("button", { name: "Stop recording" }).click();
  const rows = page.locator(".schema-v2-row");
  const count = await rows.count();
  await page.getByRole("button", { name: "Duplicate draft input", exact: true }).click();
  await expect(rows).toHaveCount(count + 1);
  await page.getByLabel("Macro name").fill(" ");
  await expect(save).toBeDisabled();
  await page.getByLabel("Macro name").fill("Renamed macro");
  await save.click();
  await expect(page.locator(".status-bar")).toContainText("Renamed macro saved");
  await expect(save).toBeDisabled();
  await expect(macMacro(page, "Renamed macro")).toContainText("★");
  await expect(macMacro(page, "MacBook editing macro")).toHaveCount(0);
  // The chosen window still counts, so the saved macro can run at once.
  await expect(target).toHaveValue(window!);
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();

  // The finished recording and the old draft must not come back.
  await macMacro(page, "MacBook review macro").click();
  await expect(page.getByRole("heading", { name: "MacBook review macro" })).toBeVisible();
  await macMacro(page, "Renamed macro").click();
  await expect(page.getByRole("heading", { name: "Renamed macro" })).toBeVisible();
  await expect(rows).toHaveCount(count + 1);
  await expect(save).toBeDisabled();
  expect((await downloadProfile(page, "Export unchanged")).name).toBe("Renamed macro");
});

test("a Mac macro is deleted only after a confirmation", async ({ page }) => {
  await openMacDraft(page);
  const remove = page.getByRole("button", { name: "Delete", exact: true });
  page.once("dialog", (dialog) => void dialog.dismiss());
  await remove.click();
  await expect(macMacro(page, "MacBook editing macro")).toBeVisible();
  page.once("dialog", (dialog) => void dialog.accept());
  await remove.click();
  await expect(macMacro(page, "MacBook editing macro")).toHaveCount(0);
  await expect(page.locator(".status-bar")).toContainText("Deleted");
});

test("macros from another platform cannot be saved or deleted", async ({ page }) => {
  await page.goto("/?mockForeignSchemaV2=1");
  await macMacro(page, "MacBook editing macro").click();
  await expect(page.getByRole("button", { name: "Export unchanged" })).toBeVisible();
  for (const name of ["Save", "Delete"]) await expect(page.getByRole("button", { name, exact: true })).toHaveCount(0);
  await expect(page.getByLabel("Macro name")).toHaveCount(0);
});
