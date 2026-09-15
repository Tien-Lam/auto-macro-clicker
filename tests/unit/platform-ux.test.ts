import { describe, expect, it } from "vitest";

import {
  nativeSafetyStates,
  schemaV2StepPresentation,
  schemaV2TriggerLabel,
  targetSelectionFailureLabel,
  validateMacosKeyCode,
} from "../../src/platform-ux";
import { schemaV2JsonSafeU64, schemaV2U16 } from "../../src/types";
import type { PlatformCapabilitySnapshot, SchemaV2InputStep } from "../../src/types";

const available = (): PlatformCapabilitySnapshot => ({
  revision: 1,
  platform: "macos",
  recording: { state: "available", detail: null },
  inputPosting: { state: "available", detail: null },
  targetControl: { state: "available", detail: null },
  hotkeys: { state: "available", detail: null },
  secureInput: { state: "clear", detail: null },
  userSession: { state: "active", detail: null },
  inputCleanup: { state: "verified", detail: null },
  requestAttempts: { recording: false, inputPosting: false, targetControl: false },
});

describe("platform renderer policy", () => {
  it("distinguishes every compact native safety state", () => {
    const snapshot = available();
    snapshot.recording = { state: "notGranted", detail: null };
    snapshot.inputPosting = { state: "notGranted", detail: null };
    snapshot.requestAttempts.inputPosting = true;
    snapshot.targetControl = { state: "error", detail: "AX backend failed." };
    snapshot.hotkeys = { state: "unavailable", detail: "Shortcut occupied." };
    snapshot.secureInput = { state: "active", detail: "Secure Input active." };
    snapshot.userSession = { state: "inactive", detail: "Session inactive." };
    snapshot.inputCleanup = { state: "unverified", detail: "Release unobserved." };

    expect(nativeSafetyStates(snapshot, new Set(["recording"])).map((item) => item.state))
      .toEqual([
        "requestPending",
        "restartRequired",
        "backendError",
        "emergencyUnavailable",
        "secureInput",
        "inactiveSession",
        "cleanupUnverified",
      ]);
  });

  it("uses Mac shortcut terminology without changing canonical storage", () => {
    expect(schemaV2TriggerLabel({ kind: "hotkey", combo: "Ctrl+Alt+Esc" }, "macos"))
      .toBe("Control+Option+Escape");
    expect(schemaV2TriggerLabel({ kind: "hotkey", combo: "Ctrl+Alt+Esc" }, "windows"))
      .toBe("Ctrl+Alt+Esc");
  });

  it("presents Mac key identity and unsupported scroll explicitly", () => {
    const key = {
      type: "keyDown",
      id: "key",
      enabled: true,
      delayMs: schemaV2JsonSafeU64(0),
      key: { platform: "macos", keyCode: schemaV2U16(0), label: "A" },
    } satisfies SchemaV2InputStep;
    expect(schemaV2StepPresentation(key, "macos")).toMatchObject({
      title: "Key down A",
      detail: "Mac key code 0",
      support: "supported",
    });

    const scroll = {
      type: "scroll",
      id: "scroll",
      enabled: true,
      delayMs: 0,
      position: { space: "macosQuartzGlobalPoints", x: 1, y: 2, topology: {} },
      scroll: {
        axis: "horizontal",
        unit: "pixel",
        delta: 2,
        precise: true,
        directionInvertedFromDevice: false,
        phase: "none",
        momentumPhase: "none",
        support: { status: "unsupported", reason: "Outside support envelope." },
      },
    } as unknown as SchemaV2InputStep;
    expect(schemaV2StepPresentation(scroll, "macos")).toMatchObject({
      support: "unsupported",
      supportReason: "Outside support envelope.",
    });

    const pointer = {
      type: "pointerMove",
      id: "pointer",
      enabled: true,
      delayMs: 0,
      position: {
        space: "macosQuartzGlobalPoints",
        x: 1,
        y: 2,
        topology: { fingerprint: "sha256:fixture", displays: [] },
      },
    } as unknown as SchemaV2InputStep;
    expect(schemaV2StepPresentation(pointer, "macos")).toMatchObject({
      support: "unverified",
      supportReason: "Current display topology is revalidated natively before playback.",
    });
  });

  it("validates advanced Mac key-code edits and explains target failures", () => {
    expect(validateMacosKeyCode(65_535)).toBeNull();
    expect(validateMacosKeyCode(65_536)).toContain("0 to 65535");
    expect(targetSelectionFailureLabel("staleTarget")).toContain("explicitly reselect");
    expect(targetSelectionFailureLabel("protectedDestination")).toContain("protected");
  });
});
