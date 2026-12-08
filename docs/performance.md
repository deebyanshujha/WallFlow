# Windows performance verification

The baseline is WallFlow 0.1.0 at commit `e438470`. The comparison uses native
Tauri windows on Windows with WebView2 158.0.4370.61, an Intel Core i5-13420H,
and 16 GB of RAM. The fixture uses local 1,280 × 720 JPEGs with distinct wallpaper
IDs and filenames. Its image content is reused across filenames to make the
input reproducible. Test apps use separate application identifiers and data
directories, with the scheduler and Windows desktop changes disabled for the
profiling run.

## Results

These are single-run measurements for debug native hosts with production-built
frontends. Images loaded from the local fixture library. The second scrolling
pass followed the initial pass immediately, while some image work was still
pending.

| Wallpapers | Initial FPS, 0.1 → 2.0 | Repeat FPS, 0.1 → 2.0 | Mounted cards, 0.1 → 2.0 | Browsing working set, 0.1 → 2.0 |
| ---: | ---: | ---: | ---: | ---: |
| 50 | 60.0 → 60.0 | 60.0 → 60.0 | 50 → 18 | 713 → 462 MiB |
| 500 | 49.4 → 60.0 | 60.0 → 60.0 | 500 → 18 | 843 → 442 MiB |
| 1,000 | 34.0 → 59.7 | 59.7 → 60.0 | 1,000 → 18 | 908 → 441 MiB |
| 5,000 | 28.7 → 60.0 | 18.6 → 58.7 | 5,000 → 18 | 1,195 → 442 MiB |

- At 5,000 wallpapers, time from clicking Favorites to its first card fell
  from about 1,271 ms to 129 ms. The sampled DOM fell from about 115,043 nodes
  to 1,623. The baseline requested all 5,000 originals during the initial
  run. WallFlow 2 used 480-pixel previews and requested one asset during the
  rapid initial pass as the cold preview worker and viewport moved independently.
  Uncached cards can show a placeholder until their thumbnail finishes.
- With 5,000 SQLite fixture rows, the median of 30 direct SQL reads was 13.76 ms
  for the original full Favorites query and 0.39 ms for the upgraded count and
  a 96-row page starting at offset 4,800. The V2 query used the Favorites index.
- Measured startup was 955–3,353 ms for 0.1 and 701–2,436 ms for 2.0. Idle
  process-group working sets were 386–393 MiB and 389–394 MiB, respectively.
  The V2 Rust host used no measurable CPU during the four-second idle samples.
  The whole Tauri/WebView2 process group used 8.1–10.2% of one logical core.
  These short idle samples exclude the scheduler.
- In the native smoke test, an offline collection change and fixed-period
  change each took 9 ms through IPC. Personalized offline selection took 8 ms.
  These timings include engine and storage work with the Windows wallpaper
  setter stubbed in the isolated test build.
- No external WebView requests were observed in the local runs. After browsing
  all four sizes, 92 generated previews and their metadata occupied about
  522 KiB for this fixture. Preview size depends on image content and the part
  of the library browsed.
- The x64 NSIS installer grew from 2,552,008 to 2,667,251 bytes, an increase
  of about 4.5%.

The separate optimized Windows build held 60 FPS on both 5,000-wallpaper
passes, with a 17.0 ms initial 95th-percentile frame interval and a 496 MiB
browsing working set. It requested 60 local thumbnail assets in the initial
pass. Forcing generation of one 480-pixel JPEG and its profile took 42 ms
through IPC. The optimized idle process group used 1.4% of one logical core
in the short sample, with no measurable Rust host CPU use. Its native smoke
test also exercised manual selection and importing and applying a custom default.

## Reproducing the measurement

1. Build each frontend with `npm ci` and `npm run build` in its own checkout or
   temporary copy.
2. In the copies, set `identifier` in `src-tauri/tauri.conf.json` to
   `com.wallflow.profile.baseline` and `com.wallflow.profile.v2-final`,
   respectively. In each copy, disable the startup registration update and
   scheduler spawn in `src-tauri/src/lib.rs`. In each copy, make the public
   `set_wallpaper` wrapper in `platform.rs` return success after the file check
   so the smoke test can exercise the selection engine safely.
3. Build both copies at the same optimization level with
   `cargo build --locked --features tauri/custom-protocol --manifest-path src-tauri/Cargo.toml`.
   Use a local JPEG as the fixture. Run the harness from this repository, passing
   the matching isolated executable and the JPEG's path.

```powershell
$env:WALLFLOW_PROFILE_ISOLATED = '1'
node scripts/profile-webview.mjs baseline C:/fixture/baseline/wallflow.exe C:/fixture/image.jpg
$env:WALLFLOW_PROFILE_SMOKE = '1'
node scripts/profile-webview.mjs v2-final C:/fixture/v2/wallflow.exe C:/fixture/image.jpg
```

The harness seeds only the isolated profile directories. It reports the time
to Overview and Favorites, WebView2 animation-frame timing, the mounted card
count, process working sets, asset requests, the library IPC query time,
and generated preview storage. Each scrolling sample runs for three seconds
and is capped by the display refresh rate. Working sets include shared pages
and are suitable for comparing these runs on the same machine.

## Verification scope

The Rust suite covers migration rollback, WAL backup, 4,900 favorite records and
their file references, byte-for-byte preservation of fixture images, preview
repair, contrast, cache protection, rotation order, clock transitions, and
preference reset. The native smoke test exercises collection creation, offline
rotation, membership restoration from Trash, a fixed Dynamic Cycle period,
accent extraction, preference reset, keyboard traversal across a virtual row,
and scroll restoration. Its profiles use generated libraries and test copies.

Live provider credentials and downloads, in-place installation over a live user
library, the actual desktop wallpaper and autostart registry writes, physical
sleep/resume, and low-disk conditions remain outside the native smoke run.
Clock tests simulate timezone changes and daylight-saving transitions. The
migration failure test forces SQLite to abort after starting the upgrade.
