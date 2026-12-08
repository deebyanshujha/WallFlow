use crate::engine::{self, AppState};
use crate::models::{AppStatus, Settings, Wallpaper, WallpaperPage};
use crate::{cycle, db, scheduler, secrets, storage, taste};
use chrono::Utc;
use std::sync::Arc;
use tauri::{AppHandle, State};

type CmdResult<T> = Result<T, String>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[tauri::command]
pub fn get_status(state: State<'_, Arc<AppState>>) -> CmdResult<AppStatus> {
    state.status().map_err(err)
}

#[tauri::command]
pub fn get_history(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<Wallpaper>> {
    let conn = state.conn.lock().unwrap();
    let settings = db::load_settings(&conn).map_err(err)?;
    db::list_history(&conn, settings.keep_recent).map_err(err)
}

#[tauri::command]
pub async fn get_favorites(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<Wallpaper>> {
    let conn = state.conn.lock().unwrap();
    db::list_favorites(&conn).map_err(err)
}

#[tauri::command]
pub async fn get_favorites_page(
    state: State<'_, Arc<AppState>>,
    offset: u32,
) -> CmdResult<WallpaperPage> {
    db::favorites_page(&state.conn.lock().unwrap(), offset).map_err(err)
}

#[tauri::command]
pub fn get_trash(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<Wallpaper>> {
    let conn = state.conn.lock().unwrap();
    db::list_trash(&conn).map_err(err)
}

#[tauri::command]
pub async fn find_wallpapers(
    state: State<'_, Arc<AppState>>,
    query: String,
    selected: Option<String>,
) -> CmdResult<Vec<Wallpaper>> {
    if query.len() > 400 || selected.as_ref().is_some_and(|id| id.len() > 512) {
        return Err("Invalid wallpaper search".into());
    }
    let conn = state.conn.lock().unwrap();
    let settings = db::load_settings(&conn).map_err(err)?;
    db::find_wallpapers(
        &conn,
        &query.trim().to_lowercase(),
        selected.as_deref(),
        settings.allow_nsfw,
    )
    .map_err(err)
}

#[tauri::command]
pub async fn change_now(app: AppHandle, state: State<'_, Arc<AppState>>) -> CmdResult<AppStatus> {
    let st = state.inner().clone();
    scheduler::run_due_change(&app, &st, true).await;
    st.status().map_err(err)
}

#[tauri::command]
pub async fn set_wallpaper_by_id(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    id: String,
) -> CmdResult<AppStatus> {
    let _change = state.change.lock().await;
    let (wallpaper, settings) = {
        let conn = state.conn.lock().unwrap();
        let wallpaper = db::get_wallpaper(&conn, &id)
            .map_err(err)?
            .ok_or_else(|| "wallpaper not found".to_string())?;
        (wallpaper, db::load_settings(&conn).map_err(err)?)
    };
    if wallpaper.trashed_at.is_some() {
        return Err("Restore this wallpaper from Trash before setting it".into());
    }
    engine::apply(state.inner(), &wallpaper).map_err(err)?;
    engine::acknowledge_manual_change(state.inner()).map_err(err)?;
    state.runtime.lock().unwrap().last_automatic = None;
    if settings.current_wallpaper_id.as_deref() != Some(id.as_str()) {
        taste::record(
            &state.conn.lock().unwrap(),
            &state.paths,
            &settings,
            &id,
            taste::Signal::Reuse,
        )
        .map_err(err)?;
    }
    crate::refresh_tray(&app);
    state.status().map_err(err)
}

#[tauri::command]
pub async fn toggle_favorite(
    state: State<'_, Arc<AppState>>,
    id: String,
    favorite: bool,
) -> CmdResult<()> {
    let _change = state.change.lock().await;
    {
        let mut conn = state.conn.lock().unwrap();
        change_favorite(&mut conn, &state.paths, &id, favorite).map_err(err)?;
    }
    // The History window just moved, which can push a wallpaper out of it.
    if !state.upgraded_this_launch {
        engine::enforce_storage_limits(state.inner(), None).map_err(err)?;
    }
    Ok(())
}

fn change_favorite(
    conn: &mut rusqlite::Connection,
    paths: &storage::Paths,
    id: &str,
    favorite: bool,
) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    let wallpaper =
        db::get_wallpaper(&tx, id)?.ok_or_else(|| anyhow::anyhow!("wallpaper not found"))?;
    if favorite != wallpaper.is_favorite {
        let settings = db::load_settings(&tx)?;
        let signal = if favorite {
            db::add_favorite(&tx, id)?;
            taste::Signal::Favorite
        } else {
            db::trash_favorite(&tx, id, Utc::now().timestamp())?;
            taste::Signal::Unfavorite
        };
        taste::record(&tx, paths, &settings, id, signal)?;
    }
    Ok(tx.commit()?)
}

#[tauri::command]
pub async fn clear_trash(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    let _change = state.change.lock().await;
    engine::purge_trash(state.inner(), false)
        .map(|_| ())
        .map_err(err)
}

#[tauri::command]
pub async fn delete_wallpaper(state: State<'_, Arc<AppState>>, id: String) -> CmdResult<()> {
    let _change = state.change.lock().await;
    let mut conn = state.conn.lock().unwrap();
    let settings = db::load_settings(&conn).map_err(err)?;
    if settings.current_wallpaper_id.as_deref() == Some(id.as_str()) {
        return Err("cannot delete the wallpaper that is currently in use".into());
    }
    if let Some(w) = db::get_wallpaper(&conn, &id).map_err(err)? {
        // Favorites only ever leave through the trash.
        if w.is_favorite {
            return change_favorite(&mut conn, &state.paths, &id, false).map_err(err);
        }
        engine::remove_cached_wallpaper(state.inner(), &conn, &w).map_err(err)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn save_settings(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    settings: Settings,
) -> CmdResult<AppStatus> {
    let _change = state.change.lock().await;
    let mut incoming = settings;
    incoming.keep_recent = incoming.keep_recent.clamp(1, 200);
    incoming.max_storage_mb = incoming.max_storage_mb.clamp(50, 20_000);
    incoming.interval_hours = incoming.interval_hours.clamp(1, 720);
    incoming.preferred_hour = incoming.preferred_hour.min(23);
    incoming.search_query = incoming.search_query.trim().chars().take(100).collect();
    if !incoming.cycle.valid_starts() {
        return Err("Enter period start times in ascending order".into());
    }
    incoming.normalize();

    let (storage_limits_changed, personalization_changed) = {
        let mut conn = state.conn.lock().unwrap();
        let tx = conn.transaction().map_err(err)?;
        let previous = db::load_settings(&tx).map_err(err)?;
        if incoming.rotation_mode == crate::models::RotationMode::Collection
            && !match incoming.collection_id {
                Some(id) => crate::collections::exists(&tx, id).map_err(err)?,
                None => false,
            }
        {
            return Err("Choose an existing collection for rotation".into());
        }
        // The frontend never owns these; keep the values the backend maintains.
        incoming.current_wallpaper_id = previous.current_wallpaper_id.clone();
        incoming.default_revision = previous.default_revision;
        incoming.default_wallpaper_path = previous.default_wallpaper_path;
        incoming.next_change_at = previous.next_change_at;
        for (new, old) in incoming.cycle.sources.iter().zip(&previous.cycle.sources) {
            if new == old {
                continue;
            }
            let valid = match new {
                cycle::Source::Automatic => true,
                cycle::Source::Wallpaper(id) if !id.is_empty() && id.len() <= 512 => {
                    db::get_wallpaper(&tx, id)
                        .map_err(err)?
                        .is_some_and(|w| w.trashed_at.is_none() && (incoming.allow_nsfw || !w.nsfw))
                }
                cycle::Source::Wallpaper(_) => false,
                cycle::Source::Collection(id) => {
                    crate::collections::exists(&tx, *id).map_err(err)?
                }
            };
            if !valid {
                return Err("Choose an available wallpaper or collection for the period".into());
            }
        }
        if incoming.rotation_mode == crate::models::RotationMode::Dynamic {
            let window = cycle::local_window(&incoming.cycle);
            let changed = previous.rotation_mode != incoming.rotation_mode
                || previous.cycle.starts != incoming.cycle.starts
                || previous.cycle.sources[window.active] != incoming.cycle.sources[window.active];
            if changed {
                db::save_cycle_slot(&tx, None).map_err(err)?;
            }
            incoming.next_change_at = window.next_at;
        } else if previous.rotation_mode != incoming.rotation_mode
            || previous.interval_hours != incoming.interval_hours
            || previous.preferred_hour != incoming.preferred_hour
            || previous.collection_id != incoming.collection_id
        {
            incoming.next_change_at =
                engine::compute_next_change(&incoming, Utc::now().timestamp());
        }

        if previous.start_with_windows != incoming.start_with_windows {
            crate::set_autostart(&app, incoming.start_with_windows).map_err(err)?;
        }
        db::save_settings(&tx, &incoming).map_err(err)?;
        tx.commit().map_err(err)?;
        (
            previous.keep_recent != incoming.keep_recent
                || previous.max_storage_mb != incoming.max_storage_mb,
            previous.personalized != incoming.personalized,
        )
    };

    if personalization_changed {
        state.runtime.lock().unwrap().last_automatic = None;
    }
    engine::replace_if_nsfw(state.inner(), &incoming).map_err(err)?;
    if storage_limits_changed {
        engine::enforce_storage_limits(state.inner(), None).map_err(err)?;
    }
    crate::refresh_tray(&app);
    state.status().map_err(err)
}

/// Copies the chosen image into our own directory so the fallback keeps working
/// even if the user later moves or deletes the original.
#[tauri::command]
pub async fn set_default_wallpaper(
    state: State<'_, Arc<AppState>>,
    source_path: String,
) -> CmdResult<AppStatus> {
    let _change = state.change.lock().await;
    let image = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<_> {
        use std::io::Read;
        let file = std::fs::File::open(source_path)?;
        let mut bytes = Vec::new();
        file.take(storage::MAX_LOCAL_IMAGE_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > storage::MAX_LOCAL_IMAGE_BYTES {
            anyhow::bail!("The default image exceeds the 64 MB limit");
        }
        storage::validate_and_normalize(&bytes, 320, 240)
    })
    .await
    .map_err(err)?
    .map_err(err)?;

    let dest = state.paths.default_dir.join("default.jpg");
    storage::write_atomic(&dest, &image.jpeg).map_err(err)?;

    let conn = state.conn.lock().unwrap();
    let mut settings = db::load_settings(&conn).map_err(err)?;
    settings.default_wallpaper_path = Some(dest.to_string_lossy().to_string());
    settings.default_revision = settings.default_revision.wrapping_add(1);
    db::save_settings(&conn, &settings).map_err(err)?;
    drop(conn);
    state.status().map_err(err)
}

#[tauri::command]
pub async fn use_default_wallpaper(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> CmdResult<AppStatus> {
    let _change = state.change.lock().await;
    let settings = {
        let conn = state.conn.lock().unwrap();
        db::load_settings(&conn).map_err(err)?
    };
    engine::apply_default(state.inner(), &settings).map_err(err)?;
    engine::acknowledge_manual_change(state.inner()).map_err(err)?;
    state.runtime.lock().unwrap().last_automatic = None;
    crate::refresh_tray(&app);
    state.status().map_err(err)
}

/// Takes the key, hands back nothing. The key is never readable from the UI again.
#[tauri::command]
pub fn set_api_key(
    state: State<'_, Arc<AppState>>,
    provider: String,
    api_key: String,
) -> CmdResult<AppStatus> {
    secrets::set_api_key(&provider, &api_key).map_err(err)?;
    state.status().map_err(err)
}

#[tauri::command]
pub fn open_panel(app: AppHandle) -> CmdResult<()> {
    crate::show_panel(&app);
    Ok(())
}
