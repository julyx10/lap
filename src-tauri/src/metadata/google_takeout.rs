//! Read-only Google Photos Takeout JSON sidecar parser, matcher, and fill-missing importer.
use rusqlite::{Connection, params};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

static GOOGLE_TAKEOUT_IMPORT_ENABLED: AtomicBool = AtomicBool::new(false);

pub(crate) fn is_google_takeout_import_enabled() -> bool {
    GOOGLE_TAKEOUT_IMPORT_ENABLED.load(Ordering::Relaxed)
}

pub(crate) fn set_google_takeout_import_enabled(enabled: bool) {
    GOOGLE_TAKEOUT_IMPORT_ENABLED.store(enabled, Ordering::Relaxed);
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct GoogleTakeoutMetadata {
    pub taken_date: Option<i64>,
    pub gps: Option<(f64, f64, Option<f64>)>,
    pub description: Option<String>,
    pub favorited: bool,
}

impl GoogleTakeoutMetadata {
    pub(crate) fn is_empty(&self) -> bool {
        self.taken_date.is_none()
            && self.gps.is_none()
            && self.description.is_none()
            && !self.favorited
    }
}

fn parse_timestamp(obj: Option<&Value>) -> Option<i64> {
    let ts_val = obj?.get("timestamp")?;
    let ts = match ts_val {
        Value::String(s) => s.trim().parse::<i64>().ok()?,
        Value::Number(n) => n.as_i64()?,
        _ => return None,
    };
    (ts > 0).then_some(ts)
}

fn parse_geo_object(obj: Option<&Value>) -> Option<(f64, f64, Option<f64>)> {
    let obj = obj?;
    let lat = obj.get("latitude")?.as_f64()?;
    let lon = obj.get("longitude")?.as_f64()?;
    if !lat.is_finite()
        || !lon.is_finite()
        || (lat == 0.0 && lon == 0.0)
        || !(-90.0..=90.0).contains(&lat)
        || !(-180.0..=180.0).contains(&lon)
    {
        return None;
    }
    let alt = obj
        .get("altitude")
        .and_then(|v| v.as_f64())
        .filter(|a| a.is_finite() && *a != 0.0);
    Some((lat, lon, alt))
}

fn parse_bool_flag(val: Option<&Value>) -> bool {
    match val {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// Parse a Google Photos Takeout supplemental metadata JSON document.
/// Uses `photoTakenTime` (never `creationTime`), prefers `geoData` over `geoDataExif`
/// (dropping `0.0, 0.0` placeholders), and extracts `description` and `favorited`.
pub(crate) fn parse_google_takeout_json(content: &str) -> Result<GoogleTakeoutMetadata, String> {
    let root: Value =
        serde_json::from_str(content).map_err(|e| format!("Invalid Google Takeout JSON: {e}"))?;
    if !root.is_object() {
        return Err("Google Takeout JSON root is not an object".to_string());
    }

    let taken_date = parse_timestamp(root.get("photoTakenTime"));
    let gps = parse_geo_object(root.get("geoData"))
        .or_else(|| parse_geo_object(root.get("geoDataExif")));
    let description = root
        .get("description")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let favorited = parse_bool_flag(root.get("favorited"));

    Ok(GoogleTakeoutMetadata {
        taken_date,
        gps,
        description,
        favorited,
    })
}

const SUPPLEMENTAL_SUFFIX: &str = ".supplemental-metadata";
const TAKEOUT_MAX_STEM_CHARS: usize = 46;

fn split_duplicate_counter(stem: &str) -> Option<(&str, &str)> {
    // Matches trailing "(1)" or " (1)" on a filename stem.
    let trimmed = stem.trim_end();
    if !trimmed.ends_with(')') {
        return None;
    }
    let open = trimmed.rfind('(')?;
    let digits = &trimmed[open + 1..trimmed.len() - 1];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let base = trimmed[..open].trim_end();
    if base.is_empty() {
        return None;
    }
    Some((base, &trimmed[open..]))
}

fn candidate_json_names_for_file(file_name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |name: String| {
        if !out.contains(&name) {
            out.push(name);
        }
    };

    // 1. Standard newer format: <file_name>.supplemental-metadata.json
    push(format!("{file_name}{SUPPLEMENTAL_SUFFIX}.json"));

    // 2. Truncated suffix / 46-char Takeout limit
    let combined = format!("{file_name}{SUPPLEMENTAL_SUFFIX}");
    if combined.chars().count() > TAKEOUT_MAX_STEM_CHARS {
        let truncated: String = combined.chars().take(TAKEOUT_MAX_STEM_CHARS).collect();
        push(format!("{truncated}.json"));
    }

    // 3. Legacy format: <file_name>.json
    push(format!("{file_name}.json"));

    // 4. Duplicate counter moved after extension:
    //    IMG_1234(1).JPG -> IMG_1234.JPG.supplemental-metadata(1).json / ... (1).json / IMG_1234.JPG(1).json
    if let Some(dot) = file_name.rfind('.') {
        let (stem, ext) = (&file_name[..dot], &file_name[dot..]);
        if let Some((base_stem, counter)) = split_duplicate_counter(stem) {
            let base_file = format!("{base_stem}{ext}");
            push(format!("{base_file}{SUPPLEMENTAL_SUFFIX}{counter}.json"));
            push(format!("{base_file}{SUPPLEMENTAL_SUFFIX} {counter}.json"));
            push(format!("{base_file}{counter}.json"));
        }

        // 5. Edited copy fallback: IMG_1234-edited.JPG -> IMG_1234.JPG...
        if let Some(orig_stem) = stem
            .strip_suffix("-edited")
            .or_else(|| stem.strip_suffix("-EDITED"))
        {
            let orig_file = format!("{orig_stem}{ext}");
            push(format!("{orig_file}{SUPPLEMENTAL_SUFFIX}.json"));
            push(format!("{orig_file}.json"));
        }

        // 6. Stem-only legacy fallback: <stem>.json
        push(format!("{stem}.json"));
    }

    out
}

/// Match a Google Takeout JSON sidecar against a pre-scanned set of `.json`
/// filenames in `parent`, avoiding repeated `std::fs::read_dir` calls per file.
pub(crate) fn find_google_takeout_json_in_set(
    parent: &Path,
    file_name: &str,
    json_files: &HashSet<String>,
) -> Option<PathBuf> {
    if json_files.is_empty() {
        return None;
    }

    for candidate in candidate_json_names_for_file(file_name) {
        if json_files.contains(&candidate) {
            return Some(parent.join(candidate));
        }
    }

    // Also match `<file_name>.supplemental-metadata (N).json` when the media file itself
    // doesn't carry `(N)` (e.g. sample `IMG_1234.JPG.supplemental-metadata (1).json`).
    let prefix = format!("{file_name}{SUPPLEMENTAL_SUFFIX}");
    let mut matching: Vec<&String> = json_files
        .iter()
        .filter(|name| name.starts_with(&prefix) && name.ends_with(".json"))
        .collect();
    matching.sort();
    if let Some(found) = matching.first() {
        return Some(parent.join(found));
    }

    None
}

/// Find the matching Google Takeout JSON sidecar for a media file, if one exists.
pub(crate) fn find_google_takeout_json(media_path: &Path) -> Option<PathBuf> {
    let parent = media_path.parent()?;
    let file_name = media_path.file_name()?.to_str()?;

    // Collect only `.json` entries in the directory once so non-Takeout folders skip immediately.
    let mut json_files: HashSet<String> = HashSet::new();
    let entries = std::fs::read_dir(parent).ok()?;
    for entry in entries.flatten() {
        if let Some(name) = entry.file_name().to_str() {
            let bytes = name.as_bytes();
            if bytes.len() > 5 && bytes[bytes.len() - 5..].eq_ignore_ascii_case(b".json") {
                json_files.insert(name.to_string());
            }
        }
    }
    find_google_takeout_json_in_set(parent, file_name, &json_files)
}

/// Import Google Takeout JSON sidecar metadata for a scanned file in fill-missing mode.
/// Never overwrites existing capture date, GPS, or comments; only promotes `is_favorite` to 1.
pub(crate) fn import_for_file(
    file_id: i64,
    file_path: &str,
    conn: &Connection,
) -> Result<bool, String> {
    if !is_google_takeout_import_enabled() {
        return Ok(false);
    }
    let Some(json_path) = find_google_takeout_json(Path::new(file_path)) else {
        return Ok(false);
    };
    let content = std::fs::read_to_string(&json_path)
        .map_err(|e| format!("Failed to read {}: {e}", json_path.display()))?;
    let meta = parse_google_takeout_json(&content)?;
    if meta.is_empty() {
        return Ok(false);
    }

    apply_fill_missing(file_id, &meta, conn)
}

pub(crate) fn apply_fill_missing(
    file_id: i64,
    meta: &GoogleTakeoutMetadata,
    conn: &Connection,
) -> Result<bool, String> {
    let (db_taken, db_lat, db_lon, db_comments, db_favorite): (
        Option<i64>,
        Option<f64>,
        Option<f64>,
        Option<String>,
        bool,
    ) = conn
        .query_row(
            "SELECT taken_date, gps_latitude, gps_longitude, comments, COALESCE(is_favorite, 0)
             FROM afiles WHERE id = ?1",
            [file_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .map_err(|e| e.to_string())?;

    let fill_taken = meta
        .taken_date
        .filter(|_| db_taken.unwrap_or(0) <= 0);
    let fill_gps = meta
        .gps
        .filter(|_| db_lat.is_none() || db_lon.is_none());
    let fill_comments = meta
        .description
        .as_deref()
        .filter(|_| db_comments.as_deref().map(str::trim).unwrap_or("").is_empty());
    let fill_favorite = meta.favorited && !db_favorite;

    if fill_taken.is_none() && fill_gps.is_none() && fill_comments.is_none() && !fill_favorite {
        return Ok(false);
    }

    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let has_sync_control = tx
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='axmp_sync_control'",
            [],
            |_| Ok(()),
        )
        .is_ok();
    if has_sync_control {
        tx.execute("UPDATE axmp_sync_control SET paused = paused + 1", [])
            .map_err(|e| e.to_string())?;
    }

    if let Some(taken) = fill_taken {
        tx.execute(
            "UPDATE afiles SET taken_date = ?1 WHERE id = ?2",
            params![taken, file_id],
        )
        .map_err(|e| e.to_string())?;
    }

    if let Some((lat, lon, alt)) = fill_gps {
        let (geo_name, geo_admin1, geo_admin2, geo_cc) =
            crate::t_sqlite::AFile::geocode(Some(lat), Some(lon));
        tx.execute(
            "UPDATE afiles SET gps_latitude = ?1, gps_longitude = ?2, gps_altitude = ?3,
                geo_name = ?4, geo_admin1 = ?5, geo_admin2 = ?6, geo_cc = ?7
             WHERE id = ?8",
            params![
                lat,
                lon,
                alt,
                geo_name,
                geo_admin1,
                geo_admin2,
                geo_cc,
                file_id,
            ],
        )
        .map_err(|e| e.to_string())?;
    }

    if let Some(comments) = fill_comments {
        tx.execute(
            "UPDATE afiles SET comments = ?1 WHERE id = ?2",
            params![comments, file_id],
        )
        .map_err(|e| e.to_string())?;
    }

    if fill_favorite {
        tx.execute(
            "UPDATE afiles SET is_favorite = 1 WHERE id = ?1",
            [file_id],
        )
        .map_err(|e| e.to_string())?;
    }

    if has_sync_control {
        tx.execute("UPDATE axmp_sync_control SET paused = paused - 1", [])
            .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn parses_sample_takeout_json_fields() {
        let sample = r#"{
            "title": "IMG_1234.JPG",
            "description": "Selfie taken on Oct 29.",
            "creationTime": { "timestamp": "1793297161" },
            "photoTakenTime": { "timestamp": "1793297104" },
            "geoData": {
                "latitude": 38.701,
                "longitude": -76.0123,
                "altitude": 8.173
            },
            "favorited": true
        }"#;
        let meta = parse_google_takeout_json(sample).unwrap();
        assert_eq!(meta.taken_date, Some(1793297104));
        assert_eq!(meta.gps, Some((38.701, -76.0123, Some(8.173))));
        assert_eq!(meta.description.as_deref(), Some("Selfie taken on Oct 29."));
        assert!(meta.favorited);
    }

    #[test]
    fn drops_zero_geo_and_falls_back_to_geo_data_exif_and_string_favorited() {
        let sample = r#"{
            "photoTakenTime": { "timestamp": "1700000000" },
            "geoData": { "latitude": 0.0, "longitude": 0.0, "altitude": 0.0 },
            "geoDataExif": { "latitude": 31.3246, "longitude": 120.6293, "altitude": 0.0 },
            "description": "   ",
            "favorited": "true"
        }"#;
        let meta = parse_google_takeout_json(sample).unwrap();
        assert_eq!(meta.taken_date, Some(1700000000));
        assert_eq!(meta.gps, Some((31.3246, 120.6293, None)));
        assert_eq!(meta.description, None);
        assert!(meta.favorited);
    }

    #[test]
    fn matches_supplemental_duplicate_and_edited_json_names() {
        let dir = std::env::temp_dir().join(format!("lap_takeout_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let photo = dir.join("IMG_1234.JPG");
        let sidecar = dir.join("IMG_1234.JPG.supplemental-metadata (1).json");
        fs::write(&photo, b"jpg").unwrap();
        fs::write(&sidecar, b"{}").unwrap();
        assert_eq!(find_google_takeout_json(&photo), Some(sidecar.clone()));

        let edited = dir.join("IMG_5678-edited.JPG");
        let edited_sidecar = dir.join("IMG_5678.JPG.supplemental-metadata.json");
        fs::write(&edited, b"jpg").unwrap();
        fs::write(&edited_sidecar, b"{}").unwrap();
        assert_eq!(find_google_takeout_json(&edited), Some(edited_sidecar));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fill_missing_populates_empty_fields_and_preserves_existing_values() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afiles (
                id INTEGER PRIMARY KEY,
                taken_date INTEGER,
                gps_latitude REAL,
                gps_longitude REAL,
                gps_altitude REAL,
                geo_name TEXT,
                geo_admin1 TEXT,
                geo_admin2 TEXT,
                geo_cc TEXT,
                comments TEXT,
                is_favorite INTEGER DEFAULT 0
            );
            INSERT INTO afiles (id, taken_date, comments, is_favorite) VALUES (1, 0, NULL, 0);
            INSERT INTO afiles (id, taken_date, gps_latitude, gps_longitude, comments, is_favorite)
                VALUES (2, 1600000000, 10.0, 20.0, 'existing note', 0);",
        )
        .unwrap();

        let meta = parse_google_takeout_json(
            r#"{
                "title": "IMG_1234.JPG",
                "description": "Selfie taken on Oct 29.",
                "creationTime": { "timestamp": "1793297161" },
                "photoTakenTime": { "timestamp": "1793297104" },
                "geoData": {
                    "latitude": 38.701,
                    "longitude": -76.0123,
                    "altitude": 8.173
                },
                "favorited": false
            }"#,
        )
        .unwrap();

        // File 1 has missing fields -> all filled from sample JSON
        assert!(apply_fill_missing(1, &meta, &conn).unwrap());
        let (taken, lat, lon, alt, comments, fav): (
            i64,
            Option<f64>,
            Option<f64>,
            Option<f64>,
            Option<String>,
            i64,
        ) = conn
            .query_row(
                "SELECT taken_date, gps_latitude, gps_longitude, gps_altitude, comments, is_favorite FROM afiles WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .unwrap();
        assert_eq!(taken, 1793297104);
        assert_eq!(lat, Some(38.701));
        assert_eq!(lon, Some(-76.0123));
        assert_eq!(alt, Some(8.173));
        assert_eq!(comments.as_deref(), Some("Selfie taken on Oct 29."));
        assert_eq!(fav, 0);

        // File 2 already has taken_date, GPS, comments -> untouched (returns false)
        assert!(!apply_fill_missing(2, &meta, &conn).unwrap());
    }
}
