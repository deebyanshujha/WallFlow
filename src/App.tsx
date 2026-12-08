import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { AppStatus, getAdaptiveAccent, getHistory, getStatus, getTrash, Wallpaper } from "./lib/api";
import HomeView from "./views/HomeView";
import HistoryView from "./views/HistoryView";
import SettingsView from "./views/SettingsView";
import TrashView from "./views/TrashView";
import FavoritesView from "./views/FavoritesView";

type Tab = "home" | "history" | "favorites" | "trash" | "settings";

const TABS: { id: Tab; label: string }[] = [
  { id: "home", label: "Overview" },
  { id: "history", label: "History" },
  { id: "favorites", label: "Favorites" },
  { id: "trash", label: "Trash" },
  { id: "settings", label: "Settings" },
];

export default function App() {
  const [tab, setTab] = useState<Tab>("home");
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [history, setHistory] = useState<Wallpaper[]>([]);
  const [visitedFavorites, setVisitedFavorites] = useState(false);
  const [trash, setTrash] = useState<Wallpaper[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const main = useRef<HTMLElement>(null);
  const offsets = useRef<Partial<Record<Tab, number>>>({});
  const activeTab = useRef<Tab>("home");

  const navigate = useCallback((next: Tab) => {
    offsets.current[activeTab.current] = main.current?.scrollTop ?? 0;
    activeTab.current = next;
    if (next === "favorites") setVisitedFavorites(true);
    setTab(next);
  }, []);

  useLayoutEffect(() => {
    if (main.current) main.current.scrollTop = offsets.current[tab] ?? 0;
  }, [tab]);

  const refresh = useCallback(async () => {
    const tab = activeTab.current;
    const requests = [getStatus().then(setStatus)];
    if (tab === "history") requests.push(getHistory().then(setHistory));
    if (tab === "trash") requests.push(getTrash().then(setTrash));
    await Promise.all(requests);
    setError(undefined);
  }, []);

  useEffect(() => { void refresh().catch(e => setError(String(e))); }, [tab, refresh]);

  useEffect(() => {
    // The backend tells us when something changed; we never poll it.
    const unlistenStatus = listen("wallflow://status-changed", () => {
      void refresh().catch(e => setError(String(e)));
    });
    const unlistenNav = listen<string>("wallflow://navigate", (e) => {
      if (e.payload === "settings") navigate("settings");
    });
    return () => {
      void unlistenStatus.then((f) => f());
      void unlistenNav.then((f) => f());
    };
  }, [navigate, refresh]);

  useEffect(() => {
    const theme = status?.settings.theme ?? "system";
    const preference = window.matchMedia("(prefers-color-scheme: dark)");
    const update = () => {
      document.documentElement.dataset.theme = theme === "system"
        ? (preference.matches ? "dark" : "light") : theme;
    };
    update();
    if (theme === "system") {
      preference.addEventListener("change", update);
      return () => preference.removeEventListener("change", update);
    }
  }, [status?.settings.theme]);

  const adaptive = status?.settings.adaptive_appearance;
  const wallpaperId = status?.settings.current_wallpaper_id;
  const defaultRevision = wallpaperId ? undefined : status?.settings.default_revision;
  useEffect(() => {
    const root = document.documentElement;
    const reset = () => {
      delete root.dataset.adaptive;
      root.style.removeProperty("--wallpaper-accent-light");
      root.style.removeProperty("--wallpaper-accent-dark");
    };
    if (!adaptive) {
      reset();
      return;
    }
    let active = true;
    void getAdaptiveAccent().then(accent => {
      if (!active) return;
      if (!accent) return reset();
      root.style.setProperty("--wallpaper-accent-light", accent.light);
      root.style.setProperty("--wallpaper-accent-dark", accent.dark);
      root.dataset.adaptive = "true";
    }, () => { if (active) reset(); });
    return () => { active = false; };
  }, [adaptive, wallpaperId, defaultRevision]);

  if (!status) {
    return <div className="empty" role="status">{error ?? "Starting WallFlow…"}</div>;
  }

  const netLabel = busy || status.network_active ? "Using the internet" : "Idle · no network use";

  return (
    <div className="app">
      <nav className="sidebar">
        <div className="brand">WallFlow</div>
        {TABS.map((t) => (
          <button
            key={t.id}
            className="nav-item"
            aria-current={tab === t.id}
            onClick={() => navigate(t.id)}
          >
            {t.label}
          </button>
        ))}
        <div className="net-badge">
          <span
            className={`dot ${busy || status.network_active ? "active" : ""}`}
          />
          {netLabel}
        </div>
      </nav>

      <main className="main" ref={main}>
        {error && <div className="status-line error" role="alert">{error}</div>}
        {tab === "home" && (
          <HomeView
            status={status}
            busy={busy}
            setBusy={setBusy}
            setStatus={setStatus}
            refresh={refresh}
          />
        )}
        {tab === "history" && (
          <HistoryView
            title="History"
            items={history}
            currentId={status.settings.current_wallpaper_id}
            refresh={refresh}
            setStatus={setStatus}
          />
        )}
        {visitedFavorites && <div hidden={tab !== "favorites"}>
          <FavoritesView active={tab === "favorites"} status={status} refresh={refresh} setStatus={setStatus} />
        </div>}
        {tab === "trash" && (
          <TrashView
            items={trash}
            currentId={status.settings.current_wallpaper_id}
            refresh={refresh}
          />
        )}
        {tab === "settings" && (
          <SettingsView status={status} setStatus={setStatus} refresh={refresh} />
        )}
      </main>
    </div>
  );
}
