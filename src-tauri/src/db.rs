use crate::models::{Settings, Wallpaper, WallpaperPage};
use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::path::Path;

const SCHEMA_VERSION: u32 = 2;

pub fn open(path: &Path) -> Result<(Connection, bool)> {
    let mut conn = Connection::open(path)?;
    // journal_mode returns a row, so it must be queried rather than executed.
    let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", true)?;
    let upgraded = upgrade(&mut conn, path).with_context(|| format!(
        "Could not upgrade {}. Existing data was retained. Check free disk space and file permissions, then reopen WallFlow",
        path.display()
    ))?;
    Ok((conn, upgraded))
}

fn upgrade(conn: &mut Connection, path: &Path) -> Result<bool> {
    let version: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version > SCHEMA_VERSION {
        bail!("database was created by a newer WallFlow release");
    }
    if version == SCHEMA_VERSION {
        return Ok(false);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let existing: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table')",
        [],
        |r| r.get(0),
    )?;
    if existing {
        // A read connection sees the committed WAL snapshot while the immediate
        // transaction prevents other writers from changing it during backup.
        let source = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let backup = path.with_extension(format!(
            "pre-v2-{}.db",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        let staging = backup.with_extension("partial");
        source.backup(rusqlite::DatabaseName::Main, &staging, None)?;
        std::fs::rename(staging, backup)?;
    }
    migrate(&tx)?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(existing)
}

fn migrate(conn: &Connection) -> Result<()> {
    // Columns added after the first release are applied to existing databases
    // below; the CREATE statement carries them for fresh installs.
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS wallpapers (
            id            TEXT PRIMARY KEY,
            provider      TEXT NOT NULL,
            remote_id     TEXT NOT NULL,
            file_name     TEXT NOT NULL,
            width         INTEGER NOT NULL,
            height        INTEGER NOT NULL,
            source_width  INTEGER NOT NULL DEFAULT 0,
            source_height INTEGER NOT NULL DEFAULT 0,
            format        TEXT NOT NULL DEFAULT '',
            bytes         INTEGER NOT NULL,
            downloaded_at INTEGER NOT NULL,
            category      TEXT NOT NULL,
            author_name   TEXT,
            author_url    TEXT,
            source_url    TEXT,
            is_favorite   INTEGER NOT NULL DEFAULT 0,
            last_used_at  INTEGER,
            nsfw          INTEGER NOT NULL DEFAULT 0,
            trashed_at    INTEGER,
            UNIQUE(provider, remote_id)
         );
         CREATE INDEX IF NOT EXISTS idx_wallpapers_downloaded
            ON wallpapers(downloaded_at);
         CREATE TABLE IF NOT EXISTS settings (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
         );
         -- Every remote id we have ever downloaded. Unlike `wallpapers`, rows
         -- here survive cache eviction, which is what stops an evicted
         -- wallpaper from being downloaded and shown again a week later.
         CREATE TABLE IF NOT EXISTS seen_wallpapers (
            provider  TEXT NOT NULL,
            remote_id TEXT NOT NULL,
            seen_at   INTEGER NOT NULL,
            category  TEXT NOT NULL DEFAULT '',
            PRIMARY KEY (provider, remote_id)
         );
         CREATE INDEX IF NOT EXISTS idx_seen_at ON seen_wallpapers(seen_at);
         INSERT OR IGNORE INTO seen_wallpapers (provider, remote_id, seen_at)
            SELECT provider, remote_id, downloaded_at FROM wallpapers;",
    )?;

    for (table, column, definition) in [
        ("wallpapers", "source_width", "INTEGER NOT NULL DEFAULT 0"),
        ("wallpapers", "source_height", "INTEGER NOT NULL DEFAULT 0"),
        ("wallpapers", "format", "TEXT NOT NULL DEFAULT ''"),
        ("wallpapers", "nsfw", "INTEGER NOT NULL DEFAULT 0"),
        ("wallpapers", "trashed_at", "INTEGER"),
        ("seen_wallpapers", "category", "TEXT NOT NULL DEFAULT ''"),
    ] {
        let present: bool = conn.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name = ?1)"),
            [column],
            |r| r.get(0),
        )?;
        if !present {
            conn.execute(
                &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
                [],
            )?;
        }
    }
    // Seen rows written before topics were recorded borrow the topic from the
    // cache where it still has them.
    conn.execute(
        "UPDATE seen_wallpapers SET category = (
            SELECT w.category FROM wallpapers w
            WHERE w.provider = seen_wallpapers.provider
              AND w.remote_id = seen_wallpapers.remote_id)
         WHERE category = '' AND EXISTS (
            SELECT 1 FROM wallpapers w
            WHERE w.provider = seen_wallpapers.provider
              AND w.remote_id = seen_wallpapers.remote_id)",
        [],
    )?;
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_favorites_order
           ON wallpapers(downloaded_at DESC, id) WHERE is_favorite = 1;
         CREATE INDEX IF NOT EXISTS idx_wallpapers_trash
           ON wallpapers(trashed_at) WHERE trashed_at IS NOT NULL;
         CREATE INDEX IF NOT EXISTS idx_wallpapers_category
           ON wallpapers(category COLLATE NOCASE, last_used_at) WHERE trashed_at IS NULL;
         CREATE INDEX IF NOT EXISTS idx_wallpapers_filename ON wallpapers(file_name);
         CREATE TABLE IF NOT EXISTS collections (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           name TEXT NOT NULL UNIQUE COLLATE NOCASE,
           cursor INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS collection_members (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
           wallpaper_id TEXT NOT NULL REFERENCES wallpapers(id) ON DELETE CASCADE,
           last_rotated INTEGER NOT NULL DEFAULT 0,
           UNIQUE(collection_id, wallpaper_id)
         );
         CREATE INDEX IF NOT EXISTS idx_collection_wallpaper ON collection_members(wallpaper_id);
         CREATE TABLE IF NOT EXISTS taste_feedback (
           wallpaper_id TEXT NOT NULL, signal TEXT NOT NULL, category TEXT NOT NULL,
           at INTEGER NOT NULL, period INTEGER NOT NULL, image_profile TEXT,
           PRIMARY KEY(wallpaper_id, signal)
         );
         CREATE INDEX IF NOT EXISTS idx_taste_recency ON taste_feedback(at DESC);",
    )?;
    Ok(())
}

