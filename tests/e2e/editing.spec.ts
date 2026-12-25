import { expect, test, type Page } from "@playwright/test";
import type { InputStep } from "../../src/types";
import { button, checks, chooseFile, click, invoke, macro, MINIMUM_SIZE, open, openMacro, openWith, saved, side, steps, storedMacro, toast, wait } from "./helpers";

const cards = (page: Page, number: number) => steps(page).filter({ has: page.locator(".num").getByText(new RegExp(`^${number}(–|$)`)) });
const three = () => macro("three", "Three waits", [wait("one", 1_000), wait("two", 2_000), wait("three", 3_000)]);
const titles = (page: Page) => steps(page).locator("b").allTextContents();
const add = async (page: Page, kind: string) => {
  await button(page, "Add a step").click();
  await page.getByRole("dialog").getByRole("button", { name: kind, exact: true }).click();
};

test("adds the usual steps and keeps every change by itself", async ({ page }) => {
  await openWith(page, [macro("new", "New one", [])]);
  await openMacro(page, "New one");
  await add(page, "Type text");
  await expect(page.locator("#side-title")).toBeFocused();
  await page.getByLabel("Text", { exact: true }).fill("Zoë 😀\nend");
  await expect(steps(page).last()).toContainText("Zoë 😀⏎end");
  await page.getByLabel("Seconds after each letter").fill("0.025");
  await add(page, "Click");
  await button(page, "Double").click();
  await page.getByLabel("Across").fill("40");
  await page.getByLabel("Down").fill("-7");
  await expect(steps(page).last()).toContainText("Double-click");
  await add(page, "Press a key");
  await page.getByLabel("Key", { exact: true }).fill("Esc");
  await button(page, "Ctrl").click();
  // Ctrl+Alt+Esc stays the stop keys.
  await expect(button(page, "Alt")).toBeDisabled();
  await page.getByLabel("Key", { exact: true }).fill("s");
  await expect(steps(page).last()).toContainText("Press Ctrl+S");
  await saved(page);
  await expect.poll(async () => (await storedMacro(page, "New one")).steps.map(({ id: _, ...step }) => step)).toEqual([
    { type: "typeText", enabled: true, delayMs: 100, text: "Zoë 😀\nend", charDelayMs: 25 },
    { type: "click", enabled: true, delayMs: 100, button: "left", clicks: 2, x: 40, y: -7 },
    { type: "keyPress", enabled: true, delayMs: 100, vk: 83, scanCode: 0, extended: false, label: "S", modifiers: ["ctrl"] },
  ]);
  await page.reload();
  await openMacro(page, "New one");
  await expect(steps(page)).toHaveCount(3);
});

test("adds a step exactly where the plus is", async ({ page }) => {
  await openWith(page, [three()]);
  await openMacro(page, "Three waits");
  await button(page, "Add a step before step 2").click();
  await expect(page.getByRole("dialog")).toContainText("Add a step before step 2");
  await button(page, "Scroll").click();
  expect(await titles(page)).toEqual(["Wait 1 second", "Scroll down", "Wait 2 seconds", "Wait 3 seconds"]);
  await expect(toast(page)).toContainText("Step added");
});

test("an entry that cannot be used is explained and never kept", async ({ page }) => {
  await openWith(page, [three()]);
  await openMacro(page, "Three waits");
  await cards(page, 1).click();
  const seconds = page.getByLabel("Seconds", { exact: true });
  for (const entry of ["", "-1", "abc"]) {
    await seconds.fill(entry);
    await expect(seconds).toHaveAttribute("aria-invalid", "true");
  }
  await expect(steps(page).first()).toContainText("Wait 1 second");
  await seconds.fill("1.5");
  await expect(seconds).not.toHaveAttribute("aria-invalid", "true");
  await expect.poll(async () => (await storedMacro(page, "Three waits")).steps[0]).toMatchObject({ durationMs: 1_500 });
});

