import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import type { MacroProfile } from "../../src/types";

async function storedMacro(page: Page): Promise<MacroProfile> {
  await expect.poll(() => page.evaluate(() => (JSON.parse(sessionStorage.getItem("mockMacros") ?? "[]") as MacroProfile[]).length)).toBeGreaterThan(0);
  return page.evaluate(() => (JSON.parse(sessionStorage.getItem("mockMacros") ?? "[]") as MacroProfile[])[0]);
}
async function addWait(page: Page, duration = "700") {
  await page.getByRole("button", { name: "Place insertion cursor at end", exact: true }).click();
  await page.getByRole("button", { name: "Add step at end", exact: true }).click();
  await page.getByLabel("Step type").selectOption("wait");
  await page.getByLabel("Wait duration (ms)", { exact: true }).fill(duration);
  await page.getByRole("button", { name: "Save step", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
}
async function mutationFailure(page: Page, enabled: boolean) {
  await page.evaluate((on) => {
    const url = new URL(location.href);
    if (on) url.searchParams.set("mockStepMutationFailure", "1"); else url.searchParams.delete("mockStepMutationFailure");
    history.replaceState({}, "", url);
  }, enabled);
}

test("undo and redo committed inserts, deletes, moves, and inline edits", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  const undo = page.getByRole("button", { name: "Undo timeline edit", exact: true });
  const redo = page.getByRole("button", { name: "Redo timeline edit", exact: true });
  await expect(undo).toBeDisabled();
  await addWait(page);
  await expect(page.locator(".timeline-row")).toHaveCount(6);
  await undo.click();
  await expect(page.locator(".timeline-row")).toHaveCount(5);
  await redo.click();
  await expect(page.locator(".timeline-row")).toHaveCount(6);
  page.once("dialog", (dialog) => dialog.accept());
  await page.getByRole("button", { name: "Delete step 6", exact: true }).click();
  await expect(page.locator(".timeline-row")).toHaveCount(5);
  await undo.click();
  await expect(page.locator(".timeline-row")).toHaveCount(6);
  await expect(page.locator(".timeline-row").last()).toContainText("700 ms");

  await page.getByLabel("Select step 1", { exact: true }).check();
  await page.getByLabel("Move selection down", { exact: true }).click();
  await expect(page.locator(".timeline-row").first()).toContainText("Left button down");
  await undo.click();
  await expect(page.locator(".timeline-row").first()).toContainText("Move pointer");
  await page.getByLabel("Wait before step 1 (ms)", { exact: true }).fill("333");
  await undo.click();
  await expect(page.getByLabel("Wait before step 1 (ms)", { exact: true })).toHaveValue("120");
  await redo.click();
  await expect(page.getByLabel("Wait before step 1 (ms)", { exact: true })).toHaveValue("333");
  await page.reload();
  await expect(page.getByLabel("Wait before step 1 (ms)", { exact: true })).toHaveValue("333");
  await expect(undo).toBeDisabled();
});

test("failed undo persistence preserves timeline and retryable history", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  await addWait(page);
  await mutationFailure(page, true);
  const undo = page.getByRole("button", { name: "Undo timeline edit", exact: true });
  await undo.click();
  await expect(page.locator(".operation-error")).toContainText("Your original timeline is unchanged");
  await expect(page.locator(".timeline-row")).toHaveCount(6);
  await expect(undo).toBeEnabled();
  await expect(page.getByRole("button", { name: "Redo timeline edit", exact: true })).toBeDisabled();
  await mutationFailure(page, false);
  await undo.click();
  await expect(page.locator(".timeline-row")).toHaveCount(5);
  await expect(undo).toBeDisabled();
  await expect(page.getByRole("button", { name: "Redo timeline edit", exact: true })).toBeEnabled();
});

test("no-op edits preserve redo and a different committed edit replaces the redo branch", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  await addWait(page);
  await page.getByRole("button", { name: "Undo timeline edit", exact: true }).click();
  await expect(page.locator(".timeline-row")).toHaveCount(5);
  const redo = page.getByRole("button", { name: "Redo timeline edit", exact: true });
  await page.getByLabel("Edit step 1", { exact: true }).click();
  await page.getByRole("button", { name: "Save step", exact: true }).click();
  await expect(redo).toBeEnabled();
  await page.getByLabel("Wait before step 1 (ms)", { exact: true }).fill("333");
  await expect(redo).toBeDisabled();
  await page.getByRole("button", { name: "Undo timeline edit", exact: true }).click();
  await expect(page.getByLabel("Wait before step 1 (ms)", { exact: true })).toHaveValue("120");
});

test("macro switching clears timeline history without changing the other macro", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  await addWait(page);
  await page.getByRole("button", { name: "Duplicate macro", exact: true }).click();
  await expect(page.locator(".macro-item")).toHaveCount(2);
  await expect(page.getByRole("button", { name: "Undo timeline edit", exact: true })).toBeDisabled();
  await page.locator(".macro-item").filter({ has: page.locator(".macro-name", { hasText: /^Demo text click$/ }) }).click();
  await expect(page.getByRole("heading", { name: "Demo text click", exact: true })).toBeVisible();
  await expect(page.locator(".timeline-row")).toHaveCount(6);
  await expect(page.getByRole("button", { name: "Undo timeline edit", exact: true })).toBeDisabled();
});