pub fn load_settings(conn: &Connection) -> Result<Settings> {
    let raw: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = 'app'", [], |r| {
            r.get(0)
        })
        .optional()?;
    let mut settings: Settings = match raw {
        Some(json) => {
            serde_json::from_str(&json).context("Could not read saved WallFlow settings")?
        }
        None => Settings::default(),
    };
    settings.normalize();
    Ok(settings)
}

pub fn save_settings(conn: &Connection, settings: &Settings) -> Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES ('app', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![serde_json::to_string(settings)?],
    )?;
    Ok(())
}

pub fn cycle_slot(conn: &Connection) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'cycle_slot'",
            [],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn save_cycle_slot(conn: &Connection, slot: Option<i64>) -> Result<()> {
    match slot {
        Some(value) => conn.execute(
            "INSERT INTO settings (key, value) VALUES ('cycle_slot', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [value],
        )?,
        None => conn.execute("DELETE FROM settings WHERE key = 'cycle_slot'", [])?,
    };
    Ok(())
}

pub(crate) fn row_to_wallpaper(row: &rusqlite::Row) -> rusqlite::Result<Wallpaper> {
    Ok(Wallpaper {
        id: row.get("id")?,
        provider: row.get("provider")?,
        remote_id: row.get("remote_id")?,
        file_name: row.get("file_name")?,
        width: row.get("width")?,
        height: row.get("height")?,
        source_width: row.get("source_width")?,
        source_height: row.get("source_height")?,
        format: row.get("format")?,
        bytes: row.get::<_, i64>("bytes")? as u64,
        downloaded_at: row.get("downloaded_at")?,
        category: row.get("category")?,
        author_name: row.get("author_name")?,
        author_url: row.get("author_url")?,
        source_url: row.get("source_url")?,
        is_favorite: row.get::<_, i64>("is_favorite")? != 0,
        last_used_at: row.get("last_used_at")?,
        nsfw: row.get::<_, i64>("nsfw")? != 0,
        trashed_at: row.get("trashed_at")?,
    })
}

pub(crate) const SELECT_COLS: &str = "id, provider, remote_id, file_name, width, height, \
     source_width, source_height, format, bytes, \
     downloaded_at, category, author_name, author_url, source_url, is_favorite, last_used_at, nsfw, trashed_at";

