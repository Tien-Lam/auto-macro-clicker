import type { CapabilityRequestKind } from "./types";

export type CapabilitySettingsDestination = "Input Monitoring" | "Accessibility";

export function capabilitySettingsDestination(
  capability: CapabilityRequestKind,
): CapabilitySettingsDestination {
  return capability === "recording" ? "Input Monitoring" : "Accessibility";
}

export async function openCapabilitySettingsRemediation(
  capability: CapabilityRequestKind,
  opener: (capability: CapabilityRequestKind) => Promise<void>,
): Promise<CapabilitySettingsDestination> {
  await opener(capability);
  return capabilitySettingsDestination(capability);
}
