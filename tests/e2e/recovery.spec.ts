import { expect, test, type Page } from "@playwright/test";
import { button, download, macro, openMacro, openWith, storedChecks, storedMacro, toast, wait } from "./helpers";

const KEY = "auto-macro-clicker-session-recovery";
const kept = (page: Page) => page.evaluate((key) => (JSON.parse(localStorage.getItem(key) ?? '{"entries":[]}').entries as { kind: string }[]).map(({ kind }) => kind).sort(), KEY);
const two = () => macro("m", "Two waits", [wait("one", 1_000), wait("two", 2_000)]);

/** Changes a macro while the app cannot save, then starts the app again, as after a power cut. */
async function crashAfter(page: Page, change: () => Promise<void>, kinds: string[]) {
  await openWith(page, [two()]);
  await openMacro(page, "Two waits");
  await page.evaluate(async () => {
    const modulePath = "/src/ipc.mock.ts";
    const mock = await import(modulePath);
    (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: (command: string, args?: Record<string, unknown>) => /^save_/.test(command) ? new Promise(() => {}) : mock.invoke(command, args),
    };
  });
  await change();
  await expect.poll(() => kept(page)).toEqual(kinds);
  await page.reload();
  await expect(page.locator(".app[data-ready]")).toBeVisible();
}
const note = (page: Page) => page.getByRole("region", { name: "Unsaved change to Two waits" });
const shorten = async (page: Page) => {
  await page.locator("#step-one .card").click();
  await page.getByLabel("Seconds", { exact: true }).fill("7");
};

test("a change that was not saved comes back on request, and is saved once the window is chosen", async ({ page }) => {
  await crashAfter(page, async () => { await shorten(page); await page.getByLabel("Name of this macro").fill("Recovered"); }, ["configuration", "timeline"]);
  await expect(note(page)).toContainText("2 changes to “Two waits” were not saved");
  expect((await storedMacro(page, "Two waits")).steps[0]).toMatchObject({ durationMs: 1_000 });
  await note(page).getByRole("button", { name: "Bring it back" }).click();
  await expect(page.getByLabel("Name of this macro")).toHaveValue("Recovered");
  await expect(page.locator("#step-one")).toContainText("Wait 7 seconds");
  await expect(button(page, "Start")).toBeDisabled();
  await expect(page.locator(".ctl")).toContainText("Choose its window again to go on.");
  expect(await storedMacro(page, "Recovered")).toBeUndefined();
  await button(page, "Choose the window").click();
  await button(page, "Whichever window is in front").click();
  await expect.poll(async () => (await storedMacro(page, "Recovered"))?.steps[0]).toMatchObject({ durationMs: 7_000 });
  await expect(button(page, "Start")).toBeEnabled();
  await expect.poll(() => kept(page)).toEqual([]);
});

test("a change that was not saved can be thrown away", async ({ page }) => {
  await crashAfter(page, () => shorten(page), ["timeline"]);
  await note(page).getByRole("button", { name: "Throw it away" }).click();
  await expect(note(page)).toHaveCount(0);
  await expect.poll(() => kept(page)).toEqual([]);
  await toast(page).getByRole("button", { name: "Undo" }).click();
  await expect(note(page)).toBeVisible();
  await expect.poll(() => kept(page)).toEqual(["timeline"]);
  await note(page).getByRole("button", { name: "Throw it away" }).click();
  await expect.poll(() => kept(page)).toEqual([]);
  await openMacro(page, "Two waits");
  await expect(page.locator("#step-one")).toContainText("Wait 1 second");
});

test("a new check comes back too", async ({ page }) => {
  await crashAfter(page, async () => {
    await page.locator("#step-one .card").click();
    await button(page, "Add a check").click();
    await button(page, "Chance").click();
  }, ["visual"]);
  await note(page).getByRole("button", { name: "Bring it back" }).click();
  expect(await storedChecks(page, "m")).toEqual([]);
  await expect(page.locator("#check-one")).toContainText("chance");
  await button(page, "Choose the window").click();
  await button(page, "Whichever window is in front").click();
  await expect.poll(() => storedChecks(page, "m")).toHaveLength(1);
});

test("a change to a macro that is different now can only be saved to a file", async ({ page }) => {
  await crashAfter(page, () => shorten(page), ["timeline"]);
  const stored = await storedMacro(page, "Two waits");
  await page.evaluate((macros) => sessionStorage.setItem("mockMacros", JSON.stringify(macros)), [{ ...stored, notes: "Changed since" }]);
  await page.reload();
  await note(page).getByRole("button", { name: "Bring it back" }).click();
  const conflict = page.getByRole("alert").filter({ hasText: "can’t be put back" });
  const { raw } = await download(page, () => conflict.getByRole("button", { name: "Export it" }).click());
  expect(raw).toContain("7000");
  expect((await storedMacro(page, "Two waits")).notes).toBe("Changed since");
  await conflict.getByRole("button", { name: "Throw it away" }).click();
  await expect(conflict).toHaveCount(0);
});

test("throwing a change away wins over bringing it back at the same time", async ({ page }) => {
  await crashAfter(page, () => shorten(page), ["timeline"]);
  await page.evaluate(async () => {
    const modulePath = "/src/ipc.mock.ts";
    const mock = await import(modulePath);
    const testWindow = window as Window & { release?: () => void; __TAURI_INTERNALS__?: unknown };
    testWindow.__TAURI_INTERNALS__ = { invoke: async (command: string, args?: Record<string, unknown>) => {
      if (command === "list_macros") await new Promise<void>((resolve) => { testWindow.release = resolve; });
      return mock.invoke(command, args);
    } };
  });
  await note(page).getByRole("button", { name: "Bring it back" }).click();
  await expect.poll(() => page.evaluate(() => typeof (window as Window & { release?: () => void }).release)).toBe("function");
  await note(page).getByRole("button", { name: "Throw it away" }).click();
  await page.evaluate(() => (window as Window & { release?: () => void }).release?.());
  await expect.poll(() => kept(page)).toEqual([]);
  await openMacro(page, "Two waits");
  await expect(page.locator("#step-one")).toContainText("Wait 1 second");
});

test("data from a newer version is left alone, and says that changes are not protected", async ({ page }) => {
  const raw = '{"version":99,"entries":[]}';
  await page.addInitScript(([key, value]) => localStorage.setItem(key, value), [KEY, raw]);
  await openWith(page, [two()]);
  await expect(page.getByRole("alert")).toContainText("preserved unchanged");
  await openMacro(page, "Two waits");
  await shorten(page);
  await expect.poll(async () => (await storedMacro(page, "Two waits")).steps[0]).toMatchObject({ durationMs: 7_000 });
  expect(await page.evaluate((key) => localStorage.getItem(key), KEY)).toBe(raw);
});

test("a normal change leaves nothing to bring back", async ({ page }) => {
  await openWith(page, [two()]);
  await openMacro(page, "Two waits");
  await shorten(page);
  await expect.poll(async () => (await storedMacro(page, "Two waits")).steps[0]).toMatchObject({ durationMs: 7_000 });
  await expect.poll(() => kept(page)).toEqual([]);
  await page.reload();
  await expect(page.locator(".app[data-ready]")).toBeVisible();
  await expect(note(page)).toHaveCount(0);
});
