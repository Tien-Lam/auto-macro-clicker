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

test("saves and deletes a macro in browser mock mode", async ({ page }) => {
  await page.goto("/");

  await page.getByTitle("Create macro").click();
  await expect(page.getByRole("heading", { name: /Macro \d+/ })).toBeVisible();
  await page.getByLabel("Name").fill("CRUD coverage");
  await page.getByRole("button", { name: "Save" }).click();

  await expect(page.locator(".status-message")).toHaveText("Saved");
  await expect(page.locator(".macro-item.selected .macro-name")).toHaveText("CRUD coverage");

  await page.locator(".timeline-actions .icon-button.danger").click();

  await expect(page.locator(".status-message")).toHaveText("Deleted");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.getByText("CRUD coverage")).toHaveCount(0);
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
  await expect(page.getByRole("button", { name: "Record" })).toBeDisabled();
  await expect(page.locator(".status-message")).toHaveText("Playback idle", { timeout: 2_000 });
  await expect(page.getByRole("button", { name: "Record" })).toBeEnabled();
});

test("prevents playback while recording is active", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();

  const run = page.getByRole("button", { name: "Run" });

  await page.getByRole("button", { name: "Record" }).click();

  await expect(run).toBeDisabled();
  await expect(page.locator(".status-message")).toHaveText("Recording");
  await expect(run).toBeDisabled();
  await expect(page.getByTitle("Create macro")).toBeDisabled();
  await expect(page.getByRole("button", { name: "Import" })).toBeDisabled();
  await expect(page.locator(".macro-item").first()).toBeDisabled();
  await expect(page.locator(".target-control select")).toBeDisabled();
  await expect(page.getByRole("button", { name: "Wait" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Save" })).toBeDisabled();
  await expect(page.getByLabel("Name")).toBeDisabled();
  await expect(page.getByRole("button", { name: "Bind" })).toBeDisabled();

  await page.getByRole("button", { name: "Stop Rec" }).click();
  await expect(run).toBeEnabled();
});

test("toggles wait steps on and off", async ({ page }) => {
  await page.goto("/");
  await page.getByTitle("Create macro").click();
  await expect(page.getByRole("heading", { name: /Macro \d+/ })).toBeVisible();
  await page.getByRole("button", { name: "Wait" }).click();

  const row = page.locator(".timeline-row").last();
  const enabled = row.getByRole("checkbox");

  await expect(enabled).toBeChecked();
  await enabled.uncheck();
  await expect(row).toHaveClass(/disabled/);

  await enabled.check();
  await expect(row).not.toHaveClass(/disabled/);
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
  await expect(page.locator(".macro-item.selected .macro-meta")).toContainText("Ctrl+Alt+K");
});

test("switches trigger modes and persists gamepad payload shape", async ({ page }) => {
  await page.goto("/");

  await page.getByRole("button", { name: "Gamepad" }).click();
  await page.getByLabel("Device").selectOption("GamepadId(0)");
  await page.getByLabel("Button").selectOption("East");
  await page.getByRole("button", { name: "Bind", exact: true }).click();

  await expect(page.getByText("Trigger bound")).toBeVisible();
  await expect(page.locator(".macro-item.selected .macro-meta")).toContainText("East");
  await expect(page.getByLabel("Device")).toHaveValue("GamepadId(0)");
  await expect(page.getByLabel("Button")).toHaveValue("East");

  await page.getByRole("button", { name: "manual" }).click();
  await page.getByRole("button", { name: "Bind" }).click();
  await expect(page.locator(".macro-item.selected .macro-meta")).toContainText("Manual");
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

test("keeps the emergency stop hotkey reserved", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();

  await page.getByRole("button", { name: "hotkey" }).click();
  await page.getByPlaceholder("Ctrl+Alt+P").fill("Ctrl+Alt+Esc");
  await page.getByRole("button", { name: "Bind" }).click();

  await expect(page.getByText("Ctrl+Alt+Esc is reserved for emergency stop")).toBeVisible();
});

test("rejects reserved emergency stop hotkey on save", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();

  await page.getByRole("button", { name: "hotkey" }).click();
  await page.getByPlaceholder("Ctrl+Alt+P").fill("Ctrl+Alt+Esc");
  await page.getByRole("button", { name: "Save" }).click();

  await expect(page.getByText("Ctrl+Alt+Esc is reserved for emergency stop")).toBeVisible();
});

test("keeps playback idle when stop response is stale", async ({ page }) => {
  await page.goto("/");

  await page.getByRole("button", { name: "Run" }).click();
  await expect(page.locator(".status-bar")).toContainText("Playback: running");

  await page.getByTitle("Stop playback").click();

  await expect(page.locator(".status-bar")).toContainText("Playback: idle");
  await expect(page.getByRole("button", { name: "Run" })).toBeEnabled();
});

test("keeps playback idle when startup status snapshot is stale", async ({ page }) => {
  await page.goto("/?mockStalePlaybackHydration=1");

  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.locator(".status-message")).toHaveText("Playback idle");
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");
  await expect(page.getByRole("button", { name: "Run" })).toBeEnabled();
});

test("binding and clearing a trigger preserves the complete edited draft", async ({ page }) => {
  await page.goto("/");

  await page.getByLabel("Name").fill("Edited before bind");
  await page.getByLabel("Notes").fill("unsaved notes");
  await page.getByRole("button", { name: "hotkey" }).click();
  await page.getByRole("button", { name: "Bind", exact: true }).click();

  await expect(page.getByLabel("Name")).toHaveValue("Edited before bind");
  await expect(page.getByLabel("Notes")).toHaveValue("unsaved notes");
  await page.getByLabel("Name").fill("Edited before clear");
  await page.getByRole("button", { name: "Clear", exact: true }).click();
  await expect(page.getByLabel("Name")).toHaveValue("Edited before clear");
  await expect(page.getByLabel("Notes")).toHaveValue("unsaved notes");
  await expect(page.getByRole("button", { name: "manual", exact: true })).toHaveClass(/active/);
});

test("keeps recording idle when emergency stop wins a pending start command", async ({ page }) => {
  await page.goto("/?mockEmergencyStopDuringStartRecording=1");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();

  await page.getByRole("button", { name: "Record" }).click();

  await expect(page.locator(".status-bar")).toContainText("Recording: idle");
  await expect(page.locator(".status-message")).toHaveText(
    "Emergency stop: recording discarded (Ctrl+Alt+Esc)",
  );
  await expect(page.getByRole("button", { name: "Record" })).toBeEnabled();
});

test("rejects a trigger event created before emergency stop but delivered afterward", async ({
  page,
}) => {
  await page.goto("/?mockDelayedPreStopTrigger=1");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();

  await expect(page.getByRole("alert")).toContainText(
    "native input command was cancelled by emergency stop",
  );
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");
});

test("hydrates active recording state after startup", async ({ page }) => {
  await page.goto("/?mockRecordingActiveHydration=1");

  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.locator(".status-bar")).toContainText("Recording: active");
  await expect(page.getByRole("button", { name: "Stop Rec" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Run" })).toBeDisabled();
});

test("does not save recording steps when emergency stop wins active stop", async ({ page }) => {
  await page.goto("/?mockEmergencyStopDuringStopRecordingErrorFirst=1");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.locator(".timeline-row")).toHaveCount(5);

  await page.getByRole("button", { name: "Record" }).click();
  await expect(page.locator(".status-message")).toHaveText("Recording");

  await page.getByRole("button", { name: "Stop Rec" }).click();

  await expect(page.locator(".status-message")).toHaveText(
    "Emergency stop: recording discarded (Ctrl+Alt+Esc)",
  );
  await expect(page.locator(".timeline-row")).toHaveCount(5);
  await expect(page.getByRole("button", { name: "Run" })).toBeEnabled();
});

test("emergency stop cancels pending playback start", async ({ page }) => {
  await page.goto("/?mockEmergencyStopDuringPlaybackSave=1");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();

  await page.getByRole("button", { name: "Run" }).click();

  await expect(page.locator(".status-message")).toHaveText("Emergency stop (Ctrl+Alt+Esc)");
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");
  await expect(page.getByRole("button", { name: "Run" })).toBeEnabled();

  await page.waitForTimeout(250);
  await expect(page.locator(".status-message")).toHaveText("Emergency stop (Ctrl+Alt+Esc)");
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");
});

test("emergency stop cancels pending recording finalization", async ({ page }) => {
  await page.goto("/?mockEmergencyStopDuringPlaybackSave=1");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.locator(".timeline-row")).toHaveCount(5);

  await page.getByRole("button", { name: "Record" }).click();
  await expect(page.locator(".status-message")).toHaveText("Recording");
  await page.getByRole("button", { name: "Stop Rec" }).click();

  await expect(page.locator(".status-message")).toHaveText(
    "Emergency stop: recording discarded (Ctrl+Alt+Esc)",
  );
  await page.waitForTimeout(250);
  await expect(page.locator(".status-message")).toHaveText(
    "Emergency stop: recording discarded (Ctrl+Alt+Esc)",
  );
  await expect(page.locator(".timeline-row")).toHaveCount(5);
});

test("keeps captured recording retryable after finalization persistence fails", async ({ page }) => {
  await page.goto("/?mockRecordingFinalizationFailure=1");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.locator(".timeline-row")).toHaveCount(5);

  await page.getByRole("button", { name: "Record" }).click();
  await expect(page.locator(".status-bar")).toContainText("Recording: active");
  await page.getByRole("button", { name: "Stop Rec" }).click();

  await expect(page.getByRole("alert")).toContainText("failed to persist finalized recording");
  await expect(page.locator(".status-bar")).toContainText("Recording: active");
  await expect(page.getByRole("button", { name: "Stop Rec" })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Discard" })).toBeEnabled();

  await page.getByRole("button", { name: "Discard" }).click();
  await expect(page.locator(".status-bar")).toContainText("Recording: idle");
  await expect(page.locator(".timeline-row")).toHaveCount(5);
});

test("keeps emergency status after playback reaches idle", async ({ page }) => {
  await page.goto("/?mockEmergencyStopDuringPlaybackRun=1");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();

  await page.getByRole("button", { name: "Run" }).click();

  await expect(page.locator(".status-message")).toHaveText("Emergency stop (Ctrl+Alt+Esc)");
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");
  await page.waitForTimeout(250);
  await expect(page.locator(".status-message")).toHaveText("Emergency stop (Ctrl+Alt+Esc)");
});

test("surfaces unavailable emergency stop from startup snapshot", async ({ page }) => {
  await page.goto("/?mockEmergencyStopUnavailable=1");

  const alert = page.getByRole("alert");
  await expect(alert).toContainText(
    "Emergency stop unavailable: Ctrl+Alt+Esc could not be registered: already in use",
  );
  await expect(page.locator(".status-bar")).toContainText("Stop: unavailable");
  await expect(page.getByRole("button", { name: "Record" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Run" })).toBeDisabled();
});

test("surfaces a missed startup hotkey registration failure from status snapshot", async ({
  page,
}) => {
  await page.goto("/?mockHotkeyRegistrationFailure=1");

  await expect(page.getByRole("alert")).toContainText("Global hotkey unavailable");
  await expect(page.locator(".status-bar")).toContainText("Hotkeys: 0/1");
});

test("ignores stale mock auto-idle from an older run", async ({ page }) => {
  await page.goto("/");

  await page.getByRole("button", { name: "Run" }).click();
  await expect(page.locator(".status-bar")).toContainText("Playback: running");

  await page.getByTitle("Stop playback").click();
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");

  await page.getByRole("button", { name: "Run" }).click();
  await expect(page.locator(".status-bar")).toContainText("Playback: running");

  await page.waitForTimeout(650);
  await expect(page.locator(".status-bar")).toContainText("Playback: running");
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
