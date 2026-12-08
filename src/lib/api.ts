import { invoke } from "@tauri-apps/api/core";
import { convertFileSrc } from "@tauri-apps/api/core";
import { appLocalDataDir, join } from "@tauri-apps/api/path";

export interface Wallpaper {
  id: string;
  provider: string;
  remote_id: string;
  file_name: string;
  width: number;
  height: number;
  source_width: number;
  source_height: number;
  format: string;
  bytes: number;
  downloaded_at: number;
  category: string;
  author_name: string | null;
  author_url: string | null;
  source_url: string | null;
  is_favorite: boolean;
  last_used_at: number | null;
  nsfw: boolean;
  /** Set while a removed favorite is waiting in the trash. */
  trashed_at: number | null;
}

export interface Settings {
  provider: string;
  /** "category" uses `category`; "search" uses `search_query`. */
  source_mode: "category" | "search" | "automatic";
  /** Empty means "anything". */
  category: string;
  search_query: string;
  interval_hours: number;
  preferred_hour: number;
  keep_recent: number;
  max_storage_mb: number;
  start_with_windows: boolean;
  theme: string;
  default_wallpaper_path: string | null;
  next_change_at: number;
  current_wallpaper_id: string | null;
  /** Wallhaven with a key may return sketchy/NSFW; also gates the cache. */
  allow_nsfw: boolean;
  rotation_mode: "interval" | "collection" | "dynamic";
  collection_id: number | null;
  collection_order: "shuffle" | "sequential";
  adaptive_appearance: boolean;
  default_revision: number;
  cycle: Cycle;
  personalized: boolean;
}

export type CycleSource =
  | { kind: "automatic" }
  | { kind: "wallpaper"; id: string }
  | { kind: "collection"; id: number };

export interface Cycle {
  starts: number[];
  sources: CycleSource[];
}

export interface CycleStatus {
  active: number;
  upcoming: number;
  next_at: number;
}

export interface Collection {
  id: number;
  name: string;
  count: number;
  cover_id: string | null;
}

export interface WallpaperPage {
  items: Wallpaper[];
  total: number;
}

export type CollectionEdit =
  | { kind: "create"; name: string; wallpaper_ids: string[] }
  | { kind: "rename"; id: number; name: string }
  | { kind: "delete"; id: number }
  | { kind: "add"; collection_ids: number[]; wallpaper_ids: string[] }
  | { kind: "remove"; id: number; wallpaper_ids: string[] };

export interface AppStatus {
  settings: Settings;
  current: Wallpaper | null;
  network_active: boolean;
  last_message: string | null;
  last_error: string | null;
  storage_used_bytes: number;
  /** The part of storage the size budget applies to: not favorites or trash. */
  history_bytes: number;
  wallpaper_count: number;
  screen_width: number;
  screen_height: number;
  has_api_key: boolean;
  cycle_status: CycleStatus | null;
}

export const getStatus = () => invoke<AppStatus>("get_status");
export const getAdaptiveAccent = () => invoke<{ light: string; dark: string } | null>("get_adaptive_accent");
export const getHistory = () => invoke<Wallpaper[]>("get_history");
export const getFavoritesPage = (offset: number) => invoke<WallpaperPage>("get_favorites_page", { offset });
export const getTrash = () => invoke<Wallpaper[]>("get_trash");
export const findWallpapers = (query: string, selected: string | null) =>
  invoke<Wallpaper[]>("find_wallpapers", { query, selected });
export const getCollections = () => invoke<Collection[]>("get_collections");
export const getWallpaperCollections = (id: string) =>
  invoke<Array<Pick<Collection, "id" | "name">>>("get_wallpaper_collections", { id });
export const getCollectionWallpapers = (id: number, offset: number) =>
  invoke<WallpaperPage>("get_collection_wallpapers", { id, offset });
export const editCollection = (editRequest: CollectionEdit) =>
  invoke<void>("edit_collection", { editRequest });
export const thumbnailSrc = async (id: string, repair: boolean) =>
  convertFileSrc(await invoke<string>("get_thumbnail", { id, repair })) + (repair ? `?repair=${Date.now()}` : "");
export const clearTrash = () => invoke<void>("clear_trash");
export const changeNow = () => invoke<AppStatus>("change_now");
export const setWallpaperById = (id: string) =>
  invoke<AppStatus>("set_wallpaper_by_id", { id });
export const toggleFavorite = (id: string, favorite: boolean) =>
  invoke<void>("toggle_favorite", { id, favorite });
export const deleteWallpaper = (id: string) =>
  invoke<void>("delete_wallpaper", { id });
export const saveSettings = (settings: Settings) =>
  invoke<AppStatus>("save_settings", { settings });
export const setDefaultWallpaper = (sourcePath: string) =>
  invoke<AppStatus>("set_default_wallpaper", { sourcePath });
export const useDefaultWallpaper = () => invoke<AppStatus>("use_default_wallpaper");
export const setApiKey = (provider: string, apiKey: string) =>
  invoke<AppStatus>("set_api_key", { provider, apiKey });
export const resetTaste = () => invoke<void>("reset_taste");

let cachedDir: string | null = null;

/** Images are served through Tauri's asset protocol, scoped to our data dir. */
export async function wallpaperSrc(fileName: string): Promise<string> {
  cachedDir ??= await appLocalDataDir();
  return convertFileSrc(await join(cachedDir, "wallpapers", fileName));
}
