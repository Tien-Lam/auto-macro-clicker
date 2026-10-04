import { AxeBuilder } from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

const WCAG_22_AA_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

async function assertNoAutomatedWcagViolations(page: Page, state: string) {
  const results = await new AxeBuilder({ page }).withTags(WCAG_22_AA_TAGS).analyze();
  const violations = results.violations.map((violation) => ({
    id: violation.id,
    impact: violation.impact,
    help: violation.help,
    nodes: violation.nodes.map((node) => ({
      targets: node.target.map(String),
      summary: node.failureSummary,
    })),
  }));
  expect(violations, `${state} must pass the automated WCAG 2.2 AA ruleset`).toEqual([]);
}

async function openAddStep(page: Page, location: string) {
  await page.getByRole("button", { name: `Place insertion cursor ${location}` }).click();
  await page.getByRole("button", { name: `Add step ${location}` }).click();
}

async function auditDarkFormControlContrast(page: Page) {
  return page.evaluate(() => {
    const channels = (color: string) =>
      (color.match(/[\d.]+/g) ?? []).slice(0, 3).map(Number) as [number, number, number];
    const luminance = (color: string) => {
      const values = channels(color).map((value) => {
        const normalized = value / 255;
        return normalized <= 0.03928
          ? normalized / 12.92
          : ((normalized + 0.055) / 1.055) ** 2.4;
      });
      return 0.2126 * values[0] + 0.7152 * values[1] + 0.0722 * values[2];
    };
    const contrast = (foreground: string, background: string) => {
      const first = luminance(foreground);
      const second = luminance(background);
      return (Math.max(first, second) + 0.05) / (Math.min(first, second) + 0.05);
    };
    const effectiveBackground = (element: Element) => {
      let current: Element | null = element;
      while (current) {
        const color = getComputedStyle(current).backgroundColor;
        const values = color.match(/[\d.]+/g)?.map(Number) ?? [];
        if (values.length === 3 || (values.length >= 4 && values[3] > 0)) return color;
        current = current.parentElement;
      }
      return getComputedStyle(document.documentElement).backgroundColor;
    };

    const selects = Array.from(document.querySelectorAll("select")).map((select) => {
      const style = getComputedStyle(select);
      return {
        colorScheme: style.colorScheme,
        contrast: contrast(style.color, effectiveBackground(select)),
        options: Array.from(select.options).map((option) => {
          const optionStyle = getComputedStyle(option);
          return {
            background: optionStyle.backgroundColor,
            colorScheme: optionStyle.colorScheme,
            contrast: contrast(optionStyle.color, optionStyle.backgroundColor),
          };
        }),
      };
    });

    const formControlFailures = Array.from(document.querySelectorAll("input, select, textarea"))
      .filter((element): element is HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement => {
        if (!(element instanceof HTMLElement) || element.offsetParent === null) return false;
        return !(element instanceof HTMLInputElement && ["checkbox", "file"].includes(element.type));
      })
      .flatMap((element) => {
        const style = getComputedStyle(element);
        const ratio = contrast(style.color, effectiveBackground(element));
        return ratio >= 4.5 ? [] : [{ tag: element.tagName, ratio, color: style.color }];
      });

    return { selects, formControlFailures };
  });
}

