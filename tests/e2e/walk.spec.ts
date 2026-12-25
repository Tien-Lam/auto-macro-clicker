import { expect, test, type Page } from "@playwright/test";
import type { InputStep } from "../../src/types";
import type { VisualRule } from "../../src/visual-conditions";
import { button, click, macro, openMacro, openWith, side, strip, wait } from "./helpers";

const check = (beforeStepId: string, change: Partial<VisualRule> = {}): VisualRule => ({
  id: `check-${beforeStepId}`, beforeStepId, enabled: true, detector: { kind: "text", scope: { kind: "screen" }, text: "Ready", wholeWords: true },
  onMatch: { kind: "continue" }, onMismatch: { kind: "stop" }, ...change,
});
async function walk(page: Page, steps: InputStep[], rules: VisualRule[] = []) {
  await openWith(page, [macro("m", "Walked", steps)], { m: rules }, "&mockCommandAudit=1");
  await openMacro(page, "Walked");
  await expect(button(page, "Walk through")).toBeEnabled();
  await page.waitForTimeout(100);
  await page.evaluate(() => sessionStorage.setItem("mockCommandAudit", "[]"));
  await button(page, "Walk through").click();
}
const title = (page: Page) => page.locator("#side-title");
const next = (page: Page) => button(page, "Next").click();

test("goes through the moves without any click, key or look at the screen", async ({ page }) => {
  await walk(page, [click("a"), wait("b", 1_000), click("c")]);
  await expect(button(page, "Next")).toBeFocused();
  await expect(page.locator(".ctl")).toContainText("Nothing is clicked or typed.");
  await expect(title(page)).toHaveText("Click");
  await page.keyboard.press("Enter");
  await expect(title(page)).toHaveText("Wait 1 second");
  await expect(page.locator("#step-b .card")).toHaveAttribute("aria-current", "step");
  await page.keyboard.press("Enter");
  await expect(side(page).getByRole("status")).toHaveText("This is the end of the macro.");
  await expect(button(page, "Next")).toHaveAttribute("aria-disabled", "true");
  await button(page, "Back").click();
  await expect(title(page)).toHaveText("Wait 1 second");
  expect(await page.evaluate(() => sessionStorage.getItem("mockCommandAudit"))).toBe("[]");
  await button(page, "Finish").click();
  await expect(button(page, "Walk through")).toBeVisible();
  await expect(strip(page)).toHaveCount(0);
});

test("asks what if at a check and follows the answer", async ({ page }) => {
  await walk(page, [wait("a", 1_000), wait("b", 2_000), wait("c", 3_000)], [check("a", { onMismatch: { kind: "jump", stepId: "c" } })]);
  await expect(title(page)).toHaveText("Look for the words “Ready”");
  await expect(side(page).getByRole("status")).toHaveText("Choose an answer to go on.");
  await button(page, "Not found, jump to step 3").click();
  await next(page);
  await expect(title(page)).toHaveText("Wait 3 seconds");
  await button(page, "Back").click();
  await button(page, "Found, do this step").click();
  await next(page);
  await expect(title(page)).toHaveText("Wait 1 second");
  expect(await page.evaluate(() => sessionStorage.getItem("mockCommandAudit"))).toBe("[]");
});

test("a check with an unusual name still waits for its own answer", async ({ page }) => {
  await walk(page, [wait("a")], [check("a", { id: "__proto__" })]);
  await expect(side(page).getByRole("status")).toHaveText("Choose an answer to go on.");
  await button(page, "Found, do this step").click();
  await next(page);
  await expect(side(page).getByRole("status")).toHaveText("This is the end of the macro.");
});

test("says that a check cannot be made while a key is down", async ({ page }) => {
  const key = { enabled: true, delayMs: 0, vk: 65, scanCode: 30, extended: false, label: "A" };
  await walk(page, [{ ...key, type: "keyDown", id: "down" }, { ...key, type: "keyUp", id: "up" }], [check("up")]);
  for (let move = 0; move < 3 && await button(page, "Next").getAttribute("aria-disabled") !== "true"; move += 1) await next(page);
  await expect(side(page).getByRole("status")).toContainText("a check can’t be made while a key or button is held down");
});

test("counts repeats, and a remembered value decides by itself", async ({ page }) => {
  await walk(page, [
    { type: "loopStart", id: "s", enabled: true, delayMs: 0, count: 9 }, { type: "setVariable", id: "v", enabled: true, delayMs: 0, name: "n", change: { kind: "add", amount: 1 } },
    { type: "loopEnd", id: "e", enabled: true, delayMs: 0 }, wait("w", 1_000),
  ], [{ id: "c", beforeStepId: "e", enabled: true, detector: { kind: "variable", name: "n", comparison: "equal", value: 2 }, onMatch: { kind: "exitLoop" }, onMismatch: { kind: "continue" } }]);
  await next(page);
  await expect(side(page)).toContainText("n is 1");
  await expect(side(page)).toContainText("repeat 1 of 9");
  await expect(page.getByRole("group", { name: "What if?" })).toHaveCount(0);
  for (let move = 0; move < 12 && await title(page).textContent() !== "Wait 1 second"; move += 1) await next(page);
  await expect(title(page)).toHaveText("Wait 1 second");
  await expect(side(page)).toContainText("n is 2");
});

test("checks that cannot be read keep everything off, without going on unguarded", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("amc-visual:windows:m", '{"schemaVersion":99}'));
  await openWith(page, [macro("m", "Walked", [wait("a")])]);
  await openMacro(page, "Walked");
  await expect(page.locator(".ctl")).toContainText("Its checks can’t be read");
  await expect(button(page, "Start")).toBeDisabled();
  await expect(button(page, "Walk through")).toBeDisabled();
});
