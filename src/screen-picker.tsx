import { useEffect, useRef, useState } from "react";
import { useApp } from "./app/app-context";
import { invoke } from "./ipc";
import type { ScreenPickMode, ScreenSelection } from "./types";

type SelectionOf<Mode extends ScreenPickMode> = Extract<ScreenSelection, { kind: Mode }>;

const labels: Record<ScreenPickMode, string> = {
  point: "Pick point on screen",
  area: "Pick area on screen",
  picture: "Mark a picture on screen",
  color: "Pick color on screen",
};

/** What a condition editor needs to offer the picker; null where it is unavailable. */
export type ScreenPickerAccess = { disabled: boolean; emergencyGeneration: number } | null;

/** The `#rrggbb` form that conditions store. */
export function pickedColor({ red, green, blue }: SelectionOf<"color">): string {
  return `#${[red, green, blue].map((channel) => channel.toString(16).padStart(2, "0")).join("")}`;
}

/** Opens the native full-screen picker. `onPick` is not called when the user cancels. */
export function ScreenPickButton<Mode extends ScreenPickMode>({ mode, label = labels[mode], disabled, emergencyGeneration, onPick }: {
  mode: Mode;
  /** Needed when a form has more than one button for the same mode. */
  label?: string;
  disabled: boolean;
  emergencyGeneration: number;
  onPick: (selection: SelectionOf<Mode>) => void;
}) {
  const { store } = useApp();
  const [picking, setPicking] = useState(false);
  const [error, setError] = useState("");
  // The form can change or close while the picker is open.
  const latestPick = useRef<typeof onPick | null>(null);
  useEffect(() => {
    latestPick.current = disabled ? null : onPick;
    return () => { latestPick.current = null; };
  });

  async function pick() {
    if (picking) return;
    setPicking(true);
    setError("");
    try {
      const selection = await store.whileUsingScreen(() => invoke<SelectionOf<Mode> | null>("pick_from_screen", {
        mode,
        expectedEmergencyGeneration: emergencyGeneration,
      }));
      if (selection) latestPick.current?.(selection);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setPicking(false);
    }
  }

  return (
    <div>
      {/* Not disabled while picking, so that keyboard focus stays on it. */}
      <button className="b" type="button" disabled={disabled} aria-disabled={picking} onClick={() => void pick()}>
        {picking ? "Picking on screen…" : label}
      </button>
      {error && <p className="wrong" role="alert">{error}</p>}
    </div>
  );
}
