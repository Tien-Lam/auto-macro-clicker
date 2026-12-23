import { expect, test, type Page } from "@playwright/test";
import type { MacroBundle, MacroBundleEntry } from "../../src/macro-bundle";
import type { MacroProfile } from "../../src/types";
import type { VisualPlan } from "../../src/visual-conditions";

function entry(id: string, name = id): MacroBundleEntry & { macro: MacroProfile } {
  return {
    entryId: id,
    macro: { schemaVersion: 1, id, name, target: { kind: "window", hwnd: 42, processId: 99, exeName: "editor.exe", exePath: "C:\\editor.exe", processStartedAt: "2026-01-01", title: "Editor" },
      trigger: { kind: "hotkey", combo: "Ctrl+Alt+P" }, playback: { repeatCount: 1, durationMs: null, initialDelayMs: 0, repeatDelayMs: 0, timingMode: "recorded", fixedStepDelayMs: 40 },
      steps: [0, 1].map((i) => ({ type: "wait", id: `${id}-${i}`, enabled: true, delayMs: 0, durationMs: 50 })), notes: "Bundled notes", createdAt: "2026-01-01T00:00:00Z", updatedAt: "2026-01-01T00:00:00Z" },
    // The form 1.1.0 exports.
    visualConditions: { schemaVersion: 1, key: { platform: "windows", macroId: id }, rules: [{ id: `${id}-guard`, beforeStepId: `${id}-0`, enabled: true,
      scope: { kind: "screen" }, reference: { width: 1, height: 1, rgbaBase64: "AQID/w==" }, thresholdPercent: 100,
      onMatch: { kind: "continue" }, onMismatch: { kind: "jump", stepId: `${id}-1` } }] } as unknown as VisualPlan, metadata: { tags: ["Work"], favorite: true },
  };
}

async function upload(page: Page, entries = [entry("bundle-first", "Bundle first"), entry("bundle-second", "Bundle second")]) {
  const bundle: MacroBundle = { format: "auto-macro-clicker-bundle", bundleVersion: 1, entries };
  await expect(page.getByLabel("Preview complete macro bundle")).toBeEnabled();
  await page.getByLabel("Preview complete macro bundle").setInputFiles({ name: "complete.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(bundle)) });
  await expect(page.locator(".macro-bundle-panel")).toHaveAttribute("open", "");
}

async function openBundles(page: Page) {
  const panel = page.locator(".macro-bundle-panel");
  // Hidden file inputs can be enabled: wait for hydration before clicking a
  // summary whose position moves when the selected library entry appears.
  await expect(panel.getByLabel("Preview complete macro bundle")).toBeEnabled();
  await panel.locator("summary").click();
  await expect(panel).toHaveAttribute("open", "");
}

test("previews selected entries, imports fresh manual identities and full guard attachments", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1");
  await expect(page.getByRole("button", { name: "Save", exact: true })).toBeEnabled();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.locator(".status-bar")).toContainText("Saved");
  await openBundles(page);
  await upload(page);
  const panel = page.locator(".macro-bundle-panel");
  await expect(panel.getByRole("button", { name: "Import selected as new copies" })).toBeEnabled();
  await panel.getByRole("checkbox", { name: /Bundle second —/ }).uncheck();
  await panel.getByRole("checkbox", { name: "Apply bundled tags and favorites on this device" }).check();
  const before = await page.evaluate(() => JSON.parse(sessionStorage.getItem("mockMacros")!));
  await panel.getByRole("button", { name: "Import selected as new copies" }).click();
  await expect(panel.getByRole("status")).toContainText("Imported 1 new Manual copy");
  const after = await page.evaluate(() => JSON.parse(sessionStorage.getItem("mockMacros") ?? "[]"));
  expect(after).toHaveLength(before.length + 1);
  const copy = after.find((macro: { name: string }) => macro.name === "Bundle first (imported)");
  expect(copy.id).not.toBe("bundle-first"); expect(copy.trigger).toEqual({ kind: "manual" });
  expect(copy.target.kind).toBe("window"); expect(copy.target.exePath).toBe(""); expect(copy.target.processStartedAt).toBe("");
  const saved = await page.evaluate((id) => JSON.parse(localStorage.getItem(`amc-visual:windows:${id}`)!), copy.id);
  expect(saved.key.macroId).toBe(copy.id); expect(saved.rules[0].reference.rgbaBase64).toBe("AQID/w==");
  expect(saved.rules[0].beforeStepId).toBe(copy.steps[0].id); expect(saved.rules[0].onMismatch.stepId).toBe(copy.steps[1].id);
  const metadata = await page.evaluate(() => JSON.parse(localStorage.getItem("amc-library-organization-v1")!));
  expect(metadata.entries[`active:${JSON.stringify(copy.id)}`]).toEqual({ favorite: true, tags: ["Work"] });
  expect(after.slice(1)).toEqual(before);
});

