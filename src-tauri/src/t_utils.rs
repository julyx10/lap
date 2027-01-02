/**
 * General utility functions.
 * project: Lap
 * author:  julyx10
 * date:    2024-08-08
 */
use crate::t_common;
use crate::metadata::apple_sidecar;
use crate::t_sqlite::{AFile, AFolder, AThumb, Album, FolderScanState, FolderSubfolderState};
use crate::t_raw_display::RawDisplayOptions;
use chrono::{DateTime, Local, TimeZone, Utc};
use once_cell::sync::Lazy;
use pinyin::ToPinyin;
use rstar::{AABB, PointDistance, RTree, RTreeObject};
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::Read;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
#[cfg(any(target_os = "macos", target_os = "windows"))]
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{Emitter, Manager, State};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use walkdir::WalkDir; // https://docs.rs/walkdir/2.5.0/walkdir/

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn path_exists(path: &str) -> bool {
    fs::symlink_metadata(path).is_ok()
}

pub fn directory_accessible(path: &str) -> bool {
    if !fs::metadata(path)
        .map(|metadata| metadata.is_dir())
        .unwrap_or(false)
    {
        return false;
    }

    match fs::read_dir(path) {
        Ok(mut entries) => !matches!(entries.next(), Some(Err(_))),
        Err(_) => false,
    }
}

pub fn trash_path(path: &str) -> Result<(), String> {
    let metadata = fs::metadata(path)
        .map_err(|_| format!("Path does not exist: {}", path))?;
    if !metadata.is_file() {
        return Err(format!("Trash only supports files: {}", path));
    }

    move_to_trash(path).map_err(|error| error.to_string())?;

    if path_exists(path) {
        return Err(format!(
            "Failed to move path to Trash. The path still exists on disk: {}",
            path
        ));
    }

    Ok(())
}

#[cfg(target_os = "macos")]
fn finder_script_safe_path(path: &str) -> bool {
    // trash 3.3.1's Finder backend interpolates the path into AppleScript
    // without escaping. Do not pass quotes, backslashes or control characters
    // to it; use NSFileManager for those names instead.
    !path.chars().any(|c| c == '"' || c == '\\' || c.is_control())
}

#[cfg(target_os = "macos")]
fn finder_trash_path(path: &Path) -> Option<PathBuf> {
    let canonical = path.parent()?.canonicalize().ok()?.join(path.file_name()?);
    canonical.to_str().is_some_and(finder_script_safe_path).then_some(canonical)
}

#[cfg(target_os = "macos")]
pub(crate) fn move_to_trash(path: &str) -> Result<(), trash::Error> {
    use trash::macos::{DeleteMethod, TrashContextExtMacos};

    // Finder records the original location for Put Back. NSFileManager is a
    // safe fallback when Automation is denied or the filename cannot be safely
    // interpolated into Finder's AppleScript.
    if let Some(canonical) = finder_trash_path(Path::new(path)) {
        let mut finder = trash::TrashContext::default();
        finder.set_delete_method(DeleteMethod::Finder);
        if finder.delete(canonical).is_ok() && !path_exists(path) {
            return Ok(());
        }
    }
    if !path_exists(path) {
        return Ok(());
    }
    let mut fallback = trash::TrashContext::default();
    fallback.set_delete_method(DeleteMethod::NsFileManager);
    fallback.delete(path)
}

#[cfg(all(not(target_os = "macos")))]
pub(crate) fn move_to_trash(path: &str) -> Result<(), trash::Error> {
    trash::delete(path)
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn move_folder_to_trash(path: &str) -> Result<(), trash::Error> {
    move_to_trash(path)
}

#[cfg(target_os = "windows")]
pub(crate) fn move_folder_to_trash(path: &str) -> Result<(), trash::Error> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        COPYENGINE_E_USER_CANCELLED, FOF_ALLOWUNDO, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
        FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation, IShellItem,
        SHCreateItemFromParsingName,
    };

    let absolute_path = std::path::absolute(path).map_err(|error| trash::Error::CouldNotAccess {
        target: format!("{path}: {error}"),
    })?;
    let wide_path: Vec<_> = absolute_path.as_os_str().encode_wide().chain([0]).collect();
    let windows_error = |error: windows::core::Error| trash::Error::Os {
        code: error.code().0,
        description: error.to_string(),
    };

    // The trash crate enumerates the directory tree on Windows. Queue a single
    // Shell item on an STA thread so Explorer recycles the folder as a unit.
    let operation = std::thread::Builder::new().spawn(move || unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(windows_error)?;
        let result = (|| {
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide_path.as_ptr()), None)?;
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
            operation.SetOperationFlags(
                FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOF_SILENT | FOF_NOERRORUI
                    | FOFX_EARLYFAILURE | FOF_WANTNUKEWARNING,
            )?;
            operation.DeleteItem(&item, None)?;
            operation.PerformOperations()?;
            if operation.GetAnyOperationsAborted()?.as_bool() {
                return Err(windows::core::Error::from_hresult(COPYENGINE_E_USER_CANCELLED));
            }
            Ok(())
        })();
        CoUninitialize();
        result.map_err(windows_error)
    }).map_err(|error| trash::Error::Unknown { description: error.to_string() })?;
    operation.join().map_err(|_| trash::Error::Unknown {
        description: "Windows folder recycle operation did not finish".into(),
    })?
}

pub fn delete_file_permanently(path: &str) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(|e| {
        format!(
            "Failed to read metadata before permanent delete: {} ({})",
            path, e
        )
    })?;

    if metadata.is_dir() {
        return Err(format!(
            "Permanent delete only supports files, not directories: {}",
            path
        ));
    }

    fs::remove_file(path)
        .map_err(|e| format!("Failed to permanently delete file: {} ({})", path, e))?;

    if path_exists(path) {
        return Err(format!(
            "Failed to permanently delete file. The path still exists on disk: {}",
            path
        ));
    }

    Ok(())
}

pub fn delete_folder_permanently(path: &str) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(|e| {
        format!(
            "Failed to read metadata before permanent delete: {} ({})",
            path, e
        )
    })?;

    if !metadata.is_dir() {
        return Err(format!(
            "Permanent folder delete only supports directories, not files: {}",
            path
        ));
    }

    fs::remove_dir_all(path)
        .map_err(|e| format!("Failed to permanently delete folder: {} ({})", path, e))?;

    if path_exists(path) {
        return Err(format!(
            "Failed to permanently delete folder. The path still exists on disk: {}",
            path
        ));
    }

    Ok(())
}

// reverse geocoder
#[cfg(test)]
pub struct GeoRecord {
    pub lat: f64,
    pub lon: f64,
    pub name: String,
    pub admin1: String,
    pub admin2: String,
    pub cc: String,
}

struct CityPoint {
    xyz: [f64; 3],
    idx: u32,
}

impl RTreeObject for CityPoint {
    type Envelope = AABB<[f64; 3]>;
    fn envelope(&self) -> Self::Envelope {
        AABB::from_point(self.xyz)
    }
}

impl PointDistance for CityPoint {
    fn distance_2(&self, point: &[f64; 3]) -> f64 {
        let dx = self.xyz[0] - point[0];
        let dy = self.xyz[1] - point[1];
        let dz = self.xyz[2] - point[2];
        dx * dx + dy * dy + dz * dz
    }
}

fn lat_lon_to_xyz(lat: f64, lon: f64) -> [f64; 3] {
    let lat = lat.to_radians();
    let lon = lon.to_radians();
    [lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()]
}

#[derive(Debug, Clone, Copy)]
struct CompactGeoRecord {
    lat: f32,
    lon: f32,
    geoname_id: u32,
    name_id: u32,
    admin1_id: u32,
    admin2_id: u32,
    cc_id: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct GeoRecordRef<'a> {
    pub lat: f64,
    pub lon: f64,
    #[allow(dead_code)]
    pub geoname_id: u32,
    pub name: &'a str,
    pub admin1: &'a str,
    pub admin2: &'a str,
    pub cc: &'a str,
}

pub struct ReverseGeocoder {
    string_offsets: Vec<u32>,
    string_blob: Vec<u8>,
    records: Vec<CompactGeoRecord>,
    tree: RTree<CityPoint>,
}

pub struct SearchResult<'a> {
    pub record: GeoRecordRef<'a>,
}

impl ReverseGeocoder {
    fn get_str(&self, id: u32) -> &str {
        let idx = id as usize;
        let start = *self.string_offsets.get(idx).unwrap_or(&0) as usize;
        let end = *self.string_offsets.get(idx + 1).unwrap_or(&0) as usize;
        if start >= end || end > self.string_blob.len() {
            return "";
        }
        std::str::from_utf8(&self.string_blob[start..end]).unwrap_or("")
    }

    fn record_ref(&self, r: &CompactGeoRecord) -> GeoRecordRef<'_> {
        GeoRecordRef {
            lat: r.lat as f64,
            lon: r.lon as f64,
            geoname_id: r.geoname_id,
            name: self.get_str(r.name_id),
            admin1: self.get_str(r.admin1_id),
            admin2: self.get_str(r.admin2_id),
            cc: self.get_str(r.cc_id),
        }
    }

    #[cfg(test)]
    fn from_records(input: Vec<GeoRecord>) -> ReverseGeocoder {
        // Reserve id 0 as empty string (offsets[0..1] = 0..0)
        let mut string_offsets = vec![0u32, 0u32];
        let mut string_blob = Vec::new();
        let mut intern = |s: &str| -> u32 {
            if s.is_empty() {
                return 0;
            }
            let id = (string_offsets.len() - 1) as u32;
            string_blob.extend_from_slice(s.as_bytes());
            string_offsets.push(string_blob.len() as u32);
            id
        };

        let mut records = Vec::with_capacity(input.len());
        let mut points = Vec::with_capacity(input.len());
        for r in input {
            let name_id = intern(&r.name);
            let admin1_id = intern(&r.admin1);
            let admin2_id = intern(&r.admin2);
            let cc_id = intern(&r.cc);
            points.push(CityPoint {
                xyz: lat_lon_to_xyz(r.lat, r.lon),
                idx: records.len() as u32,
            });
            records.push(CompactGeoRecord {
                lat: r.lat as f32,
                lon: r.lon as f32,
                geoname_id: 0,
                name_id,
                admin1_id,
                admin2_id,
                cc_id,
            });
        }
        ReverseGeocoder {
            string_offsets,
            string_blob,
            records,
            tree: RTree::bulk_load(points),
        }
    }

    pub fn new() -> ReverseGeocoder {
        use flate2::read::GzDecoder;
        use std::io::Read;

        let compressed = include_bytes!("../data/cities.bin.gz");
        let mut decoder = GzDecoder::new(&compressed[..]);
        let mut raw = Vec::with_capacity(6 * 1024 * 1024);
        decoder
            .read_to_end(&mut raw)
            .expect("failed to decompress cities.bin.gz");

        assert!(raw.len() >= 20 && &raw[0..4] == b"LAPG", "invalid cities.bin.gz header");
        let version = u16::from_le_bytes([raw[4], raw[5]]);
        assert_eq!(version, 1, "unsupported cities.bin.gz version");
        let record_count = u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]) as usize;
        let string_count = u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]) as usize;
        let blob_len = u32::from_le_bytes([raw[16], raw[17], raw[18], raw[19]]) as usize;

        let mut cursor = 20usize;
        let offsets_bytes = (string_count + 1) * 4;
        let mut string_offsets = Vec::with_capacity(string_count + 1);
        for chunk in raw[cursor..cursor + offsets_bytes].chunks_exact(4) {
            string_offsets.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        cursor += offsets_bytes;

        let string_blob = raw[cursor..cursor + blob_len].to_vec();
        cursor += blob_len;

        let mut records = Vec::with_capacity(record_count);
        let mut points = Vec::with_capacity(record_count);
        for chunk in raw[cursor..cursor + record_count * 28].chunks_exact(28) {
            let lat = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            let lon = f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
            let geoname_id = u32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);
            let name_id = u32::from_le_bytes([chunk[12], chunk[13], chunk[14], chunk[15]]);
            let admin1_id = u32::from_le_bytes([chunk[16], chunk[17], chunk[18], chunk[19]]);
            let admin2_id = u32::from_le_bytes([chunk[20], chunk[21], chunk[22], chunk[23]]);
            let cc_id = u32::from_le_bytes([chunk[24], chunk[25], chunk[26], chunk[27]]);
            points.push(CityPoint {
                xyz: lat_lon_to_xyz(lat as f64, lon as f64),
                idx: records.len() as u32,
            });
            records.push(CompactGeoRecord {
                lat,
                lon,
                geoname_id,
                name_id,
                admin1_id,
                admin2_id,
                cc_id,
            });
        }
        ReverseGeocoder {
            string_offsets,
            string_blob,
            records,
            tree: RTree::bulk_load(points),
        }
    }

    pub fn search(&self, loc: (f64, f64)) -> Option<SearchResult<'_>> {
        if self.tree.size() == 0 {
            return None;
        }
        if loc.0.is_nan() || loc.1.is_nan() {
            return None;
        }
        let query = lat_lon_to_xyz(loc.0, loc.1);
        // rstar 0.12 has an internal unwrap that can panic on certain tree states;
        // catch_unwind ensures the app survives even if the R-tree is corrupted.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.tree.nearest_neighbor(&query)
        }));
        match result {
            Ok(Some(nearest)) => Some(SearchResult {
                record: self.record_ref(&self.records[nearest.idx as usize]),
            }),
            Ok(None) => {
                eprintln!(
                    "Geocoder: no nearest neighbor found for ({}, {})",
                    loc.0, loc.1
                );
                None
            }
            Err(_) => {
                eprintln!(
                    "Geocoder: rstar nearest_neighbor panicked for ({}, {})",
                    loc.0, loc.1
                );
                None
            }
        }
    }

    pub fn search_by_name(&self, query: &str, limit: usize) -> Vec<GeoRecordRef<'_>> {
        let trimmed = query.trim().to_lowercase();
        if trimmed.is_empty() || limit == 0 {
            return Vec::new();
        }
        let tokens: Vec<&str> = trimmed
            .split(|c: char| c.is_whitespace() || c == ',' || c == '，')
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            return Vec::new();
        }
        let eq_ci = |haystack: &str, needle_lower: &str| {
            if haystack.is_ascii() && needle_lower.is_ascii() {
                haystack.eq_ignore_ascii_case(needle_lower)
            } else {
                haystack.to_lowercase() == needle_lower
            }
        };
        let starts_with_ci = |haystack: &str, needle_lower: &str| {
            if haystack.is_ascii() && needle_lower.is_ascii() {
                haystack.len() >= needle_lower.len()
                    && haystack.as_bytes()[..needle_lower.len()]
                        .eq_ignore_ascii_case(needle_lower.as_bytes())
            } else {
                haystack.to_lowercase().starts_with(needle_lower)
            }
        };
        let contains_ci = |haystack: &str, needle_lower: &str| {
            if needle_lower.is_empty() {
                return true;
            }
            if haystack.is_ascii() && needle_lower.is_ascii() {
                let nb = needle_lower.as_bytes();
                haystack
                    .as_bytes()
                    .windows(nb.len())
                    .any(|w| w.eq_ignore_ascii_case(nb))
            } else {
                haystack.to_lowercase().contains(needle_lower)
            }
        };
        let mut matches: Vec<(u8, usize, GeoRecordRef<'_>)> = Vec::new();
        for raw_record in &self.records {
            let record = self.record_ref(raw_record);
            let all_match = tokens.iter().all(|tok| {
                contains_ci(record.name, tok)
                    || contains_ci(record.admin1, tok)
                    || contains_ci(record.admin2, tok)
                    || eq_ci(record.cc, tok)
            });
            if !all_match {
                continue;
            }
            let rank = if eq_ci(record.name, &trimmed) {
                0
            } else if starts_with_ci(record.name, tokens[0]) {
                1
            } else if contains_ci(record.name, tokens[0]) {
                2
            } else {
                3
            };
            matches.push((rank, record.name.len(), record));
        }
        matches.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.name.cmp(&b.2.name))
                .then_with(|| a.2.cc.cmp(&b.2.cc))
        });
        matches.truncate(limit);
        matches.into_iter().map(|(_, _, r)| r).collect()
    }
}

pub static GEOCODER: Lazy<ReverseGeocoder> = Lazy::new(|| {
    println!("Initializing ReverseGeocoder...");
    ReverseGeocoder::new()
});

#[derive(serde::Deserialize, Default)]
struct GeoI18nMaps {
    #[serde(default)]
    a: std::collections::HashMap<String, String>,
    #[serde(default)]
    c: std::collections::HashMap<String, String>,
}

static GEO_I18N_CACHE: Lazy<std::sync::Mutex<Option<(String, GeoI18nMaps)>>> =
    Lazy::new(|| std::sync::Mutex::new(None));

fn normalize_geo_locale(locale: &str) -> &'static str {
    let lower = locale.trim().to_ascii_lowercase();
    match lower.as_str() {
        "zh-cn" | "zh-hans" | "zh" => "zh-CN",
        "zh-tw" | "zh-hk" | "zh-hant" => "zh-TW",
        "ar" => "ar",
        "cs" => "cs",
        "de" => "de",
        "es" => "es",
        "fr" => "fr",
        "hu" => "hu",
        "it" => "it",
        "ja" => "ja",
        "ko" => "ko",
        "nl" => "nl",
        "pl" => "pl",
        "pt" | "pt-br" | "pt-pt" => "pt",
        "ru" => "ru",
        "tr" => "tr",
        "uk" => "uk",
        "vi" => "vi",
        _ => {
            if let Some((base, _)) = lower.split_once('-') {
                match base {
                    "ar" => "ar",
                    "cs" => "cs",
                    "de" => "de",
                    "es" => "es",
                    "fr" => "fr",
                    "hu" => "hu",
                    "it" => "it",
                    "ja" => "ja",
                    "ko" => "ko",
                    "nl" => "nl",
                    "pl" => "pl",
                    "pt" => "pt",
                    "ru" => "ru",
                    "tr" => "tr",
                    "uk" => "uk",
                    "vi" => "vi",
                    _ => "",
                }
            } else {
                ""
            }
        }
    }
}

fn geo_i18n_gz_bytes(norm: &str) -> Option<&'static [u8]> {
    match norm {
        "ar" => Some(include_bytes!("../data/geo_i18n/ar.json.gz")),
        "cs" => Some(include_bytes!("../data/geo_i18n/cs.json.gz")),
        "de" => Some(include_bytes!("../data/geo_i18n/de.json.gz")),
        "es" => Some(include_bytes!("../data/geo_i18n/es.json.gz")),
        "fr" => Some(include_bytes!("../data/geo_i18n/fr.json.gz")),
        "hu" => Some(include_bytes!("../data/geo_i18n/hu.json.gz")),
        "it" => Some(include_bytes!("../data/geo_i18n/it.json.gz")),
        "ja" => Some(include_bytes!("../data/geo_i18n/ja.json.gz")),
        "ko" => Some(include_bytes!("../data/geo_i18n/ko.json.gz")),
        "nl" => Some(include_bytes!("../data/geo_i18n/nl.json.gz")),
        "pl" => Some(include_bytes!("../data/geo_i18n/pl.json.gz")),
        "pt" => Some(include_bytes!("../data/geo_i18n/pt.json.gz")),
        "ru" => Some(include_bytes!("../data/geo_i18n/ru.json.gz")),
        "tr" => Some(include_bytes!("../data/geo_i18n/tr.json.gz")),
        "uk" => Some(include_bytes!("../data/geo_i18n/uk.json.gz")),
        "vi" => Some(include_bytes!("../data/geo_i18n/vi.json.gz")),
        "zh-CN" => Some(include_bytes!("../data/geo_i18n/zh-CN.json.gz")),
        "zh-TW" => Some(include_bytes!("../data/geo_i18n/zh-TW.json.gz")),
        _ => None,
    }
}

pub fn load_geo_i18n_json(locale: &str) -> String {
    use flate2::read::GzDecoder;
    use std::io::Read;

    let norm = normalize_geo_locale(locale);
    let Some(bytes) = geo_i18n_gz_bytes(norm) else {
        return "{\"a\":{},\"c\":{}}".to_string();
    };
    let mut decoder = GzDecoder::new(bytes);
    let mut out = String::new();
    if decoder.read_to_string(&mut out).is_ok() {
        out
    } else {
        "{\"a\":{},\"c\":{}}".to_string()
    }
}

impl ReverseGeocoder {
    pub fn search_by_name_localized(
        &self,
        query: &str,
        limit: usize,
        locale: Option<&str>,
    ) -> Vec<GeoRecordRef<'_>> {
        let norm = locale.map(normalize_geo_locale).unwrap_or("");
        if norm.is_empty() {
            return self.search_by_name(query, limit);
        }
        let trimmed = query.trim().to_lowercase();
        if trimmed.is_empty() || limit == 0 {
            return Vec::new();
        }
        let tokens: Vec<&str> = trimmed
            .split(|c: char| c.is_whitespace() || c == ',' || c == '，')
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            return Vec::new();
        }

        let mut cache = GEO_I18N_CACHE.lock().unwrap();
        let needs_load = match cache.as_ref() {
            Some((cached_locale, _)) => cached_locale != norm,
            None => true,
        };
        if needs_load {
            let json_str = load_geo_i18n_json(norm);
            let parsed: GeoI18nMaps = serde_json::from_str(&json_str).unwrap_or_default();
            *cache = Some((norm.to_string(), parsed));
        }
        let maps = &cache.as_ref().unwrap().1;

        let contains_ci = |haystack: &str, needle_lower: &str| {
            if needle_lower.is_empty() {
                return true;
            }
            if haystack.is_ascii() && needle_lower.is_ascii() {
                let nb = needle_lower.as_bytes();
                haystack
                    .as_bytes()
                    .windows(nb.len())
                    .any(|w| w.eq_ignore_ascii_case(nb))
            } else {
                haystack.to_lowercase().contains(needle_lower)
            }
        };
        let eq_ci = |haystack: &str, needle_lower: &str| {
            if haystack.is_ascii() && needle_lower.is_ascii() {
                haystack.eq_ignore_ascii_case(needle_lower)
            } else {
                haystack.to_lowercase() == needle_lower
            }
        };
        let starts_with_ci = |haystack: &str, needle_lower: &str| {
            if haystack.is_ascii() && needle_lower.is_ascii() {
                haystack.len() >= needle_lower.len()
                    && haystack.as_bytes()[..needle_lower.len()]
                        .eq_ignore_ascii_case(needle_lower.as_bytes())
            } else {
                haystack.to_lowercase().starts_with(needle_lower)
            }
        };

        let mut key_buf = String::with_capacity(64);
        let mut matches: Vec<(u8, usize, GeoRecordRef<'_>)> = Vec::new();
        for raw_record in &self.records {
            let record = self.record_ref(raw_record);
            key_buf.clear();
            key_buf.push_str(record.cc);
            key_buf.push('|');
            key_buf.push_str(record.name);
            let loc_city = maps.c.get(&key_buf).map(String::as_str).unwrap_or("");

            key_buf.clear();
            key_buf.push_str(record.cc);
            key_buf.push('|');
            key_buf.push_str(record.admin1);
            let loc_admin1 = maps.a.get(&key_buf).map(String::as_str).unwrap_or("");

            let all_match = tokens.iter().all(|tok| {
                contains_ci(record.name, tok)
                    || (!loc_city.is_empty() && contains_ci(loc_city, tok))
                    || contains_ci(record.admin1, tok)
                    || (!loc_admin1.is_empty() && contains_ci(loc_admin1, tok))
                    || contains_ci(record.admin2, tok)
                    || eq_ci(record.cc, tok)
            });
            if !all_match {
                continue;
            }
            let rank = if eq_ci(record.name, &trimmed)
                || (!loc_city.is_empty() && eq_ci(loc_city, &trimmed))
            {
                0
            } else if starts_with_ci(record.name, tokens[0])
                || (!loc_city.is_empty() && starts_with_ci(loc_city, tokens[0]))
            {
                1
            } else if contains_ci(record.name, tokens[0])
                || (!loc_city.is_empty() && contains_ci(loc_city, tokens[0]))
            {
                2
            } else {
                3
            };
            matches.push((rank, record.name.len(), record));
        }
        matches.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.name.cmp(&b.2.name))
                .then_with(|| a.2.cc.cmp(&b.2.cc))
        });
        matches.truncate(limit);
        matches.into_iter().map(|(_, _, r)| r).collect()
    }
}

// #[cfg(target_os = "windows")]
// use std::os::windows::fs::MetadataExt; // Windows-specific extensions

#[derive(serde::Serialize)]
pub struct PackageInfo {
    name: String,
    version: String,
    commit_hash: Option<String>,
    description: String,
    authors: Vec<String>,
    repository: Option<String>,
    license: Option<String>,
    homepage: Option<String>,
}

impl PackageInfo {
    pub fn new(commit_hash: &str) -> Self {
        Self {
            name: env!("CARGO_PKG_NAME").to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            commit_hash: (!commit_hash.is_empty()).then(|| commit_hash.to_string()),
            description: env!("CARGO_PKG_DESCRIPTION").to_string(),
            authors: env!("CARGO_PKG_AUTHORS")
                .split(':')
                .map(|s| s.to_string())
                .collect(),
            repository: option_env!("CARGO_PKG_REPOSITORY").map(|s| s.to_string()),
            license: option_env!("CARGO_PKG_LICENSE").map(|s| s.to_string()),
            homepage: option_env!("CARGO_PKG_HOMEPAGE").map(|s| s.to_string()),
        }
    }
}

/// FileNode struct to represent a file system node
#[derive(serde::Serialize)]
pub struct FileNode {
    id: Option<i64>, // unique id(in database)
    name: String,    // folder name
    path: String,    // folder path
    created_at: Option<i64>,
    modified_at: Option<i64>,
    is_dir: bool, // is directory
    is_expanded: bool,
    has_subfolders: bool,
    is_favorite: bool,
    is_excluded_from_search: bool,
    is_unscanned: bool,
    children: Option<Vec<Self>>,
}

impl FileNode {
    /// Create a new FileNode
    fn new(
        path: &str,
        is_dir: bool,
        is_expanded: bool,
        created_at: Option<i64>,
        modified_at: Option<i64>,
    ) -> Self {
        FileNode {
            id: None,
            name: get_file_name(path),
            path: path.to_string(),
            created_at,
            modified_at,
            is_dir,
            is_expanded,
            has_subfolders: false,
            is_favorite: false,
            is_excluded_from_search: false,
            is_unscanned: false,
            children: None,
        }
    }

    /// Read folders from a path and build a FileNode
    pub fn build_nodes(path: &str, is_recursive: bool, sort: i64) -> Result<Self, String> {
        let root_path = Path::new(&path);

        // Check if the path exists and is a directory
        if !root_path.exists() {
            return Err(format!("Path does not exist: {}", path));
        }

        if !root_path.is_dir() {
            return Err(format!("Path is not a directory: {}", path));
        }

        // Create the root FileNode
        let root_meta = fs::metadata(root_path).ok();
        let mut root_node = FileNode::new(
            path,
            root_path.is_dir(),
            false,
            root_meta
                .as_ref()
                .and_then(|m| systemtime_to_timestamp(m.created().ok())),
            root_meta
                .as_ref()
                .and_then(|m| systemtime_to_timestamp(m.modified().ok())),
        );

        // Recursively read subfolders and files
        let album = Album::get_all_albums()?.into_iter()
            .filter(|album| root_path.starts_with(&album.path))
            .max_by_key(|album| Path::new(&album.path).components().count());
        root_node.children = Some(Self::recurse_nodes(root_path, is_recursive, sort, album.as_ref())?);
        root_node.has_subfolders = root_node
            .children
            .as_ref()
            .is_some_and(|children| !children.is_empty());

        let mut paths = vec![root_node.path.clone()];
        if let Some(children) = &root_node.children {
            Self::collect_paths(children, &mut paths);
        }
        let flags = AFolder::get_flags_many(&paths).unwrap_or_else(|error| {
            eprintln!("Failed to read folder flags: {}", error);
            HashMap::new()
        });
        let deferred = match album.as_ref() {
            Some(album) if album.last_scan_time.unwrap_or(0) == 0 =>
                FolderScanState::deferred_albums()?.contains(&album.id.unwrap_or(0)),
            _ => false,
        };
        root_node.apply_flags(&flags, deferred);

        Ok(root_node)
    }

    fn collect_paths(nodes: &[Self], paths: &mut Vec<String>) {
        for node in nodes {
            paths.push(node.path.clone());
            if let Some(children) = &node.children {
                Self::collect_paths(children, paths);
            }
        }
    }

    fn apply_flags(&mut self, flags: &HashMap<String, (i64, bool, bool, bool)>, deferred: bool) {
        self.is_unscanned = deferred;
        if let Some((id, favorite, excluded, scanned)) = flags.get(&self.path) {
            self.id = Some(*id);
            self.is_unscanned = deferred && !scanned;
            self.is_favorite = *favorite;
            self.is_excluded_from_search = *excluded;
        }
        if let Some(children) = self.children.as_mut() {
            for child in children {
                child.apply_flags(flags, deferred);
            }
        }
    }

    /// Recurse sub-folders
    fn recurse_nodes(path: &Path, is_recursive: bool, sort: i64, album: Option<&Album>) -> Result<Vec<Self>, String> {
        let mut nodes: Vec<FileNode> = Vec::new();
        let mut sync_timestamps: Vec<Option<i64>> = Vec::new();

        for entry in WalkDir::new(path)
            .min_depth(1)
            .max_depth(1)
            .into_iter()
            .filter_entry(|entry| is_visible_or_root(entry) && !album.is_some_and(|album| album.excludes_path(entry.path())))
        {
            let entry = entry.map_err(|e| e.to_string())?;
            let entry_path = entry.path();
            let path_str = entry_path.to_string_lossy().to_string();

            if entry.file_type().is_dir() {
                let metadata = fs::metadata(entry_path).ok();
                let sync_ts = metadata.as_ref().and_then(folder_sync_timestamp);
                let mut node = FileNode::new(
                    &path_str,
                    true,
                    false,
                    metadata
                        .as_ref()
                        .and_then(|m| systemtime_to_timestamp(m.created().ok())),
                    metadata
                        .as_ref()
                        .and_then(|m| systemtime_to_timestamp(m.modified().ok())),
                );

                if is_recursive {
                    node.children = Some(Self::recurse_nodes(entry_path, is_recursive, sort, album)?);
                    node.has_subfolders = node
                        .children
                        .as_ref()
                        .is_some_and(|children| !children.is_empty());
                }

                nodes.push(node);
                sync_timestamps.push(sync_ts);
            }
        }

        if !is_recursive {
            Self::hydrate_subfolder_states(&mut nodes, &sync_timestamps);
        }

        match sort {
            1 => nodes.sort_by(|a, b| {
                natural_sort_key(&b.name.to_lowercase())
                    .cmp(&natural_sort_key(&a.name.to_lowercase()))
            }),
            2 => nodes.sort_by(|a, b| {
                a.modified_at
                    .or(a.created_at)
                    .unwrap_or(0)
                    .cmp(&b.modified_at.or(b.created_at).unwrap_or(0))
            }),
            3 => nodes.sort_by(|a, b| {
                b.modified_at
                    .or(b.created_at)
                    .unwrap_or(0)
                    .cmp(&a.modified_at.or(a.created_at).unwrap_or(0))
            }),
            _ => nodes.sort_by(|a, b| {
                natural_sort_key(&a.name.to_lowercase())
                    .cmp(&natural_sort_key(&b.name.to_lowercase()))
            }),
        }
        Ok(nodes)
    }

    /// Resolve direct-child state from the cache in one database query.  A
    /// shallow directory read is only needed when a folder has changed since
    /// it was indexed (or has not yet been indexed).
    fn hydrate_subfolder_states(nodes: &mut [Self], sync_timestamps: &[Option<i64>]) {
        let paths = nodes.iter().map(|node| node.path.clone()).collect::<Vec<_>>();
        let cached = FolderSubfolderState::get_many(&paths).unwrap_or_else(|error| {
            eprintln!("Failed to read folder subfolder-state cache: {}", error);
            HashMap::new()
        });
        for (node, sync_ts) in nodes.iter_mut().zip(sync_timestamps.iter().copied()) {
            let cached_state = cached.get(&node.path);
            if let (Some(current_ts), Some(state)) = (sync_ts, cached_state) {
                if state.modified_at == Some(current_ts) {
                    node.has_subfolders = state.has_subfolders;
                    continue;
                }
            }

            // An unreadable directory is not known to be a leaf. Keep its
            // expand control available so a transient permission or network
            // error does not make the branch inaccessible from the sidebar.
            node.has_subfolders = detect_visible_subfolder(Path::new(&node.path)).unwrap_or(true);
        }
    }
}

/// True when the file name starts with `.` (Unix dotfile convention).
/// Non-UTF-8 names are silently treated as not-hidden.
fn is_dotfile(name: &std::ffi::OsStr) -> bool {
    name.to_str().map(|s| s.starts_with('.')).unwrap_or(false)
}

/// True on Windows when `FILE_ATTRIBUTE_HIDDEN` is set; always false on other platforms.
#[cfg(target_os = "windows")]
fn has_hidden_attribute(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    (metadata.file_attributes() & FILE_ATTRIBUTE_HIDDEN) != 0
}

#[cfg(not(target_os = "windows"))]
fn has_hidden_attribute(_metadata: &std::fs::Metadata) -> bool {
    false
}

/// True on Windows for a cloud-only placeholder (OneDrive Files On-Demand):
/// reading its content downloads it, reading this attribute does not.
#[cfg(target_os = "windows")]
pub fn is_cloud_only(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    windows_content_is_offline(metadata.file_attributes())
}

#[cfg(any(target_os = "windows", test))]
fn windows_content_is_offline(attributes: u32) -> bool {
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    attributes & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

#[cfg(target_os = "macos")]
pub fn is_cloud_only(metadata: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    (metadata.st_flags() & SF_DATALESS) != 0
}

// Other platforms have no supported placeholder detection yet.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn is_cloud_only(_metadata: &std::fs::Metadata) -> bool {
    false
}

/// True when reading the file's content cannot trigger a cloud download.
/// Reads the live attributes, never the catalog's stored state.
pub fn content_readable(path: &str) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && !is_cloud_only(&m))
}

/// True for an existing cloud-only file (live attributes).
pub fn is_cloud_only_path(path: &str) -> bool {
    std::fs::metadata(path).is_ok_and(|m| is_cloud_only(&m))
}

pub(crate) fn online_only_message(path: &Path) -> String {
    format!("File is online-only. Download it in your cloud storage app first: {}", path.display())
}

pub(crate) fn require_local_content(path: &Path) -> std::io::Result<()> {
    if is_cloud_only(&fs::metadata(path)?) {
        return Err(std::io::Error::other(online_only_message(path)));
    }
    Ok(())
}

pub(crate) fn open_local_content(path: &Path) -> std::io::Result<fs::File> {
    require_local_content(path)?;
    fs::File::open(path)
}

pub fn is_hidden(entry: &walkdir::DirEntry) -> bool {
    is_dotfile(entry.file_name())
        || entry
            .metadata()
            .ok()
            .map_or(false, |m| has_hidden_attribute(&m))
}

/// Predicate for `WalkDir::filter_entry`. Always keeps the walk root (depth 0)
/// so an explicitly-selected NTFS volume root — which can report
/// `Hidden | System` attributes — is still traversed. Hidden filtering applies
/// only below the root.
pub fn is_visible_or_root(entry: &walkdir::DirEntry) -> bool {
    entry.depth() == 0 || !is_hidden(entry)
}

/// Hidden-file check for `std::fs::DirEntry` (used by fs::read_dir callers).
/// Note: `file_name()` returns an owned `OsString` (unlike `walkdir::DirEntry`'s `&OsStr`).
pub fn is_fs_entry_hidden(entry: &std::fs::DirEntry) -> bool {
    is_dotfile(&entry.file_name())
        || entry
            .metadata()
            .ok()
            .map_or(false, |m| has_hidden_attribute(&m))
}

/// Detect whether a directory contains a visible direct subdirectory.
/// This is only used to fill a missing or stale cache entry.
pub fn detect_visible_subfolder(path: &Path) -> std::io::Result<bool> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry
            .file_type()
            .map(|file_type| file_type.is_dir())
            .unwrap_or(false)
            && !is_fs_entry_hidden(&entry)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

// file metadata struct
#[derive(serde::Serialize)]
pub struct FileInfo {
    pub file_path: String,
    pub file_name: String,
    pub file_type: Option<String>, // file type (dir, file)
    pub created: Option<i64>,
    pub modified: Option<i64>, // modified date as a timestamp
    pub file_size: i64,
    pub inode: u64,
}

impl FileInfo {
    /// Get file info from a folder/file path.
    pub fn new(file_path: &str) -> Result<Self, String> {
        // Convert the string path into a Path object
        let path = Path::new(file_path);
        let metadata = fs::metadata(path).map_err(|e| e.to_string())?;
        Ok(Self::from_metadata_and_file(file_path, &metadata, None))
    }

    /// Build `FileInfo` from already-fetched `fs::Metadata` and an optional
    /// open `fs::File` handle. Reuses `metadata.ino()` on Unix and
    /// `GetFileInformationByHandle` on Windows to avoid redundant `stat` and
    /// `CreateFileW` calls during directory scanning.
    pub fn from_metadata_and_file(
        file_path: &str,
        metadata: &fs::Metadata,
        open_file: Option<&fs::File>,
    ) -> Self {
        #[cfg(unix)]
        let inode = {
            let _ = open_file;
            use std::os::unix::fs::MetadataExt;
            metadata.ino()
        };

        #[cfg(windows)]
        let inode = open_file
            .and_then(file_id_from_file)
            .or_else(|| file_id(Path::new(file_path)))
            .unwrap_or(0);

        FileInfo {
            file_path: file_path.to_string(),
            file_name: get_file_name(file_path),
            file_type: metadata.file_type().is_dir().then(|| "dir".to_string()),
            created: systemtime_to_timestamp(metadata.created().ok()),
            modified: systemtime_to_timestamp(metadata.modified().ok()),
            file_size: metadata.len() as i64,
            inode,
        }
    }
}

/// Return a stable filesystem identifier for rename detection.
#[cfg(windows)]
fn file_id_from_file(file: &fs::File) -> Option<u64> {
    use std::os::windows::io::AsRawHandle;
    use win32_imports::*;

    let handle = file.as_raw_handle() as HANDLE;
    unsafe {
        let mut info = core::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>();
        if GetFileInformationByHandle(handle, &mut info) == 0 {
            return None;
        }
        Some(((info.nFileIndexHigh as u64) << 32) | (info.nFileIndexLow as u64))
    }
}

fn file_id(path: &Path) -> Option<u64> {
    file_identity(path).map(|(_, id)| id)
}

#[cfg(unix)]
pub(crate) fn file_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

#[cfg(windows)]
pub(crate) fn file_identity(path: &Path) -> Option<(u64, u64)> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use win32_imports::*;

    let path_wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let handle = CreateFileW(
            path_wide.as_ptr(),
            0,   // dwDesiredAccess — 0 is sufficient for metadata
            0x7, // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
            core::ptr::null_mut(),
            3,           // OPEN_EXISTING
            0x0200_0000, // FILE_FLAG_BACKUP_SEMANTICS (required for directories)
            core::ptr::null_mut(), // null template HANDLE
        );
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut info = core::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>();
        let ok = GetFileInformationByHandle(handle, &mut info);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
        Some((info.dwVolumeSerialNumber as u64,
            ((info.nFileIndexHigh as u64) << 32) | (info.nFileIndexLow as u64)))
    }
}

#[cfg(windows)]
mod win32_imports {
    #![allow(non_camel_case_types, non_snake_case, unused)]

    pub type HANDLE = isize;

    #[repr(C)]
    pub struct FILETIME {
        pub dwLowDateTime: u32,
        pub dwHighDateTime: u32,
    }

    #[repr(C)]
    pub struct BY_HANDLE_FILE_INFORMATION {
        pub dwFileAttributes: u32,
        pub ftCreationTime: FILETIME,
        pub ftLastAccessTime: FILETIME,
        pub ftLastWriteTime: FILETIME,
        pub dwVolumeSerialNumber: u32,
        pub nFileSizeHigh: u32,
        pub nFileSizeLow: u32,
        pub nNumberOfLinks: u32,
        pub nFileIndexHigh: u32,
        pub nFileIndexLow: u32,
    }

    pub const INVALID_HANDLE_VALUE: HANDLE = -1isize;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateFileW(
            lpFileName: *const u16,
            dwDesiredAccess: u32,
            dwShareMode: u32,
            lpSecurityAttributes: *mut core::ffi::c_void,
            dwCreationDisposition: u32,
            dwFlagsAndAttributes: u32,
            hTemplateFile: *mut core::ffi::c_void,
        ) -> HANDLE;

        pub fn GetFileInformationByHandle(
            hFile: HANDLE,
            lpFileInformation: *mut BY_HANDLE_FILE_INFORMATION,
        ) -> i32;

        pub fn CloseHandle(hObject: HANDLE) -> i32;

    }
}

pub fn authorize_directory_scope(
    app_handle: &tauri::AppHandle,
    dir_path: &str,
) -> Result<(), String> {
    app_handle
        .state::<tauri::Scopes>()
        .allow_directory(dir_path, true)
        .map_err(|e| format!("Failed to authorize directory '{}': {}", dir_path, e))
}

#[derive(Clone, Default, Serialize)]
pub(crate) struct RelinkProgress {
    checked: u64,
    matched: u64,
    changed: u64,
    missing: u64,
    added: u64,
}

static RELINK_CHECKS: Lazy<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

pub(crate) fn cancel_album_relink(request_id: &str) {
    if let Some(cancel) = RELINK_CHECKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(request_id)
    {
        cancel.store(true, std::sync::atomic::Ordering::Release);
    }
}

// One catalog map, a bounded queue, and four metadata readers. No disk-file list is retained.
fn compare_relink_directory(
    catalog: crate::t_sqlite::RelinkCatalog,
    album: &Album,
    target: &Path,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &(impl Fn(RelinkProgress) -> Result<(), String> + Sync),
) -> Result<RelinkProgress, String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let state = Mutex::new((
        catalog.entries,
        RelinkProgress {
            missing: catalog.unmatched,
            ..Default::default()
        },
        Instant::now(),
        None::<String>,
    ));
    let failed = AtomicBool::new(false);
    let (sender, receiver) = std::sync::mpsc::sync_channel::<PathBuf>(64);
    let receiver = Mutex::new(receiver);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            let (receiver, state, failed) = (&receiver, &state, &failed);
            scope.spawn(move || loop {
                let path = match receiver.lock().unwrap_or_else(|e| e.into_inner()).recv() {
                    Ok(path) => path,
                    Err(_) => break,
                };
                if cancel.load(Ordering::Acquire) || failed.load(Ordering::Acquire) {
                    continue;
                }
                let metadata = fs::metadata(&path);
                let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                match metadata {
                    Ok(metadata) if metadata.is_file() => {
                        let relative = path
                            .strip_prefix(target)
                            .expect("walked path belongs to target");
                        if let Some(sizes) = state.0.remove(relative) {
                            for size in sizes {
                                if metadata.len() == size {
                                    state.1.matched += 1;
                                } else {
                                    state.1.changed += 1;
                                }
                            }
                        } else {
                            state.1.added += 1;
                        }
                        state.1.checked += 1;
                        if state.2.elapsed() >= Duration::from_millis(100) {
                            if let Err(error) = progress(state.1.clone()) {
                                state.3 = Some(error);
                                failed.store(true, Ordering::Release);
                            }
                            state.2 = Instant::now();
                        }
                    }
                    _ => {
                        state.3 = Some("album.relink.errors.unavailable".into());
                        failed.store(true, Ordering::Release);
                    }
                }
            });
        }
        for entry in WalkDir::new(target).follow_links(false).max_open(16) {
            if cancel.load(Ordering::Acquire) || failed.load(Ordering::Acquire) {
                break;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    state.lock().unwrap_or_else(|e| e.into_inner()).3 =
                        Some("album.relink.errors.unavailable".into());
                    break;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }
            let relative = entry
                .path()
                .strip_prefix(target)
                .expect("walked path belongs to target");
            let indexed = state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .0
                .contains_key(relative);
            if !indexed {
                let kind = entry.path().to_str().and_then(get_file_type);
                if !kind.is_some_and(|kind| album.allows_file_type(kind))
                    || Album::path_is_excluded(target, &album.excluded_folders, entry.path())
                {
                    continue;
                }
            }
            if sender.send(entry.into_path()).is_err() {
                break;
            }
        }
        drop(sender);
    });
    if cancel.load(Ordering::Acquire) {
        return Err("album.relink.errors.cancelled".into());
    }
    let (remaining, mut result, _, error) = state.into_inner().unwrap_or_else(|e| e.into_inner());
    if let Some(error) = error {
        return Err(error);
    }
    result.missing += remaining
        .values()
        .map(|sizes| sizes.len() as u64)
        .sum::<u64>();
    progress(result.clone())?;
    Ok(result)
}

pub(crate) fn strip_windows_verbatim_prefix(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{}", rest));
        }
        if let Some(rest) = raw.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
        path
    }
    #[cfg(not(windows))]
    {
        path
    }
}

pub(crate) fn strip_path_prefix_platform(path: &Path, base: &Path) -> Option<PathBuf> {
    if let Ok(rel) = path.strip_prefix(base) {
        return Some(rel.to_path_buf());
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let path_comps: Vec<_> = path.components().collect();
        let base_comps: Vec<_> = base.components().collect();
        if base_comps.len() > path_comps.len() {
            return None;
        }
        for (p, b) in path_comps.iter().zip(base_comps.iter()) {
            if p.as_os_str().to_string_lossy().to_lowercase()
                != b.as_os_str().to_string_lossy().to_lowercase()
            {
                return None;
            }
        }
        let mut rel = PathBuf::new();
        for comp in &path_comps[base_comps.len()..] {
            rel.push(comp.as_os_str());
        }
        Some(rel)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

// Filesystem preflight may wait on an offline NAS. Never run it under library/writer locks.
pub(crate) fn validate_relink_location(
    expected_path: &str,
    target: &str,
    locations: &[String],
) -> Result<PathBuf, String> {
    let target = strip_windows_verbatim_prefix(
        fs::canonicalize(target).map_err(|_| "album.relink.errors.unavailable")?,
    );
    if !target.is_dir() {
        return Err("album.relink.errors.unavailable".into());
    }
    fs::read_dir(&target).map_err(|_| "album.relink.errors.unavailable")?;
    let old = fs::canonicalize(expected_path)
        .map(strip_windows_verbatim_prefix)
        .unwrap_or_else(|_| strip_windows_verbatim_prefix(PathBuf::from(expected_path)));
    if strip_path_prefix_platform(&target, &old).is_some_and(|r| r.as_os_str().is_empty()) {
        return Err("album.relink.errors.same".into());
    }
    for path in locations {
        let other = fs::canonicalize(path)
            .map(strip_windows_verbatim_prefix)
            .unwrap_or_else(|_| strip_windows_verbatim_prefix(PathBuf::from(path)));
        if strip_path_prefix_platform(&target, &other).is_some()
            || strip_path_prefix_platform(&other, &target).is_some()
        {
            return Err("album.relink.errors.overlap".into());
        }
    }
    Ok(target)
}

pub(crate) fn preview_album_relink(
    library_id: &str,
    album_id: i64,
    expected_path: &str,
    target: Option<&str>,
    request_id: &str,
    progress: impl Fn(RelinkProgress) -> Result<(), String> + Sync,
) -> Result<serde_json::Value, String> {
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    RELINK_CHECKS
        .lock()
        .map_err(|_| "album.relink.errors.failed")?
        .insert(request_id.to_owned(), cancel.clone());
    let result = (|| {
        progress(RelinkProgress::default())?;
        let (catalog, album, locations) = crate::t_cmds::with_current_library(library_id, || {
            let conn = crate::t_sqlite::open_conn()?;
            let catalog = Album::relink_catalog(&conn, album_id, expected_path, target.is_some())?;
            let album = Album::get_album_by_id(album_id)?;
            let locations = Album::relink_locations(&conn, album_id, expected_path)?;
            Ok((catalog, album, locations))
        })?;
        let Some(target) = target else {
            return Ok(
                serde_json::json!({"files":catalog.files,"folders":catalog.folders,"size":catalog.size}),
            );
        };
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err("album.relink.errors.cancelled".into());
        }
        let target = validate_relink_location(expected_path, target, &locations)?;
        let result = compare_relink_directory(catalog, &album, &target, &cancel, &progress)?;
        Ok(
            serde_json::json!({"target":target,"checked":result.checked,"matched":result.matched,"changed":result.changed,"missing":result.missing,"added":result.added}),
        )
    })();
    RELINK_CHECKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(request_id);
    result
}

pub(crate) fn relink_album(
    app_handle: &tauri::AppHandle,
    library_id: &str,
    album_id: i64,
    expected_path: &str,
    target: &str,
) -> Result<Album, String> {
    let locations = crate::t_cmds::with_current_library(library_id, || {
        let conn = crate::t_sqlite::open_conn()?;
        Album::relink_locations(&conn, album_id, expected_path)
    })?;
    let target = validate_relink_location(expected_path, target, &locations)?;
    let target = target.to_str().ok_or("album.relink.errors.unavailable")?;
    authorize_directory_scope(app_handle, target).map_err(|_| "album.relink.errors.unavailable")?;
    let (mut album, generation) = {
        let _scan = AlbumScanGuard::acquire(album_id).map_err(|_| "album.relink.errors.scan")?;
        let _library = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK
            .write()
            .map_err(|e| e.to_string())?;
        if crate::t_config::current_library_id()? != library_id {
            return Err("album.relink.errors.changed".into());
        }
        if index_marker_path(library_id, album_id)?.exists() {
            return Err("album.relink.errors.scan".into());
        }
        let _activity = crate::metadata::files::SidecarLease::write()?;
        let mut conn = crate::t_sqlite::open_conn()?;
        Album::apply_relink(&mut conn, album_id, expected_path, target, &locations)?;
        (
            Album::get_album_by_id(album_id)?,
            album_accessibility_generation(),
        )
    };
    refresh_album_accessibility_if_current(&mut album, generation);
    Ok(album)
}

pub fn restore_album_scopes(app_handle: &tauri::AppHandle) -> Result<(), String> {
    let albums = Album::get_all_albums()?;

    for album in albums {
        authorize_directory_scope(app_handle, &album.path)?;
    }

    Ok(())
}

fn normalize_external_app_name(name: &str) -> String {
    let known_suffixes = [
        ".appimage",
        ".desktop",
        ".bundle",
        ".app",
        ".exe",
        ".lnk",
        ".cmd",
        ".bat",
    ];

    let trimmed_name = name.trim();
    let lower_name = trimmed_name.to_lowercase();
    for suffix in known_suffixes {
        if lower_name.ends_with(suffix) {
            let trimmed = &trimmed_name[..trimmed_name.len() - suffix.len()];
            return trimmed.to_string();
        }
    }

    trimmed_name.to_string()
}

fn fallback_external_app_name(app_path: &str) -> String {
    let clean_path = app_path.trim().trim_end_matches(['/', '\\']);
    let fallback = Path::new(clean_path)
        .file_name()
        .or_else(|| Path::new(clean_path).file_stem())
        .and_then(|name| name.to_str())
        .unwrap_or(clean_path);

    normalize_external_app_name(fallback)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn command_stdout(mut command: Command) -> Option<String> {
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if stdout.is_empty() || stdout == "(null)" {
        None
    } else {
        Some(stdout)
    }
}

#[cfg(target_os = "macos")]
fn resolve_external_app_display_name(app_path: &str) -> Option<String> {
    command_stdout({
        let mut command = Command::new("mdls");
        command.args(["-name", "kMDItemDisplayName", "-raw", app_path]);
        command
    })
}

#[cfg(target_os = "windows")]
fn resolve_external_app_display_name(app_path: &str) -> Option<String> {
    let script = r#"
$path = $env:LAP_APP_PATH
if (-not $path) { exit 1 }

function Get-ResolvedTarget([string]$candidate) {
  if (-not $candidate) { return $null }
  if ($candidate.ToLower().EndsWith('.lnk')) {
    try {
      $shell = New-Object -ComObject WScript.Shell
      $shortcut = $shell.CreateShortcut($candidate)
      if ($shortcut.TargetPath) { return $shortcut.TargetPath }
    } catch {}
  }
  return $candidate
}

$candidate = Get-ResolvedTarget $path
if (-not $candidate) { exit 1 }

try {
  $item = Get-Item -LiteralPath $candidate -ErrorAction Stop
  $info = $item.VersionInfo
  if ($info) {
    if ($info.FileDescription) {
      [Console]::OutputEncoding = [System.Text.Encoding]::UTF8
      Write-Output $info.FileDescription
      exit 0
    }
    if ($info.ProductName) {
      [Console]::OutputEncoding = [System.Text.Encoding]::UTF8
      Write-Output $info.ProductName
      exit 0
    }
  }
} catch {}

exit 1
"#;

    command_stdout({
        let mut command = Command::new("powershell");
        command
            .args(["-NoProfile", "-Command", script])
            .env("LAP_APP_PATH", app_path)
            .creation_flags(CREATE_NO_WINDOW);
        command
    })
}

#[cfg(target_os = "linux")]
fn resolve_external_app_display_name(app_path: &str) -> Option<String> {
    let path = Path::new(app_path);
    let lower_path = app_path.to_lowercase();
    if lower_path.ends_with(".desktop") {
        let desktop_file = fs::read_to_string(path).ok()?;
        for line in desktop_file.lines() {
            if let Some(name) = line.strip_prefix("Name=") {
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }

    None
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn resolve_external_app_display_name(_app_path: &str) -> Option<String> {
    None
}

pub fn get_external_app_display_name(app_path: &str) -> Result<String, String> {
    if app_path.trim().is_empty() {
        return Err("Missing app path".to_string());
    }

    Ok(resolve_external_app_display_name(app_path)
        .filter(|name| !name.trim().is_empty())
        .map(|name| normalize_external_app_name(&name))
        .unwrap_or_else(|| fallback_external_app_name(app_path)))
}

/// create a new folder at a given path
/// Returns the folder path if successful
pub fn create_new_folder(folder_path: &str) -> Option<String> {
    let path = Path::new(folder_path);

    if path.exists() {
        eprintln!("Folder already exists: {}", folder_path);
        return None;
    }

    match fs::create_dir_all(path) {
        Ok(_) => {
            println!("Folder created successfully: {}", folder_path);
            let folder_name = path.to_string_lossy().into_owned();
            Some(folder_name)
        }
        Err(e) => {
            eprintln!("Failed to create folder '{}': {}", folder_path, e);
            None
        }
    }
}

/// Renames a folder
/// Returns the new folder path if successful
pub fn rename_folder(folder_path: &str, new_folder_name: &str) -> Option<String> {
    let path = Path::new(folder_path);

    // Check if the folder exists
    if !path.exists() {
        eprintln!("Folder does not exist: {}", folder_path);
        return None;
    }

    // Construct the new folder path
    let mut new_folder_path = PathBuf::from(path);
    new_folder_path.set_file_name(new_folder_name);

    // Check if the new folder name already exists
    if new_folder_path.exists() {
        eprintln!(
            "A file or folder with the name '{}' already exists at: {}",
            new_folder_name,
            new_folder_path.display()
        );
        return None;
    }

    // Attempt to rename the folder
    match fs::rename(path, &new_folder_path) {
        Ok(_) => {
            let new_path_str = new_folder_path.to_string_lossy().into_owned();
            println!("Folder renamed successfully: {}", new_path_str);
            Some(new_path_str)
        }
        Err(e) => {
            eprintln!("Failed to rename folder '{}': {}", folder_path, e);
            None
        }
    }
}

/// Checks if a path exists, and if so, returns a new unique path
/// by appending a number like (1), (2), etc.
fn get_unique_path(path: PathBuf) -> PathBuf {
    if fs::symlink_metadata(&path).is_err() {
        return path;
    }

    let parent_dir = path.parent().unwrap_or_else(|| Path::new(""));
    let stem_os = path.file_stem().unwrap_or_default();
    let stem = stem_os.to_string_lossy();
    let ext_os = path.extension().unwrap_or_default();
    let ext = ext_os.to_string_lossy();

    let mut i = 1;
    loop {
        let new_name = if ext.is_empty() {
            format!("{}({})", stem, i)
        } else {
            format!("{}({}).{}", stem, i, ext)
        };

        let new_path = parent_dir.join(&new_name);

        if fs::symlink_metadata(&new_path).is_err() {
            return new_path;
        }
        i += 1;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileConflictPolicy {
    KeepBoth,
    Replace,
}

impl FileConflictPolicy {
    pub fn from_str(value: &str) -> Self {
        match value {
            "replace" => Self::Replace,
            _ => Self::KeepBoth,
        }
    }
}

fn transfer_temp_path(destination: &Path, label: &str) -> PathBuf {
    let parent = destination.parent().unwrap_or_else(|| Path::new(""));
    parent.join(format!(".lap-{}-{}", label, uuid::Uuid::new_v4()))
}

fn resolve_transfer_destination(
    source: &Path,
    dest_folder: &str,
    policy: FileConflictPolicy,
) -> Result<PathBuf, String> {
    let mut destination = PathBuf::from(dest_folder);
    destination.push(
        source
            .file_name()
            .ok_or_else(|| format!("Invalid source path: {}", source.display()))?,
    );
    Ok(
        if destination.exists() && policy == FileConflictPolicy::KeepBoth {
            get_unique_path(destination)
        } else {
            destination
        },
    )
}

pub fn resolve_file_transfer_destination(
    file_path: &str,
    dest_folder: &str,
    policy: FileConflictPolicy,
) -> Result<PathBuf, String> {
    resolve_transfer_destination(Path::new(file_path), dest_folder, policy)
}

pub(crate) fn paths_refer_to_same_item(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

#[derive(Debug)]
pub struct TransferResult {
    pub path: String,
    backup: Option<PathBuf>,
}

impl TransferResult {
    fn new(destination: &Path, backup: Option<PathBuf>) -> Self {
        Self {
            path: destination.to_string_lossy().into_owned(),
            backup,
        }
    }

    pub fn finalize(self) -> Result<String, String> {
        if let Some(backup) = self.backup {
            let result = if backup.is_dir() {
                fs::remove_dir_all(&backup)
            } else {
                fs::remove_file(&backup)
            };
            if let Err(error) = result {
                eprintln!(
                    "Transfer completed but backup cleanup failed for '{}': {}",
                    backup.display(),
                    error
                );
            }
        }
        Ok(self.path)
    }

    pub fn rollback_move(self, source: &Path) -> Result<(), String> {
        let destination = PathBuf::from(&self.path);
        if fs::rename(&destination, source).is_err() {
            if destination.is_dir() {
                copy_folder_to(&destination, source).map_err(|e| {
                    format!(
                        "Failed to restore source folder '{}' from '{}': {}",
                        source.display(),
                        destination.display(),
                        e
                    )
                })?;
                fs::remove_dir_all(&destination)
                    .map_err(|e| format!("Failed to clean rollback source folder: {}", e))?;
            } else {
                copy_file_to_path(&destination, source).map_err(|e| {
                    format!(
                        "Failed to restore source file '{}' from '{}': {}",
                        source.display(),
                        destination.display(),
                        e
                    )
                })?;
                fs::remove_file(&destination)
                    .map_err(|e| format!("Failed to clean rollback source file: {}", e))?;
            }
        }
        self.restore_backup(&destination)
    }

    pub fn rollback_copy(self) -> Result<(), String> {
        let destination = PathBuf::from(&self.path);
        if destination.is_dir() {
            fs::remove_dir_all(&destination)
        } else {
            fs::remove_file(&destination)
        }
        .map_err(|e| format!("Failed to remove copied destination: {}", e))?;
        self.restore_backup(&destination)
    }

    fn restore_backup(self, destination: &Path) -> Result<(), String> {
        if let Some(backup) = self.backup {
            fs::rename(&backup, destination).map_err(|e| {
                format!(
                    "Failed to restore previous destination '{}' from '{}': {}",
                    destination.display(),
                    backup.display(),
                    e
                )
            })?;
        }
        Ok(())
    }
}

fn replace_path_with_staged(
    staged: &Path,
    destination: &Path,
) -> Result<Option<PathBuf>, std::io::Error> {
    if !destination.exists() {
        fs::rename(staged, destination)?;
        return Ok(None);
    }

    let backup = transfer_temp_path(destination, "backup");
    fs::rename(destination, &backup)?;
    if let Err(error) = fs::rename(staged, destination) {
        let _ = fs::rename(&backup, destination);
        return Err(error);
    }
    Ok(Some(backup))
}

pub fn move_folder_with_policy(
    folder_path: &str,
    dest_folder: &str,
    policy: FileConflictPolicy,
) -> Result<TransferResult, String> {
    let path = Path::new(folder_path);
    let destination_parent = Path::new(dest_folder);

    // Ensure the source folder exists
    if !path.exists() {
        return Err(format!("Folder does not exist: {}", folder_path));
    }
    if destination_parent.starts_with(path) || path.parent() == Some(destination_parent) {
        return Err(format!("Invalid folder move destination: {}", dest_folder));
    }

    let destination = resolve_transfer_destination(path, dest_folder, policy)?;
    if paths_refer_to_same_item(path, &destination) {
        return Err("Source and destination are the same folder".to_string());
    }

    if policy != FileConflictPolicy::Replace || !destination.exists() {
        if fs::rename(path, &destination).is_ok() {
            println!("Folder moved to: {}", destination.display());
            return Ok(TransferResult::new(&destination, None));
        }
    }

    let staged = transfer_temp_path(&destination, "move");
    if let Err(copy_error) = copy_folder_to(path, &staged) {
        let _ = fs::remove_dir_all(&staged);
        return Err(format!("Failed to stage folder move: {}", copy_error));
    }

    let backup = replace_path_with_staged(&staged, &destination).map_err(|replace_error| {
        let _ = fs::remove_dir_all(&staged);
        format!("Failed to finalize folder move: {}", replace_error)
    })?;

    if let Err(remove_error) = fs::remove_dir_all(path) {
        let rollback_error = TransferResult::new(&destination, backup)
            .rollback_move(path)
            .err();
        return Err(match rollback_error {
            Some(rollback_error) => format!(
                "Folder source cleanup failed: {}; rollback also failed: {}",
                remove_error, rollback_error
            ),
            None => format!(
                "Folder source cleanup failed; move was rolled back: {}",
                remove_error
            ),
        });
    }

    println!("Folder moved to: {}", destination.display());
    Ok(TransferResult::new(&destination, backup))
}

fn copy_folder_to(src: &Path, dst: &Path) -> Result<(), std::io::Error> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let source_path = entry.path();
        let destination_path = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_folder_to(&source_path, &destination_path)?;
        } else if file_type.is_file() {
            require_local_content(&source_path)?;
            fs::copy(&source_path, &destination_path)?;
        }
    }
    Ok(())
}

pub fn copy_folder_with_policy(
    folder_path: &str,
    dest_folder: &str,
    policy: FileConflictPolicy,
) -> Result<TransferResult, String> {
    let src = Path::new(folder_path);
    let destination_parent = Path::new(dest_folder);

    if !src.exists() || !src.is_dir() {
        return Err(format!(
            "Source folder does not exist or is not a directory: {}",
            folder_path
        ));
    }
    if destination_parent.starts_with(src) {
        return Err(format!("Invalid folder copy destination: {}", dest_folder));
    }

    let destination = resolve_transfer_destination(src, dest_folder, policy)?;
    if policy == FileConflictPolicy::Replace && paths_refer_to_same_item(src, &destination) {
        return Err("Cannot replace a folder with itself".to_string());
    }
    let staged = transfer_temp_path(&destination, "copy");
    if let Err(copy_error) = copy_folder_to(src, &staged) {
        let _ = fs::remove_dir_all(&staged);
        return Err(format!("Failed to copy folder: {}", copy_error));
    }

    let backup = replace_path_with_staged(&staged, &destination).map_err(|replace_error| {
        let _ = fs::remove_dir_all(&staged);
        format!("Failed to finalize folder copy: {}", replace_error)
    })?;

    println!("Folder copied successfully to: {}", destination.display());
    Ok(TransferResult::new(&destination, backup))
}

fn copy_file_to_path(source: &Path, destination: &Path) -> Result<(), std::io::Error> {
    require_local_content(source)?;
    if let Err(error) = fs::copy(source, destination) {
        let _ = fs::remove_file(destination);
        return Err(error);
    }
    Ok(())
}

pub fn move_file_to_path_with_policy(
    file_path: &str,
    destination: &Path,
    policy: FileConflictPolicy,
) -> Result<TransferResult, String> {
    let source = Path::new(file_path);
    if paths_refer_to_same_item(source, destination) {
        return Err("Source and destination are the same file".to_string());
    }
    if policy != FileConflictPolicy::Replace && destination.exists() {
        return Err(format!(
            "Destination file already exists: {}",
            destination.display()
        ));
    }

    if policy != FileConflictPolicy::Replace || !destination.exists() {
        if crate::t_batch_rename::rename_exclusive(source, destination).is_ok() {
            println!("File moved successfully: {}", destination.display());
            return Ok(TransferResult::new(&destination, None));
        }
    }

    let staged = transfer_temp_path(&destination, "move");
    if let Err(copy_error) = copy_file_to_path(source, &staged) {
        return Err(format!("Failed to stage file move: {}", copy_error));
    }
    let backup = replace_path_with_staged(&staged, &destination).map_err(|replace_error| {
        let _ = fs::remove_file(&staged);
        format!("Failed to finalize file move: {}", replace_error)
    })?;
    if let Err(remove_error) = fs::remove_file(source) {
        let rollback_error = TransferResult::new(&destination, backup)
            .rollback_copy()
            .err();
        return Err(match rollback_error {
            Some(rollback_error) => format!(
                "File source cleanup failed: {}; rollback also failed: {}",
                remove_error, rollback_error
            ),
            None => format!(
                "File source cleanup failed; move was rolled back: {}",
                remove_error
            ),
        });
    }

    println!("File moved successfully: {}", destination.display());
    Ok(TransferResult::new(&destination, backup))
}

pub fn copy_file_to_path_with_policy(
    file_path: &str,
    destination: &Path,
    policy: FileConflictPolicy,
) -> Result<TransferResult, String> {
    let source = Path::new(file_path);
    if policy == FileConflictPolicy::Replace && paths_refer_to_same_item(source, destination) {
        return Err("Cannot replace a file with itself".to_string());
    }
    if policy != FileConflictPolicy::Replace && destination.exists() {
        return Err(format!(
            "Destination file already exists: {}",
            destination.display()
        ));
    }
    let staged = transfer_temp_path(&destination, "copy");
    if let Err(copy_error) = copy_file_to_path(source, &staged) {
        return Err(format!("Failed to copy file: {}", copy_error));
    }
    let backup = replace_path_with_staged(&staged, &destination).map_err(|replace_error| {
        let _ = fs::remove_file(&staged);
        format!("Failed to finalize file copy: {}", replace_error)
    })?;

    println!("File copied successfully: {}", destination.display());
    Ok(TransferResult::new(&destination, backup))
}

/// Import a file into a destination folder preserving the original file name.
/// If the target already exists, append a numeric suffix like `(1)`.
pub fn import_file(source_path: &str, dest_folder: &str) -> Option<String> {
    let source = Path::new(source_path);
    let mut destination = PathBuf::from(dest_folder);
    destination.push(source.file_name()?);
    loop {
        let candidate = get_unique_path(destination.clone());
        match copy_import_file_to(source, &candidate) {
            Ok(()) => return candidate.to_str().map(str::to_owned),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                eprintln!("Failed to import file: {}", error);
                return None;
            }
        }
    }
}

pub(crate) fn copy_import_file_to(source: &Path, destination: &Path) -> std::io::Result<()> {
    let mut input = open_local_content(source)?;
    let permissions = input.metadata()?.permissions();
    // Reserve the destination atomically so concurrent imports cannot overwrite it.
    let mut output = fs::OpenOptions::new().write(true).create_new(true).open(destination)?;
    let result = std::io::copy(&mut input, &mut output)
        .and_then(|_| output.set_permissions(permissions));
    if result.is_err() {
        drop(output);
        let _ = fs::remove_file(destination);
    }
    result
}

// Compare in fixed-size chunks; unreadable files must never be treated as duplicates.
fn import_files_equal(left: &Path, right: &Path, cancelled: &impl Fn() -> bool) -> std::io::Result<bool> {
    require_local_content(left)?;
    require_local_content(right)?;
    let mut left = fs::File::open(left)?;
    let mut right = fs::File::open(right)?;
    let size = left.metadata()?.len();
    if size != right.metadata()?.len() { return Ok(false); }
    let mut remaining = size;
    let mut a = [0u8; 65536];
    let mut b = [0u8; 65536];
    while remaining > 0 {
        if cancelled() { return Ok(false); }
        let len = remaining.min(a.len() as u64) as usize;
        left.read_exact(&mut a[..len])?;
        right.read_exact(&mut b[..len])?;
        if a[..len] != b[..len] { return Ok(false); }
        remaining -= len as u64;
    }
    Ok(true)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportOrganizeProgress {
    pub phase: String,
    pub processed: usize,
    pub total: usize,
    pub total_size: u64,
    pub imported: usize,
    pub skipped: usize,
    pub failed: usize,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportOrganizeResult {
    pub completed_paths: Vec<String>,
    pub total: usize,
    pub imported: usize,
    pub skipped: usize,
    pub failed: usize,
    pub cancelled: bool,
}

fn import_structure_folder(source: &Path, root_name: &std::ffi::OsStr, file: &Path) -> Result<PathBuf, String> {
    let parent = file.parent().and_then(|parent| parent.strip_prefix(source).ok())
        .ok_or_else(|| "Import file is outside the source folder".to_string())?;
    Ok(Path::new(root_name).join(parent))
}

/// Copy supported media into an album, organized by date or by source folder structure.
fn same_import_extension(left: &Path, right: &Path) -> bool {
    match (left.extension().and_then(|ext| ext.to_str()), right.extension().and_then(|ext| ext.to_str())) {
        (Some(left), Some(right)) => left.eq_ignore_ascii_case(right),
        _ => false,
    }
}

fn import_media_with_sidecars_equal(
    source: &Path,
    destination: &Path,
    aae_cache: &mut apple_sidecar::ImportAaeCache,
    xmp_cache: &mut crate::metadata::files::Cache,
    is_cancelled: &impl Fn() -> bool,
) -> Result<bool, String> {
    let equal = |left: &Path, right: &Path| import_files_equal(left, right, is_cancelled).unwrap_or(false);
    if !equal(source, destination) { return Ok(false); }
    let left = aae_cache.paths(source);
    let right = aae_cache.paths(destination);
    if left.len() != right.len() || !left.iter().zip(&right).all(|(a, b)| equal(a, b)) {
        return Ok(false);
    }
    let left = xmp_cache.import_sidecars(source)?;
    let right = xmp_cache.import_sidecars(destination)?;
    Ok(left.len() == right.len() && left.iter().zip(&right).all(|(a, b)| equal(a, b)))
}

pub fn import_and_organize<F, C>(
    album_id: i64,
    source_path: &str,
    destination_path: &str,
    layout: &str,
    completed_paths: HashSet<String>,
    group_raw_jpeg_pairs: bool,
    mut report_progress: F,
    is_cancelled: C,
) -> Result<ImportOrganizeResult, String>
where
    F: FnMut(ImportOrganizeProgress),
    C: Fn() -> bool,
{
    let started = Instant::now();
    let mut aae_cache = apple_sidecar::ImportAaeCache::default();
    let mut xmp_cache = crate::metadata::files::Cache::default();
    let album = Album::get_album_by_id(album_id)?;
    let source = fs::canonicalize(source_path)
        .map_err(|e| format!("Cannot access source folder: {}", e))?;
    if !source.is_dir() {
        return Err("The import source must be a folder".to_string());
    }
    let structure_root = if layout == "structure" {
        Some(Path::new(source_path).file_name().or_else(|| source.file_name())
            .ok_or_else(|| "The import source must have a folder name".to_string())?)
    } else {
        None
    };
    let album_root = fs::canonicalize(&album.path)
        .map_err(|e| format!("Cannot access album folder: {}", e))?;
    let destination_folder = fs::canonicalize(destination_path)
        .map_err(|e| format!("Cannot access destination folder: {}", e))?;
    if !destination_folder.starts_with(&album_root) {
        return Err("The destination folder must be inside the album".to_string());
    }
    if source == destination_folder
        || destination_folder.starts_with(&source)
        || source.starts_with(&destination_folder)
    {
        return Err(
            "The import source and destination folders cannot contain one another".to_string(),
        );
    }
    let destination_components = destination_folder
        .strip_prefix(&album_root)
        .map_err(|_| "The destination folder must be inside the album".to_string())?
        .components()
        .map(|component| component.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>();

    report_progress(ImportOrganizeProgress {
        phase: "preparing".to_string(), processed: 0, total: 0, total_size: 0,
        imported: 0, skipped: 0, failed: 0, cancelled: false,
    });
    // Resume only files successfully imported by this dialog, including renamed collisions.
    let mut completed_paths = completed_paths;
    let mut last_progress = Instant::now();
    let mut source_files = Vec::new();
    let mut files = Vec::new();
    let mut failed = 0;
    let mut total_size: u64 = 0;
    for entry in WalkDir::new(&source)
        .into_iter()
        .filter_entry(is_visible_or_root)
    {
        if last_progress.elapsed() >= Duration::from_millis(100) {
            report_progress(ImportOrganizeProgress {
                phase: "preparing".to_string(), processed: source_files.len() + failed,
                total: source_files.len() + failed, total_size, imported: 0, skipped: 0, failed, cancelled: false,
            });
            last_progress = Instant::now();
        }
        if is_cancelled() {
            report_progress(ImportOrganizeProgress {
                phase: "preparing".to_string(), processed: source_files.len() + failed, total: source_files.len() + failed, total_size,
                imported: 0, skipped: 0, failed, cancelled: true,
            });
            return Ok(ImportOrganizeResult { completed_paths: completed_paths.into_iter().collect(), total: source_files.len() + failed, imported: 0, skipped: 0, failed, cancelled: true });
        }
        let Ok(entry) = entry else { continue; };
        if !entry.file_type().is_file() { continue; }
        let path = entry.into_path();
        if get_file_type(&path.to_string_lossy()).is_some() {
            total_size += path.metadata().map(|metadata| metadata.len()).unwrap_or(0);
            source_files.push(path);
        }
    }
    let source_paths = source_files.iter().map(PathBuf::as_path).collect::<Vec<_>>();
    let groups = crate::t_cmds::group_media_paths(&source_paths, group_raw_jpeg_pairs, true);
    total_size = 0;
    for (path, companion) in groups {
        if is_cancelled() {
            return Ok(ImportOrganizeResult {
                completed_paths: completed_paths.into_iter().collect(),
                total: source_files.len(), imported: 0, skipped: 0, failed, cancelled: true,
            });
        }
        let path_string = path.to_string_lossy();
        if std::iter::once(path).chain(companion)
            .all(|component| completed_paths.contains(component.to_string_lossy().as_ref()))
        {
            continue;
        }
        if !content_readable(&path_string)
            || companion.as_deref().is_some_and(|component| !content_readable(&component.to_string_lossy()))
        {
            eprintln!("Skipping online-only import source: {}", path_string);
            failed += 1;
            continue;
        }
        total_size += std::iter::once(path).chain(companion)
            .map(|component| component.metadata().map(|metadata| metadata.len()).unwrap_or(0))
            .sum::<u64>();
        let file_type = get_file_type(&path_string).expect("supported import file");
        let raw_info = if companion.is_none() && file_type == 3 && structure_root.is_none() {
            crate::t_libraw::get_raw_info(&path_string).ok()
        } else { None };
        let relative_folder = match (|| -> Result<PathBuf, String> {
            if let Some(root_name) = structure_root {
                return import_structure_folder(&source, root_name, path);
            }
            let sidecar_timestamp = if crate::metadata::xmp::is_xmp_import_enabled() {
                let sidecars = xmp_cache.import_sidecars(path).unwrap_or_default();
                sidecars.first()
                    .filter(|sidecar| content_readable(&sidecar.to_string_lossy()))
                    .and_then(|sidecar| crate::metadata::xmp::read_sidecar_capture_timestamp(sidecar))
            } else {
                None
            };
            let timestamp = match sidecar_timestamp {
                Some(timestamp) => timestamp,
                None => AFile::capture_timestamp_with_raw_info(&path_string, file_type, raw_info.as_ref())?,
            };
            let date = Local.timestamp_opt(timestamp, 0).single()
                .ok_or_else(|| format!("Invalid capture date: {}", path_string))?;
            Ok(PathBuf::from(match layout {
                "day" => date.format("%Y/%Y-%m-%d").to_string(),
                "month" => date.format("%Y/%Y-%m").to_string(),
                "year" => date.format("%Y").to_string(),
                _ => return Err("Invalid import folder layout".to_string()),
            }))
        })() {
            Ok(relative_folder) => relative_folder,
            Err(_) => {
                failed += 1;
                continue;
            }
        };
        files.push((path, companion, file_type, relative_folder, raw_info));
    }
    eprintln!("Import preparation: {:?}, files: {}", started.elapsed(), files.len() + failed);
    let import_started = Instant::now();
    let mut compare_time = Duration::ZERO;
    let mut copy_time = Duration::ZERO;
    let mut database_time = Duration::ZERO;
    let total = files.len() + failed;
    let mut processed = failed;
    let mut imported = 0;
    let mut skipped = 0;
    let mut folder_ids: HashMap<PathBuf, i64> = HashMap::new();
    let mut candidates: HashMap<PathBuf, HashMap<u64, Vec<PathBuf>>> = HashMap::new();
    report_progress(ImportOrganizeProgress {
        phase: "importing".to_string(), processed,
        total, total_size, imported, skipped, failed, cancelled: false,
    });

    let mut occupied_stems = HashMap::new();
    let mut pending_pairs = HashMap::<i64, Vec<_>>::new();
    let mut imported_singles = HashMap::<i64, Vec<AFile>>::new();
    let mut cancelled = false;
    for (path, companion, file_type, relative_folder, raw_info) in files {
        if is_cancelled() {
            cancelled = true;
            break;
        }

        let path_string = path.to_string_lossy().to_string();
        let target_folder = destination_folder.join(&relative_folder);
        let result = (|| -> Result<bool, String> {
            // Cache file sizes once per target directory. Include successful copies below.
            if !candidates.contains_key(&target_folder) {
                // Source names can collide with links in the destination tree.
                if structure_root.is_some() {
                    let mut folder = destination_folder.clone();
                    for component in relative_folder.components() {
                        folder.push(component);
                        match fs::symlink_metadata(&folder) {
                            Ok(metadata) if metadata.file_type().is_symlink() => {
                                return Err(format!("Import destination contains a symbolic link: {}", folder.display()));
                            }
                            Ok(_) => {}
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                            Err(error) => return Err(error.to_string()),
                        }
                    }
                }
                let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
                if target_folder.exists() {
                    for entry in fs::read_dir(&target_folder).map_err(|e| e.to_string())? {
                        let entry = entry.map_err(|e| e.to_string())?;
                        let metadata = entry.metadata().map_err(|e| e.to_string())?;
                        if metadata.is_file() && get_file_type(&entry.path().to_string_lossy()).is_some() {
                            by_size.entry(metadata.len()).or_default().push(entry.path());
                        }
                    }
                }
                candidates.insert(target_folder.clone(), by_size);
            }
            let size = path.metadata().map_err(|e| e.to_string())?.len();
            let folder_id = if let Some(&id) = folder_ids.get(&target_folder) {
                id
            } else {
                fs::create_dir_all(&target_folder).map_err(|e| format!("Cannot create destination folder: {}", e))?;

                let mut folder = AFolder::add_to_db(album_id, &album_root.to_string_lossy())?;
                for component in destination_components.iter().map(std::ffi::OsStr::new)
                    .chain(relative_folder.components().map(|component| component.as_os_str()))
                {
                    let parent = Path::new(&folder.path).join(component);
                    folder = AFolder::add_to_db(album_id, &parent.to_string_lossy())?;
                }
                let id = folder.id.ok_or_else(|| "Imported folder is missing its database id".to_string())?;
                folder_ids.insert(target_folder.clone(), id);
                id
            };
            if let Some(companion) = companion {
                let companion_size = companion.metadata().map_err(|error| error.to_string())?.len();
                let by_size = &candidates[&target_folder];
                for candidate in by_size.get(&size).into_iter().flatten() {
                    if is_cancelled() { return Err("Import cancelled".into()); }
                    if !import_media_with_sidecars_equal(path, candidate, &mut aae_cache, &mut xmp_cache, &is_cancelled)? {
                        continue;
                    }
                    for other in by_size.get(&companion_size).into_iter().flatten() {
                        let same_pair_name = if companion.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mov")) {
                            apple_sidecar::live_photo_video_stem_rank(candidate, other).is_some()
                        } else {
                            candidate.file_stem() == other.file_stem()
                        };
                        if candidate == other || !same_pair_name
                            || !same_import_extension(path, candidate) || !same_import_extension(companion, other)
                        {
                            continue;
                        }
                        if import_media_with_sidecars_equal(companion, other, &mut aae_cache, &mut xmp_cache, &is_cancelled)? {
                            let mut indexed = Vec::new();
                            for component in [candidate, other] {
                                let destination = component.to_string_lossy();
                                let file_type = get_file_type(&destination).ok_or("Unsupported import candidate")?;
                                let (file, _) = AFile::add_to_db(folder_id, &destination, file_type, chrono::Utc::now().timestamp_millis())?;
                                indexed.push(file);
                            }
                            crate::t_cmds::reconcile_imported_media_pairs(folder_id, &indexed, group_raw_jpeg_pairs)?;
                            return Ok(true);
                        }
                    }
                }
                if is_cancelled() { return Err("Import cancelled".into()); }
                if !occupied_stems.contains_key(&target_folder) {
                    occupied_stems.insert(target_folder.clone(), crate::t_cmds::media_destination_stems(&target_folder)?);
                }
                let pair = crate::t_cmds::import_media_pair(
                    path, companion, folder_id, &target_folder.to_string_lossy(),
                    occupied_stems.get_mut(&target_folder).unwrap(),
                )?;
                let mut aae_paths = Vec::new();
                let result = (|| {
                    let mut seen_sidecars = HashSet::new();
                    for (source, destination) in [path, companion].into_iter().zip(&pair.paths) {
                        let sidecars = aae_cache.paths(source).into_iter()
                            .filter(|sidecar| seen_sidecars.insert(sidecar.clone())).collect();
                        aae_paths.extend(apple_sidecar::copy_apple_aae_paths_for_import(
                            &source.to_string_lossy(), &destination.to_string_lossy(), sidecars,
                        )?);
                    }
                    Ok::<_, String>(())
                })();
                if let Err(error) = result {
                    pair.rollback();
                    for sidecar in aae_paths { let _ = fs::remove_file(sidecar); }
                    return Err(error);
                }
                aae_cache.record(&aae_paths);
                for (bytes, destination) in [size, companion_size].into_iter().zip(&pair.paths) {
                    candidates.get_mut(&target_folder).unwrap().entry(bytes).or_default().push(destination.clone());
                }
                pending_pairs.entry(folder_id).or_default().push((path, companion, pair, aae_paths));
                return Ok(false);
            }
            if let Some(matches) = candidates[&target_folder].get(&size) {
                for candidate in matches {
                    if is_cancelled() { return Err("Import cancelled".to_string()); }
                    let compare_started = Instant::now();
                    let duplicate = import_media_with_sidecars_equal(path, candidate, &mut aae_cache, &mut xmp_cache, &is_cancelled)?;
                    compare_time += compare_started.elapsed();
                    if duplicate {
                        let database_started = Instant::now();
                        let destination = candidate.to_string_lossy().to_string();
                        if AFile::fetch(folder_id, &destination)?.is_none() {
                            let candidate_type = get_file_type(&destination)
                                .ok_or_else(|| format!("Unsupported import candidate: {}", destination))?;
                            AFile::add_to_db(folder_id, &destination, candidate_type, chrono::Utc::now().timestamp_millis())?;
                        }
                        database_time += database_started.elapsed();
                        return Ok(true);
                    }
                }
            }
            if is_cancelled() { return Err("Import cancelled".to_string()); }
            let copy_started = Instant::now();
            xmp_cache.ensure_directory(&target_folder)?;
            let destination = import_file(&path_string, &target_folder.to_string_lossy())
                .ok_or_else(|| format!("Failed to copy file: {}", path_string))?;
            // The media copy changed the directory; acknowledge this known entry
            // before checking for outside changes in the cached sidecar index.
            xmp_cache.record(Path::new(&destination), &[]);
            let xmp = match crate::metadata::files::Guard::with_cache(
                [(path, Path::new(&destination))], crate::metadata::files::Operation::Copy, &mut xmp_cache,
            ) {
                Ok(guard) => guard,
                Err(error) => { let _ = fs::remove_file(&destination); return Err(error); }
            };
            let copied_sidecars = match apple_sidecar::copy_apple_aae_paths_for_import(
                &path_string,
                &destination,
                aae_cache.paths(&path),
            ) {
                Ok(sidecars) => sidecars,
                Err(error) => {
                    let _ = fs::remove_file(&destination);
                    return Err(error);
                }
            };
            copy_time += copy_started.elapsed();
            let database_started = Instant::now();
            let (file, _) = match AFile::add_to_db_with_raw_info(
                folder_id, &destination, file_type, chrono::Utc::now().timestamp_millis(), raw_info,
            ) {
                Ok(file) => file,
                Err(error) => {
                    let _ = fs::remove_file(&destination);
                    for sidecar in copied_sidecars {
                        let _ = fs::remove_file(sidecar);
                    }
                    return Err(error);
                }
            };
            imported_singles.entry(folder_id).or_default().push(file);
            database_time += database_started.elapsed();
            xmp_cache.record(Path::new(&destination), &xmp.paths());
            xmp.commit();
            aae_cache.record(&copied_sidecars);
            candidates.get_mut(&target_folder).unwrap().entry(size).or_default()
                .push(PathBuf::from(&destination));
            if let Some(stems) = occupied_stems.get_mut(&target_folder)
                && let Some(stem) = Path::new(&destination).file_stem()
            {
                stems.insert(stem.to_string_lossy().to_ascii_lowercase());
            }
            Ok(false)
        })();
        if result.is_err() && is_cancelled() {
            cancelled = true;
            break;
        }
        match result {
            Ok(duplicate) => {
                if duplicate { skipped += 1; } else { imported += 1; }
                completed_paths.insert(path_string);
                if let Some(companion) = companion {
                    completed_paths.insert(companion.to_string_lossy().into_owned());
                }
            }
            Err(error) => {
                eprintln!("Failed to import '{}': {}", path_string, error);
                failed += 1;
            }
        };
        processed += 1;
        report_progress(ImportOrganizeProgress {
            phase: "importing".to_string(), processed, total, total_size, imported, skipped, failed, cancelled: false,
        });
    }

    let folders = pending_pairs.keys().chain(imported_singles.keys()).copied().collect::<HashSet<_>>();
    for folder_id in folders {
        let pairs = pending_pairs.remove(&folder_id).unwrap_or_default();
        let singles = imported_singles.remove(&folder_id).unwrap_or_default();
        let result = crate::t_cmds::reconcile_imported_media_pairs(
            folder_id,
            singles.iter().chain(pairs.iter().flat_map(|(_, _, pair, _)| pair.files.iter())),
            group_raw_jpeg_pairs,
        );
        for (primary, companion, pair, sidecars) in pairs {
            if let Err(error) = &result {
                eprintln!("Failed to pair imported media '{}': {error}", primary.display());
                pair.rollback();
                for sidecar in sidecars { let _ = fs::remove_file(sidecar); }
                completed_paths.remove(primary.to_string_lossy().as_ref());
                completed_paths.remove(companion.to_string_lossy().as_ref());
                imported -= 1;
                failed += 1;
            } else {
                pair.commit();
            }
        }
    }
    report_progress(ImportOrganizeProgress {
        phase: "importing".to_string(), processed, total, total_size, imported, skipped, failed, cancelled,
    });

    eprintln!("Import successful steps: comparison {:?}, copy/sidecars {:?}, file database {:?}", compare_time, copy_time, database_time);
    eprintln!("Import processing: {:?}, imported: {}, skipped: {}, failed: {}", import_started.elapsed(), imported, skipped, failed);
    Ok(ImportOrganizeResult { completed_paths: completed_paths.into_iter().collect(), total, imported, skipped, failed, cancelled })
}

/// Map an image MIME type to the canonical file extension.
/// Returns `None` for unsupported formats so callers can reject them
/// before writing a file.
pub fn image_mime_to_ext(content_type: &str) -> Option<&'static str> {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or(content_type)
        .trim();
    match mime {
        "image/jpeg" => Some("jpg"),
        "image/png" => Some("png"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        "image/avif" => Some("avif"),
        "image/bmp" => Some("bmp"),
        _ => None,
    }
}

/// Validate that `bytes` starts with the expected magic bytes for `ext`.
fn validate_image_bytes(ext: &str, bytes: &[u8]) -> bool {
    match ext {
        "jpg" => bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF,
        "png" => bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n",
        "gif" => bytes.len() >= 4 && (&bytes[..3] == b"GIF"),
        "webp" => bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        "bmp" => bytes.len() >= 2 && &bytes[..2] == b"BM",
        "avif" => {
            // ISOBMFF: 4 bytes size, then 'ftyp' box with 'avif' or 'avis' brand
            bytes.len() >= 12
                && &bytes[4..8] == b"ftyp"
                && (&bytes[8..12] == b"avif" || &bytes[8..12] == b"avis")
        }
        _ => false,
    }
}

/// Save bytes to a folder preserving the original file name.
/// If the target already exists, append a numeric suffix like `(1)`.
fn write_unique_bytes(base_dest: PathBuf, bytes: &[u8]) -> Option<String> {
    for _ in 0..1024 {
        let destination = get_unique_path(base_dest.clone());
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination)
        {
            Ok(mut file) => {
                if let Err(e) = std::io::Write::write_all(&mut file, bytes) {
                    eprintln!("Failed to write file: {}", e);
                    let _ = fs::remove_file(&destination);
                    return None;
                }
                return destination.to_str().map(|s| s.to_string());
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                eprintln!("Failed to create file: {}", e);
                return None;
            }
        }
    }
    None
}

pub fn save_bytes_with_name(bytes: &[u8], name: &str, dest_folder: &str) -> Option<String> {
    let filename = Path::new(name)
        .file_name()
        .and_then(|item| item.to_str())
        .filter(|item| !item.trim().is_empty())?;
    let mut destination = PathBuf::from(dest_folder);
    destination.push(filename);
    write_unique_bytes(destination, bytes)
}

/// Save downloaded bytes to a folder preserving the original file name when possible.
/// MIME and magic-byte validation are performed before writing.
pub fn save_downloaded_bytes_with_name(
    bytes: &[u8],
    content_type: &str,
    name: &str,
    dest_folder: &str,
) -> Option<String> {
    let ext = image_mime_to_ext(content_type)?;
    if !validate_image_bytes(ext, bytes) {
        eprintln!("Downloaded bytes do not match expected format for .{}", ext);
        return None;
    }

    let filename = Path::new(name)
        .file_name()
        .and_then(|item| item.to_str())
        .filter(|item| !item.trim().is_empty())?;
    let filename_path = Path::new(filename);
    let filename = match filename_path.extension().and_then(|item| item.to_str()) {
        Some(file_ext) if !file_ext.trim().is_empty() && get_file_type(filename).is_some() => {
            filename.to_string()
        }
        Some(_) => {
            let stem = filename_path
                .file_stem()
                .and_then(|item| item.to_str())
                .filter(|item| !item.trim().is_empty())
                .unwrap_or("image");
            format!("{}.{}", stem, ext)
        }
        _ => format!("{}.{}", filename, ext),
    };

    let mut destination = PathBuf::from(dest_folder);
    destination.push(filename);
    write_unique_bytes(destination, bytes)
}

/// Save downloaded bytes to a folder with auto-generated name.
/// Content type is used to determine the file extension.
/// Byte-level magic-number validation is performed before writing.
pub fn save_bytes_to_folder(bytes: &[u8], content_type: &str, dest_folder: &str) -> Option<String> {
    let ext = image_mime_to_ext(content_type)?;
    if !validate_image_bytes(ext, bytes) {
        eprintln!("Downloaded bytes do not match expected format for .{}", ext);
        return None;
    }

    let now = chrono::Local::now();
    let name = format!("IMG_{}.{}", now.format("%Y%m%d_%H%M%S"), ext);
    let mut destination = PathBuf::from(dest_folder);
    destination.push(&name);
    write_unique_bytes(destination, bytes)
}

pub(crate) fn is_case_only_rename(old: &Path, new: &Path) -> bool {
    if old.parent() != new.parent() || old.file_name() == new.file_name() {
        return false;
    }
    let (Some(old_name), Some(new_name)) = (
        old.file_name().and_then(|n| n.to_str()),
        new.file_name().and_then(|n| n.to_str()),
    ) else {
        return false;
    };
    if old_name.to_lowercase() != new_name.to_lowercase() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (fs::symlink_metadata(old), fs::symlink_metadata(new)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(windows)]
    {
        paths_refer_to_same_item(old, new)
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

/// Rename a file within the same directory, allowing case-only renames on case-insensitive filesystems.
pub fn rename_file(file_path: &str, new_file_name: &str) -> Option<String> {
    let path = Path::new(file_path);

    // Check if the file exists
    if !path.exists() {
        eprintln!("File does not exist: {}", file_path);
        return None;
    }

    // Construct the new file path
    let mut new_file_path = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    new_file_path.push(new_file_name);

    let case_only = is_case_only_rename(path, &new_file_path);
    // Check if the new file name already exists (unless this is a case-only rename of the same file)
    if !case_only && new_file_path.exists() {
        eprintln!(
            "Target file already exists: {}",
            new_file_path.to_string_lossy()
        );
        return None;
    }

    // Attempt to rename the file
    let result = if case_only {
        fs::rename(path, &new_file_path).map_err(|e| e.to_string())
    } else {
        crate::t_batch_rename::rename_exclusive(path, &new_file_path)
    };
    match result {
        Ok(_) => {
            let new_path_str = new_file_path.to_string_lossy().into_owned();
            println!("File renamed successfully: {}", new_path_str);
            Some(new_path_str)
        }
        Err(e) => {
            eprintln!("Failed to rename file '{}': {}", file_path, e);
            None
        }
    }
}

/// reveal a file or folder in the file explorer (or finder)
pub fn reveal_path(path: &str) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("Missing path".to_string());
    }
    crate::t_guard::existing_local_path(path)?;

    let is_dir = Path::new(path).is_dir();

    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("open");
        if crate::t_guard::reveal_in_parent(Path::new(path), is_dir) {
            cmd.arg("-R");
        }
        cmd.arg(path).spawn().map_err(|e| e.to_string())?;
    }

    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("explorer");
        if is_dir {
            cmd.arg(path);
        } else {
            cmd.arg("/select,").arg(path);
        }
        cmd.spawn().map_err(|e| e.to_string())?;
    }

    #[cfg(target_os = "linux")]
    {
        if is_dir {
            opener::open(path).map_err(|e| e.to_string())?;
        } else {
            // Includes FileManager1, portal, and parent-directory fallbacks.
            opener::reveal(path).map_err(|e| e.to_string())?;
        }
    }

    Ok(())
}

/// Get all files in a folder(not include sub-folders)
/// Returns (files, new_count, updated_count)
pub fn get_folder_files(
    file_type: i64,
    sort_type: i64,
    sort_order: i64,
    folder_id: i64,
    folder_path: &str,
    from_db_only: bool,
) -> (Vec<AFile>, u32, u32) {
    fn matches_file_type_filter(filter: i64, file_type: i64) -> bool {
        if filter <= 0 {
            return true;
        }

        let bit = match file_type {
            1 => 1,
            2 => 2,
            3 => 4,
            _ => 0,
        };

        bit > 0 && (filter & bit) == bit
    }

    fn hide_live_photo_companion_videos(files: Vec<AFile>) -> Vec<AFile> {
        let companion_ids: HashSet<i64> = files
            .iter()
            .filter_map(|file| file.live_photo_video_id)
            .collect();

        if companion_ids.is_empty() {
            return files;
        }

        files
            .into_iter()
            .filter(|file| {
                file.id
                    .map(|id| !companion_ids.contains(&id))
                    .unwrap_or(true)
            })
            .collect()
    }

    let mut new_count = 0;
    let mut updated_count = 0;
    let folder = match AFolder::fetch(folder_path) {
        Ok(Some(folder)) if !album_removal_pending(folder.album_id) => folder,
        _ => return (Vec::new(), new_count, updated_count),
    };
    let album = match Album::get_album_by_id(folder.album_id) {
        Ok(album) if !album.excludes_path(Path::new(folder_path)) => album,
        _ => return (Vec::new(), 0, 0),
    };
    let album_sync_lock = album_sync_lock(folder.album_id);
    let _album_sync_guard = match album_sync_lock.lock() {
        Ok(guard) => guard,
        Err(_) => return (Vec::new(), new_count, updated_count),
    };
    let resolved_folder_id = match AFolder::fetch(folder_path) {
        Ok(Some(folder)) if !album_removal_pending(folder.album_id) => {
            let database_folder_id = folder.id.unwrap_or(folder_id);
            if database_folder_id != folder_id {
                eprintln!(
                    "get_folder_files: using folder id {} from DB for path {} instead of stale id {}",
                    database_folder_id, folder_path, folder_id
                );
            }
            database_folder_id
        }
        _ => return (Vec::new(), new_count, updated_count),
    };

    let from_db_only = from_db_only
        || album_scan_active(folder.album_id)
        || Album::relink_is_protected(folder.album_id).unwrap_or(true);
    let mut files: Vec<AFile> = if from_db_only {
        match AFile::get_files_by_folder_id(resolved_folder_id) {
            Ok(files) => files,
            Err(e) => {
                eprintln!("Failed to get files from DB: {}", e);
                Vec::new()
            }
        }
    } else {
        let mut file_list = Vec::new();
        for entry in WalkDir::new(folder_path)
            .min_depth(1)
            .max_depth(1)
            .into_iter()
            .filter_entry(is_visible_or_root)
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
        {
            let path = entry.path();
            let file_path_str = match path.to_str() {
                Some(p) => p,
                None => continue,
            };

            if let Some(ftype) = get_file_type(file_path_str) {
                if !album.allows_file_type(ftype) { continue; }
                match skip_excluded_image(&album, file_path_str, ftype) {
                    Ok(Some(changed)) => {
                        updated_count += changed;
                        continue;
                    }
                    Ok(None) => {},
                    Err(error) => {
                        eprintln!("Failed to retain excluded image: {error}");
                        continue;
                    }
                }
                let now = Utc::now().timestamp_millis();
                match AFile::add_to_db(resolved_folder_id, file_path_str, ftype, now) {
                    Ok((file, status)) => {
                        if status == 1 {
                            new_count += 1;
                        } else if status == 2 {
                            updated_count += 1;
                        }
                        if matches_file_type_filter(file_type, ftype) {
                            file_list.push(file);
                        }
                    }
                    Err(e) => {
                        eprintln!("Failed to add file to DB: {} ({})", file_path_str, e);
                    }
                }
            }
        }
        file_list
    };

    files.retain(|file| album.allows_file_type(file.file_type.unwrap_or_default()));
    files.retain(|file| {
        if file.file_type == Some(2) { return true; }
        let threshold = album.small_image_filter as u32;
        let width = file.width.unwrap_or(0);
        let height = file.height.unwrap_or(0);
        width == 0 || height == 0 || width >= threshold || height >= threshold
    });
    files = hide_live_photo_companion_videos(files);
    files.retain(|file| matches_file_type_filter(file_type, file.file_type.unwrap_or_default()));

    files.sort_by(|a, b| {
        let ordering = match sort_type {
            0 => a.taken_date.cmp(&b.taken_date),   // Taken Date
            1 => a.created_at.cmp(&b.created_at),   // Created Date
            2 => a.modified_at.cmp(&b.modified_at), // Modified Date
            3 => natural_sort_key(&a.name.to_lowercase()) // name
                .cmp(&natural_sort_key(&b.name.to_lowercase())), // support pinyin
            4 => a.size.cmp(&b.size),               // size
            5 => {
                if a.width == b.width {
                    a.height.cmp(&b.height)
                } else {
                    a.width.cmp(&b.width)
                }
            } // dimension
            6 => a.duration.cmp(&b.duration),       // duration
            9 => a.id.cmp(&b.id),                   // ID sort
            _ => a.taken_date.cmp(&b.taken_date),   // Default to taken date
        };
        if sort_order == 1 {
            ordering.reverse()
        } else {
            ordering
        }
    });

    (files, new_count, updated_count)
}

#[derive(serde::Serialize, Default)]
pub struct FolderMtimeSyncResult {
    pub dirty_folder_count: u32,
    pub new_folder_count: u32,
    pub new_file_count: u32,
    pub updated_file_count: u32,
    pub deleted_file_count: u32,
    pub rename_count: u32,
    pub deleted_folder_count: u32,
    pub folder_path_migrations: Vec<FolderPathMigration>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_error: Option<String>,
    #[serde(skip)]
    pub superseded: bool,
}

impl FolderMtimeSyncResult {
    pub fn resumed_with(mut self, next: Self) -> Self {
        self.new_folder_count += next.new_folder_count;
        self.new_file_count += next.new_file_count;
        self.updated_file_count += next.updated_file_count;
        self.deleted_file_count += next.deleted_file_count;
        self.rename_count += next.rename_count;
        self.deleted_folder_count += next.deleted_folder_count;
        self.folder_path_migrations.extend(next.folder_path_migrations);
        self.refresh_error = next.refresh_error;
        self.superseded = next.superseded;
        self.dirty_folder_count = 1;
        self
    }
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderPathMigration {
    pub album_id: i64,
    pub old_path: String,
    pub new_path: String,
}

#[derive(Clone)]
struct SyncedFileTask {
    library_id: String,
    file_id: i64,
    file_path: String,
    file_type: i64,
    orientation: i32,
    album_id: i64,
    invalidate_thumbnail: bool,
}

#[derive(Default)]
struct FolderSyncOutcome {
    new_file_count: u32,
    updated_file_count: u32,
    deleted_file_count: u32,
    rename_count: u32,
    failed_file_count: u32,
    counts: crate::t_sqlite::FolderScanCounts,
    tasks: Vec<SyncedFileTask>,
    superseded: bool,
}

const FOLDER_SYNC_THUMBNAIL_SIZE: u32 = 512;

fn is_path_not_found(err: &str) -> bool {
    err.contains("No such file or directory")
        || err.contains("The system cannot find the file specified")
}

/// Guard to ensure only one folder sync runs at a time. When a new sync
/// starts the previous one is cancelled (its generation is invalidated).
static FOLDER_SYNC_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static ACTIVE_ALBUM_SCANS: Lazy<Mutex<HashSet<i64>>> = Lazy::new(|| Mutex::new(HashSet::new()));
#[derive(Default)]
struct AlbumAccessibilityCache {
    generation: u64,
    ids: HashSet<i64>,
}

impl AlbumAccessibilityCache {
    fn replace_if_current(&mut self, generation: u64, ids: HashSet<i64>) {
        if self.generation == generation { self.ids = ids; }
    }

    fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.ids.clear();
    }
}

static INACCESSIBLE_ALBUM_IDS: Lazy<Mutex<AlbumAccessibilityCache>> =
    Lazy::new(|| Mutex::new(AlbumAccessibilityCache::default()));
static ALBUM_SYNC_LOCKS: Lazy<Mutex<HashMap<i64, Arc<Mutex<()>>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
static ALBUM_SYNC_ASYNC_GATES: Lazy<Mutex<HashMap<i64, Arc<tokio::sync::Semaphore>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

static REMOVING_ALBUMS: Lazy<Mutex<HashMap<i64, usize>>> = Lazy::new(|| Mutex::new(HashMap::new()));

pub(crate) struct AlbumScanGuard {
    album_id: i64,
}

pub(crate) fn has_active_album_scans() -> bool {
    !ACTIVE_ALBUM_SCANS.lock().unwrap().is_empty()
}

impl AlbumScanGuard {
    pub(crate) fn acquire(album_id: i64) -> Result<Self, String> {
        let sync_lock = album_sync_lock(album_id);
        let _sync_guard = sync_lock.lock()
            .map_err(|_| format!("Album sync lock poisoned: {album_id}"))?;
        if album_removal_pending(album_id) {
            return Err(format!("Album {} is being removed", album_id));
        }
        let mut active = ACTIVE_ALBUM_SCANS.lock().unwrap();
        if !active.insert(album_id) {
            return Err(format!("Album {} is already being scanned", album_id));
        }
        Ok(Self { album_id })
    }
}

impl Drop for AlbumScanGuard {
    fn drop(&mut self) {
        ACTIVE_ALBUM_SCANS.lock().unwrap().remove(&self.album_id);
    }
}

/// Marks an album as being removed so no new scan can start while it is being
/// deleted. Cleared automatically on drop.
pub(crate) struct AlbumRemovalGuard {
    album_id: i64,
}

impl AlbumRemovalGuard {
    pub(crate) fn acquire(album_id: i64) -> Self {
        *REMOVING_ALBUMS
            .lock()
            .unwrap()
            .entry(album_id)
            .or_default() += 1;
        Self { album_id }
    }
}

impl Drop for AlbumRemovalGuard {
    fn drop(&mut self) {
        let mut removing = REMOVING_ALBUMS.lock().unwrap();
        if removing.get(&self.album_id).copied().unwrap_or(0) <= 1 {
            removing.remove(&self.album_id);
        } else if let Some(count) = removing.get_mut(&self.album_id) {
            *count -= 1;
        }
    }
}

fn album_removal_pending(album_id: i64) -> bool {
    REMOVING_ALBUMS.lock().unwrap().contains_key(&album_id)
}

fn album_scan_active(album_id: i64) -> bool {
    ACTIVE_ALBUM_SCANS.lock().unwrap().contains(&album_id)
}

pub fn album_sync_lock(album_id: i64) -> Arc<Mutex<()>> {
    ALBUM_SYNC_LOCKS
        .lock()
        .unwrap()
        .entry(album_id)
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

#[derive(Default)]
struct ForegroundSyncCounts {
    waiting: usize,
    active: usize,
}

static FOREGROUND_FOLDER_SYNCS: Lazy<Mutex<HashMap<i64, ForegroundSyncCounts>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
static FOREGROUND_SYNC_NOTIFY: Lazy<tokio::sync::Notify> = Lazy::new(tokio::sync::Notify::new);
static NEXT_FOLDER_SYNC_TOKEN: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);
static LATEST_FOLDER_SYNC_TOKENS: Lazy<Mutex<HashMap<(i64, i64), u64>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

pub fn begin_foreground_folder_sync(album_id: i64, folder_id: i64) -> u64 {
    let token = NEXT_FOLDER_SYNC_TOKEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    LATEST_FOLDER_SYNC_TOKENS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert((album_id, folder_id), token);
    token
}

pub fn folder_sync_is_latest(album_id: i64, folder_id: i64, token: u64) -> bool {
    LATEST_FOLDER_SYNC_TOKENS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&(album_id, folder_id))
        .copied()
        == Some(token)
}

struct WaitingFolderSync {
    album_id: i64,
    activated: bool,
}

impl WaitingFolderSync {
    fn register(album_id: i64) -> Self {
        FOREGROUND_FOLDER_SYNCS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(album_id)
            .or_default()
            .waiting += 1;
        Self {
            album_id,
            activated: false,
        }
    }

    fn activate(&mut self) {
        if self.activated {
            return;
        }
        let mut map = FOREGROUND_FOLDER_SYNCS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let entry = map.entry(self.album_id).or_default();
        entry.waiting = entry.waiting.saturating_sub(1);
        entry.active += 1;
        self.activated = true;
    }
}

impl Drop for WaitingFolderSync {
    fn drop(&mut self) {
        let should_notify = {
            let mut map = FOREGROUND_FOLDER_SYNCS
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = map.get_mut(&self.album_id) {
                if self.activated {
                    entry.active = entry.active.saturating_sub(1);
                } else {
                    entry.waiting = entry.waiting.saturating_sub(1);
                }
                if entry.waiting == 0 && entry.active == 0 {
                    map.remove(&self.album_id);
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if should_notify {
            FOREGROUND_SYNC_NOTIFY.notify_waiters();
        }
    }
}

fn folder_sync_waiting(album_id: i64) -> bool {
    FOREGROUND_FOLDER_SYNCS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&album_id)
        .is_some_and(|counts| counts.waiting > 0)
}

fn folder_sync_foreground_busy(album_id: i64) -> bool {
    FOREGROUND_FOLDER_SYNCS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&album_id)
        .is_some_and(|counts| counts.waiting > 0 || counts.active > 0)
}

pub async fn yield_to_waiting_folder_sync(album_id: i64) {
    loop {
        let notified = FOREGROUND_SYNC_NOTIFY.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if !folder_sync_foreground_busy(album_id) {
            return;
        }
        notified.await;
    }
}

fn album_sync_async_gate(album_id: i64) -> Arc<tokio::sync::Semaphore> {
    ALBUM_SYNC_ASYNC_GATES
        .lock()
        .unwrap()
        .entry(album_id)
        .or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(1)))
        .clone()
}

/// Drop the per-album sync lock entry after deletion. Any stale queued sync
/// revalidates the album before writing and exits safely.
pub fn release_album_sync_lock(album_id: i64) {
    ALBUM_SYNC_LOCKS.lock().unwrap().remove(&album_id);
    ALBUM_SYNC_ASYNC_GATES.lock().unwrap().remove(&album_id);
    LATEST_FOLDER_SYNC_TOKENS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|&(aid, _), _| aid != album_id);
    FOREGROUND_SYNC_NOTIFY.notify_waiters();
}

pub async fn wait_for_album_scan_end(album_id: i64) -> Result<(), String> {
    // Bounded wait: the scan honors the cancellation flag, so it should finish
    // shortly. A deadline prevents `remove_album` from hanging forever if the
    // scan is stuck.
    let deadline = Instant::now() + Duration::from_secs(30);
    while album_scan_active(album_id) {
        if Instant::now() >= deadline {
            return Err(format!(
                "Timed out waiting for album {} scan to finish",
                album_id
            ));
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Ok(())
}

pub(crate) fn cancel_folder_mtime_sync() {
    FOLDER_SYNC_GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

fn sync_generation_valid(generation: u64) -> bool {
    FOLDER_SYNC_GENERATION.load(std::sync::atomic::Ordering::SeqCst) == generation
}

pub fn start_folder_mtime_sync(app_handle: tauri::AppHandle) {
    let Ok(library_id) = crate::t_config::current_library_id() else { return; };
    let generation = FOLDER_SYNC_GENERATION
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        .wrapping_add(1);

    tauri::async_runtime::spawn_blocking(move || {
        match sync_dirty_folders_by_mtime(generation, &library_id) {
            Ok((result, tasks)) => {
                if !sync_generation_valid(generation)
                    || crate::t_config::current_library_id().as_deref() != Ok(library_id.as_str()) {
                    return;
                }
                if !result.folder_path_migrations.is_empty() {
                    let _ = app_handle.emit(
                        "album-folder-paths-migrated",
                        &result.folder_path_migrations,
                    );
                }
                for task in tasks {
                    schedule_synced_file_processing(app_handle.clone(), task);
                }
                if result.dirty_folder_count > 0 || result.new_folder_count > 0 {
                    let _ = app_handle.emit("library-folder-sync-finished", &result);
                    let _ = app_handle.emit("library-total-refreshed", ());
                }
            }
            Err(e) => eprintln!("folder mtime sync failed: {}", e),
        }
    });
}

/// Effective directory change timestamp for startup and incremental folder sync.
/// On Unix (notably macOS File Provider volumes such as OneDrive under
/// `~/Library/CloudStorage`), syncing a new subfolder or file can update
/// `st_ctime` on the parent directory while leaving `st_mtime` at an older
/// cloud timestamp. Taking `max(mtime, ctime)` detects both without a schema
/// migration.
fn folder_sync_timestamp(metadata: &fs::Metadata) -> Option<i64> {
    let modified = systemtime_to_timestamp(metadata.modified().ok());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let ctime = metadata.ctime();
        if ctime > 0 {
            return Some(modified.map_or(ctime, |m| m.max(ctime)));
        }
    }
    modified
}

fn folder_sync_timestamp_for_path(folder_path: &str) -> Result<Option<i64>, String> {
    let metadata = fs::metadata(Path::new(folder_path)).map_err(|e| e.to_string())?;
    Ok(folder_sync_timestamp(&metadata))
}

/// Check every known folder in the current library using directory mtime/ctime.
/// Dirty folders are synced in the background without touching unrelated views.
fn sync_dirty_folders_by_mtime(
    generation: u64,
    expected_library_id: &str,
) -> Result<(FolderMtimeSyncResult, Vec<SyncedFileTask>), String> {
    if crate::t_config::current_library_id()? != expected_library_id {
        return Ok((FolderMtimeSyncResult::default(), Vec::new()));
    }
    let mut dirty_folder_count = 0u32;
    let mut new_folder_count = 0u32;
    let mut new_file_count = 0u32;
    let mut updated_file_count = 0u32;
    let mut deleted_file_count = 0u32;
    let mut rename_count = 0u32;
    let mut deleted_folder_count = 0u32;
    let mut folder_path_migrations = Vec::new();
    let mut tasks = Vec::new();
    let mut queue = Vec::new();
    let mut album_accessibility = HashMap::new();
    let pending_live_photo_folders = FolderScanState::folders_needing_version(
        FolderScanState::LIVE_PHOTO_PAIRING,
        FolderScanState::LIVE_PHOTO_PAIRING_VERSION,
    )?;

    // Read folders before their deferred markers: a concurrently created album
    // publishes its root and marker atomically and must not slip into this batch.
    let folders = AFolder::get_all()?;
    let deferred_albums = FolderScanState::deferred_albums()?;
    // A discovered folder is not necessarily visited: only sync directories whose
    // files have already been indexed, even after restarting the application.
    let unvisited_folders = if deferred_albums.is_empty() {
        HashSet::new()
    } else {
        FolderScanState::unvisited_deferred_folders()?
    };
    for folder in folders {
        if deferred_albums.contains(&folder.album_id)
            && folder.id.is_none_or(|id| unvisited_folders.contains(&id))
        {
            continue;
        }
        if !sync_generation_valid(generation) {
            return Ok((FolderMtimeSyncResult::default(), Vec::new()));
        }
        if album_scan_active(folder.album_id) {
            continue;
        }
        let root_accessible = *album_accessibility
            .entry(folder.album_id)
            .or_insert_with(|| {
                Album::relink_is_protected(folder.album_id)
                    .and_then(|protected| if protected { Ok(false) } else {
                        Album::get_album_by_id(folder.album_id).map(|album| directory_accessible(&album.path))
                    })
                    .unwrap_or(false)
            });
        if !root_accessible {
            continue;
        }
        let folder_ts = match folder_sync_timestamp_for_path(&folder.path) {
            Ok(ts) => ts,
            Err(e) => {
                if is_path_not_found(&e) {
                    // A missing folder may have been renamed or moved outside
                    // its parent. Keep its metadata until an explicit parent
                    // refresh can reconcile or remove it.
                } else {
                    eprintln!(
                        "sync_dirty_folders_by_mtime: failed to stat {} ({})",
                        folder.path, e
                    );
                }
                continue;
            }
        };
        let needs_live_photo_reindex = folder
            .id
            .map(|id| pending_live_photo_folders.contains(&id))
            .unwrap_or(true);
        if folder_ts != folder.modified_at || needs_live_photo_reindex {
            queue.push((folder, folder_ts, needs_live_photo_reindex));
        }
    }

    while let Some((folder, latest_mtime, needs_live_photo_reindex)) = queue.pop() {
        if !sync_generation_valid(generation) {
            return Ok((FolderMtimeSyncResult::default(), Vec::new()));
        }
        if album_scan_active(folder.album_id) || album_removal_pending(folder.album_id) {
            continue;
        }
        let album_sync_lock = album_sync_lock(folder.album_id);
        let _album_sync_guard = album_sync_lock
            .lock()
            .map_err(|_| format!("Album sync lock poisoned: {}", folder.album_id))?;
        if !sync_generation_valid(generation)
            || album_scan_active(folder.album_id)
            || album_removal_pending(folder.album_id)
        {
            continue;
        }
        let Ok(_library_guard) = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK.try_read() else {
            return Ok((FolderMtimeSyncResult::default(), Vec::new()));
        };
        if crate::t_config::current_library_id()? != expected_library_id {
            return Ok((FolderMtimeSyncResult::default(), Vec::new()));
        }
        if Album::relink_is_protected(folder.album_id)?
            || Album::get_album_by_id(folder.album_id).is_err() {
            continue;
        }
        let folder_id = match folder.id {
            Some(id) => id,
            None => continue,
        };
        dirty_folder_count += 1;

        let child_scan = match scan_new_child_folders(folder.album_id, &folder.path, false, &mut folder_path_migrations) {
            Ok(scan) => scan,
            Err(error) => {
                eprintln!("Skipping unreadable folder during mtime sync ({}): {}", folder.path, error);
                continue;
            }
        };
        new_folder_count += child_scan.folders.len() as u32;
        deleted_folder_count += child_scan.deleted_folder_count;
        if !deferred_albums.contains(&folder.album_id) {
            for child in child_scan.folders {
                queue.push((child, None, true));
            }
        }

        let outcome = match sync_folder_direct_files(
            folder_id,
            folder.album_id,
            &folder.path,
            FolderSyncOptions { generation, full_live_photo_reindex: needs_live_photo_reindex, ..Default::default() },
        ) {
            Ok(outcome) => outcome,
            Err(error) => {
                eprintln!("Skipping folder direct sync ({}): {}", folder.path, error);
                continue;
            }
        };
        if sync_generation_valid(generation) {
            FolderScanState::save_counts([(folder_id, &outcome.counts)])?;
        }
        new_file_count += outcome.new_file_count;
        updated_file_count += outcome.updated_file_count;
        deleted_file_count += outcome.deleted_file_count;
        rename_count += outcome.rename_count;
        tasks.extend(outcome.tasks);

        let modified_at = latest_mtime
            .or_else(|| folder_sync_timestamp_for_path(&folder.path).ok().flatten());
        let _ = FolderSubfolderState::update_after_scan(folder.album_id, &[FolderSubfolderState {
            path: folder.path,
            created_at: None,
            modified_at,
            inode: None,
            has_subfolders: child_scan.has_subfolders,
        }]);
    }

    Ok((
        FolderMtimeSyncResult {
            dirty_folder_count,
            new_folder_count,
            new_file_count,
            updated_file_count,
            deleted_file_count,
            rename_count,
            deleted_folder_count,
            folder_path_migrations,
            refresh_error: None,
            superseded: false,
        },
        tasks,
    ))
}

struct ChildFolderScan {
    folders: Vec<AFolder>,
    child_paths: Vec<String>,
    has_subfolders: bool,
    deleted_folder_count: u32,
}

fn scan_new_child_folders(
    album_id: i64,
    folder_path: &str,
    reconcile_removed_children: bool,
    folder_path_migrations: &mut Vec<FolderPathMigration>,
) -> Result<ChildFolderScan, String> {
    let album = Album::get_album_by_id(album_id)?;
    if album.excludes_path(Path::new(folder_path)) {
        return Ok(ChildFolderScan { folders: Vec::new(), child_paths: Vec::new(), has_subfolders: false,
            deleted_folder_count: 0 });
    }
    let entries = fs::read_dir(folder_path).map_err(|e| e.to_string())?;
    let mut has_subfolders = false;
    let mut seen_paths = HashSet::new();

    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        if is_fs_entry_hidden(&entry) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        if album.excludes_path(&entry.path()) { continue; }
        has_subfolders = true;

        let child_path = entry.path().to_string_lossy().to_string();
        seen_paths.insert(child_path.clone());
    }

    let mut new_folders = Vec::new();
    for child_path in &seen_paths {
        if AFolder::fetch(&child_path)?.is_some() {
            continue;
        }
        let inode = FileInfo::new(child_path)
            .ok()
            .map(|info| info.inode as i64)
            .filter(|inode| *inode != 0);
        if let Some(old_path) = AFolder::migrate_path_by_inode(album_id, child_path, inode)? {
            folder_path_migrations.push(FolderPathMigration {
                album_id,
                old_path,
                new_path: child_path.clone(),
            });
        }
        if AFolder::fetch(&child_path)?.is_some() {
            continue;
        }
        new_folders.push(AFolder::add_to_db(album_id, child_path)?);
    }

    // The background mtime sync visits every known folder but preserves
    // missing paths. Avoid loading every album path once per dirty folder;
    // reconciliation is needed only for an explicit subfolder refresh.
    let deleted_folder_count = if reconcile_removed_children {
        AFolder::delete_unseen_direct_children(album_id, folder_path, &seen_paths)? as u32
    } else {
        0
    };

    Ok(ChildFolderScan {
        folders: new_folders,
        child_paths: seen_paths.into_iter().collect(),
        has_subfolders,
        deleted_folder_count,
    })
}

pub(crate) fn is_live_photo_candidate_name(name: &str) -> bool {
    matches!(
        Path::new(name)
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "heic" | "heif" | "hif" | "jpg" | "jpeg" | "mov"
    )
}

#[derive(Default)]
struct FolderSyncOptions<'a> {
    generation: u64,
    full_live_photo_reindex: bool,
    explicit_refresh: bool,
    on_first_batch: Option<(u32, &'a dyn Fn())>,
    on_progress: Option<&'a dyn Fn(usize, usize)>,
}

fn sync_folder_direct_files(
    folder_id: i64,
    album_id: i64,
    folder_path: &str,
    options: FolderSyncOptions<'_>,
) -> Result<FolderSyncOutcome, String> {
    let FolderSyncOptions { generation, full_live_photo_reindex, explicit_refresh, on_first_batch, on_progress } = options;
    let relink_protected = Album::relink_is_protected(album_id)?;
    if !explicit_refresh && relink_protected {
        return Ok(FolderSyncOutcome::default());
    }
    let album = Album::get_album_by_id(album_id)?;
    if album.excludes_path(Path::new(folder_path)) { return Ok(FolderSyncOutcome::default()); }
    let library_id = crate::t_config::current_library_id()?;
    let scan_time = Utc::now().timestamp_millis();
    let mut seen_names = HashSet::new();
    let mut seen_inodes = HashSet::new();
    let mut new_count = 0u32;
    let mut updated_count = 0u32;
    let mut rename_count = 0u32;
    let mut tasks = Vec::new();
    let mut live_photo_affected_names = HashSet::new();
    let mut failed_file_count = 0;
    let mut counts = crate::t_sqlite::FolderScanCounts::default();

    // Helper to check background cancellation (generation 0 = foreground, never cancels).
    let is_cancelled =
        || generation != 0 && (!sync_generation_valid(generation) || album_scan_active(album_id));
    let mut superseded = false;

    // Build a map of file_id → (db_id, db_name) for rename detection.
    // Use the stored inode from the DB record — this works even when the
    // file has been renamed and the old path no longer exists on disk.
    let existing_files = AFile::get_files_by_folder_id(folder_id)?;
    // Existing folders must finish rename/deletion reconciliation before being refreshed.
    let on_first_batch = on_first_batch.filter(|_| existing_files.is_empty());
    let db_inodes: HashMap<u64, (i64, String)> = {
        let mut map = HashMap::new();
        for file in existing_files {
            if let (Some(id), Some(inode)) = (file.id, file.inode) {
                if inode > 0 {
                    map.insert(inode as u64, (id, file.name));
                }
            }
        }
        map
    };

    let mut current = 0;
    let mut last_progress = Instant::now();
    // A zero total means discovery is still in progress; do not pre-read the directory.
    if let Some(report) = on_progress { report(0, 0); }
    for entry in WalkDir::new(folder_path)
        .min_depth(1)
        .max_depth(1)
        .into_iter()
        .filter_entry(is_visible_or_root)
    {
        if generation == 0 && !explicit_refresh && folder_sync_waiting(album_id) {
            superseded = true;
            break;
        }
        let entry = entry.map_err(|error| error.to_string())?;
        if !entry.file_type().is_file() { continue; }
        if let Some(report) = on_progress {
            if last_progress.elapsed() >= Duration::from_millis(200) {
                report(current, 0);
                last_progress = Instant::now();
            }
        }
        current += 1;
        let path = entry.path();
        let file_path_str = match path.to_str() {
            Some(p) => p,
            None => continue,
        };
        let file_name = get_file_name(file_path_str);
        seen_names.insert(file_name.clone());

        // Record file_id for rename detection.
        if let Some(fid) = file_id(path) {
            seen_inodes.insert(fid);
        }

        if let Some(ftype) = get_file_type(file_path_str) {
            if !album.allows_file_type(ftype) { continue; }
            match skip_excluded_image(&album, file_path_str, ftype) {
                Ok(None) => {}
                Ok(Some(changed)) => {
                    updated_count += changed;
                    if changed > 0 && is_live_photo_candidate_name(&file_name) {
                        live_photo_affected_names.insert(file_name.clone());
                    }
                    continue;
                }
                Err(error) => {
                    failed_file_count += 1;
                    counts.failed_size += fs::metadata(file_path_str).map(|m| m.len()).unwrap_or(0);
                    eprintln!("sync_folder: failed to retain excluded image {file_path_str}: {error}");
                    continue;
                }
            }
            // Check for rename: a file whose file_id matches a known DB record
            // with a different name.
            let renamed: Option<(i64, String)> = file_id(path).and_then(|fid| {
                if fid > 0 {
                    db_inodes.get(&fid).and_then(|(db_id, db_name)| {
                        if db_name != &file_name {
                            Some((*db_id, db_name.clone()))
                        } else {
                            None
                        }
                    })
                } else {
                    None
                }
            });

            if let Some((db_id, old_file_name)) = renamed {
                if is_cancelled() {
                    return Ok(FolderSyncOutcome::default());
                }
                // Update the existing DB record to point to the new name/path.
                let renamed_file = if content_readable(file_path_str) {
                    AFile::update_file_info(db_id, file_path_str, scan_time)
                } else {
                    AFile::update_path(db_id, file_path_str, scan_time)
                };
                let updated_file = match renamed_file {
                    Ok(Some(file)) => file,
                    result => {
                        failed_file_count += 1;
                        counts.failed_size += fs::metadata(file_path_str).map(|m| m.len()).unwrap_or(0);
                        let error = result.err().unwrap_or_else(|| "Catalog row not found".into());
                        eprintln!("sync_folder: failed to update renamed file {file_path_str}: {error}");
                        continue;
                    }
                };
                rename_count += 1;
                if is_live_photo_candidate_name(&file_name) {
                    live_photo_affected_names.insert(file_name.clone());
                }
                if is_live_photo_candidate_name(&old_file_name) {
                    live_photo_affected_names.insert(old_file_name);
                }
                if should_process_synced_file(&updated_file, ftype, album.small_image_filter) {
                    tasks.push(SyncedFileTask {
                        library_id: library_id.clone(),
                        file_id: db_id,
                        file_path: file_path_str.to_string(),
                        file_type: ftype,
                        orientation: updated_file.e_orientation.unwrap_or(1) as i32,
                        album_id,
                        invalidate_thumbnail: false,
                    });
                }
            } else {
                if is_cancelled() {
                    return Ok(FolderSyncOutcome::default());
                }
                match AFile::add_to_db(folder_id, file_path_str, ftype, scan_time) {
                    Ok((file, status)) => {
                        if status == 1 {
                            new_count += 1;
                            if let Some((batch_size, notify)) = on_first_batch {
                                if new_count == batch_size { notify(); }
                            }
                            if is_live_photo_candidate_name(&file_name) {
                                live_photo_affected_names.insert(file_name.clone());
                            }
                        } else if status == 2 {
                            updated_count += 1;
                            if is_live_photo_candidate_name(&file_name) {
                                live_photo_affected_names.insert(file_name.clone());
                            }
                        }
                        if should_process_synced_file(&file, ftype, album.small_image_filter) {
                            if let Some(file_id) = file.id {
                                tasks.push(SyncedFileTask {
                                    library_id: library_id.clone(),
                                    file_id,
                                    file_path: file_path_str.to_string(),
                                    file_type: ftype,
                                    orientation: file.e_orientation.unwrap_or(1) as i32,
                                    album_id,
                                    invalidate_thumbnail: status == 2,
                                });
                            }
                        }
                    }
                    Err(e) => {
                        failed_file_count += 1;
                        counts.failed_size += fs::metadata(file_path_str).map(|m| m.len()).unwrap_or(0);
                        eprintln!(
                            "sync_folder: failed to add file to DB: {} ({})",
                            file_path_str, e
                        );
                    }
                }
            }
        } else if !is_ignored_scan_sidecar(path) {
            counts.skipped_count += 1;
            counts.skipped_size += entry.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }

    // Delete DB records that are truly gone (name not on disk AND file_id not seen).
    // Uses the stored inode so rename detection works even when the old path
    // no longer exists on disk.
    if is_cancelled() {
        return Ok(FolderSyncOutcome::default());
    }
    let album = Album::get_album_by_id(album_id).map_err(|e| e.to_string())?;
    if !directory_accessible(&album.path) || !directory_accessible(folder_path) {
        return Err(format!(
            "Folder became inaccessible during sync: {}",
            folder_path
        ));
    }
    // Keep unmatched metadata throughout Relink protection, including manual refreshes.
    let deleted_count: u32 = if relink_protected || superseded { 0 } else {
        let mut count = 0u32;
        for file in AFile::get_files_by_folder_id(folder_id)? {
            if !file.album_visible || seen_names.contains(&file.name) {
                continue;
            }
            let still_exists = file
                .inode
                .map(|ino| ino > 0 && seen_inodes.contains(&(ino as u64)))
                .unwrap_or(false);
            if still_exists {
                continue;
            }
            if let Some(id) = file.id {
                if is_cancelled() {
                    return Ok(FolderSyncOutcome::default());
                }
                match AFile::delete(id) {
                    Ok(deleted) => {
                        count += deleted as u32;
                        if is_live_photo_candidate_name(&file.name) {
                            live_photo_affected_names.insert(file.name);
                        }
                    }
                    Err(error) => {
                        failed_file_count += 1;
                        counts.failed_size += file.size.max(0) as u64;
                        eprintln!("sync_folder: failed to remove missing file {}: {error}", file.name);
                    }
                }
            }
        }
        count
    };

    let full_live_photo_reindex = full_live_photo_reindex && !superseded;
    if full_live_photo_reindex {
        let files = AFile::get_files_by_folder_id(folder_id).map_err(|error| {
            format!(
                "Failed to load Live Photo reindex candidates for folder {}: {}",
                folder_path, error
            )
        })?;
        for file in files {
            if is_live_photo_candidate_name(&file.name) {
                live_photo_affected_names.insert(file.name);
            }
        }
    }

    let pairing_result =
        AFile::pair_live_photos_in_folder(
            folder_id,
            &live_photo_affected_names,
            full_live_photo_reindex,
        );
    if full_live_photo_reindex {
        pairing_result.map_err(|error| {
            format!(
                "Failed to complete Live Photo reindex for folder {}: {}",
                folder_path, error
            )
        })?;
        FolderScanState::mark_completed(
            folder_id,
            FolderScanState::LIVE_PHOTO_PAIRING,
            FolderScanState::LIVE_PHOTO_PAIRING_VERSION,
        )
        .map_err(|error| {
            format!(
                "Failed to mark Live Photo reindex complete for folder {}: {}",
                folder_path, error
            )
        })?;
    } else if let Err(error) = pairing_result {
        eprintln!(
            "Failed to pair Live Photos in folder {}: {}",
            folder_path, error
        );
    }

    if let Some(report) = on_progress { report(current, current); }
    counts.failed_count = failed_file_count as u64;
    Ok(FolderSyncOutcome {
        new_file_count: new_count,
        updated_file_count: updated_count,
        deleted_file_count: deleted_count,
        rename_count,
        failed_file_count,
        counts,
        tasks,
        superseded,
    })
}

fn pair_live_photos_after_album_index(album_id: i64) -> Result<(), String> {
    for folder in AFolder::get_in_album(album_id)? {
        let folder_id = folder
            .id
            .ok_or_else(|| format!("Folder has no id: {}", folder.path))?;

        // A Live Photo always has a MOV companion. Avoid loading every file
        // and constructing pairing candidates for ordinary folders, while
        // still clearing associations whose companion MOV was removed.
        let (has_mov, has_live_photo_pairs) = AFile::live_photo_folder_state(folder_id)?;
        if !has_mov {
            if has_live_photo_pairs {
                AFile::clear_live_photo_pairs_in_folder(folder_id)?;
            }
            continue;
        }

        let files = AFile::get_files_by_folder_id(folder_id)?;
        let affected_names = files
            .into_iter()
            .filter_map(|file| is_live_photo_candidate_name(&file.name).then_some(file.name))
            .collect::<HashSet<_>>();

        let refresh_missing_identifiers = FolderScanState::needs_version(
            folder_id,
            FolderScanState::LIVE_PHOTO_PAIRING,
            FolderScanState::LIVE_PHOTO_PAIRING_VERSION,
        )?;
        AFile::pair_live_photos_in_folder(
            folder_id,
            &affected_names,
            refresh_missing_identifiers,
        )?;
        FolderScanState::mark_completed(
            folder_id,
            FolderScanState::LIVE_PHOTO_PAIRING,
            FolderScanState::LIVE_PHOTO_PAIRING_VERSION,
        )?;
    }
    Ok(())
}

/// RAW+JPEG pairing is derived from the complete folder index, just like Live
/// Photo pairing.  Doing this after an album scan covers files which already
/// existed before grouping was enabled and folders not touched by an
/// incremental mtime sync.
static RAW_PAIR_GROUPING: Mutex<Option<bool>> = Mutex::new(None);

pub(crate) fn effective_group_raw_jpeg_pairs(fallback: bool) -> bool {
    RAW_PAIR_GROUPING
        .lock()
        .ok()
        .and_then(|grouping| *grouping)
        .unwrap_or(fallback)
}

pub(crate) fn reconcile_raw_pair_grouping(enabled: bool) -> Result<(), String> {
    let mut grouping = RAW_PAIR_GROUPING.lock().map_err(|error| error.to_string())?;
    *grouping = Some(enabled);
    AFile::reconcile_raw_jpeg_pairs(enabled)
}

pub(crate) fn reconcile_raw_pairs_in_folder(folder_id: i64, fallback: bool) -> Result<usize, String> {
    if effective_group_raw_jpeg_pairs(fallback) {
        AFile::pair_raw_jpeg_in_folder(folder_id)
    } else {
        AFile::clear_raw_jpeg_pairs_in_folder(folder_id)
    }
}

fn reconcile_raw_jpeg_pairs_after_album_index(
    album_id: i64,
    group_raw_jpeg_pairs: bool,
) -> Result<(), String> {
    if !effective_group_raw_jpeg_pairs(group_raw_jpeg_pairs) {
        AFile::clear_raw_jpeg_pairs_in_album(album_id)?;
        return Ok(());
    }
    for folder in AFolder::get_in_album(album_id)? {
        let folder_id = folder
            .id
            .ok_or_else(|| format!("Folder has no id: {}", folder.path))?;
        AFile::pair_raw_jpeg_in_folder(folder_id)?;
    }
    Ok(())
}

fn folder_files_changed(album: &Album, folder_id: i64, folder_path: &str, check_existing: bool) -> Result<bool, String> {
    if album.excludes_path(Path::new(folder_path)) {
        return Ok(false);
    }
    let mut files = AFile::file_stats_in_folder(folder_id)?;
    let check_xmp = crate::metadata::xmp::is_xmp_import_enabled();
    let min_scan_time = files.values().map(|(_, _, scanned)| *scanned).min();
    for entry in WalkDir::new(folder_path)
        .min_depth(1)
        .max_depth(1)
        .into_iter()
        .filter_entry(is_visible_or_root)
    {
        let entry = entry.map_err(|error| error.to_string())?;
        let Some(name) = entry.file_name().to_str() else { continue };
        let indexed_stat = files.remove(name);
        if !entry.file_type().is_file() {
            if check_existing && indexed_stat.is_some() {
                return Ok(true);
            }
            continue;
        }
        if let Some((size, modified, _)) = indexed_stat {
            if check_existing {
                let metadata = entry.metadata().map_err(|error| error.to_string())?;
                if metadata.len() as i64 != size
                    || systemtime_to_timestamp(metadata.modified().ok()) != modified
                {
                    return Ok(true);
                }
            }
            continue;
        }
        if check_xmp
            && entry
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("xmp"))
        {
            if let Some(scanned) = min_scan_time {
                if let Some(modified) = entry.metadata().ok().and_then(|m| m.modified().ok()) {
                    if chrono::DateTime::<chrono::Utc>::from(modified).timestamp_millis() > scanned {
                        return Ok(true);
                    }
                }
            }
            continue;
        }
        let Some(path) = entry.path().to_str() else { continue };
        if let Some(file_type) = get_file_type(path) {
            if album.allows_file_type(file_type)
                && excluded_image_dimensions(path, file_type, album.small_image_filter).is_none()
            {
                return Ok(true);
            }
        }
    }
    Ok(check_existing && !files.is_empty())
}

/// Sync the opened folder, including changes that leave its mtime unchanged.
pub fn sync_single_folder(
    app_handle: &tauri::AppHandle,
    expected_library_id: &str,
    album_id: i64,
    folder_id: Option<i64>,
    folder_path: &str,
    group_raw_jpeg_pairs: bool,
    on_first_batch: Option<(u32, &dyn Fn())>,
) -> Result<FolderMtimeSyncResult, String> {
    // A complete album scan owns folder and file reconciliation for this
    // album. Skip foreground refreshes until it finishes to avoid concurrent
    // writes based on different filesystem snapshots.
    let refresh_tree = folder_id.is_none();
    let resuming = !refresh_tree && on_first_batch.is_none();
    let unavailable = || {
        if refresh_tree {
            Err("Album scan or removal is already in progress.".to_string())
        } else {
            Ok(FolderMtimeSyncResult::default())
        }
    };
    if album_scan_active(album_id) || album_removal_pending(album_id) {
        return unavailable();
    }
    let album_sync_lock = album_sync_lock(album_id);
    // Keep `foreground_sync` alive until AFTER `_album_sync_guard` drops so
    // resuming syncs and background thumb/embedding tasks stay parked until
    // this foreground folder sync finishes and releases the album lock.
    let mut foreground_sync =
        (!refresh_tree && !resuming).then(|| WaitingFolderSync::register(album_id));
    let _album_sync_guard = album_sync_lock
        .lock()
        .map_err(|_| format!("Album sync lock poisoned: {}", album_id))?;
    if let Some(sync) = foreground_sync.as_mut() {
        sync.activate();
    }
    if album_scan_active(album_id) || album_removal_pending(album_id) {
        return unavailable();
    }

    // Wait for the album without pinning the library. Never wait for a library
    // writer while holding the album lock: other callers take these locks in reverse order.
    let _library_guard = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK.try_read()
        .map_err(|_| "Library changed".to_string())?;
    if crate::t_config::current_library_id()? != expected_library_id {
        return Err("Library changed".to_string());
    }

    let relink_protected = Album::relink_is_protected(album_id)?;
    if !refresh_tree && relink_protected {
        return Ok(FolderMtimeSyncResult::default());
    }
    let album = Album::get_album_by_id(album_id).map_err(|e| e.to_string())?;
    if !directory_accessible(&album.path) {
        return Err(format!("Album folder is not accessible: {}", album.path));
    }

    let folder_ts = match folder_sync_timestamp_for_path(folder_path) {
        Ok(ts) => ts,
        Err(e) => {
            if !refresh_tree && is_path_not_found(&e) {
                // Keep missing folders until an explicit parent refresh can
                // reconcile a rename or remove an intentionally deleted path.
                return Ok(FolderMtimeSyncResult::default());
            }
            return Err(e);
        }
    };
    let folder =
        AFolder::fetch(folder_path)?.ok_or_else(|| format!("Folder not found: {}", folder_path))?;

    let resolved_folder_id = folder
        .id
        .ok_or_else(|| format!("Folder has no id: {}", folder_path))?;
    if let Some(folder_id) = folder_id.filter(|id| *id != resolved_folder_id) {
        eprintln!(
            "sync_single_folder: using DB folder id {} for path {} instead of stale id {}",
            resolved_folder_id, folder_path, folder_id
        );
    }
    if folder.album_id != album_id {
        return Err(format!(
            "Folder album_id mismatch: expected {}, found {}",
            album_id, folder.album_id
        ));
    }

    let library_id = crate::t_config::current_library_id().unwrap_or_default();
    let report_progress = |current: usize, total: usize| {
        let _ = app_handle.emit("folder-scan-progress", serde_json::json!({
            "libraryId": library_id, "albumId": album_id, "path": folder_path,
            "current": current, "total": total, "running": true,
        }));
    };
    let mut result = FolderMtimeSyncResult::default();
    let sync = (|| -> Result<(), String> {
        let child_scan = scan_new_child_folders(album_id, folder_path, refresh_tree && !relink_protected, &mut result.folder_path_migrations)?;
        result.new_folder_count = child_scan.folders.len() as u32;
        result.deleted_folder_count = child_scan.deleted_folder_count;
        if refresh_tree {
            let mut pending = child_scan.child_paths;
            let mut subfolder_flags = vec![(folder_path.to_string(), child_scan.has_subfolders)];
            let tree_scan = (|| -> Result<(), String> {
                while let Some(path) = pending.pop() {
                    let scan = scan_new_child_folders(album_id, &path, !relink_protected, &mut result.folder_path_migrations)?;
                    result.new_folder_count += scan.folders.len() as u32;
                    result.deleted_folder_count += scan.deleted_folder_count;
                    subfolder_flags.push((path, scan.has_subfolders));
                    pending.extend(scan.child_paths);
                }
                Ok(())
            })();
            let flag_update = FolderSubfolderState::update_subfolder_flags(album_id, &subfolder_flags);
            tree_scan?;
            flag_update?;
        }
        let folder_layout_changed = result.deleted_folder_count > 0 || !result.folder_path_migrations.is_empty()
            || (!refresh_tree && result.new_folder_count > 0);

        let needs_live_photo_reindex = FolderScanState::needs_version(
            resolved_folder_id,
            FolderScanState::LIVE_PHOTO_PAIRING,
            FolderScanState::LIVE_PHOTO_PAIRING_VERSION,
        )?;
        let (cloud_flags_changed, needs_cloud_indexing) =
            if folder_ts == folder.modified_at && !needs_live_photo_reindex {
                AFile::refresh_cloud_state(resolved_folder_id, folder_path)?
            } else {
                (false, false)
            };
        let scan_failed = FolderScanState::directory_scan_failed(resolved_folder_id)?;
        let needs_file_sync = refresh_tree || scan_failed.is_none() || folder_ts != folder.modified_at
            || needs_live_photo_reindex || needs_cloud_indexing
            || (scan_failed != Some(true) && folder_files_changed(&album, resolved_folder_id, folder_path, false)?);
        let (failed_file_count, synced_tasks, superseded) = if needs_file_sync {
            let outcome = sync_folder_direct_files(
                resolved_folder_id,
                album_id,
                folder_path,
                FolderSyncOptions {
                    full_live_photo_reindex: needs_live_photo_reindex, explicit_refresh: refresh_tree,
                    on_first_batch, on_progress: Some(&report_progress), ..Default::default()
                },
            )?;
            if !outcome.superseded {
                FolderScanState::save_counts([(resolved_folder_id, &outcome.counts)])?;
            }
            result.new_file_count = outcome.new_file_count;
            result.updated_file_count = outcome.updated_file_count;
            result.deleted_file_count = outcome.deleted_file_count;
            result.rename_count = outcome.rename_count;
            (outcome.failed_file_count, outcome.tasks, outcome.superseded)
        } else {
            (0, Vec::new(), false)
        };
        if superseded {
            // Queue thumbnail/embedding processing for files already inserted during
            // this partial pass (background tasks yield while newer foreground syncs
            // are active), but defer RAW/JPEG pair reconciliation until the folder
            // finishes scanning so an incomplete snapshot never pairs/unpairs early.
            if !synced_tasks.is_empty() {
                for task in synced_tasks {
                    schedule_synced_file_processing(app_handle.clone(), task);
                }
            }
            result.superseded = true;
            return Ok(());
        }
        let raw_pairing_changed = reconcile_raw_pairs_in_folder(resolved_folder_id, group_raw_jpeg_pairs)? > 0;
        if !synced_tasks.is_empty() {
            let paired_companions = crate::t_sqlite::open_conn()
                .and_then(|conn| AFile::paired_companion_ids_in_folders(&conn, &[resolved_folder_id]))
                .unwrap_or_default();
            for task in synced_tasks {
                if paired_companions.contains(&task.file_id) {
                    continue;
                }
                schedule_synced_file_processing(app_handle.clone(), task);
            }
        }
        if refresh_tree && failed_file_count > 0 {
            return Err(format!("Failed to synchronize {failed_file_count} file(s)"));
        }
        let state_update = FolderSubfolderState::update_after_scan(album_id, &[FolderSubfolderState {
            path: folder_path.to_string(),
            created_at: None,
            modified_at: folder_ts,
            inode: None,
            has_subfolders: child_scan.has_subfolders,
        }]);
        if refresh_tree {
            state_update?;
        }
        result.dirty_folder_count = u32::from(
            raw_pairing_changed || needs_live_photo_reindex || needs_cloud_indexing || cloud_flags_changed
                || folder_layout_changed || result.new_file_count > 0 || result.updated_file_count > 0
                || result.deleted_file_count > 0 || result.rename_count > 0,
        );
        let _ = app_handle.emit("album-folder-scanned", serde_json::json!({
            "libraryId": crate::t_config::current_library_id().unwrap_or_default(),
            "albumId": album_id,
            "path": folder_path,
            "changed": result.dirty_folder_count > 0,
        }));
        if result.new_file_count > 0 || result.updated_file_count > 0 {
            if let Ok(lib_id) = crate::t_config::current_library_id() {
                spawn_background_embedding_worker(app_handle.clone(), lib_id);
            }
        }
        Ok(())
    })();
    let _ = app_handle.emit("folder-scan-progress", serde_json::json!({
        "libraryId": library_id, "albumId": album_id, "path": folder_path, "running": false,
    }));
    if let Err(error) = sync {
        if !refresh_tree {
            return Err(error);
        }
        // A filesystem or DB error can occur after earlier changes were committed.
        // Refresh the affected scope and report the failure in the same response.
        result.dirty_folder_count = 1;
        result.refresh_error = Some(error);
    }
    Ok(result)
}

fn should_process_synced_file(file: &AFile, file_type: i64, threshold: i64) -> bool {
    if file.cloud_only || !file.album_visible || dimensions_excluded(file_type, file.width.unwrap_or(0), file.height.unwrap_or(0), threshold) { return false; }
    if !file.has_thumbnail.unwrap_or(false) {
        return true;
    }
    matches!(file_type, 1 | 3) && !file.has_embedding.unwrap_or(false)
}

#[cfg(test)]
mod folder_refresh_tests {
    use super::*;
    use crate::t_sqlite::{open_conn, TEST_DB_PATH};

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            TEST_DB_PATH.with(|path| path.replace(None));
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn first_batch_is_emitted_once_only_for_an_initially_empty_directory() {
        use crate::t_sqlite::scan_test_support::Catalog;
        let fixture = Catalog::new();
        let (album, folder) = fixture.album("photos", false);
        for i in 0..5 {
            image::RgbImage::new(4, 4).save(fixture.0.join(format!("photos/{i}.png"))).unwrap();
        }
        let calls = std::cell::Cell::new(0);
        let notify = || calls.set(calls.get() + 1);
        let first = sync_folder_direct_files(folder.id.unwrap(), album.id.unwrap(), &folder.path,
            FolderSyncOptions { on_first_batch: Some((2, &notify)), ..Default::default() }).unwrap();
        assert_eq!(first.new_file_count, 5);
        assert_eq!(calls.get(), 1);
        let second = sync_folder_direct_files(folder.id.unwrap(), album.id.unwrap(), &folder.path,
            FolderSyncOptions { on_first_batch: Some((1, &notify)), ..Default::default() }).unwrap();
        assert_eq!(second.new_file_count, 0);
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_waiting_folder_sync_stops_the_running_one_and_the_next_visit_finishes_it() {
        use crate::t_sqlite::scan_test_support::Catalog;
        let fixture = Catalog::new();
        let (album, folder) = fixture.album("photos", false);
        let (album_id, folder_id) = (album.id.unwrap(), folder.id.unwrap());
        for i in 0..5 {
            image::RgbImage::new(4, 4).save(fixture.0.join(format!("photos/{i}.png"))).unwrap();
        }
        let waiting = std::cell::RefCell::new(None);
        let notify = || { *waiting.borrow_mut() = Some(WaitingFolderSync::register(album_id)); };
        let first = sync_folder_direct_files(folder_id, album_id, &folder.path,
            FolderSyncOptions { on_first_batch: Some((2, &notify)), ..Default::default() }).unwrap();
        assert!(first.superseded);
        assert_eq!(first.new_file_count, 2);
        assert_eq!(first.deleted_file_count, 0);

        let refresh = sync_folder_direct_files(folder_id, album_id, &folder.path,
            FolderSyncOptions { explicit_refresh: true, ..Default::default() }).unwrap();
        assert!(!refresh.superseded);
        waiting.borrow_mut().take();
        assert!(!folder_sync_waiting(album_id));
        assert_eq!(refresh.new_file_count, 3);
    }

    #[tokio::test]
    async fn active_foreground_sync_keeps_yield_parked_and_supersedes_older_folder_tokens() {
        let album_id = 9_876_543;
        let folder_id = 42;
        let t1 = begin_foreground_folder_sync(album_id, folder_id);
        assert!(folder_sync_is_latest(album_id, folder_id, t1));
        let t2 = begin_foreground_folder_sync(album_id, folder_id);
        assert!(!folder_sync_is_latest(album_id, folder_id, t1));
        assert!(folder_sync_is_latest(album_id, folder_id, t2));

        let mut guard = WaitingFolderSync::register(album_id);
        assert!(folder_sync_waiting(album_id));
        assert!(folder_sync_foreground_busy(album_id));

        guard.activate();
        assert!(!folder_sync_waiting(album_id));
        assert!(folder_sync_foreground_busy(album_id));

        let waiter = tokio::spawn(async move {
            yield_to_waiting_folder_sync(album_id).await;
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!waiter.is_finished());

        drop(guard);
        assert!(!folder_sync_foreground_busy(album_id));
        tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("yield waiter should wake when active foreground sync finishes")
            .unwrap();
        release_album_sync_lock(album_id);
    }

    #[tokio::test]
    async fn busy_library_work_retries_after_a_writer_releases_the_lock() {
        let lock = std::sync::Arc::new(std::sync::RwLock::new(()));
        let writer_lock = lock.clone();
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || {
            let _guard = writer_lock.write().unwrap();
            locked_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        });
        locked_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let mut attempts = 0;
        let result = tokio::time::timeout(Duration::from_secs(2), retry_busy_library_work(|| {
            attempts += 1;
            let result = match lock.try_read() {
                Ok(_) => Ok(LibraryWork::Ready(42)),
                Err(std::sync::TryLockError::WouldBlock) => {
                    if attempts == 1 { release_tx.send(()).unwrap(); }
                    Ok(LibraryWork::Busy)
                }
                Err(error) => Err(error.to_string()),
            };
            std::future::ready(result)
        })).await.unwrap().unwrap();
        writer.join().unwrap();
        assert_eq!(result, 42);
        assert!(attempts >= 2);
    }

    #[tokio::test]
    async fn actual_processing_errors_are_not_automatically_retried() {
        let mut attempts = 0;
        let result: Result<(), String> = retry_busy_library_work(|| {
            attempts += 1;
            std::future::ready(Err("decode failed".to_string()))
        }).await;
        assert_eq!(result.unwrap_err(), "decode failed");
        assert_eq!(attempts, 1);
    }

    #[test]
    fn relink_browsing_preserves_missing_files_and_metadata_after_reopening_catalog() {
        let root =
            Fixture(std::env::temp_dir().join(format!("lap-relink-browse-{}", uuid::Uuid::new_v4())));
        fs::create_dir(&root.0).unwrap();
        let old = root.0.join("offline");
        let target = root.0.join("new");
        fs::create_dir_all(target.join("child")).unwrap();
        fs::write(target.join("child/added.jpg"), b"new").unwrap();
        TEST_DB_PATH
            .with(|path| path.replace(Some(root.0.join("catalog.db").to_str().unwrap().to_owned())));
        {
            let mut conn = open_conn().unwrap();
            conn.execute_batch("PRAGMA foreign_keys=ON;
                CREATE TABLE albums(id INTEGER PRIMARY KEY,path TEXT);
                CREATE TABLE afolders(id INTEGER PRIMARY KEY,album_id INTEGER,path TEXT,name TEXT,inode INTEGER);
                CREATE TABLE afiles(id INTEGER PRIMARY KEY,folder_id INTEGER,name TEXT,rating INTEGER,comments TEXT,inode INTEGER);
                CREATE TABLE tags(file_id INTEGER REFERENCES afiles(id) ON DELETE CASCADE,tag TEXT);
                CREATE TABLE collections(file_id INTEGER REFERENCES afiles(id) ON DELETE CASCADE,name TEXT);
                INSERT INTO afiles VALUES(100,10,'missing.jpg',5,'keep',123);
                INSERT INTO tags VALUES(100,'important');
                INSERT INTO collections VALUES(100,'favorites');").unwrap();
            conn.execute("INSERT INTO albums VALUES(1,?1)", [old.to_str().unwrap()])
                .unwrap();
            conn.execute(
                "INSERT INTO afolders VALUES(10,1,?1,'child',456)",
                [old.join("child").to_str().unwrap()],
            )
            .unwrap();
            Album::apply_relink(
                &mut conn,
                1,
                old.to_str().unwrap(),
                target.to_str().unwrap(),
                &[],
            )
            .unwrap();
        }
        assert!(Album::relink_is_protected(1).unwrap());
        // Both foreground browsing and background direct-file sync use this guarded path.
        for generation in [0, 1] {
            let outcome = sync_folder_direct_files(
                10,
                1,
                target.join("child").to_str().unwrap(),
                FolderSyncOptions { generation, ..Default::default() },
            )
            .unwrap();
            assert_eq!(outcome.deleted_file_count, 0);
            assert_eq!(outcome.new_file_count, 0);
        }
        let conn = open_conn().unwrap();
        let saved: (i64, String, String, String) = conn.query_row(
            "SELECT a.rating,a.comments,t.tag,c.name FROM afiles a JOIN tags t ON t.file_id=a.id JOIN collections c ON c.file_id=a.id WHERE a.id=100",
            [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
        ).unwrap();
        assert_eq!(
            saved,
            (5, "keep".into(), "important".into(), "favorites".into())
        );
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM afiles", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        Album::clear_relink_protection(1).unwrap();
        assert!(!Album::relink_is_protected(1).unwrap());
    }

    #[test]
    fn manual_refresh_detects_a_same_name_edit_when_folder_mtime_is_unchanged() {
        let root = Fixture(std::env::temp_dir().join(format!("lap-folder-refresh-{}", uuid::Uuid::new_v4())));
        fs::create_dir(&root.0).unwrap();
        let folder = root.0.join("photos");
        fs::create_dir(&folder).unwrap();
        let file = folder.join("image.jpg");
        fs::write(&file, b"original").unwrap();
        let folder_path = folder.to_str().unwrap();
        let initial_folder_mtime = FileInfo::new(folder_path).unwrap().modified;
        let modified = systemtime_to_timestamp(fs::metadata(&file).unwrap().modified().ok());
        TEST_DB_PATH.with(|path| path.replace(Some(root.0.join("catalog.db").to_str().unwrap().to_string())));
        let conn = open_conn().unwrap();
        conn.execute_batch("CREATE TABLE afiles (folder_id INTEGER, name TEXT, size INTEGER, modified_at INTEGER, last_scan_time INTEGER);").unwrap();
        conn.execute("INSERT INTO afiles VALUES (1, 'image.jpg', 8, ?1, 1000)", [modified]).unwrap();
        let album: Album = serde_json::from_value(serde_json::json!({
            "name": "photos", "path": folder_path, "file_types": 7,
            "small_image_filter": 0, "excluded_folders": [],
        })).unwrap();

        assert!(!folder_files_changed(&album, 1, folder_path, true).unwrap());
        fs::write(&file, b"replacement with a different size").unwrap();
        assert_eq!(FileInfo::new(folder_path).unwrap().modified, initial_folder_mtime);
        assert!(!folder_files_changed(&album, 1, folder_path, false).unwrap());
        assert!(folder_files_changed(&album, 1, folder_path, true).unwrap());

        fs::remove_file(&file).unwrap();
        assert!(folder_files_changed(&album, 1, folder_path, true).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn folder_sync_timestamp_uses_ctime_when_mtime_is_older() {
        use std::os::unix::fs::MetadataExt;
        let root = Fixture(std::env::temp_dir().join(format!(
            "lap-folder-ctime-{}",
            uuid::Uuid::new_v4()
        )));
        fs::create_dir(&root.0).unwrap();
        let folder = root.0.join("2026");
        fs::create_dir(&folder).unwrap();

        // Simulate macOS File Provider (OneDrive) where creating a subfolder
        // leaves the parent directory's st_mtime at an older cloud timestamp
        // while st_ctime reflects the local update.
        let old_mtime = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let dir_handle = fs::File::open(&folder).unwrap();
        dir_handle.set_modified(old_mtime).unwrap();

        let meta = fs::metadata(&folder).unwrap();
        let mtime = systemtime_to_timestamp(meta.modified().ok()).unwrap();
        let ctime = meta.ctime();
        assert_eq!(mtime, 1_700_000_000);
        assert!(ctime > mtime);
        assert_eq!(
            folder_sync_timestamp_for_path(folder.to_str().unwrap()).unwrap(),
            Some(ctime)
        );
    }

    #[test]
    fn excluded_replacement_reports_a_change_only_when_dimensions_change() {
        let root = Fixture(std::env::temp_dir().join(format!("lap-folder-exclusion-{}", uuid::Uuid::new_v4())));
        fs::create_dir(&root.0).unwrap();
        let path = root.0.join("image.png");
        image::RgbImage::new(100, 100).save(&path).unwrap();
        TEST_DB_PATH.with(|db| db.replace(Some(root.0.join("catalog.db").to_str().unwrap().to_string())));
        let conn = open_conn().unwrap();
        conn.execute_batch(
            "CREATE TABLE afolders (id INTEGER, album_id INTEGER, path TEXT);
             CREATE TABLE afiles (folder_id INTEGER, name TEXT, width INTEGER, height INTEGER);
             INSERT INTO afiles VALUES (1, 'image.png', 800, 600);",
        ).unwrap();
        conn.execute("INSERT INTO afolders VALUES (1, 1, ?1)", [root.0.to_str().unwrap()]).unwrap();
        let album: Album = serde_json::from_value(serde_json::json!({
            "id": 1, "name": "photos", "path": root.0, "file_types": 7,
            "small_image_filter": 160, "excluded_folders": [],
        })).unwrap();

        assert_eq!(skip_excluded_image(&album, path.to_str().unwrap(), 1).unwrap(), Some(1));
        assert_eq!(skip_excluded_image(&album, path.to_str().unwrap(), 1).unwrap(), Some(0));
    }

    #[test]
    fn album_sync_async_gate_serializes_without_blocking_pool_starvation() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(4)
            .enable_all()
            .build()
            .unwrap();
        let album_id = 99_991i64;
        let max_concurrent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let active = Arc::new(std::sync::atomic::AtomicUsize::new(0));

        rt.block_on(async {
            let mut handles = Vec::new();
            for _ in 0..32 {
                let active = Arc::clone(&active);
                let max_concurrent = Arc::clone(&max_concurrent);
                handles.push(tokio::spawn(async move {
                    let _permit = album_sync_async_gate(album_id).acquire_owned().await.unwrap();
                    tokio::task::spawn_blocking(move || {
                        let cur = active.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                        max_concurrent.fetch_max(cur, std::sync::atomic::Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(2));
                        active.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    })
                    .await
                    .unwrap();
                }));
            }
            for h in handles {
                h.await.unwrap();
            }
        });

        assert_eq!(max_concurrent.load(std::sync::atomic::Ordering::SeqCst), 1);
        release_album_sync_lock(album_id);
    }
}

enum LibraryWork<T> {
    Busy,
    Ready(T),
}

// Only lock contention retries. Errors and stale-library tasks finish normally.
async fn retry_busy_library_work<T, F, Fut>(mut attempt: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<LibraryWork<T>, String>>,
{
    loop {
        match attempt().await? {
            LibraryWork::Busy => tokio::time::sleep(Duration::from_millis(100)).await,
            LibraryWork::Ready(value) => return Ok(value),
        }
    }
}

fn schedule_synced_file_processing(app_handle: tauri::AppHandle, task: SyncedFileTask) {
    tauri::async_runtime::spawn(async move {
        // Yield asynchronously while an explicit album scan is running so
        // large folder-sync batches never contend with the scan.
        while album_scan_active(task.album_id) && !album_removal_pending(task.album_id) {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        if album_removal_pending(task.album_id) {
            return;
        }
        // Serialize per album *asynchronously* before entering `spawn_blocking`.
        // Without this async gate, queuing hundreds/thousands of newly synced
        // files blocks all 512 Tokio blocking threads on `album_sync_lock`,
        // starving `tokio::process` (ffmpeg/ffprobe) and active album scans.
        let Ok(_album_gate) = album_sync_async_gate(task.album_id).acquire_owned().await else {
            return;
        };
        if album_removal_pending(task.album_id) || album_scan_active(task.album_id) {
            return;
        }

        yield_to_waiting_folder_sync(task.album_id).await;
        let thumb_result = retry_busy_library_work(|| {
            let task = task.clone();
            async move {
                tauri::async_runtime::spawn_blocking(move || {
                    let album_sync_lock = album_sync_lock(task.album_id);
                    let _album_sync_guard = album_sync_lock.lock().map_err(|e| e.to_string())?;
                    let _library_guard = match crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK.try_read() {
                        Ok(guard) => guard,
                        Err(std::sync::TryLockError::WouldBlock) => return Ok(LibraryWork::Busy),
                        Err(error) => return Err(error.to_string()),
                    };
                    if crate::t_config::current_library_id().as_deref() != Ok(task.library_id.as_str())
                        || album_removal_pending(task.album_id) || Album::get_album_by_id(task.album_id).is_err()
                        || !AFile::is_album_visible(task.file_id)?
                        || AFile::is_paired_companion(task.file_id)? {
                        return Ok(LibraryWork::Ready(None));
                    }
                    AThumb::get_or_create_thumb(
                        task.file_id, &task.file_path, task.file_type, task.orientation,
                        FOLDER_SYNC_THUMBNAIL_SIZE, RawDisplayOptions::rendered_bright(),
                        false, None, None, false,
                    ).map(LibraryWork::Ready)
                }).await.map_err(|e| e.to_string())?
            }
        }).await;
        if !matches!(thumb_result, Ok(Some(_))) || album_removal_pending(task.album_id) {
            return;
        }
        let _ = app_handle.emit("thumbnail_ready", serde_json::json!({
            "library_id": task.library_id, "album_id": task.album_id,
            "file_ids": [task.file_id], "invalidate": task.invalidate_thumbnail,
        }));
        if !matches!(task.file_type, 1 | 3) { return; }

        yield_to_waiting_folder_sync(task.album_id).await;
        let result = retry_busy_library_work(|| {
            let task = task.clone();
            let app_handle = app_handle.clone();
            async move {
                tauri::async_runtime::spawn_blocking(move || {
                    let album_sync_lock = album_sync_lock(task.album_id);
                    let _album_sync_guard = album_sync_lock.lock().map_err(|e| e.to_string())?;
                    let _library_guard = match crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK.try_read() {
                        Ok(guard) => guard,
                        Err(std::sync::TryLockError::WouldBlock) => return Ok(LibraryWork::Busy),
                        Err(error) => return Err(error.to_string()),
                    };
                    if crate::t_config::current_library_id().as_deref() != Ok(task.library_id.as_str())
                        || album_removal_pending(task.album_id) || Album::get_album_by_id(task.album_id).is_err()
                        || !AFile::is_album_visible(task.file_id)?
                        || AFile::is_paired_companion(task.file_id)? {
                        return Ok(LibraryWork::Ready(()));
                    }
                    crate::t_startup::ensure_ai(&app_handle, None)?;
                    let ai_state: tauri::State<crate::t_ai::AiState> = app_handle.state();
                    AFile::generate_embedding(&ai_state, task.file_id).map(|_| LibraryWork::Ready(()))
                }).await.map_err(|e| e.to_string())?
            }
        }).await;
        if let Err(error) = result {
            eprintln!("Failed to generate embedding for {}: {}", task.file_path, error);
        }
    });
}

fn dimensions_excluded(file_type: i64, width: u32, height: u32, threshold: i64) -> bool {
    matches!(threshold, 160 | 320 | 640) && matches!(file_type, 1 | 3)
        && width > 0 && height > 0 && width < threshold as u32 && height < threshold as u32
}

#[derive(Clone)]
struct CachedFilterDimensions {
    size: u64,
    modified: SystemTime,
    dimensions: Option<(u32, u32)>,
}

#[derive(Default)]
struct FilterDimensionsCache {
    entries: HashMap<Arc<str>, CachedFilterDimensions>,
    order: VecDeque<Arc<str>>,
    bytes: usize,
}

static FILTER_DIMENSIONS_CACHE: Lazy<Mutex<FilterDimensionsCache>> =
    Lazy::new(|| Mutex::new(FilterDimensionsCache::default()));

/// Reuse header reads between previews, pre-counting and indexing. File size and
/// modification time invalidate changed files; the FIFO cache has a 32 MiB budget.
fn filter_image_dimensions(path: &str, file_type: i64) -> Option<(u32, u32)> {
    let metadata = fs::metadata(path).ok()?;
    // Measuring an online-only image would download it; the stored dimensions
    // apply instead (index_single_file and should_process_synced_file).
    if is_cloud_only(&metadata) {
        return None;
    }
    let modified = metadata.modified().ok()?;
    if let Ok(cache) = FILTER_DIMENSIONS_CACHE.lock() {
        if let Some(entry) = cache.entries.get(path) {
            if entry.size == metadata.len() && entry.modified == modified {
                return entry.dimensions;
            }
        }
    }
    // Never hold the cache mutex during disk reads or external metadata probes.
    let dimensions = if file_type == 3 {
        crate::t_image::get_raw_dimensions(path)
    } else {
        crate::t_image::get_image_dimensions(path)
    }.ok();
    if let Ok(mut cache) = FILTER_DIMENSIONS_CACHE.lock() {
        let key: Arc<str> = Arc::from(path);
        if !cache.entries.contains_key(path) {
            cache.bytes += path.len() + 192;
            cache.order.push_back(key.clone());
        }
        cache.entries.insert(key, CachedFilterDimensions { size: metadata.len(), modified, dimensions });
        while cache.bytes > 32 * 1024 * 1024 {
            let Some(oldest) = cache.order.pop_front() else { break; };
            cache.entries.remove(&oldest);
            cache.bytes = cache.bytes.saturating_sub(oldest.len() + 192);
        }
    }
    dimensions
}

/// Unknown dimensions fail open, and video is never excluded by image dimensions.
fn excluded_image_dimensions(path: &str, file_type: i64, threshold: i64) -> Option<(u32, u32)> {
    if !matches!(threshold, 160 | 320 | 640) || !matches!(file_type, 1 | 3) {
        return None;
    }
    let dimensions = filter_image_dimensions(path, file_type)?;
    let (width, height) = dimensions;
    dimensions_excluded(file_type, width, height, threshold).then_some(dimensions)
}

fn skip_excluded_image(album: &Album, path: &str, file_type: i64) -> Result<Option<u32>, String> {
    if let Some((width, height)) = excluded_image_dimensions(path, file_type, album.small_image_filter) {
        // Do not insert new excluded files. For previously indexed files, retain
        // ratings/tags and update dimensions so the query exclusion stays accurate.
        let updated = AFile::retain_excluded_image(album.id.ok_or("Album has no id")?, path, width, height)?;
        return Ok(Some(updated as u32));
    }
    Ok(None)
}

/// Get folder, media, and scan candidate totals (including all sub-folders).
pub fn count_folder_files(path: &str) -> (u64, u64, u64, u64, u64, u64, u64) {
    count_folder_files_filtered(path, 7, &[], 0)
}

pub fn count_folder_files_filtered(path: &str, file_types: i64, excluded_folders: &[String], small_image_filter: i64) -> (u64, u64, u64, u64, u64, u64, u64) {
    count_folder_files_cancellable(path, file_types, excluded_folders, small_image_filter, || false).unwrap_or_default()
}

fn count_folder_files_cancellable(path: &str, file_types: i64, excluded_folders: &[String],
    small_image_filter: i64, is_cancelled: impl Fn() -> bool) -> Option<(u64, u64, u64, u64, u64, u64, u64)> {
    let mut folder_count = 0;
    let mut image_file_count = 0;
    let mut total_image_size = 0;
    let mut video_file_count = 0;
    let mut total_video_size = 0;
    let mut scan_file_count = 0;
    let mut total_scan_size = 0;

    // Use WalkDir to iterate over directory entries
    for entry in WalkDir::new(path)
        .into_iter()
        .filter_entry(|entry| is_visible_or_root(entry)
            && !Album::path_is_excluded(Path::new(path), excluded_folders, entry.path()))
        .filter_map(Result::ok)
    {
        if is_cancelled() { return None; }
        let entry_type = entry.file_type();

        if entry_type.is_dir() {
            folder_count += 1;
        } else if entry_type.is_file() {
            let kind = get_file_type(entry.path().to_str().unwrap_or(""));
            let bit = match kind { Some(1) => 1, Some(2) => 2, Some(3) => 4, _ => 0 };
            if bit != 0 && file_types & bit == 0 { continue; }
            if kind.is_some_and(|kind| excluded_image_dimensions(&entry.path().to_string_lossy(), kind, small_image_filter).is_some()) { continue; }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if !is_ignored_scan_sidecar(entry.path()) {
                scan_file_count += 1;
                total_scan_size += size;
            }
            if let Some(file_ext_type) = get_file_type(entry.path().to_str().unwrap_or("")) {
                match file_ext_type {
                    1 | 3 => {
                        image_file_count += 1;
                        total_image_size += size;
                    }
                    2 => {
                        video_file_count += 1;
                        total_video_size += size;
                    }
                    _ => {}
                }
            }
        }
    }

    if is_cancelled() { return None; }
    Some((
        folder_count,
        image_file_count,
        total_image_size,
        video_file_count,
        total_video_size,
        scan_file_count,
        total_scan_size,
    ))
}

fn is_ignored_scan_sidecar(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.to_ascii_lowercase())
            .as_deref(),
        Some("xmp" | "aae")
    )
}

/// Get the file extension from a file path
pub fn get_file_extension(file_path: &str) -> Option<String> {
    let path = Path::new(file_path);
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|s| s.to_string())
}

/// get file type by extension (1: image, 2: video, 3: raw image)
pub fn get_file_type(file_path: &str) -> Option<i64> {
    let ext = Path::new(file_path)
        .extension()
        .and_then(|ext| ext.to_str())?;
    let contains_ext = |exts: &[&str]| exts.iter().any(|item| item.eq_ignore_ascii_case(ext));

    if contains_ext(t_common::NORMAL_IMGS)
        || contains_ext(t_common::FFMPEG_BACKED_IMGS)
        || contains_ext(t_common::AFFINITY_IMGS)
    {
        return Some(1);
    }

    if contains_ext(t_common::VIDEOS) {
        return Some(2);
    }

    if contains_ext(t_common::RAW_IMGS) {
        return Some(3);
    }

    None
}

fn normalize_format_label(label: &str) -> String {
    match label.to_ascii_uppercase().as_str() {
        "JPEG" | "JPE" | "JFIF" => "JPG".to_string(),
        "TIF" => "TIFF".to_string(),
        "MPG" => "MPEG".to_string(),
        "M4V" => "MP4".to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn detect_label_from_header(header: &[u8], file_type: i64) -> Option<String> {
    // JPEG
    if header.len() >= 3 && header[0] == 0xFF && header[1] == 0xD8 && header[2] == 0xFF {
        return Some("JPG".to_string());
    }
    // PNG
    if header.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("PNG".to_string());
    }
    // GIF
    if header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a") {
        return Some("GIF".to_string());
    }
    // BMP
    if header.starts_with(b"BM") {
        return Some("BMP".to_string());
    }
    // RIFF family: WEBP / AVI
    if header.len() >= 12 && &header[0..4] == b"RIFF" {
        if &header[8..12] == b"WEBP" {
            return Some("WEBP".to_string());
        }
        if &header[8..11] == b"AVI" {
            return Some("AVI".to_string());
        }
    }
    // TIFF / DNG
    if header.len() >= 4 {
        let is_tiff = (&header[0..4] == b"II*\0") || (&header[0..4] == b"MM\0*");
        if is_tiff {
            if file_type == 3 {
                return Some("RAW".to_string());
            }
            return Some("TIFF".to_string());
        }
    }
    // JPEG XL codestream
    if header.starts_with(&[0xFF, 0x0A]) {
        return Some("JXL".to_string());
    }
    // JPEG XL container
    if header.len() >= 12
        && &header[0..4] == [0x00, 0x00, 0x00, 0x0C]
        && &header[4..8] == b"JXL "
        && &header[8..12] == [0x0D, 0x0A, 0x87, 0x0A]
    {
        return Some("JXL".to_string());
    }
    // Matroska / WebM (EBML)
    if header.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return Some("MKV".to_string());
    }
    // FLV
    if header.starts_with(b"FLV") {
        return Some("FLV".to_string());
    }
    // ASF/WMV
    if header.starts_with(&[
        0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE,
        0x6C,
    ]) {
        return Some("ASF".to_string());
    }
    // ISO BMFF family (MP4/MOV/HEIF/AVIF/3GP...)
    if header.len() >= 12 && &header[4..8] == b"ftyp" {
        let brand = String::from_utf8_lossy(&header[8..12]).to_ascii_lowercase();
        if brand.starts_with("3gp") {
            return Some("3GP".to_string());
        }
        if brand == "qt  " || brand == "qt" {
            return Some("MOV".to_string());
        }
        if ["heic", "heix", "hevc", "hevx", "mif1", "msf1", "heif"].contains(&brand.as_str()) {
            return Some("HEIC".to_string());
        }
        if ["avif", "avis"].contains(&brand.as_str()) {
            return Some("AVIF".to_string());
        }
        return Some("MP4".to_string());
    }

    None
}

pub fn detect_file_format_label(file_path: &str, file_type: i64) -> Option<String> {
    if file_type == 3 {
        return Some("RAW".to_string());
    }

    let mut file = fs::File::open(file_path).ok()?;
    let mut header = [0u8; 512];
    let n = file.read(&mut header).ok()?;
    let header = &header[..n];

    if let Some(label) = detect_label_from_header(header, file_type) {
        return Some(normalize_format_label(&label));
    }

    let ext = get_file_extension(file_path)?;
    Some(normalize_format_label(&ext))
}

/// Get the name from a folder or file path
pub fn get_file_name(path: &str) -> String {
    let path = Path::new(path);

    // Extract the file name or last component of the path
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => String::new(), // Return an empty string if there is no valid file name
    }
}

/// Get the full path by joining a folder path and a file name
pub fn get_file_path(path: &str, name: &str) -> String {
    let file_path: PathBuf = Path::new(path).join(name);
    file_path.to_string_lossy().to_string() // Convert PathBuf to String
}

/// Convert to pinyin and zero-pad ALL digit sequences for natural sort order.
/// Every group of digits is padded to 10 digits so "Page_2" < "Page_10".
pub fn natural_sort_key(s: &str) -> String {
    use std::fmt::Write;

    let pinyin: String = s
        .chars()
        .flat_map(|c| match c.to_pinyin() {
            Some(p) => p.plain().chars().collect::<Vec<_>>(),
            None => vec![c],
        })
        .collect();

    let mut result = String::with_capacity(pinyin.len() + 32);
    let mut digits = String::new();

    for c in pinyin.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else {
            if !digits.is_empty() {
                let _ = write!(result, "{:0>10}", digits);
                digits.clear();
            }
            result.push(c);
        }
    }
    if !digits.is_empty() {
        let _ = write!(result, "{:0>10}", digits);
    }

    result
}

/// Convert a SystemTime to a i64 timestamp (in seconds since UNIX_EPOCH)
pub fn systemtime_to_timestamp(time: Option<SystemTime>) -> Option<i64> {
    match time {
        Some(t) => {
            // Calculate the duration since UNIX_EPOCH
            match t.duration_since(UNIX_EPOCH) {
                Ok(duration) => Some(duration.as_secs() as i64),
                Err(_) => {
                    // pre-1970
                    match UNIX_EPOCH.duration_since(t) {
                        Ok(duration) => Some(-(duration.as_secs() as i64)),
                        Err(_) => None,
                    }
                }
            }
        }
        None => None, // Return None if the input is None
    }
}

/// Convert a SystemTime to a signed millisecond timestamp since UNIX_EPOCH.
/// Post-1970 values match `duration_since(UNIX_EPOCH).as_millis()`; pre-1970
/// values (including Windows `FILETIME=0`) return negative milliseconds instead
/// of failing.
pub(crate) fn systemtime_to_millis(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_millis() as i128,
        Err(err) => -(err.duration().as_millis() as i128),
    }
}

/// Convert an EXIF or ISO 8601 date string to a i64 timestamp
pub fn meta_date_to_timestamp(date: &str) -> Option<i64> {
    // Try to parse as ISO 8601 (RFC 3339) first, which video metadata often uses
    if let Ok(datetime) = DateTime::parse_from_rfc3339(date) {
        return Some(datetime.timestamp());
    }

    // QuickTime commonly stores a numeric UTC offset without a colon, such as
    // `2025-12-31T13:36:26+0100`.
    if let Ok(datetime) = DateTime::parse_from_str(date, "%Y-%m-%dT%H:%M:%S%z") {
        return Some(datetime.timestamp());
    }

    // XMP editors (Lightroom, Photoshop, DigiKam) routinely write naive ISO 8601
    // without a timezone offset, such as `2024-06-15T14:30:00` or `.250`.
    if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(date, "%Y-%m-%dT%H:%M:%S%.f")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(date, "%Y-%m-%dT%H:%M"))
    {
        let local_dt = match Local.from_local_datetime(&dt) {
            chrono::LocalResult::Single(t) | chrono::LocalResult::Ambiguous(t, _) => t,
            chrono::LocalResult::None => Local
                .from_local_datetime(&(dt + chrono::Duration::hours(1)))
                .earliest()?,
        };
        return Some(local_dt.timestamp());
    }

    // Fallback to EXIF format: YYYY:MM:DD HH:MM:SS
    // Some EXIF dates might use different separators or formats, so we can try to be a bit more robust
    // Standard EXIF is "YYYY:MM:DD HH:MM:SS"
    let parts: Vec<&str> = date.split(' ').collect();
    if parts.len() < 2 {
        return None;
    }

    let date_part = parts[0];
    let time_part = parts[1];

    let date_fields: Vec<&str> = date_part.split(':').collect();
    let time_fields: Vec<&str> = time_part.split(':').collect();

    if date_fields.len() != 3 || time_fields.len() != 3 {
        return None;
    }

    let year = date_fields[0].parse::<i32>().ok()?;
    let month = date_fields[1].parse::<u32>().ok()?;
    let day = date_fields[2].parse::<u32>().ok()?;
    let hour = time_fields[0].parse::<u32>().ok()?;
    let minute = time_fields[1].parse::<u32>().ok()?;
    let second_str = match time_fields[2].split_once('.') {
        Some((sec, frac)) if !frac.is_empty() && frac.bytes().all(|b| b.is_ascii_digit()) => sec,
        Some(_) => return None,
        None => time_fields[2],
    };
    let second = second_str.parse::<u32>().ok()?;

    let dt =
        chrono::NaiveDate::from_ymd_opt(year, month, day)?.and_hms_opt(hour, minute, second)?;

    // Treat EXIF time as local time (without timezone information),
    // handling DST fall-back (Ambiguous) and spring-forward (None) windows.
    let local_dt = match Local.from_local_datetime(&dt) {
        chrono::LocalResult::Single(t) | chrono::LocalResult::Ambiguous(t, _) => t,
        chrono::LocalResult::None => Local
            .from_local_datetime(&(dt + chrono::Duration::hours(1)))
            .earliest()?,
    };
    Some(local_dt.timestamp())
}

/// Keep the recording wall clock, matching timezone-free photo EXIF dates.
pub fn metadata_wallclock_date(date: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(date)
        .or_else(|_| DateTime::parse_from_str(date, "%Y-%m-%dT%H:%M:%S%z"))
        .ok()
        .map(|dt| dt.format("%Y:%m:%d %H:%M:%S").to_string())
}

/// EXIF GPS data is often stored in a format that includes degrees, minutes, and seconds (DMS),
/// which requires conversion to decimal format for easier use
#[allow(dead_code)]
pub fn dms_to_decimal(degrees: f64, minutes: f64, seconds: f64, direction: Option<&str>) -> f64 {
    let decimal = degrees + (minutes / 60.0) + (seconds / 3600.0);
    if let Some(dir) = direction {
        if dir == "S" || dir == "W" {
            return -decimal; // Convert to negative if South or West
        }
    }
    decimal
}

#[derive(serde::Serialize, Clone)]
struct ProgressPayload {
    album_id: i64,
    phase: String,
    current: u64,
    discovered: u64,
    processed: u64,
    search_ready: u64,
    total: u64,
    search_total: u64,
    current_size: u64,
    skipped: u64,
    skipped_size: u64,
    failed: u64,
    failed_size: u64,
    scan_total: u64,
    scan_total_size: u64,
}

#[derive(serde::Serialize, Clone)]
struct FinishedPayload {
    album_id: i64,
    phase: String,
    indexed: u64,
    processed: u64,
    search_ready: u64,
    total: u64,
    search_total: u64,
    skipped: u64,
    skipped_size: u64,
    failed: u64,
    failed_size: u64,
    scan_total: u64,
    scan_total_size: u64,
    library_id: String,
    metadata_failed: u64,
}

#[derive(serde::Serialize, Clone)]
struct ThumbnailReadyPayload {
    library_id: String,
    album_id: i64,
    file_ids: Vec<i64>,
    invalidate: bool,
}

pub fn file_accessible(path: &str) -> bool {
    // Opening a cloud-only file downloads it; its metadata is enough here.
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && (is_cloud_only(&m) || std::fs::File::open(path).is_ok()))
}

pub fn album_accessible(album_id: i64) -> bool {
    !INACCESSIBLE_ALBUM_IDS.lock().unwrap().ids.contains(&album_id)
}

#[cfg(test)]
pub fn refresh_album_accessibility(album: &mut Album) {
    refresh_album_accessibility_if_current(album, album_accessibility_generation());
}

pub fn refresh_album_accessibility_if_current(album: &mut Album, generation: u64) {
    album.is_accessible = directory_accessible(&album.path);
    if let Some(album_id) = album.id {
        let mut inaccessible = INACCESSIBLE_ALBUM_IDS.lock().unwrap();
        if inaccessible.generation != generation { return; }
        if album.is_accessible {
            inaccessible.ids.remove(&album_id);
        } else {
            inaccessible.ids.insert(album_id);
        }
    }
}

pub fn apply_album_accessibility(album: &mut Album) {
    album.is_accessible = album
        .id
        .is_none_or(|album_id| !INACCESSIBLE_ALBUM_IDS.lock().unwrap().ids.contains(&album_id));
}

pub fn album_accessibility_generation() -> u64 {
    INACCESSIBLE_ALBUM_IDS.lock().unwrap().generation
}

pub fn refresh_all_album_accessibility(albums: &mut [Album]) {
    refresh_all_album_accessibility_if_current(albums, album_accessibility_generation());
}

pub fn refresh_all_album_accessibility_if_current(albums: &mut [Album], generation: u64) {
    let mut inaccessible = HashSet::new();
    for album in albums {
        album.is_accessible = directory_accessible(&album.path);
        if !album.is_accessible {
            if let Some(album_id) = album.id {
                inaccessible.insert(album_id);
            }
        }
    }
    INACCESSIBLE_ALBUM_IDS.lock().unwrap().replace_if_current(generation, inaccessible);
}

pub fn clear_album_accessibility() {
    INACCESSIBLE_ALBUM_IDS.lock().unwrap().clear();
}

pub(crate) fn index_marker_path(library_id: &str, album_id: i64) -> Result<PathBuf, String> {
    let app_dir = crate::t_config::get_app_data_dir()?;
    Ok(app_dir.join(format!("index-recovery-v2-{library_id}-{album_id}")))
}

struct IndexMarker(PathBuf);

static ACTIVE_INDEX_MARKERS: Lazy<Mutex<Option<HashSet<PathBuf>>>> =
    Lazy::new(|| Mutex::new(Some(HashSet::new())));

impl IndexMarker {
    fn start(path: PathBuf) -> std::io::Result<Option<Self>> {
        let mut active = ACTIVE_INDEX_MARKERS.lock().unwrap();
        let Some(paths) = active.as_mut() else { return Ok(None) };
        fs::write(&path, [])?;
        paths.insert(path.clone());
        Ok(Some(Self(path)))
    }

    fn record_file(&self, path: &str) {
        // Opening without create prevents recreating a marker removed by cancel or quit.
        if let Ok(mut file) = fs::OpenOptions::new().write(true).truncate(true).open(&self.0) {
            let _ = std::io::Write::write_all(&mut file, path.as_bytes());
        }
    }
}

impl Drop for IndexMarker {
    fn drop(&mut self) {
        let mut active = ACTIVE_INDEX_MARKERS.lock().unwrap();
        let _ = fs::remove_file(&self.0);
        if let Some(paths) = active.as_mut() {
            paths.remove(&self.0);
        }
    }
}

pub(crate) fn clear_active_index_markers_on_exit() {
    if let Some(paths) = ACTIVE_INDEX_MARKERS.lock().unwrap().take() {
        for path in paths {
            let _ = fs::remove_file(path);
        }
    }
}

#[derive(Clone)]
struct ThumbnailTask {
    library_id: String,
    file_id: i64,
    file_path: String,
    file_type: i64,
    thumbnail_size: u32,
    prefer_embedded_raw_thumbnail: RawDisplayOptions,
    file_size: u64,
    is_heavy: bool,
    processed_already_ready: bool,
    force_regenerate: bool,
}

struct FileIndexOutcome {
    file_id: i64,
    excluded: bool,
    paired_companion: bool,
    updated: bool,
    task: Option<ThumbnailTask>,
    processed_immediately: bool,
    search_ready_immediately: bool,
}

#[cfg(target_os = "macos")]
pub(crate) fn set_background_thread_qos() {
    unsafe extern "C" {
        fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
    }
    const QOS_CLASS_UTILITY: u32 = 0x11;
    unsafe {
        let _ = pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0);
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn set_background_thread_qos() {}

#[derive(Clone)]
struct ProcessingBudget {
    normal_thumb: Arc<Semaphore>,
    heavy_thumb: Arc<Semaphore>,
}

impl ProcessingBudget {
    fn new() -> Self {
        let logical_cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let normal_budget = ((logical_cores * 3) / 4).clamp(4, 12);
        let heavy_budget = (logical_cores / 2).clamp(2, 4);
        Self {
            normal_thumb: Arc::new(Semaphore::new(normal_budget)),
            heavy_thumb: Arc::new(Semaphore::new(heavy_budget)),
        }
    }
}

#[derive(Clone, Default)]
struct ProgressSnapshot {
    discovered: u64,
    processed: u64,
    search_ready: u64,
    total: u64,
    search_total: u64,
    current_size: u64,
    skipped: u64,
    skipped_size: u64,
    failed: u64,
    failed_size: u64,
    scan_total: u64,
    scan_total_size: u64,
    discovery_done: bool,
    seeded_total: u64,
    seeded_search_total: u64,
    seeded_scan_total: u64,
    seeded_scan_total_size: u64,
    observed_total: u64,
    observed_search_total: u64,
    observed_scan_total: u64,
    observed_scan_total_size: u64,
    excluded_total: u64,
    excluded_search_total: u64,
    excluded_scan_total: u64,
    excluded_scan_total_size: u64,
}

impl ProgressSnapshot {
    fn sync_totals(&mut self) {
        let obs_total = self.observed_total.saturating_sub(self.excluded_total);
        let obs_search = self
            .observed_search_total
            .saturating_sub(self.excluded_search_total);
        let obs_scan = self
            .observed_scan_total
            .saturating_sub(self.excluded_scan_total);
        let obs_scan_size = self
            .observed_scan_total_size
            .saturating_sub(self.excluded_scan_total_size);
        if self.discovery_done {
            self.total = obs_total;
            self.search_total = obs_search;
            self.scan_total = obs_scan;
            self.scan_total_size = obs_scan_size;
        } else {
            self.total = self.seeded_total.max(obs_total);
            self.search_total = self.seeded_search_total.max(obs_search);
            self.scan_total = self.seeded_scan_total.max(obs_scan);
            self.scan_total_size = self.seeded_scan_total_size.max(obs_scan_size);
        }
    }

    fn add_observed(&mut self, media: u64, search: u64, scan: u64, scan_size: u64) {
        self.observed_total += media;
        self.observed_search_total += search;
        self.observed_scan_total += scan;
        self.observed_scan_total_size += scan_size;
        self.sync_totals();
    }

    fn record_excluded(&mut self, file_type: i64, file_size: u64) {
        self.excluded_total += 1;
        if matches!(file_type, 1 | 3) {
            self.excluded_search_total += 1;
        }
        self.excluded_scan_total += 1;
        self.excluded_scan_total_size += file_size;
        self.sync_totals();
    }

    fn record_paired_companion(&mut self, file_type: i64) {
        // Hidden paired companions (RAW+JPEG companion JPEGs / Live Photo MOVs)
        // are merged into their primary item rather than counted as separate
        // photos, while their bytes remain included in `scan_total_size`.
        self.excluded_total += 1;
        if matches!(file_type, 1 | 3) {
            self.excluded_search_total += 1;
        }
        self.sync_totals();
    }

    fn finish_discovery(&mut self) {
        self.discovery_done = true;
        self.sync_totals();
    }

    fn phase(&self) -> &'static str {
        if !self.discovery_done || self.discovered < self.total {
            "discovering"
        } else if self.processed < self.total {
            "preparing_previews"
        } else {
            "complete"
        }
    }

    fn to_payload(&self, album_id: i64) -> ProgressPayload {
        // Never emit "complete" via `index_progress` while post-scan DB cleanup
        // is still running; stay in `preparing_previews` so progress doesn't
        // jump backwards from 99% to 50% during finalization.
        let phase = match self.phase() {
            "complete" => "preparing_previews",
            other => other,
        };
        let discovered = self.discovered.min(self.total);
        let processed = self.processed.min(self.total);
        let search_ready = self.search_ready.min(self.search_total);
        ProgressPayload {
            album_id,
            phase: phase.to_string(),
            current: processed,
            discovered,
            processed,
            search_ready,
            total: self.total,
            search_total: self.search_total,
            current_size: self.current_size,
            skipped: self.skipped,
            skipped_size: self.skipped_size,
            failed: self.failed,
            failed_size: self.failed_size,
            scan_total: self.scan_total,
            scan_total_size: self.scan_total_size,
        }
    }
}

struct ProgressTracker {
    album_id: i64,
    app_handle: tauri::AppHandle,
    flush_interval: Duration,
    last_emit_at: Option<Instant>,
    last_phase: String,
    snapshot: ProgressSnapshot,
}

impl ProgressTracker {
    fn new(
        app_handle: &tauri::AppHandle,
        album_id: i64,
        total: u64,
        search_total: u64,
        discovered: u64,
        scan_total: u64,
        scan_total_size: u64,
    ) -> Self {
        let snapshot = ProgressSnapshot {
            discovered,
            processed: 0,
            search_ready: 0,
            total,
            search_total,
            current_size: 0,
            skipped: 0,
            skipped_size: 0,
            failed: 0,
            failed_size: 0,
            scan_total,
            scan_total_size,
            discovery_done: false,
            seeded_total: total,
            seeded_search_total: search_total,
            seeded_scan_total: scan_total,
            seeded_scan_total_size: scan_total_size,
            observed_total: 0,
            observed_search_total: 0,
            observed_scan_total: 0,
            observed_scan_total_size: 0,
            excluded_total: 0,
            excluded_search_total: 0,
            excluded_scan_total: 0,
            excluded_scan_total_size: 0,
        };
        Self {
            album_id,
            app_handle: app_handle.clone(),
            flush_interval: Duration::from_millis(150),
            last_emit_at: None,
            last_phase: snapshot.phase().to_string(),
            snapshot,
        }
    }

    fn snapshot(&self) -> ProgressSnapshot {
        self.snapshot.clone()
    }

    fn modify<F>(&mut self, mutator: F)
    where
        F: FnOnce(&mut ProgressSnapshot),
    {
        mutator(&mut self.snapshot);
    }

    fn maybe_emit(&mut self) {
        let now = Instant::now();
        let phase = self.snapshot.phase().to_string();
        let should_emit = self
            .last_emit_at
            .map(|last| now.duration_since(last) >= self.flush_interval)
            .unwrap_or(true)
            || phase != self.last_phase;

        if should_emit {
            self.emit_now();
        }
    }

    fn emit_now(&mut self) {
        let payload = self.snapshot.to_payload(self.album_id);
        let _ = self.app_handle.emit("index_progress", payload);
        self.last_emit_at = Some(Instant::now());
        self.last_phase = self.snapshot.phase().to_string();
    }
}

fn with_progress_tracker<T, F>(tracker: &Arc<Mutex<ProgressTracker>>, update: F) -> T
where
    F: FnOnce(&mut ProgressTracker) -> T,
{
    let mut guard = tracker.lock().unwrap();
    update(&mut guard)
}

fn should_use_heavy_lane(
    file_type: i64,
    file_path: &str,
    file_size: u64,
    width: u32,
    height: u32,
    prefer_embedded_raw_thumbnail: RawDisplayOptions,
) -> bool {
    if file_type == 2 {
        return true;
    }
    if file_type == 3 {
        // Embedded RAW thumbnails stream only the small preview JPEG and DCT-scale
        // via libjpeg-turbo without unpacking or demosaicing RAW sensor data.
        return !prefer_embedded_raw_thumbnail.embedded();
    }

    if crate::t_image::is_ffmpeg_backed_image_path(file_path) {
        return true;
    }

    if let Some(ext) = Path::new(file_path)
        .extension()
        .and_then(|ext| ext.to_str())
    {
        return matches!(
            ext.to_ascii_lowercase().as_str(),
            "heic" | "heif" | "tif" | "tiff" | "jxl"
        );
    }

    if file_size >= 50 * 1024 * 1024 {
        return true;
    }

    let pixel_count = (width as u64).saturating_mul(height as u64);
    pixel_count >= 40_000_000 || width >= 8000 || height >= 8000
}

const PHASE1_BATCH_SIZE: usize = 64;

fn phase1_worker_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(2, 8))
        .unwrap_or(2)
}

struct PendingScanItem {
    folder_id: i64,
    path_str: String,
    parent_path: String,
    ftype: i64,
    file_size: u64,
    fs_meta: Option<std::fs::Metadata>,
}

const WALK_STREAM_CHANNEL_CAPACITY: usize = 4096;
const WALK_PROGRESS_DELTA_FLUSH: u64 = 64;

enum WalkStreamEvent {
    Dir {
        path: String,
        depth: usize,
        created_at: Option<i64>,
        modified_at: Option<i64>,
        inode: Option<i64>,
        fast_skipped: bool,
    },
    MediaFile {
        path_str: String,
        parent_path: String,
        ftype: i64,
        file_size: u64,
        fs_meta: Option<std::fs::Metadata>,
    },
    SkippedFile {
        parent_path: String,
        file_size: u64,
    },
    Error(String),
    Done,
}

/// Owns the single-pass background directory walker thread and channel receiver.
/// Dropping the guard signals cancellation, drops `rx` first to unblock any
/// in-flight `blocking_send`, and joins the producer thread cleanly.
struct AlbumWalkStream {
    rx: Option<tokio::sync::mpsc::Receiver<WalkStreamEvent>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl AlbumWalkStream {
    async fn recv(&mut self) -> Option<WalkStreamEvent> {
        self.rx.as_mut()?.recv().await
    }

    fn stop_and_join(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.rx.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AlbumWalkStream {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

fn spawn_album_walk_producer<F, C>(
    album_path: String,
    file_types: i64,
    excluded_folders: Vec<String>,
    fast_skip_map: Arc<HashMap<String, crate::t_sqlite::FolderFastSkipInfo>>,
    is_cancelled: C,
    mut on_observed_delta: F,
) -> Result<AlbumWalkStream, String>
where
    C: Fn() -> bool + Send + 'static,
    F: FnMut(u64, u64, u64, u64) + Send + 'static,
{
    let (tx, rx) = tokio::sync::mpsc::channel(WALK_STREAM_CHANNEL_CAPACITY);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_worker = Arc::clone(&stop);

    let handle = std::thread::Builder::new()
        .name("lap-album-walk".to_string())
        .spawn(move || {
            set_background_thread_qos();
            let root = PathBuf::from(&album_path);
            let mut skipped_folder_paths = HashSet::<String>::new();
            let mut delta_media = 0u64;
            let mut delta_search = 0u64;
            let mut delta_scan = 0u64;
            let mut delta_scan_size = 0u64;

            let flush_deltas = |on_delta: &mut F,
                                media: &mut u64,
                                search: &mut u64,
                                scan: &mut u64,
                                scan_size: &mut u64| {
                if *media > 0 || *search > 0 || *scan > 0 || *scan_size > 0 {
                    on_delta(*media, *search, *scan, *scan_size);
                    *media = 0;
                    *search = 0;
                    *scan = 0;
                    *scan_size = 0;
                }
            };

            let allows_file_type = |ftype: i64| -> bool {
                let bit = match ftype {
                    1 => 1,
                    2 => 2,
                    3 => 4,
                    _ => return true,
                };
                file_types & bit != 0
            };

            let mut aborted = false;
            for entry in WalkDir::new(&album_path).into_iter().filter_entry(|entry| {
                is_visible_or_root(entry)
                    && !Album::path_is_excluded(&root, &excluded_folders, entry.path())
            }) {
                if stop_worker.load(std::sync::atomic::Ordering::Relaxed) || is_cancelled() {
                    aborted = true;
                    break;
                }

                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        flush_deltas(
                            &mut on_observed_delta,
                            &mut delta_media,
                            &mut delta_search,
                            &mut delta_scan,
                            &mut delta_scan_size,
                        );
                        let _ = tx.blocking_send(WalkStreamEvent::Error(error.to_string()));
                        aborted = true;
                        break;
                    }
                };

                if entry.file_type().is_dir() {
                    let directory_path = entry.path().to_string_lossy().to_string();
                    let metadata = entry.metadata().ok();
                    let modified_at = metadata.as_ref().and_then(folder_sync_timestamp);
                    let created_at = metadata
                        .as_ref()
                        .and_then(|metadata| systemtime_to_timestamp(metadata.created().ok()));
                    #[cfg(unix)]
                    let inode = {
                        use std::os::unix::fs::MetadataExt;
                        metadata
                            .as_ref()
                            .map(|metadata| metadata.ino() as i64)
                            .filter(|inode| *inode != 0)
                    };
                    #[cfg(windows)]
                    let inode = file_id(Path::new(&directory_path))
                        .map(|id| id as i64)
                        .filter(|inode| *inode != 0);

                    let fast_skip_info = fast_skip_map.get(&directory_path);
                    let fast_skipped = fast_skip_info.is_some_and(|info| {
                        info.is_clean && modified_at.is_some() && info.modified_at == modified_at
                    });
                    if fast_skipped {
                        skipped_folder_paths.insert(directory_path.clone());
                        if let Some(info) = fast_skip_info {
                            delta_media += info.file_count;
                            delta_search += info.image_count + info.raw_count;
                            delta_scan += info.file_count + info.skipped_count;
                            delta_scan_size += info.total_size + info.skipped_size;
                            flush_deltas(
                                &mut on_observed_delta,
                                &mut delta_media,
                                &mut delta_search,
                                &mut delta_scan,
                                &mut delta_scan_size,
                            );
                        }
                    }

                    if tx
                        .blocking_send(WalkStreamEvent::Dir {
                            path: directory_path,
                            depth: entry.depth(),
                            created_at,
                            modified_at,
                            inode,
                            fast_skipped,
                        })
                        .is_err()
                    {
                        aborted = true;
                        break;
                    }
                    continue;
                }

                if entry.file_type().is_file() {
                    let parent_path = entry
                        .path()
                        .parent()
                        .unwrap_or(&root)
                        .to_string_lossy()
                        .to_string();
                    if skipped_folder_paths.contains(&parent_path) {
                        continue;
                    }
                    let path_str = entry.path().to_string_lossy().to_string();
                    let fs_meta = entry.metadata().ok();
                    let file_size = fs_meta.as_ref().map(|m| m.len()).unwrap_or(0);
                    if let Some(ftype) = get_file_type(&path_str) {
                        if !allows_file_type(ftype) {
                            continue;
                        }
                        delta_media += 1;
                        if matches!(ftype, 1 | 3) {
                            delta_search += 1;
                        }
                        delta_scan += 1;
                        delta_scan_size += file_size;
                        if delta_scan >= WALK_PROGRESS_DELTA_FLUSH {
                            flush_deltas(
                                &mut on_observed_delta,
                                &mut delta_media,
                                &mut delta_search,
                                &mut delta_scan,
                                &mut delta_scan_size,
                            );
                        }
                        if tx
                            .blocking_send(WalkStreamEvent::MediaFile {
                                path_str,
                                parent_path,
                                ftype,
                                file_size,
                                fs_meta,
                            })
                            .is_err()
                        {
                            aborted = true;
                            break;
                        }
                    } else if !is_ignored_scan_sidecar(entry.path()) {
                        delta_scan += 1;
                        delta_scan_size += file_size;
                        if delta_scan >= WALK_PROGRESS_DELTA_FLUSH {
                            flush_deltas(
                                &mut on_observed_delta,
                                &mut delta_media,
                                &mut delta_search,
                                &mut delta_scan,
                                &mut delta_scan_size,
                            );
                        }
                        if tx
                            .blocking_send(WalkStreamEvent::SkippedFile {
                                parent_path,
                                file_size,
                            })
                            .is_err()
                        {
                            aborted = true;
                            break;
                        }
                    }
                }
            }

            if !aborted {
                flush_deltas(
                    &mut on_observed_delta,
                    &mut delta_media,
                    &mut delta_search,
                    &mut delta_scan,
                    &mut delta_scan_size,
                );
                let _ = tx.blocking_send(WalkStreamEvent::Done);
            }
        })
        .map_err(|e| format!("Failed to spawn album walk thread: {e}"))?;

    Ok(AlbumWalkStream {
        rx: Some(rx),
        stop,
        handle: Some(handle),
    })
}

fn apply_phase1_batch_outcomes(
    batch_outcomes: Vec<(PendingScanItem, Option<FileIndexOutcome>)>,
    app_handle: &tauri::AppHandle,
    processing_budget: &ProcessingBudget,
    tracker: &Arc<Mutex<ProgressTracker>>,
    thumbnail_join_set: &mut JoinSet<Result<bool, String>>,
    directory_counts: &mut HashMap<String, crate::t_sqlite::FolderScanCounts>,
    image_indexed: &mut u64,
    raw_indexed: &mut u64,
    video_indexed: &mut u64,
    has_updated_files: &mut bool,
) {
    for (item, outcome_opt) in batch_outcomes {
        if let Some(outcome) = outcome_opt {
            if outcome.updated {
                *has_updated_files = true;
            }
            let file_size = outcome
                .task
                .as_ref()
                .map(|task| task.file_size)
                .unwrap_or(item.file_size);
            if outcome.excluded {
                with_progress_tracker(tracker, |tracker| {
                    tracker.modify(|snapshot| {
                        snapshot.record_excluded(item.ftype, file_size);
                    });
                    tracker.maybe_emit();
                });
                continue;
            }
            if outcome.paired_companion {
                with_progress_tracker(tracker, |tracker| {
                    tracker.modify(|snapshot| {
                        snapshot.current_size += file_size;
                        snapshot.record_paired_companion(item.ftype);
                    });
                    tracker.maybe_emit();
                });
                continue;
            }
            match item.ftype {
                1 => *image_indexed += 1,
                2 => *video_indexed += 1,
                3 => *raw_indexed += 1,
                _ => {}
            }
            if let Some(task) = outcome.task {
                thumbnail_join_set.spawn(process_thumbnail_task(
                    app_handle.clone(),
                    task,
                    processing_budget.clone(),
                    tracker.clone(),
                ));
            }
            with_progress_tracker(tracker, |tracker| {
                tracker.modify(|snapshot| {
                    snapshot.discovered += 1;
                    snapshot.current_size += file_size;
                    if outcome.processed_immediately {
                        snapshot.processed += 1;
                    }
                    if outcome.search_ready_immediately {
                        snapshot.search_ready += 1;
                    }
                });
                tracker.maybe_emit();
            });
        } else {
            let file_size = item.file_size;
            let counts = directory_counts.entry(item.parent_path).or_default();
            counts.failed_count += 1;
            counts.failed_size += file_size;
            with_progress_tracker(tracker, |tracker| {
                tracker.modify(|snapshot| {
                    snapshot.discovered += 1;
                    snapshot.failed += 1;
                    snapshot.failed_size += file_size;
                    snapshot.current_size += file_size;
                });
                tracker.maybe_emit();
            });
        }
    }
}

fn build_outcome_from_parts(
    library_id: &str,
    file_id: i64,
    path_str: &str,
    ftype: i64,
    file_size: i64,
    width: u32,
    height: u32,
    cloud_only: bool,
    has_thumbnail: bool,
    needs_thumbnail_regeneration: bool,
    has_embedding: bool,
    thumbnail_size: u32,
    prefer_embedded_raw_thumbnail: RawDisplayOptions,
    small_image_filter: i64,
) -> FileIndexOutcome {
    if dimensions_excluded(ftype, width, height, small_image_filter) {
        return FileIndexOutcome {
            file_id,
            excluded: true,
            paired_companion: false,
            updated: false,
            task: None,
            processed_immediately: false,
            search_ready_immediately: false,
        };
    }
    let thumbnail_ready = has_thumbnail && !needs_thumbnail_regeneration;
    let processed_immediately = thumbnail_ready;
    let search_ready_immediately = match ftype {
        1 | 3 => thumbnail_ready && has_embedding,
        _ => false,
    };
    let fully_indexed = match ftype {
        1 | 3 => search_ready_immediately,
        2 => processed_immediately,
        _ => false,
    };

    let task = if fully_indexed || cloud_only {
        None
    } else {
        let clamped_size = file_size.max(0) as u64;
        Some(ThumbnailTask {
            library_id: library_id.to_string(),
            file_id,
            file_path: path_str.to_string(),
            file_type: ftype,
            thumbnail_size,
            prefer_embedded_raw_thumbnail,
            file_size: clamped_size,
            is_heavy: should_use_heavy_lane(
                ftype,
                path_str,
                clamped_size,
                width,
                height,
                prefer_embedded_raw_thumbnail,
            ),
            processed_already_ready: thumbnail_ready,
            force_regenerate: needs_thumbnail_regeneration,
        })
    };

    FileIndexOutcome {
        file_id,
        excluded: false,
        paired_companion: false,
        updated: false,
        task,
        processed_immediately,
        search_ready_immediately,
    }
}

fn build_file_index_outcome(
    file: &crate::t_sqlite::AFile,
    path_str: &str,
    ftype: i64,
    thumbnail_size: u32,
    prefer_embedded_raw_thumbnail: RawDisplayOptions,
    small_image_filter: i64,
) -> Option<FileIndexOutcome> {
    if dimensions_excluded(ftype, file.width.unwrap_or(0), file.height.unwrap_or(0), small_image_filter) {
        return Some(FileIndexOutcome {
            file_id: file.id.unwrap_or(0),
            excluded: true,
            paired_companion: false,
            updated: false,
            task: None,
            processed_immediately: false,
            search_ready_immediately: false,
        });
    }
    if let Some(file_id) = file.id {
        let has_thumbnail = file.has_thumbnail.unwrap_or(false);
        let needs_thumbnail_regeneration = crate::t_sqlite::AThumb::needs_refresh(
            file, thumbnail_size, prefer_embedded_raw_thumbnail,
        ).unwrap_or(true);
        let library_id = crate::t_config::current_library_id().unwrap_or_default();
        Some(build_outcome_from_parts(
            &library_id,
            file_id,
            path_str,
            ftype,
            file.size,
            file.width.unwrap_or(0),
            file.height.unwrap_or(0),
            file.cloud_only,
            has_thumbnail,
            needs_thumbnail_regeneration,
            file.has_embedding.unwrap_or(false),
            thumbnail_size,
            prefer_embedded_raw_thumbnail,
            small_image_filter,
        ))
    } else {
        eprintln!(
            "Indexed file has no id, skipping follow-up tasks: {}",
            path_str
        );
        None
    }
}

/// Scan-scoped directory cache of `.xmp` and Google Takeout `.json` sidecars.
/// Performs at most one `std::fs::read_dir` per directory across the entire album
/// scan (even across async Tokio worker hops), eliminating repeated XMP `read_dir`
/// calls and O(N²) Google Takeout `read_dir` calls on SMB/NAS libraries.
struct CachedDirSidecars {
    xmp_by_stem: HashMap<String, (PathBuf, Option<std::fs::Metadata>)>,
    json_names: HashSet<String>,
}

#[derive(Default)]
struct ScanSidecarCache {
    dirs: HashMap<String, CachedDirSidecars>,
    revision: u64,
}

impl ScanSidecarCache {
    fn get_or_load(&mut self, parent_path: &str) -> &CachedDirSidecars {
        let rev = crate::metadata::xmp::sidecar_revision();
        if self.revision != rev {
            self.dirs.clear();
            self.revision = rev;
        }
        self.dirs.entry(parent_path.to_string()).or_insert_with(|| {
            let mut xmp_by_stem: HashMap<String, (PathBuf, Option<std::fs::Metadata>)> =
                HashMap::new();
            let mut json_names: HashSet<String> = HashSet::new();
            if let Ok(entries) = std::fs::read_dir(parent_path) {
                for entry in entries.flatten() {
                    let file_name_os = entry.file_name();
                    let Some(file_name) = file_name_os.to_str() else {
                        continue;
                    };
                    let name_bytes = file_name.as_bytes();
                    if name_bytes.len() > 4
                        && name_bytes[name_bytes.len() - 4..].eq_ignore_ascii_case(b".xmp")
                    {
                        let path = entry.path();
                        let meta = if entry.file_type().ok().is_some_and(|ft| ft.is_file()) {
                            entry.metadata().ok()
                        } else if path.is_file() {
                            std::fs::metadata(&path).ok()
                        } else {
                            continue;
                        };
                        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                            match xmp_by_stem.get_mut(stem) {
                                Some((chosen_path, chosen_meta)) => {
                                    if path < *chosen_path {
                                        *chosen_path = path;
                                        *chosen_meta = meta;
                                    }
                                }
                                None => {
                                    xmp_by_stem.insert(stem.to_string(), (path, meta));
                                }
                            }
                        }
                    } else if name_bytes.len() > 5
                        && name_bytes[name_bytes.len() - 5..].eq_ignore_ascii_case(b".json")
                    {
                        json_names.insert(file_name.to_string());
                    }
                }
            }
            CachedDirSidecars {
                xmp_by_stem,
                json_names,
            }
        })
    }

    fn find_xmp(
        &mut self,
        parent_path: &str,
        media_path: &Path,
    ) -> Option<(PathBuf, Option<std::fs::Metadata>)> {
        let file_name = media_path.file_name()?.to_str()?;
        let stem = media_path.file_stem()?.to_str()?;
        let dir = self.get_or_load(parent_path);
        dir.xmp_by_stem
            .get(file_name)
            .or_else(|| dir.xmp_by_stem.get(stem))
            .cloned()
    }

    fn has_takeout_json(&mut self, parent_path: &str, media_path: &Path) -> bool {
        let Some(file_name) = media_path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let dir = self.get_or_load(parent_path);
        if dir.json_names.is_empty() {
            return false;
        }
        crate::metadata::google_takeout::find_google_takeout_json_in_set(
            Path::new(parent_path),
            file_name,
            &dir.json_names,
        )
        .is_some()
    }
}

/// Returns `Some(fs_meta)` when an existing DB row is guaranteed unchanged on disk
/// (including sidecars and legacy one-time backfill markers) and only needs `last_scan_time`
/// touched. Returns `None` if the item must fall back to `index_single_file`.
fn existing_scan_row_is_unchanged(
    item: &PendingScanItem,
    row: &crate::t_sqlite::ExistingScanRow,
    sidecar_cache: &mut ScanSidecarCache,
) -> Option<std::fs::Metadata> {
    let fs_meta = item
        .fs_meta
        .clone()
        .or_else(|| std::fs::metadata(&item.path_str).ok())?;
    if !fs_meta.is_file() || row.inode.is_none() {
        return None;
    }

    let fs_size = fs_meta.len() as i64;
    let fs_modified = systemtime_to_timestamp(fs_meta.modified().ok());
    let is_cloud = is_cloud_only(&fs_meta);

    if is_cloud {
        // Cloud-only stub that remained cloud-only with identical size & mtime (`MarkSeen`).
        if row.cloud_only && row.size == fs_size && row.modified_at == fs_modified {
            return Some(fs_meta);
        }
        return None;
    }

    if row.cloud_only || row.metadata_pending || row.size != fs_size || row.modified_at != fs_modified {
        return None;
    }

    // Legacy one-time migration & backfill checks in `add_to_db_with_raw_info_locked`.
    if item.ftype == 2
        && row.e_date_time.as_deref().and_then(metadata_wallclock_date).is_some()
        && (row.xmp_dirty & 512) == 0
    {
        return None;
    }
    if crate::t_libraw::is_tiff_path(&item.path_str) && row.e_orientation.unwrap_or(1) > 4 {
        return None;
    }
    if item.ftype == 1
        && crate::t_image::is_jpeg_path(&item.path_str)
        && row.motion_photo_offset.is_none()
    {
        return None;
    }
    if row.comments.is_none() && crate::t_ai_png::extract_comment(&item.path_str).is_some() {
        return None;
    }

    // Sidecar checks (`aimage_edits`, `axmp_imports`, and optional Google Takeout JSON).
    let path = Path::new(&item.path_str);
    let (sidecar, sidecar_meta) = match sidecar_cache.find_xmp(&item.parent_path, path) {
        Some((sidecar_path, Some(meta))) => (Some(sidecar_path), Some(meta)),
        Some((sidecar_path, None)) => match std::fs::metadata(&sidecar_path) {
            Ok(meta) => (Some(sidecar_path), Some(meta)),
            Err(_) => return None,
        },
        None => (None, None),
    };

    if !crate::t_image_edits::sidecar_is_unchanged(
        item.ftype,
        &fs_meta,
        sidecar.as_deref(),
        sidecar_meta.as_ref(),
        row.edit_active.as_deref(),
        row.edit_sidecar_stamp.as_deref(),
    ) {
        return None;
    }

    if crate::metadata::xmp::is_xmp_import_enabled() {
        let system = crate::metadata::system::read_system(path);
        if !crate::metadata::xmp::import_source_matches(
            row.xmp_fingerprint.as_deref(),
            &item.path_str,
            Some(&fs_meta),
            sidecar.as_deref(),
            sidecar_meta.as_ref(),
            &system.fingerprint,
        ) {
            return None;
        }
    }

    if crate::metadata::google_takeout::is_google_takeout_import_enabled()
        && sidecar_cache.has_takeout_json(&item.parent_path, path)
    {
        return None;
    }

    Some(fs_meta)
}

async fn process_phase1_batch(
    batch: Vec<PendingScanItem>,
    scan_library_id: &str,
    album_path: &str,
    album_id: i64,
    thumbnail_size: u32,
    prefer_embedded_raw_thumbnail: RawDisplayOptions,
    group_raw_jpeg_pairs: bool,
    current_scan_time: i64,
    small_image_filter: i64,
    folder_id_cache: &mut HashMap<String, i64>,
    sidecar_cache: &mut ScanSidecarCache,
) -> Result<Vec<(PendingScanItem, Option<FileIndexOutcome>)>, String> {
    if batch.is_empty() {
        return Ok(Vec::new());
    }

    // Partition into brand-new files (parallel extract + batch tx) and existing files (batched fast-path or incremental rescan)
    // using a single SQLite lookup query for the entire batch.
    let mut new_items = Vec::new();
    let mut existing_items: Vec<(PendingScanItem, Option<crate::t_sqlite::ExistingScanRow>)> = Vec::new();
    let lookups: Vec<(i64, String)> = batch
        .iter()
        .map(|item| (item.folder_id, get_file_name(&item.path_str)))
        .collect();
    let fetched_rows = crate::t_cmds::with_current_library(scan_library_id, || {
        let conn = crate::t_sqlite::open_conn()?;
        crate::t_sqlite::AFile::fetch_existing_scan_rows(&conn, &lookups)
    });
    match fetched_rows {
        Ok(rows) => {
            for (item, row_opt) in batch.into_iter().zip(rows) {
                if let Some(row) = row_opt {
                    existing_items.push((item, Some(row)));
                } else {
                    new_items.push(item);
                }
            }
        }
        Err(_) => {
            for item in batch {
                existing_items.push((item, None));
            }
        }
    }

    let mut results: Vec<(PendingScanItem, Option<FileIndexOutcome>)> =
        Vec::with_capacity(new_items.len() + existing_items.len());

    // 1. Parallel low-priority extraction + single SQLite batch transaction for new files.
    if !new_items.is_empty() {
        let worker_library_id = scan_library_id.to_string();
        let rt_handle = tokio::runtime::Handle::current();
        let extracted_batch = tauri::async_runtime::spawn_blocking(move || {
            let workers = phase1_worker_count().min(new_items.len());
            let next_idx = std::sync::atomic::AtomicUsize::new(0);
            let slots: Vec<Mutex<Option<Result<crate::t_sqlite::ExtractedNewFile, String>>>> =
                (0..new_items.len()).map(|_| Mutex::new(None)).collect();

            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| {
                        let _rt_guard = rt_handle.enter();
                        set_background_thread_qos();
                        let _ = crate::t_cmds::with_current_library(&worker_library_id, || {
                            loop {
                                let idx = next_idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                if idx >= new_items.len() {
                                    break;
                                }
                                let item = &new_items[idx];
                                let extracted = panic::catch_unwind(AssertUnwindSafe(|| {
                                    crate::t_sqlite::AFile::extract_new_file_for_scan(
                                        item.folder_id,
                                        &item.path_str,
                                        item.ftype,
                                        current_scan_time,
                                    )
                                }))
                                .unwrap_or_else(|_| {
                                    eprintln!("Panic while extracting file, skipping: {}", item.path_str);
                                    Err("Panic during extraction".to_string())
                                });
                                *slots[idx].lock().unwrap() = Some(extracted);
                            }
                            Ok(())
                        });
                    });
                }
            });

            new_items
                .into_iter()
                .zip(slots.into_iter())
                .map(|(item, slot)| {
                    let res = slot
                        .into_inner()
                        .unwrap()
                        .unwrap_or_else(|| Err("Missing extraction result".to_string()));
                    (item, res)
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|e| format!("Phase 1 extraction batch failed: {e}"))?;

        crate::t_cmds::with_current_library(scan_library_id, || {
            let _xmp_scan = crate::metadata::xmp::sidecar_scan(current_scan_time);
            let conn = crate::t_sqlite::open_conn()?;
            // 1a. Batch-insert all extracted rows in a single SQLite transaction.
            let mut inserted_batch = Vec::with_capacity(extracted_batch.len());
            conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
            for (item, extracted_res) in extracted_batch {
                let inserted_res = match extracted_res {
                    Ok(mut extracted) => {
                        match crate::t_sqlite::AFile::insert_extracted_new_file_in_tx(&conn, &mut extracted) {
                            Ok(was_inserted) => Ok((extracted, was_inserted)),
                            Err(error) => {
                                eprintln!("Failed to insert indexed file {}: {error}", item.path_str);
                                Err(error)
                            }
                        }
                    }
                    Err(error) => {
                        eprintln!("Phase 1 extraction failed for {}: {error}", item.path_str);
                        Err(error)
                    }
                };
                inserted_batch.push((item, inserted_res));
            }
            if let Err(error) = conn.execute_batch("COMMIT") {
                let _ = conn.execute_batch("ROLLBACK");
                return Err(error.to_string());
            }

            // 1b. Run post-insert XMP import outside the batch transaction so
            // XMP merge/writeback can manage its own SQLite transactions cleanly.
            for (item, inserted_res) in inserted_batch {
                let outcome = match inserted_res {
                    Ok((extracted, was_inserted)) => {
                        match crate::t_sqlite::AFile::finish_extracted_new_file_xmp(&conn, extracted, was_inserted) {
                            Ok((file, _)) => build_file_index_outcome(
                                &file,
                                &item.path_str,
                                item.ftype,
                                thumbnail_size,
                                prefer_embedded_raw_thumbnail,
                                small_image_filter,
                            ),
                            Err(error) => {
                                eprintln!("Failed to finalize indexed file {}: {error}", item.path_str);
                                None
                            }
                        }
                    }
                    Err(_) => None,
                };
                results.push((item, outcome));
            }
            Ok(())
        })?;
    }

    // 2. Existing files: batch-touch unchanged files in one transaction; fall back to
    // `index_single_file` only for modified files or one-time backfill cases.
    if !existing_items.is_empty() {
        rescan_existing_phase1_items(
            existing_items,
            scan_library_id,
            album_path,
            album_id,
            thumbnail_size,
            prefer_embedded_raw_thumbnail,
            current_scan_time,
            small_image_filter,
            folder_id_cache,
            sidecar_cache,
            &mut results,
        )?;
    }

    // 3. Progressive RAW+JPEG pairing before Phase 2 thumbnail tasks spawn:
    // pair touched folders immediately so paired companion JPEGs skip redundant
    // thumbnail generation and paired RAWs render with their final paired key.
    if effective_group_raw_jpeg_pairs(group_raw_jpeg_pairs) && !results.is_empty() {
        let mut pair_folder_ids = Vec::new();
        let mut seen_folders = HashSet::new();
        for (item, _) in &results {
            let is_pair_candidate = item.ftype == 3
                || (item.ftype == 1
                    && Path::new(&item.path_str)
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| {
                            matches!(
                                ext.to_ascii_lowercase().as_str(),
                                "jpg" | "jpeg" | "heic" | "heif" | "hif"
                            )
                        }));
            if is_pair_candidate && seen_folders.insert(item.folder_id) {
                pair_folder_ids.push(item.folder_id);
            }
        }
        if !pair_folder_ids.is_empty() {
            let paired_companions = crate::t_cmds::with_current_library(scan_library_id, || {
                for &folder_id in &pair_folder_ids {
                    let _ = crate::t_sqlite::AFile::pair_raw_jpeg_in_folder(folder_id);
                }
                let conn = crate::t_sqlite::open_conn()?;
                crate::t_sqlite::AFile::paired_companion_ids_in_folders(&conn, &pair_folder_ids)
            })
            .unwrap_or_default();
            if !paired_companions.is_empty() {
                for (_, outcome_opt) in &mut results {
                    if let Some(outcome) = outcome_opt.as_mut() {
                        if outcome.file_id > 0 && paired_companions.contains(&outcome.file_id) {
                            outcome.paired_companion = true;
                            outcome.task = None;
                            outcome.processed_immediately = true;
                            outcome.search_ready_immediately = true;
                        }
                    }
                }
            }
        }
    }

    Ok(results)
}

fn rescan_existing_phase1_items(
    existing_items: Vec<(PendingScanItem, Option<crate::t_sqlite::ExistingScanRow>)>,
    scan_library_id: &str,
    album_path: &str,
    album_id: i64,
    thumbnail_size: u32,
    prefer_embedded_raw_thumbnail: RawDisplayOptions,
    current_scan_time: i64,
    small_image_filter: i64,
    folder_id_cache: &mut HashMap<String, i64>,
    sidecar_cache: &mut ScanSidecarCache,
    results: &mut Vec<(PendingScanItem, Option<FileIndexOutcome>)>,
) -> Result<(), String> {
    crate::t_cmds::with_current_library(scan_library_id, || {
        let _xmp_scan = crate::metadata::xmp::sidecar_scan(current_scan_time);
        let mut unchanged = Vec::with_capacity(existing_items.len());
        let mut fallback = Vec::new();

        for (item, row_opt) in existing_items {
            if let Some(row) = row_opt
                && let Some(fs_meta) =
                    existing_scan_row_is_unchanged(&item, &row, sidecar_cache)
            {
                unchanged.push((item, row, fs_meta));
            } else {
                fallback.push(item);
            }
        }

        if !unchanged.is_empty() {
            let ids: Vec<i64> = unchanged.iter().map(|(_, row, _)| row.id).collect();
            let touch_ok = crate::t_sqlite::open_conn().and_then(|conn| {
                crate::t_sqlite::AFile::batch_touch_last_scan_time(&conn, &ids, current_scan_time)
            });
            match touch_ok {
                Ok(()) => {
                    let album_is_accessible = album_accessible(album_id);
                    let cache_access = crate::t_cache_storage::access().ok();
                    for (item, row, fs_meta) in unchanged {
                        let thumb_source_mtime = systemtime_to_timestamp(fs_meta.modified().ok());
                        let content_is_readable = !row.cloud_only;
                        let needs_thumbnail_regeneration =
                            crate::t_sqlite::AThumb::existing_scan_needs_refresh(
                                &row,
                                album_id,
                                album_is_accessible,
                                scan_library_id,
                                item.ftype,
                                thumb_source_mtime,
                                content_is_readable,
                                thumbnail_size,
                                prefer_embedded_raw_thumbnail,
                                cache_access.is_some(),
                            )
                            .unwrap_or(true);
                        let outcome = build_outcome_from_parts(
                            scan_library_id,
                            row.id,
                            &item.path_str,
                            item.ftype,
                            row.size,
                            row.width.unwrap_or(0),
                            row.height.unwrap_or(0),
                            row.cloud_only,
                            row.thumb.is_some(),
                            needs_thumbnail_regeneration,
                            row.has_embedding,
                            thumbnail_size,
                            prefer_embedded_raw_thumbnail,
                            small_image_filter,
                        );
                        results.push((item, Some(outcome)));
                    }
                }
                Err(error) => {
                    eprintln!("Batch rescan update failed, falling back to per-file scan: {error}");
                    fallback.extend(unchanged.into_iter().map(|(item, _, _)| item));
                }
            }
        }

        for item in fallback {
            let outcome = index_single_file(
                album_path,
                album_id,
                &item.path_str,
                item.ftype,
                thumbnail_size,
                prefer_embedded_raw_thumbnail,
                current_scan_time,
                small_image_filter,
                folder_id_cache,
            );
            results.push((item, outcome));
        }
        Ok(())
    })
}

fn index_single_file(
    album_path: &str,
    album_id: i64,
    path_str: &str,
    ftype: i64,
    thumbnail_size: u32,
    prefer_embedded_raw_thumbnail: RawDisplayOptions,
    last_scan_time: i64,
    small_image_filter: i64,
    folder_id_cache: &mut HashMap<String, i64>,
) -> Option<FileIndexOutcome> {
    let result = panic::catch_unwind(AssertUnwindSafe(|| {
        let parent_path = Path::new(path_str)
            .parent()
            .unwrap_or(Path::new(album_path))
            .to_string_lossy()
            .to_string();

        let folder_id = if let Some(&cached_id) = folder_id_cache.get(&parent_path) {
            Some(cached_id)
        } else if let Ok(folder) = crate::t_sqlite::AFolder::add_to_db(album_id, &parent_path) {
            if let Some(id) = folder.id {
                folder_id_cache.insert(parent_path.clone(), id);
                Some(id)
            } else {
                eprintln!("Indexed folder has no id, skipping file: {}", parent_path);
                None
            }
        } else {
            None
        };

        if let Some(folder_id) = folder_id {
            if let Ok((file, status)) =
                crate::t_sqlite::AFile::add_to_db(folder_id, path_str, ftype, last_scan_time)
            {
                let updated = status == 2;
                if dimensions_excluded(ftype, file.width.unwrap_or(0), file.height.unwrap_or(0), small_image_filter) {
                    return Some(FileIndexOutcome {
                        file_id: file.id.unwrap_or(0),
                        excluded: true,
                        paired_companion: false,
                        updated,
                        task: None,
                        processed_immediately: false,
                        search_ready_immediately: false,
                    });
                }
                if let Some(file_id) = file.id {
                    let has_thumbnail = file.has_thumbnail.unwrap_or(false);
                    let needs_thumbnail_regeneration = crate::t_sqlite::AThumb::needs_refresh(
                        &file, thumbnail_size, prefer_embedded_raw_thumbnail,
                    ).unwrap_or(true);
                    let thumbnail_ready = has_thumbnail && !needs_thumbnail_regeneration;
                    let has_embedding = file.has_embedding.unwrap_or(false);
                    let processed_immediately = thumbnail_ready;
                    let search_ready_immediately = match ftype {
                        1 | 3 => thumbnail_ready && has_embedding,
                        _ => false,
                    };
                    let fully_indexed = match ftype {
                        1 | 3 => search_ready_immediately,
                        2 => processed_immediately,
                        _ => false,
                    };

                    let task = if fully_indexed || file.cloud_only {
                        None
                    } else {
                        Some(ThumbnailTask {
                            library_id: crate::t_config::current_library_id().unwrap_or_default(),
                            file_id,
                            file_path: path_str.to_string(),
                            file_type: ftype,
                            thumbnail_size,
                            prefer_embedded_raw_thumbnail,
                            file_size: file.size.max(0) as u64,
                            is_heavy: should_use_heavy_lane(
                                ftype,
                                path_str,
                                file.size.max(0) as u64,
                                file.width.unwrap_or(0),
                                file.height.unwrap_or(0),
                                prefer_embedded_raw_thumbnail,
                            ),
                            processed_already_ready: thumbnail_ready,
                            force_regenerate: needs_thumbnail_regeneration,
                        })
                    };

                    return Some(FileIndexOutcome {
                        file_id,
                        excluded: false,
                        paired_companion: false,
                        updated,
                        task,
                        processed_immediately,
                        search_ready_immediately,
                    });
                } else {
                    eprintln!(
                        "Indexed file has no id, skipping follow-up tasks: {}",
                        path_str
                    );
                }
            }
        }
        None
    }));

    match result {
        Ok(task) => task,
        Err(_) => {
            eprintln!("Panic while indexing file, skipping: {}", path_str);
            None
        }
    }
}

async fn process_thumbnail_task(
    app_handle: tauri::AppHandle,
    task: ThumbnailTask,
    budget: ProcessingBudget,
    tracker: Arc<Mutex<ProgressTracker>>,
) -> Result<bool, String> {
    let thumb_semaphore = if task.is_heavy {
        budget.heavy_thumb.clone()
    } else {
        budget.normal_thumb.clone()
    };

    let _thumb_permit = thumb_semaphore
        .acquire()
        .await
        .map_err(|e| format!("Failed to acquire thumbnail permit: {}", e))?;

    let task_for_thumb = task.clone();
    let thumb_ok = tauri::async_runtime::spawn_blocking(move || {
        let generated = crate::t_cmds::with_current_library(&task_for_thumb.library_id, || {
            crate::t_sqlite::AThumb::generate_thumbnail_for_scanned_file(
                task_for_thumb.file_id,
                task_for_thumb.thumbnail_size,
                task_for_thumb.prefer_embedded_raw_thumbnail,
            )
        });
        match generated {
            Ok((skipped, None)) => !skipped,
            Ok((_, Some(error))) | Err(error) => {
                eprintln!("Failed to generate thumb for {}: {error}", task_for_thumb.file_path);
                false
            }
        }
    })
    .await
    .map_err(|e| format!("Thumbnail task failed: {}", e))?;

    drop(_thumb_permit);
    if !thumb_ok {
        // The file record was created successfully. A preview failure must not
        // be counted as a scan failure, otherwise it overlaps with Indexed.
        // Still advance preview progress (and drop from search_total) so the UI
        // doesn't stay stuck on the last preview item while embeddings finish.
        with_progress_tracker(&tracker, |tracker| {
            tracker.modify(|snapshot| {
                if !task.processed_already_ready {
                    snapshot.processed += 1;
                }
                if matches!(task.file_type, 1 | 3) {
                    snapshot.search_total = snapshot.search_total.saturating_sub(1);
                }
            });
            tracker.maybe_emit();
        });
        return Ok(false);
    }

    let _ = app_handle.emit(
        "thumbnail_ready",
        ThumbnailReadyPayload {
            library_id: task.library_id.clone(),
            album_id: with_progress_tracker(&tracker, |tracker| tracker.album_id),
            file_ids: vec![task.file_id],
            invalidate: task.force_regenerate,
        },
    );

    if !task.processed_already_ready {
        with_progress_tracker(&tracker, |tracker| {
            tracker.modify(|snapshot| {
                snapshot.processed += 1;
            });
            tracker.maybe_emit();
        });
    }

    Ok(true)
}

#[derive(Clone, Serialize)]
struct EmbeddingProgressPayload {
    library_id: String,
    done: u64,
    total: u64,
    active: bool,
}

static EMBEDDING_WORKER_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static EMBEDDING_WAKE_REQUESTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static EMBEDDING_TARGET_LIBRARY: std::sync::LazyLock<Mutex<String>> =
    std::sync::LazyLock::new(|| Mutex::new(String::new()));

/// Runs AI embedding generation in a single low-priority background worker
/// without blocking album scan completion or user interaction.
/// Resumes automatically from `afiles.embeds IS NULL` on restart or library switch.
pub fn spawn_background_embedding_worker(app_handle: tauri::AppHandle, library_id: String) {
    use std::sync::atomic::Ordering;
    if let Ok(mut target) = EMBEDDING_TARGET_LIBRARY.lock() {
        *target = library_id;
    }
    EMBEDDING_WAKE_REQUESTED.store(true, Ordering::Release);
    if EMBEDDING_WORKER_ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }

    tauri::async_runtime::spawn(async move {
        let _ = tauri::async_runtime::spawn_blocking(move || {
            struct WorkerActiveGuard;
            impl Drop for WorkerActiveGuard {
                fn drop(&mut self) {
                    EMBEDDING_WORKER_ACTIVE.store(false, Ordering::Release);
                }
            }

            set_background_thread_qos();
            loop {
                let _active_guard = WorkerActiveGuard;
                loop {
                EMBEDDING_WAKE_REQUESTED.store(false, Ordering::Release);
                let library_id = EMBEDDING_TARGET_LIBRARY
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_default();
                if library_id.is_empty() {
                    break;
                }

                let total = match crate::t_cmds::with_current_library(&library_id, || {
                    crate::t_sqlite::AFile::count_pending_embeddings()
                }) {
                    Ok(count) => count,
                    Err(error) => {
                        eprintln!("Failed to count pending embeddings: {error}");
                        break;
                    }
                };

                if total == 0 {
                    let _ = app_handle.emit(
                        "embedding_progress",
                        EmbeddingProgressPayload {
                            library_id: library_id.clone(),
                            done: 0,
                            total: 0,
                            active: false,
                        },
                    );
                    if !EMBEDDING_WAKE_REQUESTED.load(Ordering::Acquire) {
                        break;
                    }
                    continue;
                }

                if let Err(error) = crate::t_startup::ensure_ai(&app_handle, None) {
                    eprintln!("Failed to initialize AI for background embedding: {error}");
                    let _ = app_handle.emit(
                        "embedding_progress",
                        EmbeddingProgressPayload {
                            library_id: library_id.clone(),
                            done: 0,
                            total,
                            active: false,
                        },
                    );
                    break;
                }

                let ai_state: State<crate::t_ai::AiState> = app_handle.state();
                let embedding_start = Instant::now();
                let mut done: u64 = 0;
                let mut last_emit = Instant::now();
                let mut switched = false;
                let _ = app_handle.emit(
                    "embedding_progress",
                    EmbeddingProgressPayload {
                        library_id: library_id.clone(),
                        done: 0,
                        total,
                        active: true,
                    },
                );

                // Double-buffered producer/consumer pipeline:
                // Producer fetches 256-row pages in a single SQLite JOIN query, reads
                // local cached thumbnails and SIMD-resizes/normalizes chunks of 16 in
                // parallel across CPU workers into fixed-shape NCHW tensors while the
                // consumer runs vision_model inference on the GPU/NPU and commits batches.
                const EMBEDDING_BATCH_SIZE: usize = 16;
                const EMBEDDING_DB_PAGE_SIZE: i64 = 256;

                struct PreparedEmbeddingBatch {
                    ready_ids: Vec<i64>,
                    tensor: Option<ndarray::Array4<f32>>,
                    fallback_ids: Vec<i64>,
                }

                let stop_producer = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let (tx, rx) = std::sync::mpsc::sync_channel::<PreparedEmbeddingBatch>(2);

                std::thread::scope(|scope| {
                    let producer_lib = library_id.clone();
                    let producer_stop = stop_producer.clone();
                    scope.spawn(move || {
                        set_background_thread_qos();
                        let workers = std::thread::available_parallelism()
                            .map(|n| (n.get() / 2).clamp(2, 8))
                            .unwrap_or(2);
                        let mut last_id: i64 = 0;

                        'producer_loop: loop {
                            if producer_stop.load(Ordering::Acquire)
                                || EMBEDDING_TARGET_LIBRARY
                                    .lock()
                                    .map(|g| *g != producer_lib)
                                    .unwrap_or(false)
                            {
                                break;
                            }

                            let page = match crate::t_cmds::with_current_library(&producer_lib, || {
                                crate::t_sqlite::AFile::fetch_pending_embedding_rows(
                                    last_id,
                                    EMBEDDING_DB_PAGE_SIZE,
                                )
                            }) {
                                Ok(rows) if !rows.is_empty() => rows,
                                Ok(_) => break,
                                Err(error) => {
                                    eprintln!("Failed to fetch pending embedding rows: {error}");
                                    break;
                                }
                            };

                            for chunk in page.chunks(EMBEDDING_BATCH_SIZE) {
                                if producer_stop.load(Ordering::Acquire)
                                    || EMBEDDING_TARGET_LIBRARY
                                        .lock()
                                        .map(|g| *g != producer_lib)
                                        .unwrap_or(false)
                                {
                                    break 'producer_loop;
                                }
                                if let Some(last_row) = chunk.last() {
                                    last_id = last_row.file_id;
                                }

                                // Read cached thumbnails (or decode unthumbnailed non-RAW originals
                                // via libjpeg-turbo DCT downscaling) & preprocess to 224x224 CHW
                                // floats in parallel so both cached and newly scanned images feed
                                // the batched GPU pipeline instead of falling back to serial 1-by-1
                                // `image::open` inference.
                                let chunk_len = chunk.len();
                                let mut slot_planes: Vec<Option<Vec<f32>>> = vec![None; chunk_len];
                                let active_workers = workers.min(chunk_len.max(1));
                                let per_worker = chunk_len.div_ceil(active_workers);
                                let lib_ref = producer_lib.as_str();
                                std::thread::scope(|inner| {
                                    for (row_slice, out_slice) in chunk
                                        .chunks(per_worker)
                                        .zip(slot_planes.chunks_mut(per_worker))
                                    {
                                        inner.spawn(move || {
                                            for (row, slot) in
                                                row_slice.iter().zip(out_slice.iter_mut())
                                            {
                                                let mut chw =
                                                    vec![0.0f32; crate::t_ai::CLIP_IMAGE_FLOATS];
                                                let mut prepared = false;
                                                if let Some(bytes) =
                                                    crate::t_sqlite::AThumb::read_cached_thumb_bytes_for_embedding(
                                                        lib_ref,
                                                        row,
                                                    )
                                                {
                                                    prepared = matches!(
                                                        std::panic::catch_unwind(
                                                            std::panic::AssertUnwindSafe(|| {
                                                                crate::t_ai::preprocess_image_bytes_to_chw(
                                                                    &bytes,
                                                                    &mut chw,
                                                                )
                                                            })
                                                        ),
                                                        Ok(Ok(()))
                                                    );
                                                }
                                                let can_decode_original = row.file_type == 1
                                                    && Path::new(&row.name)
                                                        .extension()
                                                        .and_then(|e| e.to_str())
                                                        .is_some_and(|ext| {
                                                            matches!(
                                                                ext.to_ascii_lowercase().as_str(),
                                                                "jpg" | "jpeg" | "png" | "webp" | "bmp" | "gif" | "tif" | "tiff"
                                                            )
                                                        });
                                                if !prepared && can_decode_original {
                                                    if let Some(folder_path) =
                                                        row.folder_path.as_deref()
                                                    {
                                                        let full_path =
                                                            Path::new(folder_path).join(&row.name);
                                                        let full_path_str =
                                                            full_path.to_string_lossy();
                                                        if !is_cloud_only_path(&full_path_str)
                                                            && content_readable(&full_path_str)
                                                        {
                                                            prepared = matches!(
                                                                std::panic::catch_unwind(
                                                                    std::panic::AssertUnwindSafe(|| {
                                                                        crate::t_ai::preprocess_original_image_to_chw(
                                                                            &full_path,
                                                                            &mut chw,
                                                                        )
                                                                    })
                                                                ),
                                                                Ok(Ok(()))
                                                            );
                                                        }
                                                    }
                                                }
                                                if prepared {
                                                    *slot = Some(chw);
                                                }
                                            }
                                        });
                                    }
                                });

                                let mut ready_ids = Vec::with_capacity(chunk_len);
                                let mut ready_planes: Vec<Vec<f32>> = Vec::with_capacity(chunk_len);
                                let mut fallback_ids = Vec::new();
                                for (row, maybe_plane) in chunk.iter().zip(slot_planes.into_iter()) {
                                    if let Some(plane) = maybe_plane {
                                        ready_ids.push(row.file_id);
                                        ready_planes.push(plane);
                                    } else if row.file_type != 3 && row.folder_path.is_none() {
                                        fallback_ids.push(row.file_id);
                                    }
                                }

                                let tensor = if ready_planes.is_empty() {
                                    None
                                } else {
                                    // Pad multi-item partial batches to EMBEDDING_BATCH_SIZE (16) so
                                    // DirectML/CoreML reuse their compiled fixed-shape execution plan.
                                    let padded_slots = if ready_planes.len() >= 2 {
                                        EMBEDDING_BATCH_SIZE
                                    } else {
                                        1
                                    };
                                    let mut flat =
                                        vec![0.0f32; padded_slots * crate::t_ai::CLIP_IMAGE_FLOATS];
                                    for (idx, plane) in ready_planes.into_iter().enumerate() {
                                        let start = idx * crate::t_ai::CLIP_IMAGE_FLOATS;
                                        flat[start..start + crate::t_ai::CLIP_IMAGE_FLOATS]
                                            .copy_from_slice(&plane);
                                    }
                                    ndarray::Array4::from_shape_vec(
                                        (
                                            padded_slots,
                                            3,
                                            crate::t_ai::CLIP_IMAGE_SIZE as usize,
                                            crate::t_ai::CLIP_IMAGE_SIZE as usize,
                                        ),
                                        flat,
                                    )
                                    .ok()
                                };

                                if tx
                                    .send(PreparedEmbeddingBatch {
                                        ready_ids,
                                        tensor,
                                        fallback_ids,
                                    })
                                    .is_err()
                                {
                                    break 'producer_loop;
                                }
                            }
                        }
                    });

                    while let Ok(prepared) = rx.recv() {
                        if EMBEDDING_TARGET_LIBRARY
                            .lock()
                            .map(|g| *g != library_id)
                            .unwrap_or(false)
                        {
                            stop_producer.store(true, Ordering::Release);
                            switched = true;
                            break;
                        }
                        let batch_committed = match crate::t_cmds::with_current_library(
                            &library_id,
                            || {
                                crate::t_sqlite::AFile::run_and_save_prepared_embeddings(
                                    &ai_state,
                                    &prepared.ready_ids,
                                    prepared.tensor,
                                    &prepared.fallback_ids,
                                )
                            },
                        ) {
                            Ok(saved) => saved as u64,
                            Err(error) => {
                                eprintln!(
                                    "Failed to generate background embedding batch: {error}"
                                );
                                0
                            }
                        };
                        let prev_hundred = done / 100;
                        done = (done + batch_committed).min(total);
                        if done / 100 > prev_hundred {
                            let elapsed = embedding_start.elapsed().as_secs_f64();
                            let rate = if elapsed > 0.0 {
                                done as f64 / elapsed
                            } else {
                                0.0
                            };
                            println!(
                                "[embedding] progress={}/{} elapsed={:.1}s ({:.1} img/s)",
                                done, total, elapsed, rate
                            );
                        }
                        if last_emit.elapsed() >= Duration::from_millis(300) {
                            let _ = app_handle.emit(
                                "embedding_progress",
                                EmbeddingProgressPayload {
                                    library_id: library_id.clone(),
                                    done,
                                    total,
                                    active: true,
                                },
                            );
                            last_emit = Instant::now();
                        }
                    }
                    stop_producer.store(true, Ordering::Release);
                    drop(rx);
                });

                let elapsed = embedding_start.elapsed().as_secs_f64();
                let elapsed_ms = (elapsed * 1000.0).round() as u64;
                let rate = if elapsed > 0.0 { done as f64 / elapsed } else { 0.0 };
                if !switched {
                    println!(
                        "[embedding] done={}/{} time={:.1}s ({:.1} img/s)",
                        done, total, elapsed, rate
                    );
                }
                if total > 0 {
                    let status = if switched { "switched" } else { "complete" };
                    crate::t_log::info(
                        "perf",
                        &format!(
                            "embedding_scan status={} done={} total={} elapsed_ms={} rate_ips={:.1}",
                            status, done, total, elapsed_ms, rate
                        ),
                    );
                }

                let _ = app_handle.emit(
                    "embedding_progress",
                    EmbeddingProgressPayload {
                        library_id: library_id.clone(),
                        done: if switched { done } else { total },
                        total,
                        active: false,
                    },
                );

                if !switched && !EMBEDDING_WAKE_REQUESTED.load(Ordering::Acquire) {
                    break;
                }
            }
                drop(_active_guard);
                if EMBEDDING_WAKE_REQUESTED.load(Ordering::Acquire)
                    && EMBEDDING_WORKER_ACTIVE
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                {
                    continue;
                }
                break;
            }
        })
        .await;
    });
}

fn compute_album_fast_skip_signature(
    album: &Album,
    thumbnail_size: u32,
    prefer_embedded_raw_thumbnail: RawDisplayOptions,
    group_raw_jpeg_pairs: bool,
) -> i64 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"lap-album-fast-skip-v1");
    hasher.update(&album.file_types.to_le_bytes());
    hasher.update(&album.small_image_filter.to_le_bytes());
    hasher.update(&thumbnail_size.to_le_bytes());
    hasher.update(prefer_embedded_raw_thumbnail.cache_tag().as_bytes());
    hasher.update(&[
        crate::metadata::xmp::is_xmp_import_enabled() as u8,
        crate::metadata::google_takeout::is_google_takeout_import_enabled() as u8,
        group_raw_jpeg_pairs as u8,
    ]);
    for excluded in &album.excluded_folders {
        hasher.update(b"\0");
        hasher.update(excluded.as_bytes());
    }
    hasher.update(b"\0cache:");
    if let Ok(cfg) = crate::t_config::load_app_config() {
        if let Some(dir) = cfg.thumbnail_cache_dir.as_deref() {
            hasher.update(dir.as_bytes());
        }
    }
    let digest = hasher.finalize();
    i64::from_le_bytes(digest.as_bytes()[0..8].try_into().unwrap())
}

pub async fn index_album_worker(
    app_handle: &tauri::AppHandle,
    cancellation_token: Arc<Mutex<HashMap<i64, bool>>>,
    scan_library_id: String,
    album_id: i64,
    thumbnail_size: u32,
    prefer_embedded_raw_thumbnail: RawDisplayOptions,
    skip_file_path: Option<String>,
    group_raw_jpeg_pairs: bool,
) -> Result<(), String> {
    let _album_scan_guard = tauri::async_runtime::spawn_blocking(move || AlbumScanGuard::acquire(album_id))
        .await.map_err(|error| error.to_string())??;
    let (album, metadata_failures) = crate::t_cmds::with_current_library(&scan_library_id, || {
        let album = Album::get_album_by_id(album_id)?;
        let conn = crate::t_sqlite::open_conn()?;
        Ok((album, crate::metadata::import_count::ScanFailures::start(&conn, album_id)))
    })?;
    let index_marker = {
        let flags = cancellation_token.lock().unwrap();
        if flags.get(&album_id) == Some(&true) {
            None
        } else {
            let path = index_marker_path(&scan_library_id, album_id)?;
            IndexMarker::start(path).unwrap_or_else(|error| {
                eprintln!("Failed to record active album scan: {error}");
                None
            })
        }
    };
    let scan_start = std::time::Instant::now();
    // Generate a unique scan time for this session (current timestamp)
    let current_scan_time = Utc::now().timestamp_millis();
    let processing_budget = ProcessingBudget::new();
    let previous_indexed = album.indexed.unwrap_or(0).max(0) as u64;
    let previous_total = album.total.unwrap_or(0).max(0) as u64;
    if !directory_accessible(&album.path) {
        app_handle
            .emit(
                "index_finished",
                FinishedPayload {
                    library_id: scan_library_id.clone(),
                    metadata_failed: metadata_failures.count(),
                    album_id,
                    phase: "complete".to_string(),
                    indexed: previous_indexed,
                    processed: previous_indexed,
                    search_ready: previous_indexed,
                    total: previous_total,
                    search_total: previous_total,
                    skipped: 0,
                    skipped_size: 0,
                    failed: 1,
                    failed_size: 0,
                    scan_total: previous_total,
                    scan_total_size: 0,
                },
            )
            .map_err(|e| e.to_string())?;
        return Ok(());
    }

    let fast_skip_sig = compute_album_fast_skip_signature(
        &album,
        thumbnail_size,
        prefer_embedded_raw_thumbnail,
        group_raw_jpeg_pairs,
    );
    let (fast_skip_map, album_sig_matches, relink_protected, fast_skip_loaded): (
        HashMap<String, crate::t_sqlite::FolderFastSkipInfo>,
        bool,
        bool,
        bool,
    ) = if skip_file_path.is_none() {
        match crate::t_cmds::with_current_library(&scan_library_id, || {
            let conn = crate::t_sqlite::open_conn()?;
            let album_sig_matches = album.last_scan_time.unwrap_or(0) > 0
                && FolderScanState::album_fast_skip_sig_matches(
                    &conn,
                    album_id,
                    &album.path,
                    fast_skip_sig,
                )?;
            let relink_protected = Album::relink_is_protected(album_id).unwrap_or(true);
            let map = crate::t_sqlite::FolderFastSkipInfo::fetch_for_album(
                &conn,
                album_id,
                thumbnail_size,
                fast_skip_sig,
                album_sig_matches,
            )?;
            Ok((map, album_sig_matches, relink_protected, true))
        }) {
            Ok(loaded) => loaded,
            Err(_) => (HashMap::new(), false, true, false),
        }
    } else {
        (HashMap::new(), false, true, false)
    };

    // Seed progress totals from preloaded folder stats when rescanning an unchanged-settings
    // album, or start at zero for a brand-new / settings-changed scan and stream live totals
    // from the single-pass background directory walker without an upfront pre-count pass.
    if cancellation_token
        .lock()
        .map(|flags| flags.get(&album_id) == Some(&true))
        .unwrap_or(true)
    {
        app_handle
            .emit(
                "index_finished",
                FinishedPayload {
                    library_id: scan_library_id.clone(),
                    metadata_failed: metadata_failures.count(),
                    album_id,
                    phase: "discovering".to_string(),
                    indexed: previous_indexed,
                    processed: previous_indexed,
                    search_ready: previous_indexed,
                    total: previous_total,
                    search_total: previous_total,
                    skipped: album.skipped_count.unwrap_or(0),
                    skipped_size: album.skipped_size.unwrap_or(0),
                    failed: album.failed_count.unwrap_or(0),
                    failed_size: album.failed_size.unwrap_or(0),
                    scan_total: previous_total,
                    scan_total_size: 0,
                },
            )
            .map_err(|e| e.to_string())?;
        return Ok(());
    }

    let (total_files, search_total, scan_total, scan_total_size) = if !fast_skip_map.is_empty() {
        let total_files: u64 = fast_skip_map.values().map(|f| f.file_count).sum();
        let search_total: u64 = fast_skip_map
            .values()
            .map(|f| f.image_count + f.raw_count)
            .sum();
        let skipped_count: u64 = fast_skip_map.values().map(|f| f.skipped_count).sum();
        let total_size: u64 = fast_skip_map
            .values()
            .map(|f| f.total_size + f.skipped_size)
            .sum();
        (total_files, search_total, total_files + skipped_count, total_size)
    } else {
        (0, 0, 0, 0)
    };

    // 3. Emit start progress immediately so the UI responds without waiting for a pre-count walk.
    let tracker = Arc::new(Mutex::new(ProgressTracker::new(
        app_handle,
        album_id,
        total_files,
        search_total,
        0,
        scan_total,
        scan_total_size,
    )));
    with_progress_tracker(&tracker, |tracker| tracker.emit_now());

    // 4. Single-pass streaming directory walk + incremental indexing
    let fast_skip_map = Arc::new(fast_skip_map);
    let cancel_for_walk = Arc::clone(&cancellation_token);
    let tracker_for_walk = Arc::clone(&tracker);
    let mut walk_stream = spawn_album_walk_producer(
        album.path.clone(),
        album.file_types,
        album.excluded_folders.clone(),
        Arc::clone(&fast_skip_map),
        move || {
            cancel_for_walk
                .lock()
                .map(|flags| flags.get(&album_id) == Some(&true))
                .unwrap_or(true)
        },
        move |media, search, scan, scan_size| {
            with_progress_tracker(&tracker_for_walk, |tracker| {
                tracker.modify(|snapshot| {
                    snapshot.add_observed(media, search, scan, scan_size);
                });
                tracker.maybe_emit();
            });
        },
    )?;

    let mut is_cancelled = false;
    let mut traversal_failed = false;
    // WalkDir already visits every directory during indexing. Record the
    // direct-parent relationship here so the sidebar never needs to rescan an
    // unchanged directory just to decide whether to show its expand arrow.
    let mut folder_subfolder_states: Vec<FolderSubfolderState> = Vec::new();
    let mut directory_state_stack: Vec<usize> = Vec::new();
    let mut completed_folder_indices: Vec<usize> = Vec::new();
    let mut directory_counts = HashMap::<String, crate::t_sqlite::FolderScanCounts>::new();
    let mut folder_id_cache = HashMap::<String, i64>::new();
    let mut sidecar_cache = ScanSidecarCache::default();
    let mut skipped_folder_ids = Vec::<i64>::new();
    let mut pending_batch: Vec<PendingScanItem> = Vec::with_capacity(PHASE1_BATCH_SIZE);
    let mut thumbnail_join_set: JoinSet<Result<bool, String>> = JoinSet::new();
    let mut image_indexed: u64 = 0;
    let mut raw_indexed: u64 = 0;
    let mut video_indexed: u64 = 0;
    let mut has_updated_files = false;
    let phase1_start = std::time::Instant::now();

    while let Some(event) = walk_stream.recv().await {
        // Check cancellation
        if let Some(&true) = cancellation_token.lock().unwrap().get(&album_id) {
            println!("Indexing cancelled for album {}", album_id);
            is_cancelled = true;
            thumbnail_join_set.abort_all();
            break;
        }

        match event {
            WalkStreamEvent::Error(error) => {
                eprintln!("Album traversal failed for {}: {}", album.path, error);
                traversal_failed = true;
                thumbnail_join_set.abort_all();
                break;
            }
            WalkStreamEvent::Done => {
                break;
            }
            WalkStreamEvent::Dir {
                path: directory_path,
                depth,
                created_at,
                modified_at,
                inode,
                fast_skipped,
            } => {
                directory_counts.entry(directory_path.clone()).or_default();
                let fast_skip_info = fast_skip_map.get(&directory_path);
                let known_same_inode = fast_skip_info
                    .is_some_and(|info| info.inode.is_some() && info.inode == inode);
                if !known_same_inode {
                    crate::t_cmds::with_current_library(&scan_library_id, || {
                        AFolder::migrate_path_by_inode(album_id, &directory_path, inode)
                    })?;
                }
                if fast_skipped {
                    if let Some(info) = fast_skip_info {
                        skipped_folder_ids.push(info.folder_id);
                        directory_counts.insert(
                            directory_path.clone(),
                            crate::t_sqlite::FolderScanCounts {
                                skipped_count: info.skipped_count,
                                skipped_size: info.skipped_size,
                                failed_count: 0,
                                failed_size: 0,
                            },
                        );
                        image_indexed += info.image_count;
                        video_indexed += info.video_count;
                        raw_indexed += info.raw_count;
                        with_progress_tracker(&tracker, |tracker| {
                            tracker.modify(|snapshot| {
                                snapshot.discovered += info.file_count;
                                snapshot.processed += info.file_count;
                                snapshot.search_ready += info.embedded_count;
                                snapshot.skipped += info.skipped_count;
                                snapshot.skipped_size += info.skipped_size;
                                snapshot.current_size += info.total_size + info.skipped_size;
                            });
                            tracker.maybe_emit();
                        });
                    }
                }
                while directory_state_stack.len() > depth {
                    if let Some(finished_index) = directory_state_stack.pop() {
                        completed_folder_indices.push(finished_index);
                    }
                }
                if let Some(&parent_index) = directory_state_stack.last() {
                    folder_subfolder_states[parent_index].has_subfolders = true;
                }
                directory_state_stack.push(folder_subfolder_states.len());
                folder_subfolder_states.push(FolderSubfolderState {
                    path: directory_path,
                    created_at,
                    modified_at,
                    inode,
                    has_subfolders: false,
                });
            }
            WalkStreamEvent::MediaFile {
                path_str,
                parent_path,
                ftype,
                file_size,
                fs_meta,
            } => {
                if skip_excluded_image(&album, &path_str, ftype)?.is_some() {
                    with_progress_tracker(&tracker, |tracker| {
                        tracker.modify(|snapshot| {
                            snapshot.record_excluded(ftype, file_size);
                        });
                        tracker.maybe_emit();
                    });
                    continue;
                }
                if skip_file_path.as_deref() == Some(path_str.as_str()) {
                    eprintln!(
                        "Skipping suspected problematic file during recovered indexing: {}",
                        path_str
                    );
                    if let Err(error) = AFile::retain_skipped_scan_file(
                        album_id,
                        Path::new(&path_str),
                        current_scan_time,
                    ) {
                        eprintln!("Failed to retain skipped file in index: {error}");
                        traversal_failed = true;
                    }
                    let counts = directory_counts.entry(parent_path).or_default();
                    counts.failed_count += 1;
                    counts.failed_size += file_size;
                    with_progress_tracker(&tracker, |tracker| {
                        tracker.modify(|snapshot| {
                            snapshot.discovered += 1;
                            snapshot.failed += 1;
                            snapshot.failed_size += file_size;
                            snapshot.current_size += file_size;
                        });
                        tracker.maybe_emit();
                    });
                    continue;
                }

                if let Some(marker) = &index_marker {
                    marker.record_file(&path_str);
                }
                let folder_id_opt = if let Some(&cached_id) = folder_id_cache.get(&parent_path) {
                    Some(cached_id)
                } else {
                    crate::t_cmds::with_current_library(&scan_library_id, || {
                        Ok(crate::t_sqlite::AFolder::add_to_db(album_id, &parent_path)
                            .ok()
                            .and_then(|f| f.id))
                    })
                    .ok()
                    .flatten()
                    .inspect(|&id| {
                        folder_id_cache.insert(parent_path.clone(), id);
                    })
                };
                if let Some(folder_id) = folder_id_opt {
                    pending_batch.push(PendingScanItem {
                        folder_id,
                        path_str,
                        parent_path,
                        ftype,
                        file_size,
                        fs_meta,
                    });
                } else {
                    let counts = directory_counts.entry(parent_path).or_default();
                    counts.failed_count += 1;
                    counts.failed_size += file_size;
                    with_progress_tracker(&tracker, |tracker| {
                        tracker.modify(|snapshot| {
                            snapshot.discovered += 1;
                            snapshot.failed += 1;
                            snapshot.failed_size += file_size;
                            snapshot.current_size += file_size;
                        });
                        tracker.maybe_emit();
                    });
                }

                if pending_batch.len() >= PHASE1_BATCH_SIZE {
                    let batch = std::mem::replace(
                        &mut pending_batch,
                        Vec::with_capacity(PHASE1_BATCH_SIZE),
                    );
                    let batch_outcomes = match process_phase1_batch(
                        batch,
                        &scan_library_id,
                        &album.path,
                        album_id,
                        thumbnail_size,
                        prefer_embedded_raw_thumbnail,
                        group_raw_jpeg_pairs,
                        current_scan_time,
                        album.small_image_filter,
                        &mut folder_id_cache,
                        &mut sidecar_cache,
                    )
                    .await
                    {
                        Ok(outcomes) => outcomes,
                        Err(error) => {
                            eprintln!(
                                "Album scan phase 1 batch failed for album {}: {}",
                                album_id, error
                            );
                            traversal_failed = true;
                            thumbnail_join_set.abort_all();
                            break;
                        }
                    };
                    apply_phase1_batch_outcomes(
                        batch_outcomes,
                        app_handle,
                        &processing_budget,
                        &tracker,
                        &mut thumbnail_join_set,
                        &mut directory_counts,
                        &mut image_indexed,
                        &mut raw_indexed,
                        &mut video_indexed,
                        &mut has_updated_files,
                    );
                }
            }
            WalkStreamEvent::SkippedFile {
                parent_path,
                file_size,
            } => {
                let counts = directory_counts.entry(parent_path).or_default();
                counts.skipped_count += 1;
                counts.skipped_size += file_size;
                with_progress_tracker(&tracker, |tracker| {
                    tracker.modify(|snapshot| {
                        snapshot.skipped += 1;
                        snapshot.skipped_size += file_size;
                        snapshot.current_size += file_size;
                    });
                    tracker.maybe_emit();
                });
            }
        }
    }

    // Ensure the background walker has stopped and flushed all observed totals.
    walk_stream.stop_and_join();

    if !is_cancelled && !traversal_failed {
        is_cancelled |= cancellation_token
            .lock()
            .map(|flags| flags.get(&album_id) == Some(&true))
            .unwrap_or(true);
    }

    if !is_cancelled && !traversal_failed && !pending_batch.is_empty() {
        let batch = std::mem::take(&mut pending_batch);
        match process_phase1_batch(
            batch,
            &scan_library_id,
            &album.path,
            album_id,
            thumbnail_size,
            prefer_embedded_raw_thumbnail,
            group_raw_jpeg_pairs,
            current_scan_time,
            album.small_image_filter,
            &mut folder_id_cache,
            &mut sidecar_cache,
        )
        .await
        {
            Ok(batch_outcomes) => {
                apply_phase1_batch_outcomes(
                    batch_outcomes,
                    app_handle,
                    &processing_budget,
                    &tracker,
                    &mut thumbnail_join_set,
                    &mut directory_counts,
                    &mut image_indexed,
                    &mut raw_indexed,
                    &mut video_indexed,
                    &mut has_updated_files,
                );
            }
            Err(error) => {
                eprintln!(
                    "Album scan final phase 1 batch failed for album {}: {}",
                    album_id, error
                );
                traversal_failed = true;
            }
        }
    }

    if !is_cancelled && !traversal_failed {
        with_progress_tracker(&tracker, |tracker| {
            tracker.modify(|snapshot| snapshot.finish_discovery());
            tracker.maybe_emit();
        });
    }

    let phase1_elapsed = phase1_start.elapsed().as_secs_f64();
    let phase2_start = std::time::Instant::now();

    while let Some(result) = thumbnail_join_set.join_next().await {
        match result {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                eprintln!("Processing task failed: {}", e);
            }
            Err(e) => {
                if !e.is_cancelled() {
                    eprintln!("Processing task join failed: {}", e);
                }
            }
        }
    }
    let phase2_elapsed = phase2_start.elapsed().as_secs_f64();

    with_progress_tracker(&tracker, |tracker| tracker.emit_now());
    let mut final_snapshot = with_progress_tracker(&tracker, |tracker| tracker.snapshot());
    let scan_failed = traversal_failed || !directory_accessible(&album.path);
    // Cancellation can arrive after traversal while the last tasks are draining.
    is_cancelled |= cancellation_token
        .lock()
        .map(|flags| flags.get(&album_id) == Some(&true))
        .unwrap_or(true);
    let scan_complete = !is_cancelled && !scan_failed;
    let all_folders_unchanged = scan_complete
        && album_sig_matches
        && !relink_protected
        && album.last_scan_time.unwrap_or(0) > 0
        && !skipped_folder_ids.is_empty()
        && skipped_folder_ids.len() == folder_subfolder_states.len()
        && skipped_folder_ids.len() == fast_skip_map.len()
        && !has_updated_files;
    let unflushed_parent_paths: HashSet<String> = pending_batch
        .iter()
        .map(|item| item.parent_path.clone())
        .collect();

    let (merged_count, _merged_size) = crate::t_cmds::with_current_library(&scan_library_id, || -> Result<(u64, u64), String> {
        if all_folders_unchanged {
            let _ = Album::update_last_scan_time(album_id, current_scan_time);
            return Ok((
                album.merged_count.unwrap_or(0),
                album.merged_size.unwrap_or(0),
            ));
        }

        if scan_complete {
            let _ = Album::update_progress(album_id, final_snapshot.processed, final_snapshot.total);
        } else if scan_failed {
            final_snapshot.failed += 1;
            let _ = Album::update_progress(album_id, previous_indexed, previous_total);
        }

        // Delete files that are in DB but not in file system (Mark-and-Sweep).
        // Guard against wiping an existing catalog if every file failed during
        // phase 1 (e.g. schema/permission error) with zero files processed.
        let safe_to_prune_unseen = scan_complete
            && !(final_snapshot.processed == 0
                && skipped_folder_ids.is_empty()
                && final_snapshot.failed > 0);
        if scan_complete && !safe_to_prune_unseen {
            eprintln!(
                "Skipping stale cleanup for album {}: 0 files processed with {} failures",
                album_id, final_snapshot.failed
            );
        }
        if safe_to_prune_unseen {
            if !skipped_folder_ids.is_empty() {
                let conn = crate::t_sqlite::open_conn()?;
                AFile::batch_touch_last_scan_time_by_folders(
                    &conn,
                    &skipped_folder_ids,
                    current_scan_time,
                )?;
            }
            if let Err(error) = AFolder::ensure_subfolder_states(album_id, &folder_subfolder_states) {
                eprintln!(
                    "Failed to persist folder subfolder states for album {}: {}",
                    album_id, error
                );
            }
            let deleted_folders = match AFolder::delete_unseen_in_album(
                album_id,
                &folder_subfolder_states,
            ) {
                Ok(count) => count,
                Err(error) => {
                    eprintln!("Failed to remove stale folders from album {}: {}", album_id, error);
                    0
                }
            };

            let folders = AFolder::get_in_album(album_id)?;
            if let Err(error) = FolderScanState::save_counts(folders.iter()
                .filter_map(|folder| Some((folder.id?, directory_counts.get(&folder.path)?)))) {
                eprintln!("Failed to save directory scan counts for album {album_id}: {error}");
            }

            println!("Cleaning up removed files from DB for album {}", album_id);
            let deleted_count = AFile::delete_unseen_in_album(album_id, current_scan_time).unwrap_or(0);
            if deleted_count > 0 {
                println!("Deleted {} stale records from DB.", deleted_count);
            }
            if deleted_folders > 0 || deleted_count > 0 || has_updated_files {
                let _ = app_handle.emit("people-changed", ());
            }

            if let Err(error) = pair_live_photos_after_album_index(album_id) {
                eprintln!(
                    "Failed to pair Live Photos after indexing album {}: {}",
                    album_id, error
                );
            }
            if let Err(error) = reconcile_raw_jpeg_pairs_after_album_index(
                album_id,
                group_raw_jpeg_pairs,
            ) {
                eprintln!(
                    "Failed to pair RAW+JPEG files after indexing album {}: {}",
                    album_id, error
                );
            }
        }

        let (merged_count, merged_size) = if scan_complete {
            Album::merged_file_stats_in_album(album_id).unwrap_or((0, 0))
        } else {
            (0, 0)
        };

        if is_cancelled
            && !scan_failed
            && skip_file_path.is_none()
            && fast_skip_loaded
            && !completed_folder_indices.is_empty()
        {
            // Persist mtime, scan counts, and per-folder fast-skip signatures ONLY for
            // newly discovered (or previously empty) folders whose full subtree walk
            // finished before cancellation so an interrupted initial scan resumes quickly.
            // Folders that already had catalog rows must NOT be marked clean on cancel
            // because `delete_unseen_in_album` does not run when cancelled — persisting
            // their updated directory mtime would otherwise fast-skip them on future scans
            // and permanently orphan deleted files.
            let completed_states: Vec<FolderSubfolderState> = completed_folder_indices
                .iter()
                .filter_map(|&idx| folder_subfolder_states.get(idx))
                .filter(|state| {
                    !unflushed_parent_paths.contains(&state.path)
                        && fast_skip_map
                            .get(&state.path)
                            .is_none_or(|info| info.file_count == 0)
                })
                .cloned()
                .collect();
            if !completed_states.is_empty() {
                if let Err(error) = AFolder::ensure_subfolder_states(album_id, &completed_states) {
                    eprintln!(
                        "Failed to persist completed folder states on cancel for album {}: {}",
                        album_id, error
                    );
                } else if let Ok(folders) = AFolder::get_in_album(album_id) {
                    let completed_paths: HashSet<&str> =
                        completed_states.iter().map(|s| s.path.as_str()).collect();
                    let completed_folders: Vec<&AFolder> = folders
                        .iter()
                        .filter(|f| completed_paths.contains(f.path.as_str()))
                        .collect();
                    let _ = FolderScanState::save_counts(
                        completed_folders
                            .iter()
                            .filter_map(|f| Some((f.id?, directory_counts.get(&f.path)?))),
                    );
                    let completed_ids: Vec<i64> =
                        completed_folders.iter().filter_map(|f| f.id).collect();
                    if let Ok(mut conn) = crate::t_sqlite::open_conn() {
                        let _ = FolderScanState::save_folder_fast_skip_sigs(
                            &mut conn,
                            &completed_ids,
                            fast_skip_sig,
                        );
                    }
                }
            }
        }

        if scan_complete {
            // Only a successful explicit full scan restores automatic reconciliation.
            if final_snapshot.failed == 0 && metadata_failures.count() == 0 {
                if let Err(error) = Album::clear_relink_protection(album_id) {
                    eprintln!("Failed to clear Relink protection for album {album_id}: {error}");
                }
            }
            // Update last scan time only after a complete filesystem traversal.
            let _ = Album::update_last_scan_time(album_id, current_scan_time);
            if let Ok(mut conn) = crate::t_sqlite::open_conn() {
                let _ = FolderScanState::save_album_fast_skip_sig(
                    &conn,
                    album_id,
                    &album.path,
                    fast_skip_sig,
                );
                if let Ok(folders) = AFolder::get_in_album(album_id) {
                    let folder_ids: Vec<i64> = folders.iter().filter_map(|f| f.id).collect();
                    let _ = FolderScanState::save_folder_fast_skip_sigs(
                        &mut conn,
                        &folder_ids,
                        fast_skip_sig,
                    );
                }
            }
            let _ = Album::update_last_scan_results(
                album_id,
                final_snapshot.skipped,
                final_snapshot.skipped_size,
                final_snapshot.failed,
                final_snapshot.failed_size,
                merged_count,
                merged_size,
            );

            // Recount only after a complete traversal so an offline disk cannot
            // replace the existing album totals with a partial result.
            let _ = Album::recount_album(album_id);
        }

        // Record the final indexed count after recounting the visible files.
        if scan_complete {
            if let Ok(album) = Album::get_album_by_id(album_id) {
                let total = album.total.unwrap_or(0) as u64;
                let _ = Album::update_progress(album_id, total, total);
            }
        }

        // 5. Set album cover if needed (must happen before index_finished event)
        // so frontend refresh gets the latest cover_file_id immediately.
        if scan_complete {
            let _ = Album::auto_set_cover(album_id);
        }
        Ok((merged_count, merged_size))
    })
    .unwrap_or((0, 0));

    // Summary log
    let elapsed = scan_start.elapsed().as_secs_f64();
    let status = if is_cancelled {
        "cancelled"
    } else if scan_failed {
        "failed"
    } else {
        "complete"
    };
    let phase1_ms = (phase1_elapsed * 1000.0).round() as u64;
    let thumbs_ms = (phase2_elapsed * 1000.0).round() as u64;
    let total_ms = (elapsed * 1000.0).round() as u64;
    let rate_fps = if elapsed > 0.0 {
        final_snapshot.processed as f64 / elapsed
    } else {
        0.0
    };
    crate::t_log::info(
        "perf",
        &format!(
            "album_scan album_id={} status={} fast_skip_folders={} total_files={} images={} raws={} videos={} skipped={} failed={} phase1_ms={} thumbs_ms={} total_ms={} rate_fps={:.1}",
            album_id,
            status,
            skipped_folder_ids.len(),
            final_snapshot.processed,
            image_indexed,
            raw_indexed,
            video_indexed,
            final_snapshot.skipped,
            final_snapshot.failed,
            phase1_ms,
            thumbs_ms,
            total_ms,
            rate_fps
        ),
    );
    println!(
        "[scan] album={} folder='{}' files={} (img={} raw={} vid={}) skipped={} merged={} failed={} phase1={:.1}s phase2={:.1}s total={:.1}s",
        album_id,
        album.path,
        final_snapshot.processed,
        image_indexed,
        raw_indexed,
        video_indexed,
        final_snapshot.skipped,
        merged_count,
        final_snapshot.failed,
        phase1_elapsed,
        phase2_elapsed,
        elapsed
    );

    // 6. Emit finished
    let embedding_library_id = scan_library_id.clone();
    app_handle
        .emit(
            "index_finished",
            FinishedPayload {
                library_id: scan_library_id,
                metadata_failed: metadata_failures.count(),
                album_id,
                phase: final_snapshot.phase().to_string(),
                indexed: if scan_failed {
                    previous_indexed
                } else {
                    final_snapshot.processed
                },
                processed: if scan_failed {
                    previous_indexed
                } else {
                    final_snapshot.processed
                },
                search_ready: final_snapshot.search_ready,
                total: if scan_failed {
                    previous_total
                } else {
                    final_snapshot.total
                },
                search_total: final_snapshot.search_total,
                skipped: final_snapshot.skipped,
                skipped_size: final_snapshot.skipped_size,
                failed: final_snapshot.failed,
                failed_size: final_snapshot.failed_size,
                scan_total: final_snapshot.scan_total,
                scan_total_size: final_snapshot.scan_total_size,
            },
        )
        .map_err(|e| e.to_string())?;

    // 7. Kick off low-priority background AI embedding worker (non-blocking)
    if scan_complete {
        spawn_background_embedding_worker(app_handle.clone(), embedding_library_id);
    }

    Ok(())
}

#[cfg(test)]
mod album_scan_filter_tests {
    use super::*;

    #[test]
    fn album_filters_probe_pixels_before_indexing_and_counting() {
        let root = std::env::temp_dir().join(format!("lap-pixel-exclusions-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        image::RgbImage::new(159, 159).save(root.join("small.png")).unwrap();
        image::RgbImage::new(160, 100).save(root.join("boundary.png")).unwrap();
        fs::write(root.join("unknown.jpg"), b"unknown dimensions").unwrap();
        fs::write(root.join("video.mp4"), b"video").unwrap();
        let small = root.join("small.png").to_string_lossy().to_string();
        assert_eq!(excluded_image_dimensions(&small, 1, 160), Some((159,159)));
        assert_eq!(excluded_image_dimensions(&small, 2, 160), None);
        assert_eq!(excluded_image_dimensions(&small, 1, 0), None);
        assert_eq!(excluded_image_dimensions(&root.join("boundary.png").to_string_lossy(), 1, 160), None);
        assert_eq!(excluded_image_dimensions(&root.join("unknown.jpg").to_string_lossy(), 1, 160), None);
        let counts = count_folder_files_filtered(root.to_str().unwrap(), 7, &[], 160);
        assert_eq!((counts.1, counts.3, counts.5), (2,1,3));
        let counts = count_folder_files_filtered(root.to_str().unwrap(), 7, &[], 0);
        assert_eq!((counts.1, counts.3, counts.5), (3,1,4));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pixel_preview_cache_invalidates_when_file_changes() {
        let root = std::env::temp_dir().join(format!("lap-pixel-cache-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("image.png");
        image::RgbImage::new(100, 100).save(&path).unwrap();
        assert_eq!(filter_image_dimensions(&path.to_string_lossy(), 1), Some((100, 100)));
        image::RgbImage::new(800, 600).save(&path).unwrap();
        assert_eq!(filter_image_dimensions(&path.to_string_lossy(), 1), Some((800, 600)));
        assert_eq!(excluded_image_dimensions(&path.to_string_lossy(), 1, 160), None);
        assert_eq!(count_folder_files_cancellable(root.to_str().unwrap(), 7, &[], 160, || true), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancelled_precount_does_not_return_partial_totals() {
        let root = std::env::temp_dir().join(format!("lap-cancel-count-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        for i in 0..5 { fs::write(root.join(format!("{i}.jpg")), b"123").unwrap(); }
        let visited = std::cell::Cell::new(0);
        let counts = count_folder_files_cancellable(root.to_str().unwrap(), 7, &[], 0, || {
            visited.set(visited.get() + 1);
            visited.get() > 3
        });
        assert_eq!(counts, None);
        assert_eq!(count_folder_files(root.to_str().unwrap()).5, 5);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn album_filters_count_only_selected_media_and_prune_subtrees() {
        let root = std::env::temp_dir().join(format!("lap-album-filters-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("Exports/nested")).unwrap();
        fs::create_dir_all(root.join("Other/Exports")).unwrap();
        for name in ["image.jpg", "raw.cr2", "video.mp4", "Exports/nested/excluded.jpg", "Other/Exports/included.jpg"] {
            fs::write(root.join(name), b"123").unwrap();
        }
        let counts = count_folder_files_filtered(root.to_str().unwrap(), 1, &["Exports".into()], 0);
        assert_eq!((counts.1,counts.3,counts.5,counts.6),(2,0,2,6));
        let counts = count_folder_files_filtered(root.to_str().unwrap(), 4, &[], 0);
        assert_eq!((counts.1,counts.3,counts.5),(1,0,1));
        let counts = count_folder_files_filtered(root.to_str().unwrap(), 2, &[], 0);
        assert_eq!((counts.1,counts.3,counts.5),(0,1,1));
        let counts = count_folder_files(root.to_str().unwrap());
        assert_eq!((counts.1,counts.3,counts.5),(4,1,5));
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod cloud_only_tests {
    #[test]
    fn windows_cloud_only_attributes_cover_offline_and_recall() {
        for attributes in [0x1000, 0x4_0000, 0x40_0000] {
            assert!(super::windows_content_is_offline(attributes | 0x400));
        }
        assert!(!super::windows_content_is_offline(0x10_0000 | 0x400));
    }

    use super::*;

    #[test]
    fn local_file_is_not_cloud_only() {
        let path = std::env::temp_dir().join(format!("lap-cloud-only-{}", uuid::Uuid::new_v4()));
        fs::write(&path, b"local").unwrap();
        assert!(!is_cloud_only(&fs::metadata(&path).unwrap()));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn content_readable_needs_an_existing_local_file() {
        let path = std::env::temp_dir().join(format!("lap-readable-{}", uuid::Uuid::new_v4()));
        let path_str = path.to_str().unwrap().to_string();
        assert!(!content_readable(&path_str));
        fs::write(&path, b"local").unwrap();
        assert!(content_readable(&path_str));
        assert!(!is_cloud_only_path(&path_str));
        fs::remove_file(path).unwrap();
    }

    /// Set LAP_CLOUD_ONLY_FILE to a Windows/macOS cloud-only file to run this check.
    #[test]
    fn cloud_only_sample_is_detected() {
        let Ok(path) = std::env::var("LAP_CLOUD_ONLY_FILE") else { return };
        assert!(is_cloud_only(&fs::metadata(&path).unwrap()));
        assert!(file_accessible(&path));
        assert!(!content_readable(&path));
        assert!(is_cloud_only_path(&path));
        FileInfo::new(&path).unwrap();
        assert_eq!(filter_image_dimensions(&path, 1), None);
        assert!(is_cloud_only(&fs::metadata(&path).unwrap()), "an accessibility or metadata check downloaded the file");
    }

}

#[cfg(test)]
mod meta_date_tests {
    use super::*;

    #[test]
    fn video_wallclock_matches_photo_date() {
        let photo = "2025:12:31 13:36:26";
        for video in ["2025-12-31T13:36:26+01:00", "2025-12-31T13:36:26+0100", "2025-12-31T13:36:26Z"] {
            let date = metadata_wallclock_date(video).unwrap();
            assert_eq!(date, photo);
            assert_eq!(meta_date_to_timestamp(&date), meta_date_to_timestamp(photo));
        }
        assert_eq!(metadata_wallclock_date("invalid"), None);
    }
}

#[cfg(test)]
mod album_accessibility_cache_tests {
    use super::*;
    #[test]
    fn stale_probe_cannot_overwrite_new_library_cache() {
        let mut cache = AlbumAccessibilityCache::default();
        let old_generation = cache.generation;
        cache.clear();
        cache.replace_if_current(cache.generation, HashSet::from([2]));
        cache.replace_if_current(old_generation, HashSet::from([1]));
        assert_eq!(cache.ids, HashSet::from([2]));
    }
}

#[cfg(test)]
mod import_file_concurrency_tests {
    use super::{import_file, import_structure_folder};
    use std::{ffi::OsStr, fs, path::Path, sync::{Arc, Barrier}, thread};

    #[test]
    #[ignore = "changes the global database profile; run in an isolated test process"]
    fn trash_failure_preserves_originals_sidecars_and_catalog() {
        use crate::{t_config, t_sqlite::{self, AFile}};
        let root = std::env::temp_dir().join(format!("lap-trash-failure-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let _runtime = runtime.enter();
        t_config::set_app_identifier(root.join("profile").to_str().unwrap());
        t_sqlite::create_db().unwrap();
        let conn = t_sqlite::open_conn().unwrap();
        conn.execute("INSERT INTO albums(id,name,path) VALUES(1,'fixture',?1)", [root.to_str().unwrap()]).unwrap();
        conn.execute("INSERT INTO afolders(id,album_id,name,path) VALUES(1,1,'fixture',?1)", [root.to_str().unwrap()]).unwrap();
        for (id, name) in [(1, "photo.jpg"), (2, "photo.mov")] {
            fs::write(root.join(name), b"original").unwrap();
            fs::write(root.join(format!("{name}.xmp")), b"metadata").unwrap();
            conn.execute("INSERT INTO afiles(id,folder_id,name,size,rating,file_type) VALUES(?1,1,?2,8,5,1)", rusqlite::params![id, name]).unwrap();
            conn.execute("INSERT INTO athumbs(file_id,error_code,thumb_data) VALUES(?1,0,?2)", rusqlite::params![id, b"thumbnail".as_slice()]).unwrap();
        }
        conn.execute("UPDATE afiles SET media_subtype='live_photo',live_photo_video_id=2 WHERE id=1", []).unwrap();
        let path = root.join("photo.jpg");
        let result = crate::t_cmds::delete_file_group_with(1, path.to_str().unwrap(), false, true, |_| Err("simulated trash failure".into())).unwrap();
        assert_eq!(result.failed_count, 1);
        assert_eq!(result.trash_failed_file_ids, [1]);
        assert!(result.deleted_file_ids.is_empty());
        for (id, name) in [(1, "photo.jpg"), (2, "photo.mov")] {
            assert_eq!(fs::read(root.join(name)).unwrap(), b"original");
            assert_eq!(fs::read(root.join(format!("{name}.xmp"))).unwrap(), b"metadata");
            assert_eq!(AFile::get_file_info(id).unwrap().unwrap().rating, Some(5));
            let thumb: Vec<u8> = conn.query_row("SELECT thumb_data FROM athumbs WHERE file_id=?1", [id], |row| row.get(0)).unwrap();
            assert_eq!(thumb, b"thumbnail");
        }
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires real media samples and an isolated test process"]
    fn external_folder_import_pairs() {
        use super::{ImportOrganizeProgress, import_and_organize};
        use crate::{t_config, t_sqlite::{self, AFile}};
        use std::{cell::Cell, collections::HashSet, path::PathBuf};

        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
        }

        let fixture = Fixture(std::env::temp_dir().join(format!("lap-folder-pairs-{}", uuid::Uuid::new_v4())));
        let root = &fixture.0;
        let samples = PathBuf::from(std::env::var_os("LAP_MEDIA_PAIR_SAMPLES").unwrap());
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let _runtime = runtime.enter();
        t_config::set_app_identifier(root.join("profile").to_str().unwrap());
        assert!(t_config::get_app_data_dir().unwrap().starts_with(root));

        let source = root.join("source");
        let album = root.join("album");
        let target = album.join("source");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target).unwrap();
        t_sqlite::create_db().unwrap();
        let conn = t_sqlite::open_conn().unwrap();
        conn.execute("INSERT INTO albums(name,path) VALUES('fixture',?1)", [album.to_str().unwrap()]).unwrap();
        let album_id = conn.last_insert_rowid();
        drop(conn);

        let names = ["IMG_0841.HEIC", "IMG_0841.mov"];
        for name in names {
            fs::copy(samples.join(name), source.join(name)).unwrap();
        }
        fs::copy(source.join(names[0]), target.join(names[0])).unwrap();
        fs::copy(source.join(names[1]), target.join("IMG_0841_HEVC.MOV")).unwrap();
        let run = |completed, progress: &mut dyn FnMut(ImportOrganizeProgress), cancelled: &dyn Fn() -> bool| {
            import_and_organize(
                album_id, source.to_str().unwrap(), album.to_str().unwrap(),
                "structure", completed, true, progress, cancelled,
            ).unwrap()
        };
        let duplicate = run(HashSet::new(), &mut |_| {}, &|| false);
        assert_eq!((duplicate.total, duplicate.skipped, duplicate.failed), (1, 1, 0));
        assert_eq!(duplicate.completed_paths.len(), 2);
        assert_eq!(fs::read_dir(&target).unwrap().count(), 2);

        let raw_source = source.join("raw");
        let live_source = source.join("live");
        fs::create_dir(&raw_source).unwrap();
        fs::create_dir(&live_source).unwrap();
        for name in ["Photodesk 39.NEF", "Photodesk 39.jpg"] {
            fs::copy(samples.join(name), raw_source.join(name)).unwrap();
        }
        for name in names {
            fs::copy(samples.join(name), live_source.join(name)).unwrap();
        }

        let cancel = Cell::new(false);
        let interrupted = run(duplicate.completed_paths.into_iter().collect(), &mut |progress| {
            if progress.imported == 1 { cancel.set(true); }
        }, &|| cancel.get());
        assert!(interrupted.cancelled);
        assert_eq!((interrupted.total, interrupted.imported, interrupted.failed), (2, 1, 0));
        assert_eq!(interrupted.completed_paths.len(), 4);

        let resumed = run(interrupted.completed_paths.into_iter().collect(), &mut |_| {}, &|| false);
        assert!(!resumed.cancelled);
        assert_eq!((resumed.total, resumed.imported, resumed.failed), (1, 1, 0));
        let repeated = run(resumed.completed_paths.into_iter().collect(), &mut |_| {}, &|| false);
        assert_eq!(repeated.total, 0);

        // Exercise the file-list paste path with both pairs in one clipboard payload.
        let raw_xmp = raw_source.join("Photodesk 39.NEF.xmp");
        fs::write(&raw_xmp, b"RAW sidecar").unwrap();
        let clipboard_paths = [
            raw_xmp,
            raw_source.join("Photodesk 39.NEF"),
            raw_source.join("Photodesk 39.jpg"),
            live_source.join(names[0]),
            live_source.join(names[1]),
        ];
        for enabled in [false, true] {
            let folder = album.join(if enabled { "paste-enabled" } else { "paste-disabled" });
            fs::create_dir(&folder).unwrap();
            let folder = folder.canonicalize().unwrap();
            let folder_path = folder.to_str().unwrap();
            let folder_id = crate::t_sqlite::AFolder::add_to_db(album_id, folder_path).unwrap().id.unwrap();
            fs::write(folder.join(names[0]), b"existing").unwrap();
            let imported = crate::t_cmds::import_clipboard_paths(
                &clipboard_paths, folder_id, folder_path, enabled,
            ).unwrap();
            assert_eq!(imported.len(), 4);
            assert_eq!(fs::read_dir(&folder).unwrap().count(), 6);
            assert_eq!(fs::read(folder.join("Photodesk 39.NEF.xmp")).unwrap(), b"RAW sidecar");
            assert_eq!(fs::read(folder.join(names[0])).unwrap(), b"existing");
            let files = AFile::get_files_by_folder_id(folder_id).unwrap();
            let live = files.iter().find(|file| file.media_subtype.as_deref() == Some("live_photo")).unwrap();
            assert_eq!(live.name, "IMG_0841(1).HEIC");
            let movie = files.iter().find(|file| file.id == live.live_photo_video_id).unwrap();
            assert_eq!(movie.name, "IMG_0841(1).mov");
            assert_eq!(live.companion_size, movie.size);
            assert_eq!(
                files.iter().filter(|file| file.media_subtype.as_deref() == Some("raw_jpeg_pair")).count(),
                usize::from(enabled),
            );
        }

        for (folder, subtype) in [(target.join("raw"), "raw_jpeg_pair"), (target.join("live"), "live_photo")] {
            assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
            let conn = t_sqlite::open_conn().unwrap();
            let id = conn.query_row(
                "SELECT a.id FROM afiles a JOIN afolders f ON a.folder_id=f.id
                 WHERE f.path=?1 AND a.media_subtype=?2",
                [folder.canonicalize().unwrap().to_str().unwrap(), subtype], |row| row.get(0),
            ).unwrap_or_else(|error| panic!("Missing {subtype} in {}: {error}", folder.display()));
            let primary = AFile::get_file_info(id).unwrap().unwrap();
            let companion = AFile::get_file_info(primary.live_photo_video_id.unwrap()).unwrap().unwrap();
            assert_eq!(primary.companion_size, companion.size);
            assert!(companion.size > 0);
            if subtype == "live_photo" {
                let primary_path = primary.file_path.as_deref().unwrap();
                let companion_path = companion.file_path.as_deref().unwrap();
                let companion_xmp = format!("{companion_path}.xmp");
                fs::write(&companion_xmp, b"companion metadata").unwrap();
                let first_failure = crate::t_cmds::delete_file_group_with(
                    id, primary_path, false, true, |path| {
                        assert_eq!(path, primary_path);
                        Err("simulated trash failure".into())
                    },
                ).unwrap();
                assert_eq!(first_failure.failed_count, 1);
                assert_eq!(first_failure.trash_failed_file_ids, [id]);
                assert!(first_failure.deleted_file_ids.is_empty());
                assert!(Path::new(primary_path).exists());
                assert!(Path::new(companion_path).exists());
                let result = crate::t_cmds::delete_file_group_with(id, primary_path, true, true, |path| {
                    if path == companion_path {
                        Err("simulated companion delete failure".into())
                    } else {
                        fs::remove_file(path).map_err(|error| error.to_string())
                    }
                }).unwrap();
                assert_eq!(result.failed_count, 1);
                assert_eq!(result.deleted_file_ids, [id]);
                assert!(!Path::new(primary_path).exists());
                assert!(Path::new(companion_path).exists());
                assert_eq!(fs::read(&companion_xmp).unwrap(), b"companion metadata");
                assert!(AFile::get_file_info(companion.id.unwrap()).unwrap().is_some());
                let companion_id = companion.id.unwrap();
                let retried = crate::t_cmds::delete_file_permanently(companion_id, companion_path, true).unwrap();
                assert_eq!(retried.failed_count, 0);
                assert_eq!(retried.deleted_file_ids, [companion_id]);
                assert!(!Path::new(companion_path).exists());
                assert!(!Path::new(&companion_xmp).exists());
                assert!(AFile::get_file_info(companion_id).unwrap().is_none());
            }
        }
    }

    #[test]
    fn import_structure_keeps_source_name_and_nested_folders() {
        let source = Path::new("source").join("Trip");
        let root_name = OsStr::new("Trip");
        assert_eq!(
            import_structure_folder(&source, root_name, &source.join("cover.jpg")).unwrap(),
            Path::new("Trip")
        );
        assert_eq!(
            import_structure_folder(&source, root_name, &source.join("Day 1").join("photo.jpg")).unwrap(),
            Path::new("Trip").join("Day 1")
        );
        assert!(import_structure_folder(&source, root_name, Path::new("other/photo.jpg")).is_err());
    }

    #[test]
    fn concurrent_imports_preserve_every_file_and_existing_destination() {
        let root = std::env::temp_dir().join(format!("lap-import-test-{}", uuid::Uuid::new_v4()));
        let destination = root.join("destination");
        fs::create_dir_all(&destination).unwrap();
        fs::write(destination.join("photo.jpg"), b"existing").unwrap();
        let barrier = Arc::new(Barrier::new(16));
        let mut workers = Vec::new();
        for index in 0..16 {
            let source = root.join(format!("source-{index}"));
            fs::create_dir_all(&source).unwrap();
            let path = source.join("photo.jpg");
            let content = format!("photo-{index}").repeat(8192);
            fs::write(&path, &content).unwrap();
            let destination = destination.clone();
            let barrier = barrier.clone();
            workers.push(thread::spawn(move || {
                barrier.wait();
                let imported = import_file(path.to_str().unwrap(), destination.to_str().unwrap()).unwrap();
                assert_eq!(fs::read_to_string(&imported).unwrap(), content);
                imported
            }));
        }
        let mut paths = std::collections::HashSet::new();
        for worker in workers { assert!(paths.insert(worker.join().unwrap())); }
        assert_eq!(paths.len(), 16);
        assert_eq!(fs::read(destination.join("photo.jpg")).unwrap(), b"existing");
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 17);
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn finder_path_validation_rejects_unsafe_names_and_accepts_safe_names() {
    let root = std::env::temp_dir().join(format!("lap-finder-path-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let safe = root.join("safe.jpg");
    let unsafe_name = root.join("unsafe\"name.jpg");
    std::fs::write(&safe, b"x").unwrap();
    std::fs::write(&unsafe_name, b"x").unwrap();

    assert!(finder_trash_path(&safe).is_some());
    assert!(finder_trash_path(&unsafe_name).is_none());
    let _ = std::fs::remove_dir_all(root);
}


#[cfg(test)]
mod relink_comparison_tests {
    use super::*;
    use crate::t_sqlite::RelinkCatalog;
    use std::sync::atomic::AtomicBool;
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    impl Fixture {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("lap-relink-compare-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(dir.join("child")).unwrap();
            fs::create_dir_all(dir.join("excluded")).unwrap();
            fs::write(dir.join("same.jpg"), b"123").unwrap();
            fs::write(dir.join("changed.jpg"), b"12345").unwrap();
            fs::write(dir.join("child/new.jpg"), b"new").unwrap();
            fs::write(dir.join("new.jpg"), b"new").unwrap();
            fs::write(dir.join("new.xmp"), b"sidecar").unwrap();
            fs::write(dir.join("excluded/ignored.jpg"), b"excluded").unwrap();
            Self(dir)
        }
        fn album(&self) -> Album {
            serde_json::from_value(serde_json::json!({"id":1,"name":"test","path":self.0,"file_types":7,"small_image_filter":0,"excluded_folders":["excluded"]})).unwrap()
        }
        fn catalog(&self) -> RelinkCatalog {
            RelinkCatalog {
                files: 4,
                folders: 1,
                size: 10,
                unmatched: 1,
                entries: HashMap::from([
                    (PathBuf::from("same.jpg"), vec![3]),
                    (PathBuf::from("changed.jpg"), vec![3]),
                    (PathBuf::from("missing.jpg"), vec![4]),
                ]),
            }
        }
    }
    #[test]
    fn relink_stream_counts_all_four_categories_without_importing_files() {
        let fixture = Fixture::new();
        let progress = Mutex::new(Vec::new());
        let result = compare_relink_directory(
            fixture.catalog(),
            &fixture.album(),
            &fixture.0,
            &AtomicBool::new(false),
            &|value| {
                progress.lock().unwrap().push(value);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            (result.matched, result.changed, result.missing, result.added),
            (1, 1, 2, 2)
        );
        assert_eq!(result.checked, 4);
        assert_eq!(progress.lock().unwrap().last().unwrap().checked, 4);
    }
    #[test]
    fn relink_stream_handles_duplicate_records_and_renamed_files() {
        let fixture = Fixture::new();
        fs::rename(fixture.0.join("same.jpg"), fixture.0.join("renamed.jpg")).unwrap();
        let mut catalog = fixture.catalog();
        catalog
            .entries
            .get_mut(Path::new("changed.jpg"))
            .unwrap()
            .push(5);
        let result = compare_relink_directory(
            catalog,
            &fixture.album(),
            &fixture.0,
            &AtomicBool::new(false),
            &|_| Ok(()),
        )
        .unwrap();
        assert_eq!(
            (result.matched, result.changed, result.missing, result.added),
            (1, 1, 3, 3)
        );
    }
    #[test]
    fn relink_stream_cancellation_and_read_errors_are_not_successful_comparisons() {
        let fixture = Fixture::new();
        assert!(compare_relink_directory(
            fixture.catalog(),
            &fixture.album(),
            &fixture.0,
            &AtomicBool::new(true),
            &|_| Ok(())
        )
        .err()
        .unwrap()
        .ends_with("cancelled"));
        assert!(compare_relink_directory(
            fixture.catalog(),
            &fixture.album(),
            &fixture.0.join("unavailable"),
            &AtomicBool::new(false),
            &|_| Ok(())
        )
        .err()
        .unwrap()
        .ends_with("unavailable"));
    }
    #[test]
    fn relink_stream_compares_a_100_000_entry_catalog_without_a_second_list() {
        let fixture = Fixture::new();
        let mut catalog = fixture.catalog();
        for id in 0..100_000 {
            catalog
                .entries
                .insert(PathBuf::from(format!("archive/{id}.jpg")), vec![1]);
        }
        let result = compare_relink_directory(
            catalog,
            &fixture.album(),
            &fixture.0,
            &AtomicBool::new(false),
            &|_| Ok(()),
        )
        .unwrap();
        assert_eq!(result.missing, 100_002);
        assert_eq!(result.added, 2);
    }

    #[test]
    fn geocoder_search_by_name_ranks_exact_and_multi_token_matches() {
        let geocoder = ReverseGeocoder::from_records(vec![
            GeoRecord { lat: 35.68, lon: 139.77, name: "Tokyo".into(), admin1: "Tokyo".into(), admin2: "".into(), cc: "JP".into() },
            GeoRecord { lat: 35.01, lon: 135.76, name: "Kyoto".into(), admin1: "Kyoto".into(), admin2: "".into(), cc: "JP".into() },
            GeoRecord { lat: 35.70, lon: 139.80, name: "Tokyo Bay".into(), admin1: "Tokyo".into(), admin2: "".into(), cc: "JP".into() },
            GeoRecord { lat: 48.85, lon: 2.35, name: "Paris".into(), admin1: "Île-de-France".into(), admin2: "".into(), cc: "FR".into() },
            GeoRecord { lat: 33.66, lon: -95.55, name: "Paris".into(), admin1: "Texas".into(), admin2: "".into(), cc: "US".into() },
        ]);
        assert!(geocoder.search_by_name("   ", 5).is_empty());
        let tokyo = geocoder.search_by_name("tokyo", 5);
        assert_eq!(tokyo.len(), 2);
        assert_eq!(tokyo[0].name, "Tokyo");
        assert_eq!(tokyo[1].name, "Tokyo Bay");
        let paris_fr = geocoder.search_by_name("Paris, FR", 5);
        assert_eq!(paris_fr.len(), 1);
        assert_eq!(paris_fr[0].cc, "FR");
        let paris_tx = geocoder.search_by_name("paris texas", 5);
        assert_eq!(paris_tx.len(), 1);
        assert_eq!(paris_tx[0].cc, "US");
    }

    #[test]
    fn geocoder_loads_compact_binary_and_finds_tokyo() {
        let geocoder = ReverseGeocoder::new();
        let hit = geocoder.search((35.6895, 139.6917)).expect("should find Tokyo");
        assert_eq!(hit.record.cc, "JP");
        assert!(!hit.record.name.is_empty());
    }

    #[test]
    fn embedded_raw_thumbnails_use_normal_lane_even_for_high_megapixel_files() {
        let embedded = crate::t_raw_display::RawDisplayOptions::default();
        let rendered = crate::t_raw_display::RawDisplayOptions::rendered_bright();
        // 45MP 60MB Nikon NEF in Embedded mode -> normal lane (`false`).
        assert!(!should_use_heavy_lane(
            3,
            "DSC_0001.NEF",
            60 * 1024 * 1024,
            8256,
            5504,
            embedded
        ));
        // Same NEF in Rendered/Brightened demosaic mode -> heavy lane (`true`).
        assert!(should_use_heavy_lane(
            3,
            "DSC_0001.NEF",
            60 * 1024 * 1024,
            8256,
            5504,
            rendered
        ));
        // Videos always stay on heavy lane.
        assert!(should_use_heavy_lane(
            2,
            "clip.mp4",
            5 * 1024 * 1024,
            1920,
            1080,
            embedded
        ));
    }
}

#[cfg(test)]
mod phase1_rescan_batch_tests {
    use super::*;
    use crate::t_raw_display::RawDisplayOptions;
    use crate::t_sqlite::{AFile, scan_test_support::Catalog};
    use image::{ImageBuffer, ImageFormat, Rgb};
    use std::io::Cursor;

    fn write_tiny_jpeg(path: &Path, rgb: [u8; 3]) {
        let img = ImageBuffer::from_pixel(16, 16, Rgb(rgb));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImageFormat::Jpeg).unwrap();
        fs::write(path, buf.into_inner()).unwrap();
    }

    #[test]
    fn batched_rescan_touches_unchanged_files_and_falls_back_on_edits_and_sidecars() {
        let prev_xmp = crate::metadata::xmp::is_xmp_import_enabled();
        crate::metadata::xmp::set_xmp_import_enabled(true);
        struct RestoreXmp(bool);
        impl Drop for RestoreXmp {
            fn drop(&mut self) {
                crate::metadata::xmp::set_xmp_import_enabled(self.0);
            }
        }
        let _restore = RestoreXmp(prev_xmp);

        let catalog = Catalog::new();
        let library_id = crate::t_config::current_library_id().unwrap();
        let (album, folder) = catalog.album("photos", true);
        let album_id = album.id.unwrap();
        let folder_id = folder.id.unwrap();

        let p_unchanged = Path::new(&folder.path).join("unchanged.jpg");
        let p_modified = Path::new(&folder.path).join("modified.jpg");
        let p_sidecar = Path::new(&folder.path).join("sidecar.jpg");
        let p_relinked = Path::new(&folder.path).join("relinked.jpg");
        let p_brand_new = Path::new(&folder.path).join("brand_new.jpg");

        for p in [&p_unchanged, &p_modified, &p_sidecar, &p_relinked] {
            write_tiny_jpeg(p, [40, 80, 120]);
            let (_, status) =
                AFile::add_to_db(folder_id, p.to_str().unwrap(), 1, 1000).unwrap();
            assert_eq!(status, 1);
            // Populate the XMP import baseline fingerprint (as established after first non-initial rescan).
            let (file, rescan_status) =
                AFile::add_to_db(folder_id, p.to_str().unwrap(), 1, 1500).unwrap();
            assert_eq!(rescan_status, 0);
            let id = file.id.unwrap();
            let mtime = systemtime_to_timestamp(fs::metadata(p).unwrap().modified().ok()).unwrap();
            let conn = crate::t_sqlite::open_conn().unwrap();
            conn.execute(
                "INSERT INTO athumbs(file_id, error_code, thumb_data, thumb_mtime, thumb_size, updated_at)
                 VALUES (?1, 0, x'ffd8ffe0', ?2, 512, 1000)",
                rusqlite::params![id, mtime],
            )
            .unwrap();
            conn.execute("UPDATE afiles SET embeds = x'01020304' WHERE id = ?1", [id])
                .unwrap();
        }

        // 1. Modify `modified.jpg` with different dimensions/bytes so size changes.
        let bigger = ImageBuffer::from_pixel(64, 64, Rgb([200u8, 10, 10]));
        let mut buf = Cursor::new(Vec::new());
        bigger.write_to(&mut buf, ImageFormat::Jpeg).unwrap();
        fs::write(&p_modified, buf.into_inner()).unwrap();

        // 2. Add a new XMP rating sidecar next to `sidecar.jpg` without touching `sidecar.jpg`.
        fs::write(
            Path::new(&folder.path).join("sidecar.jpg.xmp"),
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
               <rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="5"/>
               </rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();

        // 3. Clear `inode` on `relinked.jpg` to simulate post-relink identity backfill.
        {
            let conn = crate::t_sqlite::open_conn().unwrap();
            conn.execute(
                "UPDATE afiles SET inode = NULL WHERE folder_id = ?1 AND name = 'relinked.jpg'",
                [folder_id],
            )
            .unwrap();
        }

        // 4. Create `brand_new.jpg` on disk (not in DB yet).
        write_tiny_jpeg(&p_brand_new, [10, 200, 50]);

        let paths = [
            &p_unchanged,
            &p_modified,
            &p_sidecar,
            &p_relinked,
            &p_brand_new,
        ];
        let lookups: Vec<(i64, String)> = paths
            .iter()
            .map(|p| (folder_id, p.file_name().unwrap().to_str().unwrap().to_string()))
            .collect();
        let rows = {
            let conn = crate::t_sqlite::open_conn().unwrap();
            AFile::fetch_existing_scan_rows(&conn, &lookups).unwrap()
        };
        assert!(rows[0].is_some());
        assert!(rows[1].is_some());
        assert!(rows[2].is_some());
        assert!(rows[3].is_some());
        assert!(rows[4].is_none(), "brand_new.jpg should partition as a new file");

        let mut sidecar_cache = ScanSidecarCache::default();
        let make_item = |p: &Path| {
            let meta = fs::metadata(p).ok();
            let file_size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            PendingScanItem {
                folder_id,
                path_str: p.to_str().unwrap().to_string(),
                parent_path: folder.path.clone(),
                ftype: 1,
                file_size,
                fs_meta: meta,
            }
        };

        // Verify exact fast-path vs fallback classification:
        let _scan = crate::metadata::xmp::sidecar_scan(2000);
        assert!(
            existing_scan_row_is_unchanged(
                &make_item(&p_unchanged),
                rows[0].as_ref().unwrap(),
                &mut sidecar_cache,
            )
            .is_some(),
            "unchanged.jpg must take batched fast-path"
        );
        assert!(
            existing_scan_row_is_unchanged(
                &make_item(&p_modified),
                rows[1].as_ref().unwrap(),
                &mut sidecar_cache,
            )
            .is_none(),
            "modified.jpg must fall back"
        );
        assert!(
            existing_scan_row_is_unchanged(
                &make_item(&p_sidecar),
                rows[2].as_ref().unwrap(),
                &mut sidecar_cache,
            )
            .is_none(),
            "sidecar.jpg with newly added XMP must fall back"
        );
        assert!(
            existing_scan_row_is_unchanged(
                &make_item(&p_relinked),
                rows[3].as_ref().unwrap(),
                &mut sidecar_cache,
            )
            .is_none(),
            "relinked.jpg missing inode must fall back"
        );
        drop(_scan);

        // Execute batched rescan over the 4 existing items:
        let existing_items: Vec<_> = paths[..4]
            .iter()
            .zip(rows.into_iter().take(4))
            .map(|(p, row)| (make_item(p), row))
            .collect();
        let mut folder_cache = HashMap::from([(folder.path.clone(), folder_id)]);
        let mut results = Vec::new();
        rescan_existing_phase1_items(
            existing_items,
            &library_id,
            &album.path,
            album_id,
            512,
            RawDisplayOptions::default(),
            2000,
            0,
            &mut folder_cache,
            &mut sidecar_cache,
            &mut results,
        )
        .unwrap();

        assert_eq!(results.len(), 4);
        // Unchanged file has valid blob thumbnail + embedding -> fully ready with no follow-up task.
        let unchanged_outcome = results[0].1.as_ref().unwrap();
        assert!(unchanged_outcome.processed_immediately);
        assert!(unchanged_outcome.search_ready_immediately);
        assert!(unchanged_outcome.task.is_none());

        let info_unchanged = AFile::fetch(folder_id, p_unchanged.to_str().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(info_unchanged.last_scan_time, Some(2000));

        let info_modified = AFile::fetch(folder_id, p_modified.to_str().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(info_modified.last_scan_time, Some(2000));
        assert_eq!((info_modified.width, info_modified.height), (Some(64), Some(64)));

        let info_sidecar = AFile::fetch(folder_id, p_sidecar.to_str().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(info_sidecar.last_scan_time, Some(2000));
        assert_eq!(info_sidecar.rating, Some(5));

        let info_relinked = AFile::fetch(folder_id, p_relinked.to_str().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(info_relinked.last_scan_time, Some(2000));
        assert!(info_relinked.inode.is_some());
    }

    #[test]
    fn batched_unchanged_rescan_is_faster_than_per_file_rescan() {
        let catalog = Catalog::new();
        let library_id = crate::t_config::current_library_id().unwrap();
        let (album, folder) = catalog.album("bench", true);
        let album_id = album.id.unwrap();
        let folder_id = folder.id.unwrap();

        let count = 192usize;
        let mut paths = Vec::with_capacity(count);
        for i in 0..count {
            let p = Path::new(&folder.path).join(format!("img_{i:04}.jpg"));
            if i == 0 {
                write_tiny_jpeg(&p, [90, 120, 150]);
            } else {
                fs::copy(&paths[0], &p).unwrap();
            }
            let (file, _) = AFile::add_to_db(folder_id, p.to_str().unwrap(), 1, 1000).unwrap();
            let id = file.id.unwrap();
            let mtime = systemtime_to_timestamp(fs::metadata(&p).unwrap().modified().ok()).unwrap();
            let conn = crate::t_sqlite::open_conn().unwrap();
            conn.execute(
                "INSERT INTO athumbs(file_id, error_code, thumb_data, thumb_mtime, thumb_size, updated_at)
                 VALUES (?1, 0, x'ffd8ffe0', ?2, 512, 1000)",
                rusqlite::params![id, mtime],
            )
            .unwrap();
            conn.execute("UPDATE afiles SET embeds = x'01020304' WHERE id = ?1", [id])
                .unwrap();
            paths.push(p);
        }

        // Baseline: legacy per-file `is_file_in_db` + `index_single_file`.
        let mut folder_cache = HashMap::from([(folder.path.clone(), folder_id)]);
        let legacy_start = Instant::now();
        for chunk in paths.chunks(PHASE1_BATCH_SIZE) {
            for p in chunk {
                let path_str = p.to_str().unwrap();
                let _ = AFile::is_file_in_db(folder_id, path_str).unwrap();
                let outcome = index_single_file(
                    &album.path,
                    album_id,
                    path_str,
                    1,
                    512,
                    RawDisplayOptions::default(),
                    2000,
                    0,
                    &mut folder_cache,
                )
                .unwrap();
                assert!(outcome.task.is_none());
            }
        }
        let legacy_elapsed = legacy_start.elapsed();

        // Batched fast-path: `fetch_existing_scan_rows` + `rescan_existing_phase1_items`.
        let mut sidecar_cache = ScanSidecarCache::default();
        let batched_start = Instant::now();
        for chunk in paths.chunks(PHASE1_BATCH_SIZE) {
            let lookups: Vec<(i64, String)> = chunk
                .iter()
                .map(|p| (folder_id, p.file_name().unwrap().to_str().unwrap().to_string()))
                .collect();
            let rows = {
                let conn = crate::t_sqlite::open_conn().unwrap();
                AFile::fetch_existing_scan_rows(&conn, &lookups).unwrap()
            };
            let existing: Vec<_> = chunk
                .iter()
                .zip(rows)
                .map(|(p, row)| {
                    let meta = fs::metadata(p).ok();
                    let file_size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                    (
                        PendingScanItem {
                            folder_id,
                            path_str: p.to_str().unwrap().to_string(),
                            parent_path: folder.path.clone(),
                            ftype: 1,
                            file_size,
                            fs_meta: meta,
                        },
                        row,
                    )
                })
                .collect();
            let mut results = Vec::with_capacity(chunk.len());
            rescan_existing_phase1_items(
                existing,
                &library_id,
                &album.path,
                album_id,
                512,
                RawDisplayOptions::default(),
                3000,
                0,
                &mut folder_cache,
                &mut sidecar_cache,
                &mut results,
            )
            .unwrap();
            assert_eq!(results.len(), chunk.len());
            assert!(results.iter().all(|(_, o)| o.as_ref().unwrap().task.is_none()));
        }
        let batched_elapsed = batched_start.elapsed();

        eprintln!(
            "Phase 1 unchanged rescan ({count} files): legacy={legacy_elapsed:?}, batched={batched_elapsed:?} ({:.1}x faster)",
            legacy_elapsed.as_secs_f64() / batched_elapsed.as_secs_f64().max(1e-9)
        );
        for p in &paths {
            let info = AFile::fetch(folder_id, p.to_str().unwrap()).unwrap().unwrap();
            assert_eq!(info.last_scan_time, Some(3000));
        }
    }

    #[test]
    fn folder_fast_skip_eligibility_and_batch_touch_by_folder() {
        let catalog = Catalog::new();
        let (album, root_folder) = catalog.album("fast_skip", true);
        let album_id = album.id.unwrap();
        let root_id = root_folder.id.unwrap();

        let sub_dir = Path::new(&root_folder.path).join("sub");
        fs::create_dir_all(&sub_dir).unwrap();
        let sub_folder = AFolder::add_to_db(album_id, sub_dir.to_str().unwrap()).unwrap();
        let sub_id = sub_folder.id.unwrap();

        let p_clean = Path::new(&root_folder.path).join("clean.jpg");
        let p_dirty = sub_dir.join("dirty.jpg");
        write_tiny_jpeg(&p_clean, [10, 20, 30]);
        write_tiny_jpeg(&p_dirty, [40, 50, 60]);

        let (f_clean, _) = AFile::add_to_db(root_id, p_clean.to_str().unwrap(), 1, 1000).unwrap();
        let (f_dirty, _) = AFile::add_to_db(sub_id, p_dirty.to_str().unwrap(), 1, 1000).unwrap();
        let clean_id = f_clean.id.unwrap();

        let mut conn = crate::t_sqlite::open_conn().unwrap();
        // Set valid modified_at on both folders, and complete thumb only on root_folder
        // (intentionally leaving `embeds` NULL to verify async embeddings do not block fast-skip).
        let clean_mtime = f_clean.modified_at.unwrap_or(1700000000);
        conn.execute("UPDATE afolders SET modified_at = 1700000000 WHERE album_id = ?1", [album_id]).unwrap();
        conn.execute(
            "INSERT INTO athumbs(file_id, error_code, thumb_data, thumb_mtime, thumb_size, updated_at)
             VALUES (?1, 0, x'ffd8ffe0', ?2, 512, 1000)",
            rusqlite::params![clean_id, clean_mtime],
        ).unwrap();

        let sig = compute_album_fast_skip_signature(&album, 512, RawDisplayOptions::default(), false);
        // Without a matching album or per-folder signature, neither folder may fast-skip.
        let map_unsig = crate::t_sqlite::FolderFastSkipInfo::fetch_for_album(&conn, album_id, 512, sig, false).unwrap();
        assert!(!map_unsig.get(&root_folder.path).unwrap().is_clean);

        // Saving per-folder fast-skip sig enables resumable fast-skip on root_folder even
        // when `album_sig_matches == false` and even while `embeds IS NULL`.
        FolderScanState::save_folder_fast_skip_sigs(&mut conn, &[root_id, sub_id], sig).unwrap();
        let map = crate::t_sqlite::FolderFastSkipInfo::fetch_for_album(&conn, album_id, 512, sig, false).unwrap();
        let root_info = map.get(&root_folder.path).unwrap();
        let sub_info = map.get(sub_dir.to_str().unwrap()).unwrap();
        assert!(root_info.is_clean, "clean folder with per-folder sig must fast-skip even when embeds is NULL");
        assert_eq!(root_info.file_count, 1);
        assert_eq!(root_info.image_count, 1);
        assert_eq!(root_info.embedded_count, 0);
        assert!(!sub_info.is_clean, "folder with missing thumb must not fast-skip");

        // Changing signature invalidates per-folder fast-skip.
        let map_wrong_sig = crate::t_sqlite::FolderFastSkipInfo::fetch_for_album(&conn, album_id, 512, sig ^ 1, false).unwrap();
        assert!(!map_wrong_sig.get(&root_folder.path).unwrap().is_clean);

        // Changing thumbnail_size invalidates eligibility even when album_sig_matches is true.
        let map_256 = crate::t_sqlite::FolderFastSkipInfo::fetch_for_album(&conn, album_id, 256, sig, true).unwrap();
        assert!(!map_256.get(&root_folder.path).unwrap().is_clean);

        // Stale or NULL thumb_mtime (e.g. after mark_stale_on or aborted regen) invalidates fast-skip.
        conn.execute("UPDATE athumbs SET thumb_mtime = NULL WHERE file_id = ?1", [clean_id]).unwrap();
        let map_null_mtime = crate::t_sqlite::FolderFastSkipInfo::fetch_for_album(&conn, album_id, 512, sig, true).unwrap();
        assert!(!map_null_mtime.get(&root_folder.path).unwrap().is_clean);
        conn.execute("UPDATE athumbs SET thumb_mtime = ?2 WHERE file_id = ?1", rusqlite::params![clean_id, clean_mtime - 10]).unwrap();
        let map_old_mtime = crate::t_sqlite::FolderFastSkipInfo::fetch_for_album(&conn, album_id, 512, sig, true).unwrap();
        assert!(!map_old_mtime.get(&root_folder.path).unwrap().is_clean);
        conn.execute("UPDATE athumbs SET thumb_mtime = ?2 WHERE file_id = ?1", rusqlite::params![clean_id, clean_mtime]).unwrap();

        // Album-level signature persistence & mismatch check.
        assert!(!FolderScanState::album_fast_skip_sig_matches(&conn, album_id, &album.path, sig).unwrap());
        FolderScanState::save_album_fast_skip_sig(&conn, album_id, &album.path, sig).unwrap();
        assert!(FolderScanState::album_fast_skip_sig_matches(&conn, album_id, &album.path, sig).unwrap());
        assert!(!FolderScanState::album_fast_skip_sig_matches(&conn, album_id, &album.path, sig ^ 1).unwrap());

        // Batch touch by folder_id updates only the skipped folder.
        AFile::batch_touch_last_scan_time_by_folders(&conn, &[root_id], 5000).unwrap();
        assert_eq!(
            AFile::fetch(root_id, p_clean.to_str().unwrap()).unwrap().unwrap().last_scan_time,
            Some(5000)
        );
        assert_eq!(
            AFile::fetch(sub_id, p_dirty.to_str().unwrap()).unwrap().unwrap().last_scan_time,
            Some(1000)
        );
        let _ = f_dirty;
    }

    #[test]
    fn scan_sidecar_cache_resolves_xmp_and_takeout_json_once_per_directory() {
        let dir = std::env::temp_dir().join(format!("lap-sidecar-cache-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let photo = dir.join("IMG_0001.JPG");
        let xmp = dir.join("IMG_0001.xmp");
        let takeout = dir.join("IMG_0001.JPG.supplemental-metadata.json");
        let plain = dir.join("IMG_0002.JPG");
        fs::write(&photo, b"jpg").unwrap();
        fs::write(&xmp, b"<x:xmpmeta/>").unwrap();
        fs::write(&takeout, b"{}").unwrap();
        fs::write(&plain, b"jpg").unwrap();

        let dir_str = dir.to_string_lossy().to_string();
        let mut cache = ScanSidecarCache::default();
        let found_xmp = cache.find_xmp(&dir_str, &photo).unwrap();
        assert_eq!(found_xmp.0, xmp);
        assert!(found_xmp.1.is_some());
        assert!(cache.find_xmp(&dir_str, &plain).is_none());
        assert!(cache.has_takeout_json(&dir_str, &photo));
        assert!(!cache.has_takeout_json(&dir_str, &plain));
        assert_eq!(cache.dirs.len(), 1);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn file_info_from_metadata_and_file_matches_new() {
        let dir = std::env::temp_dir().join(format!("lap-fileinfo-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sample.jpg");
        fs::write(&path, b"sample-bytes-12345").unwrap();
        let path_str = path.to_string_lossy().to_string();

        let baseline = FileInfo::new(&path_str).unwrap();
        let meta = fs::metadata(&path).unwrap();
        let file = fs::File::open(&path).unwrap();
        let from_open = FileInfo::from_metadata_and_file(&path_str, &meta, Some(&file));
        let from_meta = FileInfo::from_metadata_and_file(&path_str, &meta, None);

        for candidate in [&from_open, &from_meta] {
            assert_eq!(candidate.file_name, baseline.file_name);
            assert_eq!(candidate.file_type, baseline.file_type);
            assert_eq!(candidate.file_size, baseline.file_size);
            assert_eq!(candidate.modified, baseline.modified);
            assert_eq!(candidate.inode, baseline.inode);
        }

        drop(file);
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod streaming_album_discovery_tests {
    use super::*;

    #[test]
    fn progress_snapshot_handles_streaming_seeded_growth_shrink_and_out_of_order_exclusions() {
        // Brand-new album (seeded = 0): stays in "discovering" even when discovered == total
        // until finish_discovery() is called.
        let mut s = ProgressSnapshot::default();
        assert_eq!(s.phase(), "discovering");
        s.add_observed(10, 8, 12, 1200);
        s.discovered = 10;
        s.processed = 4;
        assert_eq!(s.total, 10);
        assert_eq!(s.search_total, 8);
        assert_eq!(s.scan_total, 12);
        assert_eq!(s.scan_total_size, 1200);
        assert_eq!(s.phase(), "discovering");

        // Consumer may record an exclusion before producer flushes its next batch.
        s.record_excluded(1, 200);
        s.add_observed(2, 2, 2, 400);
        assert_eq!(s.total, 11);
        assert_eq!(s.search_total, 9);
        assert_eq!(s.scan_total, 13);
        assert_eq!(s.scan_total_size, 1400);

        s.discovered = 11;
        s.finish_discovery();
        assert_eq!(s.phase(), "preparing_previews");
        s.processed = 11;
        assert_eq!(s.phase(), "complete");

        // Seeded fast-skip rescan with fewer files on disk (deleted files):
        // total stays at seeded estimate during walk, then snaps down on finish_discovery().
        let mut r = ProgressSnapshot {
            total: 100,
            search_total: 90,
            scan_total: 105,
            scan_total_size: 50_000,
            seeded_total: 100,
            seeded_search_total: 90,
            seeded_scan_total: 105,
            seeded_scan_total_size: 50_000,
            ..Default::default()
        };
        r.add_observed(80, 75, 82, 40_000);
        assert_eq!(r.total, 100);
        assert_eq!(r.phase(), "discovering");
        r.discovered = 80;
        r.processed = 80;
        r.finish_discovery();
        assert_eq!(r.total, 80);
        assert_eq!(r.search_total, 75);
        assert_eq!(r.scan_total, 82);
        assert_eq!(r.scan_total_size, 40_000);
        assert_eq!(r.phase(), "complete");

        // Seeded fast-skip rescan with newly added files grows total dynamically during walk.
        let mut g = ProgressSnapshot {
            total: 50,
            seeded_total: 50,
            ..Default::default()
        };
        g.add_observed(65, 65, 65, 6500);
        assert_eq!(g.total, 65);
        assert_eq!(g.phase(), "discovering");
    }

    #[test]
    fn streaming_walk_producer_matches_precount_and_respects_filters_and_fast_skip() {
        let root = std::env::temp_dir().join(format!(
            "lap-stream-walk-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(root.join("keep/nested")).unwrap();
        fs::create_dir_all(root.join("Excluded/sub")).unwrap();
        fs::write(root.join("a.jpg"), vec![1u8; 100]).unwrap();
        fs::write(root.join("a.jpg.xmp"), vec![2u8; 50]).unwrap();
        fs::write(root.join("a.aae"), vec![3u8; 40]).unwrap();
        fs::write(root.join("notes.txt"), vec![4u8; 30]).unwrap();
        fs::write(root.join("keep/b.nef"), vec![5u8; 200]).unwrap();
        fs::write(root.join("keep/c.mp4"), vec![6u8; 300]).unwrap();
        fs::write(root.join("keep/nested/d.jpg"), vec![7u8; 150]).unwrap();
        fs::write(root.join("Excluded/sub/skip.jpg"), vec![8u8; 999]).unwrap();

        let root_str = root.to_string_lossy().to_string();
        let excluded = vec!["Excluded".to_string()];
        // file_types = 5 (images 1 | raw 4; videos excluded)
        let pre = count_folder_files_filtered(&root_str, 5, &excluded, 0);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        let totals = Arc::new(Mutex::new((0u64, 0u64, 0u64, 0u64)));
        let totals_cb = Arc::clone(&totals);
        let mut stream = spawn_album_walk_producer(
            root_str.clone(),
            5,
            excluded.clone(),
            Arc::new(HashMap::new()),
            || false,
            move |m, s, sc, sz| {
                let mut t = totals_cb.lock().unwrap();
                t.0 += m;
                t.1 += s;
                t.2 += sc;
                t.3 += sz;
            },
        )
        .unwrap();

        let (dirs, media, skipped, done) = rt.block_on(async {
            let mut dirs = 0usize;
            let mut media = Vec::new();
            let mut skipped = 0usize;
            let mut done = false;
            while let Some(ev) = stream.recv().await {
                match ev {
                    WalkStreamEvent::Dir { .. } => dirs += 1,
                    WalkStreamEvent::MediaFile { path_str, .. } => media.push(path_str),
                    WalkStreamEvent::SkippedFile { .. } => skipped += 1,
                    WalkStreamEvent::Done => {
                        done = true;
                        break;
                    }
                    WalkStreamEvent::Error(e) => panic!("unexpected walk error: {e}"),
                }
            }
            (dirs, media, skipped, done)
        });
        stream.stop_and_join();

        assert!(done);
        assert_eq!(dirs, 3); // root, keep, keep/nested
        assert_eq!(media.len(), 3); // a.jpg, keep/b.nef, keep/nested/d.jpg
        assert_eq!(skipped, 1); // notes.txt (a.jpg.xmp and a.aae ignored)
        let (obs_media, obs_search, obs_scan, obs_size) = *totals.lock().unwrap();
        assert_eq!(obs_media, pre.1 + pre.3);
        assert_eq!(obs_search, pre.1);
        assert_eq!(obs_scan, pre.5);
        assert_eq!(obs_size, pre.6);

        // Now mark `keep` as fast-skipped (matching mtime), while `keep/nested` is NOT
        // in fast_skip_map: direct files in `keep` are skipped, but `keep/nested/d.jpg`
        // must still be streamed.
        let keep_path = root.join("keep");
        let keep_str = keep_path.to_string_lossy().to_string();
        let keep_mtime = folder_sync_timestamp(&fs::metadata(&keep_path).unwrap());
        let mut fast_skip = HashMap::new();
        fast_skip.insert(
            keep_str.clone(),
            crate::t_sqlite::FolderFastSkipInfo {
                folder_id: 42,
                modified_at: keep_mtime,
                inode: None,
                file_count: 1,
                image_count: 0,
                video_count: 0,
                raw_count: 1,
                embedded_count: 1,
                total_size: 200,
                skipped_count: 0,
                skipped_size: 0,
                is_clean: true,
            },
        );
        let mut stream2 = spawn_album_walk_producer(
            root_str,
            5,
            excluded,
            Arc::new(fast_skip),
            || false,
            |_, _, _, _| {},
        )
        .unwrap();
        let (fast_dirs, streamed_media) = rt.block_on(async {
            let mut fast_dirs = Vec::new();
            let mut streamed_media = Vec::new();
            while let Some(ev) = stream2.recv().await {
                match ev {
                    WalkStreamEvent::Dir {
                        path,
                        fast_skipped: true,
                        ..
                    } => fast_dirs.push(path),
                    WalkStreamEvent::MediaFile { path_str, .. } => streamed_media.push(path_str),
                    WalkStreamEvent::Done => break,
                    _ => {}
                }
            }
            (fast_dirs, streamed_media)
        });
        stream2.stop_and_join();
        assert_eq!(fast_dirs, vec![keep_str]);
        assert_eq!(streamed_media.len(), 2); // a.jpg and keep/nested/d.jpg (not keep/b.nef)

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn streaming_walk_producer_stops_cleanly_when_cancelled_or_dropped() {
        let root = std::env::temp_dir().join(format!(
            "lap-stream-cancel-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).unwrap();
        for i in 0..200 {
            fs::write(root.join(format!("img_{i:03}.jpg")), b"data").unwrap();
        }
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancelled_cb = Arc::clone(&cancelled);
        let mut stream = spawn_album_walk_producer(
            root.to_string_lossy().to_string(),
            7,
            vec![],
            Arc::new(HashMap::new()),
            move || cancelled_cb.load(std::sync::atomic::Ordering::Relaxed),
            |_, _, _, _| {},
        )
        .unwrap();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let first = stream.recv().await;
            assert!(first.is_some());
            cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        // Dropping without draining must unblock and join immediately.
        drop(stream);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn scan_sidecar_cache_and_takeout_handle_non_ascii_filenames() {
        let root = std::env::temp_dir().join(format!(
            "lap-utf8-sidecar-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).unwrap();
        // Multi-byte UTF-8 names where `len - 4` or `len - 5` is not a char boundary
        // (e.g. "照片.jpg" is 10 bytes, index 5 is inside '片'; "Café.jpg" is 9 bytes, index 4 is inside 'é').
        let zh_jpg = root.join("照片.jpg");
        let fr_jpg = root.join("Café.jpg");
        let zh_xmp = root.join("照片.jpg.xmp");
        let zh_json = root.join("照片.jpg.supplemental-metadata.json");
        let short_utf8 = root.join("IMG_照片");
        fs::write(&zh_jpg, b"jpg").unwrap();
        fs::write(&fr_jpg, b"jpg").unwrap();
        fs::write(&zh_xmp, b"<x:xmpmeta/>").unwrap();
        fs::write(&zh_json, b"{}").unwrap();
        fs::write(&short_utf8, b"raw").unwrap();

        let dir_str = root.to_str().unwrap();
        let mut cache = ScanSidecarCache::default();
        let found_xmp = cache.find_xmp(dir_str, &zh_jpg);
        assert_eq!(found_xmp.map(|(p, _)| p), Some(zh_xmp));
        assert!(cache.find_xmp(dir_str, &fr_jpg).is_none());
        assert!(cache.has_takeout_json(dir_str, &zh_jpg));
        assert!(!cache.has_takeout_json(dir_str, &fr_jpg));
        assert_eq!(
            crate::metadata::google_takeout::find_google_takeout_json(&zh_jpg),
            Some(zh_json)
        );
        assert!(crate::metadata::google_takeout::find_google_takeout_json(&fr_jpg).is_none());

        fs::remove_dir_all(root).unwrap();
    }
}
