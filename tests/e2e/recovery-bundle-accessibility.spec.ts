import { expect, test } from "@playwright/test";
import { AxeBuilder } from "@axe-core/playwright";

for (const theme of ["light", "dark", "oled"]) {
  test(`bundle preview and recovery warning preserve ${theme} minimum-size accessibility`, async ({ page }) => {
    await page.setViewportSize({ width: 1040, height: 680 });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.addInitScript((selectedTheme) => {
      localStorage.setItem("auto-macro-clicker-theme", selectedTheme);
      localStorage.setItem("auto-macro-clicker-session-recovery", JSON.stringify({ version: 999, entries: [] }));
    }, theme);
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
    await expect(page.locator(".session-recovery [role=alert]")).toBeVisible();
    await page.getByText("Complete macro bundles", { exact: true }).click();
    const download = page.waitForEvent("download");
    await page.getByRole("button", { name: "Export selected complete bundle", exact: true }).click();
    const file = await (await download).path();
    await page.getByLabel("Preview complete macro bundle", { exact: true }).setInputFiles(file!);
    await expect(page.getByRole("button", { name: "Import selected as new copies", exact: true })).toBeEnabled();
    await expect(page.locator(".macro-bundle-panel")).toContainText("Conflicts:");
    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"]).analyze();
    expect(results.violations.map(({ id, nodes }) => ({ id, targets: nodes.map((node) => node.target) }))).toEqual([]);
    expect(await page.evaluate(() => ({
      document: document.documentElement.scrollWidth > innerWidth,
      panes: [".sidebar", ".main-panel", ".inspector"].filter((selector) => {
        const element = document.querySelector(selector);
        return element && element.scrollWidth > element.clientWidth + 1;
      }),
    }))).toEqual({ document: false, panes: [] });
    const importButton = page.getByRole("button", { name: "Import selected as new copies", exact: true });
    await importButton.scrollIntoViewIfNeeded();
    await importButton.focus();
    await expect(importButton).toBeFocused();
    const bounds = await importButton.boundingBox();
    expect(bounds!.x).toBeGreaterThanOrEqual(0);
    expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(1040);
    expect(bounds!.y + bounds!.height).toBeLessThanOrEqual(646);
    await expect(page.getByRole("button", { name: "Record", exact: true })).toBeInViewport();
    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeInViewport();
    expect(await page.evaluate(() => localStorage.getItem("auto-macro-clicker-session-recovery")))
      .toBe(JSON.stringify({ version: 999, entries: [] }));
  });
}
