import { describe, expect, it } from "vitest";
import { selectsWindowMenu } from "../../src/window-menu-keys";

const press = (key: string, modifiers = {}) => ({ key, altKey: false, ctrlKey: false, metaKey: false, shiftKey: false, ...modifiers });

describe("selectsWindowMenu", () => {
  it("matches Alt and plain F10", () => {
    expect(selectsWindowMenu(press("Alt", { altKey: true }))).toBe(true);
    expect(selectsWindowMenu(press("Alt"))).toBe(true);
    expect(selectsWindowMenu(press("F10"))).toBe(true);
  });

  it("leaves other keys and combinations alone", () => {
    expect(selectsWindowMenu(press("F4", { altKey: true }))).toBe(false);
    expect(selectsWindowMenu(press("F10", { shiftKey: true }))).toBe(false);
    expect(selectsWindowMenu(press("AltGraph"))).toBe(false);
    expect(selectsWindowMenu(press("a"))).toBe(false);
  });
});
