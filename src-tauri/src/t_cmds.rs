/**
 * Tauri commands for frontend-backend communication.
 * project: Lap
 * author:  julyx10
 * date:    2024-08-08
 */
use crate::t_config::{self, AppConfig, Library, LibraryInfo, LibraryState};
use crate::t_face;
use crate::t_image;
use crate::t_montage;
use crate::metadata::apple_sidecar::{
    apple_aae_sidecar_paths, build_apple_sidecar_rename_plan,
    collect_original_rename_db_names, collect_replaced_file_ids_for_targets,
    preflight_rename_plan, resolve_group_primary_target,
    rollback_copied_transfers, rollback_rename_changes, rollback_renamed_sidecars,
};
use crate::t_similar;
use crate::t_sqlite::{
    ACamera, ACollection, ACollectionOrder, ACollectionSelectionCount, AFile, AFileCollection, AFolder, ALens, ALocation, ATag, ATagFileState,
    ATagSelectionCount, AThumb, ATimeLine, Album, AlbumDisplayOrder, FaceActionUndoSnapshot,
    FileFaceItem, GroupedQueryResult, ImageSearchParams, Person, PersonGroup, PersonGroupMembership,
    PersonPage, PersonPageRequest, PersonSuggestion, QueryParams, SmartQueryParams,
};
use crate::t_storage;
use crate::t_utils;
use crate::{t_ai, t_common, t_sqlite};
use crate::t_raw_display::RawDisplayOptions;

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, RwLock};
use tauri::{AppHandle, Emitter, Manager, State};

// Scoped refreshes and RAW thumbnail requests can open several connections.
// Keep their library stable until all reads and writes have completed.
pub(crate) static FILE_REFRESH_LIBRARY_LOCK: RwLock<()> = RwLock::new(());

// Linux serves clipboard data from its owner; keep it alive between commands.
// Serialize writes from the main window and separate viewer windows.
static FILE_PATH_CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);

fn with_library_context<T>(
    lock: &RwLock<()>,
    library_id: &str,
    current_library: impl FnOnce() -> Result<String, String>,
    operation: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let _guard = lock.read().map_err(|e| e.to_string())?;
    if current_library()? != library_id {
        return Err("Library changed".to_string());
    }
    operation()
}

pub(crate) fn with_current_library<T>(
    library_id: &str,
    operation: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    with_library_context(&FILE_REFRESH_LIBRARY_LOCK, library_id,
        t_config::current_library_id, operation)
}

// cancellation token for indexing
pub struct IndexCancellation(pub Arc<Mutex<HashMap<i64, bool>>>);
pub struct ImportCancellation(pub Arc<Mutex<ImportState>>);

pub struct ImportState {
    cancelled: bool,
    running: bool,
}

impl Default for ImportState {
    fn default() -> Self {
        Self { cancelled: false, running: false }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportOrganizeFinished {
    result: Option<crate::t_utils::ImportOrganizeResult>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbRequest {
    pub file_id: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SupportedFormatExtensions {
    pub image: Vec<String>,
    pub raw: Vec<String>,
    pub video: Vec<String>,
    pub options: Vec<ExtensionOption>,
}

// build info
include!(concat!(env!("OUT_DIR"), "/build_info.rs"));

// system region

pub struct StandaloneLaunchState(pub std::sync::Mutex<Option<String>>);

#[derive(serde::Serialize, Clone, Debug)]
pub struct StandaloneFileItem {
    pub id: i64,
    pub name: String,
    pub file_path: String,
    pub file_type: i32,
    pub size: u64,
}

#[derive(serde::Serialize, Clone, Debug)]
pub struct StandaloneDirectoryListing {
    pub files: Vec<StandaloneFileItem>,
    pub current_index: usize,
}

pub fn classify_standalone_file_type(path: &std::path::Path) -> Option<i32> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "heic" | "heif" | "avif" | "jxl" | "tif"
        | "tiff" | "bmp" | "ico" | "svg" => Some(1),
        "mp4" | "mov" | "mkv" | "webm" | "m4v" | "avi" | "wmv" | "flv" | "3gp" => Some(2),
        "dng" | "cr2" | "cr3" | "nef" | "nrw" | "arw" | "srf" | "sr2" | "raf" | "orf" | "rw2"
        | "pef" | "srw" | "3fr" | "iiq" | "x3f" | "erf" | "kdc" | "dcr" | "mrw" | "raw" => Some(3),
        _ => None,
    }
}

#[tauri::command]
pub fn get_standalone_launch_path(
    state: tauri::State<'_, StandaloneLaunchState>,
) -> Option<String> {
    state.0.lock().ok().and_then(|g| g.clone())
}

#[tauri::command]
pub fn list_standalone_directory_files(
    app_handle: tauri::AppHandle,
    file_path: String,
) -> Result<StandaloneDirectoryListing, String> {
    let target = std::path::PathBuf::from(&file_path);
    if !target.is_file() {
        return Err(format!("File not found: {file_path}"));
    }
    let parent = target
        .parent()
        .ok_or_else(|| format!("Cannot resolve parent directory for {file_path}"))?;

    // Grant asset protocol access to the opened file's directory so convertFileSrc works.
    let _ = app_handle
        .asset_protocol_scope()
        .allow_directory(parent, false);

    let mut entries: Vec<(String, std::path::PathBuf, i32, u64)> = Vec::new();
    let read_dir = std::fs::read_dir(parent)
        .map_err(|e| format!("Failed to read directory {}: {e}", parent.display()))?;
    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(file_type) = classify_standalone_file_type(&path) else {
            continue;
        };
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        entries.push((name.to_string(), path, file_type, size));
    }

    entries.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.0.cmp(&b.0)));

    let target_canon = std::fs::canonicalize(&target).unwrap_or_else(|_| target.clone());
    let mut current_index = 0usize;
    let files: Vec<StandaloneFileItem> = entries
        .into_iter()
        .enumerate()
        .map(|(idx, (name, path, file_type, size))| {
            let path_canon = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if path_canon == target_canon {
                current_index = idx;
            }
            StandaloneFileItem {
                id: -((idx as i64) + 1),
                name,
                file_path: path.to_string_lossy().into_owned(),
                file_type,
                size,
            }
        })
        .collect();

    Ok(StandaloneDirectoryListing {
        files,
        current_index,
    })
}

#[derive(serde::Serialize, Clone, Debug, Default)]
pub struct StandaloneFileMetadata {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub e_make: Option<String>,
    pub e_model: Option<String>,
    pub e_lens_model: Option<String>,
    pub e_exposure_time: Option<String>,
    pub e_f_number: Option<String>,
    pub e_iso_speed: Option<String>,
    pub e_focal_length: Option<String>,
    pub e_date_time: Option<String>,
}

#[tauri::command]
pub async fn get_standalone_file_metadata(
    file_path: String,
) -> Result<StandaloneFileMetadata, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut meta = StandaloneFileMetadata::default();
        let dims = if classify_standalone_file_type(std::path::Path::new(&file_path)) == Some(3) {
            crate::t_libraw::get_raw_dimensions(&file_path)
                .ok()
                .filter(|&(w, h)| w > 0 && h > 0)
                .or_else(|| crate::t_image::get_image_dimensions(&file_path).ok())
        } else {
            crate::t_image::get_image_dimensions(&file_path).ok()
        };
        if let Some((w, h)) = dims.filter(|&(w, h)| w > 0 && h > 0) {
            meta.width = Some(w);
            meta.height = Some(h);
        }
        if let Some(exif) = crate::t_image::read_exif_permissive(&file_path) {
            let field_str = |tag: exif::Tag| -> Option<String> {
                exif.get_field(tag, exif::In::PRIMARY)
                    .map(|f| f.display_value().with_unit(&exif).to_string())
                    .map(|s| s.trim().trim_matches('"').to_string())
                    .filter(|s| !s.is_empty())
            };
            meta.e_make = field_str(exif::Tag::Make);
            meta.e_model = field_str(exif::Tag::Model);
            meta.e_lens_model = field_str(exif::Tag::LensModel);
            meta.e_exposure_time = field_str(exif::Tag::ExposureTime);
            meta.e_f_number = field_str(exif::Tag::FNumber);
            meta.e_iso_speed = field_str(exif::Tag::PhotographicSensitivity);
            meta.e_focal_length = field_str(exif::Tag::FocalLength);
            meta.e_date_time = field_str(exif::Tag::DateTimeOriginal)
                .or_else(|| field_str(exif::Tag::DateTimeDigitized))
                .or_else(|| field_str(exif::Tag::DateTime));
        }
        Ok(meta)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct GpxTrackOverlay {
    pub file_path: String,
    pub file_name: String,
    pub name: String,
    pub segments: Vec<Vec<[f64; 2]>>,
}

fn parse_gpx_content(content: &str, file_path: &str, file_name: &str) -> Vec<GpxTrackOverlay> {
    use quick_xml::events::Event;
    use quick_xml::Reader;

    let mut reader = Reader::from_str(content);
    reader.config_mut().trim_text(true);

    let mut tracks: Vec<GpxTrackOverlay> = Vec::new();
    let mut in_trk = false;
    let mut in_rte = false;
    let mut in_trkseg = false;
    let mut in_name = false;
    let mut current_name = String::new();
    let mut current_segments: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut current_points: Vec<[f64; 2]> = Vec::new();

    let parse_lat_lon = |e: &quick_xml::events::BytesStart<'_>| -> Option<[f64; 2]> {
        let mut lat: Option<f64> = None;
        let mut lon: Option<f64> = None;
        for attr in e.attributes().flatten() {
            let key = attr.key.as_ref();
            if key == b"lat" {
                lat = std::str::from_utf8(&attr.value).ok()?.trim().parse::<f64>().ok();
            } else if key == b"lon" {
                lon = std::str::from_utf8(&attr.value).ok()?.trim().parse::<f64>().ok();
            }
        }
        let (lat, lon) = (lat?, lon?);
        if lat.is_finite()
            && lon.is_finite()
            && (-90.0..=90.0).contains(&lat)
            && (-180.0..=180.0).contains(&lon)
        {
            Some([lat, lon])
        } else {
            None
        }
    };

    let downsample = |pts: Vec<[f64; 2]>| -> Vec<[f64; 2]> {
        const MAX_PTS: usize = 2000;
        if pts.len() <= MAX_PTS {
            return pts;
        }
        let step = (pts.len() - 1) as f64 / (MAX_PTS - 1) as f64;
        let mut out = Vec::with_capacity(MAX_PTS);
        for i in 0..MAX_PTS - 1 {
            out.push(pts[(i as f64 * step).round() as usize]);
        }
        if let Some(&last) = pts.last() {
            out.push(last);
        }
        out
    };

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => match e.local_name().as_ref() {
                b"trk" => {
                    in_trk = true;
                    current_name.clear();
                    current_segments.clear();
                }
                b"rte" => {
                    in_rte = true;
                    current_name.clear();
                    current_points.clear();
                }
                b"trkseg" if in_trk => {
                    in_trkseg = true;
                    current_points.clear();
                }
                b"trkpt" if in_trk && in_trkseg => {
                    if let Some(pt) = parse_lat_lon(e) {
                        current_points.push(pt);
                    }
                }
                b"rtept" if in_rte => {
                    if let Some(pt) = parse_lat_lon(e) {
                        current_points.push(pt);
                    }
                }
                b"name" if (in_trk || in_rte) && !in_trkseg => {
                    in_name = true;
                }
                _ => {}
            },
            Ok(Event::Empty(ref e)) => match e.local_name().as_ref() {
                b"trkpt" if in_trk && in_trkseg => {
                    if let Some(pt) = parse_lat_lon(e) {
                        current_points.push(pt);
                    }
                }
                b"rtept" if in_rte => {
                    if let Some(pt) = parse_lat_lon(e) {
                        current_points.push(pt);
                    }
                }
                _ => {}
            },
            Ok(Event::Text(e)) if in_name => {
                if let Ok(text) = e.unescape() {
                    current_name.push_str(text.trim());
                }
            }
            Ok(Event::End(ref e)) => match e.local_name().as_ref() {
                b"name" => in_name = false,
                b"trkseg" if in_trk => {
                    in_trkseg = false;
                    if current_points.len() >= 2 {
                        current_segments.push(downsample(std::mem::take(&mut current_points)));
                    } else {
                        current_points.clear();
                    }
                }
                b"trk" if in_trk => {
                    in_trk = false;
                    if !current_segments.is_empty() {
                        let name = if current_name.is_empty() {
                            file_name.to_string()
                        } else {
                            std::mem::take(&mut current_name)
                        };
                        tracks.push(GpxTrackOverlay {
                            file_path: file_path.to_string(),
                            file_name: file_name.to_string(),
                            name,
                            segments: std::mem::take(&mut current_segments),
                        });
                    }
                }
                b"rte" if in_rte => {
                    in_rte = false;
                    if current_points.len() >= 2 {
                        let name = if current_name.is_empty() {
                            file_name.to_string()
                        } else {
                            std::mem::take(&mut current_name)
                        };
                        tracks.push(GpxTrackOverlay {
                            file_path: file_path.to_string(),
                            file_name: file_name.to_string(),
                            name,
                            segments: vec![downsample(std::mem::take(&mut current_points))],
                        });
                    } else {
                        current_points.clear();
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    tracks
}

#[tauri::command]
pub async fn load_gpx_tracks(
    folder_paths: Vec<String>,
    include_subfolders: Option<bool>,
) -> Result<Vec<GpxTrackOverlay>, String> {
    let recursive = include_subfolders.unwrap_or(true);
    tauri::async_runtime::spawn_blocking(move || {
        let mut seen = std::collections::HashSet::new();
        let mut gpx_files: Vec<std::path::PathBuf> = Vec::new();
        for dir in folder_paths {
            let root = std::path::PathBuf::from(&dir);
            if !root.is_dir() {
                continue;
            }
            let walker = walkdir::WalkDir::new(&root)
                .max_depth(if recursive { 8 } else { 1 })
                .follow_links(false);
            for entry in walker.into_iter().flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let is_gpx = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("gpx"));
                if !is_gpx {
                    continue;
                }
                let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                if seen.insert(canon) {
                    gpx_files.push(path.to_path_buf());
                    if gpx_files.len() >= 50 {
                        break;
                    }
                }
            }
            if gpx_files.len() >= 50 {
                break;
            }
        }
        gpx_files.sort();

        let mut all_tracks = Vec::new();
        for path in gpx_files {
            if let Ok(content) = std::fs::read_to_string(&path) {
                let file_path = path.to_string_lossy().into_owned();
                let file_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("track.gpx")
                    .to_string();
                all_tracks.extend(parse_gpx_content(&content, &file_path, &file_name));
            }
        }
        Ok(all_tracks)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn open_main_window(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, StandaloneLaunchState>,
) -> Result<(), String> {
    if let Ok(mut guard) = state.0.lock() {
        *guard = None;
    }
    if let Some(window) = app_handle.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    Ok(())
}

/// Read the OS color scheme when WebView `prefers-color-scheme` is unreliable (Linux/WebKitGTK).
/// Returns `Some("dark")`, `Some("light")`, or `None` to fall back to `matchMedia`.
#[tauri::command]
pub async fn get_system_theme() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        detect_linux_system_theme().await.map(str::to_string)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(any(target_os = "linux", test))]
fn parse_portal_color_scheme(output: &str) -> Option<&'static str> {
    // XDG Desktop Portal Settings.Read returns e.g. "(<<uint32 1>>,)"
    // 0 = no preference (light in GNOME), 1 = prefer-dark, 2 = prefer-light
    if output.contains("uint32 1") {
        Some("dark")
    } else if output.contains("uint32 0") || output.contains("uint32 2") {
        Some("light")
    } else {
        None
    }
}

#[cfg(any(target_os = "linux", test))]
fn parse_gsettings_color_scheme(output: &str) -> Option<&'static str> {
    let value = output.trim().trim_matches('\'').trim_matches('"');
    match value {
        "prefer-dark" => Some("dark"),
        "default" | "prefer-light" => Some("light"),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
async fn run_command_stdout_with_timeout(program: &str, args: &[&str]) -> Option<String> {
    use std::time::Duration;
    use tokio::process::Command;

    let mut cmd = Command::new(program);
    cmd.args(args).kill_on_drop(true);

    let output = tokio::time::timeout(Duration::from_millis(500), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(target_os = "linux")]
async fn detect_linux_system_theme() -> Option<&'static str> {
    // 1. XDG Desktop Portal (GNOME 42+, KDE Plasma 5.24+, COSMIC, etc.)
    if let Some(stdout) = run_command_stdout_with_timeout(
        "gdbus",
        &[
            "call",
            "--session",
            "--dest",
            "org.freedesktop.portal.Desktop",
            "--object-path",
            "/org/freedesktop/portal/desktop",
            "--method",
            "org.freedesktop.portal.Settings.Read",
            "org.freedesktop.appearance",
            "color-scheme",
        ],
    )
    .await
    {
        if let Some(theme) = parse_portal_color_scheme(&stdout) {
            return Some(theme);
        }
    }

    // 2. Fallback: GNOME gsettings color-scheme
    if let Some(stdout) = run_command_stdout_with_timeout(
        "gsettings",
        &["get", "org.gnome.desktop.interface", "color-scheme"],
    )
    .await
    {
        if let Some(theme) = parse_gsettings_color_scheme(&stdout) {
            return Some(theme);
        }
    }

    // 3. Fallback: GNOME GTK theme name
    if let Some(stdout) = run_command_stdout_with_timeout(
        "gsettings",
        &["get", "org.gnome.desktop.interface", "gtk-theme"],
    )
    .await
    {
        let value = stdout
            .trim()
            .trim_matches('\'')
            .trim_matches('"')
            .to_ascii_lowercase();
        if !value.is_empty() {
            return Some(if value.ends_with("-dark") || value.contains("dark") {
                "dark"
            } else {
                "light"
            });
        }
    }

    None
}

/// Read the region used for dates and times, independently of UI language.
#[tauri::command]
pub fn get_system_region_locale() -> Result<Option<String>, String> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Globalization::GetUserDefaultLocaleName;

        // LOCALE_NAME_MAX_LENGTH includes the terminating null character.
        let mut name = [0u16; 85];
        // SAFETY: the API receives a writable slice and its exact capacity.
        let length = unsafe { GetUserDefaultLocaleName(&mut name) };
        if length == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        String::from_utf16(&name[..length as usize - 1])
            .map(Some)
            .map_err(|error| error.to_string())
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::NSLocale;

        // currentLocale includes the user's region; preferredLanguages does not.
        let identifier = NSLocale::currentLocale().localeIdentifier().to_string();
        Ok(normalize_locale_identifier(&identifier))
    }
    #[cfg(target_os = "linux")]
    {
        Ok(time_locale_from_env(|key| std::env::var(key).ok()))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        Ok(None)
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn normalize_locale_identifier(identifier: &str) -> Option<String> {
    let identifier = identifier.trim();
    if identifier.is_empty() {
        return None;
    }
    // POSIX encoding suffixes and legacy locale modifiers are not BCP-47 tags.
    let base = identifier.split(['.', '@']).next()?;
    if base == "C" || base == "POSIX" {
        // Intl has no C locale; use English as its formatting approximation.
        return Some("en-US".to_string());
    }
    if base.is_empty() {
        return None;
    }
    Some(base.replace('_', "-"))
}

#[cfg(any(target_os = "linux", test))]
fn time_locale_from_env(mut get: impl FnMut(&str) -> Option<String>) -> Option<String> {
    // LANGUAGE and LC_MESSAGES affect translations, not date/time formatting.
    ["LC_ALL", "LC_TIME", "LANG"]
        .into_iter()
        .find_map(|key| get(key).filter(|value| !value.trim().is_empty()))
        .and_then(|value| normalize_locale_identifier(&value))
}

// library

/// get app config (libraries list and current library)
#[tauri::command]
pub fn get_app_config() -> Result<AppConfig, String> {
    t_config::load_app_config()
}

fn extension_option(ext: &str) -> ExtensionOption {
    ExtensionOption {
        value: ext.to_string(),
        label: format!(
            "{} ({})",
            ext.to_ascii_uppercase(),
            t_common::extension_description(ext)
        ),
    }
}

/// get supported file format extensions for smart album filters
#[tauri::command]
pub fn get_supported_format_extensions() -> SupportedFormatExtensions {
    let image: Vec<String> = t_common::NORMAL_IMGS
        .iter()
        .chain(t_common::FFMPEG_BACKED_IMGS.iter())
        .chain(t_common::AFFINITY_IMGS.iter())
        .map(|ext| ext.to_string())
        .collect();
    let raw: Vec<String> = t_common::RAW_IMGS
        .iter()
        .map(|ext| ext.to_string())
        .collect();
    let video: Vec<String> = t_common::VIDEOS.iter().map(|ext| ext.to_string()).collect();
    let mut options: Vec<ExtensionOption> = image
        .iter()
        .chain(raw.iter())
        .chain(video.iter())
        .map(|ext| extension_option(ext))
        .collect();
    options.sort_by(|a, b| a.value.cmp(&b.value));

    SupportedFormatExtensions {
        image,
        raw,
        video,
        options,
    }
}

/// Return formats whose preview pixels are generated through the bundled
/// FFmpeg sidecar, so the frontend can avoid racing the preview with a
/// thumbnail placeholder.
#[tauri::command]
pub fn get_ffmpeg_backed_image_extensions() -> Vec<String> {
    t_common::FFMPEG_BACKED_IMGS
        .iter()
        .map(|ext| (*ext).to_string())
        .collect()
}

/// Whether the host GStreamer stack can create `autoaudiosink`, which WebKitGTK
/// needs for in-webview video playback (#313). The Linux AppImage ships no
/// GStreamer of its own, so when the host lacks the element WebKitGTK crashes
/// its WebProcess on a NULL element instead of degrading gracefully. Report
/// "unavailable" only when the probe positively confirms the element is
/// missing; if the probe tool itself is absent, keep current behavior.
#[tauri::command]
pub fn check_gstreamer_available() -> bool {
    use std::sync::OnceLock;
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(probe_gstreamer_available)
}

fn probe_gstreamer_available() -> bool {
    if !cfg!(target_os = "linux") {
        return true;
    }
    match Command::new("gst-inspect-1.0")
        .args(["autoaudiosink"])
        .env("LC_ALL", "C")
        .stdout(std::process::Stdio::null())
        .output()
    {
        Ok(output) => !gstreamer_element_missing(output.status.code(), &output.stderr),
        Err(_) => true,
    }
}

fn gstreamer_element_missing(exit_code: Option<i32>, stderr: &[u8]) -> bool {
    exit_code.is_some_and(|code| code != 0)
        && String::from_utf8_lossy(stderr).lines().any(|line|
            line.trim() == "No such element or plugin 'autoaudiosink'")
}

/// set last selected item index
#[tauri::command]
pub async fn set_last_selected_item_index(index: i64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        t_config::update_app_config(|config| {
            config.last_selected_item_index = index;
            Ok(())
        })
    })
    .await
    .map_err(|e| format!("Failed to save selected item index: {}", e))?
}

#[tauri::command]
pub fn get_thumbnail_cache_location() -> Result<crate::t_cache_storage::CacheLocation, String> {
    crate::t_cache_storage::location()
}

#[tauri::command]
pub async fn get_thumbnail_cache_migration_count() -> Result<u64, crate::t_cache_storage::CacheChangeError> {
    tauri::async_runtime::spawn_blocking(crate::t_cache_storage::migration_file_count)
        .await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn change_thumbnail_cache_location(
    new_dir: Option<String>,
    operation_id: String,
    allow_missing_source: Option<bool>,
    on_progress: tauri::ipc::Channel<crate::t_cache_storage::CacheProgress>,
    status_state: State<'_, t_face::FaceIndexingStatus>,
) -> Result<crate::t_cache_storage::CacheChangeResult, crate::t_cache_storage::CacheChangeError> {
    ensure_db_storage_change_allowed(&status_state)?;
    let operation = crate::t_cache_storage::MigrationOperation::begin(operation_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = cache_migration_library_guard(&operation.cancellation)?;
        crate::t_cache_storage::change(new_dir, allow_missing_source.unwrap_or(false), &operation.cancellation, |progress| { let _ = on_progress.send(progress); })
    }).await.map_err(|e| e.to_string())?
}

fn cache_migration_library_guard(
    cancellation: &crate::t_cache_storage::MigrationCancellation,
) -> Result<std::sync::RwLockWriteGuard<'static, ()>, crate::t_cache_storage::CacheChangeError> {
    loop {
        cancellation.check()?;
        match FILE_REFRESH_LIBRARY_LOCK.try_write() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(error) => return Err(error.to_string().into()),
        }
    }
}

#[tauri::command]
pub fn cancel_thumbnail_cache_migration(operation_id: String) -> Result<bool, String> {
    crate::t_cache_storage::cancel_migration(&operation_id)
}

#[tauri::command]
pub fn get_db_storage_dir() -> Result<String, String> {
    t_storage::get_db_storage_dir()
}

#[tauri::command]
pub fn is_using_custom_db_storage() -> Result<bool, String> {
    t_storage::is_using_custom_db_storage()
}

fn ensure_db_storage_change_allowed(
    status_state: &State<t_face::FaceIndexingStatus>,
) -> Result<(), String> {
    if t_storage::is_db_migration_in_progress() {
        return Err("Database storage migration is already in progress.".to_string());
    }

    if t_utils::has_active_album_scans() {
        return Err(
            "Cannot change database storage while library indexing is running.".to_string(),
        );
    }

    if *status_state.0.lock().unwrap_or_else(|e| e.into_inner()) {
        return Err("Cannot change database storage while face indexing is running.".to_string());
    }

    if t_sqlite::has_active_thumb_background_tasks() {
        return Err(
            "Cannot change database storage while thumbnails are still being generated."
                .to_string(),
        );
    }

    Ok(())
}

#[tauri::command]
pub async fn change_db_storage_dir(
    new_dir: String,
    status_state: State<'_, t_face::FaceIndexingStatus>,
) -> Result<t_storage::DbStorageChangeResult, String> {
    ensure_db_storage_change_allowed(&status_state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK.write().map_err(|e| e.to_string())?;
        let result = t_storage::change_db_storage_dir(&new_dir);
        if result.is_ok() {
            revalidate_db_after_path_change();
        }
        result
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn reset_db_storage_dir(
    status_state: State<'_, t_face::FaceIndexingStatus>,
) -> Result<t_storage::DbStorageChangeResult, String> {
    ensure_db_storage_change_allowed(&status_state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK.write().map_err(|e| e.to_string())?;
        let result = t_storage::reset_db_storage_dir();
        if result.is_ok() {
            revalidate_db_after_path_change();
        }
        result
    }).await.map_err(|e| e.to_string())?
}

/// The db file moved to a new path without going through switch_library, so drop stale pooled
/// connections and re-evaluate the corruption mark for the new current path (create_db clears or
/// re-sets it and re-runs migrations). Errors are logged, not propagated: the move already
/// succeeded and the command's contract returns the new directory.
fn revalidate_db_after_path_change() {
    t_sqlite::clear_conn_pool();
    if let Err(e) = t_sqlite::create_db() {
        eprintln!("db storage dir changed: post-move create_db failed: {}", e);
    }
}

#[tauri::command]
pub fn add_library(name: &str) -> Result<Library, String> {
    t_config::add_library(name)
}

/// hide a library
#[tauri::command]
pub fn hide_library(id: &str, hidden: bool) -> Result<(), String> {
    t_config::hide_library(id, hidden)
}

/// reorder libraries
#[tauri::command]
pub fn reorder_libraries(ids: Vec<String>) -> Result<(), String> {
    t_config::reorder_libraries(ids)
}

/// edit library name
#[tauri::command]
pub fn edit_library(id: &str, name: &str) -> Result<(), String> {
    t_config::edit_library(id, name)
}

fn cancel_all_library_background_jobs(app_handle: &tauri::AppHandle) {
    if let Some(state) = app_handle.try_state::<IndexCancellation>() {
        if let Ok(mut flags) = state.0.lock() {
            for flag in flags.values_mut() {
                *flag = true;
            }
        }
    }
    if let Some(state) = app_handle.try_state::<crate::t_face::FaceIndexCancellation>() {
        let mut cancelled = state.0.lock().unwrap_or_else(|e| e.into_inner());
        *cancelled = true;
    }
    if let Some(state) = app_handle.try_state::<crate::t_dedup::DedupState>() {
        state.cancel_flag.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    if let Some(state) = app_handle.try_state::<crate::t_similar::SimilarState>() {
        state.cancel_flag.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    if let Some(state) = app_handle.try_state::<ImportCancellation>() {
        let mut import = state.0.lock().unwrap_or_else(|e| e.into_inner());
        import.cancelled = true;
    }
    t_utils::cancel_folder_mtime_sync();
}

/// remove a library (also deletes the database file)
#[tauri::command]
pub async fn remove_library(app_handle: tauri::AppHandle, id: String) -> Result<(), String> {
    let removing_active = t_config::current_library_id().ok().as_deref() == Some(id.as_str());
    if removing_active {
        cancel_all_library_background_jobs(&app_handle);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK.write().map_err(|e| e.to_string())?;
        let is_active = t_config::current_library_id().ok().as_deref() == Some(id.as_str());
        if is_active {
            t_utils::clear_album_accessibility();
            t_sqlite::clear_conn_pool();
        }
        t_config::remove_library(&id)?;
        if is_active {
            let _ = t_sqlite::create_db();
        }
        Ok(())
    }).await.map_err(|e| e.to_string())?
}

/// Startup integrity check result for the selected library.
#[tauri::command]
pub fn is_database_corrupted() -> bool {
    t_sqlite::is_database_corrupted()
}

/// switch to a different library
#[tauri::command]
pub async fn switch_library(app_handle: tauri::AppHandle, id: String) -> Result<(), String> {
    cancel_all_library_background_jobs(&app_handle);
    // The blocking task reports whether the target library turned out to be corrupt, deciding from
    // create_db's returned error itself rather than re-reading the process-global flag afterwards
    // (which a concurrent switch could resolve against a different library).
    let corrupted = tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        let _guard = FILE_REFRESH_LIBRARY_LOCK.write().map_err(|e| e.to_string())?;
        t_config::switch_library(&id)?;
        t_utils::clear_album_accessibility();
        t_sqlite::clear_conn_pool();
        match t_sqlite::create_db() {
            Ok(()) => Ok(false),
            Err(e) if e == t_sqlite::DB_CORRUPTED_MSG => Ok(true),
            Err(e) => Err(e),
        }
    })
    .await
    .map_err(|e| format!("Failed to join switch library task: {}", e))??;

    if corrupted {
        return Ok(());
    }
    t_utils::restore_album_scopes(&app_handle)?;
    tauri::async_runtime::spawn_blocking(|| -> Result<(), String> {
        let mut albums = Album::get_all_albums()
            .map_err(|e| format!("Error while checking albums after switching library: {}", e))?;
        t_utils::refresh_all_album_accessibility(&mut albums);
        Ok(())
    })
    .await
    .map_err(|e| format!("Failed to join album accessibility check: {}", e))??;
    t_utils::start_folder_mtime_sync(app_handle.clone());
    if let Ok(library_id) = t_config::current_library_id() {
        t_utils::spawn_background_embedding_worker(app_handle, library_id);
    }
    Ok(())
}

#[tauri::command]
pub async fn get_thumbnail_cache_size() -> Result<u64, String> {
    tauri::async_runtime::spawn_blocking(t_config::get_thumbnail_cache_size)
        .await
        .map_err(|error| format!("Failed to join thumbnail cache size task: {error}"))?
}

/// get library statistics
#[tauri::command]
pub async fn get_library_info(id: String) -> Result<LibraryInfo, String> {
    tauri::async_runtime::spawn_blocking(move || t_config::get_library_info(&id))
        .await
        .map_err(|e| format!("Failed to join library info task: {}", e))?
}

/// save library state
#[tauri::command]
pub async fn save_library_state(id: String, state: LibraryState) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || t_config::save_library_state(&id, state))
        .await
        .map_err(|e| format!("Failed to save library state: {}", e))?
}

/// get library state
#[tauri::command]
pub fn get_library_state(id: &str) -> Result<LibraryState, String> {
    t_config::get_library_state(id)
}

/// get current library state
#[tauri::command]
pub fn get_current_library_state() -> Result<LibraryState, String> {
    t_config::get_current_library_state()
}

// album

/// get all albums
#[tauri::command]
pub fn get_all_albums(refresh_accessibility: bool) -> Result<Vec<Album>, String> {
    // Best-effort: repair stale covers so the album list never renders a
    // broken thumbnail.
    let albums = Album::get_all_albums()
        .map_err(|e| format!("Error while getting all albums: {}", e))?;
    for album in &albums {
        if let Some(album_id) = album.id {
            let _ = Album::auto_set_cover(album_id);
        }
    }

    // Reload to reflect any repaired covers.
    let mut albums = Album::get_all_albums()
        .map_err(|e| format!("Error while getting all albums: {}", e))?;
    if refresh_accessibility {
        t_utils::refresh_all_album_accessibility(&mut albums);
    } else {
        for album in &mut albums {
            t_utils::apply_album_accessibility(album);
        }
    }
    Ok(albums)
}

/// Get the indexed folder records used by the album sidebar search.
#[tauri::command]
pub fn get_all_album_folders(include_excluded: Option<bool>) -> Result<Vec<AFolder>, String> {
    if include_excluded == Some(true) {
        return AFolder::get_all_with_scan_state();
    }
    let albums = Album::get_all_albums()?;
    Ok(AFolder::get_all_with_scan_state()?.into_iter().filter(|folder| albums.iter()
        .find(|album| album.id == Some(folder.album_id))
        .is_some_and(|album| !album.excludes_path(std::path::Path::new(&folder.path)))).collect())
}

/// batch-generate thumbnails for a directory into an output folder
#[tauri::command]
pub fn generate_directory_thumbnails(
    dir_path: &str,
    output_dir: &str,
    thumbnail_size: u32,
) -> Result<t_image::BatchThumbnailStats, String> {
    t_image::generate_directory_thumbnails(dir_path, output_dir, thumbnail_size)
}

/// Compare the catalog with a recursively enumerated target directory.
#[tauri::command]
pub async fn preview_album_relink(
    library_id: String,
    album_id: i64,
    expected_path: String,
    target: Option<String>,
    request_id: String,
    on_progress: tauri::ipc::Channel<crate::t_utils::RelinkProgress>,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        t_utils::preview_album_relink(&library_id, album_id, &expected_path, target.as_deref(), &request_id,
            |progress| on_progress.send(progress).map_err(|_| "album.relink.errors.cancelled".into()))
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn cancel_album_relink(request_id: String) {
    t_utils::cancel_album_relink(&request_id);
}

/// Relink an album to a new path.
#[tauri::command]
pub async fn relink_album(
    app_handle: tauri::AppHandle,
    library_id: String,
    album_id: i64,
    expected_path: String,
    target: String,
) -> Result<Album, String> {
    tauri::async_runtime::spawn_blocking(move || {
        t_utils::relink_album(&app_handle, &library_id, album_id, &expected_path, &target)
    }).await.map_err(|e| e.to_string())?
}

/// get one album
#[tauri::command]
pub async fn get_album(album_id: i64) -> Result<Album, String> {
    let library_id = t_config::current_library_id()?;
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || {
            let mut album = Album::get_album_by_id(album_id)
                .map_err(|e| format!("Error while getting one album: {}", e))?;
            t_utils::apply_album_accessibility(&mut album);
            Ok(album)
        })
    })
    .await
    .map_err(|e| format!("Failed to get album: {}", e))?
}

