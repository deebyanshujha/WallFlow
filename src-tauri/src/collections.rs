use crate::{
    cycle, db,
    engine::AppState,
    models::{CollectionOrder, Wallpaper, WallpaperPage},
    storage::Paths,
    taste,
};
use anyhow::{anyhow, bail, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::State;

#[derive(Serialize)]
pub struct Collection {
    id: i64,
    name: String,
    count: usize,
    cover_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Edit {
    Create {
        name: String,
        wallpaper_ids: Vec<String>,
    },
    Rename {
        id: i64,
        name: String,
    },
    Delete {
        id: i64,
    },
    Add {
        collection_ids: Vec<i64>,
        wallpaper_ids: Vec<String>,
    },
    Remove {
        id: i64,
        wallpaper_ids: Vec<String>,
    },
}

fn list(conn: &Connection) -> Result<Vec<Collection>> {
    let mut stmt = conn.prepare(
        "SELECT c.id, c.name, COUNT(w.id), MIN(w.id) FROM collections c
         LEFT JOIN collection_members m ON m.collection_id = c.id
         LEFT JOIN wallpapers w ON w.id = m.wallpaper_id AND w.trashed_at IS NULL
         GROUP BY c.id ORDER BY c.name, c.id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Collection {
            id: r.get(0)?,
            name: r.get(1)?,
            count: r.get(2)?,
            cover_id: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn check_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        bail!("Enter a collection name between 1 and 60 characters");
    }
    Ok(name)
}

pub fn exists(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM collections WHERE id = ?1)",
        [id],
        |r| r.get(0),
    )?)
}

