import { expect, test, type Page } from "@playwright/test";
import { button, invoke, macro, open, openMacro, openWith, side, steps, storedMacro, storedMacros, strip, toast, wait } from "./helpers";

const finish = (page: Page) => button(page, "Finish the recording and keep it").click();
const throwAway = (page: Page) => button(page, "Throw away the recording").click();
const recording = (page: Page) => expect(strip(page)).toContainText("Recording");
const mine = macro("mine", "Mine", [wait("a"), wait("b"), wait("c")]);
const ids = async (page: Page) => (await storedMacro(page, "Mine")).steps.map(({ id }) => id.length > 1 ? "new" : id).join(" ");

test("records a new macro and says where it will play", async ({ page }) => {
  await open(page);
  await button(page, "Record what I do").click();
  await recording(page);
  await expect(strip(page)).toContainText("or press Ctrl+Alt+Esc");
  await expect(strip(page)).toContainText(/\d moves? so far/);
  await expect(button(page, "Start Demo text click")).toBeDisabled();
  await finish(page);
  await expect(page.getByLabel("Name of this macro")).toHaveValue("My recording");
  await expect(toast(page)).toContainText("Saved. It plays in the window you recorded, “Untitled - Notepad”.");
  await toast(page).getByRole("button", { name: "Throw it away" }).click();
  await expect.poll(async () => (await storedMacros(page)).map(({ name }) => name)).toEqual(["Demo text click"]);
});

test("a recording that is thrown away stays under Recently removed", async ({ page }) => {
  await open(page);
  await button(page, "Record what I do").click();
  await expect(strip(page)).toContainText(/\d moves? so far/);
  await throwAway(page);
  await expect(toast(page)).toContainText("Recording thrown away. It stays under Recently removed for 30 days.");
  expect((await storedMacros(page)).map(({ name }) => name)).toEqual(["Demo text click"]);
  await toast(page).getByRole("button", { name: "Bring it back" }).click();
  await expect(steps(page)).not.toHaveCount(0);
});

test("an empty recording leaves nothing behind", async ({ page }) => {
  await open(page, "?mockEmptyRecording=1");
  await button(page, "Record what I do").click();
  await recording(page);
  await finish(page);
  await expect(toast(page)).toContainText("Nothing was recorded, so nothing was changed.");
  expect((await storedMacros(page)).map(({ name }) => name)).toEqual(["Demo text click"]);
});

test("recording again asks where it goes and never loses the old steps", async ({ page }) => {
  await openWith(page, [mine]);
  await openMacro(page, "Mine");
  await button(page, "Record").click();
  const dialog = page.getByRole("dialog", { name: "Where should the recording go?" });
  await expect(dialog).toContainText("“Mine” already has 3 steps.");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(await ids(page)).toBe("a b c");

  await page.locator("#step-a .card").click();
  await button(page, "Record").click();
  await button(page, "Record after it").click();
  await recording(page);
  await finish(page);
  await expect(toast(page)).toContainText("recorded steps added.");
  expect(await ids(page)).toMatch(/^a (new )+b c$/);
  await toast(page).getByRole("button", { name: "Undo" }).click();
  await expect.poll(() => ids(page)).toBe("a b c");

  await button(page, "Record").click();
  await button(page, "Record at the end").click();
  await recording(page);
  await finish(page);
  await expect.poll(() => ids(page)).toMatch(/^a b c( new)+$/);
});

test("recording over all steps keeps the old ones as an earlier version", async ({ page }) => {
  await openWith(page, [mine]);
  await openMacro(page, "Mine");
  await button(page, "Record").click();
  await button(page, "Record over all").click();
  await recording(page);
  await finish(page);
  await expect(toast(page)).toContainText("The steps it replaced are under Earlier versions.");
  expect(await ids(page)).toMatch(/^(new ?)+$/);
  await side(page).getByRole("button", { name: /^Bring back 3 steps of “Mine”/ }).click();
  await expect.poll(() => ids(page)).toBe("a b c");
});

test("records over chosen steps only", async ({ page }) => {
  await openWith(page, [mine]);
  await openMacro(page, "Mine");
  await button(page, "Select").click();
  await page.locator("#step-b .card").click();
  await button(page, "Record over these").click();
  await recording(page);
  await finish(page);
  await expect.poll(() => ids(page)).toMatch(/^a (new )+c$/);
});