test("undo and redo go back and forth, and never touch what is being typed", async ({ page }) => {
  await openWith(page, [three()]);
  await openMacro(page, "Three waits");
  await cards(page, 2).click();
  await button(page, "Delete").click();
  await expect(steps(page)).toHaveCount(2);
  await toast(page).getByRole("button", { name: "Undo" }).click();
  await expect(steps(page)).toHaveCount(3);
  await steps(page).first().focus();
  await page.keyboard.press("Control+Shift+z");
  await expect(steps(page)).toHaveCount(2);
  await page.keyboard.press("Control+z");
  await expect(steps(page)).toHaveCount(3);
  await expect.poll(async () => (await storedMacro(page, "Three waits")).steps).toHaveLength(3);
  await cards(page, 1).click();
  await button(page, "Delete").click();
  await cards(page, 1).click();
  const seconds = page.getByLabel("Seconds", { exact: true });
  await seconds.focus();
  await page.keyboard.press("Control+z");
  await expect(steps(page)).toHaveCount(2);
});

test("duplicates, moves and turns off a step", async ({ page }) => {
  await openWith(page, [three()]);
  await openMacro(page, "Three waits");
  await cards(page, 1).click();
  await button(page, "Duplicate").click();
  expect(await titles(page)).toEqual(["Wait 1 second", "Wait 1 second", "Wait 2 seconds", "Wait 3 seconds"]);
  await cards(page, 1).click();
  await button(page, "Move").click();
  await page.getByRole("button", { name: "Move here, to the end" }).click();
  expect(await titles(page)).toEqual(["Wait 1 second", "Wait 2 seconds", "Wait 3 seconds", "Wait 1 second"]);
  await cards(page, 4).focus();
  await page.keyboard.press("Alt+ArrowUp");
  expect(await titles(page)).toEqual(["Wait 1 second", "Wait 2 seconds", "Wait 1 second", "Wait 3 seconds"]);
  await cards(page, 3).click();
  await page.getByRole("switch", { name: "This step is on" }).click();
  await expect(cards(page, 3)).toContainText("Off");
  await expect.poll(async () => new Set((await storedMacro(page, "Three waits")).steps.map(({ id }) => id)).size).toBe(4);
});

test("a dragged step lands where it is dropped", async ({ page }) => {
  await openWith(page, [three()]);
  await openMacro(page, "Three waits");
  await expect(cards(page, 1)).toHaveAttribute("draggable", "true");
  const box = (await cards(page, 1).boundingBox())!;
  await page.mouse.move(box.x + 40, box.y + 15);
  await page.mouse.down();
  await page.mouse.move(box.x + 60, box.y + 40, { steps: 4 });
  const end = page.getByRole("button", { name: "Move here, to the end" });
  await expect(end).toBeVisible();
  const place = (await end.boundingBox())!;
  await page.mouse.move(place.x + 20, place.y + place.height / 2, { steps: 6 });
  await page.mouse.up();
  await expect.poll(() => titles(page)).toEqual(["Wait 2 seconds", "Wait 3 seconds", "Wait 1 second"]);
});

test("works on several steps at once", async ({ page }) => {
  await openWith(page, [macro("many", "Many", [1, 2, 3, 4].map((n) => wait(`w${n}`, n * 1_000)))]);
  await openMacro(page, "Many");
  await button(page, "Select").click();
  await cards(page, 1).click();
  await cards(page, 3).click();
  await expect(page.locator("#side-title")).toHaveText("2 steps selected");
  await expect(button(page, "Repeat these")).toBeDisabled();
  await expect(side(page)).toContainText("choose ones that follow each other");
  await cards(page, 1).click({ modifiers: ["Shift"] });
  await expect(page.locator("#side-title")).toHaveText("3 steps selected");
  await button(page, "Turn off").click();
  await expect(steps(page).filter({ hasText: "Off" })).toHaveCount(3);
  await button(page, "Undo: 3 steps turned off").click();
  await expect(steps(page).filter({ hasText: "Off" })).toHaveCount(0);

  await button(page, "Select").click();
  await cards(page, 1).click();
  await cards(page, 2).click();
  await button(page, "Copy").click();
  await button(page, "Paste").click();
  await expect(steps(page)).toHaveCount(6);
  expect((await titles(page)).slice(-2)).toEqual(["Wait 1 second", "Wait 2 seconds"]);

  await button(page, "Select").click();
  await cards(page, 5).click();
  await cards(page, 2).click();
  await side(page).getByRole("button", { name: "Delete" }).click();
  await expect(steps(page)).toHaveCount(4);
});

