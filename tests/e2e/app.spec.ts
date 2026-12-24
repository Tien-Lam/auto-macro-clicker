import { readFile } from "node:fs/promises";

import { expect, test, type Page } from "@playwright/test";

async function openAddStep(page: Page, location: string) {
  await page.getByRole("button", { name: `Place insertion cursor ${location}` }).click();
  await page.getByRole("button", { name: `Add step ${location}` }).click();
}

test("loads the macro workspace", async ({ page }) => {
  await page.goto("/");

  await expect(page.getByRole("heading", { name: "Auto Macro Clicker" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Record" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.getByText("Inspector")).toBeVisible();
  await expect(page.getByText("Stop: Ctrl+Alt+Esc")).toBeVisible();
});

test("locks macro mutations until startup hydration completes", async ({ page }) => {
  await page.goto("/?mockCapabilityDelayMs=250");

  const create = page.getByTitle("Create macro");
  await expect(create).toBeDisabled();
  await expect(create).toBeEnabled();
  await create.click();

  await page.getByLabel("Name").fill("Post-hydration macro");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.locator(".macro-item.selected .macro-name")).toHaveText(
    "Post-hydration macro",
  );
});

test("keeps safe editing available when target discovery fails", async ({ page }) => {
  await page.goto("/?mockTargetListFailure=1");

  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.getByText(/Target discovery failed: Target enumeration failed/)).toBeVisible();
  await expect(page.getByTitle("Create macro")).toBeEnabled();
  await expect(page.getByRole("button", { name: "Save" })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Run" })).toBeEnabled();
});

test("announces a manual target refresh failure without disabling editing", async ({ page }) => {
  await page.goto("/?mockTargetRefreshFailure=1");

  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await page.getByRole("button", { name: "Refresh targets" }).click();
  await expect(page.getByRole("alert")).toContainText("Target refresh failed.");
  await expect(page.getByRole("button", { name: "Save" })).toBeEnabled();
});

test("requests recording access only from an explicit action and offers remediation", async ({
  page,
}) => {
  await page.goto("/?mockRecordingNotGranted=1");

  const record = page.getByRole("button", { name: "Record", exact: true });
  await expect(record).toBeEnabled();
  await expect(page.getByRole("button", { name: "Run" })).toBeEnabled();
  await expect(page.getByText(/Access was requested; authoritative preflight/)).toHaveCount(0);
  await record.click();

  await expect(record).toBeDisabled();
  await expect(page.getByText(/Access was requested; authoritative preflight/)).toBeVisible();
  await page.getByRole("button", { name: "Open Input Monitoring settings" }).click();
  await expect(page.getByText(/Opened Input Monitoring settings/)).toBeVisible();
});

test("keeps permission request actions reachable when native emergency hotkeys are unavailable", async ({
  page,
}) => {
  await page.goto(
    "/?mockEmergencyStopUnavailable=1&mockRecordingNotGranted=1&mockInputPostingNotGranted=1&mockTargetControlNotGranted=1",
  );

  const record = page.getByRole("button", { name: "Record", exact: true });
  const run = page.getByRole("button", { name: "Run", exact: true });
  await expect(record).toBeEnabled();
  await expect(run).toBeEnabled();

  await record.click();
  await expect(record).toBeDisabled();
  await run.click();
  await expect(run).toBeDisabled();
  await expect(page.getByText(/Running Demo text click/)).toHaveCount(0);
});

test("does not treat a prompt request as grant and accepts a later async preflight", async ({
  page,
}) => {
  await page.goto("/?mockRecordingNotGranted=1&mockGrantRecordingAfterRequest=1");

  const record = page.getByRole("button", { name: "Record", exact: true });
  await record.click();
  await expect(record).toBeEnabled();
  await expect(page.locator(".recording-context")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Open Input Monitoring settings" })).toHaveCount(0);
});

test("Run requests posting and target-control access once without starting playback", async ({
  page,
}) => {
  await page.goto("/?mockInputPostingNotGranted=1&mockTargetControlNotGranted=1");

  const run = page.getByRole("button", { name: "Run", exact: true });
  await expect(run).toBeEnabled();
  await run.click();

  await expect(run).toBeDisabled();
  await expect(page.getByText(/Running Demo text click/)).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Open Accessibility settings" })).toBeVisible();
});

test("Run rechecks shared authorization before a second prompt-capable request", async ({
  page,
}) => {
  await page.goto(
    "/?mockInputPostingNotGranted=1&mockTargetControlNotGranted=1&mockPostingGrantAlsoTargetControl=1&mockRejectUnexpectedTargetRequest=1",
  );

  const run = page.getByRole("button", { name: "Run", exact: true });
  await run.click();
  await expect(page.getByRole("alert")).toHaveCount(0);
  await expect(run).toBeEnabled();
  await expect(page.getByText(/Running Demo text click/)).toHaveCount(0);
});

test("fails closed when the native capability response contains an unknown state", async ({
  page,
}) => {
  await page.goto("/?mockUnknownCapabilityState=1");

  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Record" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Run" })).toBeDisabled();
  await expect(page.locator(".capability-alert")).toContainText(/native capability response was invalid/i);
});

test("keeps editing usable while target control is not granted", async ({ page }) => {
  await page.goto("/?mockTargetControlNotGranted=1&mockRejectUnexpectedTargetRequest=1");

  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.getByRole("combobox", { name: "Target window" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Run" })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Save" })).toBeEnabled();
  await page.getByRole("button", { name: "Refresh targets" }).click();
  await expect(page.getByText("Targets refreshed")).toBeVisible();
  await expect(page.getByRole("button", { name: "Refresh targets" })).toBeEnabled();
});

test("shows only opaque macOS discovery choices and keeps them inactive", async ({ page }) => {
  await page.goto("/?mockMacTargets=1&mockTargetControlNotGranted=1");

  const targetSelect = page.getByRole("combobox", { name: "Target window" });
  const editor = targetSelect.locator("option", { hasText: "Editor · Window 1" });
  const browser = targetSelect.locator("option", { hasText: "Browser · Documentation" });
  await expect(editor).toBeDisabled();
  await expect(browser).toBeDisabled();
  await expect(editor).toHaveAttribute("value", /^macos-target:[0-9a-f]{64}$/);
  await expect(browser).toHaveAttribute("value", /^macos-target:[0-9a-f]{64}$/);
  await expect(targetSelect).toHaveValue("global");
  await expect(page.locator("body")).not.toContainText("/Applications/");
});

test("explains selected-window foreground policy in the mocked Windows workspace", async ({ page }) => {
  await page.goto("/");
  const target = page.getByRole("combobox", { name: "Target window" });
  const run = page.getByRole("button", { name: "Run", exact: true });
  await target.selectOption("1001");

  const policy = page.locator("#target-playback-policy");
  await expect(policy).toContainText("Configured policy — Selected window:");
  await expect(policy).toContainText("Brings the target forward at run start");
  await expect(policy).toContainText("restores minimized windows where Windows permits");
  await expect(policy).toContainText("Identity and foreground are checked before input");
  await expect(policy).toContainText("focus loss or identity change stops playback without refocusing");
  await expect(policy).toContainText("No background input");
  for (const control of [target, run]) {
    await expect(control).toHaveAttribute("aria-describedby", "target-playback-policy");
    await expect(control).toHaveAccessibleDescription(/Selected window:.*No background input/);
  }
});

test("distinguishes Global current-foreground policy from selected-window protection", async ({ page }) => {
  await page.goto("/");
  const target = page.getByRole("combobox", { name: "Target window" });
  const run = page.getByRole("button", { name: "Run", exact: true });
  await expect(target).toHaveValue("global");
  const policy = page.locator("#target-playback-policy");
  await expect(policy).toContainText("Configured policy — Global:");
  await expect(policy).toContainText("Keyboard follows the foreground window; pointer actions use recorded screen coordinates");
  await expect(policy).toContainText("No selected-window protection");
  await expect(policy).not.toContainText("Brings the target forward");
  await expect(policy).not.toContainText("stops playback without refocusing");
  await expect(policy).toContainText("No background input");
  await expect(run).toBeEnabled();
  for (const control of [target, run]) {
    await expect(control).toHaveAccessibleDescription(/Global: Keyboard follows the foreground window; pointer actions use recorded screen coordinates/);
  }
});

test("keeps configured guidance visible during mocked running and paused playback", async ({ page }) => {
  await page.clock.install();
  await page.goto("/");
  const target = page.getByRole("combobox", { name: "Target window" });
  const run = page.getByRole("button", { name: "Run", exact: true });
  await target.selectOption("1001");
  await page.clock.pauseAt(new Date(Date.now() + 1000));
  const advanceUntilPlayback = async (state: string) => {
    await expect.poll(async () => {
      // Let each asynchronous IPC import settle before advancing its mock response timer.
      await page.clock.runFor(150);
      return page.locator(".status-bar").textContent();
    }).toContain(`Playback: ${state}`);
  };
  await run.click();
  await advanceUntilPlayback("running");

  const policy = page.locator("#target-playback-policy");
  await expect(page.locator(".status-bar")).toContainText("Playback: running");
  await expect(policy).toBeVisible();
  await expect(policy).toContainText("Selected window:");
  await expect(run).toHaveAttribute("aria-describedby", "target-playback-policy run-control-disabled-reason");
  await expect(run).toHaveAccessibleDescription(/Selected window:.*Run requires/);

  await page.getByTitle("Pause or resume").click();
  await advanceUntilPlayback("paused");
  await expect(page.locator(".status-bar")).toContainText("Playback: paused");
  await expect(policy).toBeVisible();
  await expect(policy).toContainText("Selected window:");

  // Editing configuration must not relabel it as the already-running macro's actual target.
  await target.selectOption("global");
  await expect(policy).toContainText("Configured policy — Global:");
  await expect(policy).toContainText("Target edits do not retarget an active run");
  await expect(page.locator(".status-bar")).toContainText("Playback: paused");
  await page.getByTitle("Stop playback").click();
  await advanceUntilPlayback("idle");
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");
});

