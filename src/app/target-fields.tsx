import type { TargetSpec } from "../types";
import { useApp } from "./app-context";
import { isSameWindow, isWindowsTarget, windowState } from "./readiness";
import { Chips } from "./ui";
import { quoted } from "./words";

const NOT_OPEN = "gone";

/** Chooses one open window. The app can list windows with the same title, so those also show their program. */
export function WindowChoice({ label = "Only in one window", target, unconfirmed = false, disabled, onChange }: {
  label?: string; target: TargetSpec; unconfirmed?: boolean; disabled?: boolean; onChange: (target: TargetSpec) => void;
}) {
  const { state, store } = useApp();
  const windows = (state.targets ?? []).filter(isWindowsTarget);
  const titles = windows.map(({ title }) => title);
  const chosen = target.kind === "window" ? windows.findIndex((item) => isSameWindow(target, item)) : -1;
  const gone = target.kind === "window" && chosen < 0;
  return <>
    <Chips label={label} disabled={disabled} value={unconfirmed ? null : chosen >= 0 ? String(chosen) : gone ? NOT_OPEN : null}
      choices={[
        ...(gone ? [{ value: NOT_OPEN, label: `${target.title}${windowState(target, state.targets) === "gone" ? " (not open)" : ""}`, disabled: unconfirmed }] : []),
        ...windows.map((item, index) => ({ value: String(index), label: titles.filter((title) => title === item.title).length > 1 ? `${item.title}, ${item.exeName}, ${item.processId}` : item.title || item.exeName })),
      ]}
      onChange={(value) => {
        const window = windows[Number(value)];
        if (window) onChange({ kind: "window", hwnd: window.hwnd, processId: window.processId, exeName: window.exeName, exePath: window.exePath, processStartedAt: window.processStartedAt, title: window.title });
      }} />
    {state.targets && !windows.length && <p className="mut">No other window is open now.</p>}
    <button type="button" className="b" onClick={() => void store.refreshTargets()}>Look for windows again</button>
  </>;
}

export function TargetFields({ target, unconfirmed, needsWindow, onChange }: { target: TargetSpec; unconfirmed: boolean; needsWindow: boolean; onChange: (target: TargetSpec) => void }) {
  const { state } = useApp();
  const gone = target.kind === "window" && windowState(target, state.targets) === "gone";
  return <>
    {unconfirmed && <p>Your change is back. Choose the window again to save it.</p>}
    <WindowChoice target={target} unconfirmed={unconfirmed} onChange={onChange} />
    {!needsWindow && <Chips label="Or anywhere" value={target.kind === "global" && !unconfirmed} choices={[{ value: true, label: "Whichever window is in front" }]} onChange={() => onChange({ kind: "global" })} />}
    <p className="mut">{target.kind === "global" ? "Nothing checks where the clicks and keys land. Choose a window to be safe."
      : gone ? `${quoted(target.title)} is not open. Open it and look again, or choose another one.`
        : "The app brings this window to the front and stops if you switch to another app. It cannot click in the background."}
    {needsWindow && " A macro that the clock starts always needs a chosen window."}</p>
  </>;
}
