import { useEffect, useId, useRef, useState } from "react";
import type { KeyboardEvent, ReactNode, RefObject } from "react";

/** The small parts that every screen is made of. */

export const ICONS = {
  key: "M4 7h16v10H4z M8 11h.01 M12 11h.01 M16 11h.01 M8 14h8",
  click: "M6 4l12 8-5 1.5L10.5 19z",
  text: "M5 6h14 M12 6v12 M9 18h6",
  wait: "M12 5v7l4 3",
  repeat: "M17 4l3 3-3 3 M20 7H8a4 4 0 00-4 4 M7 20l-3-3 3-3 M4 17h12a4 4 0 004-4",
  value: "M7 5c-3 4-3 10 0 14 M17 5c3 4 3 10 0 14 M9.5 9.5l5 5 M14.5 9.5l-5 5",
  move: "M4 18c3-9 6 2 9-5s4-6 7-7",
  wheel: "M12 4a5 5 0 00-5 5v6a5 5 0 0010 0V9a5 5 0 00-5-5z M12 8v3",
  good: "M5 12l5 5 9-10",
  bad: "M12 5v9 M12 18h.01",
  none: "M6 12h12",
  record: "M12 7a5 5 0 100 10 5 5 0 000-10z",
  plus: "M12 5v14 M5 12h14",
  play: "M7 5l11 7-11 7z",
  pause: "M9 6v12 M15 6v12",
  stop: "M7 7h10v10H7z",
  held: "M12 4a8 8 0 100 16 8 8 0 000-16z M12 8v4l3 2",
  back: "M14 6l-6 6 6 6",
  undo: "M8 5L4 9l4 4 M4 9h10a5 5 0 010 10h-3",
  redo: "M16 5l4 4-4 4 M20 9H10a5 5 0 000 10h3",
  star: "M12 4l2.5 5 5.5.8-4 3.9 1 5.5-5-2.6-5 2.6 1-5.5-4-3.9 5.5-.8z",
} as const;
export type IconName = keyof typeof ICONS;

export function Icon({ name, filled = false }: { name: IconName; filled?: boolean }) {
  return <svg className="ic" viewBox="0 0 24 24" aria-hidden="true"><path d={ICONS[name]} fill={filled ? "currentColor" : undefined} /></svg>;
}

export interface Choice<Value> { value: Value; label: string; disabled?: boolean }

/** A few choices side by side, of which one is on. */
export function Chips<Value extends string | number | boolean>({ label, value, choices, onChange, help, disabled, hideLabel = false }: {
  label: string; value: Value | null; choices: readonly Choice<Value>[]; onChange: (value: Value) => void; help?: ReactNode; disabled?: boolean; hideLabel?: boolean;
}) {
  const helpId = useId();
  return <div className="fld" role="group" aria-label={label} aria-describedby={help ? helpId : undefined}>
    {!hideLabel && <span aria-hidden="true">{label}</span>}
    <div className="chips">
      {choices.map((choice) => <button key={String(choice.value)} type="button" className={choice.value === value ? "on" : ""} aria-pressed={choice.value === value} disabled={disabled || choice.disabled}
        onClick={() => { if (choice.value !== value) onChange(choice.value); }}>{choice.label}</button>)}
    </div>
    {help && <p id={helpId} className="mut">{help}</p>}
  </div>;
}

export function Toggle({ label, on, onChange, help, disabled }: { label: string; on: boolean; onChange: (on: boolean) => void; help?: ReactNode; disabled?: boolean }) {
  const helpId = useId();
  return <div>
    <button type="button" role="switch" aria-checked={on} aria-describedby={help ? helpId : undefined} disabled={disabled} className={`tog${on ? " on" : ""}`} onClick={() => onChange(!on)}><i />{label}</button>
    {help && <p id={helpId} className="mut">{help}</p>}
  </div>;
}

/**
 * Keeps what is being typed until it can be used. An entry that cannot be used
 * stays on the screen with the reason, and the macro keeps its last good value.
 */
export function CheckedField({ label, value, read, onChange, help, inputMode, disabled, suggestions, inputRef }: {
  label: string; value: string; help?: ReactNode; inputMode?: "decimal" | "numeric" | "text"; disabled?: boolean; suggestions?: readonly string[]; inputRef?: RefObject<HTMLInputElement>;
  /** Says what is wrong with an entry, or returns null when it can be used. */
  read: (text: string) => string | null;
  onChange: (text: string) => void;
}) {
  const id = useId();
  const [entry, setEntry] = useState<{ text: string; kept: string } | null>(null);
  // A change from somewhere else, such as Undo, wins over an old entry.
  const text = entry && (entry.kept === value || read(entry.text) === null) ? entry.text : value;
  const problem = text === value ? null : read(text);
  return <div className="fld">
    <label htmlFor={id}>{label}</label>
    <input ref={inputRef} id={id} type="text" inputMode={inputMode} autoComplete="off" spellCheck={false} value={text} disabled={disabled} aria-invalid={problem ? true : undefined}
      aria-describedby={[problem && `${id}-problem`, help && `${id}-help`].filter(Boolean).join(" ") || undefined} list={suggestions?.length ? `${id}-list` : undefined}
      onChange={(event) => {
        const next = event.target.value;
        setEntry({ text: next, kept: value });
        if (read(next) === null) onChange(next);
      }}
      onBlur={() => setEntry(null)} />
    {suggestions?.length ? <datalist id={`${id}-list`}>{suggestions.map((item) => <option key={item} value={item} />)}</datalist> : null}
    {problem && <p id={`${id}-problem`} className="wrong">{problem}</p>}
    {help && <p id={`${id}-help`} className="mut">{help}</p>}
  </div>;
}

