import { FormEvent, useEffect, useState } from "react";
import { Collection, editCollection, getCollections, getWallpaperCollections } from "../lib/api";
import GalleryDialog from "./GalleryDialog";

export default function AddToCollectionDialog({ ids, close, saved }: {
  ids: string[];
  close: () => void;
  saved: () => void;
}) {
  const [collections, setCollections] = useState<Collection[]>();
  const [memberships, setMemberships] = useState<number[]>([]);
  const [checked, setChecked] = useState<number[]>([]);
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string>();

  useEffect(() => {
    let active = true;
    void Promise.all([getCollections(), ids.length === 1 ? getWallpaperCollections(ids[0]) : []])
      .then(([all, current]) => {
        if (!active) return;
        setCollections(all);
        setMemberships(current.map(collection => collection.id));
      }, reason => { if (active) setError(String(reason)); });
    return () => { active = false; };
  }, [ids]);

  async function save(event: FormEvent) {
    event.preventDefault();
    setWorking(true);
    setError(undefined);
    try {
      await editCollection(creating
        ? { kind: "create", name, wallpaper_ids: ids }
        : { kind: "add", collection_ids: checked, wallpaper_ids: ids });
      saved();
    } catch (reason) {
      setError(String(reason));
      setWorking(false);
    }
  }

  return <GalleryDialog title={creating ? "New collection" : "Add to collections"} close={() => { if (!working) close(); }}>
    <form onSubmit={save}>
      {error && <div className="status-line error" role="alert">{error}</div>}
      {creating ? <label className="field schedule-field">
        Name <input type="text" autoFocus required maxLength={60} value={name}
          onChange={event => setName(event.target.value)} />
      </label> : <div className="collection-options field">
        {collections?.map(collection => <label className="toggle" key={collection.id}>
          <input type="checkbox" checked={checked.includes(collection.id) || memberships.includes(collection.id)}
            disabled={memberships.includes(collection.id)}
            onChange={event => setChecked(event.target.checked ? [...checked, collection.id]
              : checked.filter(id => id !== collection.id))} />
          {collection.name}
          {memberships.includes(collection.id) && <span className="muted small">Already added</span>}
        </label>)}
        <button type="button" className="btn" disabled={working} onClick={() => { setError(undefined); setCreating(true); }}>
          New collection
        </button>
      </div>}
      <div className="row">
        <button type="button" className="btn" disabled={working} onClick={close}>Cancel</button>
        <button className="btn primary" disabled={working || (creating ? !name.trim() : !checked.length)}>
          {creating ? "Save" : "Add"}
        </button>
      </div>
    </form>
  </GalleryDialog>;
}
