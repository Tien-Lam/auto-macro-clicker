import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import type { MacroProfile } from "../../src/types";

async function addStep(page: Page, type: string) {
  await page.getByRole("button", { name: "Place insertion cursor at end", exact: true }).click();
  await page.getByRole("button", { name: "Add step at end", exact: true }).click();
  await page.getByLabel("Step type").selectOption(type);
}
async function save(page: Page) {
  await page.getByRole("button", { name: "Save step", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
}

test("adds, saves and edits typing, click and key press steps", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  const rows = page.locator(".timeline-row");

  await addStep(page, "typeText");
  await expect(page.locator(".session-recovery")).toHaveCount(0);
  await page.getByRole("button", { name: "Save step", exact: true }).click();
  await expect(page.getByRole("dialog").getByRole("alert")).toHaveText("Enter the text to type.");
  await page.getByLabel("Text to type").fill("Zoë 😀\nend");
  await save(page);
  await expect(rows.last()).toContainText("Zoë 😀⏎end");

  await addStep(page, "click");
  await page.getByLabel("Clicks").selectOption("2");
  await page.getByLabel("X coordinate").fill("40");
  await save(page);
  await expect(rows.last()).toContainText("Left double click");

  await addStep(page, "keyPress");
  await page.getByRole("combobox", { name: "Key", exact: true }).selectOption("Esc");
  await page.getByLabel("Ctrl", { exact: true }).check();
  await page.getByLabel("Alt", { exact: true }).check();
  await page.getByRole("button", { name: "Save step", exact: true }).click();
  await expect(page.getByRole("dialog").getByRole("alert")).toHaveText("Ctrl+Alt+Esc is reserved for emergency stop.");
  await page.getByLabel("Alt", { exact: true }).uncheck();
  await page.getByRole("combobox", { name: "Key", exact: true }).selectOption("S");
  await save(page);
  await expect(rows.last()).toContainText("Press Ctrl+S");

  const steps = () => page.evaluate(() => (JSON.parse(sessionStorage.getItem("mockMacros") ?? "[]") as MacroProfile[])[0].steps.slice(-3));
  expect((await steps()).map(({ id: _, ...step }) => step)).toEqual([
    { type: "typeText", enabled: true, delayMs: 0, text: "Zoë 😀\nend" },
    { type: "click", enabled: true, delayMs: 0, button: "left", clicks: 2, x: 40, y: 0 },
    { type: "keyPress", enabled: true, delayMs: 0, vk: 83, scanCode: 0, extended: false, label: "S", modifiers: ["ctrl"] },
  ]);

  await page.reload();
  await page.getByRole("button", { name: "Edit step 6", exact: true }).click();
  await page.getByLabel("Wait after each character (ms)").fill("25");
  await save(page);
  expect((await steps())[0]).toMatchObject({ charDelayMs: 25 });
  await page.getByRole("button", { name: "Edit step 6", exact: true }).click();
  await page.getByLabel("Wait after each character (ms)").fill("");
  await save(page);
  expect((await steps())[0]).not.toHaveProperty("charDelayMs");

  await page.getByRole("button", { name: "Edit step 8", exact: true }).click();
  await page.getByRole("combobox", { name: "Key", exact: true }).selectOption({ label: "Other key" });
  await page.getByLabel("Key label").fill("Numpad 5");
  await page.getByLabel("Virtual key").fill("101");
  await save(page);
  await expect(rows.last()).toContainText("Press Ctrl+Numpad 5");
});

test("the new step fields pass accessibility checks and fit the minimum window in every theme", async ({ page }) => {
  await page.setViewportSize({ width: 1040, height: 680 });
  await page.goto("/");
  for (const theme of ["light", "dark", "oled"]) {
    if (theme !== "light") await page.getByRole("button", { name: `Use ${theme === "oled" ? "OLED" : theme} theme` }).click();
    await page.waitForTimeout(200);
    for (const type of ["typeText", "click", "keyPress"]) {
      await addStep(page, type);
      if (type === "keyPress") await page.getByRole("combobox", { name: "Key", exact: true }).selectOption({ label: "Other key" });
      const result = await new AxeBuilder({ page }).include(".step-editor").withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
      expect(result.violations, `${theme} ${type}`).toEqual([]);
      expect(await page.locator(".step-editor").evaluate((editor) => editor.scrollWidth <= editor.clientWidth)).toBe(true);
      await page.getByRole("button", { name: "Cancel", exact: true }).click();
    }
  }
});
