import { expect, test } from "@playwright/test";
import type { MacroProfile } from "../../src/types";

test("pending Save and trigger writes serialize with timeline history", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1&mockProfileMutationDelayMs=600");
  await expect(page.getByTitle("Create macro")).toBeEnabled();
  await page.getByLabel("Wait before step 1 (ms)", { exact: true }).fill("333");
  const undo = page.getByRole("button", { name: "Undo timeline edit" });
  const redo = page.getByRole("button", { name: "Redo timeline edit" });
  await expect(undo).toBeEnabled();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(undo).toBeDisabled();
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Record", exact: true })).toBeDisabled();
  await expect(undo).toBeEnabled();
  await undo.click();
  await expect(page.getByLabel("Wait before step 1 (ms)", { exact: true })).toHaveValue("120");
  await expect(redo).toBeEnabled();
  await page.getByRole("button", { name: "Clear", exact: true }).click();
  await expect(redo).toBeDisabled();
  await expect(redo).toBeEnabled();
  await redo.click();
  await expect(page.getByLabel("Wait before step 1 (ms)", { exact: true })).toHaveValue("333");
  await page.reload();
  await expect(page.getByLabel("Wait before step 1 (ms)", { exact: true })).toHaveValue("333");
});

test("same-ID import replaces the profile and invalidates prior undo and redo", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  await expect(page.getByTitle("Create macro")).toBeEnabled();
  await page.getByLabel("Wait before step 1 (ms)", { exact: true }).fill("333");
  await page.getByRole("button", { name: "Undo timeline edit" }).click();
  await expect(page.getByRole("button", { name: "Redo timeline edit" })).toBeEnabled();
  const replacement = await page.evaluate(() => {
    const macro = JSON.parse(sessionStorage.getItem("mockMacros")!)[0] as MacroProfile;
    return { ...macro, name: "Replacement imported macro", steps: [
      { id: "replacement-wait", type: "wait", enabled: true, delayMs: 0, durationMs: 444 },
    ] };
  });
  await page.getByLabel("Import macro JSON", { exact: true }).setInputFiles({ name: "replacement.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(replacement)) });
  await expect(page.getByRole("heading", { name: "Replacement imported macro" })).toBeVisible();
  await expect(page.locator(".timeline-row")).toHaveCount(1);
  await expect(page.getByRole("button", { name: "Undo timeline edit" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Redo timeline edit" })).toBeDisabled();
  await page.reload();
  await expect(page.locator(".timeline-row")).toContainText("444 ms");
});

test("recorded replacement is reversible without restoring native recording state", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  await expect(page.getByTitle("Create macro")).toBeEnabled();
  await page.getByRole("button", { name: "Record", exact: true }).click();
  await expect(page.getByRole("button", { name: "Stop Rec", exact: true })).toBeEnabled();
  await page.getByRole("button", { name: "Stop Rec", exact: true }).click();
  await expect(page.getByRole("button", { name: "Record", exact: true })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Undo timeline edit" })).toBeEnabled();
  await page.getByRole("button", { name: "Undo timeline edit" }).click();
  await expect(page.locator(".timeline-row")).toHaveCount(5);
  await expect(page.getByRole("button", { name: "Record", exact: true })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Stop Rec", exact: true })).toHaveCount(0);
});
