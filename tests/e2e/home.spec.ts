import { expect, test } from "@playwright/test";
import { button, click, download, macro, macroRow, NOTEPAD, open, openMacro, openWith, side, storedMacro, storedMacros, toast, wait } from "./helpers";

const METADATA_KEY = "amc-library-organization-v1";
const alpha = macro("alpha", "Alpha", [wait("a1"), click("a2")], { updatedAt: "2026-01-02T00:00:00Z", trigger: { kind: "hotkey", combo: "F7" }, target: NOTEPAD });
const beta = macro("beta", "Beta", [wait("b1")], { updatedAt: "2026-01-03T00:00:00Z" });
const names = (page: import("@playwright/test").Page) => page.getByRole("list", { name: "Macros" }).locator(".main b").allTextContents();

test("shows each macro with where it plays, how often and what starts it", async ({ page }) => {
  await openWith(page, [alpha, beta, macro("gone", "Old helper", [wait("g")], { target: { ...NOTEPAD, title: "Dungeon", hwnd: 7, processId: 7 } })]);
  await expect(page.getByRole("heading", { name: "Your macros" })).toBeVisible();
  await expect(macroRow(page, "Alpha")).toContainText("Plays 2 steps in “Untitled - Notepad” once. Starts when you press F7.");
  await expect(macroRow(page, "Beta").locator("i")).toHaveClass("any");
  await expect(macroRow(page, "Old helper")).toContainText("in “Dungeon”, which isn’t open");
  await expect(page.getByText("Ctrl+Alt+Esc stops everything, from any app.")).toBeVisible();
  // A macro without its window offers to choose one instead of a Start that would fail.
  await expect(button(page, "Start Old helper")).toHaveCount(0);
  await button(page, "Choose the window for Old helper").click();
  await expect(page.locator("#side-title")).toHaveText("Which window should get the clicks and keys?");
});

test("an empty app offers the two ways to begin", async ({ page }) => {
  await openWith(page, []);
  await expect(page.getByRole("heading", { name: "What should your PC do for you?" })).toBeVisible();
  await expect(page.getByRole("button", { name: /^Record what I do/ })).toBeEnabled();
  await page.getByRole("button", { name: /^Click for me/ }).click();
  await expect(page.getByLabel("Name of this macro")).toHaveValue("My clicker");
  // Nothing is kept until it is changed or started.
  await button(page, "Back to your macros").click();
  await expect(page.getByRole("heading", { name: "What should your PC do for you?" })).toBeVisible();
  expect(await storedMacros(page)).toEqual([]);
});

test("nothing can change before the app has loaded", async ({ page }) => {
  await page.goto("/?mockCapabilityDelayMs=400");
  await expect(page.getByText("Loading your macros.")).toBeVisible();
  await expect(page.locator(".page button")).toHaveCount(0);
  await expect(button(page, "Build one step by step")).toBeEnabled();
});

test("finds, sorts and filters macros, and keeps favorites and tags", async ({ page }) => {
  await openWith(page, [alpha, beta]);
  expect(await names(page)).toEqual(["Beta", "Alpha"]);
  await button(page, "Sorted by last edited").click();
  expect(await names(page)).toEqual(["Alpha", "Beta"]);
  await button(page, "Sorted by name").click();
  await button(page, "Sorted by most steps").click();
  await button(page, "Favorite: Alpha").click();
  await button(page, "Favorites").click();
  expect(await names(page)).toEqual(["Alpha"]);
  await openMacro(page, "Alpha");
  await expect(side(page).getByRole("switch", { name: "Favorite" })).toBeChecked();
  await side(page).getByLabel("Tags, with commas between").fill("Work, reports");
  await page.reload();
  await button(page, "Work").click();
  expect(await names(page)).toEqual(["Alpha"]);
  await expect(button(page, "Favorite: Alpha")).toHaveAttribute("aria-pressed", "true");
  await button(page, "Work").click();
  await page.getByLabel("Find a macro").fill("bet");
  expect(await names(page)).toEqual(["Beta"]);
  await page.getByLabel("Find a macro").fill("nothing like this");
  await expect(page.getByText("No macro matches.")).toBeVisible();
  // Favorites and tags are kept apart from the macros.
  expect(await storedMacros(page)).toEqual([alpha, beta]);
});