pub fn insert_wallpaper(conn: &Connection, w: &Wallpaper) -> Result<()> {
    conn.execute(
        "INSERT INTO wallpapers
         (id, provider, remote_id, file_name, width, height,
          source_width, source_height, format, bytes, downloaded_at,
          category, author_name, author_url, source_url, is_favorite, last_used_at, nsfw, trashed_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
        params![
            w.id,
            w.provider,
            w.remote_id,
            w.file_name,
            w.width,
            w.height,
            w.source_width,
            w.source_height,
            w.format,
            w.bytes as i64,
            w.downloaded_at,
            w.category,
            w.author_name,
            w.author_url,
            w.source_url,
            w.is_favorite as i64,
            w.last_used_at,
            w.nsfw as i64,
            w.trashed_at,
        ],
    )?;
    mark_seen(
        conn,
        &w.provider,
        &w.remote_id,
        &w.category,
        w.downloaded_at,
    )
}

pub fn mark_seen(
    conn: &Connection,
    provider: &str,
    remote_id: &str,
    category: &str,
    at: i64,
) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO seen_wallpapers (provider, remote_id, seen_at, category)
         VALUES (?1, ?2, ?3, ?4)",
        params![provider, remote_id, at, category],
    )?;
    Ok(())
}

/// Forgets which wallpapers of one topic were shown, so a search that has run
/// out of new results can start over. Rows with no recorded topic go too, since
/// they may belong to it.
pub fn reset_seen_topic(conn: &Connection, provider: &str, category: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM seen_wallpapers
         WHERE provider = ?1 AND (category = ?2 OR category = '')",
        params![provider, category],
    )?;
    Ok(())
}

fn list_where(conn: &Connection, clause: &str) -> Result<Vec<Wallpaper>> {
    let sql = format!("SELECT {SELECT_COLS} FROM wallpapers {clause}");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], row_to_wallpaper)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// The newest `limit` wallpapers, favorite or not. A favorite that falls out of
/// this window leaves History but stays in Favorites.
pub fn list_history(conn: &Connection, limit: u32) -> Result<Vec<Wallpaper>> {
    list_where(
        conn,
        &format!("WHERE trashed_at IS NULL ORDER BY downloaded_at DESC LIMIT {limit}"),
    )
}

pub fn list_favorites(conn: &Connection) -> Result<Vec<Wallpaper>> {
    list_where(conn, "WHERE is_favorite = 1 ORDER BY downloaded_at DESC")
}

pub const LIBRARY_PAGE_SIZE: u32 = 96;

pub fn favorites_page(conn: &Connection, offset: u32) -> Result<WallpaperPage> {
    let total = conn.query_row(
        "SELECT count(*) FROM wallpapers WHERE is_favorite = 1",
        [],
        |r| r.get(0),
    )?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {SELECT_COLS} FROM wallpapers
        WHERE is_favorite = 1 ORDER BY downloaded_at DESC, id LIMIT ?1 OFFSET ?2"
    ))?;
    let items = stmt
        .query_map(params![LIBRARY_PAGE_SIZE, offset], row_to_wallpaper)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(WallpaperPage { items, total })
}

pub fn list_trash(conn: &Connection) -> Result<Vec<Wallpaper>> {
    list_where(
        conn,
        "WHERE trashed_at IS NOT NULL ORDER BY trashed_at DESC",
    )
}

pub fn get_wallpaper(conn: &Connection, id: &str) -> Result<Option<Wallpaper>> {
    let sql = format!("SELECT {SELECT_COLS} FROM wallpapers WHERE id = ?1");
    Ok(conn
        .query_row(&sql, params![id], row_to_wallpaper)
        .optional()?)
}

pub fn find_wallpapers(
    conn: &Connection,
    query: &str,
    selected: Option<&str>,
    allow_nsfw: bool,
) -> Result<Vec<Wallpaper>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SELECT_COLS} FROM wallpapers WHERE (id = ?2 OR (
            trashed_at IS NULL AND (?3 OR nsfw = 0) AND
            (?1 = '' OR instr(lower(category || ' ' || id || ' ' || coalesce(author_name,'')), ?1)>0)))
         ORDER BY id IS ?2 DESC, is_favorite DESC, downloaded_at DESC, id LIMIT 40",
    ))?;
    let rows = stmt.query_map(params![query, selected, allow_nsfw], row_to_wallpaper)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The offline pick: a random one of the least recently shown cached