test("the stop keys end a recording that has not begun yet and leave nothing behind", async ({ page }) => {
  await open(page, "?mockEmergencyStopDuringStartRecording=1");
  await button(page, "Record what I do").click();
  await expect(button(page, "Record what I do")).toBeEnabled();
  await expect(strip(page)).toHaveCount(0);
  expect((await storedMacros(page)).map(({ name }) => name)).toEqual(["Demo text click"]);
  expect(await invoke(page, "trigger_health_status")).toMatchObject({ dispatchEnabled: true, error: null });
});

for (const query of ["mockEmergencyStopDuringStopRecordingErrorFirst=1", "mockEmergencyStopDuringPlaybackSave=1"]) {
  test(`the stop keys during Finish keep the recording once (${query})`, async ({ page }) => {
    await open(page, `?${query}`);
    await openMacro(page);
    await button(page, "Record").click();
    await button(page, "Record at the end").click();
    await recording(page);
    await finish(page);
    await expect(strip(page)).toHaveCount(0);
    await page.waitForTimeout(300);
    const { steps: kept } = await storedMacro(page, "Demo text click");
    expect(kept).toHaveLength(8);
    expect(new Set(kept.map(({ id }) => id)).size).toBe(8);
    await expect(button(page, "Start")).toBeEnabled();
  });
}

test("a recording that could not be saved can be finished again or thrown away", async ({ page }) => {
  await open(page, "?mockRecordingFinalizationFailure=1");
  await button(page, "Record what I do").click();
  await recording(page);
  await finish(page);
  await expect(page.getByRole("alert")).toContainText("The recording is not saved yet. ");
  await expect(page.getByRole("alert")).toContainText("failed to persist finalized recording");
  await expect(button(page, "Finish the recording and keep it")).toBeEnabled();
  await throwAway(page);
  await expect(strip(page)).toHaveCount(0);
});

test("moves from an older recording do not show up in a new one", async ({ page }) => {
  await open(page, "?mockDelayedRecordingPreview=1");
  await button(page, "Record what I do").click();
  await recording(page);
  await throwAway(page);
  await expect(strip(page)).toHaveCount(0);
  await button(page, "Record what I do").click();
  await expect(strip(page)).toContainText("Do it once, the way you want it played back.");
  await expect(strip(page)).toContainText("2 moves so far.");
  await page.waitForTimeout(700);
  await expect(strip(page)).toContainText("2 moves so far.");
});

test("an interrupted recording waits to be kept or thrown away", async ({ page }) => {
  await open(page, "?mockPermissionLossDuringRecording=1");
  await button(page, "Record what I do").click();
  await expect(strip(page)).toContainText("The recording was stopped");
  await expect(strip(page)).toContainText("macOS permission became unavailable");
  await finish(page);
  await expect(strip(page)).toHaveCount(0);
});

test("a safety stop while recording is explained, and recording can start again", async ({ page }) => {
  await open(page, "?mockPlatformSafetyStopDuringRecording=1");
  await button(page, "Record what I do").click();
  await expect(page.getByRole("alert")).toContainText("Everything was stopped to be safe: another user signed in, or the screen was locked");
  await expect(strip(page)).toHaveCount(0);
  await expect(button(page, "Record what I do")).toBeEnabled();
});

test("a recording that runs when the app loads is shown with its buttons", async ({ page }) => {
  await open(page, "?mockRecordingActiveHydration=1");
  await recording(page);
  await expect(button(page, "Start Demo text click")).toBeDisabled();
  await expect(button(page, "Finish the recording and keep it")).toBeEnabled();
  await expect(button(page, "Throw away the recording")).toBeEnabled();
});

test("a recording survives a reload with everything in it", async ({ page }) => {
  await open(page, "?mockPersistMacros=1&mockPersistRecordingAcrossReload=1");
  await openMacro(page);
  await page.getByLabel("Name of this macro").fill("Renamed just before");
  await button(page, "Record").click();
  await button(page, "Record at the end").click();
  await expect(strip(page)).toContainText("2 moves so far, for “Renamed just before”.");
  await page.reload();
  await expect(strip(page)).toContainText("2 moves so far, for “Renamed just before”.");
  expect(await invoke(page, "trigger_health_status")).toMatchObject({ dispatchEnabled: false });
  await finish(page);
  await expect(page.getByLabel("Name of this macro")).toHaveValue("Renamed just before");
});

test("shortcuts that could not be turned on again after the stop keys are reported", async ({ page }) => {
  await open(page, "?mockEmergencyStopDuringStartRecording=1&mockEmergencyTriggerRestoreFailure=1");
  await button(page, "Record what I do").click();
  await expect(page.getByRole("alert")).toContainText("persisted triggers could not be restored");
  await page.waitForTimeout(200);
  await expect(page.getByRole("alert")).toContainText("persisted triggers could not be restored");
});
