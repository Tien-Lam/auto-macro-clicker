import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

type Trigger = Record<string, unknown> & { kind: string };

async function storedTrigger(page: Page): Promise<{ id: string; trigger: Trigger }> {
  return page.evaluate(async () => {
    const { invoke } = await import("/src/ipc.mock.ts" as string);
    const [macro] = await invoke("list_macros");
    return { id: macro.id, trigger: macro.trigger };
  });
}

/** Stands in for a native key, button or timer. */
async function native(
  page: Page,
  action: "pressMockTrigger" | "releaseMockTrigger" | "runMockSchedule",
  macroId: string,
) {
  await page.evaluate(async ([name, id]) => {
    (await import("/src/ipc.mock.ts" as string))[name](id);
  }, [action, macroId]);
}

async function bind(page: Page) {
  await page.getByRole("button", { name: "Bind", exact: true }).click();
  await expect(page.locator(".status-message")).toHaveText("Trigger bound");
}

const playback = (page: Page) => page.locator(".status-bar");

test("a hotkey keeps its 1.1.0 form until another mode is chosen", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "hotkey", exact: true }).click();
  await bind(page);
  expect((await storedTrigger(page)).trigger).toEqual({ kind: "hotkey", combo: "Ctrl+Alt+P" });

  await page.getByLabel("When pressed").selectOption("hold");
  await bind(page);
  expect((await storedTrigger(page)).trigger).toEqual({ kind: "hotkey", combo: "Ctrl+Alt+P", mode: "hold" });

  await page.getByLabel("When pressed").selectOption("start");
  await bind(page);
  expect((await storedTrigger(page)).trigger).toEqual({ kind: "hotkey", combo: "Ctrl+Alt+P" });
});

test("a start and stop hotkey stops the run on the second press", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "hotkey", exact: true }).click();
  await page.getByLabel("When pressed").selectOption("toggle");
  await bind(page);
  const { id } = await storedTrigger(page);
  await native(page, "pressMockTrigger", id);
  await expect(playback(page)).toContainText("Playback: running");
  await native(page, "pressMockTrigger", id);
  await expect(playback(page)).toContainText("Playback: idle", { timeout: 500 });
});

test("a held gamepad button runs the macro until it is released", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Gamepad", exact: true }).click();
  await page.getByLabel("When pressed").selectOption("hold");
  await page.getByLabel("Button").selectOption("East");
  await bind(page);
  const { id, trigger } = await storedTrigger(page);
  expect(trigger).toEqual({ kind: "gamepadButton", device: null, button: "East", mode: "hold" });
  await native(page, "pressMockTrigger", id);
  await expect(playback(page)).toContainText("Playback: running");
  await native(page, "releaseMockTrigger", id);
  await expect(playback(page)).toContainText("Playback: idle", { timeout: 500 });
});

test("sets an interval or a daily time and refuses an empty interval", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "schedule", exact: true }).click();
  await page.getByLabel("Every (seconds)").fill("");
  await page.getByRole("button", { name: "Bind", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("schedule interval must be from 1 second");

  await page.getByLabel("Every (seconds)").fill("90.5");
  await bind(page);
  expect((await storedTrigger(page)).trigger).toEqual({ kind: "schedule", schedule: { kind: "every", intervalMs: 90_500 } });

  await page.getByLabel("Starts").selectOption("daily");
  await page.getByLabel("Time", { exact: true }).fill("21:45");
  await bind(page);
  await expect(page.locator(".macro-item.selected")).toContainText("Daily at 21:45");
});

test("shows a skipped scheduled start and stays paused after an emergency stop", async ({ page }) => {
  await page.goto("/?mockEmergencyStopDuringPlaybackRun=1");
  await page.getByRole("button", { name: "schedule", exact: true }).click();
  await bind(page);
  const { id } = await storedTrigger(page);

  // This mock mode sends an emergency stop during every run.
  await native(page, "runMockSchedule", id);
  const notice = page.locator(".schedule-notice");
  await expect(notice).toContainText("Scheduled macros are paused");
  await expect(playback(page)).toContainText("Playback: idle");
  await native(page, "runMockSchedule", id);
  await expect(playback(page)).toContainText("Playback: idle");

  await page.getByRole("button", { name: "Allow scheduled macros" }).click();
  await expect(notice).toHaveCount(0);
});

test("a busy app skips a scheduled start visibly instead of queueing it", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "schedule", exact: true }).click();
  await bind(page);
  const { id } = await storedTrigger(page);
  await native(page, "runMockSchedule", id);
  await expect(playback(page)).toContainText("Playback: running");
  await native(page, "runMockSchedule", id);
  const notice = page.locator(".schedule-notice");
  await expect(notice).toContainText("another macro was running or starting");
  await expect(playback(page)).toContainText("Playback: idle");
  // Another macro's start must not hide this skip.
  await page.evaluate(async () => {
    const { invoke, runMockSchedule } = await import("/src/ipc.mock.ts" as string);
    const [macro] = await invoke("list_macros");
    await invoke("save_macro", { macroProfile: { ...macro, id: "other-schedule", name: "Other" } });
    runMockSchedule("other-schedule");
  });
  await expect(playback(page)).toContainText("Playback: running");
  await expect(notice).toContainText("another macro was running or starting");
  await notice.getByRole("button", { name: "Dismiss" }).click();
  await expect(notice).toHaveCount(0);
});

test("an imported schedule stays off", async ({ page }) => {
  await page.goto("/");
  await page.getByLabel("Import macro JSON").setInputFiles({
    name: "scheduled.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify({
      schemaVersion: 1, name: "Scheduled elsewhere", steps: [],
      trigger: { kind: "schedule", schedule: { kind: "every", intervalMs: 1_000 } },
    })),
  });
  await expect(page.locator(".status-message")).toContainText("Imported without its schedule");
  await expect(page.locator(".macro-item.selected")).toContainText("Manual");
});

for (const theme of ["light", "dark", "oled"]) {
  test(`trigger settings and the paused notice are accessible in ${theme}`, async ({ page }) => {
    await page.setViewportSize({ width: 1040, height: 680 });
    await page.addInitScript((value) => localStorage.setItem("auto-macro-clicker-theme", value), theme);
    await page.goto("/?mockSchedulesPaused=1");
    for (const kind of ["hotkey", "schedule"]) {
      await page.getByRole("button", { name: kind, exact: true }).click();
      if (kind === "hotkey") await page.getByLabel("When pressed").selectOption("hold");
      const results = await new AxeBuilder({ page })
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
      expect(results.violations).toEqual([]);
    }
    await expect(page.locator(".schedule-notice")).toBeVisible();
    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeInViewport();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  });
}