/// Recheck one album root when the user selects that album or one of its folders.
#[tauri::command]
pub async fn check_album_accessibility(album_id: i64) -> Result<bool, String> {
    let library_id = t_config::current_library_id()?;
    tauri::async_runtime::spawn_blocking(move || {
        let (mut album, generation) = with_current_library(&library_id, || {
            let album = Album::get_album_by_id(album_id)
                .map_err(|e| format!("Error while checking album accessibility: {}", e))?;
            Ok((album, t_utils::album_accessibility_generation()))
        })?;
        // Network I/O must not hold the library-switch lock. Ignore stale probes.
        t_utils::refresh_album_accessibility_if_current(&mut album, generation);
        if generation != t_utils::album_accessibility_generation() {
            return Err("Library changed".to_string());
        }
        Ok(album.is_accessible)
    }).await.map_err(|e| format!("Album accessibility check failed: {e}"))?
}

/// recount files for an album and return updated album
#[tauri::command]
pub fn recount_album(album_id: i64) -> Result<Album, String> {
    Album::recount_album(album_id).map_err(|e| format!("Error while recounting album: {}", e))
}

#[tauri::command]
pub async fn get_album_visible_counts(album_id: Option<i64>) -> Result<HashMap<i64, i64>, String> {
    let library_id = t_config::current_library_id()?;
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || Album::get_visible_counts(album_id))
    }).await.map_err(|e| format!("Album count task failed: {e}"))?
}

#[tauri::command]
pub async fn get_album_scan_counts(album_id: i64) -> Result<t_sqlite::FolderScanCounts, String> {
    let library_id = t_config::current_library_id()?;
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || t_sqlite::FolderScanState::album_counts(album_id))
    }).await.map_err(|e| format!("Album scan count task failed: {e}"))?
}

/// add an album
#[tauri::command]
pub fn add_album(app_handle: tauri::AppHandle, folder_path: &str, name: String, description: String,
    file_types: i64, small_image_filter: i64, excluded_folders: Vec<String>, scan_immediately: Option<bool>) -> Result<Album, String> {
    t_utils::authorize_directory_scope(&app_handle, folder_path).map_err(|e| {
        format!(
            "Error while authorizing album folder '{}': {}",
            folder_path, e
        )
    })?;

    let album = Album::add_album_to_db(folder_path)?;
    let id = album.id.ok_or("New album has no id")?;
    let save = Album::edit(id, &name, &description, file_types, small_image_filter, &excluded_folders)
        .and_then(|_| {
            if !scan_immediately.unwrap_or(true) {
                t_sqlite::FolderScanState::defer_album(id, folder_path)?;
            }
            Ok(())
        });
    if let Err(error) = save {
        let _ = Album::delete_from_db(id);
        return Err(error);
    }
    Album::get_album_by_id(id)
}

/// edit an album
#[tauri::command]
pub async fn edit_album(state: State<'_, IndexCancellation>, id: i64, name: String, description: String,
    file_types: i64, small_image_filter: i64, excluded_folders: Vec<String>) -> Result<usize, String> {
    // Block new scans/syncs, then finish cancellation before changing the scope
    // used by the running scan's sweep.
    let old = Album::get_album_by_id(id)?;
    let scope_changed = old.file_types != file_types || old.excluded_folders != excluded_folders
        || old.small_image_filter != small_image_filter;
    let _scope_guard = scope_changed.then(|| t_utils::AlbumRemovalGuard::acquire(id));
    if scope_changed {
        state.0.lock().unwrap().insert(id, true);
        t_utils::wait_for_album_scan_end(id).await?;
    }
    let lock = t_utils::album_sync_lock(id);
    let _guard = lock.lock().map_err(|_| "Album sync lock poisoned".to_string())?;
    Album::edit(id, &name, &description, file_types, small_image_filter, &excluded_folders)
}

#[derive(serde::Serialize)]
pub struct AlbumSubfolderEntry {
    name: String,
    has_subfolders: bool,
}

#[tauri::command]
pub async fn list_album_subfolders(path: String) -> Result<Vec<AlbumSubfolderEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(path).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_type().map_err(|e| e.to_string())?.is_dir()
                && !t_utils::is_fs_entry_hidden(&entry)
            {
                let name = entry.file_name().to_string_lossy().to_string();
                let has_subfolders = t_utils::detect_visible_subfolder(&entry.path()).unwrap_or(false);
                entries.push(AlbumSubfolderEntry { name, has_subfolders });
            }
        }
        entries.sort_by_key(|entry| entry.name.to_lowercase());
        Ok(entries)
    }).await.map_err(|e| e.to_string())?
}

/// remove an album
#[tauri::command]
pub async fn remove_album(state: State<'_, IndexCancellation>, id: i64) -> Result<usize, String> {
    let _removal_guard = t_utils::AlbumRemovalGuard::acquire(id);
    state.0.lock().unwrap().insert(id, true);
    t_utils::wait_for_album_scan_end(id).await?;

    let result = {
        let album_sync_lock = t_utils::album_sync_lock(id);
        let _album_sync_guard = album_sync_lock
            .lock()
            .map_err(|_| format!("Album sync lock poisoned: {}", id))?;
        Album::delete_from_db(id)
            .map_err(|e| format!("Error while removing album with id {}: {}", id, e))?
    };
    t_utils::release_album_sync_lock(id);

    let library_id = crate::t_config::load_app_config()
        .map(|c| c.current_library_id)
        .unwrap_or_else(|_| "default".to_string());
    if let Err(error) = crate::t_cache_storage::remove_album_cache(&library_id, id) {
        eprintln!("Album {id} was removed, but its thumbnail cache could not be cleaned: {error}");
    }

    Ok(result)
}

#[tauri::command]
pub fn reorder_albums(items: Vec<AlbumDisplayOrder>) -> Result<usize, String> {
    Album::reorder_display_order(items).map_err(|e| format!("Error while reordering albums: {}", e))
}

/// set album cover
#[tauri::command]
pub fn set_album_cover(id: i64, file_id: i64) -> Result<usize, String> {
    Album::update_column(id, "cover_file_id", &file_id)
        .map_err(|e| format!("Error while setting album cover: {}", e))
}

/// index album
#[tauri::command]
pub fn index_album(
    app_handle: tauri::AppHandle,
    state: State<IndexCancellation>,
    album_id: i64,
    thumbnail_size: u32,
    raw_display_options: RawDisplayOptions,
    skip_file_path: Option<String>,
    group_raw_jpeg_pairs: bool,
) -> Result<(), String> {
    let library_id = t_config::current_library_id()?;
    // Reset cancellation flag
    state.0.lock().unwrap().insert(album_id, false);
    let cancellation_token = state.0.clone();

    tauri::async_runtime::spawn(async move {
        if let Err(e) = t_utils::index_album_worker(
            &app_handle,
            cancellation_token,
            library_id,
            album_id,
            thumbnail_size,
            raw_display_options,
            skip_file_path,
            group_raw_jpeg_pairs,
        )
        .await
        {
            eprintln!("Error indexing album {}: {}", album_id, e);
        }
    });
    Ok(())
}

/// cancel indexing
#[tauri::command]
pub fn cancel_indexing(state: State<IndexCancellation>, album_id: i64) -> Result<(), String> {
    let library_id = t_config::current_library_id()?;
    let mut flags = state.0.lock().unwrap();
    flags.insert(album_id, true);
    match std::fs::remove_file(t_utils::index_marker_path(&library_id, album_id)?) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    Ok(())
}

#[tauri::command]
pub fn get_index_recovery_info(album_id: i64) -> Result<Option<String>, String> {
    let library_id = t_config::current_library_id()?;
    match std::fs::read_to_string(t_utils::index_marker_path(&library_id, album_id)?) {
        Ok(path) => Ok(Some(path)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

// folder

fn find_renamed_sibling_folder(
    album_id: i64,
    folder_path: &str,
) -> Result<Option<String>, String> {
    let Some(inode) = AFolder::get_inode(album_id, folder_path)? else {
        return Ok(None);
    };
    if inode == 0 {
        return Ok(None);
    }
    let Some(parent) = Path::new(folder_path).parent() else {
        return Ok(None);
    };
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(_) => return Ok(None),
    };

    for entry in entries.flatten() {
        if t_utils::is_fs_entry_hidden(&entry) || !entry.file_type().is_ok_and(|file_type| file_type.is_dir()) {
            continue;
        }
        let path = entry.path().to_string_lossy().to_string();
        if t_utils::FileInfo::new(&path)
            .ok()
            .is_some_and(|info| info.inode as i64 == inode)
        {
            return Ok(Some(path));
        }
    }

    Ok(None)
}

// click to select a sub-folder under an album
#[tauri::command]
pub async fn select_folder(
    app_handle: tauri::AppHandle,
    album_id: i64,
    folder_path: &str,
) -> Result<AFolder, String> {
    let folder_path = folder_path.to_string();
    let library_id = t_config::current_library_id()?;
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || {
            if !t_utils::directory_accessible(&folder_path) {
                if let Some(renamed_path) = find_renamed_sibling_folder(album_id, &folder_path)? {
                    t_utils::authorize_directory_scope(&app_handle, &renamed_path).map_err(|e| {
                        format!("Error while authorizing folder '{}': {}", renamed_path, e)
                    })?;
                    let inode = t_utils::FileInfo::new(&renamed_path)
                        .ok()
                        .map(|info| info.inode as i64)
                        .filter(|inode| *inode != 0);
                    AFolder::migrate_path_by_inode(album_id, &renamed_path, inode)?;
                    return AFolder::fetch(&renamed_path)?.ok_or_else(|| {
                        format!("Renamed folder missing from DB: {}", renamed_path)
                    });
                }

                if let Some(folder) = AFolder::fetch(&folder_path)? {
                    if folder.album_id == album_id {
                        return Ok(folder);
                    }
                }
            }

            t_utils::authorize_directory_scope(&app_handle, &folder_path)
                .map_err(|e| format!("Error while authorizing folder '{}': {}", folder_path, e))?;

            AFolder::add_to_db(album_id, &folder_path)
                .map_err(|e| format!("Error while adding folder to DB: {}", e))
        })
    })
    .await
    .map_err(|e| format!("Failed to select folder: {}", e))?
}

/// fetch folder and build a FileNode
#[tauri::command]
pub async fn fetch_folder(
    path: String,
    is_recursive: bool,
    sort: i64,
) -> Result<t_utils::FileNode, String> {
    tauri::async_runtime::spawn_blocking(move || {
        t_utils::FileNode::build_nodes(&path, is_recursive, sort)
    })
    .await
    .map_err(|e| format!("Failed to fetch folder: {}", e))?
}

/// count all files in a folder (include all sub-folders)
#[tauri::command]
pub async fn count_folder(path: String, file_types: Option<i64>, excluded_folders: Option<Vec<String>>, small_image_filter: Option<i64>) -> Result<(u64, u64, u64, u64, u64, u64, u64), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if !t_utils::directory_accessible(&path) {
            return Err("Folder is unavailable".to_string());
        }
        Ok(if file_types.is_none() && excluded_folders.is_none() && small_image_filter.is_none() {
            t_utils::count_folder_files(&path)
        } else {
            t_utils::count_folder_files_filtered(&path, file_types.unwrap_or(7), &excluded_folders.unwrap_or_default(), small_image_filter.unwrap_or(0))
        })
    })
        .await
        .map_err(|e| format!("Failed to count folder: {}", e))?
}

/// create a new folder
#[tauri::command]
pub fn create_folder(path: &str, folder_name: &str) -> Option<String> {
    if crate::t_batch_rename::validate_name(folder_name).is_err() {
        return None;
    }
    let folder_path = t_utils::get_file_path(path, folder_name);
    t_utils::create_new_folder(&folder_path)
}

/// rename a folder
#[tauri::command]
pub fn rename_folder(folder_path: &str, new_folder_name: &str) -> Result<Option<String>, String> {
    crate::t_batch_rename::validate_name(new_folder_name)?;
    let _xmp_activity = crate::metadata::files::SidecarLease::mutation()?;
    let new_folder_path = t_utils::rename_folder(folder_path, new_folder_name);

    Ok(match new_folder_path {
        Some(new_path) => {
            if let Err(e) = Album::rename_root_folder(folder_path, &new_path) {
                eprintln!("Error while renaming root folder in DB: {}", e);
                return Ok(None);
            }
            crate::metadata::xmp::sidecars_changed(&[PathBuf::from(folder_path), PathBuf::from(&new_path)]);
            Some(new_path)
        }
        None => None,
    })
}

/// move a folder
#[tauri::command]
pub fn move_folder(
    folder_path: &str,
    new_album_id: i64,
    new_folder_path: &str,
    conflict_policy: &str,
) -> Result<String, String> {
    let _xmp_activity = crate::metadata::files::SidecarLease::mutation()?;
    let old_album_id = AFolder::fetch(folder_path)?.map(|folder| folder.album_id);
    let moved_thumb_keys = if old_album_id.is_some_and(|album_id| album_id != new_album_id) {
        AThumb::get_thumb_keys_in_subtree(folder_path)?
    } else {
        Vec::new()
    };
    let transfer = t_utils::move_folder_with_policy(
        folder_path,
        new_folder_path,
        t_utils::FileConflictPolicy::from_str(conflict_policy),
    )?;
    let new_path = transfer.path.clone();
    let db_result = if conflict_policy == "replace" {
        AFolder::replace_moved_folder(folder_path, new_album_id, &new_path)
    } else {
        AFolder::move_folder(folder_path, new_album_id, &new_path)
    };
    if let Err(error) = db_result {
        let rollback_error = transfer.rollback_move(Path::new(folder_path)).err();
        return Err(match rollback_error {
            Some(rollback_error) => format!(
                "Error while moving folder in DB: {}; rollback also failed: {}",
                error, rollback_error
            ),
            None => format!("Error while moving folder in DB: {}", error),
        });
    }
    if let Some(old_album_id) = old_album_id {
        AThumb::relocate_for_thumb_keys(&moved_thumb_keys, old_album_id, new_album_id);
        if old_album_id != new_album_id {
            if let Ok(folders) = AFolder::get_in_album(new_album_id) {
                let moved_root = Path::new(&new_path);
                for folder in folders {
                    if let Some(folder_id) = folder.id {
                        let candidate = Path::new(&folder.path);
                        if candidate == moved_root || candidate.starts_with(moved_root) {
                            let _ = t_utils::reconcile_raw_pairs_in_folder(folder_id, true);
                        }
                    }
                }
            }
        }
    }
    crate::metadata::xmp::sidecars_changed(&[PathBuf::from(folder_path), PathBuf::from(&new_path)]);
    transfer.finalize()
}

/// move a folder outside the library and remove its database records
#[tauri::command]
pub fn move_folder_outside_library(
    folder_path: &str,
    new_folder_path: &str,
    conflict_policy: &str,
) -> Result<String, String> {
    crate::metadata::xmp::writeback::flush_path(Path::new(folder_path), false)?;
    let _xmp_activity = crate::metadata::files::SidecarLease::mutation()?;
    let transfer = t_utils::move_folder_with_policy(
        folder_path,
        new_folder_path,
        t_utils::FileConflictPolicy::from_str(conflict_policy),
    )?;

    if let Err(error) = AFolder::delete_folder(folder_path) {
        let rollback_error = transfer.rollback_move(Path::new(folder_path)).err();
        return Err(match rollback_error {
            Some(rollback_error) => format!(
                "Error while removing folder from DB: {}; rollback also failed: {}",
                error, rollback_error
            ),
            None => format!("Error while removing folder from DB: {}", error),
        });
    }

    let moved_path = transfer.path.clone();
    crate::metadata::xmp::sidecars_changed(&[PathBuf::from(folder_path), PathBuf::from(&moved_path)]);
    transfer.finalize()
}

/// copy a folder
#[tauri::command]
pub fn copy_folder(
    folder_path: &str,
    new_folder_path: &str,
    new_album_id: i64,
    conflict_policy: &str,
) -> Result<String, String> {
    crate::metadata::xmp::writeback::flush_path(Path::new(folder_path), false)?;
    let _xmp_activity = crate::metadata::files::SidecarLease::mutation()?;
    let transfer = t_utils::copy_folder_with_policy(
        folder_path,
        new_folder_path,
        t_utils::FileConflictPolicy::from_str(conflict_policy),
    )?;
    let new_path = transfer.path.clone();
    if new_album_id > 0 {
        let db_result = if conflict_policy == "replace" {
            AFolder::replace_copied_folder(new_album_id, &new_path)
        } else {
            AFolder::add_to_db(new_album_id, &new_path)
        };
        if let Err(error) = db_result {
            let rollback_error = transfer.rollback_copy().err();
            return Err(match rollback_error {
                Some(rollback_error) => format!(
                    "Error while adding copied folder to DB: {}; rollback also failed: {}",
                    error, rollback_error
                ),
                None => format!("Error while adding copied folder to DB: {}", error),
            });
        }
    }
    crate::metadata::xmp::sidecars_changed(&[PathBuf::from(&new_path)]);
    transfer.finalize()
}

// Resolve the recorded folder's owning album before any filesystem mutation.
// Never allow deleting an album root (or a directory containing another root).
fn validate_folder_delete(folder_path: &str, library_id: &str) -> Result<(), String> {
    let path = Path::new(folder_path);
    if !path.is_absolute() || path.components().any(|part| matches!(part, std::path::Component::ParentDir)) {
        return Err("Invalid folder deletion path".into());
    }
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("Folder deletion requires a regular directory".into());
    }
    let target = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let folder = AFolder::fetch(folder_path)?.ok_or("Folder is not in the current library")?;
    let albums = Album::get_all_albums()?;
    let album = albums.iter().find(|album| album.id == Some(folder.album_id))
        .ok_or("Folder has no owning album")?;
    let root = fs::canonicalize(&album.path).map_err(|e| e.to_string())?;
    if target == root || !target.starts_with(&root) {
        return Err("Cannot delete an album root or a folder outside its album".into());
    }
    // Check recorded roots without probing unrelated disks or offline NAS mounts.
    for album in &albums {
        if folder_delete_contains(path, Path::new(&album.path))
            || folder_delete_contains(&target, Path::new(&album.path)) {
            return Err("Cannot delete a directory containing an album root".into());
        }
    }
    let db_path = t_storage::get_library_db_path(library_id)?;
    let db_path = fs::canonicalize(db_path).map_err(|e| e.to_string())?;
    if db_path.starts_with(&target) {
        return Err("Cannot delete a directory containing the library database".into());
    }
    Ok(())
}

fn folder_delete_contains(parent: &Path, child: &Path) -> bool {
    #[cfg(windows)]
    {
        let normalize = |path: &Path| {
            let path = path.to_string_lossy().replace('/', "\\").to_lowercase();
            PathBuf::from(path.strip_prefix("\\\\?\\unc\\").map(|rest| format!("\\\\{rest}"))
                .unwrap_or_else(|| path.strip_prefix("\\\\?\\").unwrap_or(&path).to_string()))
        };
        normalize(child).starts_with(normalize(parent))
    }
    #[cfg(not(windows))]
    child.starts_with(parent)
}

#[cfg(test)]
mod folder_delete_path_tests {
    use super::folder_delete_contains;
    use std::path::Path;

    #[test]
    fn protects_roots_and_nested_roots_without_matching_sibling_prefixes() {
        assert!(folder_delete_contains(Path::new("/album/folder"), Path::new("/album/folder")));
        assert!(folder_delete_contains(Path::new("/album/folder"), Path::new("/album/folder/nested")));
        assert!(!folder_delete_contains(Path::new("/album/folder"), Path::new("/album/folder-other")));
        assert!(!folder_delete_contains(Path::new("/album/folder"), Path::new("/offline-nas/album")));
    }

    #[cfg(windows)]
    #[test]
    fn matches_windows_case_separators_and_extended_paths() {
        assert!(folder_delete_contains(Path::new(r"C:\Photos\Child"), Path::new("c:/photos/child/Album")));
        assert!(folder_delete_contains(Path::new(r"\\?\C:\Photos\Child"), Path::new(r"C:\Photos\Child\Album")));
        assert!(folder_delete_contains(Path::new(r"\\?\UNC\NAS\Photos"), Path::new(r"\\nas\photos\Album")));
    }
}

/// delete a folder (move to trash)
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderTrashResult {
    deleted_count: usize,
    can_delete_permanently: bool,
    may_have_partially_completed: bool,
    error: Option<String>,
}

#[cfg(windows)]
fn folder_is_on_network_drive(path: &str) -> Result<bool, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumePathNameW}};
    let path: Vec<u16> = std::ffi::OsStr::new(path).encode_wide().chain(Some(0)).collect();
    let mut root = vec![0u16; 32768];
    unsafe {
        GetVolumePathNameW(PCWSTR(path.as_ptr()), &mut root).map_err(|e| e.to_string())?;
        // DRIVE_REMOTE (4): a network volume, including mapped drive letters.
        Ok(GetDriveTypeW(PCWSTR(root.as_ptr())) == 4)
    }
}

fn folder_trash_allows_permanent_delete(error: &trash::Error) -> bool {
    // Unknown errors may offer a separate, explicit confirmation, provided
    // the caller can revalidate the unchanged, accessible original target.
    if matches!(error, trash::Error::Unknown { .. }) {
        return true;
    }
    #[cfg(windows)]
    if let trash::Error::Os { code, .. } = error {
        use windows::Win32::UI::Shell::{COPYENGINE_E_RECYCLE_BIN_NOT_FOUND,
            COPYENGINE_E_RECYCLE_FORCE_NUKE, COPYENGINE_E_RECYCLE_PATH_TOO_LONG,
            COPYENGINE_E_RECYCLE_SIZE_TOO_BIG};
        return [COPYENGINE_E_RECYCLE_BIN_NOT_FOUND.0, COPYENGINE_E_RECYCLE_FORCE_NUKE.0,
            COPYENGINE_E_RECYCLE_PATH_TOO_LONG.0, COPYENGINE_E_RECYCLE_SIZE_TOO_BIG.0].contains(code);
    }
    let _ = error;
    false
}

fn folder_delete_identity(path: &str) -> Result<String, String> {
    let path = Path::new(path);
    let canonical = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("Folder deletion requires a regular directory".into());
    }
    let (volume, id) = t_utils::file_identity(path).ok_or("Cannot identify deletion target")?;
    Ok(format!("{canonical:?}:{volume}:{id}:{:?}", metadata.created().ok()))
}

fn verify_folder_delete_identity(path: &str, expected_identity: &str) -> Result<(), String> {
    if folder_delete_identity(path)? != expected_identity {
        return Err("Deletion target changed; cancel and select the folder again".into());
    }
    Ok(())
}

#[tauri::command]
pub fn prepare_folder_delete(folder_path: &str, library_id: &str) -> Result<String, String> {
    with_current_library(library_id, || {
        validate_folder_delete(folder_path, library_id)?;
        folder_delete_identity(folder_path)
    })
}

#[cfg(test)]
mod folder_trash_failure_tests {
    use super::{folder_trash_allows_permanent_delete, folder_delete_identity, verify_folder_delete_identity};

    #[test]
    fn access_connection_and_uncertain_os_errors_never_offer_permanent_deletion() {
        for error in [
            trash::Error::CouldNotAccess { target: "unavailable".into() },
            trash::Error::Os { code: 5, description: "Access denied".into() },
            trash::Error::Os { code: 32, description: "Sharing violation".into() },
            trash::Error::Os { code: 53, description: "Network path not found".into() },
            trash::Error::Os { code: 0x80270035u32 as i32, description: "Recycle unknown error".into() },
        ] {
            assert!(!folder_trash_allows_permanent_delete(&error));
        }
    }

    #[test]
    fn unknown_error_can_offer_confirmation_after_target_revalidation() {
        assert!(folder_trash_allows_permanent_delete(&trash::Error::Unknown {
            description: "Unspecified failure".into(),
        }));
    }

    #[test]
    fn contents_may_change_but_replaced_target_cannot_be_confirmed() {
        let root = std::env::temp_dir().join(format!("lap-trash-retry-{}-{}",
            std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&root).unwrap();
        let path = root.to_str().unwrap();
        let expected = folder_delete_identity(path).unwrap();
        std::fs::write(root.join("child"), "content").unwrap();
        assert_eq!(folder_delete_identity(path).unwrap(), expected);
        assert!(verify_folder_delete_identity(path, &expected).is_ok());
        let moved = root.with_extension("moved");
        std::fs::rename(&root, &moved).unwrap();
        std::fs::create_dir(&root).unwrap();
        assert!(verify_folder_delete_identity(path, &expected).is_err());
        std::fs::remove_file(moved.join("child")).unwrap();
        std::fs::remove_dir(&root).unwrap();
        std::fs::remove_dir(&moved).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn only_explicit_recycle_limits_enable_confirmation() {
        for code in [0x8027003Au32, 0x80270036, 0x80270038, 0x80270037] {
            assert!(folder_trash_allows_permanent_delete(&trash::Error::Os {
                code: code as i32, description: "Recycle restriction".into(),
            }));
        }
    }
}

#[tauri::command]
pub fn delete_folder(folder_path: &str, library_id: &str, expected_identity: &str) -> Result<FolderTrashResult, String> {
    with_current_library(library_id, || {
        let _xmp_activity = crate::metadata::files::SidecarLease::mutation()?;
        validate_folder_delete(folder_path, library_id)?;
        verify_folder_delete_identity(folder_path, expected_identity)?;
        #[cfg(windows)]
        if folder_is_on_network_drive(folder_path)? {
            return Ok(FolderTrashResult {
                deleted_count: 0, can_delete_permanently: true, may_have_partially_completed: false,
                error: Some("This network location does not support the Windows Recycle Bin".into()),
            });
        }
        if let Err(error) = t_utils::move_folder_to_trash(folder_path) {
            eprintln!("Failed to move folder to trash: {folder_path}: {error}");
            let can_delete_permanently = folder_trash_allows_permanent_delete(&error)
                && validate_folder_delete(folder_path, library_id).is_ok()
                && t_utils::directory_accessible(folder_path)
                && verify_folder_delete_identity(folder_path, expected_identity).is_ok();
            return Ok(FolderTrashResult { deleted_count: 0, can_delete_permanently, may_have_partially_completed: true, error: Some(error.to_string()) });
        }
        match fs::symlink_metadata(folder_path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            result => {
                let error = match result {
                    Ok(_) => "The folder still exists after the trash operation".to_string(),
                    Err(error) => error.to_string(),
                };
                eprintln!("Uncertain folder trash result: {folder_path}: {error}");
                return Ok(FolderTrashResult { deleted_count: 0, can_delete_permanently: false, may_have_partially_completed: true, error: Some(error) });
            }
        }
        let deleted_count = AFolder::delete_folder(folder_path)
            .map_err(|e| format!("Error while deleting folder from DB: {}", e))?;
        crate::metadata::xmp::sidecars_changed(&[PathBuf::from(folder_path)]);
        Ok(FolderTrashResult { deleted_count, can_delete_permanently: false, may_have_partially_completed: false, error: None })
    })
}

/// permanently delete a folder (skip trash)
#[tauri::command]
pub fn delete_folder_permanently(folder_path: &str, library_id: &str, expected_identity: &str) -> Result<usize, String> {
    with_current_library(library_id, || {
        let _xmp_activity = crate::metadata::files::SidecarLease::mutation()?;
        validate_folder_delete(folder_path, library_id)?;
        verify_folder_delete_identity(folder_path, expected_identity)?;
        t_utils::delete_folder_permanently(folder_path)?;

        let deleted_count = AFolder::delete_folder(folder_path)
            .map_err(|e| format!("Error while deleting folder from DB: {}", e))?;
        crate::metadata::xmp::sidecars_changed(&[PathBuf::from(folder_path)]);
        Ok(deleted_count)
    })
}

/// reveal a file or folder in the file explorer (or finder)
#[tauri::command]
pub async fn reveal_path(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || t_utils::reveal_path(&path))
        .await
        .map_err(|e| e.to_string())?
}

/// open an external URL or app-specific deep link
#[tauri::command]
pub fn open_external_url(url: &str) -> Result<(), String> {
    crate::t_guard::external_url(url)?;
    opener::open(url).map_err(|e| e.to_string())
}

/// Set a displayable photo as the desktop wallpaper using the operating
/// system's default layout. A RAW+JPEG pair supplies its JPEG/HEIC companion.
#[tauri::command]
pub async fn set_desktop_wallpaper(
    _app_handle: AppHandle,
    file_path: &str,
    companion_path: Option<String>,
) -> Result<(), String> {
    let source_path = companion_path
        .filter(|path| !path.trim().is_empty() && Path::new(path).is_file())
        .unwrap_or_else(|| file_path.to_string());
    if !Path::new(&source_path).is_file() {
        return Err("Wallpaper source file does not exist".to_string());
    }
    t_utils::require_local_content(Path::new(&source_path)).map_err(|error| error.to_string())?;

    #[cfg(target_os = "macos")]
    {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        _app_handle
            .run_on_main_thread(move || {
                use objc2::MainThreadMarker;
                use objc2::runtime::AnyObject;
                use objc2_app_kit::{NSScreen, NSWorkspace, NSWorkspaceDesktopImageOptionKey};
                use objc2_foundation::{NSDictionary, NSString, NSURL};

                let result = (|| {
                    let main_thread = MainThreadMarker::new().ok_or_else(|| {
                        "macOS wallpaper updates must run on the main thread".to_string()
                    })?;
                    let screen = NSScreen::mainScreen(main_thread)
                        .ok_or_else(|| "macOS could not find the primary display".to_string())?;
                    let path = NSString::from_str(&source_path);
                    let url = NSURL::fileURLWithPath(&path);
                    let options: objc2::rc::Retained<
                        NSDictionary<NSWorkspaceDesktopImageOptionKey, AnyObject>,
                    > = NSDictionary::new();
                    unsafe {
                        NSWorkspace::sharedWorkspace()
                            .setDesktopImageURL_forScreen_options_error(&url, &screen, &options)
                    }
                    .map_err(|error| {
                        format!(
                            "macOS could not set the desktop wallpaper: {}",
                            error.localizedDescription()
                        )
                    })
                })();
                let _ = sender.send(result);
            })
            .map_err(|error| format!("Failed to schedule macOS wallpaper update: {error}"))?;
        receiver
            .await
            .map_err(|_| "macOS wallpaper update was cancelled".to_string())??;
    }

    #[cfg(target_os = "windows")]
    {
        use windows::core::HSTRING;
        use windows::Win32::System::Com::{
            CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize,
        };
        use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper};

        let (sender, receiver) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let result = (|| unsafe {
                // `CoInitializeEx` returns an HRESULT (rather than a Result) in
                // windows 0.61, so convert it before attaching application context.
                CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                    .ok()
                    .map_err(|error| format!("Failed to initialize Windows COM: {error}"))?;
                let update = (|| {
                    let wallpaper: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)
                        .map_err(|error| format!("Windows desktop wallpaper service is unavailable: {error}"))?;
                    let monitor_count = wallpaper.GetMonitorDevicePathCount()
                        .map_err(|error| format!("Failed to enumerate Windows displays: {error}"))?;
                    let primary_monitor = (0..monitor_count)
                        .find_map(|index| {
                            let monitor = wallpaper.GetMonitorDevicePathAt(index).ok()?;
                            let monitor_id = monitor.to_hstring();
                            CoTaskMemFree(Some(monitor.0 as *const std::ffi::c_void));
                            let rect = wallpaper.GetMonitorRECT(&monitor_id).ok()?;
                            (rect.left <= 0 && rect.right > 0 && rect.top <= 0 && rect.bottom > 0)
                                .then_some(monitor_id)
                        })
                        .ok_or_else(|| "Windows could not find the primary display".to_string())?;
                    let path = HSTRING::from(source_path);
                    wallpaper.SetWallpaper(&primary_monitor, &path)
                        .map_err(|error| format!("Windows could not set the desktop wallpaper: {error}"))
                })();
                CoUninitialize();
                update
            })();
            let _ = sender.send(result);
        });
        receiver.await.map_err(|_| "Windows wallpaper update was cancelled".to_string())??;
    }

    #[cfg(target_os = "linux")]
    {
        use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};

        const URI_PATH_ENCODE_SET: &AsciiSet = &CONTROLS
            .add(b' ')
            .add(b'"')
            .add(b'#')
            .add(b'%')
            .add(b'<')
            .add(b'>')
            .add(b'?')
            .add(b'[')
            .add(b'\\')
            .add(b']')
            .add(b'^')
            .add(b'`')
            .add(b'{')
            .add(b'|')
            .add(b'}');

        let file_uri = format!("file://{}", utf8_percent_encode(&source_path, URI_PATH_ENCODE_SET));
        let set_key = |key: &str| Command::new("gsettings")
            .args(["set", "org.gnome.desktop.background", key, &file_uri])
            .output();
        let output = set_key("picture-uri")
            .map_err(|error| format!("Failed to start GNOME wallpaper service: {error}"))?;
        if !output.status.success() {
            return Err(
                "This Linux desktop environment does not support setting wallpapers from Lap"
                    .to_string(),
            );
        }
        // GNOME 42+ can use a separate dark wallpaper. Older schemas simply
        // reject this key, which is safe to ignore after picture-uri succeeds.
        let _ = set_key("picture-uri-dark");
    }

    Ok(())
}

#[tauri::command]
pub fn get_external_app_display_name(app_path: &str) -> Result<String, String> {
    t_utils::get_external_app_display_name(app_path)
}

/// open a file with a specific external application
#[tauri::command]
pub async fn open_file_with_app(file_path: String, app_path: String) -> Result<(), String> {
    open_files_with_app(vec![file_path], app_path).await
}

/// open one or more files with a specific external application
#[tauri::command]
pub async fn open_files_with_app(
    file_paths: Vec<String>,
    app_path: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || launch_with_app(file_paths, &app_path))
        .await
        .map_err(|e| e.to_string())?
}

fn external_apps_store() -> Result<PathBuf, String> {
    Ok(t_config::get_app_data_dir()?.join("external-apps.json"))
}

