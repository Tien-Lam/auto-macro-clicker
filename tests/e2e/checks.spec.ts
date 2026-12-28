import { expect, test, type Page } from "@playwright/test";
import type { VisualRule } from "../../src/visual-conditions";
import { button, checks, chooseFile, click, download, macro, openMacro, openWith, side, steps, storedChecks, strip, toast, wait } from "./helpers";

const fixture = () => macro("m", "Checked", [click("one"), wait("two", 1_000), wait("three", 2_000)]);
async function addCheck(page: Page, kind: string, query = "", step = 1) {
  await openWith(page, [fixture()], {}, query);
  await openMacro(page, "Checked");
  await steps(page).nth(step - 1).click();
  await button(page, "Add a check").click();
  await page.getByRole("dialog").getByRole("button", { name: kind, exact: true }).click();
}
const firstRule = async (page: Page) => (await storedChecks(page, "m"))[0];
const look = (page: Page) => button(page, "Check the screen now").click();
const choice = (page: Page, group: string, name: string) => page.getByRole("group", { name: group, exact: true }).getByRole("button", { name, exact: true });

test("takes a picture on the screen and looks for it", async ({ page }) => {
  await addCheck(page, "A picture");
  await expect(page.getByAltText("The picture to look for")).toBeVisible();
  await expect(checks(page)).toContainText("Look for the picture");
  await look(page);
  await expect(side(page).getByRole("status")).toContainText("No input sent");
  await choice(page, "Not found", "Jump ahead").click();
  await expect(checks(page)).toContainText("Not found: jump to step");
  await choice(page, "Where to look", "Anywhere on the screen").click();
  await expect.poll(() => firstRule(page)).toMatchObject({ beforeStepId: "one", scope: { kind: "screen" }, reference: { width: 80, height: 40 }, onMismatch: { kind: "jump" } });
});

test("tells a poor match from a screen that cannot be read", async ({ page }) => {
  await addCheck(page, "A picture", "&mockVisualMismatch=1");
  await look(page);
  await expect(side(page).getByRole("status")).toContainText("No match");
  await page.getByLabel("How alike, in %").fill("80");
  await look(page);
  await expect(side(page).getByRole("status")).toContainText("Match found (80.0%)");
});
test("a screen that cannot be read is an error, never “not found”", async ({ page }) => {
  await addCheck(page, "A picture", "&mockScreenCaptureFailure=1");
  await look(page);
  await expect(side(page).getByRole("alert")).toContainText("no condition outcome was taken");
  await expect(side(page).getByRole("status")).toHaveCount(0);
});

test("a cancelled or failed pick adds nothing", async ({ page }) => {
  await addCheck(page, "A picture", "&mockScreenPickCancelled=1");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(checks(page)).toHaveCount(0);
  await page.goto("/?mockPersistMacros=1&mockScreenPickFailure=1");
  await openMacro(page, "Checked");
  await steps(page).first().click();
  await button(page, "Add a check").click();
  await button(page, "A picture").click();
  await expect(page.getByRole("alert")).toContainText("The picture was not taken.");
  await expect(checks(page)).toHaveCount(0);
});

