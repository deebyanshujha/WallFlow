import { useEffect, useState } from "react";
import { Collection, getWallpaperCollections, Wallpaper } from "../lib/api";
import { formatBytes, formatDate } from "../lib/format";
import GalleryDialog from "./GalleryDialog";
import Thumbnail from "./Thumbnail";

export default function WallpaperDetails({ wallpaper, close }: { wallpaper: Wallpaper; close: () => void }) {
  const [collections, setCollections] = useState<Array<Pick<Collection, "id" | "name">>>();
  const [error, setError] = useState<string>();
  useEffect(() => {
    let active = true;
    void getWallpaperCollections(wallpaper.id).then(
      result => { if (active) setCollections(result); },
      reason => { if (active) setError(String(reason)); },
    );
    return () => { active = false; };
  }, [wallpaper.id]);

  return <GalleryDialog title={wallpaper.category || "Wallpaper details"} close={close}>
    <div className="gallery-details-preview"><Thumbnail id={wallpaper.id} alt={wallpaper.category || "Wallpaper"} /></div>
    <dl className="gallery-details">
      <dt>Resolution</dt><dd>{wallpaper.width} × {wallpaper.height}</dd>
      {wallpaper.source_width > 0 && wallpaper.source_height > 0 && <>
        <dt>Original resolution</dt><dd>{wallpaper.source_width} × {wallpaper.source_height}</dd>
      </>}
      <dt>File size</dt><dd>{formatBytes(wallpaper.bytes)}</dd>
      <dt>Downloaded</dt><dd>{formatDate(wallpaper.downloaded_at)}</dd>
      <dt>Provider</dt><dd>{wallpaper.provider}</dd>
      {wallpaper.author_name && <><dt>Photographer</dt><dd>{wallpaper.author_name}</dd></>}
      {wallpaper.trashed_at !== null && <><dt>Moved to Trash</dt><dd>{formatDate(wallpaper.trashed_at)}</dd></>}
      <dt>Collections</dt><dd>{error ?? (collections ? collections.map(c => c.name).join(", ") || "None" : "Loading…")}</dd>
    </dl>
    <div className="row"><button type="button" className="btn" onClick={close}>Close</button></div>
  </GalleryDialog>;
}
