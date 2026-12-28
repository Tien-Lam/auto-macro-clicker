import { macKeyName } from "./mac-keys";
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
    return target.platform === "macos" ? "No window chosen" : "Global target";
  }
  if (target.platform === "macos") {
    return target.title ? `Recorded in “${target.title}”` : "Recorded in one window";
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
      title: direction === "down" ? `Press ${macKeyName(key)}` : `Let go of ${macKeyName(key)}`,
      detail: "",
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

const place = ({ x, y }: { readonly x: number; readonly y: number }) => `at ${Math.round(x)}, ${Math.round(y)}`;

function scrollTitle({ axis, unit, delta }: Extract<SchemaV2InputStep, { type: "scroll" }>["scroll"]): string {
  const direction = axis === "vertical" ? (delta > 0 ? "up" : "down") : (delta > 0 ? "left" : "right");
  const amount = Math.abs(delta);
  return `Scroll ${direction} by ${amount} ${unit}${amount === 1 ? "" : "s"}`;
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
        title: "Move the pointer",
        detail: place(step.position),
        support: profilePlatform === "macos" ? "unverified" : "foreign",
        supportReason: profilePlatform === "macos"
          ? "Works only while your screens are arranged as they were."
          : "This works only on a Mac.",
      };
    case "buttonDown":
    case "buttonUp":
      return {
        title: `${step.type === "buttonDown" ? "Press" : "Let go of"} the ${step.button} button`,
        detail: place(step.position),
        support: profilePlatform === "macos" ? "unverified" : "foreign",
        supportReason: profilePlatform === "macos"
          ? "Works only while your screens are arranged as they were."
          : "This works only on a Mac.",
      };
    case "scroll": {
      const status = step.scroll.support.status;
      return {
        title: scrollTitle(step.scroll),
        detail: place(step.position),
        support: profilePlatform !== "macos" ? "foreign" : status,
        supportReason: profilePlatform !== "macos"
          ? "This works only on a Mac."
          : status === "supported" ? null : step.scroll.support.reason,
      };
    }
    case "wait":
      return {
        title: `Wait ${step.durationMs / 1_000} s`,
        detail: "",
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
  staleTarget: "That window has changed. Refresh the list and choose it again.",
  missingTarget: "That window is gone, or Stage Manager has set it aside. In that case, Shift-click its small picture to show it next to this app. Then refresh the list and choose again.",
  ambiguousTarget: "Two windows look the same, so the right one can’t be told apart. Close one of them, or choose another window.",
  focusRefused: "That app did not let its window come to the front.",
  permissionLost: "Your Mac no longer lets this app bring windows to the front. Turn it on under Accessibility.",
  protectedDestination: "That window is protected, so nothing can be sent to it.",
  unsupported: "Windows can’t be chosen on this computer.",
  backendError: "Your Mac could not check that window.",
};

export function targetSelectionFailureLabel(reason: TargetSelectionFailureKind): string {
  return targetFailureLabels[reason];
}
