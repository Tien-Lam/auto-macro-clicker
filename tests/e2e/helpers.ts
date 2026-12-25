import { readFile } from "node:fs/promises";
import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page } from "@playwright/test";
import { createEmptyMacro } from "../../src/macro-utils";
import type { InputStep, MacroProfile, TargetSpec } from "../../src/types";
import type { VisualRule } from "../../src/visual-conditions";

export const THEMES = ["light", "dark", "oled"] as const;
export const MINIMUM_SIZE = { width: 1040, height: 680 };
export const NOTEPAD: Extract<TargetSpec, { kind: "window" }> = {
  kind: "window", hwnd: 1001, processId: 4242, exeName: "notepad.exe", exePath: "C:\\Windows\\System32\\notepad.exe",
  processStartedAt: "133700000000000001", title: "Untitled - Notepad",
};

export const wait = (id: string, durationMs = 500, delayMs = 0): InputStep => ({ type: "wait", id, enabled: true, delayMs, durationMs });
export const click = (id: string, x = 100, y = 200): InputStep => ({ type: "click", id, enabled: true, delayMs: 100, button: "left", clicks: 1, x, y });
export function macro(id: string, name: string, steps: InputStep[], change: Partial<MacroProfile> = {}): MacroProfile {
  return { ...createEmptyMacro(name), id, createdAt: "2026-01-01T00:00:00Z", updatedAt: "2026-01-01T00:00:00Z", steps, ...change };
}

/** Starts the app with these macros. The mock engine keeps them in the browser, also after a reload. */
export async function openWith(page: Page, macros: MacroProfile[], checks: Record<string, VisualRule[]> = {}, query = "") {
  await page.addInitScript(({ macros, checks }) => {
    if (sessionStorage.getItem("mockMacros")) return;
    sessionStorage.setItem("mockMacros", JSON.stringify(macros));
    for (const [macroId, rules] of Object.entries(checks)) {
      localStorage.setItem(`amc-visual:windows:${macroId}`, JSON.stringify({ schemaVersion: 2, key: { platform: "windows", macroId }, rules }));
    }
  }, { macros, checks });
  await open(page, `?mockPersistMacros=1${query}`);
}
export async function open(page: Page, query = "") {
  await page.goto(`/${query}`);
  await expect(page.locator(".app[data-ready]")).toBeVisible();
}
export async function openMacro(page: Page, name = "Demo text click") {
  await macroRow(page, name).click();
  await expect(page.getByLabel("Name of this macro")).toHaveValue(name);
}
export const macroRow = (page: Page, name: string) => page.getByRole("list", { name: "Macros" }).getByRole("button", { name: new RegExp(`^${name.replace(/[()]/g, "\\$&")}`) });

export const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
export const strip = (page: Page) => page.getByRole("region", { name: "What is happening now" });
export const side = (page: Page) => page.locator("#side");
export const toast = (page: Page) => page.locator(".toast");
/** The cards of the steps, without the cards of the checks. */
export const steps = (page: Page) => page.locator("#flow .card:not(.g)");
export const checks = (page: Page) => page.locator("#flow .card.g");
export const saved = (page: Page) => expect(page.locator(".status")).toHaveText("Saved as you change it");

export function invoke<T>(page: Page, command: string, args?: Record<string, unknown>): Promise<T> {
  return page.evaluate(async ({ command, args }) => {
    const modulePath = "/src/ipc.ts";
    const ipc = await import(modulePath) as typeof import("../../src/ipc");
    return ipc.invoke(command, args);
  }, { command, args }) as Promise<T>;
}
/** The macros as the engine has them, which is what survives when the app closes. */
export const storedMacros = (page: Page) => invoke<MacroProfile[]>(page, "list_macros");
export const storedMacro = async (page: Page, name: string) => (await storedMacros(page)).find((item) => item.name === name)!;
export async function storedChecks(page: Page, macroId: string): Promise<VisualRule[]> {
  return (await invoke<{ rules: VisualRule[] }>(page, "get_visual_conditions", { key: { platform: "windows", macroId } })).rules;
}

export async function download(page: Page, action: () => Promise<void>) {
  const pending = page.waitForEvent("download");
  await action();
  const file = await pending;
  return { name: file.suggestedFilename(), raw: await readFile((await file.path())!, "utf8") };
}
export async function chooseFile(page: Page, name: string, content: string) {
  if (!await page.getByRole("dialog").isVisible()) await button(page, "Import a file").click();
  await page.locator("input[type=file]").setInputFiles({ name, mimeType: "application/json", buffer: Buffer.from(content) });
}

export async function expectAccessible(page: Page, state: string) {
  // A fade would be measured halfway.
  await page.evaluate(() => Promise.all(document.getAnimations().filter((animation) => animation.effect?.getComputedTiming().endTime !== Infinity).map((animation) => animation.finished.catch(() => {}))));
  const { violations } = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"]).analyze();
  expect(violations.map(({ id, help, nodes }) => ({ id, help, nodes: nodes.map(({ target, failureSummary }) => `${target.join(" ")}: ${failureSummary}`) })), `${state} must pass the automated WCAG 2.2 AA rules`).toEqual([]);
}
/** Nothing is wider than its place, and every button of the fixed parts is inside the window. */
export async function expectFits(page: Page, state: string) {
  const problems = await page.evaluate(() => {
    const found: string[] = [];
    if (document.documentElement.scrollWidth > window.innerWidth) found.push("the page scrolls sideways");
    for (const area of document.querySelectorAll<HTMLElement>(".page, #flow, #side, .dlg, .bar, .top, .mh, .ctl")) {
      if (area.scrollWidth > area.clientWidth + 1) found.push(`${area.id || area.className} scrolls sideways`);
    }
    for (const control of document.querySelectorAll<HTMLElement>(".top button, .mh button, .ctl button, .ctl input, .bar button, .dlg .dh button")) {
      const box = control.getBoundingClientRect();
      if (box.left < 0 || box.top < 0 || box.right > window.innerWidth + 1 || box.bottom > window.innerHeight + 1) found.push(`${control.textContent || control.getAttribute("aria-label")} is outside the window`);
    }
    return found;
  });
  expect(problems, state).toEqual([]);
}
