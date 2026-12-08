use crate::{
    cycle, db,
    engine::AppState,
    models::{Settings, Wallpaper},
    previews::{self, ImageProfile},
    providers::random_below,
    storage::Paths,
};
use anyhow::Result;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::{collections::HashMap, sync::Arc};
use tauri::State;

const EXPLORE: [&str; 12] = [
    "nature",
    "mountains",
    "ocean",
    "forest",
    "city",
    "architecture",
    "minimal",
    "space",
    "abstract",
    "cars",
    "digital art",
    "dark",
];

#[derive(Clone, Copy)]
pub enum Signal {
    Favorite,
    Reuse,
    Collection,
    QuickSkip,
    Unfavorite,
}

impl Signal {
    fn name(self) -> &'static str {
        match self {
            Self::Favorite => "favorite",
            Self::Reuse => "reuse",
            Self::Collection => "collection",
            Self::QuickSkip => "skip",
            Self::Unfavorite => "unfavorite",
        }
    }
}

pub fn record(
    conn: &Connection,
    paths: &Paths,
    settings: &Settings,
    id: &str,
    signal: Signal,
) -> Result<()> {
    if !settings.personalized {
        return Ok(());
    }
    if let Some(wallpaper) = db::get_wallpaper(conn, id)? {
        record_wallpaper(
            conn,
            paths,
            cycle::local_window(&settings.cycle).active,
            &wallpaper,
            signal,
        )?;
    }
    Ok(())
}

pub fn record_wallpaper(
    conn: &Connection,
    paths: &Paths,
    period: usize,
    wallpaper: &Wallpaper,
    signal: Signal,
) -> Result<()> {
    let profile = current_profile(paths, wallpaper)
        .map(|image| serde_json::to_string(&image))
        .transpose()?;
    conn.prepare_cached(
        "INSERT INTO taste_feedback(wallpaper_id, signal, category, at, period, image_profile)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(wallpaper_id, signal) DO UPDATE SET
            category = excluded.category, at = excluded.at, period = excluded.period,
            image_profile = coalesce(excluded.image_profile, image_profile)
         WHERE (signal IN ('reuse', 'skip') AND excluded.at - at >= 86400)
            OR (image_profile IS NULL AND excluded.image_profile IS NOT NULL)",
    )?
    .execute(params![
        wallpaper.id,
        signal.name(),
        wallpaper.category.trim().to_lowercase(),
        Utc::now().timestamp(),
        period,
        profile,
    ])?;
    if matches!(signal, Signal::Favorite) {
        conn.execute(
            "DELETE FROM taste_feedback WHERE wallpaper_id = ?1 AND signal = 'baseline'",
            [&wallpaper.id],
        )?;
    }
    Ok(())
}

fn current_profile(paths: &Paths, wallpaper: &Wallpaper) -> Option<ImageProfile> {
    let path = paths.wallpaper_path(&wallpaper.file_name).ok()?;
    previews::stored_profile(&paths.previews, &path).ok()
}

fn checkpoint(conn: &Connection, cursor: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES ('taste_cursor', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [cursor],
    )?;
    Ok(())
}

fn seed_batch(conn: &Connection, now: i64) -> Result<()> {
    let cursor = conn
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'taste_cursor'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0);
    if cursor < 0 {
        return Ok(());
    }
    let (end, count): (i64, u32) = conn.query_row(
        "SELECT coalesce(max(rowid), 0), count(*) FROM
            (SELECT rowid FROM wallpapers WHERE rowid > ?1 ORDER BY rowid LIMIT 256)",
        [cursor],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO taste_feedback(wallpaper_id, signal, category, at, period)
         SELECT w.id, 'baseline', lower(trim(w.category)), ?3, -1 FROM wallpapers w
         WHERE w.rowid > ?1 AND w.rowid <= ?2 AND w.is_favorite = 1 AND w.trashed_at IS NULL
           AND NOT EXISTS (SELECT 1 FROM taste_feedback f WHERE f.wallpaper_id = w.id AND f.signal = 'favorite')",
        params![cursor, end, now],
    )?;
    checkpoint(conn, if count < 256 { -1 } else { end })?;
    Ok(())
}

