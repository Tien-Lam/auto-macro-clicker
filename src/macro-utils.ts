import type { InputStep, MacroProfile, PlaybackConfig, TargetSpec, TriggerSpec } from "./types";

export function createEmptyMacro(name = "New macro"): MacroProfile {
  const now = new Date().toISOString();
  return {
    id: crypto.randomUUID(),
    name,
    target: { kind: "global" },
    trigger: { kind: "manual" },
    playback: defaultPlayback(),
    steps: [],
    notes: "",
    createdAt: now,
    updatedAt: now,
  };
}

export function defaultPlayback(): PlaybackConfig {
  return {
    repeatCount: 1,
    durationMs: null,
    initialDelayMs: 0,
    repeatDelayMs: 250,
    timingMode: "recorded",
    fixedStepDelayMs: 40,
  };
}

export function stepTitle(step: InputStep): string {
  switch (step.type) {
    case "keyDown":
      return `Key down ${step.label}`;
    case "keyUp":
      return `Key up ${step.label}`;
    case "mouseMove":
      return "Move pointer";
    case "mouseDown":
      return `${capitalize(step.button)} button down`;
    case "mouseUp":
      return `${capitalize(step.button)} button up`;
    case "wheel":
      return step.delta > 0 ? "Wheel up" : "Wheel down";
    case "wait":
      return "Wait";
  }
}

export function stepDetail(step: InputStep): string {
  switch (step.type) {
    case "keyDown":
    case "keyUp":
      return `VK ${step.vk} / scan ${step.scanCode}`;
    case "mouseMove":
      return `${step.x}, ${step.y}`;
    case "mouseDown":
    case "mouseUp":
      return `${step.x}, ${step.y}`;
    case "wheel":
      return `${step.delta} at ${step.x}, ${step.y}`;
    case "wait":
      return `${step.durationMs} ms`;
  }
}

export function targetLabel(target: TargetSpec): string {
  if (target.kind === "global") {
    return "Global";
  }
  return `${target.title} · ${target.exeName}`;
}

export function triggerLabel(trigger: TriggerSpec): string {
  switch (trigger.kind) {
    case "manual":
      return "Manual";
    case "hotkey":
      return trigger.combo || "Hotkey";
    case "gamepadButton":
      return trigger.button || "Gamepad";
  }
}

function capitalize(value: string): string {
  return value.slice(0, 1).toUpperCase() + value.slice(1);
}