/// wallpapers for these search terms, so the cache rotates without a fixed
/// order. Falls back across categories if the requested one has nothing.
/// NSFW wallpapers are only offered when `allow_nsfw` is set.
pub fn pick_cached(
    conn: &Connection,
    category: &str,
    exclude_id: Option<&str>,
    allow_nsfw: bool,
) -> Result<Option<Wallpaper>> {
    let mut pool = cache_pool(conn, category, exclude_id, allow_nsfw, 3)?;
    if pool.is_empty() && !category.is_empty() {
        pool = cache_pool(conn, "", exclude_id, allow_nsfw, 3)?;
    }
    Ok((!pool.is_empty()).then(|| {
        let i = crate::providers::random_below(pool.len());
        pool.swap_remove(i)
    }))
}

pub fn cache_pool(
    conn: &Connection,
    category: &str,
    exclude_id: Option<&str>,
    allow_nsfw: bool,
    limit: u32,
) -> Result<Vec<Wallpaper>> {
    let nsfw_filter = if allow_nsfw { "" } else { "AND nsfw = 0" };
    let category_filter = if category.is_empty() {
        "?1 = ''"
    } else {
        "category = ?1 COLLATE NOCASE"
    };
    let sql = format!(
        "SELECT {SELECT_COLS} FROM wallpapers
         WHERE trashed_at IS NULL AND {category_filter}
           AND (?2 IS NULL OR id != ?2) {nsfw_filter}
         ORDER BY last_used_at IS NOT NULL, last_used_at ASC, downloaded_at DESC
         LIMIT ?3"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![category, exclude_id, limit], row_to_wallpaper)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Ids we must not download again, newest first. Read from the permanent
/// seen list, not the cache, so evicted wallpapers stay excluded. The limit
/// lets very old ones become eligible again eventually, so a narrow search
/// never runs completely dry.
pub fn known_remote_ids(conn: &Connection, provider: &str, limit: usize) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT remote_id FROM seen_wallpapers WHERE provider = ?1
         ORDER BY seen_at DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![provider, limit as i64], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// True if the wallpaper is still in the cache (re-inserting would wipe its
/// favorite flag and history).
pub fn has_remote_id(conn: &Connection, provider: &str, remote_id: &str) -> Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM wallpapers WHERE provider = ?1 AND remote_id = ?2",
        params![provider, remote_id],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

pub fn uses_filename(conn: &Connection, filename: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM wallpapers WHERE file_name = ?1)",
        [filename],
        |r| r.get(0),
    )?)
}

pub fn shares_filename(conn: &Connection, wallpaper: &Wallpaper) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM wallpapers WHERE file_name = ?1 AND id != ?2)",
        params![wallpaper.file_name, wallpaper.id],
        |r| r.get(0),
    )?)
}

/// Favoriting also restores from the trash.
pub fn add_favorite(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "UPDATE wallpapers SET is_favorite = 1, trashed_at = NULL WHERE id = ?1",
        params![id],
    )?;
    Ok(())
}

/// Removing a favorite sends it to the trash rather than deleting it.
pub fn trash_favorite(conn: &Connection, id: &str, at: i64) -> Result<()> {
    conn.execute(
        "UPDATE wallpapers SET is_favorite = 0, trashed_at = ?2
         WHERE id = ?1 AND is_favorite = 1",
        params![id, at],
    )?;
    Ok(())
}

pub fn mark_used(conn: &Connection, id: &str, at: i64) -> Result<()> {
    conn.execute(
        "UPDATE wallpapers SET last_used_at = ?2 WHERE id = ?1",
        params![id, at],
    )?;
    Ok(())
}

pub fn delete_wallpaper(conn: &Connection, id: &str) -> Result<()> {
    conn.execute("DELETE FROM wallpapers WHERE id = ?1", params![id])?;
    Ok(())
}

pub fn storage_stats(conn: &Connection) -> Result<(u64, u32)> {
    let (bytes, count): (i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(bytes), 0), COUNT(*) FROM wallpapers",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok((bytes as u64, count as u32))
}

