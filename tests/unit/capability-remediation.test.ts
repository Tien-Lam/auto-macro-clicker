import { describe, expect, it, vi } from "vitest";

import {
  capabilitySettingsDestination,
  openCapabilitySettingsRemediation,
} from "../../src/capability-remediation";

describe("capability settings remediation", () => {
  it("maps permission kinds without opening settings during construction", () => {
    const opener = vi.fn(async () => undefined);

    expect(capabilitySettingsDestination("recording")).toBe("Input Monitoring");
    expect(capabilitySettingsDestination("inputPosting")).toBe("Accessibility");
    expect(capabilitySettingsDestination("targetControl")).toBe("Accessibility");
    expect(opener).not.toHaveBeenCalled();
  });

  it("calls the injected opener only from an explicit remediation action", async () => {
    const opener = vi.fn(async () => undefined);

    await expect(openCapabilitySettingsRemediation("recording", opener))
      .resolves.toBe("Input Monitoring");
    expect(opener).toHaveBeenCalledOnce();
    expect(opener).toHaveBeenCalledWith("recording");
  });
});
