import { expect, test, type Page } from "@playwright/test";
import { button, chooseFile, download, expectAccessible, expectFits, macroRow, MINIMUM_SIZE, open, THEMES, toast } from "./helpers";

const MAC = "?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1";
const EDITING = "MacBook editing macro";
const MAC_MACRO = {
  schemaVersion: 2, platform: "macos", id: "from-another-mac", name: "From another Mac", target: { kind: "global", platform: "macos" }, trigger: { kind: "manual" },
  playback: { repeatCount: 1, durationMs: null, initialDelayMs: 0, repeatDelayMs: 0, timingMode: "recorded", fixedStepDelayMs: 40 },
  steps: [{ type: "wait", id: "wait", enabled: true, delayMs: 0, durationMs: 25 }], notes: "", createdAt: "2026-08-19T00:00:00Z", updatedAt: "2026-08-19T00:00:00Z",
};
const target = (page: Page) => page.getByRole("combobox", { name: "Window to run in" });
const rows = (page: Page) => page.locator(".schema-v2-row");
async function openMac(page: Page, extra = "") {
  await open(page, `${MAC}${extra}`);
  await macroRow(page, EDITING).click();
  await expect(rows(page)).not.toHaveCount(0);
}
async function chooseEditor(page: Page): Promise<string> {
  const id = await target(page).locator("option", { hasText: "Editor · Window 1" }).getAttribute("value");
  await target(page).selectOption(id!);
  return id!;
}
const exported = async (page: Page, name: "Save the unsaved version to a file" | "Save to a file") => JSON.parse((await download(page, () => button(page, name).click())).raw);
const saysRunning = (page: Page) => expect(page.getByRole("region", { name: "What is happening now" })).toContainText("is running");

test("the first screen uses Mac words and offers only what this Mac build can do", async ({ page }) => {
  await open(page, MAC);
  await expect(page.locator(".page")).toContainText("Control+Option+Escape stops everything");
  await expect(page.locator("body")).not.toContainText("Ctrl+Alt+Esc");
  await expect(page.getByRole("button", { name: /^Click for me/ })).toHaveCount(0);
  await expect(button(page, "Record what I do")).toBeEnabled();
});

test("a new macro is made, recorded and started", async ({ page }) => {
  await open(page, "?mockPlatform=macos&mockMacTargets=1&mockLocalDevelopment=1");
  await button(page, "Record what I do").click();
  const run = button(page, "Run");
  await expect(run).toBeDisabled();
  await chooseEditor(page);
  await button(page, "Record").click();
  await expect(button(page, "Your macros")).toBeDisabled();
  await button(page, "Stop recording").click();
  await expect(run).toBeEnabled();
  await run.click();
  await saysRunning(page);
});

test("a clicker is made, changed, saved and started in a chosen window", async ({ page }) => {
  await open(page, "?mockPlatform=macos&mockMacTargets=1&mockLocalDevelopment=1");
  await page.getByRole("button", { name: /^Click for me/ }).click();
  const say = page.locator(".mac-clicker .say");
  await expect(say).toHaveText("Click the left button 10 times a second, where my pointer is, until I stop it.");
  await expect(button(page, "Record")).toHaveCount(0);
  await expect(button(page, "Run")).toBeDisabled();
  await chooseEditor(page);
  await button(page, "Double-click").click();
  await button(page, "Right").click();
  await button(page, "Once a second").click();
  await button(page, "A number of clicks").click();
  await page.getByLabel("Double-clicks").fill("12");
  await expect(say).toHaveText("Double-click the right button once a second, where my pointer is, until it has double-clicked 12 times.");
  await button(page, "Save").click();
  await expect(toast(page)).toContainText("My clicker saved");
  await button(page, "Your macros").click();
  await macroRow(page, "My clicker").click();
  await expect(say).toContainText("12 times");
  await chooseEditor(page);
  await button(page, "Run").click();
  await saysRunning(page);
  await expect(button(page, "Right")).toBeDisabled();
});

