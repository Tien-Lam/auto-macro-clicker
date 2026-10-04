import { expect, test } from "@playwright/test";
import { AxeBuilder } from "@axe-core/playwright";

for (const theme of ["light", "dark", "oled"]) {
  test(`editing features preserve minimum workbench layout and ${theme} accessibility`, async ({ page }) => {
    await page.setViewportSize({ width: 1040, height: 680 });
    await page.addInitScript((selectedTheme) => localStorage.setItem("auto-macro-clicker-theme", selectedTheme), theme);
    await page.goto("/");
    await page.getByRole("heading", { name: "Demo text click" }).waitFor();
    await page.getByRole("button", { name: "Toggle visible step selection" }).click();
    await page.getByRole("button", { name: "Bulk timing", exact: true }).click();
    await page.getByText(/^Pre-run diagnostics/).click();
    await page.getByLabel("Tags", { exact: true }).fill("Work, Games");
    await page.getByRole("button", { name: "Apply tags" }).click();
    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"]).analyze();
    expect(results.violations.map(({ id, nodes }) => ({ id, targets: nodes.map((node) => node.target) }))).toEqual([]);
    const overflow = await page.evaluate(() => ({
      document: document.documentElement.scrollWidth > innerWidth,
      containers: [".sidebar", ".main-panel", ".inspector"].filter((selector) => {
        const element = document.querySelector(selector);
        return element && element.scrollWidth > element.clientWidth + 1;
      }),
    }));
    expect(overflow).toEqual({ document: false, containers: [] });
    expect(await page.locator(".timeline").evaluate((element) => element.clientHeight)).toBeGreaterThan(100);
    for (const name of ["Record", "Run", "Stop playback", "Undo timeline edit", "Bulk timing"]) {
      const button = name === "Stop playback" ? page.getByTitle(name) : page.getByRole("button", { name, exact: true });
      await button.scrollIntoViewIfNeeded();
      await expect(button).toBeVisible();
      const bounds = await button.boundingBox();
      expect(bounds).not.toBeNull();
      expect(bounds!.x).toBeGreaterThanOrEqual(0);
      expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(1040);
      expect(bounds!.y + bounds!.height).toBeLessThanOrEqual(680);
    }
    const apply = page.getByRole("button", { name: "Apply timing", exact: true });
    await apply.scrollIntoViewIfNeeded();
    const applyBounds = await apply.boundingBox();
    expect(applyBounds!.y + applyBounds!.height).toBeLessThanOrEqual(646);
    await expect(page.getByRole("button", { name: "Record", exact: true })).toBeInViewport();
    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeInViewport();
    if (theme === "light") await page.screenshot({ path: "test-results/editor-features-minimum.png" });
  });
}