test("preserves target and Run disabled descriptions alongside Windows policy guidance", async ({ page }) => {
  await page.goto("/");
  const target = page.getByRole("combobox", { name: "Target window" });
  const run = page.getByRole("button", { name: "Run", exact: true });
  await target.selectOption("1001");
  await page.getByRole("button", { name: "Record", exact: true }).click();
  await expect(target).toBeDisabled();
  await expect(run).toBeDisabled();
  await expect(target).toHaveAttribute("aria-describedby", "target-playback-policy target-control-disabled-reason");
  await expect(target).toHaveAccessibleDescription(/Selected window:.*Target selection is unavailable/);
  await expect(run).toHaveAccessibleDescription(/Selected window:.*Run requires/);
  await expect(page.locator("#target-playback-policy")).toBeVisible();
});

test("keeps compact desktop controls inside their panels", async ({ page }) => {
  await page.setViewportSize({ width: 1040, height: 680 });
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await page.getByRole("combobox", { name: "Target window" }).selectOption("1001");
  await expect(page.locator("#target-playback-policy")).toBeVisible();

  const layout = await page.evaluate(() => {
    const targetSelect = document.querySelector<HTMLSelectElement>(".target-control select");
    const rows = Array.from(document.querySelectorAll<HTMLElement>(".timeline-row"));
    const stepTools = document.querySelector<HTMLElement>(".step-tools");

    return {
      documentFits: document.documentElement.scrollWidth <= window.innerWidth,
      targetSelectWidth: targetSelect?.getBoundingClientRect().width ?? 0,
      toolbarControlsFit: Array.from(document.querySelectorAll<HTMLElement>(".toolbar button")).every((button) => {
        const bounds = button.getBoundingClientRect();
        return bounds.left >= 0 && bounds.top >= 0 && bounds.right <= window.innerWidth + 1 && bounds.bottom <= window.innerHeight + 1;
      }),
      rowsFit: rows.every((row) => {
        const rowBox = row.getBoundingClientRect();
        return Array.from(row.children).every((child) => {
          const childBox = child.getBoundingClientRect();
          return (
            childBox.width === 0 ||
            (childBox.left >= rowBox.left - 1 && childBox.right <= rowBox.right + 1)
          );
        });
      }),
      toolOverflow: stepTools
        ? Array.from(stepTools.children).flatMap((child) => {
            const toolsBox = stepTools.getBoundingClientRect();
            const childBox = child.getBoundingClientRect();
            const fits = childBox.left >= toolsBox.left - 1 && childBox.right <= toolsBox.right + 1 &&
              childBox.top >= toolsBox.top - 1 && childBox.bottom <= toolsBox.bottom + 1;
            return fits ? [] : [(child.textContent ?? child.tagName).trim()];
          })
        : ["missing step tools"],
    };
  });

  expect(layout.documentFits).toBe(true);
  expect(layout.targetSelectWidth).toBeGreaterThanOrEqual(140);
  expect(layout.toolbarControlsFit).toBe(true);
  expect(layout.rowsFit).toBe(true);
  expect(layout.toolOverflow).toEqual([]);
});

test("keeps timeline content centered and columns aligned", async ({ page }) => {
  const audit = async (width: number) => {
    await page.setViewportSize({ width, height: 680 });
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();

    return page.locator(".timeline").evaluate((timeline) => {
      const rows = Array.from(timeline.querySelectorAll<HTMLElement>(".timeline-row"));
      const selectors = [
        ".delay-field",
        ".toggle-field",
        ".edit-step-button",
        ".delete-step-button",
      ];
      const columnLefts = Object.fromEntries(
        selectors.map((selector) => [
          selector,
          rows.map((row) => row.querySelector<HTMLElement>(selector)?.getBoundingClientRect().left ?? -1),
        ]),
      );

      return {
        rowHeights: rows.map((row) => row.getBoundingClientRect().height),
        centerOffsets: rows.flatMap((row) => {
          const rowBox = row.getBoundingClientRect();
          const center = rowBox.top + rowBox.height / 2;
          return Array.from(row.children)
            .filter((child): child is HTMLElement => child instanceof HTMLElement && getComputedStyle(child).display !== "none")
            .map((child) => {
              const box = child.getBoundingClientRect();
              return Math.abs(box.top + box.height / 2 - center);
            });
        }),
        minimumVerticalInset: Math.min(
          ...rows.flatMap((row) => {
            const rowBox = row.getBoundingClientRect();
            return Array.from(row.children)
              .filter((child): child is HTMLElement => child instanceof HTMLElement && getComputedStyle(child).display !== "none")
              .flatMap((child) => {
                const box = child.getBoundingClientRect();
                return [box.top - rowBox.top, rowBox.bottom - box.bottom];
              });
          }),
        ),
        deleteRightInsets: rows.map((row) => {
          const rowBox = row.getBoundingClientRect();
          const deleteBox = row.querySelector<HTMLElement>(".delete-step-button")?.getBoundingClientRect();
          return deleteBox ? rowBox.right - deleteBox.right : -1;
        }),
        columnLefts,
      };
    });
  };

  for (const width of [1440, 1040]) {
    const result = await audit(width);
    expect(Math.max(...result.rowHeights) - Math.min(...result.rowHeights)).toBeLessThanOrEqual(1);
    expect(Math.max(...result.centerOffsets)).toBeLessThanOrEqual(1);
    expect(result.minimumVerticalInset).toBeGreaterThanOrEqual(10);
    expect(result.deleteRightInsets.every((inset) => inset >= 9 && inset <= 11)).toBe(true);
    for (const lefts of Object.values(result.columnLefts)) {
      expect(Math.max(...lefts) - Math.min(...lefts)).toBeLessThanOrEqual(1);
    }
  }
});

