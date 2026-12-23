import type { MacroPlatform } from "./types";

export const EMERGENCY_STOP_STORAGE = "Ctrl+Alt+Esc";

export type ShortcutModifier =
  | "control"
  | "altOption"
  | "shift"
  | "command"
  | "windows"
  | "function";

export interface ParsedShortcut {
  modifiers: ReadonlySet<ShortcutModifier>;
  key: string;
}

const MODIFIER_ORDER: readonly ShortcutModifier[] = [
  "control",
  "altOption",
  "shift",
  "command",
  "windows",
  "function",
];

export function parseShortcut(combo: string, platform: MacroPlatform): ParsedShortcut {
  const modifiers = new Set<ShortcutModifier>();
  let key: string | null = null;

  for (const rawPart of combo.split("+")) {
    const part = rawPart.trim();
    if (!part) throw new Error("hotkey must not contain an empty key or modifier");
    const normalized = part.toLowerCase();
    const modifier = parseModifier(normalized, platform);
    if (modifier) {
      if (modifiers.has(modifier)) {
        throw new Error(`hotkey contains duplicate modifier '${part}'`);
      }
      modifiers.add(modifier);
      continue;
    }
    if (isForeignModifier(normalized, platform)) {
      throw new Error(`modifier '${part}' is not supported on ${platformName(platform)}`);
    }
    const parsedKey = canonicalKey(normalized);
    if (key !== null) {
      throw new Error("hotkey must contain only one non-modifier key");
    }
    key = parsedKey;
  }

  if (key === null) throw new Error("hotkey must include a key");
  return { modifiers, key };
}

export function shortcutStorageCombo(shortcut: ParsedShortcut): string {
  return formatShortcut(shortcut, {
    control: "Ctrl",
    altOption: "Alt",
    shift: "Shift",
    command: "Cmd",
    windows: "Win",
    function: "Fn",
  });
}

export function shortcutDisplayCombo(
  shortcut: ParsedShortcut,
  platform: MacroPlatform,
): string {
  if (platform === "windows") return shortcutStorageCombo(shortcut);
  const key = shortcut.key === "Esc"
    ? "Escape"
    : shortcut.key === "Enter" ? "Return" : shortcut.key;
  return formatShortcut({ ...shortcut, key }, {
    control: "Control",
    altOption: "Option",
    shift: "Shift",
    command: "Command",
    windows: "Win",
    function: "Function",
  });
}

export function shortcutIdentity(combo: string, platform: MacroPlatform): string {
  return shortcutStorageCombo(parseShortcut(combo, platform));
}

export function isEmergencyStopShortcut(shortcut: ParsedShortcut): boolean {
  return shortcut.key === "Esc"
    && shortcut.modifiers.size === 2
    && shortcut.modifiers.has("control")
    && shortcut.modifiers.has("altOption");
}

const TYPING_KEY = /^([A-Z0-9]|Space|Enter|Tab|Backspace)$/;

/** True when a global Windows hotkey would swallow an ordinary typing key. */
export function hotkeyBlocksTyping(combo: string): boolean {
  try {
    const { modifiers, key } = parseShortcut(combo, "windows");
    return TYPING_KEY.test(key) &&
      !modifiers.has("control") && !modifiers.has("altOption") && !modifiers.has("windows");
  } catch {
    return false;
  }
}

export function validateShortcutRegistration(
  combo: string,
  platform: MacroPlatform,
): ParsedShortcut {
  const shortcut = parseShortcut(combo, platform);
  if (platform === "macos" && shortcut.modifiers.has("function")) {
    throw new Error("Function-modified global shortcuts are not supported on macOS");
  }
  if (isEmergencyStopShortcut(shortcut)) {
    throw new Error(`${EMERGENCY_STOP_STORAGE} is reserved for emergency stop`);
  }
  return shortcut;
}

export function emergencyStopDisplay(platform: MacroPlatform): string {
  return shortcutDisplayCombo(parseShortcut(EMERGENCY_STOP_STORAGE, platform), platform);
}

function formatShortcut(
  shortcut: ParsedShortcut,
  labels: Record<ShortcutModifier, string>,
): string {
  return [
    ...MODIFIER_ORDER
      .filter((modifier) => shortcut.modifiers.has(modifier))
      .map((modifier) => labels[modifier]),
    shortcut.key,
  ].join("+");
}

function parseModifier(
  part: string,
  platform: MacroPlatform,
): ShortcutModifier | null {
  if (part === "ctrl" || part === "control") return "control";
  if (part === "shift") return "shift";
  if (part === "alt") return "altOption";
  if (part === "option" && platform === "macos") return "altOption";
  if ((part === "win" || part === "windows") && platform === "windows") return "windows";
  if ((part === "cmd" || part === "command") && platform === "macos") return "command";
  if (part === "meta") return platform === "macos" ? "command" : "windows";
  if ((part === "fn" || part === "function") && platform === "macos") return "function";
  return null;
}

function isForeignModifier(part: string, platform: MacroPlatform): boolean {
  return platform === "windows"
    ? ["option", "cmd", "command", "fn", "function"].includes(part)
    : ["win", "windows"].includes(part);
}

function platformName(platform: MacroPlatform): string {
  return platform === "windows" ? "Windows" : "macOS";
}

function canonicalKey(key: string): string {
  if (/^[a-z0-9]$/.test(key)) return key.toUpperCase();
  const functionKey = /^f(\d{1,2})$/.exec(key);
  if (functionKey) {
    const number = Number(functionKey[1]);
    if (number >= 1 && number <= 24) return `F${number}`;
  }
  const namedKeys: Record<string, string> = {
    escape: "Esc", esc: "Esc", space: "Space", enter: "Enter", return: "Enter",
    tab: "Tab", backspace: "Backspace", delete: "Delete", del: "Delete",
    insert: "Insert", ins: "Insert", home: "Home", end: "End",
    pageup: "PageUp", pgup: "PageUp", pagedown: "PageDown", pgdn: "PageDown",
    left: "Left", right: "Right", up: "Up", down: "Down",
  };
  const canonical = namedKeys[key];
  if (!canonical) throw new Error(`unsupported hotkey key '${key}'`);
  return canonical;
}
