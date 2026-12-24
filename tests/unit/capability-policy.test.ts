import { describe, expect, test } from "vitest";

import {
  joinReasons,
  parsePlatformCapabilitySnapshot,
  playbackAvailability,
  recordingAvailability,
} from "../../src/capability-policy";
import type { PlatformCapabilitySnapshot } from "../../src/types";

const availableSnapshot = (): PlatformCapabilitySnapshot => ({
  revision: 3,
  platform: "windows",
  recording: { state: "available", detail: null },
  inputPosting: { state: "available", detail: null },
  targetControl: { state: "available", detail: null },
  hotkeys: { state: "available", detail: null },
  secureInput: { state: "clear", detail: null },
  userSession: { state: "active", detail: null },
  inputCleanup: { state: "verified", detail: null },
  requestAttempts: { recording: false, inputPosting: false, targetControl: false },
});

describe("platform capability policy", () => {
  test("keeps Windows-equivalent available capabilities enabled", () => {
    const snapshot = parsePlatformCapabilitySnapshot(availableSnapshot());

    expect(recordingAvailability(snapshot)).toEqual({
      available: true,
      reason: null,
      request: null,
    });
    expect(playbackAvailability(snapshot).available).toBe(true);
  });

  test("treats unknown native enum values as fail-closed errors", () => {
    const snapshot = parsePlatformCapabilitySnapshot({
      ...availableSnapshot(),
      recording: { state: "futureAuthorizationState", detail: null },
    });

    expect(snapshot.recording.state).toBe("error");
    expect(snapshot.inputPosting.state).toBe("error");
    expect(recordingAvailability(snapshot).available).toBe(false);
    expect(playbackAvailability(snapshot).available).toBe(false);
  });

  test("keeps malformed current updates from being discarded as stale", () => {
    const snapshot = parsePlatformCapabilitySnapshot(
      { ...availableSnapshot(), revision: "invalid" },
      7,
    );

    expect(snapshot.revision).toBe(7);
    expect(recordingAvailability(snapshot).available).toBe(false);
    expect(playbackAvailability(snapshot).available).toBe(false);
  });

  test("keeps request history separate from authoritative permission state", () => {
    const snapshot = parsePlatformCapabilitySnapshot({
      ...availableSnapshot(),
      recording: { state: "notGranted", detail: "Recording permission is not granted." },
      requestAttempts: { recording: true, inputPosting: false, targetControl: false },
    });

    expect(snapshot.requestAttempts.recording).toBe(true);
    expect(recordingAvailability(snapshot)).toEqual({
      available: false,
      reason: "Recording permission is not granted.",
      request: "recording",
    });
  });

  test("blocks native work for protected input and inactive sessions", () => {
    const protectedInput = availableSnapshot();
    protectedInput.secureInput = { state: "active", detail: "Protected input is active." };
    expect(recordingAvailability(protectedInput).available).toBe(false);
    expect(playbackAvailability(protectedInput).available).toBe(false);

    const inactiveSession = availableSnapshot();
    inactiveSession.userSession = { state: "inactive", detail: "Session inactive." };
    expect(recordingAvailability(inactiveSession).available).toBe(false);
    expect(playbackAvailability(inactiveSession).available).toBe(false);
  });

  test("blocks every native start while held-input cleanup is unverified", () => {
    const cleanupUnverified = availableSnapshot();
    cleanupUnverified.inputCleanup = {
      state: "unverified",
      detail: "Held-input cleanup is unverified.",
    };

    expect(recordingAvailability(cleanupUnverified)).toMatchObject({
      available: false,
      reason: "Held-input cleanup is unverified.",
    });
    expect(playbackAvailability(cleanupUnverified).available).toBe(false);
  });

  test("reasons are joined as separate sentences", () => {
    expect(joinReasons(["Input Monitoring permission is not granted", "The session is inactive."])).toBe(
      "Input Monitoring permission is not granted. The session is inactive.",
    );
    expect(joinReasons([])).toBe("");
  });
});
