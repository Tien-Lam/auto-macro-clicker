import { describe, expect, it } from "vitest";
import macosFixture from "../../src-tauri/tests/fixtures/schema-v2-macos-profile.json";
import unknownFixture from "../../src-tauri/tests/fixtures/schema-v2-unknown-import.json";
import windowsFixture from "../../src-tauri/tests/fixtures/schema-v2-windows-profile.json";
import { createEmptyMacosMacro } from "../../src/macro-utils";
import {
  parseJsonWithoutDuplicateFields,
  validateSchemaV2ImportForMock,
} from "../../src/schema-v2-import-validation";

const validProfile = () => ({
  schemaVersion: 2,
  platform: "windows",
  id: "strict-windows-v2",
  name: "Strict Windows v2",
  target: { kind: "global", platform: "windows" },
  trigger: { kind: "manual" },
  playback: {
    repeatCount: 1,
    durationMs: null,
    initialDelayMs: 0,
    repeatDelayMs: 0,
    timingMode: "recorded",
    fixedStepDelayMs: 40,
  },
  steps: [
    {
      type: "keyDown",
      id: "down",
      enabled: true,
      delayMs: 0,
      key: {
        platform: "windows",
        vk: 65,
        scanCode: 30,
        extended: false,
        label: "A",
      },
    },
  ],
  notes: "strict mock parity",
  createdAt: "2026-08-19T00:00:00Z",
  updatedAt: "2026-08-19T00:00:00Z",
});

describe("browser schema v2 import validation", () => {
  it("accepts the complete synchronized profile shape", async () => {
    await expect(validateSchemaV2ImportForMock(JSON.stringify(validProfile()))).resolves.toEqual({
      platform: "windows",
      id: "strict-windows-v2",
      name: "Strict Windows v2",
      active: false,
    });
  });

  it("accepts the same complete platform fixtures as the Rust boundary", async () => {
    await expect(validateSchemaV2ImportForMock(JSON.stringify(windowsFixture))).resolves.toEqual({
      platform: "windows",
      id: "windows-v2-boundaries",
      name: "Windows v2 native boundaries",
      active: false,
    });
    await expect(validateSchemaV2ImportForMock(JSON.stringify(macosFixture))).resolves.toEqual({
      platform: "macos",
      id: "macos-v2-boundaries",
      name: "macOS v2 native boundaries",
      active: false,
    });
  });

  it("validates hotkey modifiers against the profile platform", async () => {
    const windowsHotkey = {
      ...windowsFixture,
      trigger: { kind: "hotkey", combo: "Win+Shift+P" },
    };
    const macosHotkey = {
      ...macosFixture,
      trigger: { kind: "hotkey", combo: "Command+Option+P" },
    };

    await expect(validateSchemaV2ImportForMock(JSON.stringify(windowsHotkey))).resolves.toMatchObject({
      platform: "windows",
      active: false,
    });
    await expect(validateSchemaV2ImportForMock(JSON.stringify(macosHotkey))).resolves.toMatchObject({
      platform: "macos",
      active: false,
    });
    await expect(validateSchemaV2ImportForMock(JSON.stringify({
      ...macosHotkey,
      trigger: { kind: "hotkey", combo: "Function+F1" },
    }))).resolves.toMatchObject({ platform: "macos", active: false });
    await expect(validateSchemaV2ImportForMock(JSON.stringify({
      ...macosHotkey,
      trigger: { kind: "hotkey", combo: "Control+Option+Escape" },
    }))).resolves.toMatchObject({ platform: "macos", active: false });
    await expect(validateSchemaV2ImportForMock(JSON.stringify({
      ...windowsHotkey,
      trigger: { kind: "hotkey", combo: "Command+P" },
    }))).rejects.toThrow("not supported on Windows");
    await expect(validateSchemaV2ImportForMock(JSON.stringify({
      ...macosHotkey,
      trigger: { kind: "hotkey", combo: "Win+P" },
    }))).rejects.toThrow("not supported on macOS");
  });

  it("rejects the same unknown-behavior fixture as the Rust boundary", async () => {
    await expect(validateSchemaV2ImportForMock(JSON.stringify(unknownFixture))).rejects.toThrow(
      "dispatchMode",
    );
  });

  it("rejects duplicate fields before routing", () => {
    expect(() =>
      parseJsonWithoutDuplicateFields(
        '{"schemaVersion":2,"schema\\u0056ersion":1,"name":"conflict"}',
      )
    ).toThrow("duplicate object field");
  });

  it("rejects the shared strict-boundary malformed cases", async () => {
    const missingDuration = validProfile();
    delete (missingDuration.playback as Partial<typeof missingDuration.playback>).durationMs;

    const missingDevice = validProfile();
    missingDevice.trigger = { kind: "gamepadButton", button: "South" } as typeof missingDevice.trigger;

    const unknownNested = validProfile();
    Object.assign(unknownNested.playback, { futureField: true });

    const mixedKey = validProfile();
    mixedKey.steps[0].key.platform = "macos";

    const unsafeNumber = validProfile();
    unsafeNumber.steps[0].delayMs = Number.MAX_SAFE_INTEGER + 1;

    const invalidTimestamp = validProfile();
    invalidTimestamp.updatedAt = "2026-02-30T00:00:00Z";

    const submillisecondOrdering = validProfile();
    submillisecondOrdering.createdAt = "2026-08-19T00:00:00.0009Z";
    submillisecondOrdering.updatedAt = "2026-08-19T00:00:00.0008Z";

    for (const malformed of [
      missingDuration,
      missingDevice,
      unknownNested,
      mixedKey,
      unsafeNumber,
      invalidTimestamp,
      submillisecondOrdering,
    ]) {
      await expect(validateSchemaV2ImportForMock(JSON.stringify(malformed))).rejects.toThrow(
        "schema v2 import is invalid",
      );
    }
  });

  it("rejects integer fields written with floating or precision-losing lexemes", async () => {
    const raw = JSON.stringify(validProfile());
    await expect(
      validateSchemaV2ImportForMock(raw.replace('"repeatCount":1', '"repeatCount":1e0')),
    ).rejects.toThrow("unsigned integer JSON token");
    await expect(
      validateSchemaV2ImportForMock(
        raw.replace('"delayMs":0', '"delayMs":9007199254740990.5'),
      ),
    ).rejects.toThrow("unsigned integer JSON token");
  });
});

it("accepts a new empty Mac macro", async () => {
  const profile = createEmptyMacosMacro("Macro 1");
  await expect(validateSchemaV2ImportForMock(JSON.stringify(profile))).resolves.toMatchObject({
    platform: "macos",
    id: profile.id,
    name: "Macro 1",
  });
});
