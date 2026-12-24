import { AxeBuilder } from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import type { MacroProfile } from "../../src/types";

async function openClicker(page: Page) {
  await page.goto("/?mockPersistMacros=1");
  const panel = page.locator(".simple-clicker-panel");
  await panel.locator("summary").click();
  await expect(panel.getByRole("button", { name: "Create clicker macro" })).toBeEnabled();
  return panel;
}
const savedMacros = (page: Page) => page.evaluate(() => JSON.parse(sessionStorage.getItem("mockMacros") ?? "[]") as MacroProfile[]);

test("creates a clicker, runs it until stopped, and edits it", async ({ page }) => {
  const panel = await openClicker(page);
  await panel.getByLabel("Click every (ms)").fill("5");
  await panel.getByRole("button", { name: "Create clicker macro" }).click();
  await expect(panel.getByRole("alert")).toContainText("at least 10");

  await panel.getByLabel("Click every (ms)").fill("50");
  await panel.getByLabel("Random distance (px)").fill("3");
  await panel.getByRole("button", { name: "Create clicker macro" }).click();
  await expect(page.locator(".macro-item.selected")).toContainText("Clicker");
  await expect(page.locator(".macro-diagnostics")).toContainText("No end, runs until stopped");
  // There is no recorded point to return to, so only the clicker panel can set one.
  await expect(page.locator(".run-settings").getByLabel("Click at the current pointer position")).toBeDisabled();
  const [created] = (await savedMacros(page)).filter((macro) => macro.name.startsWith("Clicker"));
  expect(created.playback).toMatchObject({ runUntilStopped: true, useCurrentPosition: true, repeatDelayMs: 50, randomRadiusPx: 3 });
  expect(created.playback).not.toHaveProperty("randomDelayMs");
  expect(created.steps.map((step) => step.type)).toEqual(["mouseDown", "mouseUp"]);

  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.locator(".status-bar")).toContainText("Playback: running");
  // Longer than the mock's ordinary run.
  await page.waitForTimeout(1_200);
  await expect(page.locator(".status-bar")).toContainText("Playback: running");
  await expect(panel.getByRole("button", { name: "Update selected clicker" })).toBeDisabled();
  await page.getByTitle("Stop playback").click();
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");

  await panel.getByLabel("Click type").selectOption("double");
  await expect(panel).not.toContainText("Keep the mouse still");
  await panel.getByLabel("Click at").selectOption("point");
  await expect(panel).toContainText("Keep the mouse still while it clicks: moving it can stop the run.");
  await panel.getByLabel("Point X").fill("-20");
  await panel.getByLabel("Point Y").fill("30");
  await panel.getByRole("combobox", { name: "Stop" }).selectOption("count");
  await panel.getByLabel("Times to double-click").fill("4");
  await panel.getByRole("button", { name: "Update selected clicker" }).click();
  await expect(page.locator(".macro-diagnostics")).toContainText("Runs: 4.");
  await expect(page.getByRole("button", { name: "Undo", exact: false })).toBeDisabled();
  const updated = (await savedMacros(page)).find((macro) => macro.id === created.id)!;
  expect(updated.playback).not.toHaveProperty("runUntilStopped");
  expect(updated.steps).toHaveLength(4);
  expect(updated.steps[3]).toMatchObject({ type: "mouseUp", x: -20, y: 30 });
});

test("run options work on a recorded macro and are off by default", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  const options = page.locator(".run-settings");
  await expect(options.getByLabel("Run until stopped")).not.toBeChecked();
  await expect(options.getByLabel("Random wait up to (ms)")).toHaveValue("0");

  await options.getByLabel("Run until stopped").check();
  await expect(page.getByLabel("Between runs (ms)")).toHaveValue("10");
  await expect(page.getByLabel("Runs", { exact: true })).toBeDisabled();
  await page.getByLabel("Between runs (ms)").fill("2");
  await expect(options.getByRole("alert")).toContainText("at least 10 ms");
  await options.getByLabel("Run until stopped").uncheck();
  await expect(options.getByRole("alert")).toHaveCount(0);
  await options.getByLabel("Random wait up to (ms)").fill("40");
  await expect(page.locator(".macro-diagnostics")).toContainText("The length is random");
});

for (const theme of ["light", "dark", "oled"]) {
  test(`clicker and run options are accessible at minimum size in ${theme}`, async ({ page }) => {
    await page.setViewportSize({ width: 1040, height: 680 });
    await page.addInitScript((value) => localStorage.setItem("auto-macro-clicker-theme", value), theme);
    const panel = await openClicker(page);
    await panel.getByLabel("Click at").selectOption("point");
    await panel.getByLabel("Click every (ms)").fill("");
    await panel.getByRole("button", { name: "Create clicker macro" }).click();
    await expect(panel.getByRole("alert")).toBeVisible();
    const result = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
    expect(result.violations).toEqual([]);
    expect(await panel.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true);
    const options = page.locator(".run-settings");
    expect(await options.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true);
  });
}
