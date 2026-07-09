import { describe, expect, it } from "vitest";
import {
  createEmptyMacro,
  stepDetail,
  stepTitle,
  targetLabel,
  triggerLabel,
} from "../../src/macro-utils";

describe("macro utilities", () => {
  it("creates a default macro profile", () => {
    const macro = createEmptyMacro("Smoke");

    expect(macro.name).toBe("Smoke");
    expect(macro.target).toEqual({ kind: "global" });
    expect(macro.trigger).toEqual({ kind: "manual" });
    expect(macro.playback.repeatCount).toBe(1);
    expect(macro.steps).toEqual([]);
  });

  it("formats step labels and details", () => {
    const step = {
      type: "keyDown",
      id: "step-1",
      enabled: true,
      delayMs: 20,
      vk: 65,
      scanCode: 30,
      label: "A",
    } as const;

    expect(stepTitle(step)).toBe("Key down A");
    expect(stepDetail(step)).toBe("VK 65 / scan 30");
  });

  it("formats target and trigger labels", () => {
    expect(targetLabel({ kind: "global" })).toBe("Global");
    expect(triggerLabel({ kind: "hotkey", combo: "Ctrl+Alt+P" })).toBe("Ctrl+Alt+P");
  });
});
