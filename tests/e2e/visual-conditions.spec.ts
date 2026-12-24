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

test("retains unsaved condition edits across macro selection without implicitly saving", async ({ page }) => {
  await page.goto("/");
  await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.getByRole("button", { name: "Capture new condition" }).click();
  await expect(page.getByAltText("Captured visual reference")).toBeVisible();
  await page.getByLabel("Minimum similarity (%)").fill("83");
  await page.getByRole("combobox", { name: "On mismatch", exact: true }).selectOption("skip");
  await page.getByRole("button", { name: "Create macro", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Macro 2", exact: true })).toBeVisible();
  await expect(page.getByText("Visual conditions (0)", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: /Demo text click/ }).click();
  await expect(page.getByRole("heading", { name: "Demo text click", exact: true })).toBeVisible();
  await expect(page.getByText("Visual conditions (1)", { exact: true })).toBeVisible();
  await expect(page.getByAltText("Captured visual reference")).toBeVisible();
  await expect(page.getByLabel("Minimum similarity (%)")).toHaveValue("83");
  await expect(page.getByRole("combobox", { name: "On mismatch", exact: true })).toHaveValue("skip");
  await expect(page.getByRole("button", { name: "Save conditions" })).toBeEnabled();
  expect(await page.evaluate(() => Object.keys(localStorage).filter((key) => key.startsWith("amc-visual:")))).toEqual([]);
});

test("retains a Mac condition draft when its platform workspace unmounts", async ({ page }) => {
  await page.goto("/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1");
  const macMacro = page.getByRole("button", { name: "MacBook editing macro, inactive schema v2 macos macro" });
  await macMacro.click();
  await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.getByRole("button", { name: "Capture new condition" }).click();
  await expect(page.getByAltText("Captured visual reference")).toBeVisible();
  await page.getByLabel("Minimum similarity (%)").fill("84");
  await page.getByRole("button", { name: /Demo text click/ }).click();
  await expect(page.getByText("Visual conditions (0)", { exact: true })).toBeVisible();
  await macMacro.click();
  await page.getByText("Visual conditions (1)", { exact: true }).click();
  await expect(page.getByAltText("Captured visual reference")).toBeVisible();
  await expect(page.getByLabel("Minimum similarity (%)")).toHaveValue("84");
  await expect(page.getByRole("button", { name: "Save conditions" })).toBeEnabled();
});

test("a pending capture finishes in its originating draft after switching macros", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Create macro", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Macro 2", exact: true })).toBeVisible();
  await expect(page.getByText("Visual conditions (0)", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: /Demo text click/ }).click();
  await expect(page.getByRole("heading", { name: "Demo text click", exact: true })).toBeVisible();
  await page.getByText("Visual conditions (0)", { exact: true }).click();
  // Route IPC back to the browser mock, holding only this capture command.
  await page.evaluate(async () => {
    const modulePath = "/src/ipc.mock.ts";
    const mock = await import(modulePath);
    const testWindow = window as Window & {
      releaseVisualCommand?: () => void;
      __TAURI_INTERNALS__?: { invoke: (command: string, args?: Record<string, unknown>) => Promise<unknown> };
    };
    testWindow.__TAURI_INTERNALS__ = { invoke: async (command, args) => {
      if (command === "capture_visual_reference") {
        await new Promise<void>((resolve) => { testWindow.releaseVisualCommand = resolve; });
      }
      return mock.invoke(command, args);
    } };
  });
  await page.getByRole("button", { name: "Capture new condition" }).click();
  await expect.poll(() => page.evaluate(() => typeof (window as Window & { releaseVisualCommand?: () => void }).releaseVisualCommand)).toBe("function");
  await expect(page.locator(".visual-conditions").getByRole("status")).toHaveText("Working…");
  await page.getByRole("button", { name: /Macro 2/ }).click();
  await expect(page.getByRole("heading", { name: "Macro 2", exact: true })).toBeVisible();
  await expect(page.getByText("Visual conditions (0)", { exact: true })).toBeVisible();
  await page.evaluate(() => (window as Window & { releaseVisualCommand?: () => void }).releaseVisualCommand?.());
  await page.getByRole("button", { name: /Demo text click/ }).click();
  await expect(page.getByRole("heading", { name: "Demo text click", exact: true })).toBeVisible();
  await expect(page.getByText("Visual conditions (1)", { exact: true })).toBeVisible();
  await expect(page.getByAltText("Captured visual reference")).toBeVisible();
  await expect(page.getByRole("button", { name: "Save conditions" })).toBeEnabled();
  await page.getByRole("button", { name: /Macro 2/ }).click();
  await expect(page.getByText("Visual conditions (0)", { exact: true })).toBeVisible();
});