test("duplicate and paste use fresh step identities and respect cursor insertion", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const original = await storedMacro(page);
  await page.getByLabel("Select step 2", { exact: true }).check();
  await page.getByLabel("Select step 3", { exact: true }).check();
  await page.getByRole("button", { name: "Copy input", exact: true }).click();
  await page.getByRole("button", { name: "Duplicate input", exact: true }).click();
  await expect(page.locator(".timeline-row")).toHaveCount(7);
  const duplicated = await storedMacro(page);
  expect(duplicated.steps.map((step) => step.type)).toEqual(["mouseMove", "mouseDown", "mouseUp", "mouseDown", "mouseUp", "keyDown", "keyUp"]);
  expect(new Set(duplicated.steps.map((step) => step.id)).size).toBe(7);
  expect(duplicated.steps.slice(3, 5).every((step) => !original.steps.some((item) => item.id === step.id))).toBe(true);

  await page.getByRole("button", { name: "Place insertion cursor before step 1", exact: true }).click();
  await page.getByRole("button", { name: "Paste input", exact: true }).click();
  await expect(page.locator(".timeline-row")).toHaveCount(9);
  const pasted = await storedMacro(page);
  expect(pasted.steps.slice(0, 3).map((step) => step.type)).toEqual(["mouseDown", "mouseUp", "mouseMove"]);
  expect(new Set(pasted.steps.map((step) => step.id)).size).toBe(9);
  expect(pasted.steps.slice(0, 2).every((step) => !duplicated.steps.some((item) => item.id === step.id))).toBe(true);
  await page.getByRole("button", { name: "Undo timeline edit", exact: true }).click();
  await expect(page.locator(".timeline-row")).toHaveCount(7);
  await expect(page.getByRole("button", { name: "Paste input", exact: true })).toBeEnabled();
});

test("bulk timing previews only until apply, includes disabled steps, and can be undone", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  await page.getByLabel("Select step 1", { exact: true }).check();
  await page.getByLabel("Select step 2", { exact: true }).check();
  await page.locator(".timeline-row").nth(1).getByRole("checkbox").last().uncheck();
  await page.getByRole("button", { name: "Bulk timing", exact: true }).click();
  await page.getByLabel("Timing multiplier", { exact: true }).fill("2");
  await expect(page.locator(".bulk-timing").getByRole("status")).toContainText("150 ms → 300 ms");
  await expect(page.getByLabel("Wait before step 1 (ms)", { exact: true })).toHaveValue("120");
  await page.getByRole("button", { name: "Apply timing", exact: true }).click();
  await expect(page.getByLabel("Wait before step 1 (ms)", { exact: true })).toHaveValue("240");
  await expect(page.getByLabel("Wait before step 2 (ms)", { exact: true })).toHaveValue("60");
  await expect(page.locator(".timeline-row").nth(1)).toHaveClass(/disabled/);
  await page.getByRole("button", { name: "Undo timeline edit", exact: true }).click();
  await expect(page.getByLabel("Wait before step 1 (ms)", { exact: true })).toHaveValue("120");
  await expect(page.getByLabel("Wait before step 2 (ms)", { exact: true })).toHaveValue("30");
  await expect(page.locator(".timeline-row").nth(1)).toHaveClass(/disabled/);
});

test("paste defaults after the selected range or at the end when no steps are selected", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  await page.getByLabel("Select step 2", { exact: true }).check();
  await page.getByRole("button", { name: "Copy input", exact: true }).click();
  await page.getByRole("button", { name: "Paste input", exact: true }).click();
  await expect(page.locator(".timeline-row")).toHaveCount(6);
  expect((await storedMacro(page)).steps.map((step) => step.type)).toEqual(["mouseMove", "mouseDown", "mouseDown", "mouseUp", "keyDown", "keyUp"]);
  await page.getByLabel("Select step 3", { exact: true }).uncheck();
  await page.getByRole("button", { name: "Paste input", exact: true }).click();
  await expect(page.locator(".timeline-row")).toHaveCount(7);
  expect((await storedMacro(page)).steps[6].type).toBe("mouseDown");
});

test("history shortcuts operate outside editable fields and preserve native input undo", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  await addWait(page);
  await page.getByRole("heading", { name: "Demo text click", exact: true }).click();
  await page.keyboard.press("Control+z");
  await expect(page.locator(".timeline-row")).toHaveCount(5);
  await page.keyboard.press("Control+Shift+z");
  await expect(page.locator(".timeline-row")).toHaveCount(6);
  const search = page.getByLabel("Search steps", { exact: true });
  await search.focus();
  await page.keyboard.type("pointer");
  await page.keyboard.press("Control+z");
  await expect(page.getByRole("button", { name: "Redo timeline edit", exact: true })).toBeDisabled();
  await search.fill("");
  await expect(page.locator(".timeline-row")).toHaveCount(6);
});

