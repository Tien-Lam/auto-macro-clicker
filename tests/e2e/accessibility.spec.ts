import { expect, test, type Page } from "@playwright/test";
import type { VisualRule } from "../../src/visual-conditions";
import { button, checks, click, expectAccessible, expectFits, macro, macroRow, MINIMUM_SIZE, NOTEPAD, open, openMacro, openWith, steps, strip, THEMES, wait } from "./helpers";

const chance: VisualRule = { id: "chance", beforeStepId: "in", enabled: true, detector: { kind: "chance", percent: 50 }, onMatch: { kind: "exitLoop" }, onMismatch: { kind: "jump", stepId: "last" } };
const words: VisualRule = { id: "words", beforeStepId: "click", enabled: true, detector: { kind: "text", scope: { kind: "window" }, text: "Next page with a rather long name", wholeWords: true }, wait: { until: "match", timeoutMs: 10_000, intervalMs: 250, onTimeout: { kind: "stop" } }, onMatch: { kind: "continue" }, onMismatch: { kind: "stop" }, storeAs: "seen" };
const library = () => [
  macro("full", "Full example", [
    click("click"), { type: "typeText", id: "text", enabled: true, delayMs: 200, text: "Hello there" }, { type: "keyPress", id: "key", enabled: true, delayMs: 0, vk: 83, scanCode: 0, extended: false, label: "S", modifiers: ["ctrl"] },
    { type: "loopStart", id: "loop", enabled: true, delayMs: 0, count: 5 }, { type: "setVariable", id: "in", enabled: true, delayMs: 0, name: "n", change: { kind: "add", amount: 1 } }, wait("last", 1_000), { type: "loopEnd", id: "end", enabled: true, delayMs: 0 },
    { type: "wheel", id: "wheel", enabled: false, delayMs: 0, x: 1, y: 2, delta: -120 }, wait("w1"), wait("w2"),
  ], { target: NOTEPAD, trigger: { kind: "hotkey", combo: "F7", mode: "toggle" } }),
  macro("gone", "A macro with a very long name that has to share its row with a button and a star", [wait("g")], { target: { ...NOTEPAD, hwnd: 7, title: "A window that was closed" } }),
  macro("slow", "Long wait", [wait("s", 5_000)]),
];
const start = (page: Page, query = "") => openWith(page, library(), { full: [chance, words] }, query);

