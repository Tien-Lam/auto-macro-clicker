import { expect, test, type Page } from "@playwright/test";
import { button, chooseFile, macro, NOTEPAD, open, openMacro, openWith, side, storedMacro, strip, toast, wait } from "./helpers";

const DEMO = "Demo text click";
const status = (page: Page) => side(page).getByRole("status").first();
async function openTrigger(page: Page, query = "?mockPersistMacros=1") {
  await open(page, query);
  await openMacro(page);
  await page.locator("#word-trigger").click();
  await expect(page.locator("#side-title")).toHaveText("What starts it?");
}
const trigger = async (page: Page, name = DEMO) => (await storedMacro(page, name)).trigger;
/** Stands in for a native key, button or timer. */
async function native(page: Page, action: "pressMockTrigger" | "releaseMockTrigger" | "runMockSchedule", id: string) {
  await page.evaluate(async ([name, macroId]) => {
    const modulePath = "/src/ipc.mock.ts";
    (await import(modulePath))[name](macroId);
  }, [action, id]);
}
const scheduled = () => macro("clock", "By the clock", [wait("w", 60_000)], { target: NOTEPAD, trigger: { kind: "schedule", schedule: { kind: "every", intervalMs: 90_500 } } });

test("a shortcut counts only once it is turned on", async ({ page }) => {
  await openTrigger(page);
  await button(page, "A keyboard shortcut").click();
  await expect(status(page)).toContainText("Not on yet. Only the Start button starts it now.");
  expect(await trigger(page)).toEqual({ kind: "manual" });
  const keys = page.getByLabel("Or press the keys here");
  await keys.press("Control+Alt+k");
  await expect(keys).toHaveValue("Ctrl+Alt+K");
  await button(page, "Press to start").click();
  await button(page, "Turn on Ctrl+Alt+K").click();
  await expect(toast(page)).toContainText("On. It starts when you press Ctrl+Alt+K.");
  // The form that version 1.1 can read too.
  expect(await trigger(page)).toEqual({ kind: "hotkey", combo: "Ctrl+Alt+K" });
  await button(page, "Run only while held").click();
  await expect(status(page)).toContainText("Ctrl+Alt+K still starts it.");
  await button(page, "Leave it as it was").click();
  expect(await trigger(page)).toEqual({ kind: "hotkey", combo: "Ctrl+Alt+K" });
});

test("the stop keys and the shortcut of another macro cannot be used", async ({ page }) => {
  await openWith(page, [macro("a", "First", [wait("a1")], { trigger: { kind: "hotkey", combo: "F7" } }), macro("b", "Second", [wait("b1")])]);
  await openMacro(page, "Second");
  await page.locator("#word-trigger").click();
  await button(page, "A keyboard shortcut").click();
  const keys = page.getByLabel("Or press the keys here");
  await keys.press("Control+Alt+Escape");
  await expect(status(page)).toContainText("Those are the stop keys.");
  await expect(page.getByRole("button", { name: /^Turn on/ })).toHaveCount(0);
  await keys.press("F7");
  await expect(status(page)).toContainText("“First” already uses F7.");
  await expect(page.getByRole("button", { name: /^Turn on/ })).toHaveCount(0);
  await keys.press("p");
  await expect(status(page)).toContainText("no longer type anything");
});

test("a shortcut that Windows refuses leaves the old one on", async ({ page }) => {
  await openTrigger(page, "?mockPersistMacros=1&mockNewHotkeyRegistrationFailure=1");
  await button(page, "A keyboard shortcut").click();
  await button(page, "Turn on F6").click();
  await expect(status(page)).toContainText("Only the Start button starts it now.");
  await expect(status(page)).toContainText("F6 doesn’t work, because Windows or another app has it.");
  await expect(toast(page)).toHaveCount(0);
  await expect.poll(() => trigger(page)).toEqual({ kind: "manual" });
});

test("a stored shortcut that does not work is shown where it can be fixed", async ({ page }) => {
  await openWith(page, [macro("a", "First", [wait("a1")], { trigger: { kind: "hotkey", combo: "F7" } })], {}, "&mockHotkeyRegistrationFailure=1");
  await button(page, "Something needs you").click();
  await button(page, "Choose another: Shortcut of “First”").click();
  await expect(page.locator("#side-title")).toHaveText("What starts it?");
  await expect(button(page, "Start")).toBeEnabled();
});

