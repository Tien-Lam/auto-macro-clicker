type KeyPress = Pick<KeyboardEvent, "key" | "altKey" | "ctrlKey" | "metaKey" | "shiftKey">;

/** Whether Windows would answer this key press by selecting the window's menu bar. */
export function selectsWindowMenu(event: KeyPress): boolean {
  if (event.key === "Alt") return true;
  return event.key === "F10" && !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey;
}

/**
 * This app has no menu bar. Selecting it anyway shows nothing and stops the
 * whole interface until Esc is pressed, so keep these keys from Windows.
 * Combinations such as Alt+Tab and Alt+F4 are not affected.
 */
export function ignoreWindowMenuKeys(target: Window): void {
  if (!target.navigator.userAgent.includes("Windows")) return;
  const ignore = (event: KeyboardEvent) => {
    if (selectsWindowMenu(event)) event.preventDefault();
  };
  target.addEventListener("keydown", ignore, true);
  target.addEventListener("keyup", ignore, true);
}
