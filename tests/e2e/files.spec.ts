import { expect, test, type Page } from "@playwright/test";
import type { VisualRule } from "../../src/visual-conditions";
import { button, chooseFile, download, invoke, macro, macroRow, NOTEPAD, open, openMacro, openWith, storedChecks, storedMacro, storedMacros, toast, wait } from "./helpers";

const dialog = (page: Page) => page.getByRole("dialog");
const check = (stepId: string, jumpTo: string): VisualRule => ({ id: `check-${stepId}`, beforeStepId: stepId, enabled: true, detector: { kind: "chance", percent: 40 }, onMatch: { kind: "continue" }, onMismatch: { kind: "jump", stepId: jumpTo } });
const pair = (id: string, name: string) => macro(id, name, [wait(`${id}-1`), wait(`${id}-2`)], { target: NOTEPAD, trigger: { kind: "hotkey", combo: id === "a" ? "F7" : "F8" }, notes: "Kept notes" });
const V2 = {
  schemaVersion: 2, platform: "windows", id: "newer", name: "Newer format", target: { kind: "global", platform: "windows" }, trigger: { kind: "manual" },
  playback: { repeatCount: 1, durationMs: null, initialDelayMs: 0, repeatDelayMs: 0, timingMode: "recorded", fixedStepDelayMs: 40 },
  steps: [{ type: "wait", id: "wait", enabled: true, delayMs: 0, durationMs: 25 }], notes: "", createdAt: "2026-08-19T00:00:00Z", updatedAt: "2026-08-19T00:00:00Z",
};

test("a complete file brings back steps, checks, tags and favorites as new macros", async ({ page }) => {
  await openWith(page, [pair("a", "First"), pair("b", "Second")], { a: [check("a-1", "a-2")] });
  await button(page, "Favorite: First").click();
  await button(page, "Files and settings").click();
  const { raw } = await download(page, () => button(page, "Export with tags: Save all with tags and favorites").click());
  await button(page, "Your macros").click();
  await chooseFile(page, "all.json", raw);
  await expect(dialog(page)).toContainText("2 steps, 1 check.");
  await expect(dialog(page)).toContainText("You have this one already, so both are kept.");
  await dialog(page).getByRole("checkbox", { name: /Second/ }).uncheck();
  await button(page, "Bring in 1 macro").click();
  await expect.poll(async () => (await storedMacros(page)).length).toBe(3);
  const copy = (await storedMacros(page)).find(({ id }) => id !== "a" && id !== "b")!;
  expect(copy).toMatchObject({ trigger: { kind: "manual" }, notes: "Kept notes" });
  const [rule] = await storedChecks(page, copy.id);
  expect(rule).toMatchObject({ beforeStepId: copy.steps[0].id, onMismatch: { kind: "jump", stepId: copy.steps[1].id } });
  expect(copy.steps[0].id).not.toBe("a-1");
  if (await button(page, "Back to your macros").isVisible()) await button(page, "Back to your macros").click();
  await expect(button(page, `Favorite: ${copy.name}`)).toHaveAttribute("aria-pressed", "true");
  expect(await storedMacro(page, "First")).toMatchObject({ trigger: { kind: "hotkey" } });
});

test("closing the import or a failed one leaves everything as it was", async ({ page }) => {
  await openWith(page, [pair("a", "First")], {}, "&mockBundleImportFailure=1");
  await button(page, "Files and settings").click();
  const { raw } = await download(page, () => button(page, "Export all: Save all macros").click());
  await button(page, "Your macros").click();
  await chooseFile(page, "all.json", raw);
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toHaveCount(0);
  await chooseFile(page, "all.json", raw);
  await button(page, "Bring in 1 macro").click();
  await expect(page.getByRole("alert")).toContainText("no macros");
  expect(await storedMacros(page)).toHaveLength(1);
});

test("a file that cannot be used is refused with a reason", async ({ page }) => {
  await openWith(page, [pair("a", "First")]);
  const future = JSON.stringify({ format: "auto-macro-clicker-bundle", bundleVersion: 1, entries: [{ entryId: "x", macro: { ...pair("x", "X"), schemaVersion: 99 }, visualConditions: { schemaVersion: 1, key: { platform: "windows", macroId: "x" }, rules: [] } }] });
  for (const raw of ["not json", "[]", future]) {
    await chooseFile(page, "bad.json", raw);
    await expect(dialog(page).getByRole("alert")).not.toBeEmpty();
    await expect(page.getByRole("button", { name: /^Bring in/ })).toHaveCount(0);
  }
  await page.keyboard.press("Escape");
  await chooseFile(page, "gamepad.json", JSON.stringify({ name: "Bad gamepad", trigger: { kind: "gamepadButton", device: 123, button: "South" } }));
  await button(page, "Bring in 1 macro").click();
  await expect(page.getByRole("alert")).toContainText("gamepad device must be a string or null");
  expect(await storedMacros(page)).toHaveLength(1);
});

