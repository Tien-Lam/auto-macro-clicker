import { describe, expect, it } from "vitest";
import {
  EMERGENCY_STOP_STORAGE,
  emergencyStopDisplay,
  hotkeyBlocksTyping,
  isEmergencyStopShortcut,
  parseShortcut,
  shortcutDisplayCombo,
  shortcutIdentity,
  shortcutStorageCombo,
  validateShortcutRegistration,
} from "../../src/shortcut";

describe("platform shortcut contract", () => {
  it("round-trips the emergency identity through native macOS display", () => {
    const shortcut = parseShortcut("Control+Option+Escape", "macos");

    expect(isEmergencyStopShortcut(shortcut)).toBe(true);
    expect(shortcutStorageCombo(shortcut)).toBe(EMERGENCY_STOP_STORAGE);
    expect(shortcutDisplayCombo(shortcut, "macos")).toBe("Control+Option+Escape");
    expect(emergencyStopDisplay("windows")).toBe("Ctrl+Alt+Esc");
    expect(emergencyStopDisplay("macos")).toBe("Control+Option+Escape");
  });

  it("requires the exact emergency modifiers", () => {
    expect(isEmergencyStopShortcut(parseShortcut("Ctrl+Alt+Esc", "windows"))).toBe(true);
    expect(isEmergencyStopShortcut(parseShortcut("Ctrl+Esc", "windows"))).toBe(false);
    expect(isEmergencyStopShortcut(parseShortcut("Ctrl+Alt+Shift+Esc", "windows"))).toBe(false);
    expect(() => parseShortcut("Ctrl+Control+Alt+Esc", "windows"))
      .toThrow("duplicate modifier");
    expect(() => parseShortcut("Ctrl++Alt+Esc", "windows")).toThrow("empty");
    expect(() => validateShortcutRegistration("Control+Option+Escape", "macos"))
      .toThrow("Ctrl+Alt+Esc is reserved");
  });

  it("keeps Command and Windows distinct in storage and registration", () => {
    expect(shortcutIdentity("Command+P", "macos")).toBe("Cmd+P");
    expect(shortcutIdentity("Win+P", "windows")).toBe("Win+P");
    expect(() => parseShortcut("Command+P", "windows")).toThrow("not supported on Windows");
    expect(() => parseShortcut("Win+P", "macos")).toThrow("not supported on macOS");
  });

  it("maps Meta using the declared platform", () => {
    expect(shortcutIdentity("Meta+P", "windows")).toBe("Win+P");
    expect(shortcutIdentity("Meta+P", "macos")).toBe("Cmd+P");
  });

  it("uses canonical identity for conflict matching", () => {
    expect(shortcutIdentity("p + OPTION + control", "macos"))
      .toBe(shortcutIdentity("Ctrl+Alt+P", "macos"));
    expect(shortcutIdentity("Windows+Shift+f12", "windows")).toBe("Shift+Win+F12");
  });

  it("models Function distinctly and fails unsupported registration visibly", () => {
    const shortcut = parseShortcut("Function+F1", "macos");
    expect(shortcutStorageCombo(shortcut)).toBe("Fn+F1");
    expect(shortcutDisplayCombo(shortcut, "macos")).toBe("Function+F1");
    expect(() => validateShortcutRegistration("Fn+F1", "macos"))
      .toThrow("not supported on macOS");
    expect(() => parseShortcut("Fn+F1", "windows")).toThrow("not supported on Windows");
    expect(() => parseShortcut("Command+F0001", "macos")).toThrow("unsupported hotkey key");
  });

  it("leaves existing Windows aliases and key formatting stable", () => {
    expect(shortcutIdentity("Control+Alt+escape", "windows")).toBe("Ctrl+Alt+Esc");
    expect(shortcutIdentity("Win+Shift+PageDown", "windows")).toBe("Shift+Win+PageDown");
    expect(shortcutIdentity("Ctrl+Alt+P", "windows")).toBe("Ctrl+Alt+P");
  });

  it("flags hotkeys that would swallow an ordinary typing key", () => {
    for (const combo of ["A", "shift+a", "7", "Space", "Enter"]) {
      expect(hotkeyBlocksTyping(combo), combo).toBe(true);
    }
    for (const combo of ["Ctrl+A", "Alt+7", "Win+Shift+A", "F6", "PageDown", "Ctrl+", ""]) {
      expect(hotkeyBlocksTyping(combo), combo).toBe(false);
    }
  });
});
