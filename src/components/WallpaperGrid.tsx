import { KeyboardEvent, ReactNode, useLayoutEffect, useRef, useState } from "react";
import { Wallpaper } from "../lib/api";

const MIN_WIDTH = 210;

function rowEdge(row: number, height: number, scale: number) {
  return Math.round(row * height * scale) / scale;
}

export default function WallpaperGrid({ items, render, onRange }: {
  items: Array<Wallpaper | undefined>;
  render: (wallpaper: Wallpaper) => ReactNode;
  onRange?: (first: number, last: number) => void;
}) {
  const grid = useRef<HTMLDivElement>(null);
  const [range, setRange] = useState({ columns: 1, height: 118, scale: 1, first: 0, last: 0 });
  const [focused, setFocused] = useState<string>();
  const nextFocus = useRef<{ position: number; backwards: boolean }>();
  const { columns, height, scale, first, last } = range;

  useLayoutEffect(() => {
    const element = grid.current!;
    const scroller = element.closest("main")!;
    let frame = 0;
    const measure = () => {
      frame = 0;
      const bounds = element.getBoundingClientRect();
      if (!bounds.width) return;
      const columns = Math.max(1, Math.floor(bounds.width / MIN_WIDTH));
      const height = (bounds.width / columns) * 9 / 16;
      const scale = window.devicePixelRatio;
      const top = scroller.getBoundingClientRect().top - bounds.top;
      const first = Math.max(0, Math.floor(top / height) - 1);
      const last = Math.max(0, Math.ceil((top + scroller.clientHeight) / height) + 1);
      setRange(old => old.columns === columns && old.height === height && old.scale === scale &&
        old.first === first && old.last === last ? old : { columns, height, scale, first, last });
    };
    const schedule = () => { if (!frame) frame = requestAnimationFrame(measure); };
    measure();
    const observer = new ResizeObserver(schedule);
    observer.observe(scroller);
    observer.observe(element);
    // A zoom or monitor change can alter physical rounding with the same CSS width.
    const watchScale = () => {
      media?.removeEventListener("change", watchScale);
      media = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
      media.addEventListener("change", watchScale);
      schedule();
    };
    let media: MediaQueryList | undefined;
    watchScale();
    scroller.addEventListener("scroll", schedule, { passive: true });
    return () => {
      cancelAnimationFrame(frame);
      media?.removeEventListener("change", watchScale);
      observer.disconnect();
      scroller.removeEventListener("scroll", schedule);
    };
  }, []);

  useLayoutEffect(() => {
    const pending = nextFocus.current;
    if (!pending) return;
    const card = grid.current?.querySelector<HTMLElement>(`[aria-posinset="${pending.position + 1}"]`);
    if (!card) return;
    const controls = card.querySelectorAll<HTMLElement>("button:enabled, input:enabled");
    controls[pending.backwards ? controls.length - 1 : 0]?.focus({ preventScroll: true });
    nextFocus.current = undefined;
  });

  useLayoutEffect(() => {
    onRange?.(Math.min(first * columns, items.length), Math.min(last * columns, items.length));
  }, [first, last, columns, items.length, onRange]);

  const rowCount = Math.ceil(items.length / columns);
  const rows = Array.from({ length: Math.max(0, Math.min(rowCount, last) - first) }, (_, i) => first + i);
  const retainedPosition = focused ? items.findIndex(item => item?.id === focused) : -1;
  const retainedRow = Math.floor(retainedPosition / columns);
  if (retainedRow >= 0 && !rows.includes(retainedRow)) {
    rows.push(retainedRow);
    rows.sort((a, b) => a - b);
  }

  function navigate(event: KeyboardEvent<HTMLDivElement>, position: number) {
    if (event.defaultPrevented || event.key !== "Tab") return;
    const controls = Array.from(event.currentTarget.querySelectorAll("button:enabled, input:enabled"));
    const backwards = event.shiftKey;
    if (event.target !== controls[backwards ? 0 : controls.length - 1]) return;
    const neighbor = position + (backwards ? -1 : 1);
    if (neighbor < 0 || neighbor >= items.length) return;
    const row = Math.floor(neighbor / columns);
    if (items[neighbor] && rows.includes(row)) return;
    event.preventDefault();
    nextFocus.current = { position: neighbor, backwards };
    if (!items[neighbor]) onRange?.(neighbor, neighbor + 1);
    const scroller = grid.current!.closest("main")!;
    scroller.scrollTop += grid.current!.getBoundingClientRect().top -
      scroller.getBoundingClientRect().top + rowEdge(row, height, scale);
  }

  return <div className="wallpaper-grid" role="list" ref={grid} aria-label="Wallpapers"
    style={{ height: rowEdge(rowCount, height, scale), "--gallery-columns": columns } as React.CSSProperties}>
    {rows.map(row => {
      const top = rowEdge(row, height, scale);
      const start = row * columns;
      return <div key={row} className="wallpaper-row" role="presentation"
        style={{ top, height: rowEdge(row + 1, height, scale) - top }}>
        {Array.from({ length: Math.min(columns, items.length - start) }, (_, index) => {
          const item = items[start + index];
          return item ? (
          <div key={item.id} className="wallpaper-cell" data-wallpaper={item.id} role="listitem"
            aria-setsize={items.length} aria-posinset={start + index + 1}
            onFocus={() => setFocused(item.id)}
            onBlur={event => {
              if (!event.currentTarget.contains(event.relatedTarget)) setFocused(undefined);
            }}
            onKeyDown={event => navigate(event, start + index)}>
            {render(item)}
          </div>
          ) : <div key={index} className="wallpaper-cell" aria-hidden="true" />;
        })}
      </div>;
    })}
  </div>;
}