test("diagnostics disclose advisory checks, navigate steps, and do not start native work", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  await page.locator(".timeline-row").nth(1).getByRole("checkbox").last().uncheck();
  const diagnostics = page.locator(".macro-diagnostics");
  await diagnostics.locator("summary").click();
  await expect(diagnostics).toContainText("do not verify permissions");
  await expect(diagnostics).toContainText("left mouse button goes up without a matching earlier enabled down action");
  await diagnostics.getByRole("button", { name: "Show step 3", exact: true }).click();
  await expect(page.getByLabel("Select step 3", { exact: true })).toBeChecked();
  await expect(page.getByRole("button", { name: "Record", exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Stop playback", exact: true })).toBeDisabled();
  await expect(page.locator(".recording-context")).toHaveCount(0);
});

test("keeps a very long timeline responsive and reachable", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".hidden-input")).toBeEnabled();
  const steps = Array.from({ length: 10_000 }, (_, index) => ({ type: "mouseMove", x: index, y: 0, delayMs: 1 }));
  await page.locator(".hidden-input").setInputFiles({
    name: "long.macro.json", mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify({ name: "Long recording", steps })),
  });
  await expect(page.locator(".inspector-heading")).toContainText("10000 steps");
  const rows = page.locator(".timeline-row");
  await expect(rows.first()).toContainText("1");
  expect(await rows.count()).toBeLessThan(400);

  // The last step is reachable by scrolling, and editing still targets it.
  const timeline = page.getByLabel("Macro timeline");
  await expect(async () => {
    await timeline.evaluate((element) => element.scrollTo(0, element.scrollHeight));
    await expect(page.getByLabel("Select step 10000", { exact: true })).toBeInViewport({ timeout: 500 });
  }).toPass();
  await page.getByLabel("Wait before step 10000 (ms)").fill("25");
  await expect(page.getByLabel("Wait before step 10000 (ms)")).toHaveValue("25");
  expect(await rows.count()).toBeLessThan(400);

  // Search spans every step, including ones that are not drawn.
  await page.getByLabel("Search steps").fill("9876");
  await expect(rows).toHaveCount(1);
});

async function importMoves(page: Page, count: number) {
  await page.goto("/");
  await expect(page.locator(".hidden-input")).toBeEnabled();
  const steps = Array.from({ length: count }, (_, index) => ({ type: "mouseMove", x: index, y: 0, delayMs: 1 }));
  await page.locator(".hidden-input").setInputFiles({
    name: "moves.macro.json", mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify({ name: "Moves", steps })),
  });
  await expect(page.locator(".inspector-heading")).toContainText(`${count} steps`);
}

for (const count of [150, 200]) {
  test(`duplicating a step in a ${count} step macro keeps the view in place`, async ({ page }) => {
    await importMoves(page, count);
    const row = (step: number) => page.locator(".timeline-row").filter({ has: page.getByLabel(`Select step ${step}`, { exact: true }) });
    await page.getByLabel("Select step 140", { exact: true }).check();
    await row(138).evaluate((element) => element.scrollIntoView({ block: "start" }));
    const before = (await row(138).boundingBox())!.y;

    // Dispatched so that the click does not scroll to the toolbar.
    await page.getByRole("button", { name: "Duplicate input", exact: true }).dispatchEvent("click");
    await expect(page.locator(".inspector-heading")).toContainText(`${count + 1} steps`);
    // Let the rows outside the view be swapped for placeholders.
    if (count === 200) await expect.poll(() => page.locator(".timeline-row").count()).toBeLessThan(count);
    expect(Math.abs((await row(138).boundingBox())!.y - before)).toBeLessThan(4);
    await expect(row(141)).toBeInViewport();
  });
}

test("jumping to the end of a long timeline reaches the last step", async ({ page }) => {
  await importMoves(page, 1_000);
  await page.getByLabel("Macro timeline").evaluate((element) => element.scrollTo(0, element.scrollHeight));
  await expect(page.getByLabel("Select step 1000", { exact: true })).toBeInViewport();
});

test("step controls do not overlap at the minimum window size", async ({ page }) => {
  await page.setViewportSize({ width: 1040, height: 680 });
  await page.goto("/");
  await expect(page.locator(".hidden-input")).toBeEnabled();
  await page.locator(".hidden-input").setInputFiles({
    name: "controls.macro.json", mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify({ name: "Controls", steps: [
      { type: "wait", durationMs: 50, delayMs: 0 },
      { type: "mouseMove", x: 1, y: 1, delayMs: 1 },
    ] })),
  });
  const rows = page.locator(".timeline-row");
  await expect(rows).toHaveCount(2);
  const overlaps = await rows.evaluateAll((elements) => elements.flatMap((row) => {
    const boxes = [...row.children].map((child) => child.getBoundingClientRect()).filter((box) => box.width > 0);
    return boxes.flatMap((a, i) => boxes.slice(i + 1).filter((b) =>
      a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1).map(() => i));
  }));
  expect(overlaps).toEqual([]);
});
