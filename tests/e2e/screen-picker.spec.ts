import { AxeBuilder } from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

const pickPoint = (page: Page) => page.getByRole("button", { name: "Pick point on screen" });

async function editFirstStep(page: Page, query = "") {
  await page.goto(`/${query}`);
  await page.getByLabel("Edit step 1", { exact: true }).click();
}

test("fills a step's position from the screen and saves it only on request", async ({ page }) => {
  await editFirstStep(page);
  await pickPoint(page).press("Enter");
  await expect(page.getByLabel("X coordinate")).toHaveValue("-1200");
  await expect(page.getByLabel("Y coordinate")).toHaveValue("340");
  await expect(pickPoint(page)).toBeFocused();
  await expect(page.locator(".timeline-row").first()).not.toContainText("-1200, 340");
  await page.getByRole("button", { name: "Save step" }).click();
  await expect(page.locator(".timeline-row").first()).toContainText("-1200, 340");
});

test("a cancelled or failed pick keeps the typed position", async ({ page }) => {
  await editFirstStep(page, "?mockScreenPickCancelled=1");
  await page.getByLabel("X coordinate").fill("7");
  await pickPoint(page).click();
  await expect(pickPoint(page)).toBeVisible();
  await expect(page.getByLabel("X coordinate")).toHaveValue("7");
  await expect(page.locator(".screen-picker [role=alert]")).toHaveCount(0);

  await editFirstStep(page, "?mockScreenPickFailure=1");
  await page.getByLabel("X coordinate").fill("7");
  await pickPoint(page).click();
  await expect(page.getByRole("alert")).toContainText("cannot copy the desktop");
  await expect(page.getByLabel("X coordinate")).toHaveValue("7");
});

test("a pick that finishes after the editor closed changes nothing", async ({ page }) => {
  await editFirstStep(page, "?mockScreenPickDelay=1");
  await pickPoint(page).click();
  await expect(page.getByRole("button", { name: "Picking on screen…" })).toHaveAttribute("aria-disabled", "true");
  await page.keyboard.press("Escape");
  await page.waitForTimeout(700);
  await expect(page.getByRole("dialog", { name: "Edit step" })).toHaveCount(0);
  await page.getByLabel("Edit step 1", { exact: true }).click();
  await expect(page.getByLabel("X coordinate")).toHaveValue("840");
});

test("only steps with a position offer the picker", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Place insertion cursor at end", exact: true }).click();
  await page.getByRole("button", { name: "Add step at end", exact: true }).click();
  await page.getByLabel("Step type").selectOption("keyDown");
  await expect(pickPoint(page)).toHaveCount(0);
  await page.getByLabel("Step type").selectOption("wheel");
  await expect(pickPoint(page)).toBeEnabled();
  await page.getByLabel("Step type").selectOption("typeText");
  await expect(pickPoint(page)).toHaveCount(0);
  await page.getByLabel("Step type").selectOption("click");
  await pickPoint(page).click();
  await expect(page.getByLabel("X coordinate")).toHaveValue("-1200");
});

test("the command refuses a stale emergency generation, other platforms and unknown modes", async ({ page }) => {
  const pick = (args: Record<string, unknown>) => page.evaluate(async (args) => {
    const modulePath = "/src/ipc.ts";
    const { invoke } = (await import(modulePath)) as typeof import("../../src/ipc");
    return invoke("pick_from_screen", args).catch(String);
  }, args);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  expect(await pick({ mode: "point", expectedEmergencyGeneration: 1 })).toContain("cancelled by emergency stop");
  expect(await pick({ mode: "window", expectedEmergencyGeneration: 0 })).toContain("unknown screen picker mode");
  expect(await pick({ mode: "area", expectedEmergencyGeneration: 0 })).toMatchObject({ kind: "area", rect: { x: -1200 } });
  expect(await pick({ mode: "color", expectedEmergencyGeneration: 0 })).toMatchObject({ kind: "color", red: 12 });
  await page.goto("/?mockPlatform=macos");
  await expect(page.locator(".app-shell, main").first()).toBeVisible();
  expect(await pick({ mode: "point", expectedEmergencyGeneration: 0 })).toContain("only on Windows");
});

test("the picker control is accessible and fits at the minimum window size", async ({ page }) => {
  await page.setViewportSize({ width: 1040, height: 680 });
  await editFirstStep(page, "?mockScreenPickFailure=1");
  await pickPoint(page).click();
  await expect(page.getByRole("alert")).toBeVisible();
  const dialog = page.getByRole("dialog", { name: "Edit step" });
  expect(await dialog.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true);
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
  expect(results.violations).toEqual([]);
});

