import { useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";

/** Lists up to this length are always rendered in full. */
export const WINDOWING_THRESHOLD = 200;
export const WINDOW_CHUNK_SIZE = 50;
/** Used until a chunk has been measured; scroll anchoring absorbs the difference. */
const ESTIMATED_ROW_HEIGHT = 72;
/** Render well ahead of the viewport so scrolling and tabbing never meet a gap. */
const OVERSCAN = "900px 0px";

/**
 * Render long lists in chunks and keep only the chunks near the viewport in the
 * page. A recording can hold thousands of steps, and drawing every row makes
 * the whole workspace unresponsive.
 */
export function WindowedRows<T>({ items, scrollRootSelector, renderRow }: {
  items: readonly T[];
  scrollRootSelector: string;
  renderRow: (item: T) => ReactNode;
}) {
  if (items.length <= WINDOWING_THRESHOLD) return <>{items.map(renderRow)}</>;
  const chunks: ReactNode[] = [];
  for (let start = 0; start < items.length; start += WINDOW_CHUNK_SIZE) {
    const size = Math.min(WINDOW_CHUNK_SIZE, items.length - start);
    chunks.push(
      <RowChunk
        key={start}
        size={size}
        startsVisible={start === 0}
        scrollRootSelector={scrollRootSelector}
        render={() => items.slice(start, start + size).map(renderRow)}
      />,
    );
  }
  return <>{chunks}</>;
}

function RowChunk({ size, startsVisible, scrollRootSelector, render }: {
  size: number;
  startsVisible: boolean;
  scrollRootSelector: string;
  render: () => ReactNode;
}) {
  const element = useRef<HTMLDivElement>(null);
  const [near, setNear] = useState(startsVisible);
  const [measuredRowHeight, setMeasuredRowHeight] = useState(ESTIMATED_ROW_HEIGHT);
  const sizeRef = useRef(size);
  sizeRef.current = size;

  useEffect(() => {
    const chunk = element.current;
    if (!chunk) return;
    let rendered = startsVisible;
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
  }, [scrollRootSelector, startsVisible]);

  return (
    <div
      ref={element}
      className="row-chunk"
      style={near ? undefined : { height: size * measuredRowHeight }}
    >
      {near ? render() : null}
    </div>
  );
}