/// Let the user choose an external app in a native picker, and allow it to be
/// launched. This is the only way to add an app after the initial import.
#[tauri::command]
pub async fn pick_external_app(
    window: tauri::WebviewWindow,
    title: String,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    tauri::async_runtime::spawn_blocking(move || {
        let picker = window.dialog().file().set_title(title).set_parent(&window);
        #[cfg(target_os = "macos")]
        let picker = picker
            .set_directory("/Applications")
            .add_filter("Applications", &["app"]);
        let Some(picked) = picker.blocking_pick_file() else {
            return Ok(None);
        };
        let path = picked.into_path().map_err(|e| e.to_string())?;
        let path = path.to_string_lossy().into_owned();
        crate::t_guard::add_external_app(&external_apps_store()?, &path)?;
        Ok(Some(path))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn forget_external_app(app_path: &str) -> Result<(), String> {
    crate::t_guard::remove_external_app(&external_apps_store()?, app_path)
}

/// Import the apps that Settings held before the backend kept its own list.
#[tauri::command]
pub fn seed_external_apps(app_paths: Vec<String>) -> Result<(), String> {
    crate::t_guard::seed_external_apps(&external_apps_store()?, app_paths)
}

fn launch_with_app(file_paths: Vec<String>, app_path: &str) -> Result<(), String> {
    let file_paths: Vec<String> = file_paths.into_iter().filter(|p| !p.is_empty()).collect();

    if file_paths.is_empty() || app_path.is_empty() {
        return Err("Missing file path or app path".to_string());
    }

    for path in &file_paths {
        crate::t_guard::existing_local_path(path)?;
        t_utils::require_local_content(Path::new(path)).map_err(|error| error.to_string())?;
    }
    crate::t_guard::existing_local_path(app_path)?;
    crate::t_guard::require_external_app(&external_apps_store()?, app_path)?;

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg("-a")
            .arg(app_path)
            .args(&file_paths)
            .spawn()
            .map_err(|e| e.to_string())?;
    }

    #[cfg(not(target_os = "macos"))]
    {
        let mut command = Command::new(app_path);
        command.args(&file_paths);

        // An AppImage exports its own library paths. Passing those to a system
        // application makes the dynamic loader mix Lap's bundled libraries
        // with the system's, which can fail before the external app starts.
        #[cfg(target_os = "linux")]
        sanitize_linux_external_app_env(&mut command);

        command.spawn().map_err(|e| e.to_string())?;
    }

    Ok(())
}

#[cfg(target_os = "linux")]
fn sanitize_linux_external_app_env(command: &mut Command) {
    let app_dir = std::env::var_os("APPDIR").map(PathBuf::from);

    for key in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
        command.env_remove(key);
    }

    for key in ["LD_LIBRARY_PATH", "LD_PRELOAD", "GIO_EXTRA_MODULES"] {
        let Some(value) = std::env::var_os(key) else { continue };
        let filtered = filter_external_app_paths(&value, app_dir.as_deref(), key == "LD_PRELOAD", key == "LD_LIBRARY_PATH");

        if let Some(filtered) = filtered {
            command.env(key, filtered);
        } else {
            command.env_remove(key);
        }
    }
}

// Work on Unix bytes so valid non-UTF-8 paths survive unchanged. LD_PRELOAD
// accepts spaces as separators. preserve_empty selects LD_LIBRARY_PATH
// semantics, including current-directory entries.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn filter_external_app_paths(
    value: &std::ffi::OsStr,
    app_dir: Option<&Path>,
    preload: bool,
    preserve_empty: bool,
) -> Option<std::ffi::OsString> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let mut filtered = Vec::new();
    let mut retained = false;
    for entry in value.as_bytes().split(|byte| *byte == b':' || (preload && *byte == b' ')) {
        if entry.is_empty() && !preserve_empty {
            continue;
        }
        let path = Path::new(std::ffi::OsStr::from_bytes(entry));
        if app_dir.is_some_and(|dir| path == dir || path.starts_with(dir))
            || entry.windows(b"/.mount_".len()).any(|part| part == b"/.mount_")
        {
            continue;
        }
        if retained {
            filtered.push(b':');
        }
        retained = true;
        filtered.extend_from_slice(entry);
    }
    retained.then(|| std::ffi::OsString::from_vec(filtered))
}

#[cfg(all(test, unix))]
mod external_app_env_tests {
    use super::filter_external_app_paths;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    #[test]
    fn preserves_spaces_and_non_utf8_search_paths() {
        let value = OsStr::from_bytes(b"/tmp/.mount_Lap_123/usr/lib:/opt/Photo Tools/lib:/opt/\xff/lib");
        let filtered = filter_external_app_paths(value, None, false, false).unwrap();
        assert_eq!(filtered.as_bytes(), b"/opt/Photo Tools/lib:/opt/\xff/lib");
    }

    #[test]
    fn removes_only_bundle_paths_and_respects_path_boundaries() {
        let value = OsStr::new("/opt/Lap/usr/lib:/opt/Lap-tools/lib:/usr/lib");
        assert_eq!(filter_external_app_paths(value, Some(Path::new("/opt/Lap")), false, false).unwrap(),
            OsStr::new("/opt/Lap-tools/lib:/usr/lib"));
        assert!(filter_external_app_paths(OsStr::new("/opt/Lap/lib"), Some(Path::new("/opt/Lap")), false, false).is_none());
    }

    #[test]
    fn library_search_preserves_empty_entries_and_order() {
        for (input, expected) in [
            (":/opt/custom/lib", ":/opt/custom/lib"),
            ("/opt/Lap/lib:/usr/local/lib", "/usr/local/lib"),
            (":/opt/Lap/lib::/usr/lib:", "::/usr/lib:"),
            ("/usr/lib::/opt/custom/lib:", "/usr/lib::/opt/custom/lib:"),
            ("/opt/Lap/lib:", ""),
            ("", ""),
        ] {
            assert_eq!(filter_external_app_paths(OsStr::new(input), Some(Path::new("/opt/Lap")), false, true),
                Some(OsStr::new(expected).to_os_string()));
        }
        assert_eq!(filter_external_app_paths(OsStr::new("/opt/Lap/lib"), Some(Path::new("/opt/Lap")), false, true), None);
    }

    #[test]
    fn semicolons_are_literal_in_external_app_paths() {
        let value = OsStr::new("/opt/custom;name/lib");
        assert_eq!(filter_external_app_paths(value, None, false, false), Some(value.to_os_string()));
        assert_eq!(filter_external_app_paths(value, None, true, false), Some(value.to_os_string()));
        assert_eq!(filter_external_app_paths(value, None, false, true), Some(value.to_os_string()));
    }

    #[test]
    fn preload_accepts_both_space_and_colon_separators() {
        let value = OsStr::new("/tmp/.mount_Lap_123/lib/hook.so /usr/lib/a.so:/usr/lib/b.so");
        assert_eq!(filter_external_app_paths(value, None, true, false).unwrap(), OsStr::new("/usr/lib/a.so:/usr/lib/b.so"));
    }
}

// file

/// get query count and sum
#[tauri::command]
pub async fn get_query_count_and_sum(params: QueryParams) -> Result<(i64, i64), String> {
    run_blocking_query(move || {
        AFile::get_query_count_and_sum(&params)
            .map_err(|e| format!("Error while getting query files count: {}", e))
    })
    .await
}

/// get query time line
#[tauri::command]
pub async fn get_query_time_line(params: QueryParams) -> Result<Vec<ATimeLine>, String> {
    run_blocking_query(move || {
        AFile::get_query_time_line(&params)
            .map_err(|e| format!("Error while getting query timeline: {}", e))
    })
    .await
}

async fn run_blocking_query<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let library = t_config::current_library_id()?;
    tauri::async_runtime::spawn_blocking(move || with_current_library(&library, f))
        .await
        .map_err(|e| format!("Failed to join query task: {}", e))?
}

/// get query file
#[tauri::command]
pub async fn get_query_files(
    params: QueryParams,
    offset: i64,
    limit: i64,
) -> Result<Vec<AFile>, String> {
    run_blocking_query(move || {
        AFile::get_query_files(&params, offset, limit)
            .map_err(|e| format!("Error while getting query files: {}", e))
    })
    .await
}

/// Get file metadata for a bounded set of IDs without traversing a virtualized query.
#[tauri::command]
pub async fn get_files_by_ids(file_ids: Vec<i64>) -> Result<Vec<AFile>, String> {
    run_blocking_query(move || {
        AFile::get_files_by_ids(&file_ids)
            .map_err(|e| format!("Error while getting files by IDs: {}", e))
    })
    .await
}

/// Get grouped render rows for a normal query.
/// The result includes group header rows, file item rows, group metadata, and row counts for virtual scrolling.
#[tauri::command]
pub async fn get_grouped_query_rows(
    params: QueryParams,
    offset: i64,
    limit: i64,
) -> Result<GroupedQueryResult, String> {
    run_blocking_query(move || {
        AFile::get_grouped_query_rows(&params, offset, limit)
            .map_err(|e| format!("Error while getting grouped query rows: {}", e))
    })
    .await
}

/// Get all file ids in one group for a normal query.
/// Used by the group header checkbox so selecting a group is not limited to loaded rows.
#[tauri::command]
pub async fn get_group_file_ids(params: QueryParams, group_id: String) -> Result<Vec<i64>, String> {
    run_blocking_query(move || {
        AFile::get_group_file_ids(&params, &group_id)
            .map_err(|e| format!("Error while getting group file ids: {}", e))
    })
    .await
}

/// Get a file's index in the flattened grouped query result.
#[tauri::command]
pub async fn get_grouped_file_position(
    params: QueryParams,
    file_id: i64,
) -> Result<Option<i64>, String> {
    run_blocking_query(move || {
        AFile::get_grouped_file_position(&params, file_id)
            .map_err(|e| format!("Error while getting grouped file position: {}", e))
    })
    .await
}

/// Get all file ids in the current normal query.
/// Used by Select All to support large virtualized result sets without loading every file object.
#[tauri::command]
pub async fn get_query_file_ids(params: QueryParams) -> Result<Vec<i64>, String> {
    run_blocking_query(move || {
        AFile::get_query_file_ids(&params)
            .map_err(|e| format!("Error while getting query file ids: {}", e))
    })
    .await
}

#[tauri::command]
pub async fn get_library_visible_counts(id: Option<String>) -> Result<t_sqlite::LibraryVisibleCounts, String> {
    tauri::async_runtime::spawn_blocking(move || AFile::get_library_visible_counts(id.as_deref()))
        .await
        .map_err(|e| format!("Failed to join library count task: {}", e))?
        .map_err(|e| format!("Error while getting library visible counts: {}", e))
}

#[tauri::command]
pub async fn get_query_file_position(
    params: QueryParams,
    file_id: i64,
) -> Result<Option<i64>, String> {
    run_blocking_query(move || {
        AFile::get_query_file_position(&params, file_id)
            .map_err(|e| format!("Error while getting query file position: {}", e))
    })
    .await
}

// collection

#[tauri::command]
pub fn list_collections() -> Result<Vec<ACollection>, String> {
    ACollection::list().map_err(|e| format!("Error while listing collections: {}", e))
}

#[tauri::command]
pub fn get_collection_counts() -> Result<HashMap<i64, i64>, String> {
    ACollection::get_counts()
        .map_err(|e| format!("Error while getting collection counts: {}", e))
}

#[tauri::command]
pub fn create_collection(name: &str) -> Result<ACollection, String> {
    ACollection::create(name).map_err(|e| format!("Error while creating collection: {}", e))
}

#[tauri::command]
pub fn rename_collection(id: i64, name: &str) -> Result<usize, String> {
    ACollection::rename(id, name).map_err(|e| format!("Error while renaming collection: {}", e))
}

#[tauri::command]
pub fn delete_collection(id: i64) -> Result<usize, String> {
    ACollection::delete(id).map_err(|e| format!("Error while deleting collection: {}", e))
}

#[tauri::command]
pub fn reorder_collections(items: Vec<ACollectionOrder>) -> Result<usize, String> {
    ACollection::reorder(items).map_err(|e| format!("Error while reordering collections: {}", e))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionAddResult {
    pub added: usize,
    pub skipped: usize,
    pub added_file_ids: Vec<i64>,
    pub skipped_file_ids: Vec<i64>,
}

#[tauri::command]
pub fn add_files_to_collection(
    collection_id: i64,
    file_ids: Vec<i64>,
) -> Result<CollectionAddResult, String> {
    ACollection::add_files(collection_id, file_ids)
        .map(|(added_file_ids, skipped_file_ids)| CollectionAddResult {
            added: added_file_ids.len(),
            skipped: skipped_file_ids.len(),
            added_file_ids,
            skipped_file_ids,
        })
        .map_err(|e| format!("Error while adding files to collection: {}", e))
}

#[tauri::command]
pub fn remove_files_from_collection(
    collection_id: i64,
    file_ids: Vec<i64>,
) -> Result<usize, String> {
    ACollection::remove_files(collection_id, file_ids)
        .map_err(|e| format!("Error while removing files from collection: {}", e))
}

#[tauri::command]
pub fn get_collection_selection_counts(
    file_ids: Vec<i64>,
) -> Result<Vec<ACollectionSelectionCount>, String> {
    ACollection::get_selection_counts(&file_ids)
        .map_err(|e| format!("Error while getting collection selection counts: {}", e))
}

#[tauri::command]
pub fn clear_collection(collection_id: i64) -> Result<usize, String> {
    ACollection::clear(collection_id).map_err(|e| format!("Error while clearing collection: {}", e))
}

#[tauri::command]
pub fn get_collection_file_ids(collection_id: i64) -> Result<Vec<i64>, String> {
    ACollection::file_ids(collection_id)
        .map_err(|e| format!("Error while getting collection file ids: {}", e))
}

#[tauri::command]
pub fn get_file_collections(file_id: i64) -> Result<Vec<AFileCollection>, String> {
    ACollection::for_file(file_id)
        .map_err(|e| format!("Error while getting file collections: {}", e))
}

#[tauri::command]
pub fn get_collection_count_and_sum(
    collection_id: i64,
    params: QueryParams,
) -> Result<(i64, i64), String> {
    AFile::get_collection_count_and_sum(collection_id, &params)
        .map_err(|e| format!("Error while getting collection count: {}", e))
}

#[tauri::command]
pub fn get_collection_files(
    collection_id: i64,
    params: QueryParams,
    offset: i64,
    limit: i64,
) -> Result<Vec<AFile>, String> {
    AFile::get_collection_files(collection_id, &params, offset, limit)
        .map_err(|e| format!("Error while getting collection files: {}", e))
}

#[tauri::command]
pub fn get_collection_grouped_query_rows(
    collection_id: i64,
    params: QueryParams,
    offset: i64,
    limit: i64,
) -> Result<GroupedQueryResult, String> {
    AFile::get_collection_grouped_query_rows(collection_id, &params, offset, limit)
        .map_err(|e| format!("Error while getting grouped collection rows: {}", e))
}

#[tauri::command]
pub fn get_collection_group_file_ids(
    collection_id: i64,
    params: QueryParams,
    group_id: String,
) -> Result<Vec<i64>, String> {
    AFile::get_collection_group_file_ids(collection_id, &params, &group_id)
        .map_err(|e| format!("Error while getting collection group file ids: {}", e))
}

#[tauri::command]
pub fn get_collection_query_file_ids(
    collection_id: i64,
    params: QueryParams,
) -> Result<Vec<i64>, String> {
    AFile::get_collection_query_file_ids(collection_id, &params)
        .map_err(|e| format!("Error while getting collection query file ids: {}", e))
}

#[tauri::command]
pub async fn get_smart_query_count_and_sum(params: SmartQueryParams) -> Result<(i64, i64), String> {
    run_blocking_query(move || {
        AFile::get_smart_query_count_and_sum(&params)
            .map_err(|e| format!("Error while getting smart query files count: {}", e))
    })
    .await
}

#[tauri::command]
pub async fn get_smart_query_time_line(params: SmartQueryParams) -> Result<Vec<ATimeLine>, String> {
    run_blocking_query(move || {
        AFile::get_smart_query_time_line(&params)
            .map_err(|e| format!("Error while getting smart query timeline: {}", e))
    })
    .await
}

#[tauri::command]
pub async fn get_smart_query_files(
    params: SmartQueryParams,
    offset: i64,
    limit: i64,
) -> Result<Vec<AFile>, String> {
    run_blocking_query(move || {
        AFile::get_smart_query_files(&params, offset, limit)
            .map_err(|e| format!("Error while getting smart query files: {}", e))
    })
    .await
}

/// Get grouped render rows for a smart query.
/// The result includes group header rows, file item rows, group metadata, and row counts for virtual scrolling.
#[tauri::command]
pub async fn get_smart_grouped_query_rows(
    params: SmartQueryParams,
    offset: i64,
    limit: i64,
) -> Result<GroupedQueryResult, String> {
    run_blocking_query(move || {
        AFile::get_smart_grouped_query_rows(&params, offset, limit)
            .map_err(|e| format!("Error while getting smart grouped query rows: {}", e))
    })
    .await
}

/// Get all file ids in one group for a smart query.
/// Used by the group header checkbox so selecting a group is not limited to loaded rows.
#[tauri::command]
pub async fn get_smart_group_file_ids(
    params: SmartQueryParams,
    group_id: String,
) -> Result<Vec<i64>, String> {
    AFile::get_smart_group_file_ids(&params, &group_id)
        .map_err(|e| format!("Error while getting smart group file ids: {}", e))
}

/// Get all file ids in the current smart query.
/// Used by Select All to support large virtualized result sets without loading every file object.
#[tauri::command]
pub async fn get_smart_query_file_ids(params: SmartQueryParams) -> Result<Vec<i64>, String> {
    AFile::get_smart_query_file_ids(&params)
        .map_err(|e| format!("Error while getting smart query file ids: {}", e))
}

#[tauri::command]
pub async fn get_smart_query_file_position(
    params: SmartQueryParams,
    file_id: i64,
) -> Result<Option<i64>, String> {
    AFile::get_smart_query_file_position(&params, file_id)
        .map_err(|e| format!("Error while getting smart query file position: {}", e))
}

/// get all files from the folder
#[tauri::command]
pub fn get_folder_files(
    file_type: i64,
    sort_type: i64,
    sort_order: i64,
    folder_id: i64,
    folder_path: &str,
    from_db_only: Option<bool>,
) -> (Vec<AFile>, u32, u32) {
    t_utils::get_folder_files(
        file_type,
        sort_type,
        sort_order,
        folder_id,
        folder_path,
        from_db_only.unwrap_or(false),
    )
}

/// sync a single folder's mtime and DB records with the filesystem
#[tauri::command]
pub async fn sync_album_folder_mtimes(
    app_handle: tauri::AppHandle,
    library_id: String,
    album_id: i64,
    folder_id: i64,
    folder_path: String,
    group_raw_jpeg_pairs: bool,
    first_batch_size: Option<u32>,
    on_first_batch: tauri::ipc::Channel<()>,
) -> Result<crate::t_utils::FolderMtimeSyncResult, String> {
    let first_batch_size = first_batch_size.unwrap_or(32).clamp(1, 256);
    let sync_token = crate::t_utils::begin_foreground_folder_sync(album_id, folder_id);
    let mut result = {
        let (app_handle, library_id, folder_path) =
            (app_handle.clone(), library_id.clone(), folder_path.clone());
        tauri::async_runtime::spawn_blocking(move || {
            let notify = || {
                let _ = on_first_batch.send(());
            };
            crate::t_utils::sync_single_folder(
                &app_handle,
                &library_id,
                album_id,
                Some(folder_id),
                &folder_path,
                group_raw_jpeg_pairs,
                Some((first_batch_size, &notify)),
            )
        })
        .await
        .map_err(|e| format!("folder sync task failed: {}", e))??
    };
    while result.superseded {
        t_utils::yield_to_waiting_folder_sync(album_id).await;
        // If the user reopened this same folder while we were superseded, a newer
        // foreground sync now owns it — exit instead of running a duplicate pass.
        if !t_utils::folder_sync_is_latest(album_id, folder_id, sync_token) {
            result.superseded = false;
            break;
        }
        let (app_handle, library_id, folder_path) =
            (app_handle.clone(), library_id.clone(), folder_path.clone());
        let next = tauri::async_runtime::spawn_blocking(move || {
            t_utils::sync_single_folder(
                &app_handle, &library_id, album_id, Some(folder_id), &folder_path,
                group_raw_jpeg_pairs, None,
            )
        })
        .await
        .map_err(|e| format!("folder sync task failed: {}", e))??;
        result = result.resumed_with(next);
    }
    if !result.folder_path_migrations.is_empty() {
        let _ = app_handle.emit(
            "album-folder-paths-migrated",
            &result.folder_path_migrations,
        );
    }
    Ok(result)
}

/// Reconcile RAW pairs from files already indexed in the current library.
#[tauri::command]
pub async fn reconcile_raw_jpeg_pairs(
    app_handle: tauri::AppHandle,
    library_id: String,
    enabled: bool,
) -> Result<(), String> {
    let lib_for_reconcile = library_id.clone();
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&lib_for_reconcile, || {
            t_utils::reconcile_raw_pair_grouping(enabled)?;
            if let Ok(albums) = Album::get_all_albums() {
                for album in albums {
                    if let Some(album_id) = album.id {
                        let _ = Album::recount_album(album_id);
                    }
                }
            }
            Ok(())
        })
    })
    .await
    .map_err(|error| format!("RAW pair update task failed ({error})"))??;

    t_utils::spawn_background_embedding_worker(app_handle, library_id);
    Ok(())
}

/// Refresh the subfolder tree and synchronize the files directly in the folder.
#[tauri::command]
pub async fn refresh_album_folders(
    app_handle: tauri::AppHandle,
    album_id: i64,
    folder_path: String,
    library_id: String,
    group_raw_jpeg_pairs: bool,
) -> Result<t_utils::FolderMtimeSyncResult, String> {
    let sync_app_handle = app_handle.clone();
    let sync = tauri::async_runtime::spawn_blocking(move || {
        t_utils::sync_single_folder(
            &sync_app_handle, &library_id, album_id, None, &folder_path, group_raw_jpeg_pairs, None,
        )
    })
    .await
    .map_err(|error| format!("Folder refresh task failed: {error}"))??;
    if !sync.folder_path_migrations.is_empty() {
        let _ = app_handle.emit("album-folder-paths-migrated", &sync.folder_path_migrations);
    }
    Ok(sync)
}

#[tauri::command]
pub async fn is_directory_accessible(path: String) -> bool {
    tauri::async_runtime::spawn_blocking(move || t_utils::directory_accessible(&path))
        .await
        .unwrap_or(false)
}

/// get the thumbnail count of the folder
#[tauri::command]
pub fn get_folder_thumb_count(file_type: i64, folder_id: i64) -> i64 {
    AThumb::get_folder_thumb_count(file_type, folder_id).unwrap_or_default()
}

/// edit an image
#[tauri::command]
pub async fn edit_image(params: t_image::EditParams) -> Result<bool, String> {
    Ok(t_image::edit_image(params).await)
}

/// render a photo montage and save it
#[tauri::command]
pub async fn render_montage(params: t_montage::MontageParams) -> Result<Option<String>, String> {
    t_montage::render_montage(params).await
}

/// copy an edited image to clipboard
#[tauri::command]
pub async fn copy_edited_image(params: t_image::EditParams) -> Result<bool, String> {
    Ok(t_image::copy_edited_image_to_clipboard(params).await)
}

/// Copy up to 10 content items to the clipboard (a paired item has two files).
#[tauri::command]
pub async fn copy_images(
    app_handle: tauri::AppHandle,
    file_paths: Vec<String>,
    files_only: bool,
) -> Result<usize, String> {
    t_image::copy_files_to_clipboard(&app_handle, file_paths, files_only).await
}