test("a clicker takes its spot from the pointer after a countdown that can be cancelled", async ({ page }) => {
  await page.clock.install();
  await open(page, "?mockPlatform=macos&mockMacTargets=1&mockLocalDevelopment=1");
  await page.getByRole("button", { name: /^Click for me/ }).click();
  await button(page, "Always the same spot").click();
  await expect(page.getByText(/taken in 5 seconds/)).toBeVisible();
  await button(page, "Cancel").click();
  await expect(button(page, "Where my pointer is")).toHaveAttribute("aria-pressed", "true");
  await button(page, "Always the same spot").click();
  for (const left of ["4 seconds", "3 seconds", "2 seconds", "1 second"]) {
    await page.clock.runFor(1_000);
    await expect(page.getByText(`taken in ${left}.`)).toBeVisible();
  }
  await page.clock.runFor(1_000);
  await expect(page.getByText("The spot is 512 across and 340 down.")).toBeVisible();
  const { playback, steps } = await exported(page, "Save the unsaved version to a file");
  expect(playback).not.toHaveProperty("useCurrentPosition");
  expect(steps[0].position).toMatchObject({ x: 512.25, y: 340 });
});

test("a clicker can be shown as steps, with its run settings", async ({ page }) => {
  await open(page, "?mockPlatform=macos&mockMacTargets=1&mockLocalDevelopment=1");
  await page.getByRole("button", { name: /^Click for me/ }).click();
  await button(page, "Show as steps").click();
  await expect(rows(page)).toHaveCount(2);
  await expect(page.getByLabel("Run until I stop it")).toBeChecked();
  // A new clicker has no spot yet, so only its own page can turn this off.
  await expect(page.getByLabel("Click where my pointer is")).toBeChecked();
  await expect(page.getByLabel("Click where my pointer is")).toBeDisabled();
  await page.getByLabel("Run until I stop it").uncheck();
  await page.getByLabel("How many times").fill("4");
  await button(page, "Show as a clicker").click();
  await expect(page.locator(".mac-clicker .say")).toContainText("until it has clicked 4 times.");
  await button(page, "Some time has passed").click();
  await button(page, "Show as steps").click();
  await expect(page.getByLabel("Minutes until it stops")).toHaveValue("5");
  await page.getByLabel("Run until I stop it").uncheck();
  await button(page, "Show as a clicker").click();
  await expect(page.locator(".mac-clicker .say")).toContainText("until it has clicked 1 time or 5 minutes have passed.");
});

test("a deleted macro can be brought back", async ({ page }) => {
  await open(page, "?mockPlatform=macos&mockMacTargets=1&mockLocalDevelopment=1");
  await chooseFile(page, "mac.json", JSON.stringify(MAC_MACRO));
  await button(page, "Bring in 1 macro").click();
  await expect(rows(page)).toHaveCount(1);
  await expect(button(page, "Delete")).toBeEnabled();
  await button(page, "Delete").click();
  await toast(page).getByRole("button", { name: "Bring it back" }).click();
  await expect(page.getByRole("heading", { name: "From another Mac", level: 1 })).toBeVisible();
  await expect(rows(page)).toHaveCount(1);
});

test("a window is chosen from names without paths, and keys are changed by code", async ({ page }) => {
  await openMac(page);
  expect(await chooseEditor(page)).toMatch(/^macos-target:[0-9a-f]{64}$/);
  await expect(page.locator("body")).not.toContainText("/Applications/");
  await page.getByText("Change the key", { exact: true }).click();
  await expect(button(page, "Change the key code")).toBeEnabled();
  await button(page, "Change the key code").press("Enter");
  await page.getByLabel("Mac key code").fill("65536");
  await button(page, "Change it").press("Enter");
  await expect(page.getByRole("alert")).toContainText("whole number from 0 to 65535");
  await page.getByLabel("Mac key code").fill("12");
  await button(page, "Change it").press("Enter");
  await expect(rows(page).first()).toContainText("Press Q");
  const draft = await exported(page, "Save the unsaved version to a file");
  expect(draft.steps[0].key.keyCode).toBe(12);
  expect(draft.target.kind).toBe("window");
});

