# WallFlow 2 architecture and migration

## Data and upgrade

WallFlow keeps the `com.wallflow.app` identifier, the existing
`%LOCALAPPDATA%\com.wallflow.app` data directory, and the Windows Credential
Manager service name. Schema version 2 uses SQLite's `user_version`. Older
WallFlow libraries use an unversioned schema. The upgrader recognizes legacy
columns individually and adds missing ones alongside the new tables and indexes.
Wallpaper IDs, original paths, existing settings JSON, and trash timestamps are
retained. Legacy provider IDs remain in `seen_wallpapers`, and missing seen
entries are backfilled from existing wallpaper records.

An immediate transaction prevents concurrent writes during upgrade. A separate
read-only connection uses SQLite's backup API to capture the committed database,
including WAL pages, into a staging file. A completed backup is renamed to
`wallflow.pre-v2-<timestamp>.db` beside `wallflow.db`. The migration and version
update commit together. Startup displays a native error if the library cannot
be opened or upgraded. The next launch can retry after free space or permissions
are restored. For manual recovery, exit WallFlow, retain copies of the live
database and its sidecars, and work from a copy of the standalone backup.

The first upgraded session skips startup wallpaper reapplication and automatic
retention cleanup. The scheduler still handles normal due changes after startup.
Normal automatic cleanup resumes on a subsequent launch. Original files never
participate in the schema transaction.

## Library and image processing

Favorites and collections request 96 metadata rows at a time. History, Favorites,
collection contents, and Trash share an edge-to-edge gallery. It mounts the
visible rows and overscan, keeps the focused row mounted while navigating nearby,
and restores scroll positions when switching views. Rows use shared pixel
boundaries, and thumbnail overlays stay inside the tile. Thumbnail work starts
only for mounted wallpapers or nearby collection covers.

Rust checks the source's size and modification time, then generates an
aspect-preserving JPEG up to 480 pixels on its longest edge. Preview decoding
accepts local JPEG and PNG files up to 64 MiB and 40 megapixels. A single
blocking worker runs at a time.
Writes are atomic. The source remains separate, and a corrupt browser-visible
thumbnail gets one repair attempt. Missing originals keep their library entries
and show an unavailable preview. A changed source uses a new preview version
and replaces obsolete derived files for that source.

The same downsample produces a compact JSON image profile for reuse. Adaptive
Appearance computes separate light and dark accents that meet at least 4.5:1
contrast against the tested text and theme surfaces. It reacts to WallFlow's
current wallpaper or configured default and follows the system theme when
selected. Adaptive colors follow wallpaper selections made in WallFlow.

## Scheduling and collections

`collections` and `collection_members` provide many-to-many references.
Memberships protect originals from automatic eviction. Moving a favorite to
Trash hides its memberships, restoring the wallpaper reveals them again, and
permanent deletion cascades through its memberships. Deleting a collection
cascades only through its memberships. Sequential rotation persists a cursor.
Shuffle tracks each member's turn within the collection and gives eligible
members a turn before repeating.

The existing minute-based scheduler owns standard rotation, collection rotation,
and Dynamic Cycle. A shared lock serializes automatic and manual wallpaper
changes. Dynamic Cycle resolves each local boundary across midnight and daylight
saving changes, stores the last attempted slot, and uses the current period
after restart or resume. Missed periods are skipped. A manual Set or Use default
acknowledges the active period so it stays in effect until the next boundary.
Automatic Dynamic Cycle selection prefers suitable saved images and makes at
most one provider search and one image-body attempt if needed. Provider-required
accounting calls still use the existing integration.

## Preference model

The opt-in Taste Engine stores feedback in `taste_feedback`. A favorite weighs
+5, manual reuse +4, collection membership +2, quick skip −2, and unfavorite −1.
A quick skip requires a manual Change now within 90 seconds of a scheduled
change that the current app session observed. Feedback is deduplicated by
wallpaper and signal. Reuse and skip events have a daily cooldown. The model
imports existing favorites in batches of 256 records during eligible selections
and uses weaker initial weight. It discounts older signals and scores topics
with a confidence denominator so a single action carries less weight.

Automatic searches mostly use established topics and reserve some selections
for exploration. Dynamic Cycle ranks only its period's suitable topics, and
explicit choices bypass personalization. The offline scoring pass can use image
profiles already generated by previews, without decoding extra candidates.
The reset command clears learned signals and finishes historical seeding so old
favorites do not repopulate the reset profile. Preference storage and scoring
stay local.
