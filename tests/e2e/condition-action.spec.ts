import { expect, test } from "@playwright/test";
import { AxeBuilder } from "@axe-core/playwright";
import { createEmptyMacro, createInputStep } from "../../src/macro-utils";

test("waits for a picture and uses its place for the click", async ({ page }) => {
  const macro = { ...createEmptyMacro("Wait and click"), id: "wait-and-click", steps: [
    { ...createInputStep("mouseDown"), id: "down" }, { ...createInputStep("mouseUp"), id: "up" }, { ...createInputStep("keyDown"), id: "key" },
  ] };
  await page.setViewportSize({ width: 1040, height: 680 });
  await page.addInitScript((value) => sessionStorage.setItem("mockMacros", JSON.stringify([value])), macro);
  await page.goto("/?mockPersistMacros=1");
  const panel = page.locator(".visual-conditions").filter({ hasText: "Visual conditions (" });
  await panel.getByText("Visual conditions (0)", { exact: true }).click();
  await panel.getByRole("button", { name: "Capture new condition" }).click();
  await panel.getByLabel("When to check").selectOption("match");
  await expect(panel.getByRole("combobox", { name: "On mismatch", exact: true })).toHaveCount(0);
  await panel.getByLabel("Time limit (ms)").fill("5000");
  await panel.getByRole("combobox", { name: "On time-out", exact: true }).selectOption("jump");
  await panel.getByRole("combobox", { name: "On time-out branch destination" }).selectOption({ label: "Step 3" });
  await panel.getByLabel("Use the matched place for this action").check();
  await panel.getByLabel("Offset X").fill("12");
  await expect(panel.getByRole("combobox", { name: "On match", exact: true })).toHaveCount(0);
  await expect(panel.getByRole("combobox", { name: "On time-out", exact: true }).getByRole("option", { name: "Continue action" })).toBeDisabled();

  // The place cannot be used on a key press, and the panel says so.
  await panel.getByRole("combobox", { name: "On time-out", exact: true }).selectOption("stop");
  await panel.getByRole("combobox", { name: "Before action", exact: true }).selectOption({ label: "Step 3" });
  await expect(panel.getByRole("alert")).toContainText("can use the matched place");
  await expect(panel.getByRole("button", { name: "Save conditions" })).toBeDisabled();
  await panel.getByRole("combobox", { name: "Before action", exact: true }).selectOption({ label: "Step 1" });

  expect(await panel.evaluate((element) => element.scrollWidth - element.clientWidth)).toBeLessThanOrEqual(0);
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
  expect(results.violations).toEqual([]);
  await panel.getByRole("button", { name: "Save conditions" }).click();
  await expect(panel.getByRole("status")).toContainText("Visual conditions saved");
  const saved = await page.evaluate(() => JSON.parse(localStorage.getItem("amc-visual:windows:wait-and-click")!));
  expect(saved).toMatchObject({ schemaVersion: 2, rules: [{ onMatch: { kind: "continue" }, onMismatch: { kind: "stop" }, matchPosition: { offsetX: 12, offsetY: 0 },
    wait: { until: "match", timeoutMs: 5000, intervalMs: 250, onTimeout: { kind: "stop" } } }] });

  const preview = page.locator(".macro-preview");
  await preview.locator(":scope > summary").click();
  const outcome = preview.getByLabel("Hypothetical outcome for condition 1 (before step 1)");
  await expect(outcome.getByRole("option", { name: "Hypothetical mismatch" })).toHaveCount(0);
  await outcome.selectOption("match");
  await preview.getByRole("button", { name: "Build input-free preview" }).click();
  await preview.getByRole("button", { name: "Next preview event", exact: true }).click();
  await expect(preview.getByRole("region", { name: "Current preview event" })).toContainText("the matched place, 12, 0 pixels from its centre");

  await panel.getByLabel("When to check").selectOption("noMatch");
  await expect(panel.getByLabel("Use the matched place for this action")).toBeDisabled();
  await expect(panel.getByRole("combobox", { name: "Once it no longer matches", exact: true })).toHaveValue("continue");
  await panel.getByLabel("When to check").selectOption("once");
  await panel.getByRole("button", { name: "Save conditions" }).click();
  await expect.poll(() => page.evaluate(() => JSON.parse(localStorage.getItem("amc-visual:windows:wait-and-click")!).schemaVersion)).toBe(1);
});