test("looks for a color at a spot or in an area", async ({ page }) => {
  await addCheck(page, "A color");
  await look(page);
  await expect(side(page).getByRole("status")).toContainText("Color not found. Read: #646464.");
  await page.getByLabel(/^The color, #/).fill("#606060");
  await look(page);
  await expect(side(page).getByRole("status")).toContainText("Color found");
  await button(page, "Pick the color on the screen").click();
  await expect(page.getByLabel("The color, #0cc85a")).toBeVisible();
  await expect(page.getByLabel("Across")).toHaveValue("-1200");
  await choice(page, "Where to look", "In one area").click();
  await button(page, "Pick the area on the screen").click();
  await expect(side(page)).toContainText("80 by 40 pixels at -1200, 340.");
  await expect.poll(async () => (await firstRule(page))?.detector).toEqual({ kind: "pixel", scope: { kind: "region", rect: { x: -1200, y: 340, width: 80, height: 40 } }, color: "#0cc85a", tolerance: 10 });
});

test("reads a bar and never calls an unreadable one empty", async ({ page }) => {
  await addCheck(page, "How full a bar is");
  await look(page);
  await expect(side(page).getByRole("status")).toContainText("Could not tell");
  await page.getByRole("switch", { name: "Check the empty part too" }).click();
  await page.getByLabel(/^Color of the empty part/).fill("#646464");
  await look(page);
  await expect(side(page).getByRole("status")).toContainText("Read: 0%");
  await page.getByRole("switch", { name: "Check the empty part too" }).click();
  await page.getByLabel(/^Color of the full part/).fill("#646464");
  await choice(page, "It should be", "At most").click();
  await page.getByLabel("% full").fill("100");
  await look(page);
  await expect(side(page).getByRole("status")).toContainText("The bar is at this level. Read: 100%.");
  await button(page, "Pick the bar on the screen").click();
  await expect.poll(async () => (await firstRule(page))?.detector).toMatchObject({ kind: "bar", color: "#646464", comparison: "atMost", percent: 100, scope: { rect: { x: -1200, y: 340, width: 80, height: 40 } } });
  expect((await firstRule(page)).detector).not.toHaveProperty("emptyColor");
});

test("finds words, waits for them, clicks there and remembers them", async ({ page }) => {
  await addCheck(page, "Some words");
  const words = page.getByLabel("Words to find");
  await words.fill("bag FULL");
  await look(page);
  await expect(side(page).getByRole("status")).toContainText("Words found. Read: Bag full 73 / 100.");
  await words.fill("");
  await expect(words).toHaveAttribute("aria-invalid", "true");
  await words.fill("bag FULL");
  await choice(page, "How patient", "Wait until it is there").click();
  await page.getByLabel("Give up after … seconds").fill("5");
  await page.getByRole("switch", { name: "Click exactly where it was found" }).click();
  await page.getByLabel("Shift across, in pixels").fill("12");
  await page.getByLabel("Remember what it read as").fill("seen");
  await expect(checks(page)).toContainText("Wait until the words “bag FULL” is there");
  await expect(checks(page)).toContainText("click right there");
  await expect(steps(page).first()).toContainText("Click where it was found");
  await expect.poll(() => firstRule(page)).toMatchObject({
    detector: { kind: "text", text: "bag FULL" }, wait: { until: "match", timeoutMs: 5_000, intervalMs: 250, onTimeout: { kind: "skip" } },
    matchPosition: { offsetX: 12, offsetY: 0 }, storeAs: "seen",
  });
  // What is waited for to go away has no place.
  await choice(page, "How patient", "Wait until it is gone").click();
  await expect(page.getByRole("switch", { name: "Click exactly where it was found" })).toHaveCount(0);
});

test("skips a whole recorded click, and says when an older check skips only the press", async ({ page }) => {
  const at = { enabled: true, delayMs: 0, button: "left" as const, x: 5, y: 5 };
  const recorded = macro("m", "Checked", [{ ...at, type: "mouseDown", id: "down" }, { ...at, type: "mouseUp", id: "up" }, wait("end", 100)]);
  const older: VisualRule = { id: "old", beforeStepId: "down", enabled: true, detector: { kind: "chance", percent: 50 }, onMatch: { kind: "continue" }, onMismatch: { kind: "skip" } };
  await openWith(page, [recorded], { m: [older] });
  await openMacro(page, "Checked");
  await expect(checks(page)).toContainText("No: skip only the press");
  await checks(page).click();
  await expect(choice(page, "No", "Skip only the press")).toHaveAttribute("aria-pressed", "true");
  await expect(side(page)).toContainText("The button is still let go later");
  await choice(page, "No", "Skip the whole click").click();
  await expect.poll(async () => (await firstRule(page)).onMismatch).toEqual({ kind: "skipClick" });
  await expect(choice(page, "No", "Skip only the press")).toHaveCount(0);
  await expect(checks(page)).toContainText("No: skip the whole click");
});

test("a new check on a recorded click skips all of it, with or without a wait", async ({ page }) => {
  const at = { enabled: true, delayMs: 0, button: "left" as const, x: 5, y: 5 };
  await openWith(page, [macro("m", "Checked", [{ ...at, type: "mouseDown", id: "down" }, { ...at, type: "mouseUp", id: "up" }, wait("end", 100)])]);
  await openMacro(page, "Checked");
  await steps(page).first().click();
  await button(page, "Show each part").click();
  await steps(page).first().click();
  await button(page, "Add a check").click();
  await page.getByRole("dialog").getByRole("button", { name: "A color", exact: true }).click();
  await expect.poll(async () => (await firstRule(page))?.onMismatch).toEqual({ kind: "skipClick" });
  await choice(page, "How patient", "Wait until it is there").click();
  await expect(choice(page, "After 10 s", "Skip the whole click")).toHaveAttribute("aria-pressed", "true");
  await choice(page, "How patient", "Look once").click();
  await expect.poll(async () => (await firstRule(page))?.onMismatch).toEqual({ kind: "skipClick" });
});

test("a wait saved by an older version keeps skipping the whole click without the wait", async ({ page }) => {
  const at = { enabled: true, delayMs: 0, button: "left" as const, x: 5, y: 5 };
  const older: VisualRule = { id: "old", beforeStepId: "down", enabled: true, detector: { kind: "pixel", scope: { kind: "screen" }, color: "#ff0000", tolerance: 0 },
    onMatch: { kind: "continue" }, onMismatch: { kind: "stop" }, wait: { until: "match", timeoutMs: 5_000, intervalMs: 250, onTimeout: { kind: "skip" } } };
  await openWith(page, [macro("m", "Checked", [{ ...at, type: "mouseDown", id: "down" }, { ...at, type: "mouseUp", id: "up" }, wait("end", 100)])], { m: [older] });
  await openMacro(page, "Checked");
  await expect(checks(page)).toContainText("After 5 s: skip the whole click");
  await checks(page).click();
  await choice(page, "How patient", "Look once").click();
  await expect.poll(async () => (await firstRule(page)).onMismatch).toEqual({ kind: "skipClick" });
});

test("compares a number and never guesses between two", async ({ page }) => {
  await addCheck(page, "A number");
  await look(page);
  await expect(side(page).getByRole("status")).toContainText("Could not tell: the area shows 2 numbers");
  await choice(page, "Which number", "One of several").click();
  await look(page);
  await expect(side(page).getByRole("status")).toContainText("The number matches. Read: 73.");
  const value = page.getByLabel("Number", { exact: true });
  await value.fill("1,000");
  await expect(value).toHaveAttribute("aria-invalid", "true");
  await value.fill("-2.5");
  await expect.poll(async () => (await firstRule(page))?.detector).toMatchObject({ kind: "number", value: -2.5, position: 1 });
});

test("chance needs no screen", async ({ page }) => {
  await addCheck(page, "Chance", "&mockScreenCaptureFailure=1");
  await page.getByLabel("Chance in %").fill("60");
  await button(page, "Try it once").click();
  await expect(side(page).getByRole("status")).toContainText("This try matched");
  await expect(page.getByRole("group", { name: "How patient" })).toHaveCount(0);
  await expect.poll(async () => (await firstRule(page))?.detector).toEqual({ kind: "chance", percent: 60 });
});

test("a check on the end of a repeat leaves it, and a remembered value can decide", async ({ page }) => {
  await openWith(page, [macro("m", "Checked", [{ type: "loopStart", id: "s", enabled: true, delayMs: 0, count: 9 }, { type: "setVariable", id: "v", enabled: true, delayMs: 0, name: "n", change: { kind: "add", amount: 1 } }, { type: "loopEnd", id: "e", enabled: true, delayMs: 0 }])]);
  await openMacro(page, "Checked");
  await steps(page).last().click();
  await button(page, "Add a check").click();
  await button(page, "A remembered value").click();
  await page.getByLabel("Which value").fill("n");
  await page.getByLabel("Value", { exact: true }).fill("4");
  await expect(checks(page)).toContainText("Yes: leave the repeat");
  await expect.poll(() => firstRule(page)).toMatchObject({ beforeStepId: "e", onMatch: { kind: "exitLoop" }, detector: { kind: "variable", name: "n", value: 4 } });
  await page.getByLabel("Which value").fill("m");
  await expect(page.locator(".ctl")).toContainText("nothing remembers a value called “m”");
  await expect(button(page, "Start")).toBeDisabled();
});

test("removing a check or its step can be undone", async ({ page }) => {
  await addCheck(page, "Chance");
  await expect(checks(page)).toHaveCount(1);
  await button(page, "Remove check").click();
  await expect(checks(page)).toHaveCount(0);
  await toast(page).getByRole("button", { name: "Undo" }).click();
  await expect(checks(page)).toHaveCount(1);
  await steps(page).first().click();
  await button(page, "Delete").click();
  await expect(checks(page)).toHaveCount(0);
  await expect.poll(() => storedChecks(page, "m")).toEqual([]);
  await toast(page).getByRole("button", { name: "Undo" }).click();
  await expect.poll(() => storedChecks(page, "m")).toHaveLength(1);
});

test("checks from a file that fit no step come in turned off and can be repaired", async ({ page }) => {
  await addCheck(page, "Chance");
  await expect.poll(() => storedChecks(page, "m")).toHaveLength(1);
  await button(page, "Go to the step").click();
  await button(page, "Done").click();
  await button(page, "Export").click();
  const { raw } = await download(page, () => button(page, "Export: Checks only").click());
  const plan = JSON.parse(raw);
  plan.key.macroId = "elsewhere";
  plan.rules[0].beforeStepId = "gone";
  await button(page, "Back to your macros").click();
  await chooseFile(page, "checks.json", JSON.stringify(plan));
  await expect(page.getByRole("dialog")).toContainText("Checks that fit no step come in turned off.");
  await page.getByRole("dialog").getByRole("button", { name: "Checked", exact: true }).click();
  await button(page, "Bring them in").click();
  await expect.poll(async () => (await storedChecks(page, "m")).map(({ enabled }) => enabled)).toEqual([true, false]);
});

test("a macro takes 32 checks and no more", async ({ page }) => {
  const many = Array.from({ length: 33 }, (_, index) => wait(`w${index}`));
  const rules = many.slice(0, 32).map(({ id }): VisualRule => ({ id: `r-${id}`, beforeStepId: id, enabled: true, detector: { kind: "chance", percent: 50 }, onMatch: { kind: "continue" }, onMismatch: { kind: "skip" } }));
  await openWith(page, [macro("m", "Checked", many)], { m: rules });
  await openMacro(page, "Checked");
  await page.locator("#flow").evaluate((element) => element.scrollTo(0, element.scrollHeight));
  await page.locator("#step-w32 .card").click();
  await button(page, "Add a check").click();
  await expect(page.getByRole("dialog")).toContainText("32 checks, which is the most it can have");
});

test("picks the place of a click, and keeps it when the pick is cancelled or fails", async ({ page }) => {
  await openWith(page, [fixture()]);
  await openMacro(page, "Checked");
  await steps(page).first().click();
  await button(page, "Pick it on the screen").press("Enter");
  await expect(page.getByLabel("Across")).toHaveValue("-1200");
  await expect(page.getByLabel("Down")).toHaveValue("340");
  await expect(button(page, "Pick it on the screen")).toBeFocused();
  for (const query of ["mockScreenPickCancelled", "mockScreenPickFailure"]) {
    await page.goto(`/?mockPersistMacros=1&${query}=1`);
    await openMacro(page, "Checked");
    await steps(page).first().click();
    await page.getByLabel("Across").fill("7");
    await button(page, "Pick it on the screen").click();
    if (query === "mockScreenPickFailure") await expect(side(page).getByRole("alert")).toContainText("cannot copy the desktop");
    await expect(page.getByLabel("Across")).toHaveValue("7");
  }
});

test("a pick that ends after another step was chosen changes nothing", async ({ page }) => {
  await openWith(page, [fixture()], {}, "&mockScreenPickDelay=1");
  await openMacro(page, "Checked");
  await steps(page).first().click();
  await button(page, "Pick it on the screen").click();
  await steps(page).nth(1).click();
  await page.waitForTimeout(700);
  await steps(page).first().click();
  await expect(page.getByLabel("Across")).toHaveValue("100");
  await expect(strip(page)).toHaveCount(0);
});