test("shortens many waits after showing what comes out", async ({ page }) => {
  await openWith(page, [three()]);
  await openMacro(page, "Three waits");
  await button(page, "Select").click();
  await cards(page, 1).click();
  await cards(page, 3).click({ modifiers: ["Shift"] });
  await button(page, "Change waits").click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("take 6 s now and 3 s after the change");
  await dialog.getByRole("button", { name: "No longer than" }).click();
  await dialog.getByLabel("Seconds").fill("1.5");
  await expect(dialog).toContainText("take 6 s now and 4 s after the change");
  await dialog.getByRole("button", { name: "Before steps" }).click();
  await expect(dialog.getByRole("button", { name: "Change waits" })).toBeDisabled();
  await dialog.getByRole("button", { name: "All of them" }).click();
  await dialog.getByRole("button", { name: "Change waits" }).click();
  expect(await titles(page)).toEqual(["Wait 1 second", "Wait 1.5 seconds", "Wait 1.5 seconds"]);
  await button(page, "Undo: Waits changed").click();
  expect(await titles(page)).toEqual(["Wait 1 second", "Wait 2 seconds", "Wait 3 seconds"]);
});

test("repeats steps, folds them and keeps both ends together", async ({ page }) => {
  await openWith(page, [three()]);
  await openMacro(page, "Three waits");
  await button(page, "Select").click();
  await cards(page, 1).click();
  await cards(page, 2).click();
  await button(page, "Repeat these").click();
  await expect(page.locator("#side-title")).toHaveText("Repeat these up to 3 times");
  await page.getByLabel("Times, at most").fill("12");
  expect(await titles(page)).toEqual(["Repeat these up to 12 times", "Wait 1 second", "Wait 2 seconds", "End of the repeat", "Wait 3 seconds"]);
  await button(page, "Fold").click();
  await expect(steps(page)).toHaveCount(2);
  await expect(steps(page).first()).toContainText("inside, folded");
  await button(page, "Unfold").click();
  await page.getByRole("switch", { name: "This step is on" }).click();
  await expect(cards(page, 4)).toContainText("Off");
  await page.getByRole("switch", { name: "This step is on" }).click();
  await cards(page, 4).focus();
  await page.keyboard.press("Delete");
  expect(await titles(page)).toEqual(["Wait 1 second", "Wait 2 seconds", "Wait 3 seconds"]);
});

test("remembers and counts values", async ({ page }) => {
  await openWith(page, [macro("count", "Counter", [wait("w")])]);
  await openMacro(page, "Counter");
  await add(page, "Remember a value");
  await page.getByLabel("Name", { exact: true }).fill("bags");
  await button(page, "Add to it").click();
  await page.getByLabel("Value", { exact: true }).fill("2.5");
  await expect(steps(page).last()).toContainText("Add 2.5 to “bags”");
  await page.getByLabel("Value", { exact: true }).fill("lots");
  await expect(page.getByLabel("Value", { exact: true })).toHaveAttribute("aria-invalid", "true");
  await button(page, "Set it to").click();
  await button(page, "Text", ).click();
  await page.getByLabel("Value", { exact: true }).fill("full");
  await expect.poll(async () => (await storedMacro(page, "Counter")).steps[1]).toMatchObject({ type: "setVariable", name: "bags", change: { kind: "set", value: "full" } });
});

test("shows a recorded click and key as one step each, and every part on request", async ({ page }) => {
  await open(page);
  await openMacro(page);
  const before = await steps(page).count();
  expect(before).toBeLessThan(5);
  await steps(page).nth(1).click();
  await button(page, "Show each part").click();
  expect(await steps(page).count()).toBeGreaterThan(before);
});

