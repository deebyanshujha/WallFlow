import { FormEvent, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import Thumbnail from "../components/Thumbnail";
import AddToCollectionDialog from "../components/AddToCollectionDialog";
import {
  AppStatus, Collection, CollectionEdit, Settings, editCollection, getCollections, saveSettings,
} from "../lib/api";
import { useWallpaperPages } from "../lib/useWallpaperPages";
import HistoryView from "./HistoryView";

type Panel =
  | { kind: "add"; ids: string[] }
  | { kind: "create"; ids: string[] }
  | { kind: "rename" | "delete"; collection: Collection };

export default function FavoritesView({ active, status, refresh, setStatus }: {
  active: boolean;
  status: AppStatus;
  refresh: () => Promise<void>;
  setStatus: (status: AppStatus) => void;
}) {
  const [section, setSection] = useState<"favorites" | "collections" | number>("favorites");
  const [collections, setCollections] = useState<Collection[]>([]);
  const [selected, setSelected] = useState<Set<string>>();
  const [panel, setPanel] = useState<Panel>();
  const [error, setError] = useState<string>();
  const [feedback, setFeedback] = useState<string>();
  const [working, setWorking] = useState(false);
  const [rotationOrder, setRotationOrder] = useState<Settings["collection_order"]>();
  const heading = useRef<HTMLHeadingElement>(null);
  const offsets = useRef(new Map<typeof section, number>());
  const restore = useRef<number>();
  const collectionId = typeof section === "number" ? section : undefined;
  const current = collections.find(c => c.id === collectionId);
  const library = useWallpaperPages(section === "collections" ? undefined : section, active);

  const load = useCallback(async () => {
    setCollections(await getCollections());
  }, []);

  useEffect(() => { if (active) void load().catch(e => setError(String(e))); }, [active, load]);

  useLayoutEffect(() => {
    if (restore.current === undefined || library.loading) return;
    heading.current?.closest("main")?.scrollTo(0, restore.current);
    restore.current = undefined;
  }, [section, library.loading]);

  const refreshView = useCallback(async () => {
    await Promise.all([refresh(), load(), library.reload()]);
  }, [refresh, load, library.reload]);

  const select = useCallback((id: string) => setSelected(previous => {
    const next = new Set(previous);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    return next;
  }), []);


  function visit(next: typeof section) {
    if (next === section) return;
    offsets.current.set(section, heading.current?.closest("main")?.scrollTop ?? 0);
    restore.current = offsets.current.get(next) ?? 0;
    setSelected(undefined);
    setSection(next);
  }

  async function run(action: () => Promise<void>, message: string) {
    setWorking(true);
    setError(undefined);
    try {
      await action();
      setPanel(undefined);
      setSelected(undefined);
      setFeedback(message);
      await refreshView();
    } catch (e) {
      setError(String(e));
    } finally {
      setWorking(false);
    }
  }

  const selection = selected ? [...selected] : [];
  const removeMembers = (ids: string[]) => {
    if (current && !working) void run(() => editCollection({
      kind: "remove", id: current.id, wallpaper_ids: ids,
    }), "Removed from collection.");
  };

  return <>
    <h1 ref={heading}>{current?.name ?? "Favorites"}</h1>
    <div className="row wrap field">
      <div className="segmented collection-tabs" aria-label="Library views">
        <button className={section === "favorites" ? "active" : ""}
          aria-pressed={section === "favorites"} onClick={() => visit("favorites")}>All favorites</button>
        <button className={section !== "favorites" ? "active" : ""}
          aria-pressed={section !== "favorites"} onClick={() => visit("collections")}>Collections</button>
      </div>
      {section === "collections" && <button className="btn" onClick={() => setPanel({ kind: "create", ids: [] })}>
        New collection
      </button>}
      {section !== "collections" && library.items.length > 0 &&
        <button className="btn" aria-pressed={!!selected}
          onClick={() => setSelected(selected ? undefined : new Set())}>
          {selected ? "Cancel selection" : "Select wallpapers"}
        </button>}
      {selection.length > 0 && <>
        <button className="btn" onClick={() => setPanel({ kind: "add", ids: selection })}>
          Add {selection.length} to collections
        </button>
        {current && <button className="btn"
          disabled={working} onClick={() => removeMembers(selection)}>Remove from this collection</button>}
      </>}
    </div>
    {current && <div className="row wrap field">
      <label className="row collection-order">
        Order
        <select value={rotationOrder ?? status.settings.collection_order}
          onChange={e => setRotationOrder(e.target.value as Settings["collection_order"])}>
          <option value="shuffle">Shuffle</option>
          <option value="sequential">Sequential</option>
        </select>
      </label>
      <button className="btn" disabled={working || !current.count} onClick={() => void run(async () => {
        setStatus(await saveSettings({ ...status.settings, rotation_mode: "collection", collection_id: current.id,
          collection_order: rotationOrder ?? status.settings.collection_order }));
      }, "Collection rotation enabled.")}>Rotate this collection</button>
      <button className="btn" onClick={() => setPanel({ kind: "rename", collection: current })}>Rename</button>
      <button className="btn danger" onClick={() => setPanel({ kind: "delete", collection: current })}>Delete collection</button>
    </div>}
    {error && !panel && <div className="status-line error" role="alert">{error}</div>}
    {library.error && <div className="status-line error" role="alert">
      {library.error} <button className="btn" onClick={() => void library.reload()}>Retry</button>
    </div>}
    {feedback && <div className="status-line" role="status">{feedback}</div>}
    {active && (section === "collections" ? (
      collections.length > 0 ? <div className="grid">
        {collections.map(collection => (
          <button className="tile collection-cover" key={collection.id} onClick={() => visit(collection.id)}>
            {collection.cover_id ? <Thumbnail id={collection.cover_id} alt="" lazy />
              : <div className="thumbnail thumbnail-placeholder" aria-hidden="true" />}
            <div className="meta">
              <strong>{collection.name}</strong>
              <div className="muted small">{collection.count} {collection.count === 1 ? "wallpaper" : "wallpapers"}</div>
            </div>
          </button>
        ))}
      </div> : <div className="empty">Create a collection to group wallpapers you want to keep together.</div>
    ) : library.loading ? <div className="empty" role="status">Loading wallpapers…</div> : (
      <HistoryView key={section} items={library.items} onRange={library.onRange} currentId={status.settings.current_wallpaper_id}
        refresh={refreshView} setStatus={setStatus} selected={selected} select={selected ? select : undefined}
        removeFromCollection={current ? id => removeMembers([id]) : undefined}
        emptyLabel={current ? "This collection is empty. Add wallpapers from Favorites."
          : "Favorite wallpapers appear here and stay available offline."} />
    ))}
    {active && panel?.kind === "add" && <AddToCollectionDialog ids={panel.ids}
      close={() => setPanel(undefined)}
      saved={() => {
        setPanel(undefined);
        setSelected(undefined);
        setFeedback("Added to collections.");
        void refreshView().catch(reason => setError(String(reason)));
      }} />}
    {active && panel && panel.kind !== "add" && <CollectionDialog key={panel.kind} panel={panel} error={error}
      working={working} close={() => { setPanel(undefined); setError(undefined); }}
      submit={edits => void run(async () => {
        for (const edit of edits) await editCollection(edit);
        if (panel.kind === "delete") visit("collections");
      }, panel.kind === "delete" ? "Collection deleted." : "Collection saved.")} />}
  </>;
}

function CollectionDialog({ panel, working, error, close, submit }: {
  panel: Exclude<Panel, { kind: "add" }>;
  working: boolean;
  error?: string;
  close: () => void;
  submit: (edits: CollectionEdit[]) => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [name, setName] = useState(panel.kind === "rename" ? panel.collection.name : "");
  useEffect(() => {
    const element = dialog.current!;
    element.showModal();
    return () => element.close();
  }, []);

  function save(event: FormEvent) {
    event.preventDefault();
    switch (panel.kind) {
      case "create":
        submit([{ kind: "create", name, wallpaper_ids: panel.ids }]);
        break;
      case "rename":
        submit([{ kind: "rename", id: panel.collection.id, name }]);
        break;
      case "delete":
        submit([{ kind: "delete", id: panel.collection.id }]);
        break;
    }
  }

  return <dialog ref={dialog} aria-labelledby="collection-dialog-title"
    onCancel={event => { event.preventDefault(); if (!working) close(); }}>
    <form onSubmit={save}>
      <h2 id="collection-dialog-title">
        {panel.kind === "create" ? "New collection"
          : panel.kind === "rename" ? "Rename collection" : "Delete collection"}
      </h2>
      {error && <div className="status-line error" role="alert">{error}</div>}
      {(panel.kind === "create" || panel.kind === "rename") && <label className="field">
        Name
        <input type="text" autoFocus required maxLength={60} value={name}
          onChange={event => setName(event.target.value)} />
      </label>}
      {panel.kind === "delete" && <p>Delete “{panel.collection.name}”? Its wallpapers stay in your library.</p>}
      <div className="row">
        <button type="button" className="btn" disabled={working} onClick={close}>Cancel</button>
        <button className={panel.kind === "delete" ? "btn danger" : "btn primary"}
          disabled={working || (panel.kind !== "delete" && !name.trim())}>
          {panel.kind === "delete" ? "Delete" : "Save"}
        </button>
      </div>
    </form>
  </dialog>;
}