test.describe("WCAG 2.2 AA accessibility gate", () => {
  test.beforeEach(async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
  });

  test("audits the default workspace in light, dark, and OLED themes", async ({ page }) => {
    await page.goto("/");
    await page.getByRole("heading", { name: "Demo text click" }).waitFor();
    await assertNoAutomatedWcagViolations(page, "default light workspace");

    await page.getByRole("button", { name: "Use dark theme" }).click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
    await page.waitForTimeout(200);
    await assertNoAutomatedWcagViolations(page, "default dark workspace");

    await page.getByRole("button", { name: "Use OLED theme" }).click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "oled");
    await page.waitForTimeout(200);
    await assertNoAutomatedWcagViolations(page, "default OLED workspace");
  });

  test("audits dialogs and every native dropdown variant in OLED mode", async ({ page }) => {
    await page.goto("/");
    await page.getByRole("button", { name: "Use dark theme" }).click();
    await page.getByRole("button", { name: "Use OLED theme" }).click();
    await page.getByRole("button", { name: "Gamepad" }).click();
    await openAddStep(page, "before step 1");
    await page.getByLabel("Step type").selectOption("mouseDown");

    await assertNoAutomatedWcagViolations(page, "OLED add-step dialog and configured inspector");
    const audit = await auditDarkFormControlContrast(page);

    expect(audit.selects.length).toBeGreaterThanOrEqual(5);
    expect(audit.selects.every((select) => select.colorScheme === "dark" && select.contrast >= 4.5)).toBe(true);
    expect(
      audit.selects.every((select) =>
        select.options.every((option) =>
          option.colorScheme === "dark" &&
          option.contrast >= 4.5 &&
          option.background !== "rgb(255, 255, 255)"
        )
      ),
    ).toBe(true);
    expect(audit.formControlFailures).toEqual([]);
  });

  test("audits selected-window policy guidance at the minimum Windows layout in every theme", async ({ page }) => {
    await page.setViewportSize({ width: 1040, height: 680 });
    await page.goto("/");
    await page.getByRole("combobox", { name: "Target window" }).selectOption("1001");
    await expect(page.locator("#target-playback-policy")).toBeVisible();
    await assertNoAutomatedWcagViolations(page, "selected-window light guidance");
    await page.getByRole("button", { name: "Use dark theme" }).click();
    await assertNoAutomatedWcagViolations(page, "selected-window dark guidance");
    await page.getByRole("button", { name: "Use OLED theme" }).click();
    await assertNoAutomatedWcagViolations(page, "selected-window OLED guidance");
  });

  test("audits empty, recording, and error presentation states", async ({ page }) => {
    // Keep creation asynchronous so the audit cannot accidentally measure the
    // previous macro or straddle the shared save lock's disabled/enabled states.
    await page.goto("/?mockProfileMutationDelayMs=750");
    await page.getByTitle("Create macro").click();
    await expect(page.getByRole("heading", { name: "Macro 2", exact: true })).toBeVisible();
    await expect(page.getByLabel("Name", { exact: true })).toHaveValue("Macro 2");
    await expect(page.getByLabel("Name", { exact: true })).toBeEnabled();
    await expect(page.locator(".timeline-empty")).toContainText("add the first step");
    await assertNoAutomatedWcagViolations(page, "empty macro workspace");

    await page.getByRole("button", { name: "Record", exact: true }).click();
    await expect(page.getByRole("button", { name: "Stop Rec", exact: true })).toBeEnabled();
    await expect(page.getByRole("button", { name: "Discard", exact: true })).toBeEnabled();
    await assertNoAutomatedWcagViolations(page, "active recording workspace");
    await page.getByRole("button", { name: "Discard", exact: true }).click();

    await page.goto("/?mockHotkeyRegistrationFailure=1");
    await page.getByRole("alert").waitFor();
    await assertNoAutomatedWcagViolations(page, "persistent error presentation");

    await page.goto("/?mockSchemaV2Upgrade=1");
    await page.getByRole("region", { name: "Schema v2 recovery" }).waitFor();
    await assertNoAutomatedWcagViolations(page, "schema v2 recovery presentation");

    await page.goto("/?mockForeignSchemaV2=1");
    await page.getByRole("button", {
      name: "MacBook editing macro, inactive schema v2 macos macro",
    }).click();
    await page.getByRole("heading", { name: "MacBook editing macro" }).waitFor();
    await assertNoAutomatedWcagViolations(page, "inactive schema v2 presentation");
  });

  test("audits permission, target recovery, playback, and cleanup recovery states", async ({
    page,
  }) => {
    await page.goto(
      "/?mockPlatform=macos&mockRecordingNotGranted=1&mockInputPostingNotGranted=1&mockTargetControlNotGranted=1&mockCapabilityRequestDelayMs=750",
    );
    await page.getByRole("button", { name: "Record", exact: true }).click();
    await page.locator(".native-state.requestPending").waitFor();
    await assertNoAutomatedWcagViolations(page, "permission request-pending state");
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await page.getByRole("button", { name: "Open Input Monitoring settings" }).waitFor();
    await assertNoAutomatedWcagViolations(page, "permission remediation state");

    await page.goto(
      "/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1&mockTargetControlNotGranted=1&mockCapabilityRequestDelayMs=500",
    );
    await page.getByRole("button", {
      name: "MacBook editing macro, inactive schema v2 macos macro",
    }).click();
    await page.getByRole("button", { name: "Request Target control access" }).click();
    await page.locator(".native-state.requestPending").waitFor();
    await assertNoAutomatedWcagViolations(page, "inactive Mac first-run permission state");
    await page.getByRole("button", { name: "Open Accessibility settings" }).waitFor();
    await assertNoAutomatedWcagViolations(page, "inactive Mac settings remediation state");

    await page.goto(
      "/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1&mockTargetSelectionFailure=staleTarget",
    );
    await page.getByRole("button", {
      name: "MacBook editing macro, inactive schema v2 macos macro",
    }).click();
    const target = page.getByRole("combobox", { name: "Mac target window" });
    const value = await target.locator("option", { hasText: "Editor · Window 1" }).getAttribute("value");
    await target.selectOption(value!);
    await page.getByRole("alert").waitFor();
    await assertNoAutomatedWcagViolations(page, "typed stale-target recovery state");

    await page.goto("/");
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(page.locator(".status-bar")).toContainText("Playback: running");
    await assertNoAutomatedWcagViolations(page, "active playback state");

    await page.goto("/?mockPlatform=macos&mockCleanupUnverified=1");
    await page.getByRole("button", { name: "Retry native status" }).waitFor();
    await assertNoAutomatedWcagViolations(page, "cleanup-unverified recovery state");
  });
});
