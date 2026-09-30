import { expect, test } from "@playwright/test";
import { AxeBuilder } from "@axe-core/playwright";
import { readFile } from "node:fs/promises";

test("captures and edits a condition, saves separately, and previews a positive match", async ({ page }) => {
  await page.goto("/"); await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.getByRole("button", { name: "Capture new condition" }).click();
  await expect(page.getByAltText("Captured visual reference")).toBeVisible();
  await page.getByLabel("Search scope").selectOption("screen");
  await page.getByRole("combobox", { name: "On mismatch", exact: true }).selectOption("jump");
  await page.getByRole("button", { name: "Save conditions" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Visual conditions saved" })).toBeVisible();
  await page.getByRole("button", { name: "Test current screen" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Match found (100.0%). No input sent" })).toBeVisible();
  const saved = await page.evaluate(() => Object.entries(localStorage).find(([key]) => key.startsWith("amc-visual:"))?.[1]);
  expect(JSON.parse(saved!).rules[0].onMismatch.kind).toBe("jump");
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
  expect(results.violations).toEqual([]);
});
test("distinguishes a below-threshold mismatch from capture failure", async ({ page }) => {
  await page.goto("/?mockVisualMismatch=1"); await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.getByRole("button", { name: "Capture new condition" }).click();
  await page.getByRole("button", { name: "Test current screen" }).click();
  await expect(page.getByRole("status").filter({ hasText: "No match at this threshold" })).toBeVisible();
  await page.getByLabel("Minimum similarity (%)").fill("80");
  await page.getByRole("button", { name: "Test current screen" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Match found (80.0%)" })).toBeVisible();
});
test("capture errors do not become mismatch results", async ({ page }) => {
  await page.goto("/?mockScreenCaptureFailure=1"); await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.getByRole("button", { name: "Capture new condition" }).click();
  await page.getByRole("button", { name: "Test current screen" }).click();
  await expect(page.getByRole("alert").filter({ hasText: "no condition outcome was taken" })).toBeVisible();
  await expect(page.getByText("No match at this threshold. No input sent.")).toHaveCount(0);
});
test("imports changed step IDs as a repair draft and saves only after explicit retargeting", async ({ page }) => {
  await page.goto("/");await page.getByText("Visual conditions (0)",{exact:true}).click();
  await page.getByRole("button",{name:"Capture new condition"}).click();
  const pending=page.waitForEvent("download");await page.getByRole("button",{name:"Export conditions"}).click();
  const path=await(await pending).path();const bundle=JSON.parse(await readFile(path!,"utf8"));
  bundle.key.macroId="source-macro";bundle.rules[0].beforeStepId="source-step";bundle.rules[0].onMismatch={kind:"jump",stepId:"source-destination"};
  await page.getByLabel("Import condition bundle").setInputFiles({name:"conditions.json",mimeType:"application/json",buffer:Buffer.from(JSON.stringify(bundle))});
  await expect(page.getByRole("button",{name:"Save conditions"})).toBeDisabled();
  await expect(page.getByRole("alert").filter({hasText:"missing or disabled step"})).toBeVisible();
  await page.getByRole("combobox",{name:"Before action",exact:true}).selectOption({label:"Step 1"});
  await page.getByRole("combobox",{name:"On mismatch branch destination",exact:true}).selectOption({label:"Step 2"});
  await page.getByRole("button",{name:"Save conditions"}).click();
  await expect(page.getByRole("status").filter({hasText:"Visual conditions saved"})).toBeVisible();
});
test("shows explicit Mac screen permission remediation without requesting it on load",async({page})=>{
  await page.goto("/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1&mockScreenCaptureDenied=1");
  await page.getByRole("button",{name:"MacBook editing macro, inactive schema v2 macos macro"}).click();
  await page.getByText("Visual conditions (0)",{exact:true}).click();
  await expect(page.getByText("Screen Recording access is not granted.",{exact:false})).toHaveCount(0);
  await page.getByRole("button",{name:"Request screen-capture permission"}).click();
  await expect(page.getByRole("status").filter({hasText:"Screen Recording access is not granted"})).toBeVisible();
  await page.getByRole("button",{name:"Capture new condition"}).click();
  await expect(page.getByRole("alert").filter({hasText:"Screen Recording permission is required"})).toBeVisible();
});
