import { useEffect, useRef, useState } from "react";
import { Crosshair } from "lucide-react";
import { invoke } from "./ipc";
import type { ScreenPickMode, ScreenSelection } from "./types";

type SelectionOf<Mode extends ScreenPickMode> = Extract<ScreenSelection, { kind: Mode }>;

const labels: Record<ScreenPickMode, string> = {
  point: "Pick point on screen",
  area: "Pick area on screen",
  color: "Pick color on screen",
};

/** Opens the native full-screen picker. `onPick` is not called when the user cancels. */
export function ScreenPickButton<Mode extends ScreenPickMode>({ mode, disabled, emergencyGeneration, onPick }: {
  mode: Mode;
  disabled: boolean;
  emergencyGeneration: number;
  onPick: (selection: SelectionOf<Mode>) => void;
}) {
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
      const selection = await invoke<SelectionOf<Mode> | null>("pick_from_screen", {
        mode,
        expectedEmergencyGeneration: emergencyGeneration,
      });
      if (selection) latestPick.current?.(selection);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setPicking(false);
    }
  }

  return (
    <div className="screen-picker">
      {/* Not disabled while picking, so that keyboard focus stays on it. */}
      <button className="secondary-button" type="button" disabled={disabled} aria-disabled={picking} onClick={() => void pick()}>
        <Crosshair size={15} /> {picking ? "Picking on screen…" : labels[mode]}
      </button>
      {error && <p className="field-error" role="alert">{error}</p>}
    </div>
  );
}
