import { expect, test } from "@playwright/test";
import { AxeBuilder } from "@axe-core/playwright";
import { createEmptyMacro, createInputStep } from "../../src/macro-utils";

const accessible = async (page: import("@playwright/test").Page) => {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
  expect(results.violations).toEqual([]);
};
const savedSteps = (page: import("@playwright/test").Page) =>
  page.evaluate(() => JSON.parse(sessionStorage.getItem("mockMacros")!)[0].steps.map((step: { type: string; enabled: boolean }) => `${step.type}${step.enabled ? "" : " off"}`));

test("builds a counting loop that a condition ends, and previews it", async ({ page }) => {
  const macro = { ...createEmptyMacro("Loop"), id: "loop", steps: [{ ...createInputStep("click"), id: "click" }, { ...createInputStep("wait"), id: "wait", durationMs: 10 }] };
  await page.setViewportSize({ width: 1040, height: 680 });
  await page.addInitScript((value) => { if (!sessionStorage.getItem("mockMacros")) sessionStorage.setItem("mockMacros", JSON.stringify([value])); }, macro);
  await page.goto("/?mockPersistMacros=1");

  await page.getByLabel("Select step 1", { exact: true }).check();
  await page.getByLabel("Select step 2", { exact: true }).check();
  await page.getByRole("button", { name: "Repeat in a loop" }).click();
  const editor = page.getByRole("dialog", { name: "Edit step" });
  await editor.getByLabel("Repeat at most (times)").fill("0");
  await editor.getByRole("button", { name: /save/i }).click();
  await expect(editor).toContainText("A loop must run 1 to 1,000,000 times.");
  await editor.getByLabel("Repeat at most (times)").fill("50");
  await accessible(page);
  await editor.getByRole("button", { name: /save/i }).click();
  await expect(editor).toHaveCount(0);

  // A counter inside the loop, before its end.
  await page.getByRole("button", { name: "Place insertion cursor before step 4" }).click();
  await page.getByRole("button", { name: "Add step before step 4" }).click();
  const added = page.getByRole("dialog", { name: "Add step" });
  await added.getByLabel("Step type").selectOption("setVariable");
  await added.getByLabel("Amount to add").press("Control+a");
  await added.getByLabel("Amount to add").pressSequentially("-0.5");
  await expect(added.getByLabel("Amount to add")).toHaveValue("-0.5");
  await expect(added.locator("strong")).toHaveText("Change counter");
  await added.getByLabel("Amount to add").fill("2");
  await accessible(page);
  await added.getByRole("button", { name: /save|add step/i }).last().click();
  await expect(added).toHaveCount(0);
  expect(await savedSteps(page)).toEqual(["loopStart", "click", "wait", "setVariable", "loopEnd"]);
  await expect(page.locator(".timeline-row").nth(4)).toContainText("Goes back to step 1");

  const panel = page.locator(".visual-conditions").filter({ hasText: "Visual conditions (" });
  await panel.getByText("Visual conditions (0)", { exact: true }).click();
  await panel.getByLabel("New condition checks").selectOption("variable");
  await panel.getByRole("button", { name: "Add condition" }).click();
  await expect(panel.getByRole("combobox", { name: "On match", exact: true }).getByRole("option", { name: "Leave the loop" })).toHaveCount(0);
  await panel.getByRole("combobox", { name: "Before action", exact: true }).selectOption({ label: "Step 5 (end of loop)" });
  await panel.getByRole("combobox", { name: "On match", exact: true }).selectOption("exitLoop");
  await panel.getByRole("combobox", { name: "On mismatch", exact: true }).selectOption("continue");
  await panel.getByLabel("Variable to compare").fill("other");
  await expect(panel.getByRole("alert")).toContainText("nothing sets it");
  await panel.getByLabel("Variable to compare").fill("counter");
  // An empty field is not zero.
  await panel.getByRole("spinbutton", { name: "Value", exact: true }).fill("");
  await panel.getByRole("button", { name: "Save conditions" }).click();
  await expect(panel.getByRole("alert")).toContainText("A number must be between");
  await panel.getByRole("spinbutton", { name: "Value", exact: true }).fill("6");
  await expect(panel.getByLabel("When to check")).toHaveCount(0);
  await expect(panel.getByRole("button", { name: "Try once" })).toHaveCount(0);
  await accessible(page);
  expect(await panel.evaluate((element) => element.scrollWidth - element.clientWidth)).toBeLessThanOrEqual(0);
  await panel.getByRole("button", { name: "Save conditions" }).click();
  await expect(panel.getByRole("status")).toContainText("Visual conditions saved");

  const preview = page.locator(".macro-preview");
  await preview.locator(":scope > summary").click();
  await preview.getByRole("button", { name: "Build input-free preview" }).click();
  await expect(preview).toContainText("Configured scenario complete");
  await preview.getByText("Scheduled trace").click();
  await expect(preview.locator(".preview-trace li").filter({ hasText: "leave the loop" })).toHaveCount(1);
  await expect(preview.locator(".preview-trace li").filter({ hasText: "Left click" })).toHaveCount(3);
});

test("keeps both ends of a loop together", async ({ page }) => {
  const macro = { ...createEmptyMacro("Loop"), id: "loop", steps: [
    { ...createInputStep("loopStart"), id: "start" }, { ...createInputStep("wait"), id: "wait" }, { ...createInputStep("loopEnd"), id: "end" }, { ...createInputStep("wait"), id: "after" },
  ] };
  await page.addInitScript((value) => { if (!sessionStorage.getItem("mockMacros")) sessionStorage.setItem("mockMacros", JSON.stringify([value])); }, macro);
  await page.goto("/?mockPersistMacros=1");
  const rows = page.locator(".timeline-row");
  await rows.nth(0).getByRole("checkbox", { name: "On" }).uncheck();
  await expect(rows.nth(2).getByRole("checkbox", { name: "On" })).not.toBeChecked();
  await rows.nth(2).getByRole("checkbox", { name: "On" }).check();
  await expect(rows.nth(0).getByRole("checkbox", { name: "On" })).toBeChecked();

  // Moving the end above the start is refused, and nothing changes.
  await page.getByLabel("Select step 3", { exact: true }).check();
  await page.getByRole("button", { name: "Move selection up" }).click();
  await expect(rows.nth(1)).toContainText("End of loop");
  await page.getByRole("button", { name: "Move selection up" }).click();
  await expect(page.locator(".operation-error")).toContainText("ends a loop that does not start before it");
  await expect(rows.nth(0)).toContainText("Repeat 2 times");

  page.once("dialog", (dialog) => { expect(dialog.message()).toContain("both ends of its loop"); void dialog.accept(); });
  await page.getByRole("button", { name: "Delete step 1", exact: true }).click();
  await expect(rows).toHaveCount(2);
  expect(await savedSteps(page)).toEqual(["wait", "wait"]);
});