function readNumber(text: string): number | null {
  const plain = text.trim().replace(",", ".");
  return /^[+-]?(\d+\.?\d*|\.\d+)$/.test(plain) ? Number(plain) : null;
}
const shown = (value: number) => String(Number(value.toFixed(6)));

/** A number in the unit people think in. `unit` is how many stored units one shown unit has, such as 1000 for seconds. */
export function NumberField({ label, value, onChange, min, max, unit = 1, whole = unit === 1, help, disabled }: {
  label: string; value: number; onChange: (value: number) => void; min: number; max: number; unit?: number; whole?: boolean; help?: ReactNode; disabled?: boolean;
}) {
  const stored = (number: number) => unit === 1 ? number : Math.round(number * unit);
  const limits = `Enter ${whole ? "a whole number" : "a number"} from ${(min / unit).toLocaleString("en-US")} to ${(max / unit).toLocaleString("en-US", { maximumFractionDigits: 0 })}.`;
  return <CheckedField label={label} value={shown(value / unit)} help={help} disabled={disabled} inputMode={min < 0 ? "text" : whole ? "numeric" : "decimal"}
    read={(text) => {
      const number = readNumber(text);
      return number === null || (whole && !Number.isInteger(number)) || stored(number) < min || stored(number) > max ? limits : null;
    }}
    onChange={(text) => onChange(stored(readNumber(text)!))} />;
}

export const MAX_TIME_MS = 86_400_000;
export function SecondsField({ min = 0, max = MAX_TIME_MS, ...props }: { label: string; value: number; onChange: (ms: number) => void; min?: number; max?: number; help?: ReactNode; disabled?: boolean }) {
  return <NumberField {...props} min={min} max={Math.max(max, props.value)} unit={1_000} />;
}

export function TextArea({ label, value, onChange, help, disabled }: { label: string; value: string; onChange: (value: string) => void; help?: ReactNode; disabled?: boolean }) {
  const id = useId();
  return <div className="fld">
    <label htmlFor={id}>{label}</label>
    <textarea id={id} value={value} disabled={disabled} aria-describedby={help ? `${id}-help` : undefined} onChange={(event) => onChange(event.target.value)} />
    {help && <p id={`${id}-help`} className="mut">{help}</p>}
  </div>;
}

const FOCUSABLE = "button:not(:disabled), input:not(:disabled), textarea:not(:disabled), a[href]";

/** A question on top of the app. Focus stays in it, and goes back when it closes. */
export function Dialog({ title, note, onClose, closeLabel = "Cancel", children }: { title: string; note?: ReactNode; onClose: () => void; closeLabel?: string; children: ReactNode }) {
  const id = useId();
  const panel = useRef<HTMLDivElement>(null);
  const closer = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const before = document.activeElement;
    closer.current?.focus();
    return () => { if (before instanceof HTMLElement && before.isConnected) before.focus(); };
  }, []);
  function onKeyDown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.stopPropagation();
      onClose();
    }
    if (event.key !== "Tab" || !panel.current) return;
    const items = [...panel.current.querySelectorAll<HTMLElement>(FOCUSABLE)];
    const edge = event.shiftKey ? items[0] : items[items.length - 1];
    if (document.activeElement !== edge) return;
    event.preventDefault();
    (event.shiftKey ? items[items.length - 1] : items[0])?.focus();
  }
  return <div className="veil">
    <div ref={panel} className="dlg" role="dialog" aria-modal="true" aria-labelledby={id} aria-describedby={note ? `${id}-note` : undefined} onKeyDown={onKeyDown}>
      <div className="dh"><h2 id={id}>{title}</h2><button ref={closer} type="button" className="b" onClick={onClose}>{closeLabel}</button></div>
      {note && <p id={`${id}-note`} className="mut">{note}</p>}
      {children}
    </div>
  </div>;
}

export function DialogRow({ title, detail, children }: { title: string; detail: ReactNode; children?: ReactNode }) {
  return <div className="li"><div><b>{title}</b><span className="mut">{detail}</span></div>{children}</div>;
}

/** Puts focus on a heading when a page opens, so that a screen reader starts there. */
export function PageTitle({ children }: { children: ReactNode }) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    const { activeElement } = document;
    if (!activeElement || activeElement === document.body) heading.current?.focus({ preventScroll: true });
  }, []);
  return <h1 ref={heading} tabIndex={-1}>{children}</h1>;
}