/// Copy recorded paths as plain text, including paths to offline originals.
#[tauri::command]
pub fn copy_file_paths(file_paths: Vec<String>) -> Result<(), String> {
    let text = file_paths
        .into_iter()
        .filter(|path| !path.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() {
        return Err("No file paths selected".into());
    }
    let mut clipboard = FILE_PATH_CLIPBOARD.lock().map_err(|error| error.to_string())?;
    if clipboard.is_none() {
        *clipboard = Some(arboard::Clipboard::new().map_err(|error| error.to_string())?);
    }
    clipboard
        .as_mut()
        .ok_or_else(|| "Clipboard is unavailable".to_string())?
        .set_text(text)
        .map_err(|error| error.to_string())
}

/// Preview names and conflicts without modifying files.
#[tauri::command]
pub async fn preview_batch_rename(
    library_id: String,
    file_ids: Vec<i64>,
    options: crate::t_batch_rename::RenameOptions,
) -> Result<crate::t_batch_rename::RenamePreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || crate::t_batch_rename::preview(&file_ids, &options))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn batch_rename_files(
    library_id: String,
    file_ids: Vec<i64>,
    options: crate::t_batch_rename::RenameOptions,
    expected: Vec<crate::t_batch_rename::RenameItem>,
) -> Result<crate::t_batch_rename::RenamePreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || crate::t_batch_rename::execute(&file_ids, &options, &expected))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// rename a file
#[tauri::command]
pub fn rename_file(file_id: i64, file_path: &str, new_name: &str) -> Result<Option<String>, String> {
    crate::t_batch_rename::validate_name(new_name)?;
    let _rename_guard = crate::t_batch_rename::RENAME_LOCK
        .lock()
        .map_err(|e| e.to_string())?;
    let sidecar_rename_plan = build_apple_sidecar_rename_plan(file_id, file_path, new_name)?;
    if !preflight_rename_plan(file_path, new_name, &sidecar_rename_plan) {
        return Ok(None);
    }
    let primary_target = Path::new(file_path).with_file_name(new_name);
    let xmp = crate::metadata::files::Guard::new(
        std::iter::once((Path::new(file_path), primary_target.as_path()))
            .chain(sidecar_rename_plan.iter().map(|p| (p.old_path.as_path(), p.new_path.as_path()))),
        crate::metadata::files::Operation::Move,
    )?;
    let original_db_names = collect_original_rename_db_names(file_id, &sidecar_rename_plan);

    let mut renamed_sidecars: Vec<(PathBuf, PathBuf)> = Vec::new();
    for plan in &sidecar_rename_plan {
        let rename_result = if t_utils::is_case_only_rename(&plan.old_path, &plan.new_path) {
            fs::rename(&plan.old_path, &plan.new_path).map_err(|e| e.to_string())
        } else {
            crate::t_batch_rename::rename_exclusive(&plan.old_path, &plan.new_path)
        };
        if let Err(error) = rename_result {
            eprintln!(
                "Failed to rename sidecar '{}' to '{}': {}",
                plan.old_path.display(),
                plan.new_path.display(),
                error
            );
            rollback_renamed_sidecars(renamed_sidecars);
            return Ok(None);
        }
        renamed_sidecars.push((plan.old_path.clone(), plan.new_path.clone()));
    }

    match t_utils::rename_file(file_path, new_name) {
        Some(new_file_path) => {
            let mut db_updates = vec![(
                file_id,
                new_name.to_string(),
                Some(t_utils::natural_sort_key(&new_name.to_lowercase())),
            )];
            for plan in &sidecar_rename_plan {
                if let Some(sidecar_file_id) = plan.file_id {
                    db_updates.push((
                        sidecar_file_id,
                        plan.new_name.clone(),
                        Some(t_utils::natural_sort_key(&plan.new_name.to_lowercase())),
                    ));
                }
            }
            if let Err(e) = AFile::batch_update_names(&db_updates) {
                eprintln!("Error while renaming file group in DB: {}", e);
                rollback_rename_changes(
                    file_path,
                    Some(&new_file_path),
                    renamed_sidecars,
                    &original_db_names,
                );
                return Ok(None);
            }
            xmp.commit();
            if let Ok(Some(file_info)) = AFile::get_file_info(file_id) {
                let _ = t_utils::reconcile_raw_pairs_in_folder(file_info.folder_id, true);
            }
            Ok(Some(new_file_path))
        }
        None => {
            rollback_renamed_sidecars(renamed_sidecars);
            Ok(None)
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveFileResult {
    path: String,
    pairing_warning: Option<String>,
}

/// move a file to dest folder
#[tauri::command]
pub fn move_file(
    file_id: i64,
    file_path: &str,
    new_folder_id: i64,
    new_folder_path: &str,
    conflict_policy: &str,
    batch_id: Option<u64>,
    group_raw_pairs: bool,
) -> Result<MoveFileResult, String> {
    let (path, pairing_warning) = crate::metadata::files::with_transfer_cache(batch_id, |xmp_cache| {
        move_file_with_cache(file_id, file_path, new_folder_id, new_folder_path, conflict_policy, group_raw_pairs, batch_id.is_some(), xmp_cache)
    })?;
    Ok(MoveFileResult { path, pairing_warning })
}

type MovedComponent = (Option<i64>, PathBuf, t_utils::TransferResult);

fn rollback_moved_components(components: Vec<MovedComponent>) {
    for (_, original_path, transfer) in components {
        let _ = transfer.rollback_move(&original_path);
    }
}

fn move_file_group(
    file_path: &str,
    primary_target: &Path,
    sidecar_plans: &[crate::metadata::apple_sidecar::SidecarTransferPlan],
    policy: t_utils::FileConflictPolicy,
) -> Result<(t_utils::TransferResult, Vec<MovedComponent>), String> {
    let mut component_transfers = Vec::new();
    for plan in sidecar_plans {
        let source_path = plan.old_path.to_string_lossy().into_owned();
        match t_utils::move_file_to_path_with_policy(&source_path, &plan.new_path, policy) {
            Ok(transfer) => {
                component_transfers.push((plan.file_id, plan.old_path.clone(), transfer))
            }
            Err(error) => {
                rollback_moved_components(component_transfers);
                return Err(error);
            }
        }
    }

    let transfer = match t_utils::move_file_to_path_with_policy(file_path, primary_target, policy)
    {
        Ok(transfer) => transfer,
        Err(error) => {
            rollback_moved_components(component_transfers);
            return Err(error);
        }
    };
    Ok((transfer, component_transfers))
}

fn transfer_xmp_guard(
    source: &str,
    target: &Path,
    sidecars: &[crate::metadata::apple_sidecar::SidecarTransferPlan],
    policy: t_utils::FileConflictPolicy,
    copying: bool,
    cache: &mut crate::metadata::files::Cache,
) -> Result<crate::metadata::files::Guard, String> {
    use crate::metadata::files::{Guard, Operation};
    use t_utils::FileConflictPolicy;
    let operation = match (copying, policy == FileConflictPolicy::Replace) {
        (false, false) => Operation::Move,
        (false, true) => Operation::ReplaceMove,
        (true, false) => Operation::Copy,
        (true, true) => Operation::ReplaceCopy,
    };
    Guard::with_cache(
        std::iter::once((Path::new(source), target))
            .chain(sidecars.iter().map(|p| (p.old_path.as_path(), p.new_path.as_path()))),
        operation,
        cache,
    )
}

fn reconcile_transferred_pairs(
    folder_id: i64,
    update: crate::metadata::files::PairUpdate,
) -> Result<(), String> {
    // Live Photos must be recognized first so their stills cannot become RAW companions.
    if !update.live_photo_names.is_empty() {
        AFile::pair_live_photos_in_folder(folder_id, &update.live_photo_names, false)?;
    }
    if update.raw_pairs {
        t_utils::reconcile_raw_pairs_in_folder(folder_id, true)?;
    }
    Ok(())
}

fn update_transferred_pairs(
    cache: &mut crate::metadata::files::Cache,
    deferred: bool,
    folder_id: i64,
    update: crate::metadata::files::PairUpdate,
) -> Result<(), String> {
    if deferred {
        cache.defer_pair_update(&t_config::current_library_id()?, folder_id, update);
        Ok(())
    } else {
        reconcile_transferred_pairs(folder_id, update)
    }
}

fn move_file_with_cache(
    file_id: i64,
    file_path: &str,
    new_folder_id: i64,
    new_folder_path: &str,
    conflict_policy: &str,
    group_raw_pairs: bool,
    defer_pair_updates: bool,
    xmp_cache: &mut crate::metadata::files::Cache,
) -> Result<(String, Option<String>), String> {
    let old_file_info = AFile::get_file_info(file_id).ok().flatten();
    let old_album_id = old_file_info.as_ref().and_then(|file| file.album_id);
    let new_album_id = AFolder::get_by_id(new_folder_id)
        .ok()
        .flatten()
        .map(|folder| folder.album_id);
    let policy = t_utils::FileConflictPolicy::from_str(conflict_policy);
    let (primary_target, sidecar_plans) =
        resolve_group_primary_target(Some(file_id), file_path, new_folder_path, policy, group_raw_pairs, xmp_cache)?;
    let xmp = transfer_xmp_guard(
        file_path, &primary_target, &sidecar_plans, policy, false, xmp_cache,
    )?;
    let mut source_file_ids = HashSet::from([file_id]);
    for plan in &sidecar_plans {
        if let Some(component_id) = plan.file_id {
            source_file_ids.insert(component_id);
        }
    }
    let replaced_file_ids = if policy == t_utils::FileConflictPolicy::Replace {
        collect_replaced_file_ids_for_targets(
            new_folder_id,
            std::iter::once(&primary_target).chain(sidecar_plans.iter().filter(|plan| plan.file_id.is_some()).map(|plan| &plan.new_path)),
            &source_file_ids,
        )?
    } else {
        Vec::new()
    };

    let (transfer, component_transfers) =
        move_file_group(file_path, &primary_target, &sidecar_plans, policy)?;

    let moved_files = std::iter::once((file_id, transfer.path.as_str()))
        .chain(component_transfers.iter().filter_map(|(id, _, transfer)| {
            Some(((*id)?, transfer.path.as_str()))
        }))
        .collect::<Vec<_>>();
    if let Err(error) = AFile::update_moved_file_group(
        &moved_files,
        &replaced_file_ids,
        new_folder_id,
    ) {
        let rollback_error = transfer.rollback_move(Path::new(file_path)).err();
        rollback_moved_components(component_transfers);
        return Err(match rollback_error {
            Some(rollback_error) => format!(
                "Error while moving file group in DB: {}; rollback also failed: {}",
                error, rollback_error
            ),
            None => format!("Error while moving file group in DB: {}", error),
        });
    }

    let mut live_photo_names = HashSet::new();
    for (_, moved_file_path) in &moved_files {
        let name = t_utils::get_file_name(moved_file_path);
        if t_utils::is_live_photo_candidate_name(&name) {
            live_photo_names.insert(name);
        }
    }

    if let (Some(old_album_id), Some(new_album_id)) = (old_album_id, new_album_id) {
        let _ = AThumb::relocate_for_file(file_id, old_album_id, new_album_id)
            .map_err(|e| format!("Error while relocating thumbnail cache: {}", e));
    }
    xmp.commit_with_cache(xmp_cache);
    for (component_id, _, transfer) in component_transfers {
        if let Some(component_id) = component_id {
            if let (Some(old_album_id), Some(new_album_id)) = (old_album_id, new_album_id) {
                let _ = AThumb::relocate_for_file(component_id, old_album_id, new_album_id)
                    .map_err(|e| {
                        format!("Error while relocating Live Photo thumbnail cache: {}", e)
                    });
            }
        }
        transfer.finalize()?;
    }
    let moved_path = transfer.finalize()?;
    let mut pairing_warnings = Vec::new();
    if group_raw_pairs || !live_photo_names.is_empty() {
        if let Err(error) = update_transferred_pairs(xmp_cache, defer_pair_updates, new_folder_id, crate::metadata::files::PairUpdate {
            raw_pairs: group_raw_pairs,
            live_photo_names,
        }) {
            eprintln!("Failed to reconcile media pairs after moving {moved_path}: {error}");
            pairing_warnings.push(format!("Folder {new_folder_id}: {error}"));
        }
    }
    if group_raw_pairs {
        if let Some(old_folder_id) = old_file_info.as_ref().map(|file| file.folder_id).filter(|id| *id != new_folder_id) {
            if let Err(error) = update_transferred_pairs(xmp_cache, defer_pair_updates, old_folder_id, crate::metadata::files::PairUpdate {
                raw_pairs: true,
                live_photo_names: HashSet::new(),
            }) {
                eprintln!("Failed to reconcile RAW pairs after moving {moved_path}: {error}");
                pairing_warnings.push(format!("Folder {old_folder_id}: {error}"));
            }
        }
    }
    Ok((moved_path, (!pairing_warnings.is_empty()).then(|| pairing_warnings.join("; "))))
}

#[tauri::command]
pub fn begin_file_transfer_batch() -> Result<u64, String> {
    crate::metadata::files::begin_transfer_batch()
}
#[tauri::command]
pub fn end_file_transfer_batch(batch_id: u64) -> Result<(), String> {
    let folders = crate::metadata::files::end_transfer_batch(batch_id)?;
    let mut errors = Vec::new();
    for ((library_id, folder_id), update) in folders {
        if let Err(error) = with_current_library(&library_id, || {
            reconcile_transferred_pairs(folder_id, update)
        }) {
            errors.push(format!("Media pair update for folder {folder_id}: {error}"));
        }
    }
    if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
}

/// move a file outside the library and remove its database record
#[tauri::command]
pub fn move_file_outside_library(
    file_id: i64,
    file_path: &str,
    new_folder_path: &str,
    conflict_policy: &str,
    batch_id: Option<u64>,
    group_raw_pairs: bool,
) -> Result<String, String> {
    crate::metadata::xmp::writeback::flush_path(Path::new(file_path), group_raw_pairs)?;
    crate::metadata::files::with_transfer_cache(batch_id, |xmp_cache| {
        move_file_outside_library_with_cache(
            file_id,
            file_path,
            new_folder_path,
            conflict_policy,
            group_raw_pairs,
            batch_id.is_some(),
            xmp_cache,
        )
    })
}

fn move_file_outside_library_with_cache(
    file_id: i64,
    file_path: &str,
    new_folder_path: &str,
    conflict_policy: &str,
    group_raw_pairs: bool,
    defer_pair_updates: bool,
    xmp_cache: &mut crate::metadata::files::Cache,
) -> Result<String, String> {
    let old_folder_id = if group_raw_pairs {
        AFile::get_file_info(file_id).ok().flatten().map(|file| file.folder_id)
    } else {
        None
    };
    let policy = t_utils::FileConflictPolicy::from_str(conflict_policy);
    let (primary_target, sidecar_plans) =
        resolve_group_primary_target(Some(file_id), file_path, new_folder_path, policy, group_raw_pairs, xmp_cache)?;
    let xmp = transfer_xmp_guard(
        file_path, &primary_target, &sidecar_plans, policy, false, xmp_cache,
    )?;
    let (transfer, component_transfers) =
        move_file_group(file_path, &primary_target, &sidecar_plans, policy)?;

    let mut delete_ids = vec![file_id];
    for (component_id, _, _) in &component_transfers {
        if let Some(component_id) = component_id {
            delete_ids.push(*component_id);
        }
    }

    if let Err(error) = AFile::batch_delete(&delete_ids) {
        let rollback_error = transfer.rollback_move(Path::new(file_path)).err();
        rollback_moved_components(component_transfers);
        return Err(match rollback_error {
            Some(rollback_error) => format!(
                "Error while removing file from DB: {}; rollback also failed: {}",
                error, rollback_error
            ),
            None => format!("Error while removing file from DB: {}", error),
        });
    }

    xmp.commit_with_cache(xmp_cache);
    if let Some(folder_id) = old_folder_id {
        let _ = update_transferred_pairs(
            xmp_cache,
            defer_pair_updates,
            folder_id,
            crate::metadata::files::PairUpdate {
                raw_pairs: true,
                live_photo_names: HashSet::new(),
            },
        );
    }
    for (_, _, transfer) in component_transfers {
        transfer.finalize()?;
    }
    transfer.finalize()
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyFileResult {
    path: String,
    index_error: Option<String>,
    metadata_failed: usize,
    pairing_warning: Option<String>,
}

/// Copy a file and its companions, then index every copied media file.
#[tauri::command]
pub fn copy_file(
    file_path: &str,
    new_folder_path: &str,
    conflict_policy: &str,
    batch_id: Option<u64>,
    group_raw_pairs: bool,
    destination_folder_id: Option<i64>,
) -> Result<CopyFileResult, String> {
    crate::metadata::xmp::writeback::flush_path(Path::new(file_path), group_raw_pairs)?;
    let (path, companion_paths) = crate::metadata::files::with_transfer_cache(batch_id, |xmp_cache| {
        copy_file_with_cache(
            file_path, new_folder_path, conflict_policy, group_raw_pairs, destination_folder_id, xmp_cache,
        )
    })?;
    let mut metadata_failed = 0;
    let mut pairing_warning = None;
    let index_error = destination_folder_id.and_then(|folder_id| {
        let mut errors = Vec::new();
        let mut live_photo_names = HashSet::new();
        for copied_path in std::iter::once(path.as_str()).chain(companion_paths.iter().map(String::as_str)) {
            match add_file_to_db(folder_id, copied_path) {
                Ok(Some(file)) => {
                    if file.metadata_pending && file.id.is_some_and(|id| {
                        crate::t_sqlite::has_recent_xmp_import_failure(id, copied_path)
                    }) {
                        metadata_failed += 1;
                    }
                    if t_utils::is_live_photo_candidate_name(&file.name) {
                        live_photo_names.insert(file.name);
                    }
                }
                Ok(None) => {}
                Err(error) => errors.push(format!("{copied_path}: {error}")),
            }
        }
        if group_raw_pairs || !live_photo_names.is_empty() {
            let update = crate::metadata::files::PairUpdate {
                raw_pairs: group_raw_pairs,
                live_photo_names,
            };
            let result = crate::metadata::files::with_transfer_cache(batch_id, |cache| {
                update_transferred_pairs(cache, batch_id.is_some(), folder_id, update)
            });
            if let Err(error) = result {
                pairing_warning = Some(error);
            }
        }
        (!errors.is_empty()).then(|| errors.join("; "))
    });
    Ok(CopyFileResult { path, index_error, metadata_failed, pairing_warning })
}

fn copy_file_with_cache(
    file_path: &str,
    new_folder_path: &str,
    conflict_policy: &str,
    group_raw_pairs: bool,
    destination_folder_id: Option<i64>,
    xmp_cache: &mut crate::metadata::files::Cache,
) -> Result<(String, Vec<String>), String> {
    let policy = t_utils::FileConflictPolicy::from_str(conflict_policy);
    let (primary_target, sidecar_plans) =
        resolve_group_primary_target(None, file_path, new_folder_path, policy, group_raw_pairs, xmp_cache)?;
    let xmp = transfer_xmp_guard(
        file_path, &primary_target, &sidecar_plans, policy, true, xmp_cache,
    )?;
    let mut sidecar_transfers = Vec::new();
    for plan in &sidecar_plans {
        let source_path = plan.old_path.to_string_lossy().into_owned();
        match t_utils::copy_file_to_path_with_policy(&source_path, &plan.new_path, policy) {
            Ok(transfer) => sidecar_transfers.push(transfer),
            Err(error) => {
                rollback_copied_transfers(sidecar_transfers);
                return Err(error);
            }
        }
    }

    let transfer = match t_utils::copy_file_to_path_with_policy(file_path, &primary_target, policy)
    {
        Ok(transfer) => transfer,
        Err(error) => {
            rollback_copied_transfers(sidecar_transfers);
            return Err(error);
        }
    };

    if let Some(folder_id) = destination_folder_id.filter(|_| policy == t_utils::FileConflictPolicy::Replace) {
        // Replacement is a new file at this path. Drop the obsolete catalog
        // record and its pending writes before indexing the copied metadata.
        let replace_records = || -> Result<(), String> {
            let ids = collect_replaced_file_ids_for_targets(
                folder_id,
                std::iter::once(&primary_target).chain(sidecar_plans.iter().filter(|plan| plan.file_id.is_some()).map(|plan| &plan.new_path)),
                &HashSet::new(),
            )?;
            AFile::batch_delete(&ids)?;
            Ok(())
        };
        if let Err(error) = replace_records() {
            let rollback_error = transfer.rollback_copy().err();
            rollback_copied_transfers(sidecar_transfers);
            return Err(match rollback_error {
                Some(rollback) => format!("{error}; copy rollback failed: {rollback}"),
                None => error,
            });
        }
    }

    xmp.commit_with_cache(xmp_cache);
    let copied_file_path = match transfer.finalize() {
        Ok(path) => path,
        Err(error) => {
            return Err(error);
        }
    };
    for transfer in sidecar_transfers {
        transfer.finalize()?;
    }
    let companion_paths = sidecar_plans.into_iter()
        .filter(|plan| plan.file_id.is_some())
        .map(|plan| plan.new_path.to_string_lossy().into_owned())
        .collect();
    Ok((copied_file_path, companion_paths))
}

#[cfg(test)]
mod copy_transfer_tests {
    use super::*;
    use crate::t_sqlite::scan_test_support::Catalog;

    #[test]
    fn copy_replace_imports_source_rating_and_pick_over_existing_catalog_metadata() {
        let catalog = Catalog::new();
        let (_, source_folder) = catalog.album("source", true);
        let (_, destination_folder) = catalog.album("destination", true);
        let source = catalog.0.join("source/photo.jpg");
        let destination = catalog.0.join("destination/photo.jpg");
        let write_photo = |path: &Path, pixel: [u8; 3], rating: u8, pick: i8| {
            image::RgbImage::from_pixel(16, 16, image::Rgb(pixel)).save(path).unwrap();
            std::fs::write(
                path.with_extension("jpg.xmp"),
                format!(r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:dm="http://ns.adobe.com/xmp/1.0/DynamicMedia/" xmp:Rating="{rating}" dm:pick="{pick}"/></rdf:RDF>"#),
            )
            .unwrap();
        };
        write_photo(&source, [100, 20, 0], 5, 1);
        write_photo(&destination, [0, 10, 100], 2, -1);
        let source_id = source_folder.id.unwrap();
        let destination_id = destination_folder.id.unwrap();
        let source_path = source.to_str().unwrap();
        let destination_path = destination.to_str().unwrap();
        add_file_to_db(source_id, source_path).unwrap().unwrap();
        let before = add_file_to_db(destination_id, destination_path).unwrap().unwrap();
        assert_eq!((before.rating, before.culling_flag), (Some(2), Some(2)));

        let result = copy_file(
            source_path,
            destination.parent().unwrap().to_str().unwrap(),
            "replace",
            None,
            false,
            Some(destination_id),
        )
        .unwrap();
        assert_eq!(result.path, destination_path);
        assert!(result.index_error.is_none(), "{:?}", result.index_error);
        let after = AFile::fetch(destination_id, destination_path).unwrap().unwrap();
        assert_eq!((after.rating, after.culling_flag), (Some(5), Some(1)));
        assert_eq!(std::fs::read(&source).unwrap(), std::fs::read(&destination).unwrap());
        assert_eq!(
            std::fs::read(source.with_extension("jpg.xmp")).unwrap(),
            std::fs::read(destination.with_extension("jpg.xmp")).unwrap()
        );
    }

    #[test]
    fn copy_replace_without_source_xmp_clears_old_destination_metadata() {
        let catalog = Catalog::new();
        let (_, source) = catalog.album("source", true);
        let (_, destination) = catalog.album("destination", true);
        let original = catalog.0.join("source/photo.jpg");
        let target = catalog.0.join("destination/photo.jpg");
        image::RgbImage::new(16, 16).save(&original).unwrap();
        image::RgbImage::from_pixel(16, 16, image::Rgb([0, 20, 100])).save(&target).unwrap();
        let old_xmp = target.with_extension("jpg.xmp");
        std::fs::write(
            &old_xmp,
            r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="5"/></rdf:RDF>"#,
        ).unwrap();
        add_file_to_db(source.id.unwrap(), original.to_str().unwrap()).unwrap().unwrap();
        let dest_id = destination.id.unwrap();
        assert_eq!(add_file_to_db(dest_id, target.to_str().unwrap()).unwrap().unwrap().rating, Some(5));

        let result = copy_file(original.to_str().unwrap(), &destination.path, "replace", None, false, Some(dest_id)).unwrap();
        assert!(result.index_error.is_none());
        assert_eq!(result.metadata_failed, 0);
        assert!(!old_xmp.exists());
        assert_eq!(AFile::fetch(dest_id, target.to_str().unwrap()).unwrap().unwrap().rating.unwrap_or(0), 0);
        assert_eq!(std::fs::read(&original).unwrap(), std::fs::read(&target).unwrap());
    }

    #[test]
    fn move_outside_library_keep_both_preserves_destination_and_renames_xmp() {
        let catalog = Catalog::new();
        let (_, source) = catalog.album("source", true);
        let outside = catalog.0.join("external");
        std::fs::create_dir(&outside).unwrap();
        let incoming = catalog.0.join("source/photo.jpg");
        let occupied = outside.join("photo.jpg");
        image::RgbImage::new(16, 16).save(&incoming).unwrap();
        image::RgbImage::from_pixel(16, 16, image::Rgb([0, 30, 90])).save(&occupied).unwrap();
        let original_xmp = incoming.with_extension("jpg.xmp");
        let incoming_metadata = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="3"/></rdf:RDF>"#;
        std::fs::write(&original_xmp, incoming_metadata).unwrap();
        std::fs::write(occupied.with_extension("jpg.xmp"), b"existing metadata").unwrap();
        let occupied_bytes = std::fs::read(&occupied).unwrap();
        let file = add_file_to_db(source.id.unwrap(), incoming.to_str().unwrap()).unwrap().unwrap();

        let moved = move_file_outside_library(
            file.id.unwrap(), incoming.to_str().unwrap(), outside.to_str().unwrap(),
            "keep_both", None, false,
        ).unwrap();
        let moved = Path::new(&moved);
        assert_ne!(moved, occupied);
        assert!(moved.exists());
        assert_eq!(std::fs::read(moved.with_extension("jpg.xmp")).unwrap(), incoming_metadata.as_bytes());
        assert_eq!(std::fs::read(&occupied).unwrap(), occupied_bytes);
        assert_eq!(std::fs::read(occupied.with_extension("jpg.xmp")).unwrap(), b"existing metadata");
        assert!(!incoming.exists());
        assert!(!original_xmp.exists());
        assert!(AFile::get_file_info(file.id.unwrap()).unwrap().is_none());
    }

    #[test]
    fn copy_reports_invalid_xmp_without_reporting_a_copy_or_index_failure() {
        let catalog = Catalog::new();
        catalog.album("source", true);
        let (_, destination) = catalog.album("destination", true);
        let photo = catalog.0.join("source/photo.jpg");
        image::RgbImage::new(16, 16).save(&photo).unwrap();
        std::fs::write(photo.with_extension("jpg.xmp"), b"<broken").unwrap();

        let result = copy_file(
            photo.to_str().unwrap(), &destination.path, "keep_both", None, false, destination.id,
        ).unwrap();
        assert!(result.index_error.is_none());
        assert_eq!(result.metadata_failed, 1);
        assert!(Path::new(&result.path).with_extension("jpg.xmp").exists());
        assert!(AFile::fetch(destination.id.unwrap(), &result.path).unwrap().is_some());
    }

    #[test]
    fn copy_live_photo_pairs_both_single_and_batched_copies_without_raw_grouping() {
        let catalog = Catalog::new();
        let (_, source) = catalog.album("source", true);
        let (_, destination) = catalog.album("destination", true);
        let source_folder = source.id.unwrap();
        let destination_folder = destination.id.unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let _runtime = runtime.enter();

        let (still, movie) = if let Some(samples) = std::env::var_os("LAP_MEDIA_PAIR_SAMPLES") {
            let samples = PathBuf::from(samples);
            let still = catalog.0.join("source/IMG_0841.HEIC");
            let movie = catalog.0.join("source/IMG_0841.mov");
            std::fs::copy(samples.join("IMG_0841.HEIC"), &still).unwrap();
            std::fs::copy(samples.join("IMG_0841.mov"), &movie).unwrap();
            (still, movie)
        } else {
            // A tiny JPEG and MOV with matching Apple identifiers exercise the
            // production probe and pairing paths without external image fixtures.
            let still = catalog.0.join("source/photo.jpg");
            let movie = catalog.0.join("source/photo.mov");
            let identifier = "A1B2C3D4-1234-5678-9ABC-0123456789AB";
            image::RgbImage::new(16, 16).save(&still).unwrap();
            let mut bytes = std::fs::read(&still).unwrap();
            bytes.extend_from_slice(format!(r#" ContentIdentifier="{identifier}" "#).as_bytes());
            std::fs::write(&still, bytes).unwrap();

            let output = match std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-f", "lavfi", "-i", "color=s=16x16",
                    "-frames:v", "1", "-c:v", "mpeg4", "-movflags", "use_metadata_tags",
                    "-metadata", &format!("com.apple.quicktime.content.identifier={identifier}")])
                .arg(&movie).output()
            {
                Ok(output) => output,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(error) => panic!("Could not run ffmpeg: {error}"),
            };
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            (still, movie)
        };
        let sidecar = std::path::PathBuf::from(format!("{}.xmp", still.display()));
        std::fs::write(
            &sidecar,
            r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="4"/></rdf:RDF>"#,
        ).unwrap();
        let files = [
            add_file_to_db(source_folder, still.to_str().unwrap()).unwrap().unwrap(),
            add_file_to_db(source_folder, movie.to_str().unwrap()).unwrap().unwrap(),
        ];
        reconcile_imported_media_pairs(source_folder, &files, false).unwrap();
        let primary = AFile::get_file_info(files[0].id.unwrap()).unwrap().unwrap();
        assert_eq!(primary.media_subtype.as_deref(), Some("live_photo"));
        assert_eq!(primary.live_photo_video_id, files[1].id);

        let mut previous_pair = None;
        for batched in [false, true] {
            let batch_id = batched.then(|| begin_file_transfer_batch().unwrap());
            let result = copy_file(still.to_str().unwrap(), &destination.path, "keep_both", batch_id, false, Some(destination_folder)).unwrap();
            assert!(result.index_error.is_none(), "{:?}", result.index_error);
            assert!(result.pairing_warning.is_none(), "{:?}", result.pairing_warning);
            let copied = AFile::fetch(destination_folder, &result.path).unwrap().unwrap();
            assert_eq!(copied.rating, Some(4));
            if let Some(batch_id) = batch_id {
                assert!(copied.live_photo_video_id.is_none());
                end_file_transfer_batch(batch_id).unwrap();
            }
            let copied = AFile::fetch(destination_folder, &result.path).unwrap().unwrap();
            assert_eq!(copied.media_subtype.as_deref(), Some("live_photo"));
            let video_id = copied.live_photo_video_id.unwrap();
            let copied_video = AFile::get_file_info(video_id).unwrap().unwrap();
            assert_eq!(
                Path::new(&result.path).file_stem(),
                Path::new(copied_video.file_path.as_deref().unwrap()).file_stem(),
            );
            assert_eq!(std::fs::read(copied_video.file_path.unwrap()).unwrap(), std::fs::read(&movie).unwrap());
            if let Some((previous_id, previous_video_id)) = previous_pair {
                assert_ne!(video_id, previous_video_id);
                assert_eq!(AFile::get_file_info(previous_id).unwrap().unwrap().live_photo_video_id, Some(previous_video_id));
            }
            previous_pair = Some((copied.id.unwrap(), video_id));
        }
        assert!(still.exists() && movie.exists() && sidecar.exists());
    }

    #[test]
    fn copy_indexes_both_members_of_a_raw_jpeg_pair() {
        let catalog = Catalog::new();
        let (_, source) = catalog.album("source", true);
        let (_, destination) = catalog.album("destination", true);
        let jpeg_path = catalog.0.join("source/photo.jpg");
        let raw_path = catalog.0.join("source/photo.dng");
        image::RgbImage::new(16, 16).save(&jpeg_path).unwrap();
        // The grouping code uses filenames; image bytes keep indexing self-contained.
        std::fs::copy(&jpeg_path, &raw_path).unwrap();
        std::fs::write(
            jpeg_path.with_extension("jpg.xmp"),
            r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="4"/></rdf:RDF>"#,
        ).unwrap();
        let source_id = source.id.unwrap();
        let destination_id = destination.id.unwrap();
        add_file_to_db(source_id, jpeg_path.to_str().unwrap()).unwrap().unwrap();
        add_file_to_db(source_id, raw_path.to_str().unwrap()).unwrap().unwrap();
        AFile::pair_raw_jpeg_in_folder(source_id).unwrap();

        let batch_id = begin_file_transfer_batch().unwrap();
        let result = copy_file(
            raw_path.to_str().unwrap(),
            &destination.path,
            "keep_both",
            Some(batch_id),
            true,
            Some(destination_id),
        ).unwrap();

        assert!(result.index_error.is_none(), "{:?}", result.index_error);
        assert!(result.pairing_warning.is_none(), "{:?}", result.pairing_warning);
        let raw_before_batch_end = AFile::fetch(destination_id, &result.path).unwrap().unwrap();
        assert!(raw_before_batch_end.live_photo_video_id.is_none());
        end_file_transfer_batch(batch_id).unwrap();
        let raw = AFile::fetch(destination_id, &result.path).unwrap().unwrap();
        let copied_jpeg = catalog.0.join("destination/photo.jpg");
        let jpeg = AFile::fetch(destination_id, copied_jpeg.to_str().unwrap()).unwrap().unwrap();
        assert_eq!(jpeg.rating, Some(4));
        assert_eq!(raw.live_photo_video_id, jpeg.id);

        let (_, unpaired) = catalog.album("unpaired", true);
        let replacement_path = catalog.0.join("unpaired/photo.dng");
        std::fs::copy(&raw_path, &replacement_path).unwrap();
        let replacement = add_file_to_db(unpaired.id.unwrap(), replacement_path.to_str().unwrap())
            .unwrap()
            .unwrap();
        move_file(
            replacement.id.unwrap(),
            replacement_path.to_str().unwrap(),
            destination_id,
            &destination.path,
            "replace",
            None,
            true,
        ).unwrap();

        assert!(copied_jpeg.exists());
        let retained_jpeg = AFile::fetch(destination_id, copied_jpeg.to_str().unwrap()).unwrap().unwrap();
        assert_eq!(retained_jpeg.id, jpeg.id);
        let moved = AFile::fetch(destination_id, &result.path).unwrap().unwrap();
        assert_eq!(moved.id, replacement.id);
        assert_eq!(moved.live_photo_video_id, jpeg.id);
    }

    #[test]
    fn move_replace_of_companion_unpairs_destination_primary() {
        let catalog = Catalog::new();
        let (_, source) = catalog.album("source", true);
        let (_, destination) = catalog.album("destination", true);
        let dest_jpeg = catalog.0.join("destination/photo.jpg");
        let dest_raw = catalog.0.join("destination/photo.dng");
        let incoming_jpeg = catalog.0.join("source/photo.jpg");
        image::RgbImage::new(16, 16).save(&dest_jpeg).unwrap();
        std::fs::copy(&dest_jpeg, &dest_raw).unwrap();
        image::RgbImage::from_pixel(16, 16, image::Rgb([50, 60, 70])).save(&incoming_jpeg).unwrap();

        let source_id = source.id.unwrap();
        let destination_id = destination.id.unwrap();
        let old_jpeg = add_file_to_db(destination_id, dest_jpeg.to_str().unwrap()).unwrap().unwrap();
        let dest_raw_file = add_file_to_db(destination_id, dest_raw.to_str().unwrap()).unwrap().unwrap();
        AFile::pair_raw_jpeg_in_folder(destination_id).unwrap();
        assert_eq!(AFile::get_file_info(dest_raw_file.id.unwrap()).unwrap().unwrap().live_photo_video_id, old_jpeg.id);

        let incoming = add_file_to_db(source_id, incoming_jpeg.to_str().unwrap()).unwrap().unwrap();
        let result = move_file(
            incoming.id.unwrap(),
            incoming_jpeg.to_str().unwrap(),
            destination_id,
            &destination.path,
            "replace",
            None,
            false,
        ).unwrap();
        assert!(result.pairing_warning.is_none(), "{:?}", result.pairing_warning);
        let raw_after = AFile::get_file_info(dest_raw_file.id.unwrap()).unwrap().unwrap();
        assert_eq!(raw_after.live_photo_video_id, None);
        assert_eq!(raw_after.media_subtype, None);
    }

}

/// import a file into a folder preserving the original file name
#[tauri::command]
pub async fn import_file(
    file_path: String,
    folder_id: i64,
    folder_path: String,
    library_id: Option<String>,
) -> Result<Option<AFile>, String> {
    let library_id = library_id.unwrap_or(t_config::current_library_id()?);
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || {
            import_single_file(&file_path, folder_id, &folder_path).map(Some)
        })
    })
    .await
    .map_err(|error| format!("Failed to import file: {error}"))?
}

fn validate_import_destination(folder_id: i64, folder_path: &str) -> Result<(), String> {
    let folder = AFolder::fetch(folder_path)?
        .ok_or_else(|| format!("Import destination folder is not in the library: {}", folder_path))?;
    if folder.id != Some(folder_id) {
        return Err(format!("Import destination folder ID mismatch for: {}", folder_path));
    }
    Ok(())
}

fn import_single_file(file_path: &str, folder_id: i64, folder_path: &str) -> Result<AFile, String> {
    validate_import_destination(folder_id, folder_path)?;
    t_utils::require_local_content(Path::new(file_path)).map_err(|error| error.to_string())?;
    // Validate the source is a supported type *before* copying.
    t_utils::get_file_type(file_path)
        .ok_or_else(|| format!("Unsupported file type: {}", file_path))?;

    let source = Path::new(file_path);
    let base = Path::new(folder_path).join(source.file_name().ok_or("Missing import file name")?);
    let mut cache = crate::metadata::files::Cache::default();
    for index in 0..10_000 {
        let destination = crate::metadata::apple_sidecar::sibling_candidate_path(&base, index);
        let new_path = destination.to_str().ok_or("Invalid import destination path")?;
        let mappings = [(source, destination.as_path())];
        if !cache.conflicts(mappings)?.is_empty() {
            continue;
        }
        match t_utils::copy_import_file_to(source, &destination) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("Failed to copy file: {error}")),
        }
        cache.record(&destination, &[]);
        let xmp = match crate::metadata::files::Guard::with_cache(
            mappings, crate::metadata::files::Operation::Copy, &mut cache,
        ) {
            Ok(guard) => guard,
            Err(error) => {
                let _ = fs::remove_file(&destination);
                return Err(error);
            }
        };
        let file = index_clipboard_file(new_path, folder_id)?;
        xmp.commit();
        return Ok(file);
    }
    Err(format!("No available destination for {file_path}"))
}

#[tauri::command]
pub async fn import_files(
    library_id: String,
    file_paths: Vec<String>,
    folder_id: i64,
    folder_path: String,
    group_raw_jpeg_pairs: bool,
    on_progress: tauri::ipc::Channel<usize>,
) -> Result<Vec<(String, String)>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || {
            validate_import_destination(folder_id, &folder_path)?;
            let paths = file_paths.iter().map(Path::new).collect::<Vec<_>>();
            // Small selections can afford content-ID verification; large batches
            // use the same filename pairing as folder imports to stay linear.
            let trust_unique_name = paths.len() > 32;
            let groups = group_media_paths(&paths, group_raw_jpeg_pairs, trust_unique_name)
                .collect::<Vec<_>>();
            let mut occupied_stems = if groups.len() == paths.len() {
                HashSet::new()
            } else {
                media_destination_stems(Path::new(&folder_path))?
            };
            let mut pending = Vec::new();
            let mut imported_files = Vec::new();
            let mut errors = Vec::new();
            let mut processed = 0;
            for (primary, companion) in groups {
                if let Some(companion) = companion {
                    let sources = [primary, companion];
                    match import_media_pair(primary, companion, folder_id, &folder_path, &mut occupied_stems) {
                        Ok(pair) => pending.push((sources, pair)),
                        Err(error) => record_import_errors(&mut errors, sources, &error),
                    }
                    processed += 2;
                } else {
                    match import_single_file(&primary.to_string_lossy(), folder_id, &folder_path) {
                        Ok(file) => {
                            remember_destination_stem(&file, &mut occupied_stems);
                            imported_files.push(file);
                        }
                        Err(error) => record_import_errors(&mut errors, [primary], &error),
                    }
                    processed += 1;
                }
                let _ = on_progress.send(processed);
            }
            if !pending.is_empty() || !imported_files.is_empty() {
                let pairing = reconcile_imported_media_pairs(
                    folder_id,
                    imported_files.iter().chain(pending.iter().flat_map(|(_, pair)| pair.files.iter())),
                    group_raw_jpeg_pairs,
                );
                for (sources, pair) in pending {
                    match &pairing {
                        Ok(()) => { pair.commit(); }
                        Err(error) => {
                            pair.rollback();
                            record_import_errors(&mut errors, sources, error);
                        }
                    }
                }
            }
            Ok(errors)
        })
    })
    .await
    .map_err(|error| format!("Failed to import files: {error}"))?
}

fn record_import_errors<'a>(
    errors: &mut Vec<(String, String)>,
    sources: impl IntoIterator<Item = &'a Path>,
    error: &str,
) {
    errors.extend(sources.into_iter().map(|source| (source.to_string_lossy().into_owned(), error.to_owned())));
}

/// Import media from a folder and organize it below the album root by date.
#[tauri::command]
pub fn import_and_organize(
    app_handle: AppHandle,
    state: State<ImportCancellation>,
    album_id: i64,
    source_path: String,
    destination_path: String,
    layout: String,
    completed_paths: Vec<String>,
    group_raw_jpeg_pairs: bool,
) -> Result<(), String> {
    let import_library_id = t_config::current_library_id()?;
    {
        let mut import = state.0.lock().map_err(|_| "Import cancellation state is unavailable")?;
        if import.running {
            return Err("An import is already in progress".to_string());
        }
        import.cancelled = false;
        import.running = true;
    }
    struct ImportRunGuard(std::sync::Arc<std::sync::Mutex<ImportState>>);
    impl Drop for ImportRunGuard {
        fn drop(&mut self) {
            let mut import = self.0.lock().unwrap_or_else(|e| e.into_inner());
            import.running = false;
        }
    }
    let cancellation = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = ImportRunGuard(cancellation.clone());
        let cancel_library_id = import_library_id.clone();
        let result = with_current_library(&import_library_id, || {
            t_utils::import_and_organize(
                album_id,
                &source_path,
                &destination_path,
                &layout,
                completed_paths.into_iter().collect(),
                group_raw_jpeg_pairs,
                |progress| { let _ = app_handle.emit("import-organize-progress", progress); },
                || {
                    cancellation.lock().map(|import| import.cancelled).unwrap_or(true)
                        || t_config::current_library_id().ok().as_deref() != Some(cancel_library_id.as_str())
                },
            )
        });
        drop(guard);
        let payload = match result {
            Ok(result) => ImportOrganizeFinished { result: Some(result), error: None },
            Err(error) => ImportOrganizeFinished { result: None, error: Some(error) },
        };
        let _ = app_handle.emit("import-organize-finished", payload);
    });
    Ok(())
}

#[tauri::command]
pub fn cancel_import_and_organize(state: State<ImportCancellation>) -> Result<(), String> {
    state.0.lock().map_err(|_| "Import cancellation state is unavailable")?.cancelled = true;
    Ok(())
}

/// import an image from a URL into a folder preserving the original file name when possible
#[tauri::command]
pub async fn import_url(
    url: &str,
    folder_id: i64,
    folder_path: String,
) -> Result<Option<AFile>, String> {
    import_url_inner(url, folder_id, folder_path).await
}

/// Import an image from the macOS drag pasteboard (for browser-sourced drags
/// where Tauri cannot provide file paths).
#[tauri::command]
pub async fn import_from_drag(
    folder_id: i64,
    folder_path: String,
) -> Result<Option<AFile>, String> {
    let url = crate::t_pasteboard::get_drag_image_url()
        .ok_or_else(|| "No image URL found in drag pasteboard".to_string())?;
    import_url_inner(&url, folder_id, folder_path).await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DragPayload {
    pub file_paths: Vec<String>,
    pub url: Option<String>,
}

#[tauri::command]
pub fn get_drag_payload() -> DragPayload {
    DragPayload {
        file_paths: crate::t_pasteboard::get_drag_file_paths(),
        url: crate::t_pasteboard::get_drag_image_url(),
    }
}

const MAX_DOWNLOAD_BYTES: usize = 512 * 1024 * 1024;
const MAX_REDIRECTS: usize = 10;

/// GET that checks the address of every redirect hop, and connects only to the
/// addresses it checked.
async fn guarded_get(url: &str) -> Result<reqwest::Response, String> {
    let mut url = crate::t_guard::download_url(url)?;
    for _ in 0..=MAX_REDIRECTS {
        let host = url.host_str().ok_or_else(|| "URL has no host".to_string())?.to_string();
        let port = url.port_or_known_default().unwrap_or(443);
        let bare_host = host.trim_start_matches('[').trim_end_matches(']').to_string();
        let addresses: Vec<std::net::SocketAddr> = tokio::net::lookup_host((bare_host, port))
            .await
            .map_err(|e| format!("Failed to download image: {}", e))?
            .collect();
        if addresses.iter().any(|a| crate::t_guard::blocked_download_ip(a.ip())) {
            return Err("Downloads from this computer or link-local addresses are blocked".to_string());
        }
        let response = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(15))
            .read_timeout(std::time::Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .resolve_to_addrs(&host, &addresses)
            .build()
            .map_err(|e| e.to_string())?
            .get(url.clone())
            .send()
            .await
            .map_err(|e| format!("Failed to download image: {}", e))?;
        if !response.status().is_redirection() {
            return Ok(response);
        }
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| "Redirect without a destination".to_string())?;
        let next = url.join(location).map_err(|e| e.to_string())?;
        url = crate::t_guard::download_url(next.as_str())?;
    }
    Err("Too many redirects".to_string())
}

async fn import_url_inner(
    url: &str,
    folder_id: i64,
    folder_path: String,
) -> Result<Option<AFile>, String> {
    let library_id = t_config::current_library_id()?;
    with_current_library(&library_id, || {
        validate_import_destination(folder_id, &folder_path)
    })?;
    let mut response = guarded_get(url).await?;

    // Reject HTTP error statuses
    let status = response.status();
    if !status.is_success() {
        return Err(format!(
            "Server returned {} {}",
            status.as_u16(),
            status.canonical_reason().unwrap_or("")
        ));
    }

    // Require a supported image content type — validate via the shared
    // MIME→extension table so the response form the importer can name.
    let mime = {
        let ct = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| "Response missing Content-Type header".to_string())?;
        let m = ct.split(';').next().unwrap_or(ct).trim().to_string();
        t_utils::image_mime_to_ext(&m).ok_or_else(|| format!("Unsupported image format: {}", m))?;
        m
    };
    let original_name = response
        .headers()
        .get("content-disposition")
        .and_then(|value| value.to_str().ok())
        .and_then(filename_from_content_disposition)
        .or_else(|| filename_from_url(response.url().as_str()))
        .or_else(|| filename_from_url(url));

    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("Failed to read response: {}", e))?
    {
        if bytes.len() + chunk.len() > MAX_DOWNLOAD_BYTES {
            return Err("Image is too large to download".to_string());
        }
        bytes.extend_from_slice(&chunk);
    }

    let dest_folder = folder_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let new_path = original_name
            .and_then(|name| {
                t_utils::save_downloaded_bytes_with_name(&bytes, &mime, &name, &dest_folder)
            })
            .or_else(|| t_utils::save_bytes_to_folder(&bytes, &mime, &dest_folder))
            .ok_or_else(|| "Failed to save downloaded image".to_string())?;
        let file_type = t_utils::get_file_type(&new_path).ok_or_else(|| {
            let _ = std::fs::remove_file(&new_path);
            format!("Unsupported file type: {}", new_path)
        })?;
        let now = chrono::Utc::now().timestamp_millis();
        let (file, _) = with_current_library(&library_id, || {
            AFile::add_to_db(folder_id, &new_path, file_type, now)
        })
        .map_err(|err| {
            let _ = std::fs::remove_file(&new_path);
            err
        })?;
        Ok(Some(file))
    })
    .await
    .map_err(|e| format!("Failed to save file: {}", e))?
}

fn filename_from_content_disposition(value: &str) -> Option<String> {
    for part in value.split(';') {
        if let Some((key, raw_value)) = part.trim().split_once('=') {
            if key.trim().eq_ignore_ascii_case("filename*") {
                let raw_value = raw_value.trim().trim_matches('"');
                let encoded = raw_value
                    .split_once("''")
                    .map_or(raw_value, |(_, value)| value);
                return clean_import_filename(&percent_decode_utf8(encoded));
            }
        }
    }

    for part in value.split(';') {
        if let Some((key, raw_value)) = part.trim().split_once('=') {
            if key.trim().eq_ignore_ascii_case("filename") {
                return clean_import_filename(raw_value.trim().trim_matches('"'));
            }
        }
    }

    None
}

fn filename_from_url(url: &str) -> Option<String> {
    let without_query = url.split('?').next().unwrap_or(url);
    let without_fragment = without_query.split('#').next().unwrap_or(without_query);
    let last_segment = without_fragment.trim_end_matches('/').rsplit('/').next()?;
    clean_import_filename(&percent_decode_utf8(last_segment))
}