/// Bytes the storage budget applies to. Favorites and the trash are exempt, so
/// a large favorites collection can never push out recent wallpapers.
pub fn history_bytes(conn: &Connection) -> Result<u64> {
    let bytes: i64 = conn.query_row(
        "SELECT COALESCE(SUM(bytes), 0) FROM wallpapers
         WHERE is_favorite = 0 AND trashed_at IS NULL
           AND NOT EXISTS (SELECT 1 FROM collection_members WHERE wallpaper_id = wallpapers.id)
           AND id NOT IN (
             SELECT json_extract(j.value, '$.id') FROM json_each(
               (SELECT json_extract(value, '$.cycle.sources') FROM settings WHERE key = 'app')
             ) j WHERE json_extract(j.value, '$.kind') = 'wallpaper'
                 AND json_type(j.value, '$.id') = 'text'
           )",
        [],
        |r| r.get(0),
    )?;
    Ok(bytes as u64)
}

/// Trashed wallpapers, or only those trashed at or before `cutoff` when given.
pub fn trash_candidates(conn: &Connection, cutoff: Option<i64>) -> Result<Vec<Wallpaper>> {
    let sql = format!(
        "SELECT {SELECT_COLS} FROM wallpapers
         WHERE trashed_at IS NOT NULL AND (?1 IS NULL OR trashed_at <= ?1)"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![cutoff], row_to_wallpaper)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Oldest non-favorite wallpapers, excluding the protected ids, for eviction.
pub fn eviction_candidates(conn: &Connection, protected: &[String]) -> Result<Vec<Wallpaper>> {
    let sql = format!(
        "SELECT {SELECT_COLS} FROM wallpapers
         WHERE is_favorite = 0 AND trashed_at IS NULL
           AND NOT EXISTS (SELECT 1 FROM collection_members WHERE wallpaper_id = wallpapers.id)
         ORDER BY downloaded_at ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], row_to_wallpaper)?;
    let all = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(all
        .into_iter()
        .filter(|w| !protected.contains(&w.id))
        .collect())
}

#[cfg(test)]
mod migration_tests {
    use super::*;
    use std::{fs, path::PathBuf};

    fn fixture(label: &str) -> (PathBuf, Connection) {
        let root = std::env::temp_dir().join(format!(
            "wallflow-migration-{label}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        let conn = Connection::open(root.join("wallflow.db")).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA wal_autocheckpoint = 0;
             CREATE TABLE wallpapers (
                id TEXT PRIMARY KEY, provider TEXT NOT NULL, remote_id TEXT NOT NULL,
                file_name TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL,
                bytes INTEGER NOT NULL, downloaded_at INTEGER NOT NULL, category TEXT NOT NULL,
                author_name TEXT, author_url TEXT, source_url TEXT,
                is_favorite INTEGER NOT NULL DEFAULT 0, last_used_at INTEGER, trashed_at INTEGER,
                UNIQUE(provider, remote_id));
             CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE seen_wallpapers (provider TEXT, remote_id TEXT, seen_at INTEGER,
                PRIMARY KEY(provider, remote_id));
             WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<5000)
             INSERT INTO wallpapers
                SELECT 'test:'||x, 'test', x, 'test-'||x||'.jpg', 1920, 1080, 4096, x, 'nature',
                       'author', NULL, NULL, x<=4900, x+1, CASE WHEN x>4990 THEN x END FROM n;
             INSERT INTO seen_wallpapers VALUES ('test', 'evicted', 42);",
        )
        .unwrap();
        let settings = Settings {
            current_wallpaper_id: Some("test:1".into()),
            default_wallpaper_path: Some("D:/wallflow-original/default.jpg".into()),
            provider: "pexels".into(),
            start_with_windows: true,
            keep_recent: 38,
            ..Settings::default()
        };
        let mut settings = serde_json::to_value(settings).unwrap();
        let fields = settings.as_object_mut().unwrap();
        for field in [
            "rotation_mode",
            "collection_id",
            "collection_order",
            "cycle",
            "adaptive_appearance",
            "default_revision",
            "personalized",
        ] {
            fields.remove(field);
        }
        conn.execute(
            "INSERT INTO settings VALUES ('app', ?1)",
            [settings.to_string()],
        )
        .unwrap();
        (root, conn)
    }

    fn fixture_images(root: &Path) {
        let images: Vec<_> = (0..8)
            .map(|index| {
                let image =
                    image::RgbImage::from_pixel(320, 240, image::Rgb([index * 28, 110, 190]));
                let mut jpeg = Vec::new();
                image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
                    .encode_image(&image)
                    .unwrap();
                jpeg
            })
            .collect();
        for index in 1..=5000 {
            if index == 3 || index % 97 == 0 {
                continue;
            }
            let contents = if index == 2 || index % 211 == 0 {
                b"invalid JPEG data"
            } else {
                images[index % images.len()].as_slice()
            };
            fs::write(root.join(format!("test-{index}.jpg")), contents).unwrap();
        }
    }

    fn file_contents(root: &Path, name: &str) -> Option<Vec<u8>> {
        match fs::read(root.join(name)) {
            Ok(contents) => Some(contents),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => panic!("could not read fixture {name}: {error}"),
        }
    }

    fn snapshot(conn: &Connection) -> Vec<(String, String, bool, Option<i64>, i64)> {
        let mut stmt = conn.prepare(
            "SELECT id, file_name, is_favorite, trashed_at, last_used_at FROM wallpapers ORDER BY id"
        ).unwrap();
        stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    }

    #[test]
    fn upgrades_large_wal_library_and_preserves_rows_files_and_settings() {
        let (root, original) = fixture("valid");
        fixture_images(&root);
        let before = snapshot(&original);
        let settings: String = original
            .query_row("SELECT value FROM settings", [], |r| r.get(0))
            .unwrap();
        let files: Vec<_> = before
            .iter()
            .map(|(_, name, ..)| file_contents(&root, name))
            .collect();
        assert!(files.iter().filter(|file| file.is_some()).count() > 4900);
        let path = root.join("wallflow.db");
        let (upgraded, changed) = open(&path).unwrap();
        assert!(changed);
        assert_eq!(snapshot(&upgraded), before);
        assert_eq!(list_favorites(&upgraded).unwrap().len(), 4900);
        assert_eq!(list_trash(&upgraded).unwrap().len(), 10);
        assert!(known_remote_ids(&upgraded, "test", 5001)
            .unwrap()
            .contains(&"evicted".into()));
        assert_eq!(
            settings,
            upgraded
                .query_row("SELECT value FROM settings", [], |r| r.get::<_, String>(0))
                .unwrap()
        );
        for ((_, name, ..), contents) in before.iter().zip(files) {
            assert_eq!(
                file_contents(&root, name),
                contents,
                "changed fixture {name}"
            );
        }
        let loaded = load_settings(&upgraded).unwrap();
        assert_eq!(loaded.current_wallpaper_id.as_deref(), Some("test:1"));
        assert_eq!(
            loaded.default_wallpaper_path.as_deref(),
            Some("D:/wallflow-original/default.jpg")
        );
        assert!(loaded.start_with_windows);
        assert_eq!(loaded.keep_recent, 38);
        assert_eq!(loaded.provider, "pexels");
        assert!(!loaded.adaptive_appearance && !loaded.personalized);
        let backup = fs::read_dir(&root)
            .unwrap()
            .map(Result::unwrap)
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("wallflow.pre-v2-")
            })
            .unwrap();
        let backup = Connection::open(backup.path()).unwrap();
        assert_eq!(snapshot(&backup), before);
        assert_eq!(
            backup
                .pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
                .unwrap(),
            0
        );
        assert!(!open(&path).unwrap().1);
        drop((backup, upgraded, original));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migration_error_rolls_back_schema_and_retains_backup() {
        let (root, original) = fixture("rollback");
        original
            .execute_batch(
                "CREATE TRIGGER reject_migration BEFORE UPDATE ON seen_wallpapers
             BEGIN SELECT RAISE(ABORT, 'fixture failure'); END;",
            )
            .unwrap();
        let before = snapshot(&original);
        assert!(open(&root.join("wallflow.db")).is_err());
        assert_eq!(snapshot(&original), before);
        assert_eq!(original.query_row(
            "SELECT count(*) FROM pragma_table_info('wallpapers') WHERE name = 'source_width'", [], |r| r.get::<_, u32>(0)
        ).unwrap(), 0);
        assert_eq!(
            original
                .pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
                .unwrap(),
            0
        );
        assert!(fs::read_dir(&root)
            .unwrap()
            .map(Result::unwrap)
            .any(|entry| entry
                .file_name()
                .to_string_lossy()
                .starts_with("wallflow.pre-v2-")));
        drop(original);
        fs::remove_dir_all(root).unwrap();
    }
}
