use crate::engine::{self, AppState};
use crate::{cycle, db};
use chrono::Utc;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

/// A single low-frequency timer. It wakes once a minute, compares two integers,
/// and goes back to sleep — it does not touch the network unless a change is due.
pub fn spawn(app: AppHandle, state: Arc<AppState>, upgraded: bool) {
    tauri::async_runtime::spawn(async move {
        if !upgraded {
            purge_expired_trash(&app, &state);
            if is_change_due(&state) {
                run_due_change(&app, &state, false).await;
            } else {
                engine::reapply_current(&state);
                crate::refresh_tray(&app);
            }
        }

        let cadence = Duration::from_secs(60);
        let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + cadence, cadence);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            if !upgraded {
                purge_expired_trash(&app, &state);
            }
            if is_change_due(&state) {
                run_due_change(&app, &state, false).await;
            } else if refresh_cycle_clock(&state).unwrap_or(false) {
                crate::refresh_tray(&app);
                let _ = app.emit("wallflow://status-changed", ());
            }
        }
    });
}

fn purge_expired_trash(app: &AppHandle, state: &AppState) {
    let update = match engine::purge_trash(state, true) {
        Ok(removed) => removed > 0,
        Err(error) => {
            let mut runtime = state.runtime.lock().unwrap();
            let message = format!("Could not clear expired Trash: {error:#}");
            let changed = runtime.last_error.as_deref() != Some(&message);
            runtime.last_error = Some(message);
            changed
        }
    };
    if update {
        let _ = app.emit("wallflow://status-changed", ());
    }
}

/// A change is due once the scheduled moment has passed. A zero means the app
/// has never scheduled one yet (fresh install), which counts as due.
fn is_change_due(state: &AppState) -> bool {
    let conn = state.conn.lock().unwrap();
    match db::load_settings(&conn) {
        Ok(s) => match cycle::status(&s) {
            Some(window) => matches!(db::cycle_slot(&conn), Ok(slot) if slot != Some(window.slot)),
            None => s.next_change_at == 0 || Utc::now().timestamp() >= s.next_change_at,
        },
        Err(_) => false,
    }
}

fn refresh_cycle_clock(state: &AppState) -> anyhow::Result<bool> {
    let conn = state.conn.lock().unwrap();
    let mut settings = db::load_settings(&conn)?;
    if let Some(window) = cycle::status(&settings) {
        if settings.next_change_at != window.next_at {
            settings.next_change_at = window.next_at;
            db::save_settings(&conn, &settings)?;
            return Ok(true);
        }
    }
    Ok(false)
}

pub async fn run_due_change(app: &AppHandle, state: &AppState, force_online: bool) {
    let _change = state.change.lock().await;
    if !force_online && !is_change_due(state) {
        return;
    }
    let before = db::load_settings(&state.conn.lock().unwrap()).ok();
    if let Err(e) = engine::change_wallpaper(state, force_online).await {
        let mut rt = state.runtime.lock().unwrap();
        rt.last_error = Some(e.to_string());
        rt.network_active = false;
    } else if let Some(before) = before.filter(|settings| settings.personalized) {
        let conn = state.conn.lock().unwrap();
        if let Ok(after) = db::load_settings(&conn) {
            if before.current_wallpaper_id != after.current_wallpaper_id {
                let mut runtime = state.runtime.lock().unwrap();
                if force_online {
                    if let Some((id, since)) = runtime.last_automatic.take() {
                        if before.current_wallpaper_id.as_deref() == Some(&id)
                            && since.elapsed() <= Duration::from_secs(90)
                        {
                            if let Err(error) = crate::taste::record(
                                &conn,
                                &state.paths,
                                &before,
                                &id,
                                crate::taste::Signal::QuickSkip,
                            ) {
                                eprintln!("Could not record wallpaper feedback: {error:#}");
                            }
                        }
                    }
                } else {
                    runtime.last_automatic = after
                        .current_wallpaper_id
                        .map(|id| (id, std::time::Instant::now()));
                }
            }
        }
    }
    crate::refresh_tray(app);
    let _ = app.emit("wallflow://status-changed", ());
}