fn clean_import_filename(name: &str) -> Option<String> {
    let normalized = name.replace('\\', "/");
    let filename = Path::new(&normalized)
        .file_name()
        .and_then(|item| item.to_str())?
        .trim();
    if filename.is_empty() || filename.contains('\0') {
        None
    } else {
        Some(filename.to_string())
    }
}

fn percent_decode_utf8(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(hex) = u8::from_str_radix(&value[index + 1..index + 3], 16) {
                decoded.push(hex);
                index += 3;
                continue;
            }
        }

        decoded.push(bytes[index]);
        index += 1;
    }

    String::from_utf8(decoded).unwrap_or_else(|_| value.to_string())
}

/// Import a file from raw bytes (used by DOM-based drag-drop on Windows
/// where Tauri native file paths are unavailable).
#[tauri::command]
pub async fn import_file_bytes(
    bytes: Vec<u8>,
    name: String,
    folder_id: i64,
    folder_path: String,
) -> Result<Option<AFile>, String> {
    if bytes.is_empty() {
        return Err("Dropped file is empty".to_string());
    }
    let library_id = t_config::current_library_id()?;
    let dest_folder = folder_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let new_path = t_utils::save_bytes_with_name(&bytes, &name, &dest_folder)
            .ok_or_else(|| "Failed to save dropped file".to_string())?;
        let file_type = t_utils::get_file_type(&new_path).ok_or_else(|| {
            let _ = std::fs::remove_file(&new_path);
            format!("Unsupported file type: {}", new_path)
        })?;
        let now = chrono::Utc::now().timestamp_millis();
        let (file, _) = with_current_library(&library_id, || {
            AFile::add_to_db(folder_id, &new_path, file_type, now)
        })
        .map_err(|err| {
            let _ = std::fs::remove_file(&new_path);
            err
        })?;
        Ok(Some(file))
    })
    .await
    .map_err(|e| format!("Failed to save file: {}", e))?
}

fn index_clipboard_file(new_path: &str, folder_id: i64) -> Result<AFile, String> {
    let file_type = t_utils::get_file_type(new_path).ok_or_else(|| {
        let _ = std::fs::remove_file(new_path);
        format!("Unsupported file type after copy: {}", new_path)
    })?;
    let now = chrono::Utc::now().timestamp_millis();
    match AFile::add_to_db(folder_id, new_path, file_type, now) {
        Ok((file, _)) => Ok(file),
        Err(error) => {
            let _ = std::fs::remove_file(new_path);
            Err(error)
        }
    }
}

fn detect_media_pairs(
    paths: &[&Path],
    group_raw_jpeg_pairs: bool,
    trust_unique_name: bool,
) -> HashMap<usize, usize> {
    use crate::metadata::apple_sidecar::{
        file_record_for_path, live_photo_video_stem_rank, scan_apple_content_identifiers,
    };
    if paths.len() < 2 {
        return HashMap::new();
    }
    let extension = |path: &Path| path.extension().and_then(|ext| ext.to_str())
        .unwrap_or_default().to_ascii_lowercase();
    let stem = |path: &Path| path.file_stem().and_then(|value| value.to_str())
        .unwrap_or_default().to_ascii_lowercase();
    let is_still = |path: &Path| matches!(extension(path).as_str(), "jpg" | "jpeg" | "heic" | "heif" | "hif");
    let is_raw = |path: &Path| path.to_str().and_then(t_utils::get_file_type) == Some(3);

    let mut pairs = HashMap::new();
    let mut used = HashSet::new();

    // Bulk folder imports can contain thousands of files; use filename pairing
    // there and reserve catalog lookups for small selections/clipboard imports.
    if !trust_unique_name {
        let mut path_indices = HashMap::with_capacity(paths.len());
        for (index, path) in paths.iter().enumerate() {
            path_indices.insert(path.to_path_buf(), index);
        }
        for (index, path) in paths.iter().enumerate() {
            if used.contains(&index) {
                continue;
            }
            let Some(file) = path.to_str().and_then(|path| file_record_for_path(path).ok().flatten()) else {
                continue;
            };
            let grouped = match file.media_subtype.as_deref() {
                Some("live_photo") => true,
                Some("raw_jpeg_pair") => group_raw_jpeg_pairs,
                _ => false,
            };
            if !grouped {
                continue;
            }
            let Some(companion) = file.live_photo_video_path else { continue };
            let Some(&other) = path_indices.get(Path::new(&companion)) else { continue };
            if other == index || used.contains(&other) {
                continue;
            }
            pairs.insert(index, other);
            used.extend([index, other]);
        }
    }

    type PairKey = (PathBuf, String);
    let mut videos = HashMap::<PairKey, Vec<usize>>::new();
    let mut stills = HashMap::<PairKey, Vec<usize>>::new();
    let mut raws = HashMap::<PairKey, Vec<usize>>::new();
    for (index, path) in paths.iter().enumerate() {
        if used.contains(&index) {
            continue;
        }
        let key = (path.parent().unwrap_or(Path::new("")).to_path_buf(), stem(path));
        let ext = extension(path);
        if ext == "mov" {
            videos.entry(key).or_default().push(index);
        } else if is_still(path) {
            stills.entry(key).or_default().push(index);
        } else if is_raw(path) {
            raws.entry(key).or_default().push(index);
        }
    }

    for (key, still_indices) in &stills {
        let mut candidates = videos.get(key).cloned().unwrap_or_default();
        let hevc_key = (key.0.clone(), format!("{}_hevc", key.1));
        if let Some(extra) = videos.get(&hevc_key) {
            candidates.extend(extra);
        }
        candidates.retain(|index| !used.contains(index));
        for &still in still_indices {
            if used.contains(&still) {
                continue;
            }
            let mut available = candidates.iter().copied().filter(|index| !used.contains(index));
            let Some(first) = available.next() else { continue };
            let other = if trust_unique_name && available.next().is_none() && still_indices.len() == 1 {
                // A unique `<stem>.MOV` (or `<stem>_HEVC.MOV`) is enough for the
                // common case; avoid reading the HEIC payload just to compare IDs.
                first
            } else {
                let identifiers = scan_apple_content_identifiers(&paths[still].to_string_lossy());
                if identifiers.is_empty() {
                    continue;
                }
                let matching = candidates.iter().copied()
                    .filter(|index| !used.contains(index))
                    .filter_map(|index| {
                        let candidate = paths[index];
                        let rank = live_photo_video_stem_rank(paths[still], candidate)?;
                        let identifier = crate::t_video::get_video_metadata(candidate.to_str()?)
                            .ok()?.content_identifier?;
                        identifiers.iter().any(|value| value.eq_ignore_ascii_case(&identifier))
                            .then_some((rank, index))
                    })
                    .min();
                let Some((_, index)) = matching else { continue };
                index
            };
            pairs.insert(still, other);
            used.extend([still, other]);
        }
    }

    if group_raw_jpeg_pairs {
        for (key, raw_indices) in &raws {
            if raw_indices.len() != 1 {
                continue;
            }
            let Some(still_indices) = stills.get(key) else { continue };
            if still_indices.len() != 1 {
                continue;
            }
            let (raw, still) = (raw_indices[0], still_indices[0]);
            if used.contains(&raw) || used.contains(&still) {
                continue;
            }
            pairs.insert(raw, still);
            used.extend([raw, still]);
        }
    }

    pairs
}

pub(crate) fn group_media_paths<'a>(
    paths: &'a [&'a Path],
    group_raw_jpeg_pairs: bool,
    trust_unique_name: bool,
) -> impl Iterator<Item = (&'a Path, Option<&'a Path>)> + 'a {
    let mut by_folder = HashMap::<_, Vec<_>>::new();
    for (index, path) in paths.iter().enumerate() {
        by_folder.entry(path.parent()).or_default().push((index, *path));
    }
    let mut pairs = HashMap::new();
    for folder in by_folder.values().filter(|folder| folder.len() > 1) {
        let local_paths = folder.iter().map(|(_, path)| *path).collect::<Vec<_>>();
        pairs.extend(detect_media_pairs(&local_paths, group_raw_jpeg_pairs, trust_unique_name)
            .into_iter().map(|(primary, companion)| (folder[primary].0, folder[companion].0)));
    }
    let companions = pairs.values().copied().collect::<HashSet<_>>();
    paths.iter().enumerate().filter_map(move |(index, &primary)| {
        (!companions.contains(&index))
            .then(|| (primary, pairs.get(&index).map(|&other| paths[other])))
    })
}

pub(crate) fn media_destination_stems(folder: &Path) -> Result<HashSet<String>, String> {
    fs::read_dir(folder).map_err(|error| error.to_string())?
        .map(|entry| entry.map(|entry| entry.path().file_stem()
            .map(|stem| stem.to_string_lossy().to_ascii_lowercase())))
        .collect::<std::io::Result<Vec<_>>>().map(|stems| stems.into_iter().flatten().collect())
        .map_err(|error| error.to_string())
}

fn copy_media_pair(
    primary: &Path,
    companion: &Path,
    folder: &Path,
    occupied_stems: &mut HashSet<String>,
    xmp_cache: &mut crate::metadata::files::Cache,
) -> Result<[PathBuf; 2], String> {
    use crate::metadata::apple_sidecar::sibling_candidate_path;
    let base = folder.join(primary.file_name().ok_or("Invalid clipboard file name")?);
    let companion_extension = companion.extension().ok_or("Invalid clipboard companion extension")?;
    for index in 0..10_000 {
        let target = sibling_candidate_path(&base, index);
        let stem = target.file_stem().ok_or("Invalid clipboard target name")?
            .to_string_lossy().to_ascii_lowercase();
        if occupied_stems.contains(&stem) { continue; }
        let companion_target = target.with_extension(companion_extension);
        if !xmp_cache.conflicts([
            (primary, target.as_path()),
            (companion, companion_target.as_path()),
        ])?.is_empty() {
            continue;
        }
        match t_utils::copy_import_file_to(primary, &target) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
        match t_utils::copy_import_file_to(companion, &companion_target) {
            Ok(()) => {
                xmp_cache.record(&target, &[]);
                xmp_cache.record(&companion_target, &[]);
                occupied_stems.insert(stem);
                return Ok([target, companion_target]);
            }

            Err(error) => {
                fs::remove_file(&target).map_err(|cleanup| format!("{error}. Cleanup failed ({cleanup})"))?;
                if error.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(error.to_string());
                }
            }
        }
    }
    Err("Failed to reserve a shared filename for the clipboard pair".into())
}

pub(crate) struct ImportedMediaPair {
    pub(crate) paths: [PathBuf; 2],
    pub(crate) files: Vec<AFile>,
    xmp: Option<crate::metadata::files::Guard>,
}

impl ImportedMediaPair {
    pub(crate) fn commit(self) -> Vec<AFile> {
        if let Some(xmp) = self.xmp {
            xmp.commit();
        }
        self.files
    }

    pub(crate) fn rollback(self) {
        let ids = self.files.iter().filter_map(|file| file.id).collect::<Vec<_>>();
        if let Err(error) = AFile::batch_delete(&ids) {
            eprintln!("Failed to roll back imported media records: {error}");
        }
        for path in &self.paths {
            if let Err(error) = fs::remove_file(path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!("Failed to roll back imported media {}: {error}", path.display());
            }
        }
    }
}

fn remember_destination_stem(file: &AFile, occupied_stems: &mut HashSet<String>) {
    if let Some(stem) = Path::new(&file.name).file_stem() {
        occupied_stems.insert(stem.to_string_lossy().to_ascii_lowercase());
    }
}

pub(crate) fn import_media_pair(
    primary: &Path,
    companion: &Path,
    folder_id: i64,
    folder_path: &str,
    occupied_stems: &mut HashSet<String>,
) -> Result<ImportedMediaPair, String> {
    let mut xmp_cache = crate::metadata::files::Cache::default();
    let paths = copy_media_pair(primary, companion, Path::new(folder_path), occupied_stems, &mut xmp_cache)?;
    let xmp = match crate::metadata::files::Guard::with_cache(
        [primary, companion].into_iter().zip(paths.iter().map(PathBuf::as_path)),
        crate::metadata::files::Operation::Copy,
        &mut xmp_cache,
    ) {
        Ok(guard) => Some(guard),
        Err(error) => {
            for path in &paths {
                let _ = fs::remove_file(path);
            }
            return Err(error);
        }
    };
    let mut pair = ImportedMediaPair { paths, files: Vec::with_capacity(2), xmp };
    for path in &pair.paths {
        match index_clipboard_file(&path.to_string_lossy(), folder_id) {
            Ok(file) => pair.files.push(file),
            Err(error) => {
                pair.rollback();
                return Err(error);
            }
        }
    }
    Ok(pair)
}

pub(crate) fn import_clipboard_paths(
    paths: impl IntoIterator<Item = impl AsRef<Path>>,
    folder_id: i64,
    folder_path: &str,
    group_raw_jpeg_pairs: bool,
) -> Result<Vec<AFile>, String> {
    validate_import_destination(folder_id, folder_path)?;
    let mut seen = HashSet::new();
    let paths = paths.into_iter().filter_map(|path| {
        let path = path.as_ref();
        path.to_str().and_then(t_utils::get_file_type)?;
        seen.insert(path.to_path_buf()).then(|| path.to_path_buf())
    }).collect::<Vec<_>>();
    let paths = paths.iter().map(PathBuf::as_path).collect::<Vec<_>>();
    let groups = group_media_paths(&paths, group_raw_jpeg_pairs, false).collect::<Vec<_>>();
    let mut occupied_stems = if groups.len() == paths.len() {
        HashSet::new()
    } else {
        media_destination_stems(Path::new(folder_path))?
    };
    let mut imported = Vec::new();
    let mut file_error = None;
    let mut pair_error = None;
    for (path, companion) in groups {
        if let Some(companion) = companion {
            match import_media_pair(path, companion, folder_id, folder_path, &mut occupied_stems) {
                Ok(pair) => imported.extend(pair.commit()),
                Err(error) => { pair_error.get_or_insert(error); }
            }
        } else if path.is_file() {
            match import_single_file(&path.to_string_lossy(), folder_id, folder_path) {
                Ok(file) => {
                    remember_destination_stem(&file, &mut occupied_stems);
                    imported.push(file);
                }
                Err(error) => { file_error.get_or_insert(error); }
            }
        }
    }
    if !imported.is_empty() {
        reconcile_imported_media_pairs(folder_id, &imported, group_raw_jpeg_pairs)?;
    }
    if let Some(error) = pair_error {
        return Err(format!("clipboard_pair_failed: {error}"));
    }
    if imported.is_empty() {
        return file_error.map_or_else(|| Ok(Vec::new()), Err);
    }
    Ok(imported)
}

pub(crate) fn reconcile_imported_media_pairs<'a>(
    folder_id: i64,
    files: impl IntoIterator<Item = &'a AFile>,
    group_raw_jpeg_pairs: bool,
) -> Result<(), String> {
    let affected_names = files.into_iter().map(|file| file.name.clone()).collect();
    AFile::pair_live_photos_in_folder(folder_id, &affected_names, false)?;
    t_utils::reconcile_raw_pairs_in_folder(folder_id, group_raw_jpeg_pairs)?;
    Ok(())
}

#[cfg(test)]
mod clipboard_pair_tests {
    use super::*;

    #[derive(Deserialize)]
    struct MediaPairCase {
        name: String,
        files: Vec<String>,
        group_raw_pairs: bool,
        groups: Vec<Vec<usize>>,
    }

    #[test]
    #[ignore = "run with the external media pair sample suite"]
    fn external_media_pair_samples() {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let _runtime = runtime.enter();
        let cases = std::env::var_os("LAP_MEDIA_PAIR_CASES").expect("missing media pair cases");
        let samples = std::env::var_os("LAP_MEDIA_PAIR_SAMPLES").expect("missing media pair samples");
        let cases: Vec<MediaPairCase> = serde_json::from_slice(&fs::read(cases).unwrap()).unwrap();
        assert!(!cases.is_empty());

        for case in cases {
            let paths = case.files.iter().map(|file| Path::new(&samples).join(file)).collect::<Vec<_>>();
            let paths = paths.iter().map(PathBuf::as_path).collect::<Vec<_>>();
            let expected = case.groups.iter().map(|group| {
                (paths[group[0]], group.get(1).map(|&index| paths[index]))
            }).collect::<Vec<_>>();
            let actual = group_media_paths(&paths, case.group_raw_pairs, false).collect::<Vec<_>>();
            assert_eq!(actual, expected, "{}", case.name);

            for (primary, companion) in actual {
                let Some(companion) = companion else { continue; };
                let target = std::env::temp_dir().join(format!("lap-media-pair-{}", uuid::Uuid::new_v4()));
                fs::create_dir(&target).unwrap();
                let conflict = target.join(primary.file_name().unwrap())
                    .with_extension(companion.extension().unwrap());
                fs::write(&conflict, b"existing file").unwrap();
                let mut stems = media_destination_stems(&target).unwrap();
                let mut xmp_cache = crate::metadata::files::Cache::default();
                let [copied_primary, copied_companion] =
                    copy_media_pair(primary, companion, &target, &mut stems, &mut xmp_cache).unwrap();
                assert_eq!(copied_primary.file_stem(), copied_companion.file_stem(), "{}", case.name);
                assert_eq!(fs::read(&conflict).unwrap(), b"existing file", "{}", case.name);
                assert_eq!(fs::read(copied_primary).unwrap(), fs::read(primary).unwrap(), "{}", case.name);
                assert_eq!(fs::read(copied_companion).unwrap(), fs::read(companion).unwrap(), "{}", case.name);
                if companion.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mov")) {
                    let image = target.join(primary.file_name().unwrap());
                    let matching = target.join(format!("{}_HEVC.MOV", primary.file_stem().unwrap().to_string_lossy()));
                    fs::copy(primary, &image).unwrap();
                    fs::copy(companion, &matching).unwrap();
                    assert_eq!(
                        group_media_paths(&[&image, &conflict, &matching], false, false).collect::<Vec<_>>(),
                        [(image.as_path(), Some(matching.as_path())), (conflict.as_path(), None)],
                        "{} with a competing MOV", case.name,
                    );
                }
                fs::remove_dir_all(target).unwrap();
            }
        }
    }

    #[test]
    fn clipboard_pair_detection_handles_order_ambiguity_and_disabled_grouping() {
        let root = std::env::temp_dir().join(format!("lap-clipboard-detect-{}", uuid::Uuid::new_v4()));
        let first = root.join("first");
        let second = root.join("second");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        let raw = first.join("A.NEF");
        let jpeg = first.join("A.JPG");
        fs::write(&raw, b"raw").unwrap();
        fs::write(&jpeg, b"jpeg").unwrap();

        let forward = [raw.as_path(), jpeg.as_path()];
        let backward = [jpeg.as_path(), raw.as_path()];
        assert_eq!(detect_media_pairs(&forward, true, false), HashMap::from([(0, 1)]));
        assert_eq!(detect_media_pairs(&backward, true, false), HashMap::from([(1, 0)]));
        assert!(detect_media_pairs(&forward, false, false).is_empty());

        let ambiguous_raw = first.join("B.NEF");
        let ambiguous_dng = first.join("B.DNG");
        let ambiguous_jpeg = first.join("B.JPG");
        for path in [&ambiguous_raw, &ambiguous_dng, &ambiguous_jpeg] {
            fs::write(path, b"file").unwrap();
        }
        assert!(detect_media_pairs(
            &[ambiguous_raw.as_path(), ambiguous_dng.as_path(), ambiguous_jpeg.as_path()],
            true,
            false,
        ).is_empty());

        let other_jpeg = second.join("A.JPG");
        fs::write(&other_jpeg, b"jpeg").unwrap();
        assert!(detect_media_pairs(&[raw.as_path(), other_jpeg.as_path()], true, false).is_empty());

        let live_image = first.join("C.HEIC");
        let live_movie = first.join("C.MOV");
        fs::write(&live_image, b"heic").unwrap();
        fs::write(&live_movie, b"mov").unwrap();
        assert!(detect_media_pairs(&[live_image.as_path(), live_movie.as_path()], true, false).is_empty());
        assert_eq!(
            detect_media_pairs(&[live_image.as_path(), live_movie.as_path()], true, true),
            HashMap::from([(0, 1)]),
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn group_media_paths_pairs_same_stem_in_the_same_folder() {
        let root = std::env::temp_dir().join(format!("lap-group-media-{}", uuid::Uuid::new_v4()));
        let folder = root.join("photos");
        let other = root.join("other");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&other).unwrap();
        let raw = folder.join("A.NEF");
        let jpeg = folder.join("A.JPG");
        let standalone = folder.join("B.JPG");
        let other_jpeg = other.join("A.JPG");
        for path in [&raw, &jpeg, &standalone, &other_jpeg] {
            fs::write(path, b"file").unwrap();
        }

        let paths = [raw.as_path(), jpeg.as_path(), standalone.as_path(), other_jpeg.as_path()];
        assert_eq!(
            group_media_paths(&paths, true, false).collect::<Vec<_>>(),
            [
                (raw.as_path(), Some(jpeg.as_path())),
                (standalone.as_path(), None),
                (other_jpeg.as_path(), None),
            ]
        );
        assert_eq!(
            group_media_paths(&paths, false, false).collect::<Vec<_>>(),
            [
                (raw.as_path(), None),
                (jpeg.as_path(), None),
                (standalone.as_path(), None),
                (other_jpeg.as_path(), None),
            ]
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rolling_back_an_imported_pair_removes_both_destination_files() {
        let root = std::env::temp_dir().join(format!("lap-pair-rollback-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let paths = [root.join("A.HEIC"), root.join("A.MOV")];
        for path in &paths {
            fs::write(path, b"media").unwrap();
        }
        ImportedMediaPair { paths: paths.clone(), files: Vec::new(), xmp: None }.rollback();
        assert!(paths.iter().all(|path| !path.exists()));
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn clipboard_pair_keeps_a_shared_stem_and_rolls_back_a_failed_copy() {
        let root = std::env::temp_dir().join(format!("lap-clipboard-pair-{}", uuid::Uuid::new_v4()));
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();
        let primary = root.join("A.NEF");
        let companion = root.join("A.JPG");
        fs::write(&primary, b"raw").unwrap();
        fs::write(&companion, b"jpeg").unwrap();
        fs::write(target.join("A.NEF.xmp"), b"existing XMP").unwrap();

        let mut occupied_stems = media_destination_stems(&target).unwrap();
        let mut xmp_cache = crate::metadata::files::Cache::default();
        let [raw, jpeg] = copy_media_pair(&primary, &companion, &target, &mut occupied_stems, &mut xmp_cache).unwrap();
        assert_eq!(raw, target.join("A(1).NEF"));
        assert_eq!(jpeg, target.join("A(1).JPG"));
        assert_eq!(fs::read(target.join("A.NEF.xmp")).unwrap(), b"existing XMP");
        assert_eq!(fs::read(jpeg).unwrap(), b"jpeg");

        fs::remove_file(&companion).unwrap();
        assert!(copy_media_pair(&primary, &companion, &target, &mut occupied_stems, &mut xmp_cache).is_err());
        assert_eq!(fs::read_dir(&target).unwrap().count(), 3);
        fs::remove_dir_all(root).unwrap();
    }
}

#[tauri::command]
pub async fn has_importable_clipboard(_app_handle: tauri::AppHandle) -> bool {
    #[cfg(target_os = "linux")]
    {
        let Ok(clipboard_data) = crate::t_pasteboard::get_clipboard_import_data(&_app_handle).await
        else {
            return false;
        };

        if clipboard_data.file_paths.iter().any(|path| {
            std::path::Path::new(path).is_file() && t_utils::get_file_type(path).is_some()
        }) {
            return true;
        }

        if clipboard_data.png.is_some() {
            return true;
        }
    }

    let Ok(mut clipboard) = arboard::Clipboard::new() else {
        return false;
    };

    if let Ok(file_paths) = clipboard.get().file_list() {
        if file_paths
            .iter()
            .any(|path| path.is_file() && path.to_str().and_then(t_utils::get_file_type).is_some())
        {
            return true;
        }
    }

    clipboard.get_image().is_ok()
}

/// Import copied image files while preserving their original format and
/// metadata. Fall back to a PNG only when the clipboard contains pixels
/// without a backing file, such as a screenshot.
#[tauri::command]
pub async fn import_clipboard(
    _app_handle: tauri::AppHandle,
    folder_id: i64,
    folder_path: &str,
    group_raw_jpeg_pairs: bool,
) -> Result<Vec<AFile>, String> {
    #[cfg(target_os = "linux")]
    {
        let clipboard_data = crate::t_pasteboard::get_clipboard_import_data(&_app_handle).await?;
        if !clipboard_data.file_paths.is_empty() {
            match import_clipboard_paths(
                &clipboard_data.file_paths, folder_id, folder_path, group_raw_jpeg_pairs,
            ) {
                Ok(files) if !files.is_empty() || clipboard_data.png.is_none() => return Ok(files),
                Err(error) if clipboard_data.png.is_none() || error.starts_with("clipboard_pair_failed:") => {
                    return Err(error);
                }
                _ => {}
            }
        }

        if let Some(png) = clipboard_data.png {
            let new_path = t_utils::save_bytes_to_folder(&png, "image/png", folder_path)
                .ok_or_else(|| "Failed to save clipboard image".to_string())?;
            let file_type = t_utils::get_file_type(&new_path).ok_or_else(|| {
                let _ = std::fs::remove_file(&new_path);
                format!("Unsupported file type: {}", new_path)
            })?;
            let now = chrono::Utc::now().timestamp_millis();
            return match AFile::add_to_db(folder_id, &new_path, file_type, now) {
                Ok((file, _)) => Ok(vec![file]),
                Err(error) => {
                    let _ = std::fs::remove_file(&new_path);
                    Err(error)
                }
            };
        }

    }

    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("Failed to open clipboard: {}", e))?;
    if let Ok(file_paths) = clipboard.get().file_list() {
        if !file_paths.is_empty() {
            return import_clipboard_paths(file_paths, folder_id, folder_path, group_raw_jpeg_pairs);
        }
    }

    let clipboard_image = match clipboard.get_image() {
        Ok(image) => image,
        Err(arboard::Error::ContentNotAvailable) => return Ok(Vec::new()),
        Err(error) => return Err(format!("Failed to read clipboard image: {}", error)),
    };
    let width = u32::try_from(clipboard_image.width)
        .map_err(|_| "Clipboard image width is too large".to_string())?;
    let height = u32::try_from(clipboard_image.height)
        .map_err(|_| "Clipboard image height is too large".to_string())?;
    let rgba = image::RgbaImage::from_raw(width, height, clipboard_image.bytes.into_owned())
        .ok_or_else(|| "Clipboard image data is invalid".to_string())?;

    let mut bytes = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|e| format!("Failed to encode clipboard image: {}", e))?;
    let new_path = t_utils::save_bytes_to_folder(bytes.get_ref(), "image/png", folder_path)
        .ok_or_else(|| "Failed to save clipboard image".to_string())?;
    let file_type = t_utils::get_file_type(&new_path).ok_or_else(|| {
        let _ = std::fs::remove_file(&new_path);
        format!("Unsupported file type: {}", new_path)
    })?;
    let now = chrono::Utc::now().timestamp_millis();
    match AFile::add_to_db(folder_id, &new_path, file_type, now) {
        Ok((file, _)) => Ok(vec![file]),
        Err(error) => {
            let _ = std::fs::remove_file(&new_path);
            Err(error)
        }
    }
}

/// delete a file
#[tauri::command]
pub fn delete_file(file_id: i64, file_path: &str, group_raw_pairs: bool) -> Result<BatchDeleteResult, String> {
    delete_file_group(file_id, file_path, false, group_raw_pairs)
}

/// delete a file permanently
#[tauri::command]
pub fn delete_file_permanently(
    file_id: i64,
    file_path: &str,
    group_raw_pairs: bool,
) -> Result<BatchDeleteResult, String> {
    delete_file_group(file_id, file_path, true, group_raw_pairs)
}

fn delete_file_group(
    file_id: i64,
    file_path: &str,
    permanently: bool,
    group_raw_pairs: bool,
) -> Result<BatchDeleteResult, String> {
    let delete = if permanently { t_utils::delete_file_permanently } else { t_utils::trash_path };
    delete_file_group_with(file_id, file_path, permanently, group_raw_pairs, delete)
}

pub(crate) fn delete_file_group_with(
    file_id: i64,
    file_path: &str,
    permanently: bool,
    group_raw_pairs: bool,
    delete: impl Fn(&str) -> Result<(), String>,
) -> Result<BatchDeleteResult, String> {
    verify_file_delete_target(file_id, file_path)?;
    let _xmp_activity = crate::metadata::files::SidecarLease::mutation()?;
    let component_files = AFile::grouped_component_files(file_id, group_raw_pairs)?;
    for component in &component_files {
        if let Some(path) = component.file_path.as_deref()
            && !t_utils::file_accessible(path)
        {
            return Err(format!("original_unavailable: {path}"));
        }
    }
    let mut deleted_file_ids = Vec::with_capacity(component_files.len() + 1);
    let mut delete_errors = Vec::new();

    if let Err(error) = delete(file_path) {
        if permanently {
            return Err(error);
        }
        return Ok(BatchDeleteResult {
            failed_count: 1,
            deleted_file_ids: Vec::new(),
            trash_failed_file_ids: vec![file_id],
        });
    }
    deleted_file_ids.push(file_id);

    let mut trash_failed_file_ids = Vec::new();
    for component in &component_files {
        if let Some(path) = component.file_path.as_deref() {
            match delete(path) {
                Ok(_) => {
                    if let Some(id) = component.id {
                        deleted_file_ids.push(id);
                    }
                }
                Err(error) => {
                    if !permanently {
                        if let Some(id) = component.id {
                            trash_failed_file_ids.push(id);
                        }
                    }
                    delete_errors.push(format!(
                        "Failed to delete paired media '{}': {}",
                        path, error
                    ));
                }
            }
        }
    }

    if let Err(error) = crate::metadata::files::delete_orphans(
        std::iter::once(Path::new(file_path))
            .chain(component_files.iter()
                .filter(|file| file.id.is_some_and(|id| deleted_file_ids.contains(&id)))
                .filter_map(|file| file.file_path.as_deref().map(Path::new))), permanently,
    ) { delete_errors.push(error); }

    AFile::batch_delete(&deleted_file_ids)
        .map_err(|e| format!("Error while deleting removed files from DB: {}", e))?;

    let protected_aae: Vec<PathBuf> = component_files
        .iter()
        .filter(|file| file.id.is_none_or(|id| !deleted_file_ids.contains(&id)))
        .filter_map(|file| file.file_path.as_deref().map(PathBuf::from))
        .collect();
    let removed_aae_owners = std::iter::once(file_path).chain(
        component_files
            .iter()
            .filter(|file| file.id.is_some_and(|id| deleted_file_ids.contains(&id)))
            .filter_map(|file| file.file_path.as_deref()),
    );
    let aae_failed = delete_unowned_aae(removed_aae_owners, &protected_aae, permanently);
    if aae_failed > 0 {
        delete_errors.push(format!("Failed to delete {} Apple sidecar(s)", aae_failed));
    }

    let failed_count = usize::from(!delete_errors.is_empty());
    for error in delete_errors {
        eprintln!("{}", error);
    }
    Ok(BatchDeleteResult {
        failed_count,
        deleted_file_ids,
        trash_failed_file_ids,
    })
}

/// delete a file from db
#[tauri::command]
pub fn delete_db_file(file_id: i64) -> Result<usize, String> {
    // delete the file from db
    AFile::delete(file_id).map_err(|e| format!("Error while deleting file from DB: {}", e))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchDeleteFile {
    pub file_id: i64,
    pub file_path: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchDeleteResult {
    pub deleted_file_ids: Vec<i64>,
    pub failed_count: usize,
    pub trash_failed_file_ids: Vec<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RawPairDeleteScope {
    Both,
    Raw,
    Companion,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDeleteSelection {
    library_id: String,
    scope: RawPairDeleteScope,
    companions: Vec<Option<BatchDeleteFile>>,
}

#[tauri::command]
pub async fn batch_delete_files(
    files: Vec<BatchDeleteFile>,
    permanently: bool,
    group_raw_pairs: bool,
    selection: Option<FileDeleteSelection>,
) -> Result<BatchDeleteResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(selection) = selection {
            return with_current_library(&selection.library_id, || {
                delete_selected_files(files, permanently, &selection, group_raw_pairs)
            });
        }
        delete_files_grouped(files, permanently, group_raw_pairs)
    })
        .await
        .map_err(|e| format!("Failed to run batch delete: {}", e))?
}

fn delete_selected_files(
    files: Vec<BatchDeleteFile>,
    permanently: bool,
    selection: &FileDeleteSelection,
    group_raw_pairs: bool,
) -> Result<BatchDeleteResult, String> {
    if files.len() != selection.companions.len() {
        return Err("RAW pair selection changed".into());
    }
    let ids = files.iter().map(|file| file.file_id)
        .chain(selection.companions.iter().flatten().map(|file| file.file_id))
        .collect::<Vec<_>>();
    if ids.iter().copied().collect::<HashSet<_>>().len() != ids.len() {
        return Err("RAW pair selection changed".into());
    }
    let catalog = AFile::get_files_by_ids(&ids)?.into_iter()
        .filter_map(|file| Some((file.id?, file)))
        .collect::<HashMap<_, _>>();
    delete_selected_file_targets(files, permanently, selection, &catalog, group_raw_pairs)
}

fn has_other_media_owner(sidecar: &Path) -> bool {
    let Some(parent) = sidecar.parent() else { return false };
    let Some(stem) = sidecar.file_stem().and_then(|value| value.to_str()) else { return false };
    let Ok(entries) = fs::read_dir(parent) else { return false };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            continue;
        }
        if path.extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case("aae") || extension.eq_ignore_ascii_case("xmp")
        }) {
            continue;
        }
        let name_matches = path.file_name().and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case(stem));
        let stem_matches = path.file_stem().and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case(stem));
        if name_matches || stem_matches {
            return true;
        }
    }
    parent.to_str().is_some_and(|folder| {
        AFile::has_other_media_owner(folder, stem).unwrap_or(true)
    })
}

fn delete_unowned_aae<'a>(
    removed: impl IntoIterator<Item = &'a str>,
    protected: &[PathBuf],
    permanently: bool,
) -> usize {
    let protected: HashSet<_> = protected.iter().filter_map(|path| path.to_str())
        .flat_map(apple_aae_sidecar_paths).collect();
    let delete = if permanently { t_utils::delete_file_permanently } else { t_utils::trash_path };
    let mut seen = HashSet::new();
    let mut failed = 0;
    for sidecar in removed.into_iter().flat_map(apple_aae_sidecar_paths) {
        let Some(path) = sidecar.to_str() else { continue };
        if protected.contains(&sidecar) || !seen.insert(path.to_ascii_lowercase())
            || has_other_media_owner(&sidecar)
        {
            continue;
        }
        if let Err(error) = delete(path) {
            failed += 1;
            eprintln!("Failed to delete Apple sidecar: {error}");
        }
    }
    failed
}

