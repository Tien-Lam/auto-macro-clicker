import type {
  CapabilityRequestKind,
  CapabilityStatus,
  HotkeyCapabilityState,
  InputCleanupState,
  PermissionCapabilityState,
  PlatformCapabilitySnapshot,
  RuntimePlatform,
  SecureInputState,
  UserSessionState,
} from "./types";

export interface NativeActionAvailability {
  readonly available: boolean;
  readonly reason: string | null;
  readonly request: CapabilityRequestKind | null;
}

const permissionStates = new Set<PermissionCapabilityState>([
  "available",
  "notGranted",
  "error",
]);
const hotkeyStates = new Set<HotkeyCapabilityState>([
  "available",
  "unavailable",
  "error",
]);
const secureInputStates = new Set<SecureInputState>([
  "clear",
  "active",
  "unknown",
  "error",
]);
const userSessionStates = new Set<UserSessionState>([
  "active",
  "inactive",
  "unknown",
  "error",
]);
const runtimePlatforms = new Set<RuntimePlatform>(["windows", "macos", "unsupported"]);
const inputCleanupStates = new Set<InputCleanupState>(["verified", "unverified"]);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function status<TState extends string>(
  value: unknown,
  states: ReadonlySet<TState>,
): CapabilityStatus<TState> | null {
  if (!isRecord(value) || typeof value.state !== "string" || !states.has(value.state as TState)) {
    return null;
  }
  if (value.detail !== null && typeof value.detail !== "string") return null;
  return { state: value.state as TState, detail: value.detail };
}

export function failClosedPlatformCapabilities(detail: string): PlatformCapabilitySnapshot {
  const error = { state: "error" as const, detail };
  return {
    revision: 0,
    platform: "unsupported",
    recording: error,
    inputPosting: error,
    targetControl: error,
    hotkeys: error,
    secureInput: { state: "unknown", detail },
    userSession: { state: "unknown", detail },
    inputCleanup: { state: "unverified", detail },
    requestAttempts: {
      recording: false,
      inputPosting: false,
      targetControl: false,
    },
  };
}

export function parsePlatformCapabilitySnapshot(
  value: unknown,
  fallbackRevision = 0,
): PlatformCapabilitySnapshot {
  const invalid = failClosedPlatformCapabilities(
    "The native capability response was invalid; native work is disabled.",
  );
  invalid.revision = isRecord(value) && Number.isSafeInteger(value.revision) && (value.revision as number) >= 0
    ? value.revision as number
    : fallbackRevision;
  if (!isRecord(value) || !Number.isSafeInteger(value.revision) || (value.revision as number) < 0) {
    return invalid;
  }
  const recording = status(value.recording, permissionStates);
  const inputPosting = status(value.inputPosting, permissionStates);
  const targetControl = status(value.targetControl, permissionStates);
  const hotkeys = status(value.hotkeys, hotkeyStates);
  const secureInput = status(value.secureInput, secureInputStates);
  const userSession = status(value.userSession, userSessionStates);
  const inputCleanup = status(value.inputCleanup, inputCleanupStates);
  const attempts = value.requestAttempts;
  if (
    !recording ||
    typeof value.platform !== "string" ||
    !runtimePlatforms.has(value.platform as RuntimePlatform) ||
    !inputPosting ||
    !targetControl ||
    !hotkeys ||
    !secureInput ||
    !userSession ||
    !inputCleanup ||
    !isRecord(attempts) ||
    typeof attempts.recording !== "boolean" ||
    typeof attempts.inputPosting !== "boolean" ||
    typeof attempts.targetControl !== "boolean"
  ) {
    return invalid;
  }
  return {
    revision: value.revision as number,
    platform: value.platform as RuntimePlatform,
    recording,
    inputPosting,
    targetControl,
    hotkeys,
    secureInput,
    userSession,
    inputCleanup,
    requestAttempts: {
      recording: attempts.recording,
      inputPosting: attempts.inputPosting,
      targetControl: attempts.targetControl,
    },
  };
}

/** Native reasons may come without closing punctuation, which would run them together. */
export function joinReasons(reasons: string[]): string {
  return reasons.map((reason) => (/[.!?]$/.test(reason) ? reason : `${reason}.`)).join(" ");
}

function unavailable(
  reason: string,
  request: CapabilityRequestKind | null = null,
): NativeActionAvailability {
  return { available: false, reason, request };
}

function permissionReason(
  label: string,
  capability: CapabilityStatus<PermissionCapabilityState>,
  request: CapabilityRequestKind,
): NativeActionAvailability | null {
  if (capability.state === "available") return null;
  const reason = capability.detail ??
    (capability.state === "notGranted" ? `${label} permission is not granted.` : `${label} is unavailable.`);
  return unavailable(reason, capability.state === "notGranted" ? request : null);
}

function commonNativeBlocker(snapshot: PlatformCapabilitySnapshot): NativeActionAvailability | null {
  if (snapshot.inputCleanup.state !== "verified") {
    return unavailable(
      snapshot.inputCleanup.detail ??
        "Held-input cleanup could not be verified. Retry cleanup before starting native work.",
    );
  }
  if (snapshot.hotkeys.state !== "available") {
    return unavailable(snapshot.hotkeys.detail ?? "The emergency stop hotkey is unavailable.");
  }
  if (snapshot.secureInput.state !== "clear") {
    return unavailable(
      snapshot.secureInput.detail ??
        (snapshot.secureInput.state === "active"
          ? "Protected input is active."
          : "Protected input state cannot be verified."),
    );
  }
  if (snapshot.userSession.state !== "active") {
    return unavailable(
      snapshot.userSession.detail ??
        (snapshot.userSession.state === "inactive"
          ? "The user session is inactive."
          : "The user session cannot be verified."),
    );
  }
  return null;
}

export function recordingAvailability(
  snapshot: PlatformCapabilitySnapshot,
): NativeActionAvailability {
  return (
    permissionReason("Recording", snapshot.recording, "recording") ??
    commonNativeBlocker(snapshot) ?? { available: true, reason: null, request: null }
  );
}

export function playbackAvailability(
  snapshot: PlatformCapabilitySnapshot,
): NativeActionAvailability {
  return (
    permissionReason("Input posting", snapshot.inputPosting, "inputPosting") ??
    permissionReason("Target control", snapshot.targetControl, "targetControl") ??
    commonNativeBlocker(snapshot) ?? { available: true, reason: null, request: null }
  );
}

export function targetAvailability(
  snapshot: PlatformCapabilitySnapshot,
): NativeActionAvailability {
  return (
    permissionReason("Target control", snapshot.targetControl, "targetControl") ?? {
      available: true,
      reason: null,
      request: null,
    }
  );
}
