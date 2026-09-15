import { RefreshCw } from "lucide-react";

import { capabilitySettingsDestination } from "./capability-remediation";
import type { NativeSafetyState } from "./platform-ux";
import type { CapabilityRequestKind } from "./types";

export function NativeStateStrip({
  states,
  onRetry,
  retryPending = false,
  onRequestCapability,
  onOpenCapabilitySettings,
}: {
  states: NativeSafetyState[];
  onRetry?: () => void;
  retryPending?: boolean;
  onRequestCapability?: (capability: CapabilityRequestKind) => void;
  onOpenCapabilitySettings?: (capability: CapabilityRequestKind) => void;
}) {
  const cleanupUnverified = states.some((item) => item.state === "cleanupUnverified");
  return (
    <div className="native-state-strip" aria-label="Native safety status">
      {states.map((item) => {
        const descriptionId = `native-state-${item.id}-detail`;
        return (
          <div key={item.id} className="native-state-group">
            <span
              className={`native-state ${item.state}`}
              aria-describedby={descriptionId}
            >
              <strong>{item.label}</strong>
              <span>
                {item.state === "ready" ? "Ready" : item.state.replace(/([A-Z])/g, " $1")}
              </span>
              <span id={descriptionId} className="visually-hidden">{item.detail}</span>
            </span>
            {item.state === "notGranted" && item.capability && onRequestCapability && (
              <button
                className="secondary-button native-state-action"
                onClick={() => onRequestCapability(item.capability!)}
              >
                Request {item.label} access
              </button>
            )}
            {item.state === "restartRequired" && item.capability && onOpenCapabilitySettings && (
              <button
                className="secondary-button native-state-action"
                onClick={() => onOpenCapabilitySettings(item.capability!)}
              >
                Open {capabilitySettingsDestination(item.capability)} settings
              </button>
            )}
          </div>
        );
      })}
      {cleanupUnverified && onRetry && (
        <button className="secondary-button" onClick={onRetry} disabled={retryPending}>
          <RefreshCw size={14} className={retryPending ? "spin" : undefined} />
          {retryPending ? "Checking…" : "Retry native status"}
        </button>
      )}
    </div>
  );
}
