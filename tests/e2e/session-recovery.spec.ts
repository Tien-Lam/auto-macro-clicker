import { expect, test, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";

const key = "auto-macro-clicker-session-recovery";
async function savedBaseline(page: Page) {
  await page.goto("/?mockPersistMacros=1");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect.poll(() => page.evaluate(() => sessionStorage.getItem("mockMacros"))).not.toBeNull();
}
async function waitDraft(page: Page, kind: string) {
  await expect.poll(() => page.evaluate(({ key, kind }) => {
    const raw = localStorage.getItem(key); return raw ? JSON.parse(raw).entries.some((entry: {kind:string}) => entry.kind === kind) : false;
  }, { key, kind })).toBe(true);
}
test("configuration requires explicit restore and fresh target; discard reverts only unsaved UI", async ({ page }) => {
  await savedBaseline(page);
  await page.getByLabel("Name", {exact:true}).fill("Recovered name");
  await page.getByRole("textbox", {name:"Notes",exact:true}).fill("Unsaved notes");
  await waitDraft(page, "configuration");
  await page.reload();
  await expect(page.getByLabel("Name", {exact:true})).toHaveValue("Demo text click");
  await page.getByRole("button", {name:"Restore configuration draft for Demo text click"}).click();
  await expect(page.getByLabel("Name", {exact:true})).toHaveValue("Recovered name");
  await expect(page.getByRole("button", {name:"Run",exact:true})).toBeDisabled();
  await expect(page.getByRole("button", {name:"Save",exact:true})).toBeDisabled();
  const stored = await page.evaluate(() => JSON.parse(sessionStorage.getItem("mockMacros")!)[0]);
  expect(stored.name).toBe("Demo text click"); expect(stored.notes).toBe("");
  await page.getByRole("button", {name:"Discard recovered configuration draft for Demo text click"}).click();
  await expect(page.getByLabel("Name", {exact:true})).toHaveValue("Demo text click");
  await expect.poll(() => page.evaluate((key) => JSON.parse(localStorage.getItem(key)!).entries.length, key)).toBe(0);
});
test("changed and deleted sources recover as detached exports without overwriting them", async ({page}) => {
  await savedBaseline(page);
  await page.getByRole("textbox", {name:"Notes",exact:true}).fill("Unsaved note"); await waitDraft(page,"configuration");
  await page.evaluate(() => { const macros = JSON.parse(sessionStorage.getItem("mockMacros")!); macros[0].notes = "Stored changed note"; sessionStorage.setItem("mockMacros",JSON.stringify(macros)); });
  await page.reload();
  await page.getByRole("button",{name:"Restore configuration draft for Demo text click"}).click();
  await expect(page.getByRole("alert").filter({hasText:"stored source macro changed"})).toBeVisible();
  await expect(page.getByRole("textbox",{name:"Notes",exact:true})).toHaveValue("Stored changed note");
  const download = page.waitForEvent("download"); await page.getByRole("button",{name:"Export recovered draft"}).click();
  const raw = JSON.parse(await readFile((await (await download).path())!,"utf8")); expect(raw.notes).toBe("Unsaved note");
  await page.evaluate(() => sessionStorage.setItem("mockMacros","[]")); await page.reload();
  await page.getByRole("button",{name:"Restore configuration draft for Demo text click"}).click();
  await expect(page.getByRole("alert").filter({hasText:"source macro was deleted"})).toBeVisible();
  expect(await page.evaluate(() => sessionStorage.getItem("mockMacros"))).toBe("[]");
});
test("visual draft restores reference pixels without saving guards or native activity", async ({page}) => {
  await savedBaseline(page);
  await page.getByText("Visual conditions (0)",{exact:true}).click();
  await page.getByRole("button",{name:"Capture new condition"}).click();
  await page.getByLabel("Minimum similarity (%)").fill("83"); await waitDraft(page,"visual");
  await page.reload();
  await page.getByRole("button",{name:/Restore visual draft/}).click();
  await page.getByRole("button",{name:"Use global target for recovered draft"}).click();
  await page.getByText("Visual conditions (1)",{exact:true}).click();
  await expect(page.getByAltText("Captured visual reference")).toBeVisible();
  await expect(page.getByLabel("Minimum similarity (%)")).toHaveValue("83");
  expect(await page.evaluate(() => Object.keys(localStorage).filter((key)=>key.startsWith("amc-visual:")))).toEqual([]);
  await page.getByRole("button",{name:"Save conditions"}).click();
  await expect(page.getByRole("status").filter({hasText:"Visual conditions saved"})).toBeVisible();
  await expect.poll(() => page.evaluate((key)=>JSON.parse(localStorage.getItem(key)!).entries.length,key)).toBe(0);
});
test("Mac export-only drafts survive workspace switching and restart with target authority cleared", async ({page}) => {
  await page.goto("/?mockPlatform=macos&mockForeignSchemaV2=1&mockMacTargets=1&mockFinalCandidate=1");
  const mac = page.getByRole("button",{name:"MacBook editing macro, inactive schema v2 macos macro"}); await mac.click();
  await page.getByRole("button",{name:"Duplicate draft input",exact:true}).click();
  await waitDraft(page,"macos");
  await page.getByRole("button",{name:/Demo text click/}).click(); await mac.click();
  await expect(page.getByRole("button",{name:"Export draft",exact:true})).toBeEnabled();
  await page.reload();
  await page.getByRole("button",{name:"Restore macos draft for MacBook editing macro"}).click(); await mac.click();
  await expect(page.getByRole("button",{name:"Export draft",exact:true})).toBeEnabled();
  await expect(page.getByRole("button",{name:"Run",exact:true})).toBeDisabled();
  await expect(page.getByRole("combobox",{name:"Mac target window"})).toHaveValue("");
});
test("future/corrupt snapshots are preserved and quota failures are visible", async ({page}) => {
  const raw = '{"version":99,"entries":[]}';
  await page.addInitScript(({key,raw})=>localStorage.setItem(key,raw),{key,raw});
  await page.goto("/");
  await expect(page.getByRole("alert").filter({hasText:"preserved unchanged"})).toBeVisible();
  await page.getByRole("textbox",{name:"Notes",exact:true}).fill("Another draft");
  expect(await page.evaluate((key)=>localStorage.getItem(key),key)).toBe(raw);
});
test("quota failures retain the previous snapshot with a visible warning", async ({page}) => {
  await savedBaseline(page);
  await page.getByRole("textbox",{name:"Notes",exact:true}).fill("First"); await waitDraft(page,"configuration");
  const previous = await page.evaluate((key)=>localStorage.getItem(key),key);
  await page.evaluate((key)=>{const original=Storage.prototype.setItem;Storage.prototype.setItem=function(name,value){if(name===key)throw new DOMException("quota exceeded","QuotaExceededError");return original.call(this,name,value);};},key);
  await page.getByRole("textbox",{name:"Notes",exact:true}).fill("Second");
  await expect(page.getByRole("alert").filter({hasText:"recovery could not be updated"})).toBeVisible();
  expect(await page.evaluate((key)=>localStorage.getItem(key),key)).toBe(previous);
});
test("unsaved inline timeline edits and modal step drafts recover without auto-saving", async ({page}) => {
  await savedBaseline(page);
  await page.getByLabel("Wait before step 1 (ms)").fill("777"); await waitDraft(page,"timeline");
  await page.reload();
  await expect(page.getByLabel("Wait before step 1 (ms)")).toHaveValue("120");
  await page.getByRole("button",{name:"Restore timeline draft for Demo text click"}).click();
  await expect(page.getByLabel("Wait before step 1 (ms)")).toHaveValue("777");
  await page.getByRole("button",{name:"Use global target for recovered draft"}).click();
  await page.getByRole("button",{name:"Save",exact:true}).click();
  await page.getByRole("button",{name:"Edit step 1",exact:true}).click();
  await page.getByRole("dialog").getByLabel("Wait before step (ms)").fill("888"); await waitDraft(page,"step");
  await page.reload();
  await page.getByRole("button",{name:"Restore step draft for Demo text click"}).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await page.getByRole("button",{name:"Use global target for recovered draft"}).click();
  await expect(page.getByRole("dialog").getByLabel("Wait before step (ms)")).toHaveValue("888");
  expect(await page.evaluate(()=>JSON.parse(sessionStorage.getItem("mockMacros")!)[0].steps[0].delayMs)).toBe(777);
  // The sidebar is behind the modal; exercise its discard handler directly.
  await page.getByRole("button",{name:"Discard recovered step draft for Demo text click"}).evaluate((button)=>(button as HTMLButtonElement).click());
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect.poll(()=>page.evaluate((key)=>JSON.parse(localStorage.getItem(key)!).entries.length,key)).toBe(0);
});
test("configuration and timeline discard independently and keep target reselection required", async ({page})=>{
  await savedBaseline(page);
  await page.getByRole("textbox",{name:"Notes",exact:true}).fill("Unsaved configuration");
  await page.getByLabel("Wait before step 1 (ms)").fill("777"); await waitDraft(page,"timeline");
  await page.reload();
  await page.getByRole("button",{name:"Restore configuration draft for Demo text click"}).click();
  await page.getByRole("button",{name:"Restore timeline draft for Demo text click"}).click();
  await page.getByRole("button",{name:"Discard recovered configuration draft for Demo text click"}).click();
  await expect(page.getByRole("textbox",{name:"Notes",exact:true})).toHaveValue("");
  await expect(page.getByLabel("Wait before step 1 (ms)")).toHaveValue("777");
  await expect(page.getByRole("button",{name:"Save",exact:true})).toBeDisabled();
  await expect(page.getByRole("button",{name:"Run",exact:true})).toBeDisabled();
  await page.getByRole("button",{name:"Use global target for recovered draft"}).click();
  await page.getByRole("button",{name:"Save",exact:true}).click();
  await expect.poll(()=>page.evaluate(()=>JSON.parse(sessionStorage.getItem("mockMacros")!)[0].steps[0].delayMs)).toBe(777);
});
test("discard invalidates a pending restore before its delayed source verification returns", async ({page}) => {
  await savedBaseline(page);
  await page.getByRole("textbox",{name:"Notes",exact:true}).fill("Delayed restore"); await waitDraft(page,"configuration");
  await page.reload(); await expect(page.getByRole("button",{name:"Restore configuration draft for Demo text click"})).toBeEnabled();
  await page.evaluate(async()=>{
    const modulePath = "/src/ipc.mock.ts";
    const mock = await import(modulePath);
    const testWindow = window as Window & { releaseRecoveryCheck?:()=>void; __TAURI_INTERNALS__?:{invoke:(command:string,args?:Record<string,unknown>)=>Promise<unknown>} };
    testWindow.__TAURI_INTERNALS__ = {invoke:async(command,args)=>{
      if(command==="list_macros")await new Promise<void>((resolve)=>{testWindow.releaseRecoveryCheck=resolve;});
      return mock.invoke(command,args);
    }};
  });
  await page.getByRole("button",{name:"Restore configuration draft for Demo text click"}).click();
  await expect.poll(()=>page.evaluate(()=>typeof(window as Window & {releaseRecoveryCheck?:()=>void}).releaseRecoveryCheck)).toBe("function");
  await page.getByRole("button",{name:"Discard configuration draft for Demo text click"}).click();
  await page.evaluate(()=>(window as Window & {releaseRecoveryCheck?:()=>void}).releaseRecoveryCheck?.());
  await expect.poll(()=>page.evaluate((key)=>JSON.parse(localStorage.getItem(key)!).entries.length,key)).toBe(0);
  await expect(page.getByRole("textbox",{name:"Notes",exact:true})).toHaveValue("");
});
test("discarding an earlier visual recovery offer keeps a newer pending capture usable", async ({page})=>{
  await savedBaseline(page);
  await page.getByText("Visual conditions (0)",{exact:true}).click();
  await page.getByRole("button",{name:"Capture new condition"}).click(); await waitDraft(page,"visual");
  await page.reload(); await page.getByText("Visual conditions (0)",{exact:true}).click();
  await page.evaluate(async()=>{
    const modulePath="/src/ipc.mock.ts"; const mock=await import(modulePath);
    const testWindow=window as Window & { releaseNewCapture?:()=>void; __TAURI_INTERNALS__?:{invoke:(command:string,args?:Record<string,unknown>)=>Promise<unknown>} };
    testWindow.__TAURI_INTERNALS__={invoke:async(command,args)=>{
      if(command==="capture_visual_reference")await new Promise<void>((resolve)=>{testWindow.releaseNewCapture=resolve;});
      return mock.invoke(command,args);
    }};
  });
  await page.getByRole("button",{name:"Capture new condition"}).click();
  await expect.poll(()=>page.evaluate(()=>typeof(window as Window & {releaseNewCapture?:()=>void}).releaseNewCapture)).toBe("function");
  await page.getByRole("button",{name:/Discard visual draft/}).click();
  await page.evaluate(()=>(window as Window & {releaseNewCapture?:()=>void}).releaseNewCapture?.());
  await expect(page.getByAltText("Captured visual reference")).toBeVisible();
  await expect(page.getByRole("button",{name:"Recapture reference"})).toBeEnabled();
  await expect(page.getByRole("button",{name:"Save conditions"})).toBeEnabled();
  await waitDraft(page,"visual");
});