test("a pending bundle import remains an unsaved repair draft on its source macro", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Create macro", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Macro 2", exact: true })).toBeVisible();
  await expect(page.getByText("Visual conditions (0)", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: /Demo text click/ }).click();
  await expect(page.getByRole("heading", { name: "Demo text click", exact: true })).toBeVisible();
  await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.evaluate(() => {
    const testWindow = window as Window & { releaseVisualImport?: () => Promise<void> };
    const original = File.prototype.text;
    File.prototype.text = function () {
      const file = this;
      File.prototype.text = original;
      return new Promise<string>((resolve, reject) => {
        testWindow.releaseVisualImport = async () => {
          try { resolve(await original.call(file)); } catch (error) { reject(error); }
        };
      });
    };
  });
  const bundle = { schemaVersion: 1, key: { platform: "windows", macroId: "source-macro" }, rules: [{
    id: "imported-condition", beforeStepId: "source-step", enabled: true,
    scope: { kind: "screen" }, reference: { width: 1, height: 1, rgbaBase64: "ZGRk/w==" },
    thresholdPercent: 86, onMatch: { kind: "continue" }, onMismatch: { kind: "stop" },
  }] };
  await expect(page.getByLabel("Import condition bundle")).toBeEnabled();
  await page.getByLabel("Import condition bundle").setInputFiles({ name: "conditions.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(bundle)) });
  await expect.poll(() => page.evaluate(() => typeof (window as Window & { releaseVisualImport?: () => Promise<void> }).releaseVisualImport)).toBe("function");
  await expect(page.locator(".visual-conditions").getByRole("status")).toHaveText("Working…");
  await page.getByRole("button", { name: /Macro 2/ }).click();
  await expect(page.getByRole("heading", { name: "Macro 2", exact: true })).toBeVisible();
  await expect(page.getByText("Visual conditions (0)", { exact: true })).toBeVisible();
  await page.evaluate(() => (window as Window & { releaseVisualImport?: () => Promise<void> }).releaseVisualImport?.());
  await page.getByRole("button", { name: /Demo text click/ }).click();
  await expect(page.getByRole("heading", { name: "Demo text click", exact: true })).toBeVisible();
  await expect(page.getByText("Visual conditions (1)", { exact: true })).toBeVisible();
  await expect(page.getByLabel("Minimum similarity (%)")).toHaveValue("86");
  await expect(page.getByRole("alert").filter({ hasText: "missing or disabled step" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Save conditions" })).toBeDisabled();
  expect(await page.evaluate(() => Object.keys(localStorage).filter((key) => key.startsWith("amc-visual:")))).toEqual([]);
});

test("adds a random chance condition without capturing the screen", async ({ page }) => {
  await page.goto("/?mockScreenCaptureFailure=1"); await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.getByLabel("New condition checks").selectOption("chance");
  await expect(page.getByRole("button", { name: "Capture new condition" })).toHaveCount(0);
  await page.getByRole("button", { name: "Add condition", exact: true }).click();
  await expect(page.getByText("Visual conditions (1)", { exact: true })).toBeVisible();
  await page.getByLabel("Chance of a match (%)").fill("60");
  await page.getByRole("button", { name: "Try once" }).click();
  await expect(page.getByRole("status").filter({ hasText: "This try matched. No input sent." })).toBeVisible();
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
  expect(results.violations).toEqual([]);
  await page.getByRole("button", { name: "Save conditions" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Visual conditions saved" })).toBeVisible();
  const saved = await page.evaluate(() => Object.entries(localStorage).find(([key]) => key.startsWith("amc-visual:"))?.[1]);
  expect(JSON.parse(saved!)).toMatchObject({ schemaVersion: 2, rules: [{ detector: { kind: "chance", percent: 60 } }] });
  await page.getByRole("button", { name: "Remove condition" }).click();
  await page.getByLabel("Import condition bundle").setInputFiles({ name: "conditions.json", mimeType: "application/json", buffer: Buffer.from(saved!) });
  await expect(page.getByLabel("Chance of a match (%)")).toHaveValue("60");
});

test("checks a color at a point or in an area and shows the color that was read", async ({ page }) => {
  await page.goto("/"); await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.getByLabel("New condition checks").selectOption("pixel");
  await page.getByLabel("Capture X").fill("-20"); await page.getByLabel("Capture Y").fill("30");
  await page.getByRole("button", { name: "Add condition", exact: true }).click();
  await expect(page.getByText("Point: -20, 30")).toBeVisible();
  const test = page.getByRole("button", { name: "Test current screen" });
  await test.click();
  await expect(page.getByRole("status").filter({ hasText: "Color not found. Read: #646464. No input sent." })).toBeVisible();
  await page.getByLabel(/^Color \(#/).fill("#606060");
  await test.click();
  await expect(page.getByRole("status").filter({ hasText: "Color found at -20, 30. Read: #646464. No input sent." })).toBeVisible();
  await page.getByLabel("Look for the color").selectOption("region");
  await expect(page.getByText("Area: -20, 30, 64 × 64")).toBeVisible();
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
  expect(results.violations).toEqual([]);
  await page.getByRole("button", { name: "Save conditions" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Visual conditions saved" })).toBeVisible();
  const saved = await page.evaluate(() => Object.entries(localStorage).find(([key]) => key.startsWith("amc-visual:"))?.[1]);
  expect(JSON.parse(saved!).rules[0].detector).toEqual({ kind: "pixel", scope: { kind: "region", rect: { x: -20, y: 30, width: 64, height: 64 } }, color: "#606060", tolerance: 10 });
});

test("reads how full a bar is and never reports an unreadable bar as a mismatch", async ({ page }) => {
  await page.goto("/"); await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.getByLabel("New condition checks").selectOption("bar");
  await page.getByRole("button", { name: "Add condition", exact: true }).click();
  const test = page.getByRole("button", { name: "Test current screen" });
  await test.click();
  await expect(page.getByRole("status").filter({ hasText: "Could not tell: the bar could not be measured" })).toBeVisible();
  await expect(page.getByText("The bar is not at this level", { exact: false })).toHaveCount(0);
  const checkEmpty = page.getByLabel("Also check the empty color");
  await checkEmpty.check(); await page.getByLabel(/^Empty color/).fill("#646464");
  await test.click();
  await expect(page.getByRole("status").filter({ hasText: "The bar is not at this level. Read: 0%." })).toBeVisible();
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
  expect(results.violations).toEqual([]);
  await checkEmpty.uncheck(); await page.getByLabel(/^Filled color/).fill("#646464");
  await page.getByLabel("Match when the bar is").selectOption("atMost"); await page.getByLabel("Bar level (%)").fill("100");
  await test.click();
  await expect(page.getByRole("status").filter({ hasText: "The bar is at this level. Read: 100%." })).toBeVisible();
  await page.getByRole("button", { name: "Save conditions" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Visual conditions saved" })).toBeVisible();
  const saved = await page.evaluate(() => Object.entries(localStorage).find(([key]) => key.startsWith("amc-visual:"))?.[1]);
  expect(JSON.parse(saved!).rules[0].detector).toEqual({ kind: "bar", scope: { kind: "region", rect: { x: 0, y: 0, width: 64, height: 64 } }, direction: "right", color: "#646464", tolerance: 30, comparison: "atMost", percent: 100 });
});

test("looks for words on the screen and never saves an unusable entry", async ({ page }) => {
  await page.goto("/"); await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.getByLabel("New condition checks").selectOption("text");
  await page.getByLabel("Capture X").fill("-20"); await page.getByLabel("Capture Y").fill("30");
  await page.getByRole("button", { name: "Add condition", exact: true }).click();
  await expect(page.getByText("Area: -20, 30, 64 × 64")).toBeVisible();
  const test = page.getByRole("button", { name: "Test current screen" });
  await test.click();
  await expect(page.getByRole("status").filter({ hasText: "Words not found. Read: Bag full 73 / 100. No input sent." })).toBeVisible();
  const words = page.getByLabel("Words", { exact: true });
  await words.fill("bag FULL");
  await test.click();
  await expect(page.getByRole("status").filter({ hasText: "Words found. Read: Bag full 73 / 100. No input sent." })).toBeVisible();
  await words.fill("");
  await expect(page.getByText("Enter the words to look for, in one line of up to 200 English letters, digits and common symbols.")).toBeVisible();
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
  expect(results.violations).toEqual([]);
  await page.getByRole("button", { name: "Save conditions" }).click();
  await expect(page.getByRole("alert").filter({ hasText: "Correct the marked entry first" })).toBeVisible();
  await words.fill("bag FULL");
  await page.getByLabel("Capture X").fill("500");
  await expect(page.getByText("this condition does not use it yet")).toBeVisible();
  await page.getByLabel("Look for the words").selectOption("window");
  await page.getByRole("button", { name: "Save conditions" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Visual conditions saved" })).toBeVisible();
  const saved = await page.evaluate(() => Object.entries(localStorage).find(([key]) => key.startsWith("amc-visual:"))?.[1]);
  expect(JSON.parse(saved!).rules[0].detector).toEqual({ kind: "text", scope: { kind: "window" }, text: "bag FULL", wholeWords: true });
});

test("compares a number on the screen and never reports an unclear one as a mismatch", async ({ page }) => {
  await page.goto("/"); await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.getByLabel("New condition checks").selectOption("number");
  await page.getByRole("button", { name: "Add condition", exact: true }).click();
  const test = page.getByRole("button", { name: "Test current screen" });
  await test.click();
  await expect(page.getByRole("status").filter({ hasText: "Could not tell: the area shows 2 numbers" })).toBeVisible();
  await page.getByLabel("Number to use").selectOption("position");
  await test.click();
  await expect(page.getByRole("status").filter({ hasText: "The number matches. Read: 73. No input sent." })).toBeVisible();
  await page.getByLabel("Match when the number is").selectOption("below");
  const value = page.getByLabel("Compare with");
  await value.press("ControlOrMeta+a"); await value.pressSequentially("-");
  await expect(page.getByText("Enter a number such as 50 or -2.5, with up to 15 digits and no thousands separators.")).toBeVisible();
  // A part of an entry that cannot be used is never kept or saved.
  await value.fill(""); await value.pressSequentially("1,000");
  await page.getByRole("button", { name: "Save conditions" }).click();
  await expect(page.getByRole("alert").filter({ hasText: "Correct the marked entry first" })).toBeVisible();
  await expect(value).toHaveValue("1,000");
  await test.click();
  await expect(page.getByRole("alert").filter({ hasText: "Correct the marked entry first" })).toBeVisible();
  expect(await page.evaluate(() => Object.keys(localStorage).filter((key) => key.startsWith("amc-visual:")))).toEqual([]);
  await value.fill(""); await value.pressSequentially("-2.5");
  await test.click();
  await expect(page.getByRole("status").filter({ hasText: "The number does not match. Read: 73. No input sent." })).toBeVisible();
  await expect(value).toHaveValue("-2.5");
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
  expect(results.violations).toEqual([]);
  await page.getByRole("button", { name: "Save conditions" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Visual conditions saved" })).toBeVisible();
  const saved = await page.evaluate(() => Object.entries(localStorage).find(([key]) => key.startsWith("amc-visual:"))?.[1]);
  expect(JSON.parse(saved!).rules[0].detector).toEqual({ kind: "number", scope: { kind: "region", rect: { x: 0, y: 0, width: 64, height: 64 } }, position: 1, decimalMark: "point", comparison: "below", value: -2.5 });
});

test("an import replaces an unusable entry and is not overwritten by it", async ({ page }) => {
  await page.goto("/"); await page.getByText("Visual conditions (0)", { exact: true }).click();
  await page.getByLabel("New condition checks").selectOption("number");
  await page.getByRole("button", { name: "Add condition", exact: true }).click();
  await page.getByRole("button", { name: "Save conditions" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Visual conditions saved" })).toBeVisible();
  const read = () => page.evaluate(() => Object.entries(localStorage).find(([key]) => key.startsWith("amc-visual:"))![1]);
  const plan = JSON.parse(await read()); plan.rules[0].detector.value = 777;
  const value = page.getByLabel("Compare with");
  await value.fill("1,000");
  await page.getByLabel("Import condition bundle").setInputFiles({ name: "conditions.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(plan)) });
  await expect(value).toHaveValue("777");
  await value.pressSequentially(",");
  await expect(value).toHaveAttribute("aria-invalid", "true");
  await value.fill("777.50");
  await expect(value).toHaveValue("777.50");
  await value.blur();
  await expect(value).toHaveValue("777.5");
  await page.getByRole("button", { name: "Save conditions" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Visual conditions saved" })).toBeVisible();
  expect(JSON.parse(await read()).rules[0].detector.value).toBe(777.5);
});