test("steps are copied, duplicated, undone and redone without touching what is stored", async ({ page }) => {
  await openMac(page);
  const count = await rows(page).count();
  await button(page, "Copy").click();
  await button(page, "Paste").click();
  await button(page, "Duplicate").click();
  await expect(rows(page)).toHaveCount(count + 2);
  await button(page, "Undo").focus();
  await page.keyboard.press("Control+z");
  await expect(rows(page)).toHaveCount(count + 1);
  await page.keyboard.press("Control+Shift+z");
  await expect(rows(page)).toHaveCount(count + 2);
  expect(new Set((await exported(page, "Save the unsaved version to a file")).steps.map(({ id }: { id: string }) => id)).size).toBe(count + 2);
  expect((await exported(page, "Save to a file")).steps).toHaveLength(count);
});

test("all waits change at once, and undo keeps the chosen window", async ({ page }) => {
  await openMac(page);
  const before = await rows(page).allTextContents();
  await button(page, "Change the timing").click();
  await page.getByLabel("All steps").check();
  await page.getByLabel("What to do").selectOption("set");
  await page.getByLabel("Milliseconds").fill("25");
  await button(page, "Change it").click();
  const waits = async () => (await exported(page, "Save the unsaved version to a file")).steps.map((step: { type: string; delayMs: number; durationMs?: number }) => step.type === "wait" ? step.durationMs : step.delayMs);
  expect(new Set(await waits())).toEqual(new Set([25]));
  expect(await rows(page).allTextContents()).not.toEqual(before);
  const id = await chooseEditor(page);
  await button(page, "Undo").click();
  await expect(target(page)).toHaveValue(id);
  expect(await rows(page).allTextContents()).toEqual(before);
  await expect(button(page, "Save")).toBeDisabled();
});

test("a macro is renamed and saved with its star and window, then deleted", async ({ page }) => {
  await open(page, `${MAC}&mockLocalDevelopment=1`);
  await button(page, `Favorite: ${EDITING}`).click();
  await macroRow(page, EDITING).click();
  const save = button(page, "Save");
  await expect(save).toBeDisabled();
  const id = await chooseEditor(page);
  await button(page, "Record").click();
  await expect(button(page, "Duplicate")).toBeDisabled();
  await button(page, "Stop recording").click();
  await page.getByLabel("Macro name").fill(" ");
  await expect(save).toBeDisabled();
  await page.getByLabel("Macro name").fill("Renamed macro");
  await save.click();
  await expect(toast(page)).toContainText("Renamed macro saved");
  await expect(target(page)).toHaveValue(id);
  await expect(button(page, "Run")).toBeEnabled();
  await button(page, "Your macros").click();
  await expect(button(page, "Favorite: Renamed macro")).toHaveAttribute("aria-pressed", "true");
  await expect(macroRow(page, EDITING)).toHaveCount(0);
  await macroRow(page, "Renamed macro").click();
  await button(page, "Delete").click();
  await expect(macroRow(page, "Renamed macro")).toHaveCount(0);
});

test("choosing a window is no change, and the run settings are saved", async ({ page }) => {
  await openMac(page, "&mockLocalDevelopment=1");
  await chooseEditor(page);
  await expect(button(page, "Run")).toBeEnabled();
  await expect(button(page, "Save")).toBeDisabled();
  await page.reload();
  await expect(macroRow(page, EDITING)).toBeVisible();
  await expect(page.getByRole("region", { name: /^Unsaved change/ })).toHaveCount(0);
  await macroRow(page, EDITING).click();
  await page.getByLabel("How many times").fill("3");
  await page.getByLabel("Seconds before it starts").fill("1.5");
  const { playback } = await exported(page, "Save the unsaved version to a file");
  expect(playback).toMatchObject({ repeatCount: 3, initialDelayMs: 1_500 });
  await button(page, "Save").click();
  await expect(toast(page)).toContainText("saved");
  await expect(page.getByLabel("How many times")).toHaveValue("3");
  await page.waitForTimeout(700);
  expect(await page.evaluate(() => localStorage.getItem("auto-macro-clicker-session-recovery") ?? "")).not.toContain("macos:");
});

