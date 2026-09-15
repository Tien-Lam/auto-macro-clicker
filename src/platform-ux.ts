import { shortcutDisplayCombo, parseShortcut } from "./shortcut";
import type {
  CapabilityRequestKind,
  MacroPlatform,
  PlatformCapabilitySnapshot,
  SchemaV2InputStep,
  SchemaV2MacroProfile,
  SchemaV2NativeKey,
  SchemaV2TargetSpec,
  TargetSelectionFailureKind,
} from "./types";

export type NativeSafetyStateKind =
  | "ready"
  | "notGranted"
  | "requestPending"
  | "restartRequired"
  | "emergencyUnavailable"
  | "secureInput"
  | "inactiveSession"
  | "backendError"
  | "cleanupUnverified";

export interface NativeSafetyState {
  readonly id: string;
  readonly label: string;
  readonly state: NativeSafetyStateKind;
  readonly detail: string;
  readonly capability: CapabilityRequestKind | null;
}

const permissionLabels: Record<CapabilityRequestKind, string> = {
  recording: "Recording",
  inputPosting: "Input posting",
  targetControl: "Target control",
};

export function nativeSafetyStates(
  snapshot: PlatformCapabilitySnapshot,
  pendingRequests: ReadonlySet<CapabilityRequestKind> = new Set(),
): NativeSafetyState[] {
  const result: NativeSafetyState[] = [];
  for (const request of ["recording", "inputPosting", "targetControl"] as const) {
    const capability = snapshot[request];
    const label = permissionLabels[request];
    if (pendingRequests.has(request)) {
      result.push({
        id: request,
        label,
        state: "requestPending",
        detail: `${label} request pending; native work remains disabled until preflight confirms access.`,
        capability: request,
      });
    } else if (capability.state === "available") {
      result.push({ id: request, label, state: "ready", detail: `${label} available.`, capability: request });
    } else if (capability.state === "notGranted") {
      const attempted = snapshot.requestAttempts[request];
      result.push({
        id: request,
        label,
        state: attempted ? "restartRequired" : "notGranted",
        detail: capability.detail ?? (attempted
          ? `${label} is still unavailable after a request; check System Settings and restart if required.`
          : `${label} permission is not granted.`),
        capability: request,
      });
    } else {
      result.push({
        id: request,
        label,
        state: "backendError",
        detail: capability.detail ?? `${label} capability check failed.`,
        capability: request,
      });
    }
  }

  if (snapshot.hotkeys.state !== "available") {
    result.push({
      id: "hotkeys",
      label: "Emergency stop",
      state: snapshot.hotkeys.state === "error" ? "backendError" : "emergencyUnavailable",
      detail: snapshot.hotkeys.detail ?? "The emergency stop shortcut is unavailable.",
      capability: null,
    });
  }
  if (snapshot.secureInput.state !== "clear") {
    result.push({
      id: "secureInput",
      label: "Secure Input",
      state: snapshot.secureInput.state === "active" ? "secureInput" : "backendError",
      detail: snapshot.secureInput.detail ?? "Secure Input state cannot be verified.",
      capability: null,
    });
  }
  if (snapshot.userSession.state !== "active") {
    result.push({
      id: "userSession",
      label: "User session",
      state: snapshot.userSession.state === "inactive" ? "inactiveSession" : "backendError",
      detail: snapshot.userSession.detail ?? "The active user session cannot be verified.",
      capability: null,
    });
  }
  if (snapshot.inputCleanup.state !== "verified") {
    result.push({
      id: "inputCleanup",
      label: "Held-input cleanup",
      state: "cleanupUnverified",
      detail: snapshot.inputCleanup.detail ?? "Held-input cleanup is unverified.",
      capability: null,
    });
  }
  return result;
}

export function platformProductLabel(platform: PlatformCapabilitySnapshot["platform"]): string {
  if (platform === "macos") return "Mac macro workbench";
  if (platform === "windows") return "Windows macro recorder";
  return "Macro editor (native input unavailable)";
}

export function schemaV2TargetLabel(target: SchemaV2TargetSpec): string {
  if (target.kind === "global") {
    return target.platform === "macos" ? "Global target · unsupported on macOS" : "Global target";
  }
  if (target.platform === "macos") {
    return target.title ? `${target.title} · saved Mac target (reselection required)` : "Saved Mac target · reselection required";
  }
  return `${target.title} · ${target.exeName}`;
}