fn delete_selected_file_targets(
    files: Vec<BatchDeleteFile>,
    permanently: bool,
    selection: &FileDeleteSelection,
    catalog: &HashMap<i64, AFile>,
    group_raw_pairs: bool,
) -> Result<BatchDeleteResult, String> {
    let _xmp_activity = crate::metadata::files::SidecarLease::mutation()?;
    let mut targets = Vec::new();
    let mut owners = Vec::new();
    let mut raw_pairs = Vec::new();
    let mut protected_media = Vec::new();
    for (file, paired_file) in files.into_iter().zip(&selection.companions) {
        let Some(primary) = catalog.get(&file.file_id) else {
            return Err("File deletion selection changed".into());
        };
        if primary.file_path.as_deref() != Some(file.file_path.as_str()) {
            return Err("File deletion selection changed".into());
        }
        let primary_id = file.file_id;
        let primary_path = file.file_path.clone();
        owners.push((primary_id, primary_path.clone()));
        let Some(companion) = paired_file else {
            let has_active_companion = primary.live_photo_video_id.is_some()
                && (primary.media_subtype.as_deref() == Some("live_photo")
                    || (group_raw_pairs && primary.media_subtype.as_deref() == Some("raw_jpeg_pair")));
            if has_active_companion {
                return Err("File deletion selection changed".into());
            }
            targets.push(file);
            continue;
        };
        let raw_pair = primary.media_subtype.as_deref() == Some("raw_jpeg_pair");
        let Some(related) = catalog.get(&companion.file_id) else {
            return Err("File deletion selection changed".into());
        };
        if primary.live_photo_video_id != Some(companion.file_id)
            || !(if raw_pair { group_raw_pairs } else { primary.media_subtype.as_deref() == Some("live_photo") })
            || related.file_path.as_deref() != Some(companion.file_path.as_str())
            || (raw_pair && related.media_subtype.as_deref() == Some("live_photo"))
        {
            return Err("File deletion selection changed".into());
        }
        owners.push((companion.file_id, companion.file_path.clone()));
        if !raw_pair || !matches!(selection.scope, RawPairDeleteScope::Companion) {
            targets.push(file);
        }
        if !raw_pair || !matches!(selection.scope, RawPairDeleteScope::Raw) {
            targets.push(BatchDeleteFile { file_id: companion.file_id, file_path: companion.file_path.clone() });
        }
        if raw_pair {
            raw_pairs.push((primary_id, companion.file_id));
            match selection.scope {
                RawPairDeleteScope::Raw => protected_media.push(PathBuf::from(&companion.file_path)),
                RawPairDeleteScope::Companion => protected_media.push(PathBuf::from(primary_path)),
                RawPairDeleteScope::Both => {}
            }
        }
    }

    let target_ids: HashSet<i64> = targets.iter().map(|target| target.file_id).collect();
    for (primary_id, primary_path, companion_id) in AFile::primary_files_for_companions(
        &target_ids.iter().copied().collect::<Vec<_>>(),
    )? {
        if !target_ids.contains(&primary_id) {
            protected_media.push(PathBuf::from(primary_path));
            raw_pairs.push((primary_id, companion_id));
        }
    }
    let mut result = delete_resolved_files(
        targets, permanently, false, Some(HashMap::new()), false,
    )?;
    let deleted = result.deleted_file_ids.iter().copied().collect::<HashSet<_>>();
    let mut retained = protected_media;
    let mut removed = Vec::new();
    for (id, path) in &owners {
        if deleted.contains(id) {
            removed.push(path.as_str());
        } else {
            retained.push(PathBuf::from(path));
        }
    }
    if let Err(error) = crate::metadata::files::delete_orphans_protected(
        removed.iter().copied().map(Path::new), &retained, permanently,
    ) {
        result.failed_count += 1;
        eprintln!("Failed to delete XMP sidecars: {error}");
    }
    for (raw_id, companion_id) in raw_pairs {
        if deleted.contains(&companion_id) && !deleted.contains(&raw_id) {
            if let Err(error) = AThumb::delete(raw_id) {
                eprintln!("Failed to invalidate RAW thumbnail: {error}");
            }
        }
    }
    result.failed_count += delete_unowned_aae(removed, &retained, permanently);
    if group_raw_pairs && !deleted.is_empty() {
        let folder_ids: HashSet<i64> = deleted
            .iter()
            .filter_map(|id| catalog.get(id).map(|file| file.folder_id))
            .collect();
        for folder_id in folder_ids {
            let _ = t_utils::reconcile_raw_pairs_in_folder(folder_id, true);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod raw_pair_delete_tests {
    use super::*;

    #[test]
    fn raw_pair_scope_only_removes_selected_files_and_orphaned_sidecars() {
        for (scope, expected) in [
            (RawPairDeleteScope::Raw, &[1, 3][..]),
            (RawPairDeleteScope::Companion, &[2, 3][..]),
            (RawPairDeleteScope::Both, &[1, 2, 3][..]),
        ] {
            assert_pair_deletion(scope, expected);
        }
    }

    fn assert_pair_deletion(scope: RawPairDeleteScope, expected: &[i64]) {
        struct TestLibrary(std::path::PathBuf);
        impl Drop for TestLibrary {
            fn drop(&mut self) {
                crate::t_sqlite::TEST_DB_PATH.with(|path| path.replace(None));
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let library = TestLibrary(std::env::temp_dir().join(format!("lap-raw-pair-delete-{unique}")));
        std::fs::create_dir(&library.0).unwrap();
        let write = |name: &str| {
            let path = library.0.join(name);
            std::fs::write(&path, b"fixture").unwrap();
            path.to_str().unwrap().to_owned()
        };
        crate::t_sqlite::TEST_DB_PATH.with(|path| path.replace(Some(library.0.join("catalog.db").to_str().unwrap().into())));
        let conn = crate::t_sqlite::open_conn().unwrap();
        conn.execute_batch(
            "CREATE TABLE afolders(id INTEGER PRIMARY KEY, path TEXT);
             INSERT INTO afolders VALUES(1,'/fixtures');
             CREATE TABLE afiles(id INTEGER PRIMARY KEY, name TEXT, folder_id INTEGER, media_subtype TEXT, live_photo_video_id INTEGER);
             CREATE TABLE athumbs(file_id INTEGER PRIMARY KEY);
             INSERT INTO afiles VALUES(1,'image.nef',1,'raw_jpeg_pair',2),(2,'image.jpg',1,NULL,NULL),(3,'single.jpg',1,NULL,NULL);",
        ).unwrap();
        let raw = write("image.nef");
        let companion = write("image.jpg");
        let single = write("single.jpg");
        let single_xmp = write("single.xmp");
        let single_aae = write("single.aae");
        let xmp = write("image.xmp");
        let aae = write("image.aae");
        let catalog = HashMap::from([
            (1, AFile {
                media_subtype: Some("raw_jpeg_pair".into()),
                live_photo_video_id: Some(2),
                file_path: Some(raw.clone()),
                ..Default::default()
            }),
            (2, AFile { file_path: Some(companion.clone()), ..Default::default() }),
            (3, AFile { file_path: Some(single.clone()), ..Default::default() }),
        ]);
        let result = delete_selected_file_targets(
            vec![
                BatchDeleteFile { file_id: 1, file_path: raw.clone() },
                BatchDeleteFile { file_id: 3, file_path: single.clone() },
            ],
            true,
            &FileDeleteSelection {
                library_id: String::new(),
                scope,
                companions: vec![Some(BatchDeleteFile { file_id: 2, file_path: companion.clone() }), None],
            },
            &catalog,
            true,
        ).unwrap();
        assert_eq!(result.failed_count, 0);
        assert_eq!(result.deleted_file_ids, expected);
        assert_eq!(Path::new(&raw).is_file(), !expected.contains(&1));
        assert_eq!(Path::new(&companion).is_file(), !expected.contains(&2));
        assert!(!Path::new(&single).exists());
        assert!(!Path::new(&single_xmp).exists());
        assert!(!Path::new(&single_aae).exists());
        for path in [xmp, aae] {
            assert_eq!(Path::new(&path).is_file(), expected.len() == 2, "{path}");
        }
        let remaining: Vec<(i64, Option<String>, Option<i64>)> = conn.prepare(
            "SELECT id, media_subtype, live_photo_video_id FROM afiles ORDER BY id",
        ).unwrap().query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap()
            .collect::<Result<_, _>>().unwrap();
        assert_eq!(remaining, (1..=2).filter(|id| !expected.contains(id))
            .map(|id| (id, None, None)).collect::<Vec<_>>());
    }


    #[test]
    fn shared_aae_is_kept_for_an_unselected_cloud_only_owner() {
        struct TestLibrary(std::path::PathBuf);
        impl Drop for TestLibrary {
            fn drop(&mut self) {
                crate::t_sqlite::TEST_DB_PATH.with(|path| path.replace(None));
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let library = TestLibrary(std::env::temp_dir().join(format!("lap-aae-owner-{unique}")));
        std::fs::create_dir(&library.0).unwrap();
        let write = |name: &str| {
            let path = library.0.join(name);
            std::fs::write(&path, b"fixture").unwrap();
            path.to_str().unwrap().to_owned()
        };
        crate::t_sqlite::TEST_DB_PATH.with(|path| path.replace(Some(library.0.join("catalog.db").to_str().unwrap().into())));
        let conn = crate::t_sqlite::open_conn().unwrap();
        conn.execute_batch(
            "CREATE TABLE afolders(id INTEGER PRIMARY KEY, path TEXT);
             INSERT INTO afolders VALUES(1,'/fixtures');
             CREATE TABLE afiles(id INTEGER PRIMARY KEY, name TEXT, folder_id INTEGER, media_subtype TEXT, live_photo_video_id INTEGER);
             CREATE TABLE athumbs(file_id INTEGER PRIMARY KEY);
             INSERT INTO afiles VALUES(1,'image.nef',1,'raw_jpeg_pair',2),(2,'image.jpg',1,NULL,NULL),(4,'image.heic',1,NULL,NULL);",
        ).unwrap();
        conn.execute("UPDATE afolders SET path=?1", [library.0.to_str().unwrap()]).unwrap();
        let raw = write("image.nef");
        let companion = write("image.jpg");
        // The HEIC row is intentionally cloud-only: no file exists on disk.
        let _other = library.0.join("image.heic");
        let aae = write("image.aae");
        let catalog = HashMap::from([
            (1, AFile { media_subtype: Some("raw_jpeg_pair".into()), live_photo_video_id: Some(2), file_path: Some(raw.clone()), ..Default::default() }),
            (2, AFile { file_path: Some(companion.clone()), ..Default::default() }),
        ]);
        let result = delete_selected_file_targets(
            vec![BatchDeleteFile { file_id: 1, file_path: raw }],
            true,
            &FileDeleteSelection {
                library_id: String::new(),
                scope: RawPairDeleteScope::Both,
                companions: vec![Some(BatchDeleteFile { file_id: 2, file_path: companion })],
            },
            &catalog,
            true,
        ).unwrap();
        assert_eq!(result.deleted_file_ids, vec![1, 2]);
        assert!(Path::new(&aae).is_file());
    }
}

/// Delete files together with their Live Photo and Apple sidecar components.
/// Kept synchronous so other backend workflows can share the same semantics.
pub(crate) fn delete_files_grouped(
    files: Vec<BatchDeleteFile>,
    permanently: bool,
    group_raw_pairs: bool,
) -> Result<BatchDeleteResult, String> {
    verify_batch_file_delete_targets(&files)?;
    delete_files_with_components(files, permanently, group_raw_pairs, None)
}

/// Confirm an IPC deletion target still belongs to the given file record before
/// moving or removing anything named by the caller.
fn verify_file_delete_target(file_id: i64, file_path: &str) -> Result<(), String> {
    let file = AFile::get_file_info(file_id)?
        .ok_or_else(|| format!("File {file_id} no longer exists"))?;
    if file.file_path.as_deref() != Some(file_path) {
        return Err("File deletion target does not match the file record".into());
    }
    Ok(())
}

fn verify_batch_file_delete_targets(files: &[BatchDeleteFile]) -> Result<(), String> {
    let ids = files.iter().map(|file| file.file_id).collect::<Vec<_>>();
    let catalog = AFile::get_files_by_ids(&ids)?
        .into_iter()
        .filter_map(|file| Some((file.id?, file)))
        .collect::<HashMap<_, _>>();
    for file in files {
        let record = catalog
            .get(&file.file_id)
            .ok_or_else(|| format!("File {} no longer exists", file.file_id))?;
        if record.file_path.as_deref() != Some(file.file_path.as_str()) {
            return Err("File deletion target does not match the file record".into());
        }
    }
    Ok(())
}

pub(crate) fn delete_files_with_components(
    files: Vec<BatchDeleteFile>,
    permanently: bool,
    group_raw_pairs: bool,
    resolved_components: Option<HashMap<i64, Vec<(i64, String)>>>,
) -> Result<BatchDeleteResult, String> {
    delete_resolved_files(files, permanently, group_raw_pairs, resolved_components, true)
}

fn delete_resolved_files(
    files: Vec<BatchDeleteFile>,
    permanently: bool,
    group_raw_pairs: bool,
    mut resolved_components: Option<HashMap<i64, Vec<(i64, String)>>>,
    cleanup_sidecars: bool,
) -> Result<BatchDeleteResult, String> {
    let _xmp_activity = crate::metadata::files::SidecarLease::mutation()?;
    struct DeleteGroup {
        primary_id: i64,
        primary_path: String,
        components: Vec<(i64, String)>,
    }

    // Resolve and preflight the same targets before changing disk or catalog entries.
    let mut delete_groups = Vec::with_capacity(files.len());
    let mut seen_ids = HashSet::new();
    for file in &files {
        if !seen_ids.insert(file.file_id) {
            continue;
        }
        if !t_utils::file_accessible(&file.file_path) {
            return Err(format!("original_unavailable: {}", file.file_path));
        }
        let components = if let Some(resolved) = &mut resolved_components {
            resolved.remove(&file.file_id).unwrap_or_default()
        } else {
            AFile::grouped_component_files(file.file_id, group_raw_pairs)?
                .into_iter()
                .filter_map(|component| Some((component.id?, component.file_path?)))
                .collect()
        };
        let mut component_targets = Vec::new();
        for (id, path) in components {
            if !t_utils::file_accessible(&path) {
                return Err(format!("original_unavailable: {}", path));
            }
            if seen_ids.insert(id) {
                component_targets.push((id, path));
            }
        }
        delete_groups.push(DeleteGroup {
            primary_id: file.file_id,
            primary_path: file.file_path.clone(),
            components: component_targets,
        });
    }

    let mut deleted_file_ids = Vec::new();
    let mut failed_count = 0usize;
    let mut trash_failed_file_ids = Vec::new();
    for group in &delete_groups {
        let result = if permanently {
            t_utils::delete_file_permanently(&group.primary_path)
        } else {
            t_utils::trash_path(&group.primary_path)
        };
        if result.is_err() {
            failed_count += 1;
            if !permanently {
                trash_failed_file_ids.push(group.primary_id);
            }
            continue;
        }
        deleted_file_ids.push(group.primary_id);
        let mut group_failed = false;

        for (file_id, file_path) in &group.components {
            let result = if permanently {
                t_utils::delete_file_permanently(file_path)
            } else {
                t_utils::trash_path(file_path)
            };
            if result.is_ok() {
                deleted_file_ids.push(*file_id);
            } else {
                group_failed = true;
                if !permanently {
                    trash_failed_file_ids.push(*file_id);
                }
                eprintln!("Failed to delete paired file: {}", file_path);
            }
        }

        if group_failed {
            failed_count += 1;
        }
    }

    if cleanup_sidecars {
        if let Err(error) = crate::metadata::files::delete_orphans(
            delete_groups.iter().flat_map(|group| std::iter::once(Path::new(&group.primary_path))
                .chain(group.components.iter().map(|(_, path)| Path::new(path)))),
            permanently,
        ) { failed_count += 1; eprintln!("Failed to delete XMP sidecars: {error}"); }
    }

    AFile::batch_delete(&deleted_file_ids)
        .map_err(|e| format!("Error while deleting files from DB: {}", e))?;
    if cleanup_sidecars {
        let deleted_ids: HashSet<_> = deleted_file_ids.iter().copied().collect();
        let removed = delete_groups.iter()
            .flat_map(|group| std::iter::once((group.primary_id, &group.primary_path))
                .chain(group.components.iter().map(|(id, path)| (*id, path))))
            .filter_map(|(id, path)| deleted_ids.contains(&id).then_some(path.as_str()));
        failed_count += delete_unowned_aae(removed, &[], permanently);
    }
    Ok(BatchDeleteResult {
        failed_count,
        deleted_file_ids,
        trash_failed_file_ids,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureMetadataChanges {
    pub date_mode: Option<String>,
    pub taken_date: Option<i64>,
    pub date_offset_secs: Option<i64>,
    pub gps_mode: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub altitude: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct CaptureMetadataItem {
    pub id: i64,
    pub e_date_time: Option<String>,
    pub taken_date: Option<i64>,
    pub gps_latitude: Option<f64>,
    pub gps_longitude: Option<f64>,
    pub gps_altitude: Option<f64>,
    pub geo_name: Option<String>,
    pub geo_admin1: Option<String>,
    pub geo_admin2: Option<String>,
    pub geo_cc: Option<String>,
}

fn validate_gps_coordinates(lat: f64, lon: f64) -> Result<(), String> {
    if !lat.is_finite() || !(-90.0..=90.0).contains(&lat) {
        return Err("Latitude must be between -90 and 90".into());
    }
    if !lon.is_finite() || !(-180.0..=180.0).contains(&lon) {
        return Err("Longitude must be between -180 and 180".into());
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct GeoLocationPreview {
    pub geo_name: Option<String>,
    pub geo_admin1: Option<String>,
    pub geo_admin2: Option<String>,
    pub geo_cc: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct GeoLocationSearchResult {
    pub latitude: f64,
    pub longitude: f64,
    pub geo_name: String,
    pub geo_admin1: String,
    pub geo_admin2: String,
    pub geo_cc: String,
}

#[tauri::command]
pub fn preview_geo_location(latitude: f64, longitude: f64) -> Result<GeoLocationPreview, String> {
    validate_gps_coordinates(latitude, longitude)?;
    let (geo_name, geo_admin1, geo_admin2, geo_cc) =
        crate::t_sqlite::AFile::geocode(Some(latitude), Some(longitude));
    Ok(GeoLocationPreview {
        geo_name,
        geo_admin1,
        geo_admin2,
        geo_cc,
    })
}

#[tauri::command]
pub async fn get_geo_i18n(locale: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || t_utils::load_geo_i18n_json(&locale))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn search_geo_locations(
    query: String,
    limit: Option<usize>,
    locale: Option<String>,
) -> Result<Vec<GeoLocationSearchResult>, String> {
    let cap = limit.unwrap_or(12).clamp(1, 30);
    tauri::async_runtime::spawn_blocking(move || {
        t_utils::GEOCODER
            .search_by_name_localized(&query, cap, locale.as_deref())
            .into_iter()
            .map(|r| GeoLocationSearchResult {
                latitude: r.lat,
                longitude: r.lon,
                geo_name: r.name.to_string(),
                geo_admin1: r.admin1.to_string(),
                geo_admin2: r.admin2.to_string(),
                geo_cc: r.cc.to_string(),
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

fn format_capture_timestamp(ts: i64, max_year: i32) -> Result<String, String> {
    use chrono::Datelike;
    let dt = chrono::DateTime::from_timestamp(ts, 0)
        .ok_or("Invalid capture timestamp")?
        .with_timezone(&chrono::Local);
    let year = dt.year();
    if !(1900..=max_year).contains(&year) {
        return Err(format!("Capture year must be between 1900 and {max_year}"));
    }
    Ok(dt.format("%Y:%m:%d %H:%M:%S").to_string())
}

#[tauri::command]
pub async fn preview_native_capture(
    library_id: String,
    file_id: i64,
) -> Result<CaptureMetadataItem, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || {
            let conn = crate::t_sqlite::open_conn()?;
            let (folder, name): (String, String) = conn
                .query_row(
                    "SELECT f.path, a.name FROM afiles a JOIN afolders f ON f.id = a.folder_id WHERE a.id = ?1",
                    [file_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(|_| format!("File {file_id} no longer exists"))?;
            let file_path = t_utils::get_file_path(&folder, &name);
            let meta = std::fs::metadata(&file_path)
                .map_err(|_| format!("Original file is not available locally: {name}"))?;
            if !meta.is_file() || t_utils::is_cloud_only(&meta) {
                return Err(format!("Original file is not available locally: {name}"));
            }
            let native = crate::metadata::xmp::try_read_native_capture(&file_path, true, true)?;
            let (e_date_time, taken_date) = native.date.unwrap_or((None, None));
            let (gps_latitude, gps_longitude, gps_altitude) = native.gps.unwrap_or((None, None, None));
            let (geo_name, geo_admin1, geo_admin2, geo_cc) =
                crate::t_sqlite::AFile::geocode(gps_latitude, gps_longitude);
            Ok(CaptureMetadataItem {
                id: file_id,
                e_date_time,
                taken_date,
                gps_latitude,
                gps_longitude,
                gps_altitude,
                geo_name,
                geo_admin1,
                geo_admin2,
                geo_cc,
            })
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn edit_capture_metadata(
    library_id: String,
    file_ids: Vec<i64>,
    changes: CaptureMetadataChanges,
) -> Result<Vec<CaptureMetadataItem>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        edit_capture_metadata_sync(library_id, file_ids, changes)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn edit_capture_metadata_sync(
    library_id: String,
    file_ids: Vec<i64>,
    changes: CaptureMetadataChanges,
) -> Result<Vec<CaptureMetadataItem>, String> {
    if file_ids.is_empty() {
        return Ok(Vec::new());
    }
    with_current_library(&library_id, || {
        let mut conn = crate::t_sqlite::open_conn()?;
        apply_capture_metadata_changes(&mut conn, &file_ids, &changes)
    })
}

fn apply_capture_metadata_changes(
    conn: &mut rusqlite::Connection,
    file_ids: &[i64],
    changes: &CaptureMetadataChanges,
) -> Result<Vec<CaptureMetadataItem>, String> {
    use chrono::Datelike;
    if file_ids.is_empty() {
        return Ok(Vec::new());
    }
    let max_year = chrono::Local::now().year();
    let mut dirty_mask = 0;
    let mut reset_date = false;
    let mut reset_gps = false;
    if let Some(mode) = changes.date_mode.as_deref() {
        match mode {
            "set" => {
                let ts = changes.taken_date.ok_or("Missing capture timestamp")?;
                format_capture_timestamp(ts, max_year)?;
            }
            "clear" => {}
            "shift" => {
                changes.date_offset_secs.ok_or("Missing date shift offset")?;
            }
            "reset" => {
                reset_date = true;
            }
            other => return Err(format!("Invalid date mode: {other}")),
        }
        dirty_mask |= crate::metadata::schema::CAPTURE_DATE_BIT;
    }
    let resolved_geo = match changes.gps_mode.as_deref() {
        Some("set") => {
            let lat = changes.latitude.ok_or("Missing latitude")?;
            let lon = changes.longitude.ok_or("Missing longitude")?;
            validate_gps_coordinates(lat, lon)?;
            if let Some(alt) = changes.altitude
                && !alt.is_finite()
            {
                return Err("Invalid altitude".into());
            }
            dirty_mask |= crate::metadata::schema::GPS_BIT;
            Some((lat, lon, changes.altitude, crate::t_sqlite::AFile::geocode(Some(lat), Some(lon))))
        }
        Some("clear") => {
            dirty_mask |= crate::metadata::schema::GPS_BIT;
            None
        }
        Some("reset") => {
            reset_gps = true;
            dirty_mask |= crate::metadata::schema::GPS_BIT;
            None
        }
        Some(other) => return Err(format!("Invalid GPS mode: {other}")),
        None => None,
    };

    // Read native capture metadata from disk before starting the SQLite write transaction.
    let mut native_captures = std::collections::HashMap::new();
    if reset_date || reset_gps {
        let mut stmt = conn
            .prepare("SELECT f.path, a.name FROM afiles a JOIN afolders f ON f.id = a.folder_id WHERE a.id = ?1")
            .map_err(|e| e.to_string())?;
        for &id in file_ids {
            let (folder, name): (String, String) = stmt
                .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|_| format!("File {id} no longer exists"))?;
            let file_path = t_utils::get_file_path(&folder, &name);
            let meta = std::fs::metadata(&file_path)
                .map_err(|_| format!("Original file is not available locally: {name}"))?;
            if !meta.is_file() || t_utils::is_cloud_only(&meta) {
                return Err(format!("Original file is not available locally: {name}"));
            }
            let native = crate::metadata::xmp::try_read_native_capture(&file_path, reset_gps, reset_date)
                .map_err(|e| format!("{name}: {e}"))?;
            native_captures.insert(id, native);
        }
    }

    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let file_id_set: std::collections::HashSet<i64> = file_ids.iter().copied().collect();
    let mut results = Vec::with_capacity(file_ids.len());

    for &id in file_ids {
            let native_capture = native_captures.get(&id);

            if let Some(mode) = changes.date_mode.as_deref() {
                let (e_date_time, taken_date): (Option<String>, Option<i64>) = match mode {
                    "set" => {
                        let ts = changes.taken_date.unwrap();
                        let display = format_capture_timestamp(ts, max_year)?;
                        (Some(display), Some(ts))
                    }
                    "clear" => {
                        let fallback: Option<i64> = tx
                            .query_row(
                                "SELECT COALESCE(modified_at, created_at) FROM afiles WHERE id = ?1",
                                [id],
                                |r| r.get(0),
                            )
                            .map_err(|_| format!("File {id} no longer exists"))?;
                        (None, fallback)
                    }
                    "shift" => {
                        let offset = changes.date_offset_secs.unwrap();
                        let current: Option<i64> = tx
                            .query_row(
                                "SELECT COALESCE(taken_date, modified_at, created_at) FROM afiles WHERE id = ?1",
                                [id],
                                |r| r.get(0),
                            )
                            .map_err(|_| format!("File {id} no longer exists"))?;
                        let shifted = current
                            .ok_or_else(|| format!("File {id} has no base timestamp to shift"))?
                            .checked_add(offset)
                            .ok_or("Shifted timestamp is out of range")?;
                        let display = format_capture_timestamp(shifted, max_year)?;
                        (Some(display), Some(shifted))
                    }
                    "reset" => {
                        let (display, native_ts) = native_capture
                            .as_ref()
                            .and_then(|c| c.date.clone())
                            .unwrap_or((None, None));
                        let taken = match native_ts {
                            Some(ts) => Some(ts),
                            None => tx
                                .query_row(
                                    "SELECT COALESCE(modified_at, created_at) FROM afiles WHERE id = ?1",
                                    [id],
                                    |r| r.get(0),
                                )
                                .map_err(|_| format!("File {id} no longer exists"))?,
                        };
                        (display, taken)
                    }
                    _ => unreachable!(),
                };
                if tx.execute(
                    "UPDATE afiles SET e_date_time = ?1, taken_date = ?2 WHERE id = ?3",
                    rusqlite::params![e_date_time, taken_date, id],
                ).map_err(|e| e.to_string())? != 1 {
                    return Err(format!("File {id} no longer exists"));
                }
            }

            if let Some(mode) = changes.gps_mode.as_deref() {
                let updated = match mode {
                    "set" => {
                        let (lat, lon, alt, (name, admin1, admin2, cc)) = resolved_geo.as_ref().unwrap();
                        tx.execute(
                            "UPDATE afiles SET gps_latitude = ?1, gps_longitude = ?2, gps_altitude = ?3,
                             geo_name = ?4, geo_admin1 = ?5, geo_admin2 = ?6, geo_cc = ?7 WHERE id = ?8",
                            rusqlite::params![lat, lon, alt, name, admin1, admin2, cc, id],
                        ).map_err(|e| e.to_string())?
                    }
                    "clear" => {
                        tx.execute(
                            "UPDATE afiles SET gps_latitude = NULL, gps_longitude = NULL, gps_altitude = NULL,
                             geo_name = NULL, geo_admin1 = NULL, geo_admin2 = NULL, geo_cc = NULL WHERE id = ?1",
                            [id],
                        ).map_err(|e| e.to_string())?
                    }
                    "reset" => {
                        let (lat, lon, alt) = native_capture
                            .as_ref()
                            .and_then(|c| c.gps)
                            .unwrap_or((None, None, None));
                        let (name, admin1, admin2, cc) = crate::t_sqlite::AFile::geocode(lat, lon);
                        tx.execute(
                            "UPDATE afiles SET gps_latitude = ?1, gps_longitude = ?2, gps_altitude = ?3,
                             geo_name = ?4, geo_admin1 = ?5, geo_admin2 = ?6, geo_cc = ?7 WHERE id = ?8",
                            rusqlite::params![lat, lon, alt, name, admin1, admin2, cc, id],
                        ).map_err(|e| e.to_string())?
                    }
                    _ => unreachable!(),
                };
                if updated != 1 {
                    return Err(format!("File {id} no longer exists"));
                }
            }

            // Keep local-edit protection set on reset as well so an older XMP sidecar
            // cannot overwrite the restored native value when auto-writeback is off.
            if dirty_mask != 0 {
                tx.execute(
                    "INSERT INTO axmp_imports(file_id, dirty) VALUES(?1, ?2)
                     ON CONFLICT(file_id) DO UPDATE SET dirty = dirty | excluded.dirty",
                    rusqlite::params![id, dirty_mask],
                ).map_err(|e| e.to_string())?;
            }

            let (row, companion_id): (CaptureMetadataItem, Option<i64>) = tx.query_row(
                "SELECT id, e_date_time, taken_date, gps_latitude, gps_longitude, gps_altitude,
                 geo_name, geo_admin1, geo_admin2, geo_cc, live_photo_video_id FROM afiles WHERE id = ?1",
                [id],
                |r| Ok((CaptureMetadataItem {
                    id: r.get(0)?,
                    e_date_time: r.get(1)?,
                    taken_date: r.get(2)?,
                    gps_latitude: r.get(3)?,
                    gps_longitude: r.get(4)?,
                    gps_altitude: r.get(5)?,
                    geo_name: r.get(6)?,
                    geo_admin1: r.get(7)?,
                    geo_admin2: r.get(8)?,
                    geo_cc: r.get(9)?,
                }, r.get(10)?)),
            ).map_err(|_| format!("File {id} no longer exists"))?;

            // Keep grouped RAW+JPEG / Live Photo companion row in sync with the primary
            // without enqueuing spurious companion sidecars (e.g., .MOV.xmp).
            if let Some(comp_id) = companion_id
                && !file_id_set.contains(&comp_id)
            {
                let paused = tx
                    .execute("UPDATE axmp_sync_control SET paused = paused + 1", [])
                    .is_ok();
                let mirror_res: Result<(), String> = (|| {
                    if changes.date_mode.is_some() {
                        tx.execute(
                            "UPDATE afiles SET e_date_time = ?1, taken_date = ?2 WHERE id = ?3",
                            rusqlite::params![row.e_date_time, row.taken_date, comp_id],
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    if changes.gps_mode.is_some() {
                        tx.execute(
                            "UPDATE afiles SET gps_latitude = ?1, gps_longitude = ?2, gps_altitude = ?3,
                             geo_name = ?4, geo_admin1 = ?5, geo_admin2 = ?6, geo_cc = ?7 WHERE id = ?8",
                            rusqlite::params![
                                row.gps_latitude,
                                row.gps_longitude,
                                row.gps_altitude,
                                row.geo_name,
                                row.geo_admin1,
                                row.geo_admin2,
                                row.geo_cc,
                                comp_id
                            ],
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    if dirty_mask != 0 {
                        tx.execute(
                            "INSERT INTO axmp_imports(file_id, dirty) VALUES(?1, ?2)
                             ON CONFLICT(file_id) DO UPDATE SET dirty = dirty | excluded.dirty",
                            rusqlite::params![comp_id, dirty_mask],
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    Ok(())
                })();
                if paused {
                    let _ = tx.execute("UPDATE axmp_sync_control SET paused = paused - 1", []);
                }
                mirror_res?;
            }

            results.push(row);
        }

    tx.commit().map_err(|e| e.to_string())?;
    Ok(results)
}

#[tauri::command]
pub fn edit_file_metadata(
    library_id: String,
    file_ids: Vec<i64>,
    changes: std::collections::HashMap<String, String>,
) -> Result<(), String> {
    for field in changes.keys() {
        if !matches!(
            field.as_str(),
            "e_title"
                | "e_headline"
                | "comments"
                | "e_artist"
                | "e_copyright"
                | "e_sublocation"
                | "e_city"
                | "e_state"
                | "e_country"
                | "e_country_code"
        ) {
            return Err(format!("Invalid metadata field: {field}"));
        }
    }
    with_current_library(&library_id, || {
        let mut conn = crate::t_sqlite::open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        for (field, value) in &changes {
            let mut stmt = tx.prepare(&format!("UPDATE afiles SET {field} = ?1 WHERE id = ?2"))
                .map_err(|e| e.to_string())?;
            for id in &file_ids {
                if stmt.execute(rusqlite::params![value, id]).map_err(|e| e.to_string())? != 1 {
                    return Err(format!("File {id} no longer exists"));
                }
            }
        }
        let mask = crate::metadata::schema::EDITABLE_XMP_TEXT.iter()
            .filter(|(column, _, _)| changes.contains_key(*column))
            .fold(0, |mask, (_, _, bit)| mask | bit);
        if mask != 0 {
            let mut stmt = tx.prepare("INSERT INTO axmp_imports(file_id, dirty) VALUES(?1, ?2)
                ON CONFLICT(file_id) DO UPDATE SET dirty=dirty | excluded.dirty")
                .map_err(|e| e.to_string())?;
            for id in &file_ids {
                stmt.execute(rusqlite::params![id, mask]).map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    })
}

/// Remove unreferenced thumbnail cache files. When `library_id` is provided,
/// cleans that library's cache; otherwise falls back to the current library.
/// Runs on a blocking thread because it walks the cache directory and issues
/// many small `remove_file` calls — heavy IO must not block the main thread
/// (see project convention: async + spawn_blocking for heavy IO commands).
#[tauri::command]
pub async fn clean_unused_thumbnail_cache(library_id: Option<String>) -> Result<t_sqlite::ThumbnailCacheCleanupResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        AThumb::clean_unused_cache(library_id.as_deref())
    })
    .await
    .map_err(|e| format!("Failed to join clean thumbnail cache task: {}", e))?
}

/// get a file's thumb image, if not exist, create a new one
#[tauri::command]
pub async fn get_file_thumb(
    app_handle: tauri::AppHandle,
    file_id: i64,
    file_path: &str,
    file_type: i64,
    orientation: i32,
    thumbnail_size: u32,
    raw_display_options: RawDisplayOptions,
    force_regenerate: bool,
    thumbnail_seek_percent: Option<u8>,
    album_id: Option<i64>,
) -> Result<Option<AThumb>, String> {
    let file = AFile::get_file_info(file_id)?;
    if let Some(thumb) = file.as_ref().and_then(|file| AThumb::edit_reference(file, raw_display_options)) {
        return Ok(Some(thumb));
    }
    let album_id = match album_id.filter(|id| *id > 0) {
        Some(id) => id,
        None => file
            .and_then(|file| file.album_id)
            .unwrap_or(0),
    };
    if let Some(thumb) = AThumb::get_thumb_if_available(
        file_id,
        file_path,
        force_regenerate,
        t_utils::album_accessible(album_id),
    )
    .map_err(|e| format!("Error while getting thumbnail: {}", e))?
    {
        return Ok(Some(thumb));
    }

    AThumb::schedule_background_generation_for_library(
        app_handle,
        file_id,
        file_path.to_string(),
        file_type,
        orientation,
        thumbnail_size,
        raw_display_options,
        album_id,
        force_regenerate,
        thumbnail_seek_percent,
        None,
    );

    Ok(None)
}

/// get a file's thumb image by id, if not exist, create a new one in background
#[tauri::command]
pub async fn get_file_thumb_by_id(
    app_handle: tauri::AppHandle,
    file_id: i64,
    thumbnail_size: u32,
    raw_display_options: RawDisplayOptions,
    force_regenerate: bool,
) -> Result<Option<AThumb>, String> {
    let Some(file) = AFile::get_file_info(file_id)
        .map_err(|e| format!("Error while getting file info for thumbnail: {}", e))?
    else {
        return Ok(None);
    };

    let Some(file_path) = file.file_path.clone() else {
        return Ok(None);
    };
    if let Some(thumb) = AThumb::edit_reference(&file, raw_display_options) {
        return Ok(Some(thumb));
    }

    let file_type = file.file_type.unwrap_or(0);
    let orientation = file.e_orientation.unwrap_or(1) as i32;

    if let Some(thumb) = AThumb::get_thumb_if_available(
        file_id,
        &file_path,
        force_regenerate,
        file.album_accessible,
    )
    .map_err(|e| format!("Error while getting thumbnail: {}", e))?
    {
        return Ok(Some(thumb));
    }

    AThumb::schedule_background_generation_for_library(
        app_handle,
        file_id,
        file_path,
        file_type,
        orientation,
        thumbnail_size,
        raw_display_options,
        file.album_id.unwrap_or(0),
        force_regenerate,
        None,
        None,
    );

    Ok(None)
}

/// get multiple thumbnails in one IPC call; missing thumbnails are generated in background
#[tauri::command]
pub async fn get_file_thumbs(
    app_handle: tauri::AppHandle,
    files: Vec<ThumbRequest>,
    thumbnail_size: u32,
    raw_display_options: RawDisplayOptions,
    force_regenerate: bool,
    view_id: Option<u64>,
) -> Result<Vec<Option<AThumb>>, String> {
    let library = t_config::current_library_id()?;
    let view_id = view_id.filter(|_| !force_regenerate);
    if let Some(view_id) = view_id {
        AThumb::set_current_thumb_view(view_id);
    }
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library, || {
            let ids: Vec<_> = files
                .iter()
                .map(|f| f.file_id)
                .filter(|id| *id > 0)
                .collect();
            let mut catalog: HashMap<_, _> = AFile::get_files_by_ids(&ids)?
                .into_iter()
                .filter_map(|f| f.id.map(|id| (id, f)))
                .collect();
            let mut cached = AThumb::fetch_many(&ids)?;
            let mut thumbs = Vec::with_capacity(files.len());
            for request in files {
                let Some(file) = catalog.remove(&request.file_id) else {
                    thumbs.push(None);
                    continue;
                };
                if let Some(thumb) = AThumb::edit_reference(&file, raw_display_options) {
                    thumbs.push(Some(thumb));
                    continue;
                }
                let Some(path) = file.file_path.as_deref() else {
                    thumbs.push(None);
                    continue;
                };
                let album_id = file.album_id.unwrap_or(0);
                if !file.album_accessible {
                    thumbs.push(cached.remove(&request.file_id));
                    continue;
                }
                if !force_regenerate
                    && !AThumb::auto_repair_allowed(&file, thumbnail_size, raw_display_options)
                {
                    thumbs.push(cached.remove(&request.file_id));
                    continue;
                }
                if let Some(thumb) = cached.remove(&request.file_id) {
                    if let Some(thumb) = AThumb::resolve_fetched_thumb_if_available(
                        thumb,
                        path,
                        force_regenerate,
                        file.album_accessible,
                    )? {
                        thumbs.push(Some(thumb));
                        continue;
                    }
                }
                if !file.cloud_only {
                    AThumb::schedule_background_generation_for_library(
                        app_handle.clone(),
                        request.file_id,
                        path.to_string(),
                        file.file_type.unwrap_or(0),
                        file.e_orientation.unwrap_or(1) as i32,
                        thumbnail_size,
                        raw_display_options,
                        album_id,
                        force_regenerate,
                        None,
                        view_id,
                    );
                }
                thumbs.push(None);
            }
            Ok(thumbs)
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// get a file's info
#[tauri::command]
pub fn get_file_info(file_id: i64) -> Result<Option<AFile>, String> {
    AFile::get_file_info(file_id).map_err(|e| format!("Error while getting file info: {}", e))
}

/// Detail inspection never writes catalog organization metadata or downloads cloud files.
#[tauri::command]
pub async fn get_file_metadata_details(
    file_id: i64,
    section: String,
    request_id: String,
    force: Option<bool>,
    refresh_key: Option<String>,
) -> Result<crate::metadata::embedded::Details, String> {
    let cancelled = crate::metadata::embedded::begin_detail_request(&request_id)?;
    let _request = crate::metadata::embedded::DetailRequestGuard(request_id);
    if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("Metadata request cancelled".into());
    }
    let file = AFile::get_file_info(file_id)?.ok_or("File not found")?;
    if !file.album_accessible || file.cloud_only {
        return Ok(Default::default());
    }
    let path = file.file_path.ok_or("File has no path")?;
    static READS: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    let _permit = READS
        .get_or_init(|| tokio::sync::Semaphore::new(2))
        .acquire()
        .await
        .map_err(|e| e.to_string())?;
    if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("Metadata request cancelled".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("Metadata request cancelled".into());
        }
        crate::metadata::embedded::read_details(
            std::path::Path::new(&path),
            force.unwrap_or(false),
            &section,
            refresh_key.as_deref(),
            Some(&cancelled),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn cancel_file_metadata_requests(request_ids: Vec<String>) -> Result<(), String> {
    crate::metadata::embedded::cancel_detail_requests(&request_ids)
}

/// Extract the embedded MP4 from an Android Motion Photo into the cache and
/// return its path so the frontend can play it through the normal video
/// pipeline (`prepare_video`). Cached by file size + mtime so an edited file
/// invalidates its extracted copy.
#[tauri::command]
pub fn prepare_motion_photo_video(file_id: i64) -> Result<String, String> {
    let file = AFile::get_file_info(file_id)
        .map_err(|e| format!("Error while looking up file: {}", e))?
        .ok_or_else(|| "File not found in catalog".to_string())?;
    let file_path = file
        .file_path
        .as_deref()
        .filter(|p| !p.is_empty())
        .ok_or_else(|| "File has no cataloged path".to_string())?;
    let stored_offset = file
        .motion_photo_offset
        .filter(|o| *o > 0)
        .ok_or_else(|| "File is not a Motion Photo".to_string())?;
    t_utils::require_local_content(Path::new(file_path)).map_err(|error| error.to_string())?;

    let metadata = fs::metadata(file_path).map_err(|e| format!("Failed to stat file: {}", e))?;
    let mtime_secs = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let library_id = t_config::load_app_config()?.current_library_id;
    let cache_dir = t_config::get_app_cache_dir()?
        .join(library_id)
        .join("motion");
    fs::create_dir_all(&cache_dir).map_err(|e| format!("Failed to create cache dir: {}", e))?;

    let version_prefix = format!("{}-{}-{}-", file_id, metadata.len(), mtime_secs);
    // Fast path: if the stored offset's cache entry already exists, return it
    // without re-detecting (which would read the whole file).
    let stored_cache = cache_dir.join(format!("{}{}.mp4", version_prefix, stored_offset));
    if stored_cache.exists() {
        return Ok(stored_cache.to_string_lossy().into_owned());
    }

    t_utils::require_local_content(Path::new(file_path)).map_err(|error| error.to_string())?;

    // Cache miss: re-evaluate at playback time so files indexed before an
    // improved detector use the authoritative XMP offset without a rescan.
    let offset = crate::t_motion_photo::detect_motion_photo(Path::new(file_path))
        .map(|offset| offset as i64)
        .unwrap_or(stored_offset);
    let offset_u64 = offset as u64;
    // Validate the offset still points at an MP4 box. An edited/replaced file is
    // no longer a motion photo, and extracting from a stale offset would produce
    // a bogus video.
    if offset_u64 >= metadata.len()
        || !crate::t_motion_photo::is_mp4_at_offset(Path::new(file_path), offset_u64)
    {
        return Err("File is not a Motion Photo".to_string());
    }
    if offset != stored_offset {
        AFile::update_column(file_id, "motion_photo_offset", &offset)
            .map_err(|e| format!("Failed to update Motion Photo offset: {}", e))?;
    }

    let cache_path = cache_dir.join(format!("{}{}.mp4", version_prefix, offset));
    if cache_path.exists() {
        return Ok(cache_path.to_string_lossy().into_owned());
    }
    extract_embedded_mp4(file_path, offset_u64, &cache_path)?;
    evict_stale_motion_videos(&cache_dir, file_id, &cache_path);
    Ok(cache_path.to_string_lossy().into_owned())
}

/// Drop cache entries superseded by `keep` (an updated offset or an earlier
/// version of the same file) so the cache does not grow unbounded.
fn evict_stale_motion_videos(cache_dir: &Path, file_id: i64, keep: &Path) {
    let file_prefix = format!("{}-", file_id);
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let stale = path != keep
            && path.file_name().is_some_and(|n| {
                let n = n.to_string_lossy();
                // Never touch in-progress `.part` temp files of concurrent
                // extractions.
                n.starts_with(&file_prefix) && n.ends_with(".mp4")
            });
        if stale {
            let _ = fs::remove_file(path);
        }
    }
}

fn extract_embedded_mp4(source: &str, offset: u64, dest: &Path) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom, Write};
    t_utils::require_local_content(Path::new(source)).map_err(|error| error.to_string())?;
    let mut src = fs::File::open(source).map_err(|e| format!("Failed to open source: {}", e))?;
    src.seek(SeekFrom::Start(offset))
        .map_err(|e| format!("Failed to seek to video offset: {}", e))?;
    let temp_path = dest.with_extension(format!("mp4-{}.part", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut dst = fs::File::create(&temp_path)
            .map_err(|e| format!("Failed to create cache file: {}", e))?;
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            let n = src.read(&mut buf).map_err(|e| format!("Failed to read source: {}", e))?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n])
                .map_err(|e| format!("Failed to write cache file: {}", e))?;
        }
        dst.sync_all()
            .map_err(|e| format!("Failed to finalize cache file: {}", e))?;
        match fs::rename(&temp_path, dest) {
            Ok(()) => Ok(()),
            // Another request may have completed the same cache entry first.
            Err(_) if dest.exists() => {
                let _ = fs::remove_file(&temp_path);
                Ok(())
            }
            Err(e) => Err(format!("Failed to publish cache file: {}", e)),
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

/// update a file's info
#[tauri::command]
pub fn update_file_info(file_id: i64, file_path: &str) -> Result<Option<AFile>, String> {
    let now = chrono::Utc::now().timestamp_millis();
    AFile::update_file_info(file_id, file_path, now)
        .map_err(|e| format!("Error while updating file info: {}", e))
}

#[derive(Default, serde::Serialize)]
pub struct FileRefreshResult {
    file: AFile,
    size_delta: i64,
    /// True when the file was left unread because it is an unchanged cloud-only file.
    skipped: bool,
    /// Organization metadata could not be imported; the file metadata is retained.
    warning: Option<String>,
    /// A required later stage failed after metadata was already updated.
    error: Option<String>,
}

#[tauri::command]
pub fn begin_file_refresh_batch(library_id: String) -> Result<u64, String> {
    let _guard = FILE_REFRESH_LIBRARY_LOCK.read().map_err(|e| e.to_string())?;
    if t_config::current_library_id()? != library_id { return Err("Library changed".into()); }
    crate::metadata::xmp::begin_refresh_batch(library_id)
}

#[tauri::command]
pub fn end_file_refresh_batch(batch_id: u64) {
    crate::metadata::xmp::end_refresh_batch(batch_id);
}

/// Explicitly replace a video thumbnail without refreshing metadata.
#[tauri::command]
pub async fn change_video_thumbnail(
    library_id: String,
    file_id: i64,
    thumbnail_size: u32,
    seek_percent: u8,
) -> Result<Option<AThumb>, String> {
    let _permit = crate::t_sqlite::thumb_background_generation_permits()
        .acquire_owned().await.map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || {
            let file = AFile::get_file_info(file_id)?.ok_or("File not found")?;
            if file.file_type != Some(2) { return Err("Not a video".into()); }
            AThumb::get_or_create_thumb(
                file_id, file.file_path.as_deref().unwrap_or_default(), 2,
                file.e_orientation.unwrap_or(1) as i32, thumbnail_size.clamp(64, 2048),
                RawDisplayOptions::default(), true, file.duration.filter(|&d| d > 0).map(|d| d as u64), Some(seek_percent), false,
            )
        })
    }).await.map_err(|e| format!("Thumbnail task failed: {e}"))?
}

/// Re-extract local metadata; repair thumbnails only when stale or missing.
#[tauri::command]
pub async fn refresh_selected_file_info(
    library_id: String,
    file_id: i64,
    batch_id: Option<u64>,
    thumbnail_size: Option<u32>,
    raw_display_options: Option<RawDisplayOptions>,
) -> Result<Option<FileRefreshResult>, String> {
    let _permit = crate::t_sqlite::thumb_background_generation_permits()
        .acquire_owned()
        .await
        .map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || {
            let _index = crate::metadata::xmp::refresh_index_scope(batch_id, &library_id)?;
            let size = thumbnail_size.unwrap_or(512).clamp(64, 2048);
            let options = raw_display_options.unwrap_or_default();
            let (refresh, error) =
                AThumb::refresh_file_and_thumbnail(file_id, size, options, true)?;
            Ok(Some(FileRefreshResult {
                file: refresh.file,
                size_delta: refresh.size_delta,
                skipped: refresh.skipped,
                warning: refresh.warning,
                error,
                ..Default::default()
            }))
        })
    })
    .await
    .map_err(|e| format!("File refresh task failed: {e}"))?
}

/// add or refresh a file in db and return the indexed file info
#[tauri::command]
pub fn add_file_to_db(folder_id: i64, file_path: &str) -> Result<Option<AFile>, String> {
    let file_type = t_utils::get_file_type(file_path)
        .ok_or_else(|| format!("Unsupported file type: {}", file_path))?;
    let now = chrono::Utc::now().timestamp_millis();
    let (file, _) = AFile::add_to_db(folder_id, file_path, file_type, now)?;
    Ok(Some(file))
}

/// check if file exists
#[tauri::command]
pub fn check_file_exists(file_path: &str) -> bool {
    Path::new(file_path).exists()
}

/// Live cloud-only check (the catalog's flag can be stale); reads attributes only.
#[tauri::command]
pub async fn is_cloud_only_file(file_path: String) -> bool {
    tauri::async_runtime::spawn_blocking(move || t_utils::is_cloud_only_path(&file_path))
        .await
        .unwrap_or(false)
}

/// Check readability without decoding or modifying the original.
#[tauri::command]
pub async fn check_file_accessibility(file_path: String) -> bool {
    tauri::async_runtime::spawn_blocking(move || t_utils::file_accessible(&file_path))
        .await
        .unwrap_or(false)
}

/// set a file's rotate status
#[tauri::command]
pub fn set_file_rotate(file_id: i64, rotate: i32) -> Result<usize, String> {
    AFile::update_column(file_id, "rotate", &rotate)
        .map_err(|e| format!("Error while setting file rotate: {}", e))
}

/// get a file's has_tags status (true or false)
#[tauri::command]
pub fn get_file_has_tags(file_id: i64) -> Result<bool, String> {
    AFile::get_has_tags(file_id)
        .map_err(|e| format!("Error while getting file has_tags status: {}", e))
}

// favorite

/// get all favorite folders
#[tauri::command]
pub fn get_favorite_folders() -> Result<Vec<AFolder>, String> {
    AFolder::get_favorite_folders()
        .map_err(|e| format!("Error while getting favorite folders: {}", e))
}

/// get a folder's favorite status (true or false)
#[tauri::command]
pub fn get_folder_favorite(folder_path: &str) -> Result<bool, String> {
    let is_favorite_opt = AFolder::get_is_favorite(folder_path)
        .map_err(|e| format!("Error while getting folder favorite: {}", e))?;

    match is_favorite_opt {
        Some(val) => Ok(val),
        None => Ok(false), // Default to false if not found
    }
}

/// set a folder's favorite status (true or false)
#[tauri::command]
pub fn set_folder_favorite(folder_id: i64, is_favorite: bool) -> Result<usize, String> {
    AFolder::update_column(folder_id, "is_favorite", &is_favorite)
        .map_err(|e| format!("Error while setting folder favorite: {}", e))
}

/// get a folder's search exclusion status (true or false)
#[tauri::command]
pub async fn get_folder_search_excluded(folder_path: &str) -> Result<bool, String> {
    let folder_path = folder_path.to_string();
    let library_id = t_config::current_library_id()?;
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || {
            let is_excluded_opt = AFolder::get_is_excluded_from_search(&folder_path)
                .map_err(|e| format!("Error while getting folder search exclusion: {}", e))?;

            match is_excluded_opt {
                Some(is_excluded) => Ok(is_excluded),
                None => Ok(false),
            }
        })
    })
    .await
    .map_err(|e| format!("Failed to get folder search exclusion: {}", e))?
}

/// set a folder's search exclusion status (true or false)
#[tauri::command]
pub fn set_folder_search_excluded(
    album_id: i64,
    folder_path: &str,
    is_excluded: bool,
) -> Result<usize, String> {
    let folder = AFolder::add_to_db(album_id, folder_path)
        .map_err(|e| format!("Error while ensuring folder in DB: {}", e))?;
    let folder_id = folder
        .id
        .ok_or_else(|| "Folder was saved without an id".to_string())?;
    AFolder::update_column(folder_id, "is_excluded_from_search", &is_excluded)
        .map_err(|e| format!("Error while setting folder search exclusion: {}", e))
}

fn update_file_metadata_column(
    file_id: i64,
    column: &str,
    value: &dyn rusqlite::ToSql,
) -> Result<usize, String> {
    let updated = AFile::update_column(file_id, column, value)?;
    if updated == 0 {
        return Err(format!("No file record found for id {}", file_id));
    }
    Ok(updated)
}

/// set a file's favorite status (true or false)
#[tauri::command]
pub fn set_file_favorite(file_id: i64, is_favorite: bool) -> Result<usize, String> {
    update_file_metadata_column(file_id, "is_favorite", &is_favorite)
        .map_err(|e| format!("Error while setting file favorite: {}", e))
}

/// set a file's rating (0-5)
#[tauri::command]
pub fn set_file_rating(file_id: i64, rating: i32) -> Result<usize, String> {
    let clamped = rating.clamp(0, 5);
    update_file_metadata_column(file_id, "rating", &clamped)
        .map_err(|e| format!("Error while setting file rating: {}", e))
}

/// Set a file's culling status (0: unreviewed, 1: pick, 2: reject).
#[tauri::command]
pub fn set_file_culling_flag(file_id: i64, culling_flag: i32) -> Result<usize, String> {
    let clamped = culling_flag.clamp(0, 2);
    update_file_metadata_column(file_id, "culling_flag", &clamped)
        .map_err(|e| format!("Error while setting file culling flag: {}", e))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchFileMetadataUpdate {
    pub file_ids: Vec<i64>,
    pub is_favorite: Option<bool>,
    pub rating: Option<i32>,
    pub culling_flag: Option<i32>,
    pub rotate_delta: Option<i32>,
    pub comment: Option<String>,
}

#[tauri::command]
pub fn batch_update_file_metadata(params: BatchFileMetadataUpdate) -> Result<usize, String> {
    AFile::batch_update_metadata(
        &params.file_ids,
        params.is_favorite,
        params.rating,
        params.culling_flag,
        params.rotate_delta,
        params.comment.as_deref(),
    )
    .map_err(|e| format!("Error while updating file metadata: {}", e))
}

// xmp

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XmpImportSettings {
    pub import_xmp_sidecars: bool,
}

#[tauri::command]
pub fn get_xmp_import_settings() -> XmpImportSettings {
    XmpImportSettings {
        import_xmp_sidecars: crate::metadata::xmp::is_xmp_import_enabled(),
    }
}

#[tauri::command]
pub fn set_xmp_import_settings(import_xmp_sidecars: bool) {
    crate::metadata::xmp::set_xmp_import_enabled(import_xmp_sidecars);
}

#[tauri::command]
pub fn get_xmp_person_group_mapping() -> Result<bool, String> {
    Ok(t_config::load_app_config()?.xmp_person_group_mapping)
}

#[tauri::command]
pub fn set_xmp_person_group_mapping(enabled: bool) -> Result<(), String> {
    t_config::update_app_config(|config| {
        config.xmp_person_group_mapping = enabled;
        Ok(())
    })?;
    // Existing sidecars need one rewrite so enabling adds the mapped keywords
    // and disabling removes them. enqueue_files respects Auto Save XMP.
    t_sqlite::enqueue_all_person_group_mapping_files()
}

#[tauri::command]
pub fn get_xmp_sidecar_naming() -> Result<String, String> {
    let naming = t_config::load_app_config()?.xmp_sidecar_naming;
    let normalized = if naming == "basename" { "basename" } else { "extension" };
    crate::metadata::xmp::set_xmp_sidecar_use_basename(normalized == "basename");
    Ok(normalized.to_string())
}

#[tauri::command]
pub fn set_xmp_sidecar_naming(naming: String) -> Result<(), String> {
    let normalized = match naming.as_str() {
        "basename" => "basename",
        "extension" => "extension",
        _ => return Err(format!("Invalid XMP sidecar naming option: {naming}")),
    };
    t_config::update_app_config(|config| {
        config.xmp_sidecar_naming = normalized.to_string();
        Ok(())
    })?;
    crate::metadata::xmp::set_xmp_sidecar_use_basename(normalized == "basename");
    Ok(())
}

#[tauri::command]
pub fn get_google_takeout_import() -> Result<bool, String> {
    let enabled = t_config::load_app_config()?.import_google_takeout_json;
    crate::metadata::google_takeout::set_google_takeout_import_enabled(enabled);
    Ok(enabled)
}

#[tauri::command]
pub fn set_google_takeout_import(enabled: bool) -> Result<(), String> {
    t_config::update_app_config(|config| {
        config.import_google_takeout_json = enabled;
        Ok(())
    })?;
    crate::metadata::google_takeout::set_google_takeout_import_enabled(enabled);
    Ok(())
}

#[tauri::command]
pub async fn get_xmp_writeback_status() -> Result<crate::metadata::xmp::writeback::Status, String> {
    tauri::async_runtime::spawn_blocking(crate::metadata::xmp::writeback::status)
        .await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn set_xmp_auto_write(enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || crate::metadata::xmp::writeback::set_enabled(enabled))
        .await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn resolve_xmp_writeback(library_id: String, file_id: i64, action: String) -> Result<Option<serde_json::Value>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::metadata::xmp::writeback::resolve(&library_id, file_id, &action)?;
        if action == "read" {
            with_current_library(&library_id, || {
                let Some(file) = AFile::get_file_info(file_id)? else { return Ok(None) };
                let mut file = serde_json::to_value(file).map_err(|e| e.to_string())?;
                file["tags"] = serde_json::to_value(ATag::get_tags_for_file(file_id)?).map_err(|e| e.to_string())?;
                Ok(Some(file))
            })
        } else { Ok(None) }
    })
        .await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn save_xmp_metadata(
    library_id: String,
    file_ids: Vec<i64>,
) -> Result<crate::metadata::xmp::BatchResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        if t_config::current_library_id()? != library_id {
            return Err("Library changed".into());
        }
        let conn = crate::t_sqlite::open_conn()?;
        Ok(crate::metadata::xmp::save_batch(&conn, &file_ids))
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

#[tauri::command]
pub async fn has_xmp_sidecar(file_path: String) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(crate::metadata::xmp::find_xmp_sidecar(Path::new(&file_path)).is_some())
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

#[tauri::command]
pub async fn read_xmp_metadata(
    library_id: String,
    file_ids: Vec<i64>,
) -> Result<crate::metadata::xmp::BatchResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        if t_config::current_library_id()? != library_id {
            return Err("Library changed".into());
        }
        let conn = crate::t_sqlite::open_conn()?;
        Ok(crate::metadata::xmp::writeback::read_batch(&conn, &file_ids))
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

// tag

#[tauri::command]
pub fn get_tag_subtree_info(tag_id: i64) -> Result<crate::t_tags::SubtreeInfo,String> {
    crate::t_tags::subtree_info(&*crate::t_sqlite::open_conn()?,tag_id)
}

#[tauri::command]
pub fn move_tag(tag_id: i64, parent_id: Option<i64>) -> Result<(), String> {
    ATag::move_tag(tag_id, parent_id)
}

/// get all tags
#[tauri::command]
pub fn get_all_tags(sort: i64) -> Result<Vec<ATag>, String> {
    ATag::get_all(sort)
        .map_err(|e| format!("Error while getting all tags: {}", e))
}

#[tauri::command]
pub fn get_tag_counts() -> Result<HashMap<i64, i64>, String> {
    ATag::get_counts()
        .map_err(|e| format!("Error while getting tag counts: {}", e))
}

/// get tag name by id
#[tauri::command]
pub fn get_tag_name(tag_id: i64) -> Result<String, String> {
    ATag::get_name(tag_id).map_err(|e| format!("Error while getting tag name: {}", e))
}

/// create a new tag
#[tauri::command]
pub fn create_tag(name: &str, parent_id: Option<i64>) -> Result<ATag, String> {
    ATag::add(name, parent_id).map_err(|e| format!("Error while creating tag: {}", e))
}

/// rename a tag
#[tauri::command]
pub fn rename_tag(tag_id: i64, new_name: &str) -> Result<usize, String> {
    ATag::rename(tag_id, new_name).map_err(|e| format!("Error while renaming tag: {}", e))
}

/// delete a tag
#[tauri::command]
pub fn delete_tag(tag_id: i64) -> Result<usize, String> {
    ATag::delete(tag_id).map_err(|e| format!("Error while deleting tag: {}", e))
}

/// delete multiple tags
#[tauri::command]
pub fn delete_tags(tag_ids: Vec<i64>) -> Result<usize, String> {
    ATag::delete_batch(&tag_ids).map_err(|e| format!("Error while deleting tags: {}", e))
}

/// get all tags for a specific file
#[tauri::command]
pub fn get_tags_for_file(file_id: i64) -> Result<Vec<ATag>, String> {
    ATag::get_tags_for_file(file_id)
        .map_err(|e| format!("Error while getting tags for file: {}", e))
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardLabels {
    tags: Vec<(String, String)>,
    people: Vec<String>,
}

fn read_card_labels(
    conn: &rusqlite::Connection,
    file_ids: &[i64],
    tags: bool,
    people: bool,
) -> Result<HashMap<i64, CardLabels>, String> {
    let mut labels: HashMap<i64, CardLabels> = file_ids.iter().map(|id| (*id, CardLabels::default())).collect();
    if file_ids.is_empty() { return Ok(labels); }
    let ids = serde_json::to_string(file_ids).map_err(|e| e.to_string())?;
    if tags {
        let mut stmt = conn.prepare(
            "WITH RECURSIVE paths(file_id,tag_id,name,parent_id,path) AS (
                SELECT ft.file_id,t.id,t.name,t.parent_id,t.name
                FROM json_each(?1) requested JOIN afile_tags ft ON ft.file_id=requested.value
                JOIN atags t ON t.id=ft.tag_id
                UNION ALL
                SELECT p.file_id,p.tag_id,p.name,t.parent_id,t.name || '|' || p.path
                FROM paths p JOIN atags t ON t.id=p.parent_id
             )
             SELECT file_id,name,path FROM paths WHERE parent_id IS NULL
             ORDER BY file_id,path COLLATE NOCASE,tag_id"
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map([&ids], |row| Ok((row.get::<_, i64>(0)?, row.get(1)?, row.get(2)?)))
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (id, name, path) = row.map_err(|e| e.to_string())?;
            if let Some(label) = labels.get_mut(&id) { label.tags.push((name, path)); }
        }
    }
    if people {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT f.file_id,p.name
             FROM json_each(?1) requested JOIN faces f ON f.file_id=requested.value
             JOIN persons p ON p.id=f.person_id
             WHERE p.name IS NOT NULL AND trim(p.name) <> ''
             ORDER BY f.file_id,p.name COLLATE NOCASE,p.name"
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map([&ids], |row| Ok((row.get::<_, i64>(0)?, row.get(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (id, name) = row.map_err(|e| e.to_string())?;
            if let Some(label) = labels.get_mut(&id) { label.people.push(name); }
        }
    }
    Ok(labels)
}

#[cfg(test)]
mod card_label_tests {
    use super::*;

    #[test]
    fn card_labels_are_scoped_and_include_only_named_people() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE atags(id INTEGER PRIMARY KEY,name TEXT,parent_id INTEGER);
             CREATE TABLE afile_tags(file_id INTEGER,tag_id INTEGER);
             CREATE TABLE persons(id INTEGER PRIMARY KEY,name TEXT);
             CREATE TABLE faces(file_id INTEGER,person_id INTEGER);
             INSERT INTO atags VALUES(1,'Furniture',NULL),(2,'Table',1),(3,'Wood',NULL);
             INSERT INTO afile_tags VALUES(10,2),(10,3),(20,1);
             INSERT INTO persons VALUES(1,'Alex'),(2,''),(3,NULL),(4,'Sam');
             INSERT INTO faces VALUES(10,1),(10,1),(10,2),(10,3),(20,4);"
        ).unwrap();
        let rows = read_card_labels(&conn, &[10, 30], true, true).unwrap();
        assert_eq!(rows[&10].tags, vec![
            ("Table".to_string(), "Furniture|Table".to_string()),
            ("Wood".to_string(), "Wood".to_string()),
        ]);
        assert_eq!(rows[&10].people, vec!["Alex"]);
        assert!(rows[&30].tags.is_empty() && rows[&30].people.is_empty());
        assert!(!rows.contains_key(&20));

        let rows = read_card_labels(&conn, &[10], false, true).unwrap();
        assert!(rows[&10].tags.is_empty());
        assert_eq!(rows[&10].people, vec!["Alex"]);
    }
}

#[tauri::command]
pub async fn get_card_labels(
    library_id: String,
    file_ids: Vec<i64>,
    tags: bool,
    people: bool,
) -> Result<HashMap<i64, CardLabels>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || {
            let conn = t_sqlite::open_conn()?;
            let ids: Vec<_> = file_ids.into_iter().filter(|id| *id > 0).collect::<HashSet<_>>().into_iter().collect();
            read_card_labels(&conn, &ids, tags, people)
        })
    }).await.map_err(|e| e.to_string())?
}

/// add a tag to a file
#[tauri::command]
pub fn add_tag_to_file(file_id: i64, tag_id: i64) -> Result<(), String> {
    ATag::add_tag_to_file(file_id, tag_id)
        .map_err(|e| format!("Error while adding tag to file: {}", e))
}

/// remove a tag from a file
#[tauri::command]
pub fn remove_tag_from_file(file_id: i64, tag_id: i64) -> Result<usize, String> {
    ATag::remove_tag_from_file(file_id, tag_id)
        .map_err(|e| format!("Error while removing tag from file: {}", e))
}

#[tauri::command]
pub fn get_tag_selection_counts(file_ids: Vec<i64>) -> Result<Vec<ATagSelectionCount>, String> {
    ATag::get_selection_counts(&file_ids)
        .map_err(|e| format!("Error while getting tag selection counts: {}", e))
}

#[tauri::command]
pub fn apply_tags_to_files(
    file_ids: Vec<i64>,
    add_tag_ids: Vec<i64>,
    remove_tag_ids: Vec<i64>,
) -> Result<Vec<ATagFileState>, String> {
    ATag::apply_to_files(&file_ids, &add_tag_ids, &remove_tag_ids)
        .map_err(|e| format!("Error while applying tags to files: {}", e))
}

// calendar

/// get camera's taken dates
#[tauri::command]
pub fn get_taken_dates(sort: i64) -> Result<Vec<(String, i64)>, String> {
    AFile::get_taken_dates(sort)
        .map_err(|e| format!("Error while getting taken dates: {}", e))
}

// camera

/// get a file's camera make and model info
#[tauri::command]
pub fn get_camera_info(sort: i64) -> Result<Vec<ACamera>, String> {
    ACamera::get_from_db(sort).map_err(|e| format!("Error while getting camera info: {}", e))
}

/// get a file's lens make and model info
#[tauri::command]
pub fn get_lens_info(sort: i64) -> Result<Vec<ALens>, String> {
    ALens::get_from_db(sort).map_err(|e| format!("Error while getting lens info: {}", e))
}

// location

/// get a file's location info
#[tauri::command]
pub fn get_location_info(sort: i64) -> Result<Vec<ALocation>, String> {
    ALocation::get_from_db(sort).map_err(|e| format!("Error while getting location info: {}", e))
}

#[tauri::command]
pub fn get_gps_map_points(
    params: t_sqlite::QueryParams,
) -> Result<Vec<t_sqlite::AGpsMapPoint>, String> {
    t_sqlite::AGpsMapPoint::get_map_points_from_db(&params)
        .map_err(|e| format!("Error while getting GPS map points: {}", e))
}

// settings

/// get package info
#[tauri::command]
pub fn get_package_info() -> t_utils::PackageInfo {
    t_utils::PackageInfo::new(GIT_COMMIT_HASH)
}

/// get the build time
#[tauri::command]
pub fn get_build_time() -> u64 {
    BUILD_UNIX_TIME
}

/// get db file info
#[tauri::command]
pub fn get_storage_file_info() -> Result<t_utils::FileInfo, String> {
    // Get the database file path
    let db_file_path = t_storage::get_current_db_path()
        .map_err(|e| format!("Failed to get the database file path: {}", e))?;

    match t_utils::FileInfo::new(&db_file_path) {
        Ok(info) => Ok(info),
        Err(e) => Err(format!("Failed to get the database file size: {}", e)),
    }
}

// image search

/// check ai status
#[tauri::command]
pub fn check_ai_status(state: State<t_ai::AiState>) -> String {
    AFile::check_ai_status(&state)
}

#[tauri::command]
pub async fn get_image_search_model_status(
    app_handle: AppHandle,
) -> Result<t_ai::ImageSearchModelStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_handle.state::<t_ai::AiState>();
        let ai_engine = state.0.lock().map_err(|e| e.to_string())?;
        Ok(ai_engine.model_status(&app_handle))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn set_image_search_model(
    app_handle: AppHandle,
    model: i64,
) -> Result<t_ai::ImageSearchModelStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::t_startup::ensure_ai(&app_handle, Some(model))?;
        let state = app_handle.state::<t_ai::AiState>();
        let ai_engine = state.0.lock().map_err(|e| e.to_string())?;
        Ok(ai_engine.model_status(&app_handle))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn download_multilingual_image_search_model(app_handle: AppHandle) -> Result<(), String> {
    t_ai::download_multilingual_text_model(app_handle).await
}

#[tauri::command]
pub async fn cancel_multilingual_image_search_model_download(
    app_handle: AppHandle,
) -> Result<(), String> {
    t_ai::cancel_multilingual_text_model_download(app_handle).await
}

/// generate embedding for a file
#[tauri::command]
pub async fn generate_embedding(
    app_handle: AppHandle,
    file_id: i64,
    library_id: Option<String>,
) -> Result<String, String> {
    let library_id = library_id.unwrap_or(t_config::current_library_id()?);
    tauri::async_runtime::spawn_blocking(move || {
        crate::t_startup::ensure_ai(&app_handle, None)?;
        with_current_library(&library_id, || {
            AFile::generate_embedding(&app_handle.state::<t_ai::AiState>(), file_id)
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagSuggestionResult {
    pub tag_ids: Vec<i64>,
    pub needs_multilingual_model: bool,
}

fn tag_match_query(name: &str, path: Option<&str>) -> String {
    if let Some(path) = path {
        let parts: Vec<&str> = path
            .split('|')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
        if parts.len() >= 2 {
            return format!("{} {}", parts[parts.len() - 2], parts[parts.len() - 1]);
        }
        if let Some(only) = parts.first() {
            return (*only).to_string();
        }
    }
    name.trim().to_string()
}

fn cosine_similarity_slices(a: &[f32], a_norm: f32, b: &[f32], b_norm: f32) -> f32 {
    if a_norm == 0.0 || b_norm == 0.0 || a.len() != b.len() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    dot / (a_norm * b_norm)
}

#[tauri::command]
pub async fn suggest_tags_for_file(
    app_handle: AppHandle,
    library_id: Option<String>,
    file_id: i64,
    threshold: Option<f32>,
    max_results: Option<usize>,
) -> Result<TagSuggestionResult, String> {
    let library_id = library_id.unwrap_or(t_config::current_library_id()?);
    let threshold = threshold.unwrap_or(0.26).clamp(0.0, 1.0);
    let max_results = max_results.unwrap_or(6).clamp(1, 20);
    tauri::async_runtime::spawn_blocking(move || {
        crate::t_startup::ensure_ai(&app_handle, None)?;
        let state = app_handle.state::<t_ai::AiState>();
        let (embedding, tags) = with_current_library(&library_id, || {
            let file = AFile::get_file_info(file_id)?
                .ok_or_else(|| "File not found".to_string())?;
            if !matches!(file.file_type, Some(1 | 3)) {
                return Ok((Vec::new(), Vec::new()));
            }
            let tags = ATag::get_all(0)?;
            if tags.is_empty() {
                return Ok((Vec::new(), Vec::new()));
            }
            let embedding = match AFile::get_embedding_by_id(file_id) {
                Ok(vec) if !vec.is_empty() => vec,
                _ => {
                    AFile::generate_embedding(&state, file_id)?;
                    AFile::get_embedding_by_id(file_id)?
                }
            };
            Ok((embedding, tags))
        })?;
        if embedding.is_empty() || tags.is_empty() {
            return Ok(TagSuggestionResult {
                tag_ids: Vec::new(),
                needs_multilingual_model: false,
            });
        }
        let img_norm = embedding.iter().map(|v| v * v).sum::<f32>().sqrt();
        let mut engine = state.0.lock().map_err(|e| e.to_string())?;
        let is_multilingual = engine.text_model_kind() == t_ai::ImageSearchTextModel::Multilingual;
        let mut needs_multilingual_model = false;
        let mut matches: Vec<(f32, i64)> = Vec::new();
        for tag in tags {
            let query = tag_match_query(&tag.name, Some(tag.path.as_str()));
            if query.is_empty() {
                continue;
            }
            if !is_multilingual && !query.is_ascii() {
                needs_multilingual_model = true;
                continue;
            }
            let (tag_vec, tag_norm) = engine.cached_text_vector(&query)?;
            let score = cosine_similarity_slices(tag_vec, tag_norm, &embedding, img_norm);
            if score >= threshold {
                matches.push((score, tag.id));
            }
        }
        matches.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let tag_ids = matches
            .into_iter()
            .take(max_results)
            .map(|(_, id)| id)
            .collect();
        Ok(TagSuggestionResult {
            tag_ids,
            needs_multilingual_model,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

// search similar images
#[tauri::command]
pub async fn search_similar_images(
    app_handle: AppHandle,
    params: ImageSearchParams,
    library_id: Option<String>,
) -> Result<Vec<AFile>, String> {
    let library_id = library_id.unwrap_or(t_config::current_library_id()?);
    tauri::async_runtime::spawn_blocking(move || {
        crate::t_startup::ensure_ai(&app_handle, None)?;
        with_current_library(&library_id, || {
            AFile::search_similar_images(&app_handle.state::<t_ai::AiState>(), params)
                .map_err(|e| format!("Error while searching similar images: {}", e))
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn similar_start_scan(
    app_handle: tauri::AppHandle,
    state: State<t_similar::SimilarState>,
    scope_key: String,
    source_version: i64,
    similarity_threshold: f32,
    params: Option<QueryParams>,
    collection_id: Option<i64>,
    file_ids: Option<Vec<i64>>,
    group_raw_pairs: bool,
    keep_rules: Option<crate::t_dedup::KeepRules>,
) -> Result<(), String> {
    t_similar::start_scan(
        app_handle,
        state,
        scope_key,
        source_version,
        similarity_threshold,
        params,
        collection_id,
        file_ids,
        group_raw_pairs,
        keep_rules,
    )
}

#[tauri::command]
pub fn similar_get_scan_status(
    state: State<t_similar::SimilarState>,
) -> t_similar::SimilarScanStatus {
    t_similar::get_status(state)
}

#[tauri::command]
pub fn similar_cancel_scan(state: State<t_similar::SimilarState>) {
    t_similar::cancel_scan(state)
}

#[tauri::command]
pub fn similar_get_eligible_count(
    params: Option<QueryParams>,
    collection_id: Option<i64>,
    file_ids: Option<Vec<i64>>,
    group_raw_pairs: bool,
) -> Result<u64, String> {
    t_similar::eligible_count(params, collection_id, file_ids, group_raw_pairs)
}

#[tauri::command]
pub fn similar_list_groups(scope_key: String, limit: i64, offset: i64) -> Result<serde_json::Value, String> {
    t_similar::list_groups(&scope_key, limit, offset)
}

#[tauri::command]
pub fn similar_get_overview(scope_key: String, group_raw_pairs: bool) -> Result<serde_json::Value, String> {
    t_similar::get_overview(&scope_key, group_raw_pairs)
}

#[tauri::command]
pub fn similar_get_group(group_id: i64, scope_key: String, group_raw_pairs: bool) -> Result<serde_json::Value, String> {
    t_similar::get_group(group_id, &scope_key, group_raw_pairs)
}

#[tauri::command]
pub fn similar_set_keep(group_id: i64, file_id: i64, scope_key: String) -> Result<(), String> {
    t_similar::set_keep(group_id, file_id, &scope_key)
}

#[tauri::command]
pub fn similar_has_scan(scope_key: String) -> Result<bool, String> {
    t_similar::has_scan(&scope_key)
}

// face recognition

/// index faces for all images in the current library
#[tauri::command]
pub fn index_faces(
    app_handle: tauri::AppHandle,
    state: State<t_face::FaceState>,
    cancel_state: State<t_face::FaceIndexCancellation>,
    status_state: State<t_face::FaceIndexingStatus>,
    progress_state: State<t_face::FaceIndexProgressState>,
    cluster_epsilon: Option<f32>,
) -> Result<(), String> {
    t_face::run_face_indexing(
        app_handle,
        (*state).clone(),
        (*cancel_state).clone(),
        (*status_state).clone(),
        (*progress_state).clone(),
        cluster_epsilon,
    )
}

/// get face indexing stats
#[tauri::command]
pub fn get_face_stats() -> Result<t_face::FaceStats, String> {
    let (total, processed, unprocessed, faces) = t_sqlite::Face::get_stats_full()
        .map_err(|e| format!("Error while getting face stats: {}", e))?;

    Ok(t_face::FaceStats {
        total,
        processed,
        unprocessed,
        faces,
    })
}

/// cancel face indexing
#[tauri::command]
pub fn cancel_face_index(state: State<t_face::FaceIndexCancellation>) -> Result<(), String> {
    *state.0.lock().unwrap() = true;

    Ok(())
}

/// reset all faces (delete all faces and persons)
#[tauri::command]
pub fn reset_faces(app: AppHandle) -> Result<(), String> {
    t_sqlite::Face::reset_all().map_err(|e| format!("Error while resetting faces: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(())
}

/// check if face indexing is running, return (is_running, progress)
#[tauri::command]
pub fn is_face_indexing(
    status_state: State<t_face::FaceIndexingStatus>,
    progress_state: State<t_face::FaceIndexProgressState>,
) -> Result<(bool, Option<t_face::FaceIndexProgress>), String> {
    let is_running = *status_state.0.lock().unwrap();
    let progress = if is_running {
        Some(progress_state.0.lock().unwrap().clone())
    } else {
        None
    };
    Ok((is_running, progress))
}

/// List custom person groups in display order.
#[tauri::command]
pub fn get_person_groups() -> Result<Vec<PersonGroup>, String> {
    PersonGroup::get_all().map_err(|e| format!("Error while getting person groups: {}", e))
}

#[tauri::command]
pub fn create_person_group(app: AppHandle, name: String) -> Result<PersonGroup, String> {
    let group =
        PersonGroup::create(&name).map_err(|e| format!("Error while creating person group: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(group)
}

#[tauri::command]
pub fn rename_person_group(
    app: AppHandle,
    group_id: i64,
    name: String,
) -> Result<PersonGroup, String> {
    let group = PersonGroup::rename(group_id, &name)
        .map_err(|e| format!("Error while renaming person group: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(group)
}

#[tauri::command]
pub fn delete_person_group(app: AppHandle, group_id: i64) -> Result<(), String> {
    PersonGroup::delete(group_id)
        .map_err(|e| format!("Error while deleting person group: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(())
}

#[tauri::command]
pub fn reorder_person_groups(app: AppHandle, group_ids: Vec<i64>) -> Result<(), String> {
    PersonGroup::reorder(&group_ids)
        .map_err(|e| format!("Error while reordering person groups: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(())
}

#[tauri::command]
pub fn set_person_groups(
    app: AppHandle,
    person_ids: Vec<i64>,
    group_ids: Vec<i64>,
) -> Result<(), String> {
    PersonGroup::set_person_groups(&person_ids, &group_ids)
        .map_err(|e| format!("Error while setting person groups: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(())
}

#[tauri::command]
pub fn get_person_group_memberships(
    person_ids: Vec<i64>,
) -> Result<Vec<PersonGroupMembership>, String> {
    PersonGroup::memberships(&person_ids)
        .map_err(|e| format!("Error while getting person group memberships: {}", e))
}

/// get all persons with face counts
#[tauri::command]
pub fn get_persons(sort: i64) -> Result<Vec<Person>, String> {
    Person::get_all(sort).map_err(|e| format!("Error while getting persons: {}", e))
}

/// Get a page of persons with face counts.
#[tauri::command]
pub fn get_persons_page(request: PersonPageRequest) -> Result<PersonPage, String> {
    Person::get_page(&request)
        .map_err(|e| format!("Error while getting persons page: {}", e))
}

/// Merge one or more source people into the target person.
#[tauri::command]
pub fn merge_persons(
    app: AppHandle,
    source_ids: Vec<i64>,
    target_id: i64,
) -> Result<Person, String> {
    let person = Person::merge(source_ids, target_id)
        .map_err(|e| format!("Error while merging persons: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(person)
}

/// Remove faces from a person ("not this person") and record rejections.
#[tauri::command]
pub fn remove_faces_from_person(
    app: AppHandle,
    face_ids: Vec<i64>,
    person_id: i64,
) -> Result<(), String> {
    t_sqlite::Face::remove_from_person(face_ids, person_id)
        .map_err(|e| format!("Error while removing faces: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(())
}

/// Move faces to an existing person or create a new named person.
#[tauri::command]
pub fn reassign_faces(
    app: AppHandle,
    face_ids: Vec<i64>,
    target_person_id: Option<i64>,
    new_name: Option<String>,
) -> Result<Person, String> {
    let person = t_sqlite::Face::reassign(face_ids, target_person_id, new_name)
        .map_err(|e| format!("Error while reassigning faces: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(person)
}

/// Add a user-drawn face box and associate it with an existing or new person.
#[tauri::command]
pub fn add_manual_face(
    app: AppHandle,
    file_id: i64,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    target_person_id: Option<i64>,
    new_name: Option<String>,
) -> Result<i64, String> {
    let face_id = t_sqlite::Face::add_manual(
        file_id,
        x,
        y,
        width,
        height,
        target_person_id,
        new_name.as_deref(),
    )
    .map_err(|e| format!("Error while adding manual face: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(face_id)
}

/// Capture the state of a face immediately before a single-face correction.
#[tauri::command]
pub fn get_face_action_undo_snapshot(
    face_id: i64,
) -> Result<FaceActionUndoSnapshot, String> {
    t_sqlite::Face::action_undo_snapshot(face_id)
        .map_err(|e| format!("Error while preparing face undo: {}", e))
}

/// Undo a single-face removal, ignore, or move after the user confirms it.
#[tauri::command]
pub fn undo_face_action(
    app: AppHandle,
    snapshot: FaceActionUndoSnapshot,
) -> Result<(), String> {
    t_sqlite::Face::undo_action(&snapshot)
        .map_err(|e| format!("Error while undoing face action: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(())
}

/// Ignore or restore faces (ignored faces stay out of clustering and counts).
#[tauri::command]
pub fn ignore_faces(app: AppHandle, face_ids: Vec<i64>, ignored: bool) -> Result<(), String> {
    t_sqlite::Face::set_ignored(face_ids, ignored)
        .map_err(|e| format!("Error while updating ignored faces: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(())
}

#[tauri::command]
pub fn set_person_hidden(
    app: AppHandle,
    person_id: i64,
    hidden: bool,
) -> Result<(), String> {
    Person::set_hidden(person_id, hidden)
        .map_err(|e| format!("Error while hiding person: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(())
}

#[tauri::command]
pub fn set_person_pinned(
    app: AppHandle,
    person_id: i64,
    pinned: bool,
) -> Result<(), String> {
    Person::set_pinned(person_id, pinned)
        .map_err(|e| format!("Error while pinning person: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(())
}

#[tauri::command]
pub fn set_person_cover_face(
    app: AppHandle,
    person_id: i64,
    face_id: i64,
) -> Result<String, String> {
    let thumbnail = Person::set_cover_face(person_id, face_id)
        .map_err(|e| format!("Error while setting person cover: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(thumbnail)
}

/// Faces of one file for the Viewer overlay, including ignored faces.
#[tauri::command]
pub fn get_file_faces(file_id: i64) -> Result<Vec<FileFaceItem>, String> {
    t_sqlite::Face::get_by_file(file_id)
        .map_err(|e| format!("Error while getting file faces: {}", e))
}

/// Autocomplete candidates for renaming/merging people.
#[tauri::command]
pub fn search_person_names(
    query: String,
    limit: usize,
) -> Result<Vec<PersonSuggestion>, String> {
    Person::search_names(query, limit)
        .map_err(|e| format!("Error while searching person names: {}", e))
}

/// rename a person
#[tauri::command]
pub fn rename_person(app: AppHandle, person_id: i64, name: String) -> Result<usize, String> {
    let result = Person::rename(person_id, &name).map_err(|e| format!("Error while renaming person: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(result)
}

/// set or clear a person's birth date (`YYYY`, `YYYY-MM`, or `YYYY-MM-DD`)
#[tauri::command]
pub fn set_person_birth_date(
    app: AppHandle,
    person_id: i64,
    birth_date: Option<String>,
) -> Result<usize, String> {
    let result = Person::set_birth_date(person_id, birth_date.as_deref())
        .map_err(|e| format!("Error while updating person birth date: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(result)
}

/// delete a person
#[tauri::command]
pub fn delete_person(app: AppHandle, person_id: i64) -> Result<usize, String> {
    let result = Person::delete(person_id).map_err(|e| format!("Error while deleting person: {}", e))?;
    let _ = app.emit("people-changed", ());
    Ok(result)
}

/// get faces for a file
#[tauri::command]
pub fn get_faces_for_file(file_id: i64) -> Result<Vec<t_sqlite::Face>, String> {
    t_sqlite::Face::get_for_file(file_id)
        .map_err(|e| format!("Error while getting faces for file: {}", e))
}

/// Get a single person's face thumbnail (Base64 encoded).
#[tauri::command]
pub fn get_person_thumbnail(person_id: i64) -> Result<Option<String>, String> {
    t_sqlite::Person::get_thumbnail(person_id)
        .map_err(|e| format!("Error while getting person thumbnail: {}", e))
}

// ----------------------------------------------------------------------------
// Deduplication Commands
// ----------------------------------------------------------------------------

#[tauri::command]
pub fn dedup_start_scan(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, crate::t_dedup::DedupState>,
    params: Option<crate::t_sqlite::QueryParams>,
    collection_id: Option<i64>,
    file_ids: Option<Vec<i64>>,
    keep_rules: Option<crate::t_dedup::KeepRules>,
    group_raw_pairs: Option<bool>,
    ignore_jpeg_metadata: Option<bool>,
) -> Result<(), String> {
    crate::t_dedup::start_scan(
        app_handle,
        state,
        params,
        collection_id,
        file_ids,
        keep_rules,
        group_raw_pairs.unwrap_or(false),
        ignore_jpeg_metadata.unwrap_or(false),
    )
}

#[tauri::command]
pub fn dedup_get_scan_status(
    state: tauri::State<'_, crate::t_dedup::DedupState>,
) -> Result<crate::t_dedup::DedupScanStatus, String> {
    let mut status = state.status.lock().unwrap().clone();
    status.is_scanning = state.is_scanning.load(std::sync::atomic::Ordering::SeqCst);
    Ok(status.clone())
}

#[tauri::command]
pub fn dedup_cancel_scan(
    state: tauri::State<'_, crate::t_dedup::DedupState>,
) -> Result<(), String> {
    state
        .cancel_flag
        .store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
pub fn dedup_list_groups(
    page: u32,
    page_size: u32,
    sort_by: String, // E.g., "size_desc", "count_desc"
    filter: String,  // E.g., "all", "unreviewed"
    group_raw_pairs: bool,
) -> Result<Vec<crate::t_dedup::DedupGroup>, String> {
    crate::t_dedup::list_groups(page, page_size, &sort_by, &filter, group_raw_pairs)
}

#[tauri::command]
pub async fn dedup_get_overview(library_id: String, group_raw_pairs: bool) -> Result<crate::t_dedup::DedupOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || crate::t_dedup::get_overview(group_raw_pairs))
    })
    .await
    .map_err(|error| format!("Failed to load dedup overview ({error})"))?
}

#[tauri::command]
pub fn dedup_set_keep(group_id: i64, file_id: i64, group_raw_pairs: Option<bool>) -> Result<(), String> {
    crate::t_dedup::set_keep(group_id, file_id, group_raw_pairs.unwrap_or(false))
}

#[tauri::command]
pub fn dedup_get_group_items(
    group_id: i64,
    group_raw_pairs: bool,
) -> Result<Vec<crate::t_dedup::DedupGroupItem>, String> {
    crate::t_dedup::group_items(group_id, group_raw_pairs)
}

#[tauri::command]
pub async fn dedup_delete(
    request: crate::t_dedup::DedupDeleteRequest,
) -> Result<crate::t_dedup::DedupDeleteResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(library_id) = request.library_id.clone() {
            with_current_library(&library_id, || crate::t_dedup::delete(request))
        } else {
            crate::t_dedup::delete(request)
        }
    })
    .await
    .map_err(|e| format!("Failed to run dedup delete: {}", e))?
}

// ----------------------------------------------------------------------------
// Backup / Restore Commands
// ----------------------------------------------------------------------------

#[tauri::command]
pub fn get_db_storage_info() -> Result<Vec<t_storage::DbStorageInfo>, String> {
    t_storage::get_db_storage_info()
}

#[tauri::command]
pub async fn backup_databases(
    library_ids: Vec<String>,
    dest_path: String,
) -> Result<t_storage::BackupResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK.write().map_err(|e| e.to_string())?;
        t_storage::backup_databases(&library_ids, &dest_path)
    })
    .await
    .map_err(|e| format!("Failed to join backup task: {e}"))?
}

#[tauri::command]
pub fn parse_backup_file(path: String) -> Result<t_storage::BackupMetaData, String> {
    t_storage::parse_backup_file(&path)
}

#[tauri::command]
pub async fn restore_databases(
    app_handle: tauri::AppHandle,
    backup_path: String,
    selections: Vec<t_storage::RestoreSelection>,
) -> Result<t_storage::RestoreResult, String> {
    cancel_all_library_background_jobs(&app_handle);
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK.write().map_err(|e| e.to_string())?;
        t_storage::restore_databases(&backup_path, &selections)
    })
    .await
    .map_err(|e| format!("Failed to join restore task: {e}"))?
}

#[cfg(test)]
mod system_locale_tests {
    use super::*;

    #[test]
    fn regional_identifiers_are_valid_for_intl() {
        assert_eq!(normalize_locale_identifier("en_CH"), Some("en-CH".into()));
        assert_eq!(
            normalize_locale_identifier("fr_CH.UTF-8"),
            Some("fr-CH".into())
        );
        assert_eq!(
            normalize_locale_identifier("de_DE@euro"),
            Some("de-DE".into())
        );
        assert_eq!(normalize_locale_identifier("C.UTF-8"), Some("en-US".into()));
        assert_eq!(normalize_locale_identifier("POSIX"), Some("en-US".into()));
        assert_eq!(normalize_locale_identifier(""), None);
    }

    #[test]
    fn linux_uses_time_category_and_ignores_translation_preferences() {
        let get = |key: &str| match key {
            "LANGUAGE" | "LC_MESSAGES" | "LANG" => Some("en_US.UTF-8".into()),
            "LC_TIME" => Some("fr_CH.UTF-8".into()),
            _ => None,
        };
        assert_eq!(time_locale_from_env(get), Some("fr-CH".into()));
        assert_eq!(
            time_locale_from_env(|key| {
                if key == "LC_ALL" {
                    Some("de_DE.UTF-8".into())
                } else {
                    get(key)
                }
            }),
            Some("de-DE".into())
        );
        assert_eq!(
            time_locale_from_env(|key| {
                if key == "LC_TIME" || key == "LC_ALL" {
                    Some(String::new())
                } else {
                    get(key)
                }
            }),
            Some("en-US".into())
        );
        assert_eq!(time_locale_from_env(|_| None), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_region_matches_current_locale() {
        let identifier = objc2_foundation::NSLocale::currentLocale()
            .localeIdentifier()
            .to_string();
        assert_eq!(
            get_system_region_locale().unwrap(),
            normalize_locale_identifier(&identifier)
        );
        assert!(get_system_region_locale().unwrap().is_some());
    }
    #[test]
    fn linux_system_theme_parsers_handle_portal_and_gsettings_values() {
        assert_eq!(parse_portal_color_scheme("(<<uint32 1>>,)"), Some("dark"));
        assert_eq!(parse_portal_color_scheme("(<<uint32 0>>,)"), Some("light"));
        assert_eq!(parse_portal_color_scheme("(<<uint32 2>>,)"), Some("light"));
        assert_eq!(parse_portal_color_scheme("unexpected"), None);

        assert_eq!(parse_gsettings_color_scheme("'prefer-dark'\n"), Some("dark"));
        assert_eq!(parse_gsettings_color_scheme("'default'\n"), Some("light"));
        assert_eq!(parse_gsettings_color_scheme("'prefer-light'\n"), Some("light"));
        assert_eq!(parse_gsettings_color_scheme("''"), None);
    }
}

#[cfg(test)]
mod gstreamer_probe_tests {
    use super::gstreamer_element_missing;

    #[test]
    fn only_explicit_missing_element_disables_preview() {
        let missing = b"No such element or plugin 'autoaudiosink'\n";
        assert!(gstreamer_element_missing(Some(255), missing));
        assert!(!gstreamer_element_missing(Some(0), missing));
        assert!(!gstreamer_element_missing(None, missing));
        assert!(!gstreamer_element_missing(Some(127), b"error while loading shared libraries"));
        assert!(!gstreamer_element_missing(Some(1), b"unknown failure"));
    }
}

#[cfg(test)]
mod raw_display_library_tests {
    use super::with_library_context;
    use std::sync::{Arc, Mutex, RwLock, TryLockError, mpsc};

    #[test]
    fn raw_display_rejects_queued_work_after_library_switch() {
        let lock = RwLock::new(());
        let mut ran = false;
        let result = with_library_context(&lock, "library-a", || Ok("library-b".into()), || {
            ran = true;
            Ok(())
        });
        assert_eq!(result.unwrap_err(), "Library changed");
        assert!(!ran, "stale requests must not read or write the new database");
    }

    #[test]
    fn raw_display_allows_concurrent_readers_while_blocking_switches() {
        let lock = Arc::new(RwLock::new(()));
        let (started_tx, started_rx) = mpsc::channel();
        let mut releases = Vec::new();
        let mut workers = Vec::new();
        for _ in 0..4 {
            let lock = lock.clone();
            let started = started_tx.clone();
            let (release_tx, release_rx) = mpsc::channel();
            releases.push(release_tx);
            workers.push(std::thread::spawn(move || {
                with_library_context(&lock, "library-a", || Ok("library-a".into()), || {
                    started.send(()).unwrap();
                    release_rx.recv().unwrap();
                    Ok(())
                })
            }));
        }
        let concurrent = (0..4).all(|_| started_rx.recv_timeout(std::time::Duration::from_secs(2)).is_ok());
        let switch_blocked = matches!(lock.try_write(), Err(TryLockError::WouldBlock));
        for release in releases { release.send(()).unwrap(); }
        for worker in workers { worker.join().unwrap().unwrap(); }
        assert!(concurrent, "all four readers must enter before decoding completes");
        assert!(switch_blocked, "switches must wait until cache writes complete");
        assert!(lock.try_write().is_ok());
    }

    #[test]
    fn raw_display_keeps_library_locked_through_cache_write() {
        let lock = Arc::new(RwLock::new(()));
        let current = Arc::new(Mutex::new("library-a".to_string()));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let worker_lock = lock.clone();
        let worker_current = current.clone();
        let worker = std::thread::spawn(move || {
            with_library_context(&worker_lock, "library-a", || Ok(worker_current.lock().unwrap().clone()), || {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                assert_eq!(*worker_current.lock().unwrap(), "library-a");
                Ok(())
            })
        });
        started_rx.recv().unwrap();
        assert!(matches!(lock.try_write(), Err(TryLockError::WouldBlock)));
        release_tx.send(()).unwrap();
        worker.join().unwrap().unwrap();
        let guard = lock.write().unwrap();
        *current.lock().unwrap() = "library-b".into();
        drop(guard);
        assert!(with_library_context(&lock, "library-a", || Ok(current.lock().unwrap().clone()), || Ok(())).is_err());
    }
}

#[cfg(test)]
mod culling_persistence_tests {
    use super::{set_file_culling_flag, set_file_rating, set_file_favorite};
    use crate::t_sqlite::{TEST_DB_PATH, clear_conn_pool, open_conn};

    struct TestDbDir(std::path::PathBuf);
    impl Drop for TestDbDir {
        fn drop(&mut self) {
            clear_conn_pool();
            TEST_DB_PATH.with(|path| path.replace(None));
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn set_file_culling_flag_rejects_missing_id_and_persists_valid_updates() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = TestDbDir(std::env::temp_dir().join(format!("lap-culling-test-{unique}")));
        std::fs::create_dir(&dir.0).unwrap();
        let db_path = dir.0.join("catalog.db");
        TEST_DB_PATH.with(|path| path.replace(Some(db_path.to_str().unwrap().into())));

        {
            let conn = open_conn().unwrap();
            conn.execute_batch(
                "CREATE TABLE afiles(id INTEGER PRIMARY KEY, culling_flag INTEGER NOT NULL DEFAULT 0, rating INTEGER NOT NULL DEFAULT 0, is_favorite INTEGER NOT NULL DEFAULT 0);
                 INSERT INTO afiles(id, culling_flag) VALUES (42, 0);",
            )
            .unwrap();
        }

        assert!(set_file_culling_flag(999, 2).is_err());
        assert!(set_file_rating(999, 5).is_err());
        assert!(set_file_favorite(999, true).is_err());
        assert_eq!(set_file_rating(42, 99).unwrap(), 1);
        assert_eq!(set_file_favorite(42, true).unwrap(), 1);
        assert_eq!(set_file_culling_flag(42, 2).unwrap(), 1);
        assert_eq!(set_file_culling_flag(42, 99).unwrap(), 1);

        let verify_conn = rusqlite::Connection::open(&db_path).unwrap();
        let persisted: i32 = verify_conn
            .query_row("SELECT culling_flag FROM afiles WHERE id = 42", [], |row| row.get(0))
            .unwrap();
        assert_eq!(persisted, 2);
        let (rating, favorite): (i32, bool) = verify_conn
            .query_row("SELECT rating, is_favorite FROM afiles WHERE id = 42", [], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap();
        assert_eq!(rating, 5);
        assert!(favorite);
    }

    #[test]
    fn capture_metadata_reset_restores_native_values_and_keeps_protection_bits() {
        let dir = std::env::temp_dir().join(format!(
            "lap-capture-reset-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let media = dir.join("photo.jpg");
        // Minimal JPEG with embedded XMP GPS (Tokyo: 35.68, 139.77) and DateTimeOriginal.
        let embedded_xmp = concat!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">",
            "<rdf:Description xmlns:exif=\"http://ns.adobe.com/exif/1.0/\">",
            "<exif:GPSLatitude>35,40.8N</exif:GPSLatitude>",
            "<exif:GPSLongitude>139,46.2E</exif:GPSLongitude>",
            "<exif:DateTimeOriginal>2024-05-01T10:00:00Z</exif:DateTimeOriginal>",
            "</rdf:Description></rdf:RDF></x:xmpmeta>",
        );
        let xmp_header = b"http://ns.adobe.com/xap/1.0/\0";
        let payload_len = (2 + xmp_header.len() + embedded_xmp.len()) as u16;
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        jpeg.extend_from_slice(&payload_len.to_be_bytes());
        jpeg.extend_from_slice(xmp_header);
        jpeg.extend_from_slice(embedded_xmp.as_bytes());
        jpeg.extend_from_slice(&[0xFF, 0xD9]);
        std::fs::write(&media, &jpeg).unwrap();

        // Sidecar overrides GPS to Paris (48.85, 2.35) and a different date.
        let sidecar = media.with_extension("xmp");
        std::fs::write(
            &sidecar,
            concat!(
                "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">",
                "<rdf:Description xmlns:exif=\"http://ns.adobe.com/exif/1.0/\">",
                "<exif:GPSLatitude>48,51.0N</exif:GPSLatitude>",
                "<exif:GPSLongitude>2,21.0E</exif:GPSLongitude>",
                "<exif:DateTimeOriginal>2025-01-15T12:00:00Z</exif:DateTimeOriginal>",
                "</rdf:Description></rdf:RDF></x:xmpmeta>",
            ),
        ).unwrap();

        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afolders(id INTEGER PRIMARY KEY, path TEXT);
             CREATE TABLE afiles(
                id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT, file_type INTEGER,
                created_at INTEGER, modified_at INTEGER, taken_date INTEGER,
                e_date_time TEXT, e_title TEXT, e_headline TEXT, e_artist TEXT, e_copyright TEXT, e_software TEXT,
                gps_latitude REAL, gps_longitude REAL, gps_altitude REAL,
                geo_name TEXT, geo_admin1 TEXT, geo_admin2 TEXT, geo_cc TEXT,
                e_sublocation TEXT, e_city TEXT, e_state TEXT, e_country TEXT, e_country_code TEXT,
                is_favorite INTEGER DEFAULT 0, rating INTEGER DEFAULT 0, culling_flag INTEGER DEFAULT 0,
                comments TEXT, has_tags INTEGER DEFAULT 0, live_photo_video_id INTEGER
             );
             CREATE TABLE atags(id INTEGER PRIMARY KEY, name TEXT, source TEXT, parent_id INTEGER);
             CREATE TABLE afile_tags(file_id INTEGER, tag_id INTEGER);",
        ).unwrap();
        crate::metadata::xmp::initialize(&conn).unwrap();
        conn.execute("INSERT INTO afolders(id, path) VALUES(1, ?1)", [dir.to_str().unwrap()]).unwrap();
        conn.execute(
            "INSERT INTO afiles(id, folder_id, name, file_type, created_at, modified_at) VALUES(1, 1, 'photo.jpg', 1, 1000, 1000)",
            [],
        ).unwrap();

        // Initial import picks up sidecar overrides (Paris + 2025 date).
        crate::metadata::xmp::import_with_system(
            1,
            media.to_str().unwrap(),
            &conn,
            crate::metadata::xmp::XmpImportMode::InitialScan,
            None,
            None,
            None,
        ).unwrap();
        let (lat_before, date_before): (Option<f64>, Option<i64>) = conn
            .query_row("SELECT gps_latitude, taken_date FROM afiles WHERE id=1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert!((lat_before.unwrap() - 48.85).abs() < 0.05);

        // Reset GPS only -> restores Tokyo (35.68), leaves date untouched, keeps GPS_BIT set.
        let reset_gps = super::CaptureMetadataChanges {
            date_mode: None,
            taken_date: None,
            date_offset_secs: None,
            gps_mode: Some("reset".into()),
            latitude: None,
            longitude: None,
            altitude: None,
        };
        let items = super::apply_capture_metadata_changes(&mut conn, &[1], &reset_gps).unwrap();
        assert!((items[0].gps_latitude.unwrap() - 35.68).abs() < 0.05);
        assert_eq!(items[0].taken_date, date_before);
        let dirty: i32 = conn.query_row("SELECT dirty FROM axmp_imports WHERE file_id=1", [], |r| r.get(0)).unwrap();
        assert_ne!(dirty & crate::metadata::schema::GPS_BIT, 0);
        assert_eq!(dirty & crate::metadata::schema::CAPTURE_DATE_BIT, 0);

        // Re-importing the stale sidecar must NOT overwrite the reset GPS back to Paris.
        crate::metadata::xmp::import_with_system(
            1,
            media.to_str().unwrap(),
            &conn,
            crate::metadata::xmp::XmpImportMode::RefreshNonDestructive,
            None,
            None,
            None,
        ).unwrap();
        let lat_after: Option<f64> = conn
            .query_row("SELECT gps_latitude FROM afiles WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert!((lat_after.unwrap() - 35.68).abs() < 0.05);

        // Batch reset fails before any write if any file fails native read (e.g. corrupt video).
        let bad_video = dir.join("broken.mp4");
        std::fs::write(&bad_video, b"not-a-valid-mp4").unwrap();
        conn.execute(
            "INSERT INTO afiles(id, folder_id, name, file_type, created_at, modified_at, gps_latitude, gps_longitude)
             VALUES(2, 1, 'broken.mp4', 2, 1000, 1000, 10.0, 20.0)",
            [],
        ).unwrap();
        conn.execute("UPDATE afiles SET gps_latitude = 11.0, gps_longitude = 22.0 WHERE id = 1", []).unwrap();
        let err = super::apply_capture_metadata_changes(&mut conn, &[1, 2], &reset_gps);
        assert!(err.is_err(), "expected batch reset to fail on unreadable video");
        let (lat1, lat2): (Option<f64>, Option<f64>) = (
            conn.query_row("SELECT gps_latitude FROM afiles WHERE id=1", [], |r| r.get(0)).unwrap(),
            conn.query_row("SELECT gps_latitude FROM afiles WHERE id=2", [], |r| r.get(0)).unwrap(),
        );
        assert_eq!(lat1, Some(11.0));
        assert_eq!(lat2, Some(10.0));
        let dirty2: Option<i32> = conn
            .query_row("SELECT dirty FROM axmp_imports WHERE file_id=2", [], |r| r.get(0))
            .ok();
        assert_eq!(dirty2, None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tag_match_query_and_cosine_similarity_behave_as_expected() {
        assert_eq!(super::tag_match_query("Sunset", None), "Sunset");
        assert_eq!(
            super::tag_match_query("Kingfisher", Some("Animals|Birds|Kingfisher")),
            "Birds Kingfisher"
        );
        assert_eq!(
            super::tag_match_query("京都", Some("旅行|日本|京都")),
            "日本 京都"
        );
        assert_eq!(super::tag_match_query("  ", Some("")), "");

        let a = [1.0f32, 0.0, 0.0];
        let b = [1.0f32, 0.0, 0.0];
        let c = [0.0f32, 1.0, 0.0];
        assert!((super::cosine_similarity_slices(&a, 1.0, &b, 1.0) - 1.0).abs() < 1e-6);
        assert!((super::cosine_similarity_slices(&a, 1.0, &c, 1.0)).abs() < 1e-6);
        assert_eq!(super::cosine_similarity_slices(&a, 0.0, &b, 1.0), 0.0);
    }
}