test("a build for testing says so, and starts only in the chosen window", async ({ page }) => {
  await openMac(page, "&mockFinalCandidate=1");
  await expect(page.getByText(/This is a build for testing only/)).toBeVisible();
  await expect(page.getByText(/only go to the window you choose/)).toBeVisible();
  await expect(button(page, "Run")).toBeDisabled();
  await chooseEditor(page);
  await button(page, "Run").click();
  await saysRunning(page);
  await openMac(page, "&mockLocalDevelopment=1");
  await expect(page.getByText(/This is a test build/)).toBeVisible();
});

test("a permission is asked for once, then its setting can be opened", async ({ page }) => {
  await openMac(page, "&mockTargetControlNotGranted=1&mockCapabilityRequestDelayMs=300");
  await expect(target(page)).toBeDisabled();
  await button(page, "Request Target control access").click();
  await expect(page.locator(".native-state.requestPending")).toContainText("Target control");
  const settings = button(page, "Open Accessibility settings");
  await settings.press("Enter");
  await expect(settings).toBeFocused();
  await expect(target(page)).toBeDisabled();
});

test("a second permission keeps the way to the first refused one", async ({ page }) => {
  await openMac(page, "&mockRecordingNotGranted=1&mockTargetControlNotGranted=1&mockCapabilityRequestDelayMs=300");
  await button(page, "Request Recording access").click();
  const settings = button(page, "Open Input Monitoring settings");
  await expect(settings).toBeVisible();
  await button(page, "Request Target control access").click();
  await expect(page.locator(".native-state.requestPending")).toHaveCount(1);
  await expect(button(page, "Open Accessibility settings")).toBeVisible();
  await expect(settings).toBeVisible();
});

test("the ready page lists the permissions with where to turn them on", async ({ page }) => {
  await open(page, `${MAC}&mockRecordingNotGranted=1&mockTargetControlNotGranted=1&mockGrantRecordingAfterRequest=1`);
  await page.getByRole("button", { name: /^Not ready|^Something needs you/ }).click();
  await expect(page.getByText(/Turn it on under Input Monitoring/)).toBeVisible();
  await button(page, "Ask for it: Record what you do").click();
  await expect(button(page, "Ask for it: Record what you do")).toHaveCount(0);
  await button(page, "Ask for it: Bring the right window to the front").click();
  await expect(button(page, "Open this setting: Bring the right window to the front")).toBeVisible();
});

test("every reason why a window cannot be used is told, and no other window is taken instead", async ({ page }) => {
  test.slow();
  const reasons = {
    staleTarget: "That window has changed", missingTarget: "That window is gone", ambiguousTarget: "Two windows look the same", focusRefused: "did not let its window come to the front",
    permissionLost: "no longer lets this app", protectedDestination: "window is protected", unsupported: "can’t be chosen on this computer", backendError: "could not check that window",
  };
  for (const [reason, message] of Object.entries(reasons)) {
    await openMac(page, `&mockTargetSelectionFailure=${reason}`);
    await chooseEditor(page);
    await expect(page.getByRole("alert")).toContainText(message);
    if (reason !== "backendError") await expect(page.getByRole("alert")).not.toContainText("macOS");
    await expect(target(page)).toBeFocused();
    await expect(target(page)).toHaveValue("");
    await expect(target(page).locator("option", { hasText: /Global/i })).toHaveCount(0);
  }
});

test("a window choice ends with the session, and failures are shown in full", async ({ page }) => {
  await openMac(page, "&mockSessionTransitionAfterTargetSelection=1");
  await chooseEditor(page);
  await expect(page.getByRole("alert")).toContainText("Choose the window again");
  await expect(target(page)).toHaveValue("");
  await openMac(page, "&mockTargetRefreshFailure=1");
  await button(page, "Refresh the list of windows").click();
  await expect(page.getByRole("alert")).toContainText("Target refresh failed.");
});

