import { expect, test } from "@playwright/test";

/** The rules of the engine that the mock must keep, checked without the screens. */

test("rejects duplicate recording start before trigger state changes", async ({ page }) => {
  await page.goto("/");

  const result = await page.evaluate(async () => {
    const modulePath = "/src/ipc.ts";
    const { invoke } = (await import(modulePath)) as typeof import("../../src/ipc");
    const [macroProfile] = await invoke<Array<Record<string, unknown>>>("list_macros");
    await invoke("start_recording", {
      macroProfile,
      expectedEmergencyGeneration: 0,
    });
    let duplicateError = "";
    try {
      await invoke("start_recording", {
        macroProfile,
        expectedEmergencyGeneration: 0,
      });
    } catch (error) {
      duplicateError = String(error);
    }
    const recording = await invoke<{ active: boolean; macroId: string | null }>(
      "recording_status",
    );
    const health = await invoke<{ dispatchEnabled: boolean; error: string | null }>(
      "trigger_health_status",
    );
    await invoke("discard_recording");
    return { duplicateError, recording, health };
  });

  expect(result.duplicateError).toContain("recording is already active");
  expect(result.recording.active).toBe(true);
  expect(result.health).toEqual(
    expect.objectContaining({ dispatchEnabled: false, error: null }),
  );
});

test("mock rejects playback and trigger mutation while recording", async ({ page }) => {
  await page.goto("/");

  const result = await page.evaluate(async () => {
    const modulePath = "/src/ipc.ts";
    const { invoke } = (await import(modulePath)) as typeof import("../../src/ipc");
    const [macroProfile] = await invoke<Array<Record<string, unknown>>>("list_macros");
    await invoke("start_recording", {
      macroProfile,
      expectedEmergencyGeneration: 0,
    });
    const errors: string[] = [];
    for (const [command, args] of [
      ["play_macro", { id: macroProfile.id, expectedEmergencyGeneration: 0 }],
      ["bind_trigger", { macroProfile }],
      ["unbind_trigger", { macroProfile }],
    ] as const) {
      try {
        await invoke(command, args);
      } catch (error) {
        errors.push(String(error));
      }
    }
    const recording = await invoke<{ active: boolean; sessionId: string | null }>(
      "recording_status",
    );
    await invoke("discard_recording");
    return { errors, recording };
  });

  expect(result.errors).toHaveLength(3);
  expect(result.errors.every((error) => error.includes("active recording"))).toBe(true);
  expect(result.recording.active).toBe(true);
  expect(result.recording.sessionId).toMatch(/^[0-9a-f-]{36}$/i);
});

test("stale recording finalization leaves the current session active", async ({ page }) => {
  await page.goto("/");

  const result = await page.evaluate(async () => {
    const modulePath = "/src/ipc.ts";
    const { invoke } = (await import(modulePath)) as typeof import("../../src/ipc");
    const [macroProfile] = await invoke<Array<Record<string, unknown>>>("list_macros");
    const started = await invoke<{ sessionId: string }>("start_recording", {
      macroProfile,
      expectedEmergencyGeneration: 0,
    });
    let staleError = "";
    try {
      await invoke("finish_recording", {
        expectedEmergencyGeneration: 0,
        expectedRecordingSessionId: "stale-recording-session",
      });
    } catch (error) {
      staleError = String(error);
    }
    const recording = await invoke<{ active: boolean; sessionId: string | null }>(
      "recording_status",
    );
    await invoke("discard_recording");
    return { started, staleError, recording };
  });

  expect(result.staleError).toContain("recording session changed");
  expect(result.recording).toEqual(
    expect.objectContaining({ active: true, sessionId: result.started.sessionId }),
  );
});