test("fills a condition's capture area and captures it", async ({ page }) => {
  await page.goto("/");
  await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.getByRole("button", { name: "Pick area on screen" }).click();
  for (const [field, value] of [["X", "-1200"], ["Y", "340"], ["width", "80"], ["height", "40"]]) {
    await expect(page.getByLabel(`Capture ${field}`, { exact: true })).toHaveValue(value);
  }
  await page.getByRole("button", { name: "Capture new condition" }).click();
  await expect(page.getByText("Search bounds: -1200, 340, 80 × 40")).toBeVisible();
});

test("conditions for a Mac macro do not offer the Windows picker", async ({ page }) => {
  await page.goto("/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1");
  await page.getByRole("button", { name: "MacBook editing macro, inactive schema v2 macos macro" }).click();
  await page.getByText("Visual conditions (0)", { exact: true }).click();
  await expect(page.getByRole("button", { name: "Capture new condition" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Pick area on screen" })).toHaveCount(0);
});

async function addCondition(page: Page, kind: string) {
  await page.goto("/");
  await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.getByLabel("New condition checks").selectOption(kind);
  await page.getByRole("button", { name: "Add condition" }).click();
}

test("a picked color fills a color condition, and its point when it checks one", async ({ page }) => {
  await addCondition(page, "pixel");
  await page.getByRole("button", { name: "Pick color and point on screen" }).click();
  await expect(page.getByText("Point: -1200, 340")).toBeVisible();
  await expect(page.getByLabel("Color (#0cc85a)", { exact: true })).toBeVisible();
  await page.getByLabel("Look for the color").selectOption("screen");
  await page.getByLabel("Color (#0cc85a)", { exact: true }).fill("#112233");
  await expect(page.getByLabel("Color (#112233)", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Pick color on screen" }).click();
  await expect(page.getByLabel("Color (#0cc85a)", { exact: true })).toBeVisible();
  await expect(page.getByLabel("Look for the color")).toHaveValue("screen");
  await page.getByRole("button", { name: "Save conditions" }).click();
  await expect(page.getByText("Visual conditions saved.")).toBeVisible();
});

test("a bar condition picks its area and each color separately", async ({ page }) => {
  await addCondition(page, "bar");
  await page.getByRole("button", { name: "Pick bar on screen" }).click();
  await expect(page.getByText("Bar area: -1200, 340, 80 × 40")).toBeVisible();
  await expect(page.getByRole("button", { name: "Pick empty color on screen" })).toHaveCount(0);
  await page.getByLabel("Also check the empty color").check();
  await page.getByRole("button", { name: "Pick empty color on screen" }).click();
  await expect(page.getByLabel("Empty color (#0cc85a)", { exact: true })).toBeVisible();
  await expect(page.getByLabel("Filled color (#ff0000)", { exact: true })).toBeVisible();
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
  expect(results.violations).toEqual([]);
});

test("a words or number condition picks the area to read, and an action can wait for and use its place", async ({ page }) => {
  await addCondition(page, "number");
  await page.getByRole("button", { name: "Pick area to read on screen" }).click();
  await expect(page.getByText("Number area: -1200, 340, 80 × 40")).toBeVisible();
  await expect(page.getByText("Keeps a number under this name")).toBeVisible();
  await addCondition(page, "text");
  await page.getByRole("button", { name: "Pick area to read on screen" }).click();
  await expect(page.getByText("Area: -1200, 340, 80 × 40")).toBeVisible();
  await page.getByLabel("When to check").selectOption("match");
  await page.getByLabel("Use the matched place for this action").check();
  await page.getByLabel("Keep what was read in a variable").fill("seen");
  await page.getByRole("button", { name: "Save conditions" }).click();
  await expect(page.getByText("Visual conditions saved.")).toBeVisible();
  const saved = await page.evaluate(() => Object.entries(localStorage).find(([key]) => key.startsWith("amc-visual:"))?.[1]);
  expect(JSON.parse(saved!).rules[0]).toMatchObject({
    detector: { kind: "text", scope: { kind: "region", rect: { x: -1200, y: 340, width: 80, height: 40 } } },
    wait: { until: "match" }, matchPosition: { offsetX: 0, offsetY: 0 }, storeAs: "seen",
  });
});