test("an answer for one macro never lands in another", async ({ page }) => {
  await openMac(page, "&mockMultipleForeignSchemaV2=1&mockTargetSelectionDelayMs=600");
  await chooseEditor(page);
  await button(page, "Your macros").click();
  await macroRow(page, "MacBook review macro").click();
  await expect(target(page)).toBeEnabled();
  await page.waitForTimeout(700);
  await expect(target(page)).toHaveValue("");
  await expect(button(page, "Save the unsaved version to a file")).toBeDisabled();
});

test("a draft survives leaving the page and a restart, but not its window", async ({ page }) => {
  await openMac(page, "&mockFinalCandidate=1");
  const count = await rows(page).count();
  await button(page, "Duplicate").click();
  await expect.poll(() => page.evaluate(() => localStorage.getItem("auto-macro-clicker-session-recovery") ?? "")).toContain("macos");
  await button(page, "Your macros").click();
  await macroRow(page, EDITING).click();
  await expect(rows(page)).toHaveCount(count + 1);
  await page.reload();
  await page.getByRole("region", { name: `Unsaved change to ${EDITING}` }).getByRole("button", { name: "Bring it back" }).click();
  await expect(rows(page)).toHaveCount(count + 1);
  await expect(target(page)).toHaveValue("");
  await expect(button(page, "Run")).toBeDisabled();
});

test("a change that is undone leaves nothing to save", async ({ page }) => {
  const kept = () => page.evaluate(() => localStorage.getItem("auto-macro-clicker-session-recovery") ?? "");
  await openMac(page);
  const count = await rows(page).count();
  await button(page, "Duplicate").click();
  await expect(button(page, "Save")).toBeEnabled();
  await expect.poll(kept).toContain("macos:");
  await button(page, "Undo").click();
  await expect(rows(page)).toHaveCount(count);
  await expect(button(page, "Save")).toBeDisabled();
  await expect(toast(page)).toContainText("Nothing is left to save.");
  await expect.poll(kept).not.toContain("macos:");
  await button(page, "Redo").click();
  await expect(rows(page)).toHaveCount(count + 1);
  await expect(button(page, "Save")).toBeEnabled();
  await expect.poll(kept).toContain("macos:");
  await button(page, "Undo").click();
  await expect.poll(kept).not.toContain("macos:");
  await page.reload();
  await expect(macroRow(page, EDITING)).toBeVisible();
  await expect(page.getByRole("region", { name: /^Unsaved change/ })).toHaveCount(0);
});

test("a change that was brought back can be changed back to what was saved", async ({ page }) => {
  const kept = () => page.evaluate(() => localStorage.getItem("auto-macro-clicker-session-recovery") ?? "");
  await openMac(page, "&mockLocalDevelopment=1");
  const name = page.getByLabel("Macro name");
  await name.fill("Another name");
  await expect.poll(kept).toContain("Another name");
  await page.reload();
  await button(page, "Bring it back").click();
  await expect(name).toHaveValue("Another name");
  await name.fill(EDITING);
  await expect(button(page, "Save")).toBeDisabled();
  await expect.poll(kept).not.toContain("macos:");
  await expect(name).toHaveValue(EDITING);
});

test("a check that was not saved is offered under the name of its macro, which then opens", async ({ page }) => {
  await openMac(page);
  await page.getByText("Checks (0)").click();
  await button(page, "Chance").click();
  await expect.poll(() => page.evaluate(() => localStorage.getItem("auto-macro-clicker-session-recovery") ?? "")).toContain("visual:");
  await page.reload();
  await page.getByRole("region", { name: `Unsaved change to ${EDITING}` }).getByRole("button", { name: "Bring it back" }).click();
  await expect(page.getByText("Your unsaved change is back.")).toBeVisible();
  await expect(page.getByText("Checks (1)")).toBeVisible();
});

test("a new list of windows asks for a choice only when one was made", async ({ page }) => {
  await openMac(page);
  const again = page.getByText("The list is new. Choose the window again.");
  await button(page, "Refresh the list of windows").click();
  await expect(target(page)).toBeEnabled();
  await expect(again).toHaveCount(0);
  await chooseEditor(page);
  await expect(toast(page)).toContainText("It will run in");
  await button(page, "Refresh the list of windows").click();
  await expect(again).toBeVisible();
});