test("creates a macro in browser mock mode", async ({ page }) => {
  await page.goto("/");

  await page.getByTitle("Create macro").click();

  await expect(page.getByRole("heading", { name: /Macro \d+/ })).toBeVisible();
  await expect(page.getByText("Use the insertion cursor to add the first step")).toBeVisible();
  await expect(page.getByRole("button", { name: "Place insertion cursor at end" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Add step at end" })).toHaveCount(0);
});

test("saves and deletes a macro in browser mock mode", async ({ page }) => {
  await page.goto("/");

  await page.getByTitle("Create macro").click();
  await expect(page.getByRole("heading", { name: /Macro \d+/ })).toBeVisible();
  await page.getByLabel("Name").fill("CRUD coverage");
  await page.getByRole("button", { name: "Save" }).click();

  await expect(page.locator(".status-message")).toHaveText("Saved");
  await expect(page.locator(".macro-item.selected .macro-name")).toHaveText("CRUD coverage");

  page.once("dialog", (dialog) => void dialog.accept());
  await page.locator(".timeline-actions .icon-button.danger").click();

  await expect(page.locator(".status-message")).toHaveText("Deleted");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.getByText("CRUD coverage")).toHaveCount(0);
});

test("edits a new macro timeline", async ({ page }) => {
  await page.goto("/");
  await page.getByTitle("Create macro").click();
  await expect(page.getByRole("heading", { name: /Macro \d+/ })).toBeVisible();

  await openAddStep(page, "at end");
  await expect(page.getByRole("dialog", { name: "Add step" })).toBeVisible();
  await page.getByRole("button", { name: "Save step" }).click();

  const row = page.locator(".timeline-row").last();
  await expect(row.getByText("Wait")).toBeVisible();
  await expect(row.getByRole("spinbutton")).toHaveValue("500");

  await row.getByRole("spinbutton").fill("750");
  await expect(row.getByRole("spinbutton")).toHaveValue("750");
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

  await page.getByRole("button", { name: "Record", exact: true }).click();

  await expect(run).toBeDisabled();
  await expect(page.locator(".status-message")).toHaveText("Recording");
  await expect(run).toBeDisabled();
  await expect(page.getByTitle("Create macro")).toBeDisabled();
  await expect(page.getByRole("button", { name: "Import" })).toBeDisabled();
  await expect(page.locator(".macro-item").first()).toBeDisabled();
  await expect(page.locator(".target-control select")).toBeDisabled();
  await expect(page.locator(".step-insertion-cursor")).toHaveCount(0);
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
  await openAddStep(page, "at end");
  await page.getByRole("button", { name: "Save step" }).click();

  const row = page.locator(".timeline-row").last();
  const enabled = row.getByRole("checkbox").last();

  await expect(enabled).toBeChecked();
  await enabled.uncheck();
  await expect(row).toHaveClass(/disabled/);

  await enabled.check();
  await expect(row).not.toHaveClass(/disabled/);
});

test("edits and inserts steps with persisted field validation", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");

  await page.getByLabel("Edit step 1").click();
  await page.getByLabel("X coordinate").fill("900");
  await page.getByRole("button", { name: "Save step" }).click();
  await expect(page.locator(".status-message")).toHaveText("Step saved");
  await expect(page.locator(".timeline-row").first()).toContainText("900, 420");

  await expect(page.getByLabel("Insertion point")).toHaveCount(0);
  await expect(page.locator(".step-insertion-cursor")).toHaveCount(6);
  await openAddStep(page, "before step 1");
  await expect(page.getByRole("dialog", { name: "Add step" })).toBeVisible();
  await page.getByLabel("Step type").selectOption("wait");
  await expect(page.getByLabel("Wait before step (ms)")).toHaveCount(0);
  await page.getByLabel("Wait duration (ms)").fill("700");
  await page.getByRole("button", { name: "Save step" }).click();
  await expect(page.locator(".timeline-row")).toHaveCount(6);
  await expect(page.locator(".timeline-row").first()).toContainText("Wait");

  await page.reload();
  await expect(page.locator(".timeline-row")).toHaveCount(6);
  await expect(page.locator(".timeline-row").first()).toContainText("700 ms");
  await expect(page.locator(".timeline-row").nth(1)).toContainText("900, 420");
});

test("places insertion cursors directly between timeline steps", async ({ page }) => {
  await page.goto("/");

  await expect(page.locator(".step-insertion-cursor")).toHaveCount(6);
  await expect(page.locator(".step-insertion-cursor.active")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Add step before step 3" })).toHaveCount(0);

  const rowPositionsBefore = await page.locator(".timeline-row").evaluateAll((rows) =>
    rows.map((row) => {
      const box = row.getBoundingClientRect();
      return { top: box.top, left: box.left, width: box.width, height: box.height };
    }),
  );

  const placementTarget = page.getByRole("button", { name: "Place insertion cursor before step 3" });
  const thirdCursor = page.locator('.step-insertion-cursor[data-index="2"]');
  await expect(placementTarget).toHaveCSS("cursor", "pointer");
  await placementTarget.hover();
  await expect(thirdCursor.locator(".step-insertion-button")).toHaveCSS("opacity", "0.55");
  await expect(thirdCursor.locator(".step-insertion-line")).toHaveCSS("opacity", "0.45");

  const rowPositionsAfterHover = await page.locator(".timeline-row").evaluateAll((rows) =>
    rows.map((row) => {
      const box = row.getBoundingClientRect();
      return { top: box.top, left: box.left, width: box.width, height: box.height };
    }),
  );
  expect(rowPositionsAfterHover).toEqual(rowPositionsBefore);

  await placementTarget.click();
  await expect(page.locator(".step-insertion-cursor.active")).toHaveCount(1);
  await expect(page.getByRole("button", { name: "Add step before step 3" })).toBeVisible();
  await expect(thirdCursor.locator(".step-insertion-button")).toHaveCSS("opacity", "1");
  await expect(thirdCursor.locator(".step-insertion-line")).toHaveCSS("opacity", "1");

  const cursorGeometry = await page.locator(".step-insertion-cursor.active").evaluate((cursor) => {
    const cursorBox = cursor.getBoundingClientRect();
    const button = cursor.querySelector<HTMLElement>(".step-insertion-button")?.getBoundingClientRect();
    const line = cursor.querySelector<HTMLElement>(".step-insertion-line")?.getBoundingClientRect();
    return {
      cursorHeight: cursorBox.height,
      buttonWidth: button?.width ?? 0,
      buttonHeight: button?.height ?? 0,
      buttonRight: button?.right ?? 0,
      lineLeft: line?.left ?? 0,
      lineWidth: line?.width ?? 0,
      lineHeight: line?.height ?? 0,
    };
  });
  expect(cursorGeometry.cursorHeight).toBe(18);
  expect(cursorGeometry.buttonWidth).toBe(18);
  expect(cursorGeometry.buttonHeight).toBe(18);
  expect(cursorGeometry.buttonRight).toBeLessThanOrEqual(cursorGeometry.lineLeft);
  expect(cursorGeometry.lineWidth).toBeGreaterThan(0);
  expect(cursorGeometry.lineHeight).toBe(1);

  const rowPositionsAfter = await page.locator(".timeline-row").evaluateAll((rows) =>
    rows.map((row) => {
      const box = row.getBoundingClientRect();
      return { top: box.top, left: box.left, width: box.width, height: box.height };
    }),
  );
  expect(rowPositionsAfter).toEqual(rowPositionsBefore);

  await page.getByRole("button", { name: "Add step before step 3" }).click();
  const dialog = page.getByRole("dialog", { name: "Add step" });
  await expect(dialog).toContainText("Add before step 3");
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);

  await page.getByLabel("Search steps").fill("key");
  await expect(page.locator(".step-insertion-cursor")).toHaveCount(0);
});

test("moves a contiguous selection and bulk deletes non-adjacent steps", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");

  await page.getByLabel("Select step 1").check();
  await page.getByLabel("Select step 2").check();
  await page.getByLabel("Move selection down").click();
  await expect(page.locator(".timeline-row").first()).toContainText("Left button up");

  await page.getByLabel("Select step 1").check();
  await page.getByLabel("Select step 2").uncheck();
  await page.getByLabel("Select step 3").check();
  page.once("dialog", (dialog) => dialog.accept());
  await page.locator(".step-tools").getByRole("button", { name: "Delete" }).click();
  await expect(page.locator(".timeline-row")).toHaveCount(3);

  await page.reload();
  await expect(page.locator(".timeline-row")).toHaveCount(3);
});

test("filters long timelines without changing the underlying sequence", async ({ page }) => {
  await page.goto("/");

  await page.getByLabel("Search steps").fill("key");
  await expect(page.locator(".timeline-row")).toHaveCount(2);
  await expect(page.locator(".timeline-row").first()).toContainText("Key down A");

  await page.getByLabel("Search steps").fill("does-not-exist");
  await expect(page.getByText("No steps match this search")).toBeVisible();
  await page.getByLabel("Clear step search").click();
  await expect(page.locator(".timeline-row")).toHaveCount(5);
});

test("inserts and replaces recorded ranges in place", async ({ page }) => {
  await page.goto("/");

  await openAddStep(page, "at end");
  await page.getByRole("button", { name: "Record input here" }).click();
  await expect(page.getByText("Capturing input · inserting at step 6")).toBeVisible();
  await page.getByRole("button", { name: "Discard" }).click();
  await expect(page.locator(".timeline-row")).toHaveCount(5);

  await openAddStep(page, "at end");
  await page.getByRole("button", { name: "Record input here" }).click();
  await page.getByRole("button", { name: "Stop Rec" }).click();
  await expect(page.locator(".timeline-row")).toHaveCount(8);

  await page.getByLabel("Select step 2").check();
  await page.getByLabel("Select step 3").check();
  await page.getByRole("button", { name: "Replace selected input" }).click();
  await expect(page.getByText("Capturing input · re-recording steps 2–3")).toBeVisible();
  await page.getByRole("button", { name: "Stop Rec" }).click();
  await expect(page.locator(".timeline-row")).toHaveCount(9);
});

