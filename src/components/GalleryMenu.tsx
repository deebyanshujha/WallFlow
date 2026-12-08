import { useEffect, useLayoutEffect, useRef } from "react";
import { createPortal } from "react-dom";

export interface GalleryAction {
  label: string;
  run: () => void;
  disabled?: boolean;
  danger?: boolean;
}

export default function GalleryMenu({ point, items, close }: {
  point: { x: number; y: number };
  items: GalleryAction[];
  close: (restoreFocus?: boolean) => void;
}) {
  const menu = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const element = menu.current!;
    const inset = 6;
    element.style.left = `${Math.max(inset, Math.min(point.x, innerWidth - element.offsetWidth - inset))}px`;
    element.style.top = `${Math.max(inset, Math.min(point.y, innerHeight - element.offsetHeight - inset))}px`;
    element.querySelector<HTMLElement>("button:enabled")?.focus({ preventScroll: true });
  }, [point]);

  useEffect(() => {
    const dismiss = () => close(false);
    window.addEventListener("resize", dismiss);
    window.addEventListener("blur", dismiss);
    document.addEventListener("scroll", dismiss, true);
    return () => {
      window.removeEventListener("resize", dismiss);
      window.removeEventListener("blur", dismiss);
      document.removeEventListener("scroll", dismiss, true);
    };
  }, [close]);

  return createPortal(<div className="gallery-menu-layer"
    onContextMenu={event => { event.preventDefault(); event.stopPropagation(); close(); }}
    onClick={event => { if (event.target === event.currentTarget) close(); }}
    onWheel={event => { if (event.target === event.currentTarget) close(false); }}>
    <div ref={menu} role="menu" aria-label="Wallpaper actions" className="gallery-menu"
      onKeyDown={event => {
        if (event.key === "Escape" || event.key === "Tab") {
          if (event.key === "Escape") event.preventDefault();
          close();
          return;
        }
        if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
        event.preventDefault();
        const buttons = Array.from(menu.current!.querySelectorAll<HTMLElement>("button:enabled"));
        const index = buttons.indexOf(document.activeElement as HTMLElement);
        const next = event.key === "Home" ? 0 : event.key === "End" ? buttons.length - 1
          : (index + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length;
        buttons[next]?.focus();
      }}>
      {items.map(action => <button key={action.label} role="menuitem" type="button" tabIndex={-1}
        disabled={action.disabled} className={action.danger ? "danger" : undefined} onClick={() => {
          close();
          action.run();
        }}>
        {action.label}
      </button>)}
    </div>
  </div>, document.body);
}