for (const theme of THEMES) test.describe(theme, () => {
  test.beforeEach(async ({ page }) => {
    await page.setViewportSize(MINIMUM_SIZE);
    await page.addInitScript((value) => localStorage.setItem("auto-macro-clicker-theme", value), theme);
  });
  const audit = async (page: Page, state: string) => { await expectAccessible(page, state); await expectFits(page, state); };

  test("home, files, ready and import", async ({ page }) => {
    test.slow();
    await start(page, "&mockSchedulesPaused=1&mockEmergencyStopUnavailable=1&mockForeignSchemaV2=1");
    await audit(page, "home with everything wrong");
    await button(page, "Not ready").click();
    await audit(page, "not ready");
    await button(page, "Your macros").click();
    await button(page, "Files and settings").click();
    await audit(page, "files and settings");
    await button(page, "Your macros").click();
    await button(page, "Import a file").click();
    await audit(page, "import");
    await page.keyboard.press("Escape");
    await macroRow(page, "MacBook editing macro").click();
    await audit(page, "a macro that can only be looked at");
  });

  test("the steps and every dialog", async ({ page }) => {
    test.slow();
    await start(page);
    await openMacro(page, "Full example");
    await audit(page, "steps");
    await page.getByLabel("Find a step").fill("wait");
    await audit(page, "steps found");
    await page.getByLabel("Find a step").fill("");
    for (const name of ["Add a step", "Record"]) {
      await button(page, name).click();
      await audit(page, name);
      await page.keyboard.press("Escape");
      await expect(page.getByRole("dialog")).toHaveCount(0);
    }
    await button(page, "Select").click();
    await steps(page).nth(0).click();
    await steps(page).nth(1).click();
    await audit(page, "steps selected");
    await button(page, "Change waits").click();
    await audit(page, "change waits");
    await page.keyboard.press("Escape");
    await button(page, "Done selecting").click();
    await button(page, "Walk through").click();
    await audit(page, "walk through");
  });

  test("the panels of steps and checks", async ({ page }) => {
    test.slow();
    await start(page);
    await openMacro(page, "Full example");
    for (const at of [0, 1, 2, 3, 4]) {
      await steps(page).nth(at).click();
      await audit(page, `step ${at + 1}`);
    }
    for (const at of [0, 1]) {
      await checks(page).nth(at).click();
      await audit(page, `check ${at + 1}`);
    }
  });

  test("the words, triggers and the clicker", async ({ page }) => {
    test.slow();
    await start(page);
    await openMacro(page, "Full example");
    await page.locator("#word-trigger").click();
    for (const kind of ["A keyboard shortcut", "A gamepad button", "The clock"]) {
      await button(page, kind).click();
      await audit(page, kind);
    }
    for (const word of ["window", "runs"]) {
      await page.locator(`#word-${word}`).click();
      await audit(page, word);
    }
    await button(page, "Back to your macros").click();
    await button(page, "Click for me").click();
    await audit(page, "clicker");
    await page.locator("#word-where").click();
    await button(page, "Always the same spot").click();
    await audit(page, "clicker place");
  });

  test("running, paused, stopped and recording", async ({ page }) => {
    test.slow();
    await start(page, "&mockRunStepMs=20000");
    await button(page, "Start Long wait").click();
    await expect(strip(page)).toContainText("is running");
    await audit(page, "running");
    await strip(page).getByRole("button", { name: /^Pause/ }).click();
    await expect(strip(page)).toContainText("paused");
    await audit(page, "paused");
    await macroRow(page, "Long wait").click();
    await audit(page, "the macro that is paused");
    await strip(page).getByRole("button", { name: /^Stop/ }).click();
    await expect(strip(page)).toContainText("stopped");
    await audit(page, "stopped");
    await button(page, "Back to your macros").click();
    await button(page, "Record what I do").click();
    await expect(button(page, "Finish the recording and keep it")).toBeEnabled();
    await audit(page, "recording");
  });
});

test("dialogs keep the focus, close with Escape and give it back", async ({ page }) => {
  await start(page);
  await openMacro(page, "Full example");
  const opener = button(page, "Add a step");
  await expect(opener).toBeEnabled();
  await opener.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog")).toBeVisible();
  for (let press = 0; press < 30; press += 1) {
    await page.keyboard.press("Tab");
    expect(await page.evaluate(() => document.activeElement === document.body || Boolean(document.activeElement?.closest("[role=dialog], dialog"))), `Tab ${press + 1}`).toBe(true);
  }
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(opener).toBeFocused();
});

test("a macro is made, changed, started and stopped with the keyboard alone", async ({ page }) => {
  await open(page, "?mockRunStepMs=20000");
  await button(page, "Build one step by step").press("Enter");
  await button(page, "Add a step").press("Enter");
  await button(page, "Wait").press("Enter");
  await expect(page.locator("#side-title")).toBeFocused();
  await page.getByLabel("Seconds", { exact: true }).fill("30");
  await button(page, "Done").press("Enter");
  await expect(steps(page).first()).toBeFocused();
  await steps(page).first().press("Enter");
  await expect(page.locator("#side-title")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(steps(page).first()).toBeFocused();
  await button(page, "Start").press("Enter");
  await expect(strip(page)).toContainText("is running");
  await strip(page).getByRole("button", { name: /^Stop/ }).press("Enter");
  await expect(strip(page)).toContainText("stopped");
});

test("up and down go from step to step", async ({ page }) => {
  await start(page);
  await openMacro(page, "Full example");
  await steps(page).nth(3).focus();
  await page.keyboard.press("ArrowUp");
  await expect(steps(page).nth(2)).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(steps(page).nth(3)).toBeFocused();
});

test("larger text and larger windows keep every control in reach", async ({ page }) => {
  await start(page);
  await openMacro(page, "Full example");
  for (const size of [{ width: 1040, height: 680 }, { width: 1260, height: 820 }, { width: 1920, height: 1080 }, { width: 780, height: 510 }]) {
    await page.setViewportSize(size);
    await expectFits(page, `${size.width} by ${size.height}`);
  }
});
