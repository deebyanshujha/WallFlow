# WallFlow 2

A lightweight Windows wallpaper manager. It changes your desktop wallpaper on a
schedule, uses as little bandwidth as possible, and keeps working when you are
offline.

## Prerequisites

To build the Windows app, install:

1. **Visual Studio Build Tools** with the "Desktop development with C++" workload
   (provides the MSVC linker Tauri needs) — <https://visualstudio.microsoft.com/visual-cpp-build-tools/>
2. **Rust** via rustup — <https://rustup.rs> (choose the `x86_64-pc-windows-msvc` toolchain)
3. **WebView2 runtime** — already present on Windows 11.

```powershell
npm ci
npm run tauri dev      # run the app
npm run tauri build    # produce dist/ + an NSIS .exe installer
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

## Upgrade and get started

Install WallFlow 2 over the existing installation. The first upgrade opens the
same local library and creates a consistent SQLite backup before applying the
schema changes. Favorites, originals, History, Trash, settings, and provider
credentials carry over. Your existing schedule and appearance remain the
defaults. See [architecture and migration](docs/architecture.md) and
[Windows performance results](docs/performance.md).

- **Favorites** loads thumbnails as you scroll. Hover or focus a wallpaper to
  apply it or change its favorite status. Right-click for details or **Add to
  collection**, or use **Select wallpapers** to organize several together. Open
  a collection to browse it, choose an order, or rotate it offline.
- **Settings → Application → Appearance** enables Adaptive Appearance. WallFlow
  keeps your light, dark, or Windows theme and picks a contrasting accent from
  its current wallpaper.
- **Settings → Schedule → Rotation mode → Dynamic Cycle** uses four local
  periods: Morning at 06:00, Afternoon at 12:00, Evening at 17:00, and Night at
  20:00. Each period can select a wallpaper automatically, use a saved wallpaper,
  or rotate a collection. Customize start times if needed.
- **Settings → Wallpaper recommendations** enables the local Taste Engine.
  Recommendations guide Automatic and Anything sources. An explicit category,
  search, wallpaper, or collection still takes precedence. Resetting learned
  preferences starts the model over.

## Getting an API key

WallFlow ships with no key and works without one (it will use the bundled and
cached wallpapers). To enable downloads:

- Unsplash: register an app at <https://unsplash.com/developers> and copy the
  *Access Key*.
- Pexels: request a key at <https://www.pexels.com/api/>.
- Wallhaven: works without a key for safe-for-work wallpapers. With a key from
  <https://wallhaven.cc/settings/account> it searches SFW, sketchy and NSFW,
  and falls back to the keyless SFW search if the keyed request fails.

Paste it into **Settings → Wallpaper source → API key**. It is written to the
**Windows Credential Manager** under the service name `WallFlow`. It is never
stored in the database, never written to a config file, and never sent back to
the frontend — the UI can only ever learn *whether* a key exists.

## How it behaves

### The change flow

The scheduler checks the active rotation mode once a minute. Standard rotation
tries the configured provider when available, then saved wallpapers, then the
user's or bundled default. Collection rotation uses the selected collection
offline. Dynamic Cycle automatic periods look for matching local wallpapers
first, make one provider attempt when needed, and fall back to the local library.
If a specific wallpaper or collection becomes unavailable, WallFlow keeps the
current wallpaper and reports the unavailable source.

### Bandwidth

- WallFlow attempts at most one image-body download per change. Dynamic and
  personalized automatic selection make one provider search attempt. Standard
  rotation can sample more metadata when a provider returns repeats.
- WallFlow requests screen-sized images from providers that support resizing.
  Wallhaven serves originals, which must pass the same download and image limits.
- Saved provider IDs filter duplicate offers before the image request. A recent
  provider failure temporarily parks automatic network attempts. WallFlow
  downloads only for the current change.

### Offline

Losing the network is a normal state, not an error. WallFlow falls back through
cache → user default → bundled default, shows a plain message about what it did,
and carries on. The bundled fallback means a brand-new install with no internet
still puts something on the desktop.

### Storage

Original images live in `%LOCALAPPDATA%\com.wallflow.app\wallpapers\`. SQLite
metadata lives in `wallflow.db`, and generated previews live in `previews\`.
History keeps seven recent wallpapers by default. Cache cleanup protects
favorites, collection members, fixed Dynamic Cycle wallpapers, the current
wallpaper, and the user default. Adding a wallpaper to several collections
stores several references to the same original file.

Removing a favorite moves it to Trash, where it can be restored. Trash is deleted for
good when you clear it, or 30 days after each item was removed. A trashed wallpaper
that is still on the desktop stays until it is replaced. Collection memberships
are hidden in Trash and become visible again when you restore the wallpaper.
Deleting an entire collection removes its memberships.

### Security

- JPEG and PNG downloads are fully decoded within resource limits before
  WallFlow saves them. Valid JPEGs retain their original bytes, and WallFlow
  converts PNGs to JPEG for Windows.
- Filenames are constructed by WallFlow, never taken from the provider, and are
  validated against traversal, separators, and non-ASCII characters.
- Downloads are capped at 25 MB and rejected unless the response is `image/*`.
- HTTPS is enforced at the HTTP client level (`https_only`), and non-HTTPS image
  URLs are refused even if a provider returns one.
- Providers receive the ordinary wallpaper search or selection request. The
  preference profile and image analysis stay on the device.
- Nothing downloaded is ever executed.

## Project layout

```
src/                    React control panel (rendering only)
  lib/api.ts            typed wrappers over the Tauri commands
  views/                Overview, History/Favorites, Trash, Settings
  components/
src-tauri/
  src/
    engine.rs           the change flow, fallbacks, storage limits, scheduling maths
    scheduler.rs        the one background timer
    commands.rs         the IPC surface exposed to the frontend
    providers/          WallpaperProvider + Wallhaven / Unsplash / Pexels / Local
    platform.rs         Windows: wallpaper, screen metrics, run-at-startup
    storage.rs          paths, filename safety, image validation
    secrets.rs          Credential Manager
    db.rs               SQLite schema and queries
    collections.rs      membership, covers, and persisted rotation order
    cycle.rs            local time periods and boundary resolution
    previews.rs         thumbnails, image profiles, and accent contrast
    taste.rs            preference signals and selection
  resources/            bundled fallback wallpaper
scripts/gen-assets.mjs  regenerates icons and the fallback wallpaper
```

## Windows notes and current limits

- The wallpaper is set with `SystemParametersInfoW(SPI_SETDESKWALLPAPER)`, which
  applies **one image to all monitors**. Per-monitor wallpapers need the
  `IDesktopWallpaper` COM interface and are not implemented.
- "Start with Windows" writes `HKCU\...\CurrentVersion\Run` with a `--minimized`
  flag. No elevation is required, and the entry is removed when you turn it off.
- Closing the panel hides it to the tray so the scheduler keeps running. Use
  **Quit** in the tray menu to actually exit; while the app is closed entirely,
  no wallpaper changes happen.
- On resume or launch, Dynamic Cycle applies the current period once if due.
  While the app is running, a boundary is detected on the next scheduler check.