#[derive(Default)]
pub struct Taste {
    scores: HashMap<String, f64>,
    visuals: Vec<ImageProfile>,
}

pub fn read(state: &AppState, settings: &Settings, period: Option<usize>) -> Taste {
    if !settings.personalized {
        return Taste::default();
    }
    match load(
        &mut state.conn.lock().unwrap(),
        period,
        Utc::now().timestamp(),
    ) {
        Ok(taste) => taste,
        Err(error) => {
            eprintln!("Could not load wallpaper preferences: {error:#}");
            Taste::default()
        }
    }
}

fn load(conn: &mut Connection, period: Option<usize>, now: i64) -> Result<Taste> {
    let tx = conn.transaction()?;
    seed_batch(&tx, now)?;
    tx.execute(
        "DELETE FROM taste_feedback WHERE rowid IN
         (SELECT rowid FROM taste_feedback ORDER BY at DESC, rowid DESC LIMIT -1 OFFSET 8192)",
        [],
    )?;
    let scores = {
        let mut query = tx.prepare(
            "SELECT category, sum(strength * freshness * period_weight) / (count(*) + 3.0) FROM (
              SELECT category,
                CASE signal WHEN 'favorite' THEN 5 WHEN 'reuse' THEN 4
                 WHEN 'collection' THEN 2 WHEN 'baseline' THEN 2 WHEN 'skip' THEN -2 ELSE -1 END AS strength,
                CASE WHEN ?1 - at > 10368000 THEN 0.25 WHEN ?1 - at > 2592000 THEN 0.5 ELSE 1.0 END AS freshness,
                CASE WHEN period = ?2 THEN 1.25 ELSE 1.0 END AS period_weight
              FROM taste_feedback WHERE length(category) BETWEEN 1 AND 100 AND category != 'anything'
              ORDER BY at DESC LIMIT 4096
            ) GROUP BY category",
        )?;
        let rows = query.query_map(params![now, period], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<HashMap<_, _>>>()?
    };
    let visuals = {
        let mut query = tx.prepare(
            "SELECT image_profile FROM taste_feedback WHERE image_profile IS NOT NULL
              AND signal IN ('favorite', 'reuse', 'collection') AND at > ?1
              ORDER BY (period IS ?2) DESC, at DESC LIMIT 24",
        )?;
        let rows = query.query_map(params![now - 10_368_000, period], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
            .iter()
            .filter_map(|json| serde_json::from_str(json).ok())
            .collect()
    };
    tx.commit()?;
    Ok(Taste { scores, visuals })
}

impl Taste {
    fn category_score(&self, category: &str) -> f64 {
        *self.scores.get(&category.to_lowercase()).unwrap_or(&0.0)
    }

    pub fn pick_search(&self) -> String {
        let mut ranked: Vec<_> = self
            .scores
            .iter()
            .filter(|(_, score)| **score > 0.0)
            .collect();
        ranked.sort_unstable_by(|a, b| b.1.total_cmp(a.1).then_with(|| a.0.cmp(b.0)));
        let Some((best, _)) = ranked.first() else {
            return String::new();
        };
        match random_below(100) {
            0..=9 => EXPLORE[random_below(EXPLORE.len())].to_string(),
            10..=24 => ranked[random_below(ranked.len().min(4))].0.clone(),
            _ => (*best).clone(),
        }
    }

    pub fn order_period_terms(&self, terms: &mut [&str]) {
        if self.scores.is_empty() {
            return;
        }
        if random_below(100) < 15 {
            let choice = random_below(terms.len());
            terms.swap(0, choice);
        } else {
            terms.sort_by(|a, b| self.category_score(b).total_cmp(&self.category_score(a)));
        }
    }

    pub fn cache_index(&self, paths: &Paths, candidates: &[Wallpaper]) -> usize {
        if (self.scores.is_empty() && self.visuals.is_empty()) || random_below(100) < 15 {
            return random_below(candidates.len());
        }
        candidates
            .iter()
            .enumerate()
            .map(|(index, wallpaper)| {
                let topic = self.category_score(&wallpaper.category);
                let appearance = if self.visuals.is_empty() {
                    0.0
                } else {
                    current_profile(paths, wallpaper).map_or(0.0, |sample| {
                        self.visuals
                            .iter()
                            .map(|liked| similarity(&sample, liked))
                            .sum::<f64>()
                            / self.visuals.len() as f64
                    })
                };
                (index, topic + appearance * 0.35 - index as f64 * 0.1)
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(0, |(index, _)| index)
    }
}

fn similarity(a: &ImageProfile, b: &ImageProfile) -> f64 {
    let rgb_diff: u32 = a
        .color
        .iter()
        .zip(b.color)
        .map(|(x, y)| u32::from(x.abs_diff(y)))
        .sum();
    let diff = rgb_diff
        + [
            a.brightness.abs_diff(b.brightness),
            a.saturation.abs_diff(b.saturation),
            a.contrast.abs_diff(b.contrast),
            a.complexity.abs_diff(b.complexity),
        ]
        .map(u32::from)
        .into_iter()
        .sum::<u32>();
    1.0 - f64::from(diff) / (7.0 * 255.0)
}

fn reset(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM taste_feedback", [])?;
    // A reset is a clean slate. Historical favorites must not be seeded again.
    checkpoint(&tx, -1)?;
    Ok(tx.commit()?)
}

#[tauri::command]
pub async fn reset_taste(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let _change = state.change.lock().await;
    reset(&mut state.conn.lock().unwrap()).map_err(|error| error.to_string())?;
    state.runtime.lock().unwrap().last_automatic = None;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn seeds_in_batches_deduplicates_feedback_and_resets_only_taste() {
        let (mut conn, _) = db::open(Path::new(":memory:")).unwrap();
        let paths = Paths {
            db: PathBuf::new(),
            wallpapers: PathBuf::new(),
            previews: PathBuf::new(),
            default_dir: PathBuf::new(),
        };
        conn.execute_batch(
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<300)
             INSERT INTO wallpapers(id, provider, remote_id, file_name, width, height, bytes, downloaded_at, category, is_favorite)
             SELECT 'test:'||x, 'test', x, 'fixture-'||x||'.jpg', 100, 100, 10, x, 'forest', 1 FROM n;
             INSERT INTO collections(name) VALUES ('Keep');
             INSERT INTO collection_members (collection_id, wallpaper_id) VALUES (1, 'test:1');",
        ).unwrap();
        let settings = Settings {
            personalized: true,
            provider: "local".into(),
            ..Settings::default()
        };
        db::save_settings(&conn, &settings).unwrap();
        let count = |db: &Connection| {
            db.query_row("SELECT count(*) FROM taste_feedback", [], |r| {
                r.get::<_, u32>(0)
            })
            .unwrap()
        };
        let now = Utc::now().timestamp();
        assert!(load(&mut conn, None, now).unwrap().category_score("forest") > 1.0);
        assert_eq!(count(&conn), 256);
        load(&mut conn, None, now).unwrap();
        load(&mut conn, Some(1), now).unwrap();
        assert_eq!(count(&conn), 300);
        for _ in 0..3 {
            record(&conn, &paths, &settings, "test:1", Signal::Favorite).unwrap();
            record(&conn, &paths, &settings, "test:1", Signal::Reuse).unwrap();
            record(&conn, &paths, &settings, "test:1", Signal::QuickSkip).unwrap();
        }
        assert_eq!(count(&conn), 302);
        let replacement = load(&mut conn, None, now).unwrap();
        assert!((0.0..=5.0).contains(&replacement.category_score("forest")));
        reset(&mut conn).unwrap();
        assert_eq!(load(&mut conn, None, now).unwrap().pick_search(), "");
        assert_eq!(count(&conn), 0);
        assert_eq!(db::favorites_page(&conn, 0).unwrap().total, 300);
        assert_eq!(
            conn.query_row("SELECT count(*) FROM collection_members", [], |r| r
                .get::<_, u32>(0))
                .unwrap(),
            1
        );
        assert!(db::load_settings(&conn).unwrap().personalized);
        record(&conn, &paths, &settings, "test:1", Signal::Collection).unwrap();
        assert_eq!(count(&conn), 1);
    }
}