test("a recording replaces the steps, can be undone, and does not come back", async ({ page }) => {
  await openMac(page, "&mockLocalDevelopment=1&mockMacRecording=steps");
  const before = await rows(page).allTextContents();
  await chooseEditor(page);
  await button(page, "Record").click();
  await button(page, "Stop recording").click();
  await expect(rows(page)).toHaveCount(1);
  await expect(toast(page)).toContainText("Your recording is in the macro.");
  await button(page, "Undo").click();
  await expect(rows(page)).toHaveCount(before.length);
  expect(await rows(page).allTextContents()).toEqual(before);
  await button(page, "Your macros").click();
  await macroRow(page, EDITING).click();
  await expect(rows(page)).toHaveCount(before.length);
  await page.waitForTimeout(300);
  expect(await rows(page).allTextContents()).toEqual(before);
  await expect(button(page, "Save")).toBeDisabled();
});

test("an empty recording leaves the steps alone", async ({ page }) => {
  await openMac(page, "&mockLocalDevelopment=1&mockMacRecording=empty");
  const before = await rows(page).allTextContents();
  await button(page, "Duplicate").click();
  await expect(rows(page)).toHaveCount(before.length + 1);
  await chooseEditor(page);
  await button(page, "Record").click();
  await button(page, "Stop recording").click();
  await expect(toast(page)).toContainText("Nothing was recorded, so the steps are as they were.");
  await expect(rows(page)).toHaveCount(before.length + 1);
  await button(page, "Your macros").click();
  await macroRow(page, EDITING).click();
  await page.waitForTimeout(300);
  await expect(rows(page)).toHaveCount(before.length + 1);
});

for (const keep of [false, true]) test(`an interrupted recording is ${keep ? "kept" : "thrown away"} when asked`, async ({ page }) => {
  await openMac(page, "&mockLocalDevelopment=1&mockMacRecording=interrupted");
  const before = await rows(page).allTextContents();
  await button(page, "Duplicate").click();
  await expect(rows(page)).toHaveCount(before.length + 1);
  await chooseEditor(page);
  await button(page, "Record").click();
  await expect(button(page, "Keep the recording")).toBeVisible();
  await expect(rows(page)).toHaveCount(1);
  await button(page, keep ? "Keep the recording" : "Throw the recording away").click();
  await expect(button(page, "Keep the recording")).toHaveCount(0);
  await expect(rows(page)).toHaveCount(keep ? 1 : before.length + 1);
  // The changes before the recording can still be undone.
  await button(page, "Undo").click();
  await expect(rows(page)).toHaveCount(keep ? before.length + 1 : before.length);
});

test("an old error goes away when a new run starts", async ({ page }) => {
  await openMac(page, "&mockLocalDevelopment=1");
  await chooseEditor(page);
  await page.evaluate(async () => {
    const modulePath = "/src/ipc.mock.ts";
    const mock = await import(modulePath);
    const seen = { failed: false };
    (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: (command: string, args?: Record<string, unknown>) => {
        if (/play_macos/.test(command) && !seen.failed) { seen.failed = true; return Promise.reject(new Error("The first run failed.")); }
        return mock.invoke(command, args);
      },
    };
  });
  await button(page, "Run").click();
  await expect(page.getByText("The first run failed.")).toBeVisible();
  await button(page, "Run").click();
  await saysRunning(page);
  await expect(page.getByText("The first run failed.")).toHaveCount(0);
});

test("checks of a Mac macro ask for the screen only on request and are saved with their own button", async ({ page }) => {
  await openMac(page, "&mockScreenCaptureDenied=1");
  await page.getByText("Checks (0)").click();
  await expect(page.getByRole("button", { name: /Pick .* on the screen/ })).toHaveCount(0);
  await expect(page.getByText(/Screen Recording/)).toHaveCount(0);
  await button(page, "Allow looking at the screen").click();
  await expect(page.getByText(/Turn it on under Screen Recording/)).toBeVisible();
  await button(page, "A picture").click();
  await expect(page.getByRole("alert")).toContainText("Screen Recording");
  await button(page, "Chance").click();
  await page.getByLabel("Chance in %").fill("84");
  await button(page, "Save checks").click();
  await expect(page.getByText("Checks saved.")).toBeVisible();
});

