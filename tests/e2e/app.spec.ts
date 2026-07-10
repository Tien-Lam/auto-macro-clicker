import { expect, test } from "@playwright/test";

test("loads the macro workspace", async ({ page }) => {
  await page.goto("/");

  await expect(page.getByRole("heading", { name: "Auto Macro Clicker" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Record" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.getByText("Inspector")).toBeVisible();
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

test("reports normal mock playback state changes", async ({ page }) => {
  await page.goto("/");

  await page.getByRole("button", { name: "Run" }).click();

  await expect(page.locator(".status-message")).toHaveText("Playback running");
  await expect(page.locator(".status-message")).toHaveText("Playback idle", { timeout: 2_000 });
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

test("reports target permission playback failures in the status bar", async ({ page }) => {
  await page.goto("/");

  await page.locator(".target-control select").selectOption("9001");
  await expect(page.locator(".status-target")).toContainText("Elevated Admin Tool");

  await page.getByRole("button", { name: "Run" }).click();

  const alert = page.getByRole("alert");
  await expect(alert).toContainText("Issue: Target focus failed");
  await expect(alert).toContainText("same privilege level");
  await expect(alert).toContainText("Global target");
  await expect(alert.locator("span")).toHaveCSS("white-space", "normal");
  await expect(page.locator(".status-message")).toHaveText("Issue reported");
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
