import { expect, test } from "@playwright/test";
import { button, click, invoke, macro, NOTEPAD, open, openMacro, openWith, side, storedMacro, strip, wait } from "./helpers";
import { createLoopEnd } from "../../src/flow-steps";
import { createInputStep } from "../../src/macro-utils";
import type { InputStep } from "../../src/types";

const repeat = { ...createInputStep("loopStart"), id: "start", count: 3 } as InputStep;
const report = macro("report", "Fill in the report", [repeat, wait("inside"), { ...createLoopEnd(), id: "end" }, wait("last")], { target: NOTEPAD });
const other = macro("other", "Something else", [wait("o")]);

test("a run shows its name and Stop on every screen, and says where it is", async ({ page }) => {
  await openWith(page, [report, other], {}, "&mockRunStepMs=400");
  await button(page, "Start Fill in the report").click();
  await expect(strip(page)).toContainText("Fill in the report is running");
  await expect(strip(page)).toContainText("In “Untitled - Notepad”.");
  await expect(strip(page)).toContainText("or press Ctrl+Alt+Esc");
  await expect(strip(page)).toContainText(/Step 2 of 4, repeat 2 of 3/);
  // Another macro, and every other page, still shows it.
  await openMacro(page, "Something else");
  await expect(page.locator(".dest")).toContainText("“Fill in the report” is running.");
  for (const name of ["Start", "Record", "Add a step"]) await expect(button(page, name)).toBeDisabled();
  await button(page, "Back to your macros").click();
  await button(page, "Files and settings").click();
  await expect(button(page, "Stop Fill in the report")).toBeVisible();
  await button(page, "Pause").click();
  await expect(strip(page)).toContainText("Fill in the report is paused");
  await button(page, "Carry on").click();
  await expect(strip(page)).toContainText("Fill in the report is running");
  await button(page, "Stop Fill in the report").click();
  await expect(strip(page)).toContainText(/Fill in the report stopped at step \d/);
  await expect(strip(page)).toContainText("You stopped it. All keys and buttons were let go.");
});

test("the macro page follows the run and keeps what happened", async ({ page }) => {
  await openWith(page, [report], {}, "&mockRunStepMs=250");
  await openMacro(page, "Fill in the report");
  await button(page, "Start").click();
  await expect(side(page).getByRole("heading").first()).toHaveText("Running now");
  await expect(page.locator(".card[aria-current=step]")).toContainText("Wait 0.5 seconds");
  await expect(strip(page)).toContainText("Fill in the report finished");
  await expect(side(page)).toContainText("What happened in the last run");
  await expect(page.locator("#step-inside")).toContainText("×3");
  await strip(page).getByRole("button", { name: "OK" }).click();
  await expect(strip(page)).toHaveCount(0);
});

test("a chosen window and any window read differently, and a missing one keeps Start off", async ({ page }) => {
  await openWith(page, [report, other, macro("gone", "Old helper", [wait("g")], { target: { ...NOTEPAD, title: "Dungeon", hwnd: 7, processId: 7 } })]);
  await openMacro(page, "Fill in the report");
  await expect(page.locator(".dest")).toHaveText(/It plays in “Untitled - Notepad”, and stops if you switch to another app\. Ctrl\+Alt\+Esc stops it\./);
  await button(page, "Back to your macros").click();
  await openMacro(page, "Something else");
  await expect(page.locator(".dest")).toContainText("It plays in whichever window is in front, with nothing to check where it lands.");
  await expect(page.locator("#word-window")).toHaveClass(/any/);
  await button(page, "Back to your macros").click();
  await openMacro(page, "Old helper");
  await expect(page.locator(".dest")).toContainText("Start is off. “Dungeon” isn’t open.");
  await expect(button(page, "Start")).toBeDisabled();
  await button(page, "Choose the window").click();
  await side(page).getByRole("button", { name: "Untitled - Notepad" }).click();
  await expect(button(page, "Start")).toBeEnabled();
  await expect.poll(async () => (await storedMacro(page, "Old helper")).target).toMatchObject({ kind: "window", hwnd: 1001 });
});

