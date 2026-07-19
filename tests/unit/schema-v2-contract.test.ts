import { describe, expect, it } from "vitest";
import {
  MACRO_SCHEMA_VERSION_V2,
  schemaV2JsonSafeU64,
  schemaV2U16,
  schemaV2U32,
  type SchemaV2MacroOrigin,
  type SchemaV2NativeKeyFor,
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
});
