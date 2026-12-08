import { memo, useCallback, useRef, useState } from "react";
import {
  AppStatus, Wallpaper, deleteWallpaper, setWallpaperById, toggleFavorite,
} from "../lib/api";
import AddToCollectionDialog from "../components/AddToCollectionDialog";
import GalleryDialog from "../components/GalleryDialog";
import GalleryMenu, { GalleryAction } from "../components/GalleryMenu";
import Thumbnail from "../components/Thumbnail";
import WallpaperDetails from "../components/WallpaperDetails";
import WallpaperGrid from "../components/WallpaperGrid";

interface Props {
  title?: string;
  items: Array<Wallpaper | undefined>;
  currentId: string | null;
  refresh: () => Promise<void>;
  setStatus?: (s: AppStatus) => void;
  selected?: Set<string>;
  select?: (id: string) => void;
  removeFromCollection?: (id: string) => void;
  emptyLabel?: string;
  onRange?: (first: number, last: number) => void;
  trash?: boolean;
}

type Action = "favorite" | "apply" | "delete";
type Menu = { wallpaper: Wallpaper; x: number; y: number };
type Panel = { wallpaper: Wallpaper; kind: "details" | "add" | "delete" };

function favoriteLabel(wallpaper: Wallpaper) {
  return wallpaper.is_favorite ? "Remove from favorites" : "Add to favorites";
}

const WallpaperTile = memo(function WallpaperTile({ wallpaper, current, selected, select, trash, action, openMenu }: {
  wallpaper: Wallpaper;
  current: boolean;
  selected?: boolean;
  select?: (id: string) => void;
  trash: boolean;
  action: (kind: Action, wallpaper: Wallpaper) => void;
  openMenu: (menu: Menu, button: HTMLElement | null) => void;
}) {
  const tile = useRef<HTMLDivElement>(null);
  function showMenu(x: number, y: number) {
    const focused = document.activeElement;
    const button = focused instanceof HTMLElement && tile.current?.contains(focused)
      ? focused : tile.current?.querySelector<HTMLElement>("button:enabled") ?? null;
    openMenu({ wallpaper, x, y }, button);
  }

  return (
    <div ref={tile} className="wallpaper-tile"
      onContextMenu={event => {
        event.preventDefault();
        const bounds = event.currentTarget.getBoundingClientRect();
        showMenu(event.clientX || bounds.left + 10, event.clientY || bounds.top + 10);
      }}
      onKeyDown={event => {
        if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
        event.preventDefault();
        const bounds = event.currentTarget.getBoundingClientRect();
        showMenu(bounds.left + 10, bounds.top + 10);
      }}>
      <Thumbnail id={wallpaper.id} alt={wallpaper.category || "Wallpaper"} />
      {select && <label className="wallpaper-selection">
        <input type="checkbox" checked={selected ?? false}
          onChange={() => select(wallpaper.id)} aria-label={`Select ${wallpaper.category || "wallpaper"}`} />
      </label>}
      <div className="wallpaper-overlay">
        {trash ? <button className="wallpaper-action wallpaper-apply" type="button"
          onClick={() => action("favorite", wallpaper)}>Restore</button> : <>
          <button className="wallpaper-action wallpaper-apply" type="button" disabled={current}
            onClick={() => action("apply", wallpaper)}>
            {current ? "In use" : "Apply wallpaper"}
          </button>
          <button className="wallpaper-action wallpaper-favorite" type="button"
            aria-label={favoriteLabel(wallpaper)} title={favoriteLabel(wallpaper)}
            onClick={() => action("favorite", wallpaper)}>
            <span aria-hidden="true">{wallpaper.is_favorite ? "★" : "☆"}</span>
          </button>
        </>}
      </div>
    </div>
  );
});