fn members(
    conn: &Connection,
    paths: &Paths,
    period: Option<usize>,
    id: i64,
    wallpaper_ids: &[String],
    add: bool,
) -> Result<()> {
    if wallpaper_ids.len() > 5000
        || wallpaper_ids
            .iter()
            .any(|id| id.is_empty() || id.len() > 512)
    {
        bail!("Invalid wallpaper selection");
    }
    let mut stmt = conn.prepare(if add {
        "INSERT INTO collection_members (collection_id, wallpaper_id)
         SELECT ?1, id FROM wallpapers WHERE id = ?2 AND trashed_at IS NULL
         ON CONFLICT(collection_id, wallpaper_id) DO NOTHING"
    } else {
        "DELETE FROM collection_members WHERE collection_id = ?1 AND wallpaper_id = ?2"
    })?;
    for wallpaper_id in wallpaper_ids {
        let changed = stmt.execute(params![id, wallpaper_id])?;
        if add && changed > 0 {
            if let Some(period) = period {
                if let Some(wallpaper) = db::get_wallpaper(conn, wallpaper_id)? {
                    taste::record_wallpaper(
                        conn,
                        paths,
                        period,
                        &wallpaper,
                        taste::Signal::Collection,
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn edit(conn: &mut Connection, paths: &Paths, edit: Edit) -> Result<()> {
    let tx = conn.transaction()?;
    let settings = db::load_settings(&tx)?;
    let period = settings
        .personalized
        .then(|| cycle::local_window(&settings.cycle).active);
    let id = match edit {
        Edit::Create {
            name,
            wallpaper_ids,
        } => {
            tx.execute(
                "INSERT INTO collections (name) VALUES (?1)",
                [check_name(&name)?],
            )?;
            members(
                &tx,
                paths,
                period,
                tx.last_insert_rowid(),
                &wallpaper_ids,
                true,
            )?;
            return Ok(tx.commit()?);
        }
        Edit::Add {
            collection_ids,
            ref wallpaper_ids,
        } => {
            if collection_ids.is_empty() || collection_ids.len() > 500 {
                bail!("Choose between 1 and 500 collections");
            }
            for id in collection_ids {
                if !exists(&tx, id)? {
                    bail!("Collection no longer exists");
                }
                members(&tx, paths, period, id, wallpaper_ids, true)?;
            }
            return Ok(tx.commit()?);
        }
        Edit::Rename { id, .. } | Edit::Delete { id } | Edit::Remove { id, .. } => id,
    };
    if !exists(&tx, id)? {
        bail!("Collection no longer exists");
    }
    match edit {
        Edit::Rename { name, .. } => {
            tx.execute(
                "UPDATE collections SET name = ?2 WHERE id = ?1",
                params![id, check_name(&name)?],
            )?;
        }
        Edit::Delete { .. } => {
            tx.execute("DELETE FROM collections WHERE id = ?1", [id])?;
            let mut settings = settings;
            if settings.collection_id == Some(id) {
                settings.collection_id = None;
                if settings.rotation_mode == crate::models::RotationMode::Collection {
                    settings.rotation_mode = crate::models::RotationMode::Interval;
                }
                db::save_settings(&tx, &settings)?;
            }
        }
        Edit::Remove { wallpaper_ids, .. } => {
            members(&tx, paths, period, id, &wallpaper_ids, false)?
        }
        Edit::Add { .. } | Edit::Create { .. } => unreachable!(),
    }
    Ok(tx.commit()?)
}

fn wallpapers(conn: &Connection, id: i64, offset: u32) -> Result<WallpaperPage> {
    let total = conn.query_row(
        "SELECT count(*) FROM collection_members m JOIN wallpapers w ON w.id = m.wallpaper_id
         WHERE m.collection_id = ?1 AND w.trashed_at IS NULL",
        [id],
        |r| r.get(0),
    )?;
    let sql = format!(
        "SELECT {} FROM wallpapers WHERE trashed_at IS NULL AND id IN (
           SELECT wallpaper_id FROM collection_members WHERE collection_id = ?1)
         ORDER BY downloaded_at DESC, id LIMIT ?2 OFFSET ?3",
        db::SELECT_COLS,
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![id, db::LIBRARY_PAGE_SIZE, offset],
        db::row_to_wallpaper,
    )?;
    Ok(WallpaperPage {
        items: rows.collect::<rusqlite::Result<_>>()?,
        total,
    })
}

pub fn rotation_candidates(
    conn: &Connection,
    id: i64,
    order: CollectionOrder,
    allow_nsfw: bool,
    current: Option<&str>,
) -> Result<Vec<(Wallpaper, i64)>> {
    let order_by = match order {
        CollectionOrder::Shuffle => {
            "m.last_rotated, last_used_at IS NOT NULL, last_used_at, RANDOM()"
        }
        CollectionOrder::Sequential => "membership <= cursor, membership",
    };
    let sql = format!(
        "SELECT w.*, m.id AS membership, c.cursor FROM collection_members m
         JOIN wallpapers w ON w.id = m.wallpaper_id JOIN collections c ON c.id = m.collection_id
         WHERE m.collection_id = ?1 AND w.trashed_at IS NULL AND (?2 OR w.nsfw = 0)
         ORDER BY (?3 IS NOT NULL AND w.id = ?3), {order_by}",
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![id, allow_nsfw, current], |r| {
        Ok((db::row_to_wallpaper(r)?, r.get("membership")?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn advance(conn: &mut Connection, id: i64, membership: i64) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE collections SET cursor = ?2 WHERE id = ?1",
        params![id, membership],
    )?;
    tx.execute(
        "UPDATE collection_members SET last_rotated = (
            SELECT COALESCE(MAX(last_rotated), 0) + 1 FROM collection_members WHERE collection_id = ?1
         ) WHERE collection_id = ?1 AND id = ?2", params![id, membership],
    )?;
    Ok(tx.commit()?)
}

#[tauri::command]
pub async fn get_wallpaper_collections(
    state: State<'_, Arc<AppState>>,
    id: String,
) -> Result<Vec<CollectionName>, String> {
    if id.is_empty() || id.len() > 512 {
        return Err("Invalid wallpaper ID".into());
    }
    let conn = state.conn.lock().unwrap();
    let read = || -> rusqlite::Result<Vec<CollectionName>> {
        let mut stmt = conn.prepare(
            "SELECT c.id, c.name FROM collections c
             JOIN collection_members m ON c.id = m.collection_id
             WHERE m.wallpaper_id = ?1 ORDER BY c.name, c.id",
        )?;
        let rows = stmt.query_map([id], |row| {
            Ok(CollectionName {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })?;
        rows.collect()
    };
    read().map_err(|error| error.to_string())
}

#[derive(Serialize)]
pub struct CollectionName {
    id: i64,
    name: String,
}

#[tauri::command]
pub async fn get_collections(state: State<'_, Arc<AppState>>) -> Result<Vec<Collection>, String> {
    list(&state.conn.lock().unwrap()).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_collection_wallpapers(
    state: State<'_, Arc<AppState>>,
    id: i64,
    offset: u32,
) -> Result<WallpaperPage, String> {
    wallpapers(&state.conn.lock().unwrap(), id, offset).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn edit_collection(
    state: State<'_, Arc<AppState>>,
    edit_request: Edit,
) -> Result<(), String> {
    let _change = state.change.lock().await;
    edit(&mut state.conn.lock().unwrap(), &state.paths, edit_request).map_err(|error| {
        if error.downcast_ref::<rusqlite::Error>().is_some_and(|e| {
            matches!(e, rusqlite::Error::SqliteFailure(code, _) if code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
        }) {
            anyhow!("A collection already has that name").to_string()
        } else {
            error.to_string()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn collection_storage_restoration_rotation_and_deletion() {
        let (mut conn, _) = db::open(Path::new(":memory:")).unwrap();
        let paths = Paths {
            db: PathBuf::new(),
            wallpapers: PathBuf::new(),
            previews: PathBuf::new(),
            default_dir: PathBuf::new(),
        };
        conn.execute_batch(
            "INSERT INTO wallpapers(id, provider, remote_id, file_name, width, height, bytes, downloaded_at, category, is_favorite)
             VALUES ('a','test','a','a.jpg',100,100,10,1,'nature',1),
                    ('b','test','b','b.jpg',100,100,10,2,'nature',0),
                    ('c','test','c','c.jpg',100,100,10,3,'nature',0);",
        ).unwrap();
        edit(
            &mut conn,
            &paths,
            Edit::Create {
                name: "One".into(),
                wallpaper_ids: vec!["a".into(), "b".into(), "c".into()],
            },
        )
        .unwrap();
        edit(
            &mut conn,
            &paths,
            Edit::Create {
                name: "Two".into(),
                wallpaper_ids: vec![],
            },
        )
        .unwrap();
        let ids: Vec<_> = list(&conn)
            .unwrap()
            .into_iter()
            .map(|collection| collection.id)
            .collect();
        edit(
            &mut conn,
            &paths,
            Edit::Add {
                collection_ids: ids.clone(),
                wallpaper_ids: vec!["a".into()],
            },
        )
        .unwrap();
        assert_eq!(db::storage_stats(&conn).unwrap(), (30, 3));
        assert!(db::eviction_candidates(&conn, &[]).unwrap().is_empty());
        assert_eq!(db::history_bytes(&conn).unwrap(), 0);
        assert_eq!(wallpapers(&conn, ids[1], 0).unwrap().items[0].id, "a");
        db::trash_favorite(&conn, "a", 5).unwrap();
        assert_eq!(wallpapers(&conn, ids[1], 0).unwrap().total, 0);
        db::add_favorite(&conn, "a").unwrap();
        assert_eq!(wallpapers(&conn, ids[1], 0).unwrap().total, 1);
        for (current, expected) in [
            (None, "a"),
            (Some("a"), "b"),
            (Some("b"), "c"),
            (Some("c"), "a"),
        ] {
            let candidates =
                rotation_candidates(&conn, ids[0], CollectionOrder::Sequential, true, current)
                    .unwrap();
            assert_eq!(candidates[0].0.id, expected);
            advance(&mut conn, ids[0], candidates[0].1).unwrap();
        }
        let mut shown = std::collections::HashSet::new();
        let mut previous = None;
        for _ in 0..3 {
            let mut candidates = rotation_candidates(
                &conn,
                ids[0],
                CollectionOrder::Shuffle,
                true,
                previous.as_deref(),
            )
            .unwrap();
            let (wallpaper, membership) = candidates.remove(0);
            assert!(shown.insert(wallpaper.id.clone()));
            previous = Some(wallpaper.id);
            advance(&mut conn, ids[0], membership).unwrap();
        }
        edit(&mut conn, &paths, Edit::Delete { id: ids[0] }).unwrap();
        assert_eq!(db::storage_stats(&conn).unwrap(), (30, 3));
        assert_eq!(db::list_favorites(&conn).unwrap()[0].id, "a");
        assert_eq!(wallpapers(&conn, ids[1], 0).unwrap().total, 1);
        assert_eq!(db::eviction_candidates(&conn, &[]).unwrap().len(), 2);
    }
}