test("a failed save is shown, keeps the change, and can be tried again", async ({ page }) => {
  await open(page, "?mockPersistMacros=1&mockStepMutationFailure=1");
  await openMacro(page);
  await add(page, "Wait");
  await expect(page.locator(".status")).toContainText("Not saved:");
  await expect(steps(page).last()).toContainText("Wait 1 second");
  await expect(page.getByRole("banner").getByRole("button", { name: "Try again" })).toBeVisible();
  await expect(page.locator(".ctl")).toContainText("Start is off.");
  expect((await storedMacro(page, "Demo text click")).steps).toHaveLength(5);
});

test("changing the name, notes and settings survives a reload", async ({ page }) => {
  await openWith(page, [three()]);
  await openMacro(page, "Three waits");
  await page.getByLabel("Notes").fill("For Mondays");
  await button(page, "Uneven timing").click();
  await page.getByLabel("Name of this macro").fill("Renamed");
  await expect.poll(async () => (await storedMacro(page, "Renamed"))?.playback.randomDelayMs).toBe(200);
  await expect.poll(async () => (await storedMacro(page, "Renamed"))?.notes).toBe("For Mondays");
  await page.reload();
  await openMacro(page, "Renamed");
  await expect(page.getByLabel("Notes")).toHaveValue("For Mondays");
  await expect(side(page)).toContainText("Add up to 0.2 seconds at random");
});

test("how often it plays is chosen in the sentence", async ({ page }) => {
  await openWith(page, [three()]);
  await openMacro(page, "Three waits");
  await page.locator("#word-runs").click();
  await side(page).getByRole("button", { name: /until I stop it/i }).click();
  await expect(page.locator("#word-runs")).toHaveText("until I stop it");
  await expect.poll(async () => (await storedMacro(page, "Three waits")).playback.runUntilStopped).toBe(true);
});

const moves = (count: number): InputStep[] => Array.from({ length: count }, (_, index) => wait(`s${index}`, 1_000 + index * 1_000));

test("a long macro stays short on screen, findable and in place", async ({ page }) => {
  await page.setViewportSize(MINIMUM_SIZE);
  await openWith(page, [macro("long", "Long", moves(240))]);
  await openMacro(page, "Long");
  await expect(page.locator("#flow.dense")).toBeVisible();
  const find = page.getByLabel("Find a step");
  await find.fill("wait 200 seconds");
  await find.press("Enter");
  await expect(page.locator("#side-title")).toHaveText("Wait 200 seconds");
  await expect(cards(page, 200)).toBeInViewport();
  await find.fill("");
  const before = (await cards(page, 199).boundingBox())!.y;
  await button(page, "Duplicate").click();
  await expect(side(page)).toContainText("Step 201 of 241");
  await expect.poll(async () => Math.abs((await cards(page, 199).boundingBox())!.y - before)).toBeLessThan(4);
  await page.locator("#flow").evaluate((element) => element.scrollTo(0, element.scrollHeight));
  await expect(cards(page, 241)).toBeInViewport();
});

test("ten thousand steps draw only what is on screen", async ({ page }) => {
  await open(page);
  await chooseFile(page, "long.json", JSON.stringify({ name: "Long recording", steps: Array.from({ length: 10_000 }, (_, index) => ({ type: "wait", durationMs: index + 1, delayMs: 1 })) }));
  await button(page, "Bring in 1 macro").click();
  await expect(page.getByLabel("Name of this macro")).toHaveValue("Long recording");
  expect(await steps(page).count()).toBeLessThan(800);
  await expect(async () => {
    await page.locator("#flow").evaluate((element) => element.scrollTo(0, element.scrollHeight));
    await expect(page.getByRole("button", { name: "10000 Wait 10 seconds" })).toBeInViewport({ timeout: 500 });
  }).toPass();
});

test("says which step cannot work and leads to it", async ({ page }) => {
  await openWith(page, [macro("held", "Held", [{ type: "mouseUp", id: "up", enabled: true, delayMs: 0, button: "left", x: 1, y: 2 }, click("c")])]);
  await openMacro(page, "Held");
  await page.locator(".note").getByRole("button", { name: "Show the step" }).click();
  await expect(page.locator("#step-up .card")).toHaveAttribute("aria-pressed", "true");
  await expect(checks(page)).toHaveCount(0);
  expect(await invoke(page, "playback_status")).toMatchObject({ state: "idle" });
});
