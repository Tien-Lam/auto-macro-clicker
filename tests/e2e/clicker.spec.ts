import { expect, test, type Page } from "@playwright/test";
import { button, macro, open, openMacro, openWith, side, steps, storedMacros, strip, wait } from "./helpers";

const newest = async (page: Page) => (await storedMacros(page)).find(({ steps }) => steps.length > 0 && steps[0].type.startsWith("mouse") || steps[0]?.type === "click");
const word = (page: Page, id: string) => page.locator(`#word-${id}`);

test("click for me reads as one sentence, runs until stopped, and every word can change", async ({ page }) => {
  await openWith(page, []);
  await page.getByRole("button", { name: /^Click for me/ }).click();
  await expect(page.locator(".say")).toHaveText("Click the left button 10 times a second, where my pointer is, in any window, until I stop it. Start when I press Start here.");
  await expect(steps(page)).toHaveCount(0);
  await expect(button(page, "Record")).toHaveCount(0);
  await button(page, "Start").click();
  await expect(strip(page)).toContainText("is running");
  await page.waitForTimeout(1_200);
  await expect(strip(page)).toContainText("is running");
  await expect(word(page, "every")).toBeDisabled();
  await strip(page).getByRole("button", { name: /^Stop/ }).click();
  await expect(strip(page)).toContainText("stopped");
  await strip(page).getByRole("button", { name: "OK" }).click();

  await word(page, "every").click();
  const seconds = page.getByLabel("Or every … seconds");
  await seconds.fill("0.005");
  await expect(seconds).toHaveAttribute("aria-invalid", "true");
  await seconds.fill("0.05");
  await word(page, "kind").click();
  await button(page, "Double-click").click();
  await word(page, "where").click();
  await button(page, "Always the same spot").click();
  await expect(side(page)).toContainText("Keep the mouse still while it clicks.");
  await page.getByLabel("Across").fill("-20");
  await page.getByLabel("Down").fill("30");
  await word(page, "until").click();
  await button(page, "After a number of clicks").click();
  await page.getByLabel("Clicks", { exact: true }).fill("4");
  await expect(page.locator(".say")).toContainText("Double-click the left button every 0.05 seconds, at -20, 30, in any window, until it has clicked 4 times.");
  await expect.poll(async () => (await newest(page))?.steps.length).toBe(4);
  const saved = (await newest(page))!;
  expect(saved.playback).toMatchObject({ repeatCount: 4, repeatDelayMs: 50 });
  expect(saved.playback).not.toHaveProperty("runUntilStopped");
  expect(saved.steps[3]).toMatchObject({ type: "mouseUp", x: -20, y: 30 });
  await word(page, "until").click();
  await button(page, "After some time").click();
  await page.getByLabel("Minutes").fill("2");
  await expect(page.locator(".say")).toContainText("until 2 minutes have passed");
});

test("offers a shortcut and shows the steps on request", async ({ page }) => {
  await openWith(page, []);
  await page.getByRole("button", { name: /^Click for me/ }).click();
  await button(page, "Turn on F6").click();
  await expect(word(page, "trigger")).toHaveText("I press F6, and again to stop");
  await expect.poll(async () => (await newest(page))?.trigger).toEqual({ kind: "hotkey", combo: "F6", mode: "toggle" });
  await button(page, "Show as steps").click();
  await expect(steps(page).first()).toBeVisible();
  await button(page, "Show as a clicker").click();
  await expect(steps(page)).toHaveCount(0);
});

test("a clicker that was never used leaves nothing behind", async ({ page }) => {
  await open(page, "?mockPersistMacros=1");
  await button(page, "Click for me").click();
  await expect(page.locator(".status")).toHaveText("Kept once you change or start it");
  await button(page, "Back to your macros").click();
  await page.reload();
  await expect(page.getByRole("list", { name: "Macros" }).getByRole("listitem")).toHaveCount(1);
});

test("settings are offered for a macro with steps and are off by default", async ({ page }) => {
  await openWith(page, [macro("m", "Plain", [wait("w")])]);
  await openMacro(page, "Plain");
  await expect(page.locator(".say")).not.toContainText("more setting");
  await word(page, "runs").click();
  await button(page, "Until I stop it").click();
  await button(page, "Done").click();
  await expect(side(page)).toContainText("Pause 0.01 seconds between repeats.");
  await button(page, "Pause 0.01 seconds between repeats.").click();
  const seconds = page.getByLabel("Seconds", { exact: true });
  await seconds.fill("0.002");
  await expect(seconds).toHaveAttribute("aria-invalid", "true");
  await seconds.fill("3");
  await button(page, "Done").click();
  await button(page, "Click where my pointer is").click();
  await button(page, "Done").click();
  await expect(page.locator(".say")).toContainText("With 2 more settings.");
  await expect.poll(async () => (await storedMacros(page))[0].playback).toMatchObject({ runUntilStopped: true, repeatDelayMs: 3_000, useCurrentPosition: true });
});