test("cancel and transaction failure never expose imported macros or guards", async ({ page }) => {
  await page.goto("/?mockPersistMacros=1&mockBundleImportFailure=1");
  await openBundles(page);
  await upload(page); const panel = page.locator(".macro-bundle-panel");
  await expect(panel.getByRole("button", { name: "Cancel bundle import" })).toBeEnabled();
  await panel.getByRole("button", { name: "Cancel bundle import" }).click();
  await expect(panel.getByRole("status")).toContainText("nothing imported");
  await expect(panel.getByRole("button", { name: "Import selected as new copies" })).toHaveCount(0);
  await upload(page);
  await panel.getByRole("button", { name: "Import selected as new copies" }).click();
  await expect(panel.getByRole("alert")).toContainText("no macros or guards were imported");
  await expect(page.locator(".macro-item")).toHaveCount(1);
  expect(await page.evaluate(() => Object.keys(localStorage).filter((key) => key.startsWith("amc-visual:")))).toEqual([]);
  await expect(panel.getByRole("button", { name: "Import selected as new copies" })).toBeEnabled();
});

test("rejects a future or malformed entry before preview and preserves the library", async ({ page }) => {
  await page.goto("/"); await openBundles(page);
  const invalid = entry("future"); invalid.macro.schemaVersion = 99;
  await upload(page, [entry("valid"), invalid]);
  await expect(page.locator(".macro-bundle-panel").getByRole("alert")).toContainText("Unsupported bundle macro schema version");
  await expect(page.getByRole("button", { name: "Import selected as new copies" })).toHaveCount(0);
  await expect(page.locator(".macro-item")).toHaveCount(1);
});

test("organization storage warning does not hide a successful macro and guard import", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("amc-library-organization-v1", '{"version":99,"entries":{}}'));
  await page.goto("/?mockPersistMacros=1"); await openBundles(page);
  await upload(page, [entry("bundle-first", "Bundle first")]);
  const panel = page.locator(".macro-bundle-panel");
  await panel.getByRole("checkbox", { name: "Apply bundled tags and favorites on this device" }).check();
  await panel.getByRole("button", { name: "Import selected as new copies" }).click();
  await expect(panel.getByRole("status")).toContainText("Imported 1 new Manual copy");
  await expect(panel.getByRole("alert")).toContainText("saved data will not be overwritten");
  expect(await page.evaluate(() => localStorage.getItem("amc-library-organization-v1"))).toBe('{"version":99,"entries":{}}');
  await expect(page.locator(".macro-item")).toHaveCount(2);
});

test("Windows bundle copies remain visible, read-only and fully exportable on Mac", async ({ page }) => {
  await page.goto("/?mockPlatform=macos&mockPersistMacros=1");
  await openBundles(page);
  await upload(page, [entry("windows-portable", "Portable Windows")]);
  const panel = page.locator(".macro-bundle-panel");
  await expect(panel).toContainText("inactive");
  await panel.getByRole("checkbox", { name: "Apply bundled tags and favorites on this device" }).check();
  await panel.getByRole("button", { name: "Import selected as new copies" }).click();
  const source = page.getByRole("button", { name: "Portable Windows (imported), inactive schema v1 windows macro", exact: true });
  await expect(source).toBeVisible(); await source.click();
  await expect(page.getByRole("heading", { name: "Portable Windows (imported)", exact: true })).toBeVisible();
  await expect(page.getByLabel("Read-only Windows timeline")).toContainText("Wait");
  await expect(page.getByRole("button", { name: "Run", exact: true })).toHaveCount(0);
  const download = page.waitForEvent("download");
  await panel.getByRole("button", { name: "Export selected complete bundle", exact: true }).click();
  const file = await (await download).path();
  await panel.getByLabel("Preview complete macro bundle").setInputFiles(file!);
  await expect(panel).toContainText("2 steps, 1 visual conditions, inactive");
  await page.reload();
  await expect(source).toBeVisible(); await source.click();
  await expect(page.getByRole("button", { name: "Export unchanged", exact: true })).toBeEnabled();
  expect(await page.evaluate(() => Object.keys(JSON.parse(localStorage.getItem("amc-library-organization-v1")!).entries))).toEqual([expect.stringMatching(/^inactive:/)]);
});

test("legacy foreign Windows inspection is canonical but unchanged export retains raw aliases", async ({ page }) => {
  await page.goto("/?mockPlatform=macos&mockForeignSchemaV1=1");
  await page.getByRole("button", { name: "Legacy Windows macro, inactive schema v1 windows macro", exact: true }).click();
  await expect(page.getByLabel("Read-only Windows timeline")).toContainText("123 ms");
  await expect(page.getByLabel("Read-only Windows profile")).toContainText("editor.exe");
  await expect(page.getByLabel("Read-only Windows timeline")).not.toContainText("undefined");
  await expect(page.getByRole("button", { name: "Export unchanged", exact: true })).toBeEnabled();
  const raw = await page.evaluate(async () => {
    const modulePath = "/src/ipc.mock.ts"; const mock = await import(modulePath);
    return mock.invoke("export_inactive_schema_v1", { storageKey: "mock-v1:legacy-windows" });
  });
  expect(JSON.parse(raw).steps[0]).toHaveProperty("duration_ms", 123);
  expect(JSON.parse(raw)).not.toHaveProperty("schemaVersion");
  await openBundles(page);
  const download = page.waitForEvent("download");
  await page.getByRole("button", { name: "Export selected complete bundle", exact: true }).click();
  await page.getByLabel("Preview complete macro bundle").setInputFiles((await (await download).path())!);
  await expect(page.getByRole("button", { name: "Import selected as new copies", exact: true })).toBeEnabled();
  await expect(page.locator(".macro-bundle-panel")).toContainText("1 steps");
});
