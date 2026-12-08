import { useEffect, useState } from "react";
import Thumbnail from "./Thumbnail";
import { Collection, Cycle, CycleSource, CycleStatus, Wallpaper, findWallpapers } from "../lib/api";
import { formatSchedule } from "../lib/format";

export const PERIODS = ["Morning", "Afternoon", "Evening", "Night"] as const;

function clock(minute: number) {
  if (!Number.isFinite(minute)) return "";
  return [Math.floor(minute / 60), minute % 60].map(value => String(value).padStart(2, "0")).join(":");
}

function WallpaperPicker({ value, change }: { value: string; change: (id: string) => void }) {
  const [query, setQuery] = useState("");
  const [items, setItems] = useState<Wallpaper[]>([]);
  const [error, setError] = useState<string>();
  useEffect(() => {
    let active = true;
    const timer = window.setTimeout(() => {
      void findWallpapers(query, value || null).then(result => {
        if (!active) return;
        setItems(result);
        setError(undefined);
      }, e => { if (active) setError(String(e)); });
    }, query ? 180 : 0);
    return () => { active = false; window.clearTimeout(timer); };
  }, [query, value]);

  return <>
    <label className="schedule-field">
      Search saved wallpapers
      <input type="text" value={query} maxLength={100} onChange={event => setQuery(event.target.value)} />
    </label>
    <label className="schedule-field">
      Wallpaper
      <select value={value} onChange={event => change(event.target.value)}>
        <option value="">Choose a wallpaper</option>
        {value && !items.some(w => w.id === value) && <option value={value}>Selected wallpaper</option>}
        {items.map(w => <option key={w.id} value={w.id}>
          {w.category} · {w.author_name ?? w.id}{w.trashed_at !== null ? " (in Trash)" : ""}
        </option>)}
      </select>
    </label>
    {error && <p className="status-line error" role="alert">{error}</p>}
  </>;
}

export default function CycleSettings({ cycle, collections, status, change }: {
  cycle: Cycle;
  collections: Collection[];
  status: CycleStatus | null;
  change: (cycle: Cycle) => void;
}) {
  const [advanced, setAdvanced] = useState(false);
  function changeSource(index: number, source: CycleSource) {
    change({ ...cycle, sources: cycle.sources.map((old, period) => index === period ? source : old) });
  }

  return <>
    {status && <p className="muted" role="status">
      {PERIODS[status.active]} is active. {PERIODS[status.upcoming]} starts {formatSchedule(status.next_at)}.
    </p>}
    <div className="field-row cycle-periods">
      {PERIODS.map((name, index) => {
        const source = cycle.sources[index];
        const image = source.kind === "wallpaper" ? source.id : source.kind === "collection"
          ? collections.find(c => c.id === source.id)?.cover_id : null;
        return <fieldset key={name} className="cycle-period">
          <legend>{name}</legend>
          {image && <Thumbnail key={image} id={image} alt={`${name} wallpaper preview`} />}
          <p className="muted small">{clock(cycle.starts[index])}–{clock(cycle.starts[(index + 1) % 4])}</p>
          <label className="schedule-field">
            Source
            <select value={source.kind} onChange={event => {
              const kind = event.target.value;
              changeSource(index, kind === "wallpaper" ? { kind, id: "" }
                : kind === "collection" ? { kind, id: 0 } : { kind: "automatic" });
            }}>
              <option value="automatic">Automatic</option>
              <option value="wallpaper">Specific wallpaper</option>
              <option value="collection">Collection</option>
            </select>
          </label>
          {source.kind === "wallpaper" && <WallpaperPicker value={source.id}
            change={id => changeSource(index, { kind: "wallpaper", id })} />}
          {source.kind === "collection" && <label className="schedule-field">
            Collection
            <select value={source.id} onChange={e => changeSource(index, { kind: "collection", id: Number(e.target.value) })}>
              <option value={0}>Choose a collection</option>
              {source.id > 0 && !collections.some(c => c.id === source.id) &&
                <option value={source.id}>Collection unavailable</option>}
              {collections.map(c => <option value={c.id} key={c.id}>{c.name}</option>)}
            </select>
          </label>}
          {advanced && <label className="schedule-field">
            Starts at
            <input type="time" value={clock(cycle.starts[index])} onChange={event => {
              if (!event.target.value) return;
              const [hours, minutes] = event.target.value.split(":").map(Number);
              change({ ...cycle, starts: cycle.starts.map((old, period) =>
                index === period ? 60 * hours + minutes : old) });
            }} />
          </label>}
        </fieldset>;
      })}
    </div>
    <button className="btn field" aria-expanded={advanced} onClick={() => setAdvanced(!advanced)}>
      {advanced ? "Hide custom times" : "Customize period times"}
    </button>
  </>;
}
