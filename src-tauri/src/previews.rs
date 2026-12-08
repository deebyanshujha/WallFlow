use crate::{db, engine::AppState, storage};
use anyhow::{bail, Result};
use image::{imageops::FilterType, DynamicImage, ImageEncoder, ImageReader};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};
use tauri::State;
use tokio::sync::Semaphore;

static DECODER: Semaphore = Semaphore::const_new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageProfile {
    pub color: [u8; 3],
    pub brightness: u8,
    pub saturation: u8,
    pub contrast: u8,
    pub complexity: u8,
}

#[derive(Serialize)]
pub struct Accent {
    light: String,
    dark: String,
}

fn cache_dir(root: &Path, source: &Path) -> Result<PathBuf> {
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    Ok(root.join(storage::sanitize_file_name(name)?))
}

fn cached_path(root: &Path, source: &Path) -> Result<PathBuf> {
    let metadata = source.symlink_metadata()?;
    if !metadata.is_file() || metadata.len() > storage::MAX_LOCAL_IMAGE_BYTES {
        bail!("wallpaper cannot be previewed");
    }
    let updated = metadata.modified()?.duration_since(UNIX_EPOCH)?.as_nanos();
    Ok(cache_dir(root, source)?.join(format!("1-{updated:x}.{:x}.jpg", metadata.len())))
}

fn decode(source: &Path) -> Result<DynamicImage> {
    storage::decode_limited(ImageReader::open(source)?.with_guessed_format()?)
}

fn thumbnail(root: &Path, source: &Path, repair: bool) -> Result<PathBuf> {
    let output = cached_path(root, source)?;
    if !repair && output.is_file() {
        return Ok(output);
    }
    let small = decode(source)?.thumbnail(480, 480);
    let profile = analyze(&small);
    let small = small.into_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 82).write_image(
        small.as_raw(),
        small.width(),
        small.height(),
        image::ExtendedColorType::Rgb8,
    )?;
    if cached_path(root, source)? != output {
        bail!("wallpaper changed while generating its preview");
    }
    let directory = output.parent().expect("preview has a directory");
    std::fs::create_dir_all(directory)?;
    storage::write_atomic(&output, &jpeg)?;
    let profile_path = output.with_extension("json");
    storage::write_atomic(&profile_path, &serde_json::to_vec(&profile)?)?;
    for entry in std::fs::read_dir(directory)?.flatten() {
        let path = entry.path();
        if path != output
            && path != profile_path
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(output)
}

pub fn forget(root: &Path, source: &Path) {
    if let Ok(directory) = cache_dir(root, source) {
        if let Ok(entries) = std::fs::read_dir(&directory) {
            for entry in entries.flatten() {
                let _ = std::fs::remove_file(entry.path());
            }
            let _ = std::fs::remove_dir(directory);
        }
    }
}

pub fn stored_profile(root: &Path, source: &Path) -> Result<ImageProfile> {
    let path = cached_path(root, source)?.with_extension("json");
    if path.symlink_metadata()?.len() > 1024 {
        bail!("invalid image profile");
    }
    let json = std::fs::read(path)?;
    Ok(serde_json::from_slice(&json)?)
}

fn profile(root: &Path, source: &Path) -> Result<ImageProfile> {
    if let Ok(saved) = stored_profile(root, source) {
        return Ok(saved);
    }
    let preview = thumbnail(root, source, false)?;
    if let Ok(saved) = stored_profile(root, source) {
        return Ok(saved);
    }
    let profile = analyze(&decode(&preview)?);
    storage::write_atomic(
        &preview.with_extension("json"),
        &serde_json::to_vec(&profile)?,
    )?;
    Ok(profile)
}

fn analyze(image: &DynamicImage) -> ImageProfile {
    let pixels = image.resize_exact(24, 24, FilterType::Triangle).into_rgb8();
    let mut histogram = [[0u32; 4]; 512];
    let mut totals = [0u32; 4];
    let mut previous = [0u32; 24];
    for (x, y, pixel) in pixels.enumerate_pixels() {
        let [r, g, b] = pixel.0.map(u32::from);
        let brightness = (54 * r + 183 * g + 19 * b) / 256;
        let saturation = r.max(g).max(b) - r.min(g).min(b);
        let index = ((r / 32) * 64 + (g / 32) * 8 + b / 32) as usize;
        let weight = 32 + saturation;
        for (sum, value) in
            histogram[index]
                .iter_mut()
                .zip([weight, r * weight, g * weight, b * weight])
        {
            *sum += value;
        }
        totals[0] += brightness;
        totals[1] += saturation;
        totals[2] += brightness * brightness;
        if y > 0 {
            totals[3] += brightness.abs_diff(previous[x as usize]);
        }
        previous[x as usize] = brightness;
    }
    let [weight, r, g, b] = *histogram.iter().max_by_key(|bin| bin[0]).unwrap();
    let count = 24.0 * 24.0;
    let mean = totals[0] as f64 / count;
    ImageProfile {
        color: [(r / weight) as u8, (g / weight) as u8, (b / weight) as u8],
        brightness: mean as u8,
        saturation: (totals[1] as f64 / count) as u8,
        contrast: (totals[2] as f64 / count - mean * mean).max(0.0).sqrt() as u8,
        complexity: (totals[3] / (24 * 23)) as u8,
    }
}