test("persists the selected color theme", async ({ page }) => {
  await page.goto("/");

  await page.getByRole("button", { name: "Use dark theme" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await page.getByRole("button", { name: "Use OLED theme" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "oled");
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "oled");
  await page.getByRole("button", { name: "Use light theme" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
});

test("keeps the original timeline recoverable when an edit save fails", async ({ page }) => {
  await page.goto("/?mockStepMutationFailure=1");

  await page.getByLabel("Edit step 1").click();
  await page.getByLabel("X coordinate").fill("999");
  await page.getByRole("button", { name: "Save step" }).click();

  await expect(page.locator(".step-editor").getByRole("alert")).toContainText(
    "Your original timeline is unchanged",
  );
  await expect(page.locator(".timeline-row").first()).toContainText("840, 420");
  await expect(page.getByLabel("X coordinate")).toHaveValue("999");
  await expect(page.getByRole("button", { name: "Save step" })).toBeEnabled();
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
  await page.getByLabel("Button").selectOption("East");
  await page.getByRole("button", { name: "Bind", exact: true }).click();

  await expect(page.getByText("Trigger bound")).toBeVisible();
  await expect(page.locator(".macro-item.selected .macro-meta")).toContainText("East");
  await expect(page.getByLabel("Device", { exact: true })).toHaveCount(0);
  await expect(page.getByLabel("Button")).toHaveValue("East");

  await page.getByRole("button", { name: "manual" }).click();
  await page.getByRole("button", { name: "Bind" }).click();
  await expect(page.locator(".macro-item.selected .macro-meta")).toContainText("Manual");
});

test("shows retained gamepad initialization failures after startup", async ({ page }) => {
  await page.goto("/?mockGamepadUnavailable=1");

  await expect(page.locator(".status-bar")).toContainText("Gamepads: unavailable");
  await expect(page.getByRole("alert")).toContainText("mock initialization failure");
  await expect(page.getByRole("alert")).toContainText("Restart the app to retry");

  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.locator(".status-message")).toHaveText("Saved");
  await expect(page.getByRole("alert")).toContainText("Restart the app to retry");
});

test("does not overwrite a gamepad health event with a stale startup snapshot", async ({
  page,
}) => {
  await page.goto("/?mockStaleGamepadHydration=1");

  await expect(page.locator(".status-bar")).toContainText("Gamepads: unavailable");
  await expect(page.getByRole("alert")).toContainText("late initialization failure");
});

test("ignores a lower-revision gamepad event delivered after hydration", async ({ page }) => {
  await page.goto("/?mockReverseGamepadEvent=1");

  await expect(page.locator(".status-bar")).toContainText("Gamepads: 1");
  await page.waitForTimeout(100);
  await expect(page.locator(".status-bar")).toContainText("Gamepads: 1");
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("shows healthy gamepad support with zero connected devices", async ({ page }) => {
  await page.goto("/?mockNoGamepads=1");

  await expect(page.locator(".status-bar")).toContainText("Gamepads: 0");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.locator(".status-message")).toHaveText("Saved");
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("shows and lets users replace an invalid stored gamepad binding", async ({ page }) => {
  await page.goto("/?mockInvalidStoredGamepad=1");

  await expect(page.getByLabel("Button")).toHaveValue("LaunchMissiles");
  await expect(page.locator(".status-bar")).toContainText("0/1 triggers");
  await expect(page.getByRole("alert")).toContainText(
    "unsupported gamepad button 'LaunchMissiles'",
  );

  await page.getByLabel("Button").selectOption("South");
  await page.getByRole("button", { name: "Bind", exact: true }).click();
  await expect(page.locator(".status-bar")).toContainText("1/1 triggers");
});

test("keeps a legacy device-specific gamepad selector inactive until replaced", async ({ page }) => {
  await page.goto("/?mockLegacyNamedGamepad=1");

  await expect(page.getByLabel("Device", { exact: true })).toHaveCount(0);
  await expect(page.locator(".status-bar")).toContainText("0/1 triggers");
  await expect(page.getByRole("alert")).toContainText(
    "device-specific gamepad triggers are not supported in V1",
  );

  await page.getByRole("button", { name: "Gamepad" }).click();
  await page.getByRole("button", { name: "Bind", exact: true }).click();
  await expect(page.locator(".status-bar")).toContainText("1/1 triggers");
});

test("reports target permission playback failures in the status bar", async ({ page }) => {
  await page.goto("/");

  await page.locator(".target-control select").selectOption("9001");
  await expect(page.locator(".status-target")).toContainText("Elevated Admin Tool");

  await page.getByRole("button", { name: "Run" }).click();

  const alert = page.getByRole("alert");
  await expect(alert).toContainText("Issue: Target focus failed");
  await expect(alert).toContainText("foreground manually");
  await expect(alert).toContainText("matching privileges with a normal target");
  await expect(alert).toContainText("Background input is not supported");
  await expect(alert).not.toContainText("Global target");
  await expect(alert.locator("span")).toHaveCSS("white-space", "normal");
  await expect(page.locator(".status-message")).toHaveText("Issue reported");
});

test("keeps the emergency stop hotkey reserved", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();

  await page.getByRole("button", { name: "hotkey", exact: true }).click();
  await page.getByPlaceholder("Ctrl+Alt+P").fill("Ctrl+Alt+Esc");
  await page.getByRole("button", { name: "Bind" }).click();

  await expect(page.getByText("Ctrl+Alt+Esc is reserved for emergency stop", { exact: true })).toBeVisible();
});

test("rejects reserved emergency stop hotkey on save", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();

  await page.getByRole("button", { name: "hotkey" }).click();
  await page.getByPlaceholder("Ctrl+Alt+P").fill("Ctrl+Alt+Esc");
  await page.getByRole("button", { name: "Save" }).click();

  await expect(page.getByText("Ctrl+Alt+Esc is reserved for emergency stop", { exact: true })).toBeVisible();
});

test("rejects an invalid draft before recording starts and leaves editing available", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();

  await page.getByRole("button", { name: "hotkey" }).click();
  await page.getByPlaceholder("Ctrl+Alt+P").fill("Ctrl+Alt+Esc");
  await page.getByRole("button", { name: "Record" }).click();

  await expect(page.getByText("Ctrl+Alt+Esc is reserved for emergency stop", { exact: true })).toBeVisible();
  await expect(page.locator(".status-bar")).toContainText("Recording: idle");
  await expect(page.getByPlaceholder("Ctrl+Alt+P")).toBeEnabled();
  await expect(page.getByRole("button", { name: "Clear" })).toBeEnabled();
});

test("rejects a runtime hotkey conflict before recording hooks start", async ({ page }) => {
  await page.goto("/?mockNewHotkeyRegistrationFailure=1");

  await page.getByRole("button", { name: "hotkey", exact: true }).click();
  await page.getByPlaceholder("Ctrl+Alt+P").fill("Ctrl+Alt+P");
  await page.getByRole("button", { name: "Record" }).click();

  await expect(page.getByRole("alert")).toContainText(
    "already registered by another application",
  );
  await expect(page.locator(".status-bar")).toContainText("Recording: idle");
  await expect(page.getByPlaceholder("Ctrl+Alt+P")).toBeEnabled();
  await expect(page.getByRole("button", { name: "Clear" })).toBeEnabled();
});

test("persists a macro while reporting an unavailable hotkey binding", async ({ page }) => {
  await page.goto("/?mockNewHotkeyRegistrationFailure=1");

  await page.getByRole("button", { name: "hotkey", exact: true }).click();
  await page.getByPlaceholder("Ctrl+Alt+P").fill("Ctrl+Alt+P");
  await page.getByRole("button", { name: "Bind", exact: true }).click();

  await expect(page.locator(".macro-item.selected .macro-meta")).toContainText("Ctrl+Alt+P");
  await expect(page.getByRole("alert")).toContainText(
    "already registered by another application",
  );
});

test("allows recovery while an unchanged persisted hotkey remains unavailable", async ({ page }) => {
  await page.goto("/?mockHotkeyRegistrationFailure=1");
  await expect(page.getByRole("alert")).toContainText("already registered by another application");

  await page.getByRole("button", { name: "Record", exact: true }).click();
  await expect(page.locator(".status-bar")).toContainText("Recording: active");
  await page.getByRole("button", { name: "Discard", exact: true }).click();

  await page.getByRole("button", { name: "Clear", exact: true }).click();
  await expect(page.locator(".status-message")).toHaveText("Trigger cleared");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.locator(".status-message")).toHaveText("Saved");
});

test("rejects the aggregate hotkey limit before recording hooks start", async ({ page }) => {
  await page.goto("/?mockHotkeyLimit=1");
  await page.getByRole("button", { name: "hotkey", exact: true }).click();
  await page.getByRole("button", { name: "Record", exact: true }).click();

  await expect(page.getByRole("alert")).toContainText(
    "too many global hotkey triggers: 257",
  );
  await expect(page.locator(".status-bar")).toContainText("Recording: idle");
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
  const triggerHealth = await page.evaluate(async () => {
    const modulePath = "/src/ipc.ts";
    const { invoke } = (await import(modulePath)) as typeof import("../../src/ipc");
    return invoke<{ dispatchEnabled: boolean; error: string | null }>(
      "trigger_health_status",
    );
  });
  expect(triggerHealth).toEqual(expect.objectContaining({ dispatchEnabled: true, error: null }));
});

test("rejects duplicate recording start before trigger state changes", async ({ page }) => {
  await page.goto("/");

  const result = await page.evaluate(async () => {
    const modulePath = "/src/ipc.ts";
    const { invoke } = (await import(modulePath)) as typeof import("../../src/ipc");
    const [macroProfile] = await invoke<Array<Record<string, unknown>>>("list_macros");
    await invoke("start_recording", {
      macroProfile,
      expectedEmergencyGeneration: 0,
    });
    let duplicateError = "";
    try {
      await invoke("start_recording", {
        macroProfile,
        expectedEmergencyGeneration: 0,
      });
    } catch (error) {
      duplicateError = String(error);
    }
    const recording = await invoke<{ active: boolean; macroId: string | null }>(
      "recording_status",
    );
    const health = await invoke<{ dispatchEnabled: boolean; error: string | null }>(
      "trigger_health_status",
    );
    await invoke("discard_recording");
    return { duplicateError, recording, health };
  });

  expect(result.duplicateError).toContain("recording is already active");
  expect(result.recording.active).toBe(true);
  expect(result.health).toEqual(
    expect.objectContaining({ dispatchEnabled: false, error: null }),
  );
});

test("mock rejects playback and trigger mutation while recording", async ({ page }) => {
  await page.goto("/");

  const result = await page.evaluate(async () => {
    const modulePath = "/src/ipc.ts";
    const { invoke } = (await import(modulePath)) as typeof import("../../src/ipc");
    const [macroProfile] = await invoke<Array<Record<string, unknown>>>("list_macros");
    await invoke("start_recording", {
      macroProfile,
      expectedEmergencyGeneration: 0,
    });
    const errors: string[] = [];
    for (const [command, args] of [
      ["play_macro", { id: macroProfile.id, expectedEmergencyGeneration: 0 }],
      ["bind_trigger", { macroProfile }],
      ["unbind_trigger", { macroProfile }],
    ] as const) {
      try {
        await invoke(command, args);
      } catch (error) {
        errors.push(String(error));
      }
    }
    const recording = await invoke<{ active: boolean; sessionId: string | null }>(
      "recording_status",
    );
    await invoke("discard_recording");
    return { errors, recording };
  });

  expect(result.errors).toHaveLength(3);
  expect(result.errors.every((error) => error.includes("active recording"))).toBe(true);
  expect(result.recording.active).toBe(true);
  expect(result.recording.sessionId).toMatch(/^[0-9a-f-]{36}$/i);
});

test("stale recording finalization leaves the current session active", async ({ page }) => {
  await page.goto("/");

  const result = await page.evaluate(async () => {
    const modulePath = "/src/ipc.ts";
    const { invoke } = (await import(modulePath)) as typeof import("../../src/ipc");
    const [macroProfile] = await invoke<Array<Record<string, unknown>>>("list_macros");
    const started = await invoke<{ sessionId: string }>("start_recording", {
      macroProfile,
      expectedEmergencyGeneration: 0,
    });
    let staleError = "";
    try {
      await invoke("finish_recording", {
        expectedEmergencyGeneration: 0,
        expectedRecordingSessionId: "stale-recording-session",
      });
    } catch (error) {
      staleError = String(error);
    }
    const recording = await invoke<{ active: boolean; sessionId: string | null }>(
      "recording_status",
    );
    await invoke("discard_recording");
    return { started, staleError, recording };
  });

  expect(result.staleError).toContain("recording session changed");
  expect(result.recording).toEqual(
    expect.objectContaining({ active: true, sessionId: result.started.sessionId }),
  );
});

test("ignores delayed recording preview from an earlier capture session", async ({ page }) => {
  await page.goto("/?mockDelayedRecordingPreview=1");
  await page.getByRole("button", { name: "Record", exact: true }).click();
  await page.getByRole("button", { name: "Discard", exact: true }).click();
  await page.getByRole("button", { name: "Record", exact: true }).click();

  await page.waitForTimeout(350);
  await expect(page.locator(".timeline-row")).toHaveCount(0);
  await expect(page.locator(".timeline-row")).toHaveCount(1);

  await page.getByRole("button", { name: "Discard", exact: true }).click();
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

test("rejects a same-generation trigger while emergency stop is pending", async ({ page }) => {
  await page.goto("/?mockPostSignalTriggerDuringEmergencyStop=1");

  await expect(page.getByRole("alert")).toContainText(
    "native input command was cancelled by emergency stop",
  );
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");
});

test("rejects a candidate trigger queued before recording preflight rollback", async ({ page }) => {
  await page.goto("/?mockStaleTriggerAfterRecordingPreflight=1");

  await page.getByRole("button", { name: "Record", exact: true }).click();

  await expect(page.getByRole("alert")).toContainText("trigger configuration changed");
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");
  await expect(page.locator(".status-bar")).toContainText("Recording: idle");
});

test("hydrates active recording state after startup", async ({ page }) => {
  await page.goto("/?mockRecordingActiveHydration=1");

  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.locator(".status-bar")).toContainText("Recording: active");
  await expect(page.getByRole("button", { name: "Stop Rec" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Run" })).toBeDisabled();
});

test("recovers manual control after a platform safety stop without auto-resuming", async ({
  page,
}) => {
  await page.goto("/?mockPlatformSafetyStopDuringRecording=1");

  await page.getByRole("button", { name: "Record", exact: true }).click();
  await expect(page.locator(".status-bar")).toContainText("Recording: active");
  await expect(page.getByRole("alert")).toContainText(
    "Native safety stop: the active GUI session resigned",
  );
  await expect(page.locator(".status-bar")).toContainText("Recording: idle");

  const record = page.getByRole("button", { name: "Record", exact: true });
  await expect(record).toBeEnabled();
  await record.click();
  await expect(page.locator(".status-bar")).toContainText("Recording: active");
});

test("retains an interrupted recording draft for Finish or Discard", async ({ page }) => {
  await page.goto("/?mockPermissionLossDuringRecording=1");

  await page.getByRole("button", { name: "Record", exact: true }).click();
  await expect(page.getByText(/Capture stopped: macOS permission became unavailable/)).toBeVisible();
  await expect(page.locator(".status-bar")).toContainText("Recording: active");
  await expect(page.getByRole("button", { name: "Stop Rec" })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Discard" })).toBeEnabled();

  await page.getByRole("button", { name: "Stop Rec" }).click();
  await expect(page.locator(".status-bar")).toContainText("Recording: idle");
  await expect(page.getByText(/Capture stopped: macOS permission became unavailable/)).toHaveCount(0);
});

test("stops playback on a platform transition and requires a fresh manual run", async ({
  page,
}) => {
  await page.goto("/?mockPlatformSafetyStopDuringPlayback=1");

  const run = page.getByRole("button", { name: "Run", exact: true });
  await run.click();
  await expect(page.locator(".status-bar")).toContainText("Playback: running");
  await expect(page.getByRole("alert")).toContainText(
    "Native safety stop: the active GUI session resigned",
  );
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");

  await page.waitForTimeout(150);
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");
  await expect(run).toBeEnabled();
  await run.click();
  await expect(page.locator(".status-bar")).toContainText("Playback: running");
});

test("retains the exact unsaved recording draft across renderer reload", async ({ page }) => {
  await page.goto("/?mockPersistRecordingAcrossReload=1&mockDelayedRecordingPreview=1");
  await page.getByLabel("Name").fill("Unsaved recording draft");
  await page.getByLabel("Notes").fill("retained across renderer reload");
  await page.getByRole("button", { name: "Record", exact: true }).click();
  await expect(page.locator(".status-bar")).toContainText("Recording: active");
  await expect(page.locator(".timeline-row")).toHaveCount(1);

  await page.reload();

  await expect(page.locator(".status-bar")).toContainText("Recording: active");
  await expect(page.getByLabel("Name")).toHaveValue("Unsaved recording draft");
  await expect(page.getByLabel("Notes")).toHaveValue("retained across renderer reload");
  await expect(page.locator(".timeline-row")).toHaveCount(1);
  const healthDuringRecording = await page.evaluate(async () => {
    const modulePath = "/src/ipc.ts";
    const { invoke } = (await import(modulePath)) as typeof import("../../src/ipc");
    return invoke<{ dispatchEnabled: boolean }>("trigger_health_status");
  });
  expect(healthDuringRecording.dispatchEnabled).toBe(false);
  await page.getByRole("button", { name: "Stop Rec" }).click();
  await expect(page.locator(".status-bar")).toContainText("Recording: idle");
  await expect(page.getByLabel("Name")).toHaveValue("Unsaved recording draft");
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

test("keeps trigger restoration failure visible and fail-closed after emergency discard", async ({
  page,
}) => {
  await page.goto(
    "/?mockEmergencyStopDuringStartRecording=1&mockEmergencyTriggerRestoreFailure=1",
  );

  await page.getByRole("button", { name: "Record", exact: true }).click();

  await expect(page.getByRole("alert")).toContainText(
    "persisted triggers could not be restored",
  );
  await expect(page.locator(".status-bar")).toContainText("Recording: idle");
  await page.waitForTimeout(200);
  await expect(page.getByRole("alert")).toContainText(
    "persisted triggers could not be restored",
  );

  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.locator(".status-message")).toHaveText("Saved");
  await expect(page.getByRole("alert")).toHaveCount(0);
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

  await expect(page.locator(".hidden-input")).toBeEnabled();
  await page.locator(".hidden-input").setInputFiles({
    name: "invalid.macro.json",
    mimeType: "application/json",
    buffer: Buffer.from("{"),
  });

  await expect(
    page.getByText("Import failed: the selected file is not valid JSON."),
  ).toBeVisible();
});

test("imports schema v2 as inactive data and exports its exact raw profile", async ({ page }) => {
  await page.goto("/");
  const raw = JSON.stringify({
    schemaVersion: 2,
    platform: "windows",
    id: "imported-windows-v2-e2e",
    name: "Imported Windows v2",
    target: { kind: "global", platform: "windows" },
    trigger: { kind: "manual" },
    playback: {
      repeatCount: 1,
      durationMs: null,
      initialDelayMs: 0,
      repeatDelayMs: 0,
      timingMode: "recorded",
      fixedStepDelayMs: 40,
    },
    steps: [
      {
        type: "wait",
        id: "wait",
        enabled: true,
        delayMs: 0,
        durationMs: 25,
      },
    ],
    notes: "exact raw import",
    createdAt: "2026-08-19T00:00:00Z",
    updatedAt: "2026-08-19T00:00:00Z",
  });

  await expect(page.locator(".hidden-input")).toBeEnabled();
  await page.locator(".hidden-input").setInputFiles({
    name: "windows-v2.macro.json",
    mimeType: "application/json",
    buffer: Buffer.from(raw),
  });

  await expect(page.getByRole("heading", { name: "Imported Windows v2" })).toBeVisible();
  await expect(page.getByText("Schema v2 playback and editing are not enabled yet")).toBeVisible();
  await expect(page.getByRole("button", { name: "Record" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Run" })).toBeDisabled();

  const downloadPromise = page.waitForEvent("download");
  await page.getByRole("button", { name: "Export unchanged" }).click();
  const download = await downloadPromise;
  const path = await download.path();
  expect(path).not.toBeNull();
  expect(await readFile(path!, "utf8")).toBe(raw);
});

test("browser import mock rejects malformed v2 at the strict native boundary", async ({ page }) => {
  const base = {
    schemaVersion: 2,
    platform: "windows",
    id: "rejected-v2",
    name: "Rejected v2",
    target: { kind: "global", platform: "windows" },
    trigger: { kind: "manual" },
    playback: {
      repeatCount: 1,
      durationMs: null,
      initialDelayMs: 0,
      repeatDelayMs: 0,
      timingMode: "recorded",
      fixedStepDelayMs: 40,
    },
    steps: [],
    notes: "",
    createdAt: "2026-08-19T00:00:00Z",
    updatedAt: "2026-08-19T00:00:00Z",
  };
  const missingDuration = structuredClone(base);
  delete (missingDuration.playback as Partial<typeof missingDuration.playback>).durationMs;
  const unknownNested = structuredClone(base);
  Object.assign(unknownNested.playback, { futureField: true });
  const duplicate = JSON.stringify(base).replace(
    '"schemaVersion":2',
    '"schemaVersion":2,"schema\\u0056ersion":1',
  );
  const floatingInteger = JSON.stringify(base).replace(
    '"repeatCount":1',
    '"repeatCount":9007199254740990.5',
  );
  const floatingSchemaVersion = JSON.stringify(base).replace(
    '"schemaVersion":2',
    '"schemaVersion":2.0',
  );

  for (const [index, raw] of [
    JSON.stringify(missingDuration),
    JSON.stringify(unknownNested),
    duplicate,
    floatingInteger,
    floatingSchemaVersion,
  ].entries()) {
    await page.goto("/");
    await expect(page.locator(".hidden-input")).toBeEnabled();
    await page.locator(".hidden-input").setInputFiles({
      name: `rejected-${index}.macro.json`,
      mimeType: "application/json",
      buffer: Buffer.from(raw),
    });
    await expect(page.getByRole("status").last()).toContainText("Issue reported");
    await expect(page.getByText("Rejected v2")).toHaveCount(0);
  }
});

test("labels foreign v2 profiles inactive while adjacent v1 profiles remain editable", async ({
  page,
}) => {
  await page.goto("/?mockForeignSchemaV2=1");

  await page.getByRole("button", {
    name: "MacBook editing macro, inactive schema v2 macos macro",
  }).click();
  await expect(page.getByRole("heading", { name: "MacBook editing macro" })).toBeVisible();
  await expect(page.getByText("Created for macos; inactive on this windows host")).toBeVisible();
  await page.getByText("Advanced native identity").click();
  await expect(page.getByRole("button", { name: "Edit draft key code" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Record" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Run" })).toBeDisabled();

  await page.evaluate(async () => {
    // @ts-expect-error Vite serves this browser-only module path during E2E.
    const { invoke } = await import("/src/ipc.ts");
    await invoke("play_macro", {
      id: "mock-triggered-neighbor",
      expectedEmergencyGeneration: 0,
    });
  });
  await expect(page.locator(".status-bar")).toContainText("Playback: running");
  await expect(page.getByRole("button", { name: "Import" })).toBeDisabled();
  await expect(page.getByTitle("Stop playback")).toBeEnabled();
  await page.getByTitle("Stop playback").click();
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");

  await page.locator(".macro-item", { hasText: "Demo text click" }).click();
  await page.getByLabel("Name").fill("Editable Windows neighbor");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.locator(".macro-item.selected .macro-name")).toHaveText(
    "Editable Windows neighbor",
  );
  await expect(page.getByText("MacBook editing macro")).toBeVisible();
});

test("uses Mac terminology, opaque exact-target selection, and keyboard-only draft editing", async ({
  page,
}) => {
  await page.goto("/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1");
  await page.getByRole("button", {
    name: "MacBook editing macro, inactive schema v2 macos macro",
  }).click();

  await expect(page.getByText("Mac macro workbench")).toBeVisible();
  await expect(page.getByText("Stop: Control+Option+Escape")).toBeVisible();
  const target = page.getByRole("combobox", { name: "Mac target window" });
  const candidate = target.locator("option", { hasText: "Editor · Window 1" });
  const opaqueId = await candidate.getAttribute("value");
  expect(opaqueId).toMatch(/^macos-target:[0-9a-f]{64}$/);
  await target.selectOption(opaqueId!);
  await expect(target).toHaveValue(opaqueId!);
  await expect(page.getByRole("button", { name: "Export draft" })).toBeEnabled();
  await expect(page.locator("body")).not.toContainText("/Applications/");

  await page.getByText("Advanced native identity").click();
  await page.getByRole("button", { name: "Edit draft key code" }).press("Enter");
  const keyCode = page.getByLabel("Mac key code");
  await keyCode.fill("65536");
  await page.getByRole("button", { name: "Apply to draft" }).press("Enter");
  await expect(page.getByRole("alert")).toContainText("whole number from 0 to 65535");
  await keyCode.fill("12");
  await page.getByRole("button", { name: "Apply to draft" }).press("Enter");
  await expect(page.locator(".schema-v2-timeline").getByText("Mac key code 12")).toBeVisible();

  const downloadPromise = page.waitForEvent("download");
  await page.getByRole("button", { name: "Export draft" }).press("Enter");
  const draftPath = await (await downloadPromise).path();
  expect(draftPath).not.toBeNull();
  const exported = JSON.parse(await readFile(draftPath!, "utf8"));
  expect(exported.steps[0].key.keyCode).toBe(12);
  expect(exported.target.kind).toBe("window");
});

test("keeps Final Phase native actions behind the explicit candidate gate and exact target", async ({
  page,
}) => {
  await page.goto(
    "/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1&mockFinalCandidate=1",
  );
  await page.getByRole("button", {
    name: "MacBook editing macro, inactive schema v2 macos macro",
  }).click();

  await expect(page.getByText("Undistributed Final Phase validation candidate")).toBeVisible();
  await expect(page.getByText(/Global playback remains unavailable/)).toBeVisible();
  const run = page.getByRole("button", { name: "Run" });
  await expect(run).toBeDisabled();

  const target = page.getByRole("combobox", { name: "Mac target window" });
  const opaqueId = await target.locator("option", { hasText: "Editor · Window 1" }).getAttribute("value");
  await target.selectOption(opaqueId!);
  await expect(run).toBeEnabled();
  await run.click();
  await expect(page.locator(".status-bar")).toContainText("Playback: running");
  await page.getByTitle("Stop playback").click();

  await page.getByRole("button", { name: "Record" }).click();
  await expect(page.getByRole("button", { name: "Stop recording" })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Import" })).toBeDisabled();
  await expect(page.locator(".macro-item", { hasText: "Demo text click" })).toBeDisabled();
  await page.getByRole("button", { name: "Stop recording" }).click();
  await expect(page.getByRole("button", { name: "Import" })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Export draft" })).toBeEnabled();
});

test("labels local native validation as development-only", async ({ page }) => {
  await page.goto(
    "/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1&mockLocalDevelopment=1",
  );
  await page.getByRole("button", {
    name: "MacBook editing macro, inactive schema v2 macos macro",
  }).click();
  await expect(page.getByText("Local macOS development build · not distributable")).toBeVisible();
  await expect(page.getByText(/This build is not release evidence/)).toBeVisible();
  const run = page.getByRole("button", { name: "Run" });
  await expect(run).toBeDisabled();
});

test("offers explicit first-run Accessibility remediation in the inactive Mac workspace", async ({
  page,
}) => {
  await page.goto(
    "/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1&mockTargetControlNotGranted=1&mockCapabilityRequestDelayMs=300",
  );
  await page.getByRole("button", {
    name: "MacBook editing macro, inactive schema v2 macos macro",
  }).click();
  const target = page.getByRole("combobox", { name: "Mac target window" });
  await expect(target).toBeDisabled();

  await page.getByRole("button", { name: "Request Target control access" }).click();
  await expect(page.locator(".native-state.requestPending")).toContainText("Target control");
  const settings = page.getByRole("button", { name: "Open Accessibility settings" });
  await expect(settings).toBeVisible();
  await settings.press("Enter");
  await expect(page.locator(".status-bar")).toContainText("Opened Accessibility settings");
  await expect(settings).toBeFocused();
  await expect(target).toBeDisabled();
});

test("a second permission request keeps the settings button of a refused first one", async ({ page }) => {
  await page.goto(
    "/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1&mockRecordingNotGranted=1&mockTargetControlNotGranted=1&mockCapabilityRequestDelayMs=300",
  );
  await page.getByRole("button", {
    name: "MacBook editing macro, inactive schema v2 macos macro",
  }).click();
  await page.getByRole("button", { name: "Request Recording access" }).click();
  const settings = page.getByRole("button", { name: "Open Input Monitoring settings" });
  await expect(settings).toBeVisible();

  await page.getByRole("button", { name: "Request Target control access" }).click();
  await expect(page.locator(".native-state.requestPending")).toHaveCount(1);
  await expect(page.locator(".native-state.requestPending")).toContainText("Target control");
  await expect(settings).toBeVisible();
  await expect(page.getByRole("button", { name: "Open Accessibility settings" })).toBeVisible();
  await expect(settings).toBeVisible();
});

test("shows the full error text in the inactive Mac workspace", async ({ page }) => {
  await page.goto(
    "/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1&mockTargetRefreshFailure=1",
  );
  await page.getByRole("button", {
    name: "MacBook editing macro, inactive schema v2 macos macro",
  }).click();
  await expect(page.getByRole("alert")).toHaveCount(0);
  await page.getByRole("button", { name: "Refresh Mac targets" }).click();
  await expect(page.locator(".status-bar")).toContainText("Issue reported");
  await expect(page.getByRole("alert")).toContainText("Target refresh failed.");
});

test("renders every typed Mac target rejection and never offers Global fallback", async ({ page }) => {
  const cases = {
    staleTarget: "Saved target is stale",
    missingTarget: "Target is missing",
    ambiguousTarget: "Target identity is ambiguous",
    focusRefused: "refused exact-window focus",
    permissionLost: "Accessibility permission was lost",
    protectedDestination: "destination is protected",
    unsupported: "selection is unsupported",
    backendError: "native target backend failed",
  } as const;

  for (const [reason, message] of Object.entries(cases)) {
    await page.goto(
      `/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1&mockTargetSelectionFailure=${reason}`,
    );
    await page.getByRole("button", {
      name: "MacBook editing macro, inactive schema v2 macos macro",
    }).click();
    const target = page.getByRole("combobox", { name: "Mac target window" });
    const value = await target.locator("option", { hasText: "Editor · Window 1" }).getAttribute("value");
    await target.selectOption(value!);
    await expect(page.getByRole("alert")).toContainText(message);
    await expect(target).toBeFocused();
    await expect(target).toHaveValue("");
    await expect(target.locator("option", { hasText: /Global/i })).toHaveCount(0);
  }
});

test("invalidates a Mac target after a session capability transition", async ({ page }) => {
  await page.goto(
    "/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1&mockSessionTransitionAfterTargetSelection=1",
  );
  await page.getByRole("button", {
    name: "MacBook editing macro, inactive schema v2 macos macro",
  }).click();
  const target = page.getByRole("combobox", { name: "Mac target window" });
  const value = await target.locator("option", { hasText: "Editor · Window 1" }).getAttribute("value");
  await target.selectOption(value!);

  await expect(page.getByRole("alert")).toContainText("invalidated by a permission or session transition");
  await expect(target).toHaveValue("");
  await expect(target).toBeDisabled();
});

test("ignores a stale Mac target response after switching inactive profiles", async ({ page }) => {
  await page.goto(
    "/?mockPlatform=macos&mockForeignSchemaV2=1&mockMultipleForeignSchemaV2=1&mockMacTargets=1&mockTargetSelectionDelayMs=300",
  );
  await page.getByRole("button", {
    name: "MacBook editing macro, inactive schema v2 macos macro",
  }).click();
  const target = page.getByRole("combobox", { name: "Mac target window" });
  const value = await target.locator("option", { hasText: "Editor · Window 1" }).getAttribute("value");
  await target.selectOption(value!);
  await page.getByRole("button", {
    name: "MacBook review macro, inactive schema v2 macos macro",
  }).click();

  await expect(page.getByRole("heading", { name: "MacBook review macro" })).toBeVisible();
  await page.waitForTimeout(400);
  await expect(page.getByRole("heading", { name: "MacBook review macro" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Export draft" })).toBeDisabled();
});

test("keeps inactive Mac actions in a stable keyboard focus order", async ({ page }) => {
  await page.goto("/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1");
  await page.getByRole("button", {
    name: "MacBook editing macro, inactive schema v2 macos macro",
  }).click();

  const target = page.getByRole("combobox", { name: "Mac target window" });
  await target.focus();
  await expect(target).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Refresh Mac targets" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Delete", exact: true })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Export unchanged" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Copy draft input", exact: true })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Duplicate draft input", exact: true })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Draft bulk timing", exact: true })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: /Inspect step 1/ })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: /Inspect step 2/ })).toBeFocused();
});

test("exposes cleanup recovery and disabled native reasons to the accessibility tree", async ({
  page,
}) => {
  await page.goto("/?mockPlatform=macos&mockCleanupUnverified=1");
  const record = page.getByRole("button", { name: "Record", exact: true });
  const run = page.getByRole("button", { name: "Run", exact: true });
  await expect(record).toBeDisabled();
  await expect(run).toBeDisabled();
  await expect(record).toHaveAttribute("aria-describedby", "record-control-disabled-reason");
  await expect(run).toHaveAttribute("aria-describedby", "run-control-disabled-reason");
  await page.getByRole("button", { name: "Retry native status" }).press("Enter");
  await expect(page.locator(".status-bar")).toContainText("Native cleanup verified");
  await expect(page.locator(".native-state.cleanupUnverified")).toHaveCount(0);
});

test("surfaces a real playback cleanup failure and retries it before returning idle", async ({
  page,
}) => {
  await page.goto("/?mockPlatform=macos&mockCleanupFailsOnStop=1");
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.locator(".status-bar")).toContainText("Playback: running");
  await page.getByRole("button", { name: "Stop playback" }).click();

  await expect(page.locator(".native-state.cleanupUnverified")).toContainText(
    "Held-input cleanup",
  );
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeDisabled();
  await page.getByRole("button", { name: "Retry native status" }).press("Enter");
  await expect(page.locator(".native-state.cleanupUnverified")).toHaveCount(0);
  await expect(page.locator(".status-bar")).toContainText("Playback: idle");
});

test("preserves controls across minimum, zoomed, text-scaled, and larger layouts", async ({ page }) => {
  const variants = [
    { width: 1040, height: 680, zoom: "1", fontSize: "14px" },
    { width: 2080, height: 1360, zoom: "2", fontSize: "14px" },
    { width: 1300, height: 850, zoom: "1", fontSize: "17.5px" },
    { width: 1440, height: 900, zoom: "1", fontSize: "14px" },
  ];

  for (const variant of variants) {
    await page.setViewportSize({ width: variant.width, height: variant.height });
    await page.goto("/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1");
    await page.getByRole("button", {
      name: "MacBook editing macro, inactive schema v2 macos macro",
    }).click();
    await page.evaluate(({ zoom, fontSize }) => {
      document.body.style.zoom = zoom;
      document.documentElement.style.fontSize = fontSize;
    }, variant);
    await expect(page.getByRole("button", { name: "Record" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Run" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Stop playback" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Export unchanged" })).toBeVisible();
    for (const control of [
      page.getByRole("button", { name: "Record" }),
      page.getByRole("button", { name: "Run" }),
      page.getByRole("button", { name: "Stop playback" }),
      page.getByRole("button", { name: "Export unchanged" }),
    ]) {
      const insideViewport = await control.evaluate((element) => {
        const bounds = element.getBoundingClientRect();
        return bounds.left >= 0 &&
          bounds.top >= 0 &&
          bounds.right <= window.innerWidth + 1 &&
          bounds.bottom <= window.innerHeight + 1;
      });
      expect(insideViewport).toBe(true);
    }
    const fits = await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1);
    expect(fits).toBe(true);
  }
});

test("exports every stored macro without changing unsupported numeric values", async ({
  page,
}) => {
  await page.goto("/?mockUnsupportedStoredMacro=1");
  await expect(page.getByText("future-raw")).toHaveCount(0);

  const downloadPromise = page.waitForEvent("download");
  await page.getByRole("button", { name: "Export all" }).click();
  const download = await downloadPromise;
  const path = await download.path();

  expect(download.suggestedFilename()).toBe("auto-macro-clicker.macros.json");
  expect(path).not.toBeNull();
  const raw = await readFile(path!, "utf8");
  expect(raw).toContain('"id":"future-raw"');
  expect(raw).toContain("18446744073709551616");
  await expect(page.locator(".status-bar")).toContainText("All stored macros exported");
});

test("explains the one-way v2 boundary and restores the protected backup", async ({ page }) => {
  await page.goto("/?mockSchemaV2Upgrade=1");

  const recovery = page.getByRole("region", { name: "Schema v2 recovery" });
  await expect(page.getByRole("heading", { name: "Post-upgrade local macro" })).toBeVisible();
  await expect(recovery).toContainText("one-way schema v2 boundary");
  await expect(recovery).toContainText("Export current data before recovery");
  await expect(recovery).toContainText("macros.pre-v2.json");
  // A long backup path must not push the text and button out of the sidebar.
  expect(await recovery.evaluate((box) => box.scrollWidth <= box.clientWidth)).toBe(true);

  page.once("dialog", (dialog) => dialog.accept());
  await page.getByRole("button", { name: "Restore pre-v2 backup" }).click();

  await expect(recovery).toContainText("does not currently contain schema v2 data");
  await expect(page.getByRole("heading", { name: "Post-upgrade local macro" })).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  await expect(page.locator(".status-message")).toContainText(
    "Restored the protected pre-v2 store",
  );
});

test("warns about copied v2 storage when no pre-v2 backup exists", async ({ page }) => {
  await page.goto("/?mockSchemaV2NoBackup=1");

  const recovery = page.getByRole("region", { name: "Schema v2 recovery" });
  await expect(recovery).toContainText("protected pre-v2 backup is unavailable");
  await expect(recovery).toContainText("automatic pre-v2 recovery is unavailable");
  await expect(page.getByRole("button", { name: "Restore pre-v2 backup" })).toHaveCount(0);
});

test("reports restore failure without claiming that recovery succeeded", async ({ page }) => {
  await page.goto("/?mockSchemaV2Upgrade=1&mockRestoreFailure=1");

  page.once("dialog", (dialog) => dialog.accept());
  await page.getByRole("button", { name: "Restore pre-v2 backup" }).click();

  await expect(page.getByRole("alert")).toContainText(
    "active store is unchanged",
  );
  await expect(page.getByRole("region", { name: "Schema v2 recovery" })).toContainText(
    "one-way schema v2 boundary",
  );
});

test("rejects a non-string imported gamepad device selector", async ({ page }) => {
  await page.goto("/");

  await expect(page.locator(".hidden-input")).toBeEnabled();
  await page.locator(".hidden-input").setInputFiles({
    name: "invalid-gamepad-device.macro.json",
    mimeType: "application/json",
    buffer: Buffer.from(
      JSON.stringify({
        name: "Malformed gamepad import",
        trigger: { kind: "gamepadButton", device: 123, button: "South" },
      }),
    ),
  });

  await expect(page.getByRole("alert")).toContainText(
    "gamepad device must be a string or null",
  );
  await expect(page.getByRole("heading", { name: "Malformed gamepad import" })).toHaveCount(0);
});

test("imports the file that Export all creates and reports entries it cannot read", async ({
  page,
}) => {
  await page.goto("/?mockUnsupportedStoredMacro=1");
  await expect(page.locator(".hidden-input")).toBeEnabled();
  const before = await page.locator(".macro-item").count();
  const downloadPromise = page.waitForEvent("download");
  await page.getByRole("button", { name: "Export all" }).click();
  const path = await (await downloadPromise).path();

  await page.locator(".hidden-input").setInputFiles({
    name: "auto-macro-clicker.macros.json",
    mimeType: "application/json",
    buffer: await readFile(path!),
  });

  await expect(page.locator(".macro-item")).toHaveCount(before * 2);
  // Copies never compete with the originals for a trigger.
  const triggers = await page.evaluate(async () => {
    const modulePath = "/src/ipc.ts";
    const { invoke } = (await import(modulePath)) as typeof import("../../src/ipc");
    return (await invoke<Array<{ trigger: { kind: string } }>>("list_macros")).map((macro) => macro.trigger.kind);
  });
  expect(triggers.filter((kind) => kind !== "manual").length).toBeLessThanOrEqual(before);
  await expect(page.locator(".status-alert")).toContainText(
    `Imported ${before} of ${before + 1} macros. Not imported: Entry ${before + 1}:`,
  );
});

test("asks before deleting a macro and keeps it when cancelled", async ({ page }) => {
  await page.goto("/");
  const remove = page.getByRole("button", { name: "Delete macro" });
  await expect(remove).toBeEnabled();
  const before = await page.locator(".macro-item").count();

  page.once("dialog", (dialog) => {
    expect(dialog.message()).toContain('Delete the macro "Demo text click"?');
    void dialog.dismiss();
  });
  await remove.click();
  await expect(page.locator(".macro-item")).toHaveCount(before);
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();

  page.once("dialog", (dialog) => void dialog.accept());
  await remove.click();
  await expect(page.locator(".macro-item")).toHaveCount(before - 1);
});

test("typing a hotkey raises no recovery error and warns when it would block typing", async ({
  page,
}) => {
  await page.goto("/");
  await page.getByRole("button", { name: "hotkey", exact: true }).click();
  const hotkey = page.getByLabel("Hotkey", { exact: true });
  await hotkey.fill("Ctrl+");
  await page.getByRole("textbox", { name: "Notes", exact: true }).fill("Still recoverable");
  await expect
    .poll(() => page.evaluate(() => localStorage.getItem("auto-macro-clicker-session-recovery")))
    .toContain("Still recoverable");
  await expect(page.getByText(/recovery could not be updated/)).toHaveCount(0);

  await hotkey.fill("A");
  await expect(page.locator("#hotkey-typing-warning")).toBeVisible();
  await hotkey.fill("Ctrl+A");
  await expect(page.locator("#hotkey-typing-warning")).toHaveCount(0);
});

test("keeps playback numbers within the range that can be stored", async ({ page }) => {
  await page.goto("/");
  const runs = page.getByLabel("Runs", { exact: true });
  await expect(runs).toBeEnabled();
  await runs.fill("99999999999");
  await expect(runs).toHaveValue("4294967295");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.locator(".status-alert")).toHaveCount(0);
});

test("imports legacy macro JSON through the normalizer", async ({ page }) => {
  await page.goto("/");

  await expect(page.locator(".hidden-input")).toBeEnabled();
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

test("a list import resets hotkeys and refuses entries that are not macros", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".hidden-input")).toBeEnabled();
  const before = await page.locator(".macro-item").count();
  await page.locator(".hidden-input").setInputFiles({
    name: "list.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify([
      {
        schemaVersion: 1,
        id: "bound-original",
        name: "Bound copy",
        target: { kind: "global" },
        trigger: { kind: "hotkey", combo: "Ctrl+Alt+P" },
        playback: { repeatCount: 1, durationMs: null, initialDelayMs: 0, repeatDelayMs: 0, timingMode: "recorded", fixedStepDelayMs: 40 },
        steps: [{ type: "mouseDown", id: "old", enabled: true, delay_ms: 5000, button: "left", x: 1, y: 2 }],
        notes: "",
        createdAt: "2026-01-01T00:00:00Z",
        updatedAt: "2026-01-01T00:00:00Z",
      },
      {},
    ])),
  });
  await expect(page.locator(".status-alert")).toContainText("Imported 1 of 2 macros. Not imported: Entry 2:");
  await expect(page.locator(".macro-item")).toHaveCount(before + 1);
  const copy = await page.evaluate(async () => {
    const modulePath = "/src/ipc.ts";
    const { invoke } = (await import(modulePath)) as typeof import("../../src/ipc");
    const macros = await invoke<Array<{ name: string; trigger: { kind: string }; steps: Array<{ delayMs: number }> }>>("list_macros");
    return macros.find((macro) => macro.name === "Bound copy");
  });
  expect(copy?.trigger.kind).toBe("manual");
  // Legacy field spellings keep their recorded timing.
  expect(copy?.steps.map((step) => step.delayMs)).toEqual([5000]);
});

