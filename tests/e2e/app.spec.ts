import { expect, test } from "@playwright/test";

test("loads the macro workspace", async ({ page }) => {
  await page.goto("/");

  await expect(page.getByRole("heading", { name: "Auto Macro Clicker" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Record" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.getByText("Inspector")).toBeVisible();
  await expect(page.getByText("Stop: Ctrl+Alt+Esc")).toBeVisible();
});

test("creates a macro in browser mock mode", async ({ page }) => {
  await page.goto("/");

  await page.getByTitle("Create macro").click();

  await expect(page.getByRole("heading", { name: /Macro \d+/ })).toBeVisible();
  await expect(page.getByText("Record input or add a wait step")).toBeVisible();
});

test("edits a new macro timeline", async ({ page }) => {
  await page.goto("/");
  await page.getByTitle("Create macro").click();
  await expect(page.getByRole("heading", { name: /Macro \d+/ })).toBeVisible();

  await page.getByRole("button", { name: "Wait" }).click();

  const row = page.locator(".timeline-row").last();
  await expect(row.getByText("Wait")).toBeVisible();
  await expect(row.getByRole("spinbutton").nth(1)).toHaveValue("500");

  await row.getByRole("spinbutton").nth(1).fill("750");
  await expect(row.getByRole("spinbutton").nth(1)).toHaveValue("750");
});

test("updates target and trigger settings in mock mode", async ({ page }) => {
  await page.goto("/");

  await page.locator(".target-control select").selectOption("1001");
  await expect(page.locator(".timeline-header p")).toContainText(
    "Untitled - Notepad · notepad.exe",
  );

  await page.getByRole("button", { name: "hotkey" }).click();
  await expect(page.getByPlaceholder("Ctrl+Alt+P")).toHaveValue("Ctrl+Alt+P");

  await page.getByPlaceholder("Ctrl+Alt+P").fill("Ctrl+Alt+K");
  await page.getByRole("button", { name: "Bind" }).click();
  await expect(page.getByText("Trigger bound")).toBeVisible();
});

test("keeps the emergency stop hotkey reserved", async ({ page }) => {
  await page.goto("/");

  await page.getByRole("button", { name: "hotkey" }).click();
  await page.getByPlaceholder("Ctrl+Alt+P").fill("Ctrl+Alt+Esc");
  await page.getByRole("button", { name: "Bind" }).click();

  await expect(page.getByText("Ctrl+Alt+Esc is reserved for emergency stop")).toBeVisible();
});

test("rejects reserved emergency stop hotkey on save", async ({ page }) => {
  await page.goto("/");

  await page.getByRole("button", { name: "hotkey" }).click();
  await page.getByPlaceholder("Ctrl+Alt+P").fill("Ctrl+Alt+Esc");
  await page.getByRole("button", { name: "Save" }).click();

  await expect(page.getByText("Ctrl+Alt+Esc is reserved for emergency stop")).toBeVisible();
});

test("reports invalid imported macro JSON", async ({ page }) => {
  await page.goto("/");

  await page.locator(".hidden-input").setInputFiles({
    name: "invalid.macro.json",
    mimeType: "application/json",
    buffer: Buffer.from("{"),
  });

  await expect(
    page.getByText("Import failed: the selected file is not valid JSON."),
  ).toBeVisible();
});

test("imports legacy macro JSON through the normalizer", async ({ page }) => {
  await page.goto("/");

  await page.locator(".hidden-input").setInputFiles({
    name: "legacy.macro.json",
    mimeType: "application/json",
    buffer: Buffer.from(
      JSON.stringify({
        name: "Legacy import",
        playback: { repeatCount: 2 },
        steps: [{ type: "wait", durationMs: 300 }],
      }),
    ),
  });

  await expect(page.getByRole("heading", { name: "Legacy import" })).toBeVisible();
  await expect(page.locator(".timeline-row").last().getByText("Wait")).toBeVisible();
});