for (const [label, raw] of [["unreadable", "{"], ["newer", JSON.stringify({ version: 2, entries: { future: { retain: true } } })]]) {
  test(`keeps ${label} favorites and tags as they are, and says so`, async ({ page }) => {
    await page.addInitScript(({ key, raw }) => localStorage.setItem(key, raw), { key: METADATA_KEY, raw });
    await open(page);
    await expect(page.locator(".note[role=alert]")).toBeVisible();
    await button(page, "Favorite: Demo text click").click();
    await expect(button(page, "Favorite: Demo text click")).toHaveAttribute("aria-pressed", "true");
    expect(await page.evaluate((key) => localStorage.getItem(key), METADATA_KEY)).toBe(raw);
  });
}

test("a copy has the steps and checks, but never the shortcut", async ({ page }) => {
  await openWith(page, [alpha], { alpha: [{ id: "rule", beforeStepId: "a2", enabled: true, detector: { kind: "chance", percent: 50 }, onMatch: { kind: "continue" }, onMismatch: { kind: "skip" } }] });
  await openMacro(page, "Alpha");
  await button(page, "Make a copy").click();
  await expect(page.getByLabel("Name of this macro")).toHaveValue("Alpha copy");
  await expect(page.locator("#flow .card.g")).toHaveCount(1);
  const copy = await storedMacro(page, "Alpha copy");
  expect(copy).toMatchObject({ trigger: { kind: "manual" }, target: alpha.target, steps: alpha.steps });
  expect(copy.id).not.toBe(alpha.id);
});

test("a deleted macro can be brought back", async ({ page }) => {
  await openWith(page, [alpha, beta]);
  await openMacro(page, "Alpha");
  await button(page, "Delete macro").click();
  await expect(toast(page)).toContainText("“Alpha” deleted. It stays under Recently removed for 30 days.");
  expect((await storedMacros(page)).map(({ name }) => name)).toEqual(["Beta"]);
  await toast(page).getByRole("button", { name: "Bring it back" }).click();
  await expect(page.getByLabel("Name of this macro")).toHaveValue("Alpha");
  expect((await storedMacro(page, "Alpha")).steps).toEqual(alpha.steps);

  await button(page, "Delete macro").click();
  await button(page, "Recently removed").click();
  await expect(page.getByRole("heading", { name: "Recently removed" })).toBeInViewport();
  await button(page, "Bring it back: Alpha").click();
  await expect(page.getByLabel("Name of this macro")).toHaveValue("Alpha");
});

test("the colors stay as chosen", async ({ page }) => {
  await open(page);
  await button(page, "Files and settings").click();
  for (const [name, theme] of [["Dark", "dark"], ["Black", "oled"], ["Light", "light"], ["Dark", "dark"]]) {
    await button(page, name).click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
  }
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
});

test("exports every stored macro without changing numbers it cannot read", async ({ page }) => {
  await open(page, "?mockUnsupportedStoredMacro=1");
  await button(page, "Files and settings").click();
  const { name, raw } = await download(page, () => button(page, "Export raw data: Save the raw data").click());
  expect(name).toBe("auto-macro-clicker.macros.json");
  expect(raw).toContain("\"id\":\"future-raw\"");
  expect(raw).toContain("18446744073709551616");
});

test("a macro that lost its name says so in the list and cannot start", async ({ page }) => {
  await openWith(page, [alpha, beta]);
  await openMacro(page, "Alpha");
  await page.getByLabel("Name of this macro").fill("");
  await button(page, "Back to your macros").click();
  await expect(macroRow(page, "Macro without a name")).toContainText("Not saved: it needs a name.");
  await expect(button(page, "Start Macro without a name")).toBeDisabled();
  await expect(button(page, "Start Beta")).toBeEnabled();
});