test("a window that cannot be brought to the front says what to do", async ({ page }) => {
  await open(page);
  await openMacro(page);
  await page.locator("#word-window").click();
  await side(page).getByRole("button", { name: "Elevated Admin Tool" }).click();
  await button(page, "Start").click();
  await expect(strip(page)).toContainText("matching privileges with a normal target");
  await expect(strip(page)).toContainText("Background input is not supported");
});

test("editing works while the open windows cannot be read", async ({ page }) => {
  await open(page, "?mockTargetListFailure=1");
  await openMacro(page);
  await expect(button(page, "Add a step")).toBeEnabled();
  await page.locator("#word-window").click();
  await button(page, "Look for windows again").click();
  await expect(page.getByRole("alert")).toContainText("Target enumeration failed");
  await page.getByRole("alert").getByRole("button", { name: "Close" }).click();
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("Start and Record stay off without the stop keys, and say why", async ({ page }) => {
  await open(page, "?mockEmergencyStopUnavailable=1");
  await expect(page.getByText("The stop keys aren’t working.")).toBeVisible();
  await expect(button(page, "Start Demo text click")).toBeDisabled();
  await expect(button(page, "Record what I do")).toBeDisabled();
  await openMacro(page);
  await expect(page.locator(".dest")).toContainText("Start is off. Another app is using Ctrl+Alt+Esc, so nothing could stop it.");
  await expect(button(page, "Start")).toBeDisabled();
  await expect(button(page, "Record")).toBeDisabled();
  await expect(button(page, "Add a step")).toBeEnabled();
  await button(page, "Back to your macros").click();
  await button(page, "Not ready").click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("1 thing needs you");
  await expect(button(page, "Check again: Stop keys, Ctrl+Alt+Esc")).toBeVisible();
});

test("an unknown answer about permissions keeps Start and Record off", async ({ page }) => {
  await open(page, "?mockUnknownCapabilityState=1");
  await expect(button(page, "Start Demo text click")).toBeDisabled();
  await expect(button(page, "Record what I do")).toBeDisabled();
});

test("a second run is not ended by the first one", async ({ page }) => {
  await openWith(page, [macro("long", "Long wait", [wait("a"), wait("b"), wait("c")])], {}, "&mockRunStepMs=500");
  await button(page, "Start Long wait").click();
  await button(page, "Stop Long wait").click();
  await expect(strip(page)).toContainText(/Long wait (stopped|was stopped)/);
  await button(page, "Start Long wait").click();
  await expect(strip(page)).toContainText("Long wait is running");
  await page.waitForTimeout(700);
  await expect(strip(page)).toContainText("Long wait is running");
});

test("an old answer at startup does not bring a finished run back", async ({ page }) => {
  await open(page, "?mockStalePlaybackHydration=1");
  await expect(strip(page).getByRole("button", { name: /^Stop/ })).toHaveCount(0);
  await expect(button(page, "Start Demo text click")).toBeEnabled();
});

test("the stop keys end a start that is still on its way", async ({ page }) => {
  await open(page, "?mockEmergencyStopDuringPlaybackSave=1");
  await openMacro(page);
  await page.getByLabel("Name of this macro").fill("Changed");
  await button(page, "Start").click();
  await expect(button(page, "Start")).toBeEnabled();
  await page.waitForTimeout(400);
  expect(await invoke(page, "playback_status")).toMatchObject({ state: "idle" });
  await expect(strip(page).getByRole("button", { name: /^Stop/ })).toHaveCount(0);
});

test("the stop keys end a run", async ({ page }) => {
  await open(page, "?mockEmergencyStopDuringPlaybackRun=1&mockRunStepMs=400");
  await button(page, "Start Demo text click").click();
  await expect(strip(page)).toContainText(/Demo text click (stopped|was stopped)/);
  await page.waitForTimeout(500);
  await expect(button(page, "Start Demo text click")).toBeEnabled();
});

for (const [what, query] of [["waking the computer", "1"], ["typing a password", "password"]]) test(`${what} while nothing runs shows no error`, async ({ page }) => {
  await open(page, `?mockWakeWhileIdle=${query}`);
  await page.waitForTimeout(700);
  await expect(page.getByRole("alert")).toHaveCount(0);
  await button(page, "Start Demo text click").click();
  await expect(strip(page)).toContainText("Demo text click is running");
});

test("a safety stop is explained, and nothing goes on by itself", async ({ page }) => {
  await open(page, "?mockPlatformSafetyStopDuringPlayback=1&mockRunStepMs=2000");
  await button(page, "Start Demo text click").click();
  await expect(page.getByRole("alert")).toContainText("Everything was stopped to be safe: another user signed in, or the screen was locked");
  await page.waitForTimeout(200);
  await expect(button(page, "Start Demo text click")).toBeEnabled();
  await button(page, "Start Demo text click").click();
  await expect(strip(page)).toContainText("Demo text click is running");
});

for (const query of ["mockDelayedPreStopTrigger=1", "mockPostSignalTriggerDuringEmergencyStop=1"]) {
  test(`a shortcut from before the stop keys starts nothing (${query})`, async ({ page }) => {
    await open(page, `?${query}`);
    await expect(page.getByRole("alert")).toContainText("native input command was cancelled by emergency stop");
    expect(await invoke(page, "playback_status")).toMatchObject({ state: "idle" });
  });
}

test("keys that could not be let go are reported until a new check finds them up", async ({ page }) => {
  await open(page, "?mockCleanupFailsOnStop=1&mockRunStepMs=2000");
  await button(page, "Start Demo text click").click();
  await button(page, "Stop Demo text click").click();
  await expect(strip(page)).toContainText("A key or button may still be held down. Press it once, then check again.");
  await expect(button(page, "Stopping: Demo text click")).toBeDisabled();
  await strip(page).getByRole("button", { name: "Check again" }).click();
  await expect(strip(page)).toHaveCount(0);
  await expect(button(page, "Start Demo text click")).toBeEnabled();
});

test("Start stays off while keys may still be held from before", async ({ page }) => {
  await open(page, "?mockCleanupUnverified=1");
  await expect(button(page, "Start Demo text click")).toBeDisabled();
  await button(page, "Not ready").click();
  await button(page, "Check again: All keys and buttons are let go").click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Everything is ready");
  await button(page, "Your macros").click();
  await expect(button(page, "Start Demo text click")).toBeEnabled();
});

test("without permission to click, Start is off and says where to look", async ({ page }) => {
  await open(page, "?mockInputPostingNotGranted=1&mockRejectUnexpectedTargetRequest=1");
  await expect(button(page, "Start Demo text click")).toBeDisabled();
  await openMacro(page);
  await expect(page.locator(".ctl")).toContainText("Start is off.");
  await button(page, "See what is wrong").click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("1 thing needs you");
});

test("a shortcut from before a recording that could not begin starts nothing", async ({ page }) => {
  await open(page, "?mockStaleTriggerAfterRecordingPreflight=1");
  await button(page, "Record what I do").click();
  await expect(page.getByRole("alert")).toBeVisible();
  await page.waitForTimeout(300);
  await expect(strip(page)).toHaveCount(0);
});

test("a waiting run offers to carry on only when it has a window to go back to", async ({ page }) => {
  const look = () => page.evaluate(async () => {
    const modulePath = "/src/ipc.mock.ts";
    (await import(modulePath) as typeof import("../../src/ipc.mock")).lookAtAppDuringMockRun();
  });
  const along = macro("along", "Click along", [click("c")], { target: NOTEPAD, playback: { ...other.playback, useCurrentPosition: true } });
  await openWith(page, [report, other, along], {}, "&mockRunStepMs=3000");
  await button(page, "Start Something else").click();
  await expect(strip(page)).toContainText("Something else is running");
  await look();
  await expect(strip(page)).toContainText("It carries on when you go to another app.");
  await expect(button(page, "Carry on")).toHaveCount(0);
  await button(page, "Pause").click();
  await expect(strip(page)).toContainText("Something else is paused");
  await button(page, "Stop Something else").click();

  await button(page, "Start Fill in the report").click();
  await expect(strip(page)).toContainText("Fill in the report is running");
  await look();
  await button(page, "Carry on").click();
  await expect(strip(page)).toContainText("Fill in the report is running");
  await button(page, "Stop Fill in the report").click();

  await button(page, "Start Click along").click();
  await expect(strip(page)).toContainText("Click along is running");
  await look();
  await expect(strip(page)).toContainText("It carries on when you move the pointer into “Untitled - Notepad”.");
});
