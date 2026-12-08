use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Wallpaper {
    pub id: String,
    pub provider: String,
    pub remote_id: String,
    pub file_name: String,
    /// Dimensions of the file we actually stored.
    pub width: u32,
    pub height: u32,
    /// Dimensions of the original photo at the source, for reference in history.
    #[serde(default)]
    pub source_width: u32,
    #[serde(default)]
    pub source_height: u32,
    #[serde(default)]
    pub format: String,
    pub bytes: u64,
    pub downloaded_at: i64,
    pub category: String,
    pub author_name: Option<String>,
    pub author_url: Option<String>,
    pub source_url: Option<String>,
    pub is_favorite: bool,
    pub last_used_at: Option<i64>,
    /// Marked sketchy or NSFW at the source; hidden while NSFW is off.
    #[serde(default)]
    pub nsfw: bool,
    /// When a removed favorite entered the trash; `None` everywhere else.
    #[serde(default)]
    pub trashed_at: Option<i64>,
}

#[derive(Serialize)]
pub struct WallpaperPage {
    pub items: Vec<Wallpaper>,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub provider: String,
    /// Either "category" (use `category`) or "search" (use `search_query`).
    /// Empty only for settings saved before the choice existed; `db` fills it in.
    #[serde(default)]
    pub source_mode: String,
    /// Preset category. Empty means "anything" — the provider's random pool.
    pub category: String,
    /// Free-text wallpaper search, used only in "search" mode.
    #[serde(default)]
    pub search_query: String,
    pub interval_hours: u32,
    pub preferred_hour: u32,
    pub keep_recent: u32,
    pub max_storage_mb: u64,
    pub start_with_windows: bool,
    pub theme: String,
    pub default_wallpaper_path: Option<String>,
    pub next_change_at: i64,
    pub current_wallpaper_id: Option<String>,
    /// Lets providers that support it (Wallhaven, with a key) return sketchy
    /// and NSFW wallpapers, and lets the cache offer ones already downloaded.
    #[serde(default = "default_true")]
    pub allow_nsfw: bool,
    #[serde(default)]
    pub rotation_mode: RotationMode,
    #[serde(default)]
    pub collection_id: Option<i64>,
    #[serde(default)]
    pub collection_order: CollectionOrder,
    #[serde(default)]
    pub adaptive_appearance: bool,
    #[serde(default)]
    pub default_revision: u32,
    #[serde(default, deserialize_with = "deserialize_cycle")]
    pub cycle: crate::cycle::Cycle,
    #[serde(default)]
    pub personalized: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RotationMode {
    Collection,
    Dynamic,
    #[default]
    #[serde(other)]
    Interval,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectionOrder {
    Sequential,
    #[default]
    #[serde(other)]
    Shuffle,
}

fn deserialize_cycle<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<crate::cycle::Cycle, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // Works out of the box: Wallhaven needs no key for SFW wallpapers.
            provider: "wallhaven".into(),
            source_mode: "category".into(),
            category: "nature".into(),
            search_query: String::new(),
            interval_hours: 24,
            preferred_hour: 9,
            keep_recent: 7,
            max_storage_mb: 500,
            start_with_windows: false,
            theme: "system".into(),
            default_wallpaper_path: None,
            next_change_at: 0,
            current_wallpaper_id: None,
            allow_nsfw: true,
            rotation_mode: RotationMode::default(),
            collection_id: None,
            collection_order: CollectionOrder::default(),
            adaptive_appearance: false,
            default_revision: 0,
            cycle: crate::cycle::Cycle::default(),
            personalized: false,
        }
    }
}

impl Settings {
    /// What we actually ask the provider for: the user's own words in search
    /// mode, otherwise the category they picked. Empty means "anything".
    /// A search with nothing typed falls back to the category rather than
    /// silently turning into "anything".
    pub fn search_terms(&self) -> String {
        let q = self.search_query.trim();
        if self.source_mode == "automatic" {
            String::new()
        } else if self.source_mode == "search" && !q.is_empty() {
            q.to_string()
        } else {
            self.category.trim().to_string()
        }
    }

    /// Settings saved before `source_mode` existed treated a non-empty query
    /// as a search, so keep that meaning for them.
    pub fn normalize(&mut self) {
        if !self.cycle.valid_starts() {
            self.cycle.starts = crate::cycle::DEFAULT_STARTS;
        }
        if !matches!(
            self.source_mode.as_str(),
            "category" | "search" | "automatic"
        ) {
            self.source_mode = if self.search_query.trim().is_empty() {
                "category".into()
            } else {
                "search".into()
            };
        }
    }
}

/// Snapshot handed to the UI on every poll — one round trip, no chatty IPC.
#[derive(Debug, Clone, Serialize)]
pub struct AppStatus {
    pub settings: Settings,
    pub current: Option<Wallpaper>,
    pub network_active: bool,
    pub last_message: Option<String>,
    pub last_error: Option<String>,
    pub storage_used_bytes: u64,
    /// The part of storage the size budget applies to: not favorites or trash.
    pub history_bytes: u64,
    pub wallpaper_count: u32,
    pub screen_width: u32,
    pub screen_height: u32,
    pub has_api_key: bool,
    pub cycle_status: Option<crate::cycle::Window>,
}

/// What a provider is asked for. Deliberately carries no user identity,
/// no local paths, and no history beyond the ids we must not receive again.
#[derive(Debug, Clone)]
pub struct FetchRequest {
    /// Keywords to search for, from `Settings::search_terms`. Empty means
    /// "anything": the provider's general random pool.
    pub terms: String,
    pub width: u32,
    pub height: u32,
    pub exclude_remote_ids: Vec<String>,
    pub allow_nsfw: bool,
    pub single_attempt: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_decides_between_search_and_category() {
        let mut s = Settings {
            category: "nature".into(),
            search_query: "  blue cars  ".into(),
            ..Settings::default()
        };
        assert_eq!(
            s.search_terms(),
            "nature",
            "category mode ignores the query"
        );
        s.source_mode = "search".into();
        assert_eq!(s.search_terms(), "blue cars");
        s.search_query = "   ".into();
        assert_eq!(s.search_terms(), "nature", "empty search falls back");
        s.category = String::new();
        assert_eq!(s.search_terms(), "", "empty category means anything");
    }

    #[test]
    fn legacy_settings_with_a_query_become_search_mode() {
        let mut s = Settings {
            source_mode: String::new(),
            search_query: "cars".into(),
            ..Settings::default()
        };
        s.normalize();
        assert_eq!(s.source_mode, "search");
        let mut s = Settings {
            source_mode: String::new(),
            ..Settings::default()
        };
        s.normalize();
        assert_eq!(s.source_mode, "category");
    }
}

#[derive(Debug, Clone)]
pub struct RemoteWallpaper {
    pub remote_id: String,
    pub download_url: String,
    /// Size of the original photo at the source, before any server-side crop.
    pub source_width: u32,
    pub source_height: u32,
    pub author_name: Option<String>,
    pub author_url: Option<String>,
    pub source_url: Option<String>,
    /// Endpoint some providers require us to call once the image is actually
    /// used, so their download counts stay accurate (Unsplash API guidelines).
    pub download_trigger_url: Option<String>,
    pub nsfw: bool,
}
