import { expect, test } from "@playwright/test";

test("visual commands reject stale emergency generations before capture or matching", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Demo text click" })).toBeVisible();
  const results = await page.evaluate(async () => {
    const modulePath = "/src/ipc.ts";
    const { invoke } = (await import(modulePath)) as typeof import("../../src/ipc");
    const target = { platform: "windows", target: { kind: "global" } };
    const rect = { x: 0, y: 0, width: 1, height: 1 };
    const reference = { width: 1, height: 1, rgbaBase64: btoa(String.fromCharCode(100, 100, 100, 255)) };
    const rule = { id: "rule", beforeStepId: "step", enabled: true, detector: { kind: "image", scope: { kind: "location", rect }, reference, thresholdPercent: 100 }, onMatch: { kind: "continue" }, onMismatch: { kind: "stop" } };
    const errors: string[] = [];
    for (const [command, payload] of [
      ["capture_visual_reference", { rect }],
      ["test_visual_condition", { rule }],
    ] as const) {
      try {
        await invoke(command, { ...payload, target, expectedEmergencyGeneration: 1 });
        errors.push("unexpected success");
      } catch (error) {
        errors.push(String(error));
      }
    }
    const captured = await invoke("capture_visual_reference", { rect, target, expectedEmergencyGeneration: 0 });
    return { errors, captured };
  });
  expect(results.errors).toHaveLength(2);
  for (const error of results.errors) expect(error).toContain("cancelled by emergency stop");
  expect(results.captured).toMatchObject({ width: 1, height: 1 });
});