test("an invalid draft keeps the last version that could be recovered", async ({ page }) => {
  await page.goto("/");
  const stored = () => page.evaluate(() => localStorage.getItem("auto-macro-clicker-session-recovery") ?? "");
  await page.getByRole("textbox", { name: "Notes", exact: true }).fill("Keep these notes");
  await expect.poll(stored).toContain("Keep these notes");
  await page.getByLabel("Name", { exact: true }).fill("x".repeat(20_000));
  await expect(page.getByText(/recovery could not be updated/)).toBeVisible();
  expect(await stored()).toContain("Keep these notes");
});

test("creates, records and runs a new macro on a Mac", async ({ page }) => {
  await page.goto("/?mockPlatform=macos&mockMacTargets=1&mockLocalDevelopment=1");
  await page.getByRole("button", { name: "Create macro" }).click();
  await expect(page.getByRole("heading", { name: "Macro 1" })).toBeVisible();
  await expect(page.locator(".status-bar")).toContainText("Macro 1 created");
  await page.getByRole("button", { name: "Create macro" }).click();
  await expect(page.getByRole("heading", { name: "Macro 2" })).toBeVisible();

  const run = page.getByRole("button", { name: "Run", exact: true });
  await expect(run).toBeDisabled();
  const target = page.getByRole("combobox", { name: "Mac target window" });
  const window = await target.locator("option", { hasText: "Editor · Window 1" }).getAttribute("value");
  await target.selectOption(window!);
  await expect(run).toBeEnabled();
  await page.getByRole("button", { name: "Record", exact: true }).click();
  await page.getByRole("button", { name: "Stop recording" }).click();
  await expect(run).toBeEnabled();
  await run.click();
  await expect(page.locator(".status-bar")).toContainText("Playback: running");
});

test("says that the simple clicker is not available on a Mac", async ({ page }) => {
  await page.goto("/?mockPlatform=macos");
  const panel = page.locator(".simple-clicker-panel");
  await panel.locator("summary").click();
  await expect(panel).toContainText("not available on a Mac yet");
  await expect(panel.getByRole("button")).toHaveCount(0);
});
