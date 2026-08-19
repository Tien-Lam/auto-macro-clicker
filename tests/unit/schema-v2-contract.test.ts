import { describe, expect, it } from "vitest";
import mixedDisplayPointer from "../../src-tauri/tests/fixtures/schema-v2-macos-mixed-display-pointer.json";
import {
  createSchemaV2DisplayTopology,
  MACRO_SCHEMA_VERSION_V2,
  schemaV2FiniteNumber,
  schemaV2JsonSafeU64,
  schemaV2U16,
  schemaV2U32,
  type SchemaV2MacroOrigin,
  type SchemaV2MacroProfile,
  type SchemaV2NativeKeyFor,
  type SchemaV2PointerPosition,
  type SchemaV2ScrollDelta,
  type SchemaV2TargetSpecFor,
} from "../../src/types";

describe("schema v2 platform contracts", () => {
  it("keeps macOS target and key identities out of Windows-native fields", () => {
    const target = {
      kind: "window",
      platform: "macos",
      windowId: schemaV2U32(789, "windowId"),
      processId: schemaV2U32(456, "processId"),
      bundleId: "com.example.Editor",
      executablePath: "/Applications/Editor.app/Contents/MacOS/Editor",
      processStartedAt: "2026-07-20T00:00:00Z",
      userSessionId: "session-1",
      title: "Draft",
    } satisfies SchemaV2TargetSpecFor<"macos">;
    const key = {
      platform: "macos",
      keyCode: schemaV2U16(0, "keyCode"),
      label: "A",
    } satisfies SchemaV2NativeKeyFor<"macos">;
    const origin = {
      schemaVersion: MACRO_SCHEMA_VERSION_V2,
      platform: "macos",
    } satisfies SchemaV2MacroOrigin;
    const profile = {
      ...origin,
      target,
      keys: [key],
    };

    expect(profile.target).not.toHaveProperty("hwnd");
    expect(profile.keys[0]).not.toHaveProperty("vk");
    expect(profile).toMatchObject({ schemaVersion: 2, platform: "macos" });
  });

  it("preserves the complete Windows native key identity", () => {
    const key = {
      platform: "windows",
      vk: schemaV2U16(65, "vk"),
      scanCode: schemaV2U16(30, "scanCode"),
      extended: true,
      label: "A",
    } satisfies SchemaV2NativeKeyFor<"windows">;

    expect(key).toEqual({
      platform: "windows",
      vk: 65,
      scanCode: 30,
      extended: true,
      label: "A",
    });
    expect(key).not.toHaveProperty("keyCode");
  });

  it("keeps the complete renderer profile shape aligned with the Rust v2 contract", () => {
    const profile = {
      schemaVersion: MACRO_SCHEMA_VERSION_V2,
      platform: "windows",
      id: "windows-v2",
      name: "Windows v2",
      target: { kind: "global", platform: "windows" },
      trigger: { kind: "manual" },
      playback: {
        repeatCount: schemaV2U32(1, "repeatCount"),
        durationMs: null,
        initialDelayMs: schemaV2JsonSafeU64(0, "initialDelayMs"),
        repeatDelayMs: schemaV2JsonSafeU64(0, "repeatDelayMs"),
        timingMode: "recorded",
        fixedStepDelayMs: schemaV2JsonSafeU64(40, "fixedStepDelayMs"),
      },
      steps: [
        {
          type: "keyDown",
          id: "down",
          enabled: true,
          delayMs: schemaV2JsonSafeU64(0),
          key: {
            platform: "windows",
            vk: schemaV2U16(65),
            scanCode: schemaV2U16(30),
            extended: false,
            label: "A",
          },
        },
        {
          type: "wait",
          id: "wait",
          enabled: true,
          delayMs: schemaV2JsonSafeU64(5),
          durationMs: schemaV2JsonSafeU64(25),
        },
      ],
      notes: "receive-only",
      createdAt: "2026-08-19T00:00:00Z",
      updatedAt: "2026-08-19T00:00:00Z",
    } satisfies SchemaV2MacroProfile<"windows">;

    expect(profile).toMatchObject({
      schemaVersion: 2,
      platform: "windows",
      playback: { repeatCount: 1 },
      steps: [{ type: "keyDown" }, { type: "wait" }],
    });

    const mixedProfile = {
      ...profile,
      target: {
        kind: "window",
        platform: "macos",
        windowId: schemaV2U32(1),
        processId: schemaV2U32(2),
        bundleId: "com.example.Editor",
        executablePath: "/Applications/Editor.app/Contents/MacOS/Editor",
        processStartedAt: "2026-08-19T00:00:00Z",
        userSessionId: "501",
        title: "Draft",
      },
    } as const;
    // @ts-expect-error A Windows profile cannot carry a macOS target identity.
    const rejectedMixedProfile: SchemaV2MacroProfile = mixedProfile;
    expect(rejectedMixedProfile.platform).toBe("windows");
  });

  it("keeps global targets platform-specific without implying backend support", () => {
    const target = {
      kind: "global",
      platform: "macos",
    } satisfies SchemaV2TargetSpecFor<"macos">;

    expect(target).toEqual({ kind: "global", platform: "macos" });
  });

  it("rejects numeric identities outside the shared Rust/JavaScript domain", () => {
    expect(schemaV2U16(65_535)).toBe(65_535);
    expect(schemaV2U32(4_294_967_295)).toBe(4_294_967_295);
    expect(schemaV2JsonSafeU64(Number.MAX_SAFE_INTEGER)).toBe(Number.MAX_SAFE_INTEGER);

    expect(() => schemaV2U16(65_536)).toThrow("0 to 65535");
    expect(() => schemaV2U32(-1)).toThrow("whole number");
    expect(() => schemaV2JsonSafeU64(1.5)).toThrow("whole number");
    expect(() => schemaV2JsonSafeU64(Number.MAX_SAFE_INTEGER + 1)).toThrow(
      String(Number.MAX_SAFE_INTEGER),
    );
  });

  it("keeps mixed-display Quartz coordinates explicit, finite, and Rust-compatible", async () => {
    const displays = mixedDisplayPointer.topology.displays.map((display) => ({
      displayId: schemaV2U32(display.displayId, "displayId"),
      main: display.main,
      bounds: {
        x: schemaV2FiniteNumber(display.bounds.x),
        y: schemaV2FiniteNumber(display.bounds.y),
        width: schemaV2FiniteNumber(display.bounds.width),
        height: schemaV2FiniteNumber(display.bounds.height),
      },
      pixelsWide: schemaV2U32(display.pixelsWide, "pixelsWide"),
      pixelsHigh: schemaV2U32(display.pixelsHigh, "pixelsHigh"),
      pointsToPixelsX: schemaV2FiniteNumber(display.pointsToPixelsX),
      pointsToPixelsY: schemaV2FiniteNumber(display.pointsToPixelsY),
    }));
    const topology = await createSchemaV2DisplayTopology(
      displays,
      mixedDisplayPointer.topology.fingerprint,
    );
    const pointer = {
      space: "macosQuartzGlobalPoints",
      x: schemaV2FiniteNumber(mixedDisplayPointer.x, "x"),
      y: schemaV2FiniteNumber(mixedDisplayPointer.y, "y"),
      topology,
    } satisfies SchemaV2PointerPosition;

    expect(pointer.space).toBe("macosQuartzGlobalPoints");
    expect(pointer.x).toBe(-640.5);
    expect(pointer.topology.fingerprint).toBe(mixedDisplayPointer.topology.fingerprint);
    expect(pointer.topology.displays.map((display) => display.displayId)).toEqual([10, 20]);
    const reversed = await createSchemaV2DisplayTopology([...displays].reverse());
    expect(reversed.fingerprint).toBe(pointer.topology.fingerprint);
    expect(schemaV2FiniteNumber(-0)).toBe(0);
    expect(() => schemaV2FiniteNumber(Number.POSITIVE_INFINITY)).toThrow("finite");
    expect(() => schemaV2FiniteNumber(Number.NaN)).toThrow("finite");

    await expect(
      createSchemaV2DisplayTopology(
        displays.filter((display) => display.main),
        mixedDisplayPointer.topology.fingerprint,
      ),
    ).rejects.toThrow("fingerprint");
    await expect(createSchemaV2DisplayTopology([])).rejects.toThrow("at least one");
    await expect(
      createSchemaV2DisplayTopology([{ ...displays[0], pixelsWide: schemaV2U32(0) }]),
    ).rejects.toThrow("pixel dimensions");
    await expect(
      createSchemaV2DisplayTopology([
        displays[0],
        { ...displays[1], displayId: displays[0].displayId },
      ]),
    ).rejects.toThrow("duplicate");
    await expect(
      createSchemaV2DisplayTopology(displays.map((display) => ({ ...display, main: false }))),
    ).rejects.toThrow("exactly one main");
    await expect(
      createSchemaV2DisplayTopology([
        {
          ...displays.find((display) => display.main)!,
          bounds: {
            ...displays.find((display) => display.main)!.bounds,
            width: schemaV2FiniteNumber(0),
          },
        },
      ]),
    ).rejects.toThrow("positive width");
  });

  it("does not collapse horizontal, precision, or momentum scroll metadata", () => {
    const scroll = {
      axis: "horizontal",
      unit: "pixel",
      delta: schemaV2FiniteNumber(-0.75, "delta"),
      precise: true,
      directionInvertedFromDevice: true,
      phase: "changed",
      momentumPhase: "changed",
      support: {
        status: "unsupported",
        reason: "outside the initial macOS support envelope",
      },
    } satisfies SchemaV2ScrollDelta;

    expect(scroll).toEqual({
      axis: "horizontal",
      unit: "pixel",
      delta: -0.75,
      precise: true,
      directionInvertedFromDevice: true,
      phase: "changed",
      momentumPhase: "changed",
      support: {
        status: "unsupported",
        reason: "outside the initial macOS support envelope",
      },
    });
  });
});