export function schemaV2TriggerLabel(
  trigger: SchemaV2MacroProfile["trigger"],
  platform: MacroPlatform,
): string {
  if (trigger.kind === "manual") return "Manual";
  if (trigger.kind === "gamepadButton") return trigger.button;
  try {
    return shortcutDisplayCombo(parseShortcut(trigger.combo, platform), platform);
  } catch {
    return `Unsupported shortcut: ${trigger.combo}`;
  }
}

export type SchemaV2StepSupport = "supported" | "unverified" | "unsupported" | "foreign";

export interface SchemaV2StepPresentation {
  readonly title: string;
  readonly detail: string;
  readonly support: SchemaV2StepSupport;
  readonly supportReason: string | null;
}

function keyPresentation(
  direction: "down" | "up",
  key: SchemaV2NativeKey,
  profilePlatform: MacroPlatform,
): SchemaV2StepPresentation {
  if (key.platform !== profilePlatform) {
    return {
      title: `Foreign-platform key ${direction}`,
      detail: `${key.label} · ${key.platform} identity`,
      support: "foreign",
      supportReason: `This ${profilePlatform} profile contains ${key.platform} key identity.`,
    };
  }
  if (key.platform === "macos") {
    return {
      title: `Key ${direction} ${key.label}`,
      detail: `Mac key code ${key.keyCode}`,
      support: "supported",
      supportReason: null,
    };
  }
  return {
    title: `Key ${direction} ${key.label}`,
    detail: `VK ${key.vk} / scan ${key.scanCode}${key.extended ? " / extended" : ""}`,
    support: "supported",
    supportReason: null,
  };
}

export function schemaV2StepPresentation(
  step: SchemaV2InputStep,
  profilePlatform: MacroPlatform,
): SchemaV2StepPresentation {
  switch (step.type) {
    case "keyDown":
      return keyPresentation("down", step.key, profilePlatform);
    case "keyUp":
      return keyPresentation("up", step.key, profilePlatform);
    case "pointerMove":
      return {
        title: "Move pointer",
        detail: `${step.position.x}, ${step.position.y} Quartz points · ${step.position.topology.fingerprint}`,
        support: profilePlatform === "macos" ? "unverified" : "foreign",
        supportReason: profilePlatform === "macos"
          ? "Current display topology is revalidated natively before playback."
          : "Quartz pointer identity is macOS-only.",
      };
    case "buttonDown":
    case "buttonUp":
      return {
        title: `${step.button} button ${step.type === "buttonDown" ? "down" : "up"}`,
        detail: `${step.position.x}, ${step.position.y} Quartz points`,
        support: profilePlatform === "macos" ? "unverified" : "foreign",
        supportReason: profilePlatform === "macos"
          ? "Current display topology is revalidated natively before playback."
          : "Quartz pointer identity is macOS-only.",
      };
    case "scroll": {
      const status = step.scroll.support.status;
      return {
        title: `${step.scroll.axis} ${step.scroll.unit} scroll`,
        detail: `${step.scroll.delta} at ${step.position.x}, ${step.position.y}`,
        support: profilePlatform !== "macos" ? "foreign" : status,
        supportReason: profilePlatform !== "macos"
          ? "Quartz scroll identity is macOS-only."
          : status === "supported" ? null : step.scroll.support.reason,
      };
    }
    case "wait":
      return {
        title: "Wait",
        detail: `${step.durationMs} ms`,
        support: "supported",
        supportReason: null,
      };
  }
}

export function validateMacosKeyCode(value: number): string | null {
  return Number.isInteger(value) && value >= 0 && value <= 65_535
    ? null
    : "Mac key code must be a whole number from 0 to 65535.";
}

const targetFailureLabels: Record<TargetSelectionFailureKind, string> = {
  staleTarget: "Saved target is stale. Refresh and explicitly reselect the exact window.",
  missingTarget: "Target is missing. Refresh and choose an available window.",
  ambiguousTarget: "Target identity is ambiguous. Choose a uniquely identified window.",
  focusRefused: "The application refused exact-window focus.",
  permissionLost: "Accessibility permission was lost. Reauthorize target control.",
  protectedDestination: "The destination is protected and cannot receive input.",
  unsupported: "Target selection is unsupported on this host.",
  backendError: "The native target backend failed.",
};

export function targetSelectionFailureLabel(reason: TargetSelectionFailureKind): string {
  return targetFailureLabels[reason];
}