export default function HistoryView({
  title, items, currentId, refresh, setStatus, selected, select, removeFromCollection, onRange, trash = false,
  emptyLabel = "Nothing here yet. Downloaded wallpapers appear here and stay available offline.",
}: Props) {
  const [error, setError] = useState<string>();
  const [menu, setMenu] = useState<Menu>();
  const [panel, setPanel] = useState<Panel>();
  const [deleting, setDeleting] = useState(false);
  const menuOrigin = useRef<HTMLElement | null>(null);

  const action = useCallback(async (kind: Action, wallpaper: Wallpaper) => {
    setError(undefined);
    try {
      if (kind === "favorite") await toggleFavorite(wallpaper.id, !wallpaper.is_favorite);
      if (kind === "apply") setStatus?.(await setWallpaperById(wallpaper.id));
      if (kind === "delete") await deleteWallpaper(wallpaper.id);
      await refresh();
    } catch (reason) {
      setError(String(reason));
    }
  }, [refresh, setStatus]);

  const openMenu = useCallback((next: Menu, button: HTMLElement | null) => {
    menuOrigin.current = button;
    setMenu(next);
  }, []);
  const closeMenu = useCallback((restoreFocus = true) => {
    if (restoreFocus) menuOrigin.current?.focus({ preventScroll: true });
    setMenu(undefined);
  }, []);

  function menuItems(wallpaper: Wallpaper): GalleryAction[] {
    const current = wallpaper.id === currentId;
    const favorites = { label: favoriteLabel(wallpaper), run: () => void action("favorite", wallpaper) };
    const details = { label: "Wallpaper details", run: () => setPanel({ wallpaper, kind: "details" }) };
    const permanentlyDelete = {
      label: "Delete permanently", danger: true, disabled: current,
      run: () => setPanel({ wallpaper, kind: "delete" }),
    };
    if (trash) return [
      { label: "Restore", run: () => void action("favorite", wallpaper) },
      details,
      permanentlyDelete,
    ];
    const actions: GalleryAction[] = [
      { label: "Apply wallpaper", disabled: current, run: () => void action("apply", wallpaper) },
      { label: "Add to collection", run: () => setPanel({ wallpaper, kind: "add" }) },
      favorites,
      details,
    ];
    if (removeFromCollection) actions.push({
      label: "Remove from collection", run: () => removeFromCollection(wallpaper.id),
    });
    if (wallpaper.is_favorite) actions.push({
      label: "Move to Trash", danger: true, disabled: current, run: () => void action("favorite", wallpaper),
    });
    else if (!removeFromCollection) actions.push(permanentlyDelete);
    return actions;
  }

  return <>
    {title && <h1>{title}</h1>}
    {error && <div className="status-line error" role="alert">{error}</div>}
    {items.length === 0 ? <div className="empty">{emptyLabel}</div> :
      <WallpaperGrid items={items} onRange={onRange} render={wallpaper => (
        <WallpaperTile wallpaper={wallpaper} current={wallpaper.id === currentId} action={action}
          selected={selected?.has(wallpaper.id)} select={select} openMenu={openMenu} trash={trash} />
      )} />}
    {menu && <GalleryMenu point={menu} items={menuItems(menu.wallpaper)} close={closeMenu} />}
    {panel?.kind === "details" && <WallpaperDetails wallpaper={panel.wallpaper} close={() => setPanel(undefined)} />}
    {panel?.kind === "add" && <AddToCollectionDialog ids={[panel.wallpaper.id]} close={() => setPanel(undefined)}
      saved={() => {
        setPanel(undefined);
        void refresh().catch(reason => setError(String(reason)));
      }} />}
    {panel?.kind === "delete" && <GalleryDialog title="Delete wallpaper permanently"
      close={() => { if (!deleting) setPanel(undefined); }}>
      <p>Delete this wallpaper and its saved file?</p>
      <div className="row">
        <button type="button" className="btn" disabled={deleting} onClick={() => setPanel(undefined)}>Cancel</button>
        <button type="button" className="btn danger" disabled={deleting} onClick={() => {
          setDeleting(true);
          void action("delete", panel.wallpaper).finally(() => { setDeleting(false); setPanel(undefined); });
        }}>Delete permanently</button>
      </div>
    </GalleryDialog>}
  </>;
}
