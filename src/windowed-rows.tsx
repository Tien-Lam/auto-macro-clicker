import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { ReactNode } from "react";

/** Lists up to this length are always rendered in full. */
export const WINDOWING_THRESHOLD = 200;
export const WINDOW_CHUNK_SIZE = 50;
/** Used only until the first chunk has been measured. */
const ESTIMATED_ROW_HEIGHT = 72;
/** Render well ahead of the viewport so scrolling and tabbing never meet a gap. */
const OVERSCAN = "900px 0px";

/**
 * Render long lists in chunks and keep only the chunks near the viewport in the
 * page. A recording can hold thousands of steps, and drawing every row makes
 * the whole workspace unresponsive.
 */
export function WindowedRows<T>({ items, scrollRootSelector, renderRow, revealIndex }: {
  items: readonly T[];
  /** A row that must be in the page, so that it can be scrolled to. */
  revealIndex?: number;
  scrollRootSelector: string;
  renderRow: (item: T) => ReactNode;
}) {
  const [rowHeight, setRowHeight] = useState(ESTIMATED_ROW_HEIGHT);
  // When a fully drawn list grows past the threshold, the rows that were already
  // on the page start out drawn, so nothing moves under the user.
  const fullyDrawnCount = useRef(0);
  useEffect(() => {
    fullyDrawnCount.current = items.length <= WINDOWING_THRESHOLD ? items.length : 0;
  }, [items.length]);

  if (items.length <= WINDOWING_THRESHOLD) return <>{items.map(renderRow)}</>;
  const chunks: ReactNode[] = [];
  for (let start = 0; start < items.length; start += WINDOW_CHUNK_SIZE) {
    const size = Math.min(WINDOW_CHUNK_SIZE, items.length - start);
    chunks.push(
      <RowChunk
        key={start}
        size={size}
        startsVisible={start === 0 || start < fullyDrawnCount.current}
        forced={revealIndex !== undefined && revealIndex >= start && revealIndex < start + size}
        estimatedRowHeight={rowHeight}
        onFirstMeasure={start === 0 ? setRowHeight : undefined}
        scrollRootSelector={scrollRootSelector}
        render={() => items.slice(start, start + size).map(renderRow)}
      />,
    );
  }
  return <>{chunks}</>;
}

function RowChunk({ size, startsVisible, forced, estimatedRowHeight, onFirstMeasure, scrollRootSelector, render }: {
  size: number;
  /** Only the value at mount counts. */
  startsVisible: boolean;
  forced: boolean;
  estimatedRowHeight: number;
  onFirstMeasure?: (rowHeight: number) => void;
  scrollRootSelector: string;
  render: () => ReactNode;
}) {
  const element = useRef<HTMLDivElement>(null);
  const [startedVisible] = useState(startsVisible);
  const [near, setNear] = useState(startedVisible);
  const [measuredRowHeight, setMeasuredRowHeight] = useState<number | null>(null);
  const sizeRef = useRef(size);
  sizeRef.current = size;

  // The other chunks need a real row height before the first paint.
  useLayoutEffect(() => {
    const height = element.current?.getBoundingClientRect().height ?? 0;
    if (onFirstMeasure && height > 0) onFirstMeasure(height / sizeRef.current);
  }, [onFirstMeasure]);

  useEffect(() => {
    const chunk = element.current;
    if (!chunk) return;
    let rendered = startedVisible;
    const observer = new IntersectionObserver((entries) => {
      const entry = entries[entries.length - 1];
      // Never remove the row that has keyboard focus.
      if (!entry.isIntersecting && chunk.contains(document.activeElement)) return;
      if (rendered && !entry.isIntersecting && entry.boundingClientRect.height > 0) {
        setMeasuredRowHeight(entry.boundingClientRect.height / sizeRef.current);
      }
      rendered = entry.isIntersecting;
      setNear(entry.isIntersecting);
    }, { root: chunk.closest(scrollRootSelector), rootMargin: OVERSCAN });
    observer.observe(chunk);
    return () => observer.disconnect();
  }, [scrollRootSelector, startedVisible]);

  return (
    <div
      ref={element}
      className="row-chunk"
      style={near || forced ? undefined : { height: size * (measuredRowHeight ?? estimatedRowHeight) }}
    >
      {near || forced ? render() : null}
    </div>
  );
}