test("start and stop with the same shortcut, and run while a button is held", async ({ page }) => {
  await openTrigger(page);
  await button(page, "A keyboard shortcut").click();
  await button(page, "Turn on F6").click();
  await expect(toast(page)).toContainText("On.");
  const { id } = await storedMacro(page, DEMO);
  await native(page, "pressMockTrigger", id);
  await expect(strip(page)).toContainText("is running");
  await native(page, "pressMockTrigger", id);
  await expect(strip(page)).toContainText("stopped");
  await strip(page).getByRole("button", { name: "OK" }).click();

  await button(page, "A gamepad button").click();
  await button(page, "B or Circle").click();
  await button(page, "Run only while held").click();
  await button(page, "Turn on the B or Circle button").click();
  await expect.poll(() => trigger(page)).toEqual({ kind: "gamepadButton", device: null, button: "East", mode: "hold" });
  await native(page, "pressMockTrigger", id);
  await expect(strip(page)).toContainText("is running");
  await native(page, "releaseMockTrigger", id);
  await expect(strip(page)).not.toContainText("is running");
});

test("a schedule needs a window and a usable time", async ({ page }) => {
  await openTrigger(page);
  await button(page, "The clock").click();
  await expect(status(page)).toContainText("Choose a window too.");
  await expect(button(page, "Turn on this schedule")).toHaveCount(0);
  await button(page, NOTEPAD.title).click();
  const at = page.getByLabel("At", { exact: true });
  await at.fill("25:00");
  await expect(at).toHaveAttribute("aria-invalid", "true");
  await at.fill("21:45");
  await button(page, "Turn on this schedule").click();
  await expect.poll(() => trigger(page)).toEqual({ kind: "schedule", schedule: { kind: "daily", time: "21:45" } });
  expect((await storedMacro(page, DEMO)).target.kind).toBe("window");
  await button(page, "Again and again").click();
  await page.getByLabel("Every … minutes").fill("1.5");
  await button(page, "Turn on this schedule").click();
  await expect.poll(() => trigger(page)).toEqual({ kind: "schedule", schedule: { kind: "every", intervalMs: 90_000 } });
});

test("a scheduled start that is skipped is reported once", async ({ page }) => {
  await openWith(page, [scheduled()]);
  await native(page, "runMockSchedule", "clock");
  await expect(strip(page)).toContainText("is running");
  await native(page, "runMockSchedule", "clock");
  await expect(page.locator(".note")).toContainText("“By the clock” did not start at");
  await page.locator(".note").getByRole("button", { name: "OK" }).click();
  await expect(page.locator(".note")).toHaveCount(0);
});

test("the stop keys pause schedules until they are allowed again", async ({ page }) => {
  await openWith(page, [scheduled()], {}, "&mockEmergencyStopDuringPlaybackRun=1");
  await native(page, "runMockSchedule", "clock");
  await expect(page.getByText("Scheduled macros are paused.")).toBeVisible();
  await expect(strip(page)).toContainText("Schedules are paused too.");
  await strip(page).getByRole("button", { name: "OK" }).click();
  await native(page, "runMockSchedule", "clock");
  await page.waitForTimeout(300);
  await expect(strip(page)).toHaveCount(0);
  await button(page, "Allow them again").click();
  await expect(page.getByText("Scheduled macros are paused.")).toHaveCount(0);
});

test("a gamepad that does not work is explained, and no gamepad is fine", async ({ page }) => {
  await open(page, "?mockGamepadUnavailable=1");
  await page.getByRole("button", { name: /^Ready|^Not ready/ }).click();
  await expect(page.getByText(/gamepad support unavailable/)).toBeVisible();
  await openTrigger(page, "?mockNoGamepads=1");
  await button(page, "A gamepad button").click();
  await expect(side(page)).toContainText("No gamepad is connected now.");
});

test("the newest gamepad state wins, whichever arrives first", async ({ page }) => {
  await open(page, "?mockStaleGamepadHydration=1");
  await button(page, "Ready").click();
  await expect(page.getByText(/late initialization failure/)).toBeVisible();
  await open(page, "?mockReverseGamepadEvent=1");
  await page.waitForTimeout(100);
  await button(page, "Ready").click();
  await expect(page.getByText("Xbox Wireless Controller is connected.")).toBeVisible();
});

for (const query of ["mockInvalidStoredGamepad", "mockLegacyNamedGamepad"]) test(`a stored gamepad button that cannot work can be replaced (${query})`, async ({ page }) => {
  await openTrigger(page, `?${query}=1`);
  await button(page, "Y or Triangle").click();
  await button(page, "Turn on the Y or Triangle button").click();
  await expect.poll(() => trigger(page)).toMatchObject({ kind: "gamepadButton", device: null, button: "North" });
});

test("nothing from a file can start by itself", async ({ page }) => {
  await open(page);
  await chooseFile(page, "timed.json", JSON.stringify({ schemaVersion: 1, name: "Timed elsewhere", steps: [], trigger: { kind: "schedule", schedule: { kind: "every", intervalMs: 1_000 } } }));
  await button(page, "Bring in 1 macro").click();
  await expect.poll(async () => (await storedMacro(page, "Timed elsewhere"))?.trigger).toEqual({ kind: "manual" });
});