test("a list brings in what it can and names what it cannot", async ({ page }) => {
  await open(page);
  const old = { ...pair("a", "Old spelling"), steps: [{ type: "mouseDown", id: "old", enabled: true, delay_ms: 5000, button: "left", x: 1, y: 2 }] };
  await chooseFile(page, "list.json", JSON.stringify([old, {}]));
  await expect(dialog(page)).toContainText("holds something this version can’t read");
  await button(page, "Bring in 1 macro").click();
  await expect.poll(async () => (await storedMacro(page, "Old spelling"))?.trigger).toEqual({ kind: "manual" });
  expect((await storedMacro(page, "Old spelling")).steps.map(({ delayMs }) => delayMs)).toEqual([5_000]);
});

test("an old macro file still works", async ({ page }) => {
  await open(page);
  await chooseFile(page, "legacy.json", JSON.stringify({ name: "Legacy", playback: { repeatCount: 2 }, steps: [{ type: "wait", durationMs: 300 }] }));
  await button(page, "Bring in 1 macro").click();
  await expect.poll(async () => (await storedMacro(page, "Legacy"))?.playback.repeatCount).toBe(2);
});

test("a macro in the newer format is kept, shown and exported without a change", async ({ page }) => {
  await open(page);
  const raw = JSON.stringify(V2);
  await chooseFile(page, "newer.json", raw);
  await button(page, "Bring in 1 macro").click();
  await expect(page.getByRole("heading", { name: "Newer format" })).toBeVisible();
  await expect(page.getByText(/not change or start it here/)).toBeVisible();
  await expect(toast(page)).toContainText("You can only look at it and export it here.");
  await expect(page.getByRole("button", { name: /^Start|^Record/ })).toHaveCount(0);
  expect((await download(page, () => button(page, "Export it, unchanged").click())).raw).toBe(raw);
});

test("a damaged macro in the newer format is refused", async ({ page }) => {
  const { durationMs: _, ...noDuration } = V2.playback;
  const raws = [
    JSON.stringify({ ...V2, playback: noDuration }), JSON.stringify({ ...V2, playback: { ...V2.playback, futureField: true } }),
    JSON.stringify(V2).replace('"schemaVersion":2', '"schemaVersion":2,"schema\\u0056ersion":1'),
    JSON.stringify(V2).replace('"repeatCount":1', '"repeatCount":9007199254740990.5'), JSON.stringify(V2).replace('"schemaVersion":2', '"schemaVersion":2.0'),
  ];
  for (const raw of raws) {
    await open(page);
    await chooseFile(page, "damaged.json", raw);
    await button(page, "Bring in 1 macro").click();
    await expect(page.getByRole("alert")).toBeVisible();
    await expect(macroRow(page, "Newer format")).toHaveCount(0);
  }
});

test("a macro from a Mac can be looked at, but not changed or started", async ({ page }) => {
  await open(page, "?mockForeignSchemaV2=1");
  await macroRow(page, "MacBook editing macro").click();
  await expect(page.getByText(/This macro was made on a Mac/)).toBeVisible();
  await expect(page.getByRole("list", { name: /^Steps of/ }).getByRole("listitem").first()).toBeVisible();
  await expect(page.getByRole("button", { name: /^Start|^Record|^Delete|^Save/ })).toHaveCount(0);
  await button(page, "Your macros").click();
  await openMacro(page);
  await expect(button(page, "Start")).toBeEnabled();
});

test("on a Mac, a Windows macro shows its steps and keeps its raw data", async ({ page }) => {
  await open(page, "?mockPlatform=macos&mockForeignSchemaV1=1");
  await macroRow(page, "Legacy Windows macro").click();
  await expect(page.getByText(/This macro was made on Windows/)).toBeVisible();
  await expect(page.getByRole("list", { name: /^Steps of/ })).not.toContainText("undefined");
  const raw = JSON.parse(await invoke<string>(page, "export_inactive_schema_v1", { storageKey: "mock-v1:legacy-windows" }));
  expect(raw.steps[0]).toHaveProperty("duration_ms", 123);
  expect(JSON.parse((await download(page, () => button(page, "Export it, unchanged").click())).raw)).toEqual(raw);
});

test("the backup from before the newer format can be restored after a question", async ({ page }) => {
  await open(page, "?mockSchemaV2Upgrade=1");
  await expect(macroRow(page, "Post-upgrade local macro")).toBeVisible();
  await button(page, "Files and settings").click();
  await button(page, "Restore: Go back to the backup").click();
  await dialog(page).getByRole("button", { name: "Restore", exact: true }).click();
  await expect(button(page, "Restore: Go back to the backup")).toHaveCount(0);
  await expect(macroRow(page, "Post-upgrade local macro")).toHaveCount(0);
  await expect(macroRow(page, "Demo text click")).toBeVisible();
});

test("a backup that cannot be restored changes nothing, and none is offered when none exists", async ({ page }) => {
  await open(page, "?mockSchemaV2Upgrade=1&mockRestoreFailure=1");
  await button(page, "Files and settings").click();
  await button(page, "Restore: Go back to the backup").click();
  await dialog(page).getByRole("button", { name: "Restore", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("active store is unchanged");
  await open(page, "?mockSchemaV2NoBackup=1");
  await button(page, "Files and settings").click();
  await expect(button(page, "Restore: Go back to the backup")).toHaveCount(0);
});
