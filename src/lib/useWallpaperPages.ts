import { useCallback, useEffect, useRef, useState } from "react";
import { Wallpaper, getCollectionWallpapers, getFavoritesPage } from "./api";

const PAGE_SIZE = 96;
type Library = "favorites" | number;
type Pages = { items: Array<Wallpaper | undefined>; loaded: Set<number> };

export function useWallpaperPages(library: Library | undefined, active: boolean) {
  const pages = useRef(new Map<Library, Pages>());
  const visible = useRef(new Map<Library, [number, number]>());
  const inflight = useRef(new Map<Library, Set<number>>());
  const [, redraw] = useState(0);
  const [error, setError] = useState<string>();

  const load = useCallback(async (key: Library, first: number, last: number) => {
    const requests = inflight.current.get(key) ?? new Set<number>();
    inflight.current.set(key, requests);
    for (let offset = Math.floor(first / PAGE_SIZE) * PAGE_SIZE; offset < last; offset += PAGE_SIZE) {
      const current = pages.current.get(key);
      if (current?.loaded.delete(offset)) {
        current.loaded.add(offset);
        continue;
      }
      if (requests.has(offset)) continue;
      requests.add(offset);
      try {
        const result = key === "favorites" ? await getFavoritesPage(offset) : await getCollectionWallpapers(key, offset);
        if (inflight.current.get(key) !== requests) return;
        const previous = pages.current.get(key);
        const items = previous?.loaded.size ? previous.items.slice(0, result.total) : [];
        items.length = result.total;
        result.items.forEach((item, index) => { items[offset + index] = item; });
        const loaded = new Set([...(previous?.loaded ?? []), offset]);
        while (loaded.size > 8) {
          const oldest = loaded.values().next().value as number;
          loaded.delete(oldest);
          for (let index = oldest; index < oldest + PAGE_SIZE; index++) delete items[index];
        }
        pages.current.delete(key);
        pages.current.set(key, { items, loaded });
        if (pages.current.size > 5) {
          const oldest = pages.current.keys().next().value as Library;
          pages.current.delete(oldest);
          inflight.current.delete(oldest);
        }
        redraw(value => value + 1);
        setError(undefined);
      } catch (e) {
        if (inflight.current.get(key) === requests) setError(String(e));
      } finally {
        requests.delete(offset);
      }
    }
  }, []);

  const onRange = useCallback((first: number, last: number) => {
    if (library === undefined || !active || first >= last) return;
    visible.current.set(library, [first, last]);
    void load(library, first, last);
  }, [library, active, load]);

  const reload = useCallback(async () => {
    if (library === undefined || !active) return;
    const current = pages.current.get(library);
    const [first, last] = visible.current.get(library) ?? [0, 1];
    current?.loaded.clear();
    inflight.current.delete(library);
    await load(library, first, last);
    // If a deletion clamped the scroll position, make its first page available.
    if (first > 0 && (pages.current.get(library)?.items.length ?? 0) <= first) {
      await load(library, 0, 1);
    }
  }, [library, active, load]);

  useEffect(() => { void reload(); }, [reload]);
  const current = library === undefined ? undefined : pages.current.get(library);
  return { items: current?.items ?? [], loading: library !== undefined && !current && !error, reload, onRange, error };
}