test("a check that is not saved yet stays when the page is left", async ({ page }) => {
  await openMac(page);
  await page.getByText("Checks (0)").click();
  await button(page, "Chance").click();
  await page.getByLabel("Chance in %").fill("84");
  await button(page, "Your macros").click();
  await macroRow(page, EDITING).click();
  await page.getByText("Checks (1)").click();
  await expect(page.getByLabel("Chance in %")).toHaveValue("84");
  await expect(button(page, "Save checks")).toBeEnabled();
});

test("a check that is added and removed again leaves nothing to save", async ({ page }) => {
  const kept = () => page.evaluate(() => localStorage.getItem("auto-macro-clicker-session-recovery") ?? "");
  await openMac(page);
  await page.getByText("Checks (0)").click();
  await button(page, "Chance").click();
  await expect(page.getByText("Your checks are not saved yet.")).toBeVisible();
  await expect.poll(kept).toContain("visual:");
  await button(page, "Remove check").click();
  await expect(page.getByText("Your checks are not saved yet.")).toHaveCount(0);
  await expect(button(page, "Save checks")).toBeDisabled();
  await expect.poll(kept).not.toContain("visual:");
  await page.reload();
  await expect(macroRow(page, EDITING)).toBeVisible();
  await expect(page.getByRole("region", { name: /^Unsaved change/ })).toHaveCount(0);
});

test("a walk shows each step and follows the answer to a check", async ({ page }) => {
  await openMac(page);
  await page.getByText("Checks (0)").click();
  await button(page, "Chance").click();
  await page.getByText("Walk through", { exact: true }).click();
  await button(page, "Start the walk").click();
  const now = page.locator(".inspector .stack[role=status]");
  await expect(now).toContainText("Choose an answer to go on.");
  await page.getByRole("combobox", { name: /What does the check find/ }).selectOption("match");
  await expect(now).toContainText("do this step");
  await button(page, "Next").click();
  await expect(now).toContainText("Step 1: Press A");
  await page.getByRole("button", { name: "Next", exact: true }).click();
  await expect(now).toContainText("This is the end of the macro.");
  await button(page, "Finish").click();
  await expect(button(page, "Start the walk")).toBeVisible();
});

for (const theme of THEMES) test(`fits and is accessible at the smallest size in ${theme}`, async ({ page }) => {
  test.slow();
  await page.setViewportSize(MINIMUM_SIZE);
  await page.addInitScript((value) => localStorage.setItem("auto-macro-clicker-theme", value), theme);
  await open(page, `${MAC}&mockLocalDevelopment=1&mockRecordingNotGranted=1`);
  await expectAccessible(page, "home on a Mac");
  await expectFits(page, "home on a Mac");
  await macroRow(page, EDITING).click();
  await button(page, "Change the timing").click();
  await page.getByLabel("All steps").check();
  await button(page, "Change it").scrollIntoViewIfNeeded();
  await expect(button(page, "Change it")).toBeInViewport();
  await expect(button(page, "Record")).toBeInViewport();
  await page.getByText(/^Things to look at/).click();
  await page.getByText("Walk through", { exact: true }).click();
  await button(page, "Start the walk").click();
  await expectAccessible(page, "a Mac macro");
  await expectFits(page, "a Mac macro");
  await open(page, "?mockPlatform=macos&mockMacTargets=1&mockLocalDevelopment=1");
  await expectAccessible(page, "the first screen on a Mac");
  await expectFits(page, "the first screen on a Mac");
  await page.getByRole("button", { name: /^Click for me/ }).click();
  await button(page, "Always the same spot").click();
  await expect(page.getByText(/^Point at the spot/)).toBeVisible();
  await expectAccessible(page, "a Mac clicker");
  await expectFits(page, "a Mac clicker");
});