fn relative_luminance(color: [u8; 3]) -> f64 {
    let [r, g, b] = color.map(|channel| {
        let value = f64::from(channel) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn accent_rgb(color: [u8; 3], dark_panel: bool) -> [u8; 3] {
    let mix = if dark_panel { 255 } else { 0 };
    let reference = if dark_panel {
        [41, 41, 48]
    } else {
        [240, 240, 242]
    };
    let background = relative_luminance(reference);
    for percent in 0..=100 {
        let candidate =
            color.map(|c| ((u32::from(c) * (100 - percent) + mix * percent) / 100) as u8);
        let front = relative_luminance(candidate);
        if (front.max(background) + 0.05) / (front.min(background) + 0.05) >= 4.5
            && ((dark_panel && front > background) || (!dark_panel && front < background))
        {
            return candidate;
        }
    }
    [mix as u8; 3]
}

fn accent(color: [u8; 3]) -> Accent {
    let hex = |[r, g, b]: [u8; 3]| format!("#{r:02x}{g:02x}{b:02x}");
    Accent {
        light: hex(accent_rgb(color, false)),
        dark: hex(accent_rgb(color, true)),
    }
}

#[tauri::command]
pub async fn get_thumbnail(
    state: State<'_, Arc<AppState>>,
    id: String,
    repair: bool,
) -> Result<String, String> {
    let state = state.inner().clone();
    let permit = DECODER.acquire().await.map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || -> Result<String> {
        let _permit = permit;
        if id.is_empty() || id.len() > 512 {
            bail!("invalid wallpaper ID");
        }
        let wallpaper = db::get_wallpaper(&state.conn.lock().unwrap(), &id)?
            .ok_or_else(|| anyhow::anyhow!("wallpaper not found"))?;
        let source = state.paths.wallpaper_path(&wallpaper.file_name)?;
        let path = thumbnail(&state.paths.previews, &source, repair)?;
        Ok(path.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_adaptive_accent(
    state: State<'_, Arc<AppState>>,
) -> Result<Option<Accent>, String> {
    let state = state.inner().clone();
    let permit = DECODER.acquire().await.map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || -> Result<Option<Accent>> {
        let _permit = permit;
        let (settings, current) = {
            let conn = state.conn.lock().unwrap();
            let settings = db::load_settings(&conn)?;
            if !settings.adaptive_appearance {
                return Ok(None);
            }
            let current = settings
                .current_wallpaper_id
                .as_deref()
                .map(|id| db::get_wallpaper(&conn, id))
                .transpose()?
                .flatten();
            (settings, current)
        };
        let (root, source) = match current {
            Some(wallpaper) => (
                state.paths.previews.clone(),
                state.paths.wallpaper_path(&wallpaper.file_name)?,
            ),
            None => {
                let custom = state.paths.default_dir.join("default.jpg");
                let source = if settings.default_wallpaper_path.is_some() && custom.is_file() {
                    custom
                } else {
                    state.bundled_default.clone()
                };
                (state.paths.previews.join("_default"), source)
            }
        };
        Ok(Some(accent(profile(&root, &source)?.color)))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn accent_colors_pass_contrast_in_both_themes() {
        for color in [
            [0, 0, 0],
            [255, 255, 255],
            [235, 245, 38],
            [0, 90, 255],
            [105, 108, 111],
            [255, 0, 0],
        ] {
            for (dark, text, panel) in [
                (false, [255; 3], [240, 240, 242]),
                (true, [13, 13, 16], [41, 41, 48]),
            ] {
                let background = relative_luminance(accent_rgb(color, dark));
                for reference in [text, panel] {
                    let foreground = relative_luminance(reference);
                    assert!(
                        (background.max(foreground) + 0.05) / (background.min(foreground) + 0.05)
                            >= 4.5
                    );
                }
            }
        }
    }

    #[test]
    fn cached_thumbnail_is_bounded_repaired_and_replaced_without_touching_source() {
        let root = std::env::temp_dir().join(format!(
            "wallflow-preview-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        let source = root.join("fixture.png");
        let cache = root.join("previews");
        let original = include_bytes!("../resources/default-wallpaper.png");
        fs::write(&source, original).unwrap();
        let first = thumbnail(&cache, &source, false).unwrap();
        let preview = decode(&first).unwrap();
        assert_eq!(preview.width().max(preview.height()), 480);
        assert!(stored_profile(&cache, &source).is_ok());
        fs::write(&first, b"corrupt preview").unwrap();
        assert!(decode(&first).is_err());
        assert_eq!(thumbnail(&cache, &source, true).unwrap(), first);
        assert!(decode(&first).is_ok());
        assert_eq!(fs::read(&source).unwrap(), original);
        let replacement = image::RgbImage::from_pixel(320, 240, image::Rgb([24, 110, 200]));
        replacement.save(&source).unwrap();
        let second = thumbnail(&cache, &source, false).unwrap();
        assert_ne!(first, second);
        assert!(!first.exists());
        assert_eq!(
            stored_profile(&cache, &source).unwrap().color,
            [24, 110, 200]
        );
        fs::write(&source, b"corrupt source").unwrap();
        assert!(thumbnail(&cache, &source, false).is_err());
        fs::remove_file(&source).unwrap();
        assert!(thumbnail(&cache, &source, false).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
