/**
 * SQLite database operations.
 * project: Lap
 * author:  julyx10
 * date:    2024-08-08
 */
use crate::t_ai;
use crate::t_ai_png;
use crate::t_config;
use crate::t_common;
use crate::t_image;
use crate::t_lens;
use crate::t_libraw;
use crate::t_storage;
use crate::t_utils;
use crate::t_video;
use crate::t_raw_display::RawDisplayOptions;
use crate::metadata::schema::CaptureField;

use base64::{Engine, engine::general_purpose};
use chrono::{Datelike, TimeZone};
use exif::{In, Tag, Value};
use image::{GenericImageView, ImageFormat};
use rusqlite::{Connection, OptionalExtension, Result, ToSql, params, params_from_iter};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::Cursor;
use std::ops::{Deref, DerefMut};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{Emitter, State};
use tokio::sync::Semaphore;
use walkdir::WalkDir;

static THUMB_GENERATION_LOCKS: OnceLock<ThumbGenerationLocks> = OnceLock::new();
static THUMB_BACKGROUND_TASKS: OnceLock<Mutex<HashMap<String, Option<u64>>>> = OnceLock::new();
static CURRENT_THUMB_VIEW: AtomicU64 = AtomicU64::new(0);
static THUMB_BACKGROUND_GENERATION_PERMITS: OnceLock<Arc<Semaphore>> = OnceLock::new();
const MAX_BACKGROUND_THUMB_GENERATIONS: usize = 4;

/// Per-database monotonic catalog generation incremented by SQLite's `update_hook`
/// whenever catalog tables change (ignoring thumbnail cache, XMP queue, and embedding writes).
static CATALOG_QUERY_CACHE_GENS: OnceLock<Mutex<HashMap<String, Arc<AtomicU64>>>> = OnceLock::new();
const QUERY_PAGE_CACHE_CAPACITY: usize = 4;

fn catalog_write_gen_for_path(db_path: &str) -> Arc<AtomicU64> {
    let map = CATALOG_QUERY_CACHE_GENS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap();
    guard
        .entry(db_path.to_string())
        .or_insert_with(|| Arc::new(AtomicU64::new(1)))
        .clone()
}

thread_local! {
    static SUPPRESS_QUERY_CACHE_INVALIDATION: Cell<bool> = const { Cell::new(false) };
}

fn with_query_cache_invalidation_suppressed<T>(f: impl FnOnce() -> T) -> T {
    struct Guard(bool);
    impl Drop for Guard {
        fn drop(&mut self) {
            SUPPRESS_QUERY_CACHE_INVALIDATION.with(|c| c.set(self.0));
        }
    }
    let prev = SUPPRESS_QUERY_CACHE_INVALIDATION.with(|c| {
        let old = c.get();
        c.set(true);
        old
    });
    let _guard = Guard(prev);
    f()
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct QueryCacheKey {
    db_path: String,
    generation: u64,
    today_month_day: u32,
    params_json: String,
}

struct CachedGroupedIndex {
    groups: Vec<QueryGroup>,
    grouped_query_groups: Vec<GroupedQueryGroup>,
    group_spans: Vec<(usize, usize)>,
    ordered_file_ids: Vec<i64>,
    total_item_count: i64,
    total_row_count: i64,
    total_size: i64,
}

static QUERY_ID_CACHE: OnceLock<Mutex<VecDeque<(QueryCacheKey, Arc<Vec<i64>>)>>> = OnceLock::new();
static GROUPED_QUERY_CACHE: OnceLock<Mutex<VecDeque<(QueryCacheKey, Arc<CachedGroupedIndex>)>>> =
    OnceLock::new();
#[cfg(not(test))]
static IN_FLIGHT_QUERY_WARMUPS: OnceLock<Mutex<HashSet<QueryCacheKey>>> = OnceLock::new();

fn query_id_cache() -> &'static Mutex<VecDeque<(QueryCacheKey, Arc<Vec<i64>>)>> {
    QUERY_ID_CACHE.get_or_init(|| Mutex::new(VecDeque::with_capacity(QUERY_PAGE_CACHE_CAPACITY)))
}

fn grouped_query_cache() -> &'static Mutex<VecDeque<(QueryCacheKey, Arc<CachedGroupedIndex>)>> {
    GROUPED_QUERY_CACHE
        .get_or_init(|| Mutex::new(VecDeque::with_capacity(QUERY_PAGE_CACHE_CAPACITY)))
}

fn lru_get<V: Clone>(cache: &Mutex<VecDeque<(QueryCacheKey, V)>>, key: &QueryCacheKey) -> Option<V> {
    let mut guard = cache.lock().ok()?;
    let pos = guard.iter().position(|(k, _)| k == key)?;
    let entry = guard.remove(pos)?;
    let val = entry.1.clone();
    guard.push_back(entry);
    Some(val)
}

fn lru_put<V>(cache: &Mutex<VecDeque<(QueryCacheKey, V)>>, key: QueryCacheKey, val: V) {
    if let Ok(mut guard) = cache.lock() {
        if let Some(pos) = guard.iter().position(|(k, _)| k == &key) {
            guard.remove(pos);
        }
        while guard.len() >= QUERY_PAGE_CACHE_CAPACITY {
            guard.pop_front();
        }
        guard.push_back((key, val));
    }
}

fn note_catalog_table_mutation(generation: &AtomicU64, table: &str) -> bool {
    if table == "athumbs"
        || table == "axmp_write_queue"
        || SUPPRESS_QUERY_CACHE_INVALIDATION.with(|c| c.get())
    {
        return false;
    }
    generation.fetch_add(1, Ordering::Release);
    true
}

fn invalidate_query_page_caches() {
    if let Some(map) = CATALOG_QUERY_CACHE_GENS.get() {
        if let Ok(guard) = map.lock() {
            for generation in guard.values() {
                generation.fetch_add(1, Ordering::Release);
            }
        }
    }
    if let Ok(mut guard) = query_id_cache().lock() {
        guard.clear();
    }
    if let Ok(mut guard) = grouped_query_cache().lock() {
        guard.clear();
    }
}

fn current_cache_db_path() -> Result<String, String> {
    #[cfg(test)]
    if let Some(path) = TEST_DB_PATH.with(|path| path.borrow().clone()) {
        return Ok(path);
    }
    t_storage::get_current_db_path()
        .map_err(|e| format!("Failed to get the database file path: {}", e))
}

fn make_query_cache_key(params: &QueryParams) -> Result<(QueryCacheKey, Arc<AtomicU64>), String> {
    let db_path = current_cache_db_path()?;
    let gen_counter = catalog_write_gen_for_path(&db_path);
    let generation = gen_counter.load(Ordering::Acquire);
    let today_month_day = if params.start_date == -1 && params.end_date == -1 {
        let now = chrono::Local::now();
        now.month() * 100 + now.day()
    } else {
        0
    };
    let params_json = serde_json::to_string(params).map_err(|e| e.to_string())?;
    Ok((
        QueryCacheKey {
            db_path,
            generation,
            today_month_day,
            params_json,
        },
        gen_counter,
    ))
}

fn subtree_like_pattern(path: &str) -> String {
    let separator = std::path::MAIN_SEPARATOR;
    let prefix = path.trim_end_matches(separator);
    let prefix = if prefix.is_empty() {
        separator.to_string()
    } else {
        format!("{}{}", prefix, separator)
    };
    format!("{}%", prefix.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
}

fn populate_selected_file_ids(
    tx: &rusqlite::Transaction<'_>,
    file_ids: &[i64],
) -> Result<(), String> {
    for chunk in file_ids.chunks(500) {
        let placeholders = std::iter::repeat_n("(?)", chunk.len()).collect::<Vec<_>>().join(",");
        tx.execute(
            &format!("INSERT OR IGNORE INTO selected_file_ids (id) VALUES {placeholders}"),
            params_from_iter(chunk.iter()),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

struct RefreshFailure {
    version: String,
    message: String,
    warning: bool,
    at: std::time::Instant,
}
static REFRESH_FAILURES: OnceLock<Mutex<HashMap<String, RefreshFailure>>> = OnceLock::new();
fn recent_refresh_failure(key: &str, version: &str) -> Option<(String, bool)> {
    let mut failures = REFRESH_FAILURES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .ok()?;
    if let Some(failure) = failures.get(key) {
        if failure.version == version && failure.at.elapsed() < Duration::from_secs(30) {
            return Some((failure.message.clone(), failure.warning));
        }
    }
    failures.remove(key);
    None
}
pub(crate) fn has_recent_xmp_import_failure(file_id: i64, path: &str) -> bool {
    recent_refresh_failure(&refresh_failure_key("metadata", file_id), &metadata_failure_version(path))
        .is_some_and(|(message, warning)| warning && message.starts_with("XMP import failed:"))
}

fn remember_refresh_failure(key: String, version: String, message: String, warning: bool) {
    if let Ok(mut failures) = REFRESH_FAILURES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
    {
        failures.retain(|_, f| f.at.elapsed() < Duration::from_secs(30));
        if failures.len() >= 1024 {
            if let Some(oldest) = failures
                .iter()
                .min_by_key(|(_, f)| f.at)
                .map(|(key, _)| key.clone())
            {
                failures.remove(&oldest);
            }
        }
        failures.insert(
            key,
            RefreshFailure {
                version,
                message,
                warning,
                at: std::time::Instant::now(),
            },
        );
    }
}
fn refresh_failure_key(kind: &str, file_id: i64) -> String {
    format!(
        "{kind}:{}:{file_id}",
        t_config::current_library_id().unwrap_or_default()
    )
}
fn source_version(path: &str) -> String {
    format!(
        "{path}:{:?}",
        fs::metadata(path)
            .ok()
            .map(|m| (m.len(), m.modified().ok()))
    )
}
fn metadata_failure_version(path: &str) -> String {
    let sidecar = if crate::metadata::xmp::is_xmp_import_enabled() {
        crate::metadata::xmp::find_xmp_sidecar(Path::new(path))
    } else {
        None
    };
    format!(
        "{}:{:?}",
        source_version(path),
        sidecar
            .as_ref()
            .map(|p| source_version(&p.to_string_lossy()))
    )
}

struct ThumbGenerationLocks {
    active: Mutex<HashSet<String>>,
    available: Condvar,
}

fn thumb_generation_locks() -> &'static ThumbGenerationLocks {
    THUMB_GENERATION_LOCKS.get_or_init(|| ThumbGenerationLocks {
        active: Mutex::new(HashSet::new()),
        available: Condvar::new(),
    })
}

fn thumb_background_tasks() -> &'static Mutex<HashMap<String, Option<u64>>> {
    THUMB_BACKGROUND_TASKS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn thumb_background_generation_permits() -> Arc<Semaphore> {
    THUMB_BACKGROUND_GENERATION_PERMITS
        .get_or_init(|| {
            let permits = std::thread::available_parallelism()
                .map(|n| (n.get() / 2).clamp(MAX_BACKGROUND_THUMB_GENERATIONS, 8))
                .unwrap_or(MAX_BACKGROUND_THUMB_GENERATIONS);
            Arc::new(Semaphore::new(permits))
        })
        .clone()
}

pub fn has_active_thumb_background_tasks() -> bool {
    thumb_background_tasks()
        .lock()
        .map(|tasks| !tasks.is_empty())
        .unwrap_or(false)
}

struct ThumbGenerationGuard {
    key: String,
}

impl Drop for ThumbGenerationGuard {
    fn drop(&mut self) {
        let locks = thumb_generation_locks();
        let mut active = locks.active.lock().unwrap_or_else(|e| e.into_inner());
        active.remove(&self.key);
        locks.available.notify_all();
    }
}

/// Face Bounding Box struct (matching JSON storage)
#[derive(Debug, Deserialize)]
struct FaceBBox {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

/// Define the Album struct
#[derive(Debug, Serialize, Deserialize)]
pub struct Album {
    pub id: Option<i64>, // unique id (autoincrement by db)

    // album basic info
    pub name: String,             // album name (default is folder name)
    pub path: String,             // folder path
    pub created_at: Option<i64>,  // folder create time
    pub modified_at: Option<i64>, // folder modified time

    // extra info
    pub display_order_id: Option<i64>, // display order id
    pub cover_file_id: Option<i64>,    // album cover file id
    pub description: Option<String>,   // album description
    pub indexed: Option<u64>,          // indexed files count
    pub total: Option<u64>,            // total files count
    pub skipped_count: Option<u64>, // unsupported files from the last complete scan
    pub skipped_size: Option<u64>,  // total size of unsupported files
    pub failed_count: Option<u64>,  // unreadable files from the last complete scan
    pub failed_size: Option<u64>,   // total size of unreadable files
    pub merged_count: Option<u64>,  // companions merged into logical items
    pub merged_size: Option<u64>,   // total size of merged companions
    pub last_scan_time: Option<i64>,   // last scan time
    #[serde(default = "default_album_accessible")]
    pub is_accessible: bool,
    pub file_types: i64, // 1=photos, 2=videos, 4=RAW
    pub small_image_filter: i64,
    pub excluded_folders: Vec<String>,
}

fn default_album_visible() -> bool {
    true
}

fn default_album_accessible() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumDisplayOrder {
    pub id: i64,
    pub display_order: i64,
}

pub(crate) struct RelinkCatalog {
    pub files: u64,
    pub folders: u64,
    pub size: u64,
    pub unmatched: u64,
    pub entries: HashMap<PathBuf, Vec<u64>>,
}

impl Album {
    // Relinking changes catalog paths only. Disk files and catalog identities stay intact.
    pub(crate) fn relink_locations(
        conn: &Connection,
        album_id: i64,
        expected_path: &str,
    ) -> Result<Vec<String>, String> {
        let current: String = conn
            .query_row("SELECT path FROM albums WHERE id=?1", [album_id], |r| {
                r.get(0)
            })
            .map_err(|_| "album.relink.errors.catalog")?;
        if current != expected_path {
            return Err("album.relink.errors.changed".into());
        }
        let mut stmt = conn
            .prepare("SELECT path FROM albums WHERE id!=?1 ORDER BY id")
            .map_err(|_| "album.relink.errors.catalog")?;
        let paths = stmt
            .query_map([album_id], |r| r.get(0))
            .map_err(|_| "album.relink.errors.catalog")?
            .collect::<Result<Vec<String>, _>>()
            .map_err(|_| "album.relink.errors.catalog")?;
        Ok(paths)
    }

    // Persist across restarts: ordinary browsing must not discard missing Relink records.
    pub(crate) fn relink_is_protected(album_id: i64) -> Result<bool, String> {
        let conn = open_conn()?;
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='album_relink_protection')",
            [], |r| r.get(0),
        ).map_err(|e| e.to_string())?;
        if !exists {
            return Ok(false);
        }
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM album_relink_protection WHERE album_id=?1)",
            [album_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())
    }

    pub(crate) fn clear_relink_protection(album_id: i64) -> Result<(), String> {
        if Self::relink_is_protected(album_id)? {
            open_conn()?
                .execute(
                    "DELETE FROM album_relink_protection WHERE album_id=?1",
                    [album_id],
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub(crate) fn relink_catalog(
        conn: &Connection,
        album_id: i64,
        expected_path: &str,
        include_entries: bool,
    ) -> Result<RelinkCatalog, String> {
        let tx = conn
            .unchecked_transaction()
            .map_err(|_| "album.relink.errors.catalog")?;
        let current: String = tx
            .query_row("SELECT path FROM albums WHERE id=?1", [album_id], |r| {
                r.get(0)
            })
            .map_err(|_| "album.relink.errors.catalog")?;
        if current != expected_path {
            return Err("album.relink.errors.changed".into());
        }
        let folders = tx
            .query_row(
                "SELECT COUNT(*) FROM afolders WHERE album_id=?1",
                [album_id],
                |r| r.get(0),
            )
            .map_err(|_| "album.relink.errors.catalog")?;
        let mut catalog = RelinkCatalog {
            files: 0,
            folders,
            size: 0,
            unmatched: 0,
            entries: HashMap::new(),
        };
        if !include_entries {
            let (files, size) = tx.query_row("SELECT COUNT(*),COALESCE(SUM(a.size),0) FROM afiles a JOIN afolders f ON f.id=a.folder_id WHERE f.album_id=?1", [album_id], |r| Ok((r.get(0)?,r.get(1)?))).map_err(|_| "album.relink.errors.catalog")?;
            catalog.files = files;
            catalog.size = size;
            tx.commit().map_err(|_| "album.relink.errors.catalog")?;
            return Ok(catalog);
        }
        let mut stmt = tx.prepare("SELECT f.path,a.name,a.size FROM afiles a JOIN afolders f ON f.id=a.folder_id WHERE f.album_id=?1").map_err(|_| "album.relink.errors.catalog")?;
        let rows = stmt
            .query_map([album_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(|_| "album.relink.errors.catalog")?;
        for row in rows {
            let (folder, name, size) = row.map_err(|_| "album.relink.errors.catalog")?;
            let size = size.max(0) as u64;
            catalog.files += 1;
            catalog.size += size;
            let relative = t_utils::strip_path_prefix_platform(Path::new(&folder), Path::new(expected_path))
                .map(|folder| folder.join(name));
            if let Some(relative) = relative.filter(|path| {
                path.components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
            }) {
                catalog.entries.entry(relative).or_default().push(size);
            } else {
                catalog.unmatched += 1;
            }
        }
        drop(stmt);
        tx.commit().map_err(|_| "album.relink.errors.catalog")?;
        Ok(catalog)
    }

    pub(crate) fn apply_relink(
        conn: &mut rusqlite::Connection,
        album_id: i64,
        expected_path: &str,
        target: &str,
        expected_locations: &[String],
    ) -> Result<(), String> {
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        if Self::relink_locations(&tx, album_id, expected_path)? != expected_locations {
            return Err("album.relink.errors.changed".into());
        }
        let mut stmt = tx
            .prepare("SELECT id,path FROM afolders WHERE album_id=?1")
            .map_err(|e| e.to_string())?;
        let folders = stmt
            .query_map([album_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        drop(stmt);
        for (id, path) in folders {
            let Some(relative) = t_utils::strip_path_prefix_platform(Path::new(&path), Path::new(expected_path)) else {
                // Do not guess, delete, or merge historical records outside the current tree.
                continue;
            };
            if relative
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                continue;
            }
            let updated = if relative.as_os_str().is_empty() {
                PathBuf::from(target)
            } else {
                Path::new(target).join(&relative)
            };
            tx.execute(
                "UPDATE afolders SET path=?2,name=CASE WHEN ?3 THEN ?4 ELSE name END WHERE id=?1",
                rusqlite::params![
                    id,
                    updated.to_str(),
                    relative.as_os_str().is_empty(),
                    t_utils::get_file_name(target)
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        // Inodes are filesystem-local, including historical folders outside the old root.
        tx.execute("UPDATE afolders SET inode=NULL WHERE album_id=?1", [album_id])
            .map_err(|e| e.to_string())?;
        tx.execute("UPDATE afiles SET inode=NULL WHERE folder_id IN (SELECT id FROM afolders WHERE album_id=?1)", [album_id])
            .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE albums SET path=?2 WHERE id=?1",
            rusqlite::params![album_id, target],
        )
        .map_err(|e| e.to_string())?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS album_relink_protection (
            album_id INTEGER PRIMARY KEY REFERENCES albums(id) ON DELETE CASCADE
        )").map_err(|e| e.to_string())?;
        tx.execute("INSERT OR IGNORE INTO album_relink_protection VALUES (?1)", [album_id])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn allows_file_type(&self, file_type: i64) -> bool {
        let bit = match file_type { 1 => 1, 2 => 2, 3 => 4, _ => return true };
        self.file_types & bit != 0
    }

    pub fn excludes_path(&self, path: &Path) -> bool {
        Self::path_is_excluded(Path::new(&self.path), &self.excluded_folders, path)
    }

    fn normalize_excluded_folder(raw: &str) -> Result<String, String> {
        if raw.is_empty() || raw.contains('\\') || raw.contains('\0')
            || raw.starts_with('/') || raw.ends_with('/') {
            return Err("Excluded folders must be relative folder paths".into());
        }
        let mut parts = Vec::new();
        for segment in raw.split('/') {
            if segment.is_empty() || segment == "." || segment == ".." {
                return Err("Excluded folders must be relative folder paths".into());
            }
            let mut components = Path::new(segment).components();
            if !matches!(components.next(), Some(std::path::Component::Normal(_)))
                || components.next().is_some()
            {
                return Err("Excluded folders must be relative folder paths".into());
            }
            parts.push(segment);
        }
        Ok(parts.join("/"))
    }

    fn normalize_excluded_folders(excluded_folders: &[String]) -> Result<Vec<String>, String> {
        let mut normalized = excluded_folders
            .iter()
            .map(|raw| Self::normalize_excluded_folder(raw))
            .collect::<Result<Vec<_>, _>>()?;
        normalized.sort();
        normalized.dedup();
        // Drop nested paths already covered by an excluded ancestor.
        let mut pruned: Vec<String> = Vec::with_capacity(normalized.len());
        for path in normalized {
            if !pruned.iter().any(|ancestor| {
                path.strip_prefix(ancestor.as_str()).is_some_and(|rest| rest.starts_with('/'))
            }) {
                pruned.push(path);
            }
        }
        Ok(pruned)
    }

    pub(crate) fn path_is_excluded(root: &Path, excluded_folders: &[String], path: &Path) -> bool {
        let Ok(relative) = path.strip_prefix(root) else { return false; };
        if relative.as_os_str().is_empty() {
            return false;
        }
        excluded_folders.iter().any(|excluded| {
            let mut rel = relative.components();
            let mut exc = excluded.split('/').filter(|segment| !segment.is_empty());
            let Some(first) = exc.next() else { return false; };
            if rel.next().is_none_or(|component| component.as_os_str() != first) {
                return false;
            }
            for segment in exc {
                if rel.next().is_none_or(|component| component.as_os_str() != segment) {
                    return false;
                }
            }
            true
        })
    }

    pub fn edit(id: i64, name: &str, description: &str, file_types: i64,
        small_image_filter: i64, excluded_folders: &[String]) -> Result<usize, String> {
        if !(1..=7).contains(&file_types) || !matches!(small_image_filter, 0 | 160 | 320 | 640) {
            return Err("Invalid album filters".into());
        }
        let normalized = Self::normalize_excluded_folders(excluded_folders)?;
        let mut conn = open_conn()?;
        Self::edit_on(&mut conn, id, name, description, file_types, small_image_filter, &normalized)
    }

    fn edit_on(conn: &mut Connection, id: i64, name: &str, description: &str, file_types: i64,
        small_image_filter: i64, excluded_folders: &[String]) -> Result<usize, String> {
        let excluded = serde_json::to_string(excluded_folders).map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let changed = tx.execute("UPDATE albums SET name=?1, description=?2,
            indexed=CASE WHEN file_types != ?3 OR excluded_folders != ?5 OR COALESCE(small_image_filter, 0) != ?4 THEN 0 ELSE indexed END,
            file_types=?3, small_image_filter=?4, excluded_folders=?5 WHERE id=?6",
            params![name, description, file_types, small_image_filter, excluded, id]).map_err(|e| e.to_string())?;
        // Pairing is derived state. A retained excluded companion must not still
        // be opened through an included RAW or Live Photo primary.
        tx.execute("UPDATE afiles SET media_subtype=NULL, live_photo_video_id=NULL
            WHERE folder_id IN (SELECT id FROM afolders WHERE album_id=?1)
            AND ((media_subtype='raw_jpeg_pair' AND (?2 & 5) != 5)
                OR (media_subtype='live_photo' AND (?2 & 3) != 3))", params![id, file_types])
            .map_err(|e| e.to_string())?;
        tx.execute(&format!("UPDATE afiles AS a SET media_subtype=NULL, live_photo_video_id=NULL
            WHERE folder_id IN (SELECT id FROM afolders WHERE album_id=?1)
            AND live_photo_video_id IS NOT NULL
            AND (NOT ({}) OR EXISTS (SELECT 1 FROM afiles companion
                WHERE companion.id=a.live_photo_video_id AND NOT ({})))",
            AFile::album_scan_predicate("a"), AFile::album_scan_predicate("companion")), params![id])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(changed)
    }

    /// create a new album
    fn new(path: &str) -> Result<Self, String> {
        let file_info = t_utils::FileInfo::new(path)?;
        Ok(Self {
            id: None,
            name: file_info.file_name,
            path: file_info.file_path,
            created_at: file_info.created,
            modified_at: file_info.modified,
            display_order_id: None,
            cover_file_id: None,
            description: Some(String::new()),
            indexed: Some(0),
            total: Some(0),
            skipped_count: Some(0),
            skipped_size: Some(0),
            failed_count: Some(0),
            failed_size: Some(0),
            merged_count: Some(0),
            merged_size: Some(0),
            last_scan_time: Some(0),
            is_accessible: true,
            file_types: 7,
            small_image_filter: 0,
            excluded_folders: Vec::new(),
        })
    }

    /// Function to construct `Self` from a database row
    fn from_row(row: &rusqlite::Row) -> Result<Self, rusqlite::Error> {
        Ok(Self {
            id: Some(row.get(0)?),
            name: row.get(1)?,
            path: row.get(2)?,
            created_at: row.get(3)?,
            modified_at: row.get(4)?,
            display_order_id: row.get(5)?,
            cover_file_id: row.get(6)?,
            description: row.get(7)?,
            indexed: row.get(8)?,
            total: row.get(9)?,
            skipped_count: row.get(10)?,
            skipped_size: row.get(11)?,
            failed_count: row.get(12)?,
            failed_size: row.get(13)?,
            merged_count: row.get(14)?,
            merged_size: row.get(15)?,
            last_scan_time: row.get(16)?,
            is_accessible: true,
            file_types: row.get(17)?,
            small_image_filter: row.get::<_, Option<i64>>(18)?.unwrap_or(0),
            excluded_folders: serde_json::from_str(&row.get::<_, String>(19)?).unwrap_or_default(),
        })
    }

    /// fetch an album from db by path
    fn fetch(path: &str) -> Result<Option<Self>, String> {
        let conn = open_conn()?;
        let result = conn.query_row(
            "SELECT id, name, path, created_at, modified_at, display_order_id, cover_file_id, description, indexed, total, skipped_count, skipped_size, failed_count, failed_size, merged_count, merged_size, last_scan_time, file_types, small_image_filter, excluded_folders
            FROM albums WHERE path = ?1",
            params![path],
            Self::from_row
        ).optional().map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// insert an album into db
    fn insert(&mut self) -> Result<usize, String> {
        let conn = open_conn()?;

        // Determine the next display order id
        self.display_order_id = conn
            .query_row(
                "SELECT COALESCE(MAX(display_order_id), 0) + 1 FROM albums",
                params![],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;

        // Insert the new album into the db
        let result = conn.execute(
            "INSERT INTO albums (name, path, created_at, modified_at, display_order_id, cover_file_id, description, indexed, total, skipped_count, skipped_size, failed_count, failed_size, merged_count, merged_size, last_scan_time, small_image_filter)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, 0)",
            params![
                self.name,
                self.path,
                self.created_at,
                self.modified_at,
                self.display_order_id,
                self.cover_file_id,
                self.description,
                self.indexed,
                self.total,
                self.skipped_count,
                self.skipped_size,
                self.failed_count,
                self.failed_size,
                self.merged_count,
                self.merged_size,
                self.last_scan_time,
            ],
        ).map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// add the album into db if not exists
    pub fn add_album_to_db(path: &str) -> Result<Self, String> {
        // Check if the path already exists
        let existing_album = Self::fetch(path);
        if let Ok(Some(album)) = existing_album {
            return Err(format!(
                "Album '{}' with the path '{}' already exists.",
                album.name, album.path
            ));
        }

        // Reject an album that overlaps an existing album (nested inside it or
        // containing it). A folder can only belong to one album tree;
        // overlapping albums break folder sync/refresh.
        let new_path = Path::new(path);
        for album in Self::get_all_albums()? {
            let existing_path = Path::new(&album.path);
            if new_path != existing_path
                && (new_path.starts_with(existing_path) || existing_path.starts_with(new_path))
            {
                return Err(format!(
                    "Cannot add '{}': it overlaps the existing album '{}' ({}).",
                    path, album.name, album.path
                ));
            }
        }

        // Insert the new album into the database
        Self::new(path)?.insert()?;

        // return the newly inserted album
        let new_album = Self::fetch(path)?;
        new_album.ok_or_else(|| "Inserted album could not be read back".to_string())
    }

    /// delete an album from the db
    pub fn delete_from_db(id: i64) -> Result<usize, String> {
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let affected_persons = person_ids_for_album_on(&tx, id)?;
        let result = tx
            .execute("DELETE FROM albums WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        let needs_thumbnail = reconcile_affected_persons_on(&tx, &affected_persons)?;
        tx.commit().map_err(|e| e.to_string())?;
        refresh_person_thumbnails(needs_thumbnail);
        Ok(result)
    }

    pub fn reorder_display_order(items: Vec<AlbumDisplayOrder>) -> Result<usize, String> {
        let count = items.len();
        let ids: HashSet<i64> = items.iter().map(|item| item.id).collect();
        let orders: HashSet<i64> = items.iter().map(|item| item.display_order).collect();
        if count == 0 || ids.len() != count || orders.len() != count || items.iter().any(|item| {
            item.id <= 0 || item.display_order < 0 || item.display_order >= count as i64
        }) {
            return Err("Invalid album display order".to_string());
        }

        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let album_count: usize = tx
            .query_row("SELECT COUNT(*) FROM albums", [], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        if album_count != count {
            return Err("Album list changed while reordering".to_string());
        }

        let mut update = tx
            .prepare("UPDATE albums SET display_order_id = ?1 WHERE id = ?2")
            .map_err(|e| e.to_string())?;
        for item in items {
            if update
                .execute(params![item.display_order, item.id])
                .map_err(|e| e.to_string())?
                != 1
            {
                return Err("Album not found while reordering".to_string());
            }
        }
        drop(update);
        tx.commit().map_err(|e| e.to_string())?;
        Ok(count)
    }

    /// Get all albums(album_type = 1) from the db
    pub fn get_all_albums() -> Result<Vec<Self>, String> {
        let conn = open_conn()?;

        let query =
            "SELECT id, name, path, created_at, modified_at, display_order_id, cover_file_id, description, indexed, total, skipped_count, skipped_size, failed_count, failed_size, merged_count, merged_size, last_scan_time, file_types, small_image_filter, excluded_folders
            FROM albums
            ORDER BY display_order_id ASC";

        let mut stmt = conn.prepare(query).map_err(|e| e.to_string())?;

        // Execute the query and map the result to Album structs
        let albums_iter = stmt
            .query_map([], Self::from_row)
            .map_err(|e| e.to_string())?;

        // Collect the results into a Vec<Album>
        let mut albums = Vec::new();
        for album in albums_iter {
            match album {
                Ok(album) => albums.push(album),
                Err(e) => return Err(format!("Failed to retrieve row: {}", e)),
            }
        }
        Ok(albums)
    }

    /// get album info by id
    pub fn get_album_by_id(id: i64) -> Result<Self, String> {
        let conn = open_conn()?;
        let result = conn.query_row(
            "SELECT id, name, path, created_at, modified_at, display_order_id, cover_file_id, description, indexed, total, skipped_count, skipped_size, failed_count, failed_size, merged_count, merged_size, last_scan_time, file_types, small_image_filter, excluded_folders
            FROM albums WHERE id = ?1",
            params![id],
            Self::from_row
        ).map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// update a column value
    pub fn update_column(
        id: i64,
        column: &str,
        value: &dyn rusqlite::ToSql,
    ) -> Result<usize, String> {
        let conn = open_conn()?;
        let query = format!("UPDATE albums SET {} = ?1 WHERE id = ?2", column);
        let result = conn
            .execute(&query, params![value, id])
            .map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// update last scan time
    pub fn update_last_scan_time(album_id: i64, scan_time: i64) -> Result<usize, String> {
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let changed = tx.execute("UPDATE albums SET last_scan_time=?2 WHERE id=?1", params![album_id, scan_time])
            .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM folder_scan_state WHERE scanner=?1
            AND folder_id IN (SELECT id FROM afolders WHERE album_id=?2)",
            params![FolderScanState::DEFERRED_ALBUM, album_id]).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(changed)
    }

    pub fn update_last_scan_results(
        album_id: i64,
        skipped_count: u64,
        skipped_size: u64,
        failed_count: u64,
        failed_size: u64,
        merged_count: u64,
        merged_size: u64,
    ) -> Result<usize, String> {
        let conn = open_conn()?;
        conn.execute(
            "UPDATE albums SET skipped_count = ?1, skipped_size = ?2, failed_count = ?3, failed_size = ?4, merged_count = ?5, merged_size = ?6 WHERE id = ?7",
            params![skipped_count, skipped_size, failed_count, failed_size, merged_count, merged_size, album_id],
        )
        .map_err(|e| e.to_string())
    }

    /// rename the album root metadata and matching folders in one transaction
    pub fn rename_root_folder(old_path: &str, new_path: &str) -> Result<(), String> {
        let new_name = t_utils::get_file_name(new_path);
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;

        tx.execute(
            "UPDATE albums SET path = ?2 WHERE path = ?1",
            params![old_path, new_path],
        )
        .map_err(|e| e.to_string())?;

        tx.execute(
            "UPDATE afolders
            SET path = CONCAT(?2, SUBSTRING(path, LENGTH(?1) + 1)),
                name = CASE WHEN path = ?1 THEN ?3 ELSE name END
            WHERE path = ?1 OR path LIKE ?4 ESCAPE '\\'",
            params![old_path, new_path, new_name, subtree_like_pattern(old_path)],
        )
        .map_err(|e| e.to_string())?;

        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// update indexed and total progress
    pub fn update_progress(id: i64, indexed: u64, total: u64) -> Result<usize, String> {
        let conn = open_conn()?;
        let result = conn
            .execute(
                "UPDATE albums SET indexed = ?1, total = ?2 WHERE id = ?3",
                params![indexed, total, id],
            )
            .map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// Keep an album cover when it still refers to a displayable file in that
    /// album; otherwise fall back to the first available file or no cover.
    pub fn auto_set_cover(id: i64) -> Result<(), String> {
        let conn = open_conn()?;

        // A cover ID can remain after its file is removed outside Lap. It is
        // valid only when the file still belongs to this album and has a
        // thumbnail that can be displayed in the album list.
        let cover_file_id: Option<i64> = conn
            .query_row(
                "SELECT cover_file_id FROM albums WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;

        if let Some(cover_file_id) = cover_file_id.filter(|file_id| *file_id > 0) {
            let cover_query = format!(
                "SELECT a.id
                     FROM afiles a
                     JOIN afolders b ON a.folder_id = b.id
                     JOIN athumbs c ON a.id = c.file_id
                     WHERE a.id = ?1
                       AND b.album_id = ?2
                       AND (a.file_type IN (1, 2, 3))
                       AND {}",
                format!("{}{}", AFile::live_photo_companion_exclusion_condition(), AFile::album_filter_sql("a")),
            );
            let cover_is_available: Option<i64> = conn
                .query_row(&cover_query, params![cover_file_id, id], |row| row.get(0))
                .optional()
                .map_err(|e| e.to_string())?;
            if cover_is_available.is_some() {
                return Ok(());
            }
        }

        // Choose the first displayable file. A missing candidate intentionally
        // clears the stale cover so the UI uses its default album icon.
        let fallback_query = format!(
            "SELECT a.id
                FROM afiles a
                JOIN afolders b ON a.folder_id = b.id
                JOIN athumbs c ON a.id = c.file_id
                WHERE b.album_id = ?1
                  AND (a.file_type IN (1, 2, 3))
                  AND {}
                ORDER BY a.taken_date ASC
                LIMIT 1",
            format!("{}{}", AFile::live_photo_companion_exclusion_condition(), AFile::album_filter_sql("a")),
        );
        let file_id: Option<i64> = conn
            .query_row(&fallback_query, params![id], |row| row.get(0))
            .optional() // returns Option<i64>
            .map_err(|e| e.to_string())?;

        conn.execute(
            "UPDATE albums SET cover_file_id = ?1 WHERE id = ?2",
            params![file_id, id],
        )
        .map_err(|e| e.to_string())?;

        Ok(())
    }

    /// Recount files for an album from the database and update stored progress.
    /// A completed album stays completed after moving, copying, or deleting
    /// already-indexed files. Partial scan progress is preserved and clamped.
    pub fn recount_album(id: i64) -> Result<Self, String> {
        let conn = open_conn()?;
        let total: i64 = conn
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM afiles a JOIN afolders b ON a.folder_id = b.id
                    WHERE b.album_id = ?1 AND {} AND {} AND {}",
                    AFile::search_exclusion_condition("b"),
                    AFile::live_photo_companion_exclusion_condition(),
                    AFile::album_scan_predicate("a")
                ),
                params![id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        let (indexed, previous_total): (i64, i64) = conn
            .query_row(
                "SELECT COALESCE(indexed, 0), COALESCE(total, 0)
                 FROM albums WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|e| e.to_string())?;
        let next_indexed = if indexed >= previous_total {
            total
        } else {
            indexed.min(total).max(0)
        };
        conn.execute(
            "UPDATE albums SET total = ?1, indexed = ?2 WHERE id = ?3",
            params![total, next_indexed, id],
        )
        .map_err(|e| e.to_string())?;
        let result = Self::get_album_by_id(id)?;
        Ok(result)
    }

    /// Count files visible in the current browse filter for every album.
    /// This is read-only; scan completion persists the matching index totals.
    pub fn get_visible_counts(album_id: Option<i64>) -> Result<HashMap<i64, i64>, String> {
        let conn = open_conn()?;
        let query = format!(
            "SELECT b.album_id, COUNT(DISTINCT a.id)
             FROM afiles a
             JOIN afolders b ON b.id = a.folder_id
             WHERE {} AND {}{}{}
             GROUP BY b.album_id",
            AFile::search_exclusion_condition("b"),
            AFile::live_photo_companion_exclusion_condition(),
            AFile::album_filter_sql("a"),
            if album_id.is_some() { " AND b.album_id = ?1" } else { "" },
        );
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(rusqlite::params_from_iter(album_id), |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<HashMap<_, _>, _>>().map_err(|e| e.to_string())
    }

    pub fn merged_file_stats_in_album(album_id: i64) -> Result<(u64, u64), String> {
        let conn = open_conn()?;
        conn.query_row(
            &format!("SELECT COUNT(*), COALESCE(SUM(companion.size), 0) FROM afiles companion
             WHERE companion.id IN (
                 SELECT primary_file.live_photo_video_id FROM afiles primary_file
                 WHERE primary_file.live_photo_video_id IS NOT NULL AND {}
                   AND folder_id IN (SELECT id FROM afolders WHERE album_id = ?1)
             ) AND companion.folder_id IN (SELECT id FROM afolders WHERE album_id = ?1) AND {}",
             AFile::album_scan_predicate("primary_file"), AFile::album_scan_predicate("companion")),
            params![album_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|e| e.to_string())
    }
}

/// Define the album's folder struct
#[derive(Debug, Serialize, Deserialize)]
pub struct AFolder {
    pub id: Option<i64>, // unique id (autoincrement by db)
    pub album_id: i64,   // album id (from albums table)

    // folder basic info
    pub name: String,             // folder name
    pub path: String,             // folder path
    pub created_at: Option<i64>,  // folder create time
    pub modified_at: Option<i64>, // folder modified time

    // extra info
    pub is_favorite: Option<bool>,             // is favorite
    pub is_excluded_from_search: Option<bool>, // exclude folder and children from search
    pub file_count: Option<i64>,               // file count (populated by get_favorite_folders)
    pub has_subfolders: Option<bool>,          // cached direct-subfolder state
    #[serde(default)]
    pub is_unscanned: bool,                    // computed for sidebar records, not a DB column
}

#[derive(Debug, Clone)]
pub struct FolderSubfolderState {
    pub path: String,
    pub created_at: Option<i64>,
    pub modified_at: Option<i64>,
    pub inode: Option<i64>,
    pub has_subfolders: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct FolderFastSkipInfo {
    pub(crate) folder_id: i64,
    pub(crate) modified_at: Option<i64>,
    pub(crate) inode: Option<i64>,
    pub(crate) file_count: u64,
    pub(crate) image_count: u64,
    pub(crate) video_count: u64,
    pub(crate) raw_count: u64,
    pub(crate) embedded_count: u64,
    pub(crate) total_size: u64,
    pub(crate) skipped_count: u64,
    pub(crate) skipped_size: u64,
    pub(crate) is_clean: bool,
}

impl FolderFastSkipInfo {
    /// Preload per-folder fast-skip eligibility and aggregate counts for an album in one SQL query.
    ///
    /// A folder is eligible for mtime fast-skip when:
    /// - Its scan configuration signature matches (`album_sig_matches` or the folder's own
    ///   `fast_skip_sig` row matches `expected_sig`), allowing interrupted scans to resume cleanly;
    /// - It has a persisted `modified_at > 0` and zero failed items in `directory_contents`;
    /// - Every file in the folder has an inode, complete metadata, and a valid thumbnail.
    ///
    /// CLIP embeddings (`a.embeds IS NULL`) are intentionally excluded from `unclean_files`
    /// because embeddings are computed asynchronously after album scanning finishes.
    pub(crate) fn fetch_for_album(
        conn: &Connection,
        album_id: i64,
        thumbnail_size: u32,
        expected_sig: i64,
        album_sig_matches: bool,
    ) -> Result<HashMap<String, Self>, String> {
        let sql = "
            SELECT
                f.path,
                f.id,
                f.modified_at,
                f.inode,
                COALESCE(SUM(CASE WHEN a.id IS NOT NULL AND NOT EXISTS (
                    SELECT 1 FROM afiles p WHERE p.folder_id = f.id AND p.live_photo_video_id = a.id
                ) THEN 1 ELSE 0 END), 0) AS file_count,
                COALESCE(SUM(CASE WHEN a.file_type = 1 AND NOT EXISTS (
                    SELECT 1 FROM afiles p WHERE p.folder_id = f.id AND p.live_photo_video_id = a.id
                ) THEN 1 ELSE 0 END), 0) AS image_count,
                COALESCE(SUM(CASE WHEN a.file_type = 2 AND NOT EXISTS (
                    SELECT 1 FROM afiles p WHERE p.folder_id = f.id AND p.live_photo_video_id = a.id
                ) THEN 1 ELSE 0 END), 0) AS video_count,
                COALESCE(SUM(CASE WHEN a.file_type = 3 AND NOT EXISTS (
                    SELECT 1 FROM afiles p WHERE p.folder_id = f.id AND p.live_photo_video_id = a.id
                ) THEN 1 ELSE 0 END), 0) AS raw_count,
                COALESCE(SUM(CASE WHEN a.file_type IN (1, 3) AND a.embeds IS NOT NULL AND NOT EXISTS (
                    SELECT 1 FROM afiles p WHERE p.folder_id = f.id AND p.live_photo_video_id = a.id
                ) THEN 1 ELSE 0 END), 0) AS embedded_count,
                COALESCE(SUM(CASE WHEN a.size > 0 THEN a.size ELSE 0 END), 0) AS total_size,
                COALESCE(s.skipped_count, 0) AS skipped_count,
                COALESCE(s.skipped_size, 0) AS skipped_size,
                COALESCE(s.failed_count, 0) AS failed_count,
                fsig.version AS folder_fast_skip_sig,
                COALESCE(SUM(CASE
                    WHEN a.id IS NOT NULL AND (
                        a.inode IS NULL
                        OR a.metadata_pending != 0
                        OR (
                            a.cloud_only = 0
                            AND NOT EXISTS (SELECT 1 FROM afiles p WHERE p.folder_id = f.id AND p.live_photo_video_id = a.id)
                            AND (
                                t.id IS NULL
                                OR t.error_code != 0
                                OR t.thumb_size != ?2
                                OR (a.modified_at IS NOT NULL AND (t.thumb_mtime IS NULL OR t.thumb_mtime != a.modified_at))
                            )
                        )
                    )
                    THEN 1 ELSE 0
                END), 0) AS unclean_files
            FROM afolders f
            LEFT JOIN folder_scan_state s
                ON s.folder_id = f.id AND s.scanner = ?3
            LEFT JOIN folder_scan_state fsig
                ON fsig.folder_id = f.id AND fsig.scanner = ?4
            LEFT JOIN afiles a
                ON a.folder_id = f.id
            LEFT JOIN athumbs t
                ON t.file_id = a.id
            WHERE f.album_id = ?1
            GROUP BY f.id
        ";
        let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(
                params![
                    album_id,
                    thumbnail_size as i64,
                    FolderScanState::DIRECTORY_CONTENTS,
                    FolderScanState::FAST_SKIP_SIG,
                ],
                |row| {
                    let path: String = row.get(0)?;
                    let folder_id: i64 = row.get(1)?;
                    let modified_at: Option<i64> = row.get(2)?;
                    let inode: Option<i64> = row.get(3)?;
                    let file_count: i64 = row.get(4)?;
                    let image_count: i64 = row.get(5)?;
                    let video_count: i64 = row.get(6)?;
                    let raw_count: i64 = row.get(7)?;
                    let embedded_count: i64 = row.get(8)?;
                    let total_size: i64 = row.get(9)?;
                    let skipped_count: i64 = row.get(10)?;
                    let skipped_size: i64 = row.get(11)?;
                    let failed_count: i64 = row.get(12)?;
                    let folder_fast_skip_sig: Option<i64> = row.get(13)?;
                    let unclean_files: i64 = row.get(14)?;
                    let sig_matches = album_sig_matches || folder_fast_skip_sig == Some(expected_sig);
                    let is_clean = sig_matches
                        && modified_at.is_some_and(|m| m > 0)
                        && failed_count == 0
                        && unclean_files == 0;
                    Ok((
                        path,
                        Self {
                            folder_id,
                            modified_at,
                            inode,
                            file_count: file_count.max(0) as u64,
                            image_count: image_count.max(0) as u64,
                            video_count: video_count.max(0) as u64,
                            raw_count: raw_count.max(0) as u64,
                            embedded_count: embedded_count.max(0) as u64,
                            total_size: total_size.max(0) as u64,
                            skipped_count: skipped_count.max(0) as u64,
                            skipped_size: skipped_size.max(0) as u64,
                            is_clean,
                        },
                    ))
                },
            )
            .map_err(|e| e.to_string())?;

        let mut map = HashMap::new();
        for row in rows {
            let (path, info) = row.map_err(|e| e.to_string())?;
            map.insert(path, info);
        }
        Ok(map)
    }
}

impl FolderSubfolderState {
    pub fn get_many(paths: &[String]) -> Result<HashMap<String, Self>, String> {
        if paths.is_empty() {
            return Ok(HashMap::new());
        }
        let mut states = HashMap::new();
        let conn = open_conn()?;

        // Keep each query below SQLite's bound-parameter limit.
        for path_chunk in paths.chunks(500) {
            let placeholders = vec!["?"; path_chunk.len()].join(", ");
            let query = format!(
                "SELECT path, modified_at, has_subfolders
                FROM afolders
                WHERE path IN ({})
                  AND has_subfolders IS NOT NULL",
                placeholders
            );
            let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(rusqlite::params_from_iter(path_chunk.iter()), |row| {
                    Ok(Self {
                        path: row.get(0)?,
                        created_at: None,
                        modified_at: row.get(1)?,
                        inode: None,
                        has_subfolders: row.get::<_, i64>(2)? != 0,
                    })
                })
                .map_err(|e| e.to_string())?;
            for state in rows {
                let state = state.map_err(|e| e.to_string())?;
                states.insert(state.path.clone(), state);
            }
        }

        Ok(states)
    }

    /// Persist state after the directory has been fully scanned.  Do not use
    /// this for sidebar probes: advancing `modified_at` before file sync would
    /// make the incremental scanner miss external file changes.
    pub fn update_after_scan(album_id: i64, states: &[Self]) -> Result<(), String> {
        if states.is_empty() {
            return Ok(());
        }
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare(
                    "UPDATE afolders
                    SET modified_at = ?1, has_subfolders = ?2
                    WHERE album_id = ?3 AND path = ?4",
                )
                .map_err(|e| e.to_string())?;
            for state in states {
                stmt.execute(params![
                    state.modified_at,
                    i64::from(state.has_subfolders),
                    album_id,
                    state.path,
                ])
                .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Update only the cached tree shape after a folder-only refresh.  The
    /// directory mtime must remain untouched so a later file sync can still
    /// detect external file changes.
    pub fn update_subfolder_flags(
        album_id: i64,
        states: &[(String, bool)],
    ) -> Result<(), String> {
        if states.is_empty() {
            return Ok(());
        }
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare(
                    "UPDATE afolders
                    SET has_subfolders = ?1
                    WHERE album_id = ?2 AND path = ?3",
                )
                .map_err(|e| e.to_string())?;
            for (path, has_subfolders) in states {
                stmt.execute(params![i64::from(*has_subfolders), album_id, path])
                    .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }
}

impl AFolder {
    fn normalize_migration_path(path: &str) -> &str {
        let trimmed = path.trim_end_matches(['/', '\\']);
        if trimmed.is_empty() {
            return path;
        }
        #[cfg(windows)]
        if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
            return path;
        }
        trimmed
    }

    pub fn migrate_path_by_inode(
        album_id: i64,
        path: &str,
        inode: Option<i64>,
    ) -> Result<Option<String>, String> {
        let Some(inode) = inode.filter(|inode| *inode != 0) else {
            return Ok(None);
        };
        let mut conn = open_conn()?;
        let target_norm = Self::normalize_migration_path(path);
        // If this path (or its normalized equivalent) already exists in the
        // album, do not treat a trailing-slash or duplicate-inode row as a
        // folder move, which would otherwise delete the existing destination
        // subtree via ON DELETE CASCADE.
        let target_already_exists: Option<String> = conn
            .query_row(
                "SELECT path FROM afolders
                 WHERE album_id = ?1 AND (path = ?2 OR path = ?3)
                 LIMIT 1",
                params![album_id, path, target_norm],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if target_already_exists.is_some() {
            return Ok(None);
        }

        let candidates: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT path FROM afolders WHERE album_id = ?1 AND inode = ?2 AND path <> ?3")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![album_id, inode, path], |row| row.get(0))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
        };
        let old_path = candidates
            .into_iter()
            .find(|candidate| Self::normalize_migration_path(candidate) != target_norm);
        match old_path {
            Some(old_path) => {
                Self::apply_path_migrations(
                    &mut conn,
                    album_id,
                    vec![(old_path.clone(), path.to_string())],
                )?;
                Ok(Some(old_path))
            }
            None => Ok(None),
        }
    }

    fn apply_path_migrations(
        conn: &mut Connection,
        album_id: i64,
        moves: Vec<(String, String)>,
    ) -> Result<(), String> {
        let normalized_moves: Vec<(String, String, String, String)> = moves
            .into_iter()
            .filter_map(|(old_path, new_path)| {
                let old_norm = Self::normalize_migration_path(&old_path).to_string();
                let new_norm = Self::normalize_migration_path(&new_path).to_string();
                // Never treat a trailing-slash alias of the same directory as a
                // move; doing so would miss children under `old_norm\...` and
                // delete the entire subtree when clearing `new_norm\...`.
                if old_norm == new_norm {
                    return None;
                }
                Some((old_path, new_path, old_norm, new_norm))
            })
            .collect();
        if normalized_moves.is_empty() {
            return Ok(());
        }

        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let sep = std::path::MAIN_SEPARATOR.to_string();
        let mut temporary_moves = normalized_moves
            .iter()
            .enumerate()
            .map(|(index, (old_path, new_path, old_norm, new_norm))| {
                (
                    old_path,
                    new_path,
                    old_norm,
                    new_norm,
                    format!("{}.__lap_move_{}_{}", old_norm, album_id, index),
                )
            })
            .collect::<Vec<_>>();
        // Apply outer destination paths first so a folder moved into another
        // concurrently moved folder is not removed as stale destination data.
        temporary_moves.sort_by_key(|(_, _, _, new_norm, _)| new_norm.len());
        for (old_path, _, old_norm, _, temporary_path) in &temporary_moves {
            tx.execute(
                "UPDATE afolders
                 SET path = CASE
                     WHEN path = ?1 OR path = ?2 THEN ?3
                     ELSE CONCAT(?3, SUBSTRING(path, LENGTH(?2) + 1))
                 END
                 WHERE album_id = ?4
                   AND (path = ?1 OR path = ?2 OR SUBSTR(path, 1, LENGTH(?2) + 1) = ?2 || ?5)",
                params![old_path, old_norm, temporary_path, album_id, sep],
            )
            .map_err(|e| e.to_string())?;
        }
        for (_, new_path, _, new_norm, temporary_path) in &temporary_moves {
            tx.execute(
                "DELETE FROM afolders
                 WHERE album_id = ?1
                   AND (path = ?2 OR path = ?3 OR SUBSTR(path, 1, LENGTH(?3) + 1) = ?3 || ?4)",
                params![album_id, new_path, new_norm, sep],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE afolders
                 SET path = CONCAT(?2, SUBSTRING(path, LENGTH(?1) + 1)),
                     name = CASE WHEN path = ?1 THEN ?3 ELSE name END
                 WHERE album_id = ?4
                   AND (path = ?1 OR SUBSTR(path, 1, LENGTH(?1) + 1) = ?1 || ?5)",
                params![
                    temporary_path,
                    new_norm,
                    t_utils::get_file_name(new_norm),
                    album_id,
                    sep,
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        for (old_path, new_path, old_norm, new_norm) in &normalized_moves {
            tx.execute(
                "UPDATE albums SET path=?4 WHERE id=?1 AND (path=?2 OR path=?3)",
                params![album_id, old_path, old_norm, new_norm],
            )
            .map_err(|e| e.to_string())?;
            let _ = new_path;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Persist every directory observed during a complete album traversal.
    /// This makes the folder tree and mtime sync cover empty directories too,
    /// without adding another filesystem traversal.
    pub fn ensure_subfolder_states(
        album_id: i64,
        states: &[FolderSubfolderState],
    ) -> Result<(), String> {
        if states.is_empty() {
            return Ok(());
        }
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut insert = tx
                .prepare(
                    "INSERT INTO afolders (
                        album_id, name, path, created_at, modified_at,
                        is_favorite, is_excluded_from_search, has_subfolders, inode
                    )
                    VALUES (?1, ?2, ?3, ?4, ?5, NULL, 0, ?6, ?7)",
                )
                .map_err(|e| e.to_string())?;
            let mut update = tx
                .prepare(
                    "UPDATE afolders
                    SET modified_at = ?1, has_subfolders = ?2, inode = ?3
                    WHERE album_id = ?4 AND path = ?5",
                )
                .map_err(|e| e.to_string())?;
            for state in states {
                let updated = update
                    .execute(params![
                        state.modified_at,
                        i64::from(state.has_subfolders),
                        state.inode,
                        album_id,
                        state.path,
                    ])
                    .map_err(|e| e.to_string())?;
                if updated == 0 {
                    insert
                        .execute(params![
                            album_id,
                            t_utils::get_file_name(&state.path),
                            state.path,
                            state.created_at,
                            state.modified_at,
                            i64::from(state.has_subfolders),
                            state.inode,
                        ])
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// create a new folder struct
    fn new(album_id: i64, folder_path: &str) -> Result<Self, String> {
        let file_info = t_utils::FileInfo::new(folder_path)?;
        Ok(Self {
            id: None,
            album_id,
            name: file_info.file_name,
            path: folder_path.to_string(),
            created_at: file_info.created,
            modified_at: Some(0), // force first sync
            is_favorite: None,
            is_excluded_from_search: Some(false),
            file_count: None,
            has_subfolders: None,
            is_unscanned: false,
        })
    }

    /// Function to construct `Self` from a database row
    fn from_row(row: &rusqlite::Row) -> Result<Self, rusqlite::Error> {
        Ok(Self {
            id: Some(row.get(0)?),
            album_id: row.get(1)?,
            name: row.get(2)?,
            path: row.get(3)?,
            created_at: row.get(4)?,
            modified_at: row.get(5)?,
            is_favorite: row.get(6)?,
            is_excluded_from_search: row.get(7)?,
            file_count: None,
            has_subfolders: row.get(8)?,
            is_unscanned: false,
        })
    }

    /// fetch a folder row from db (by path)
    pub fn fetch(folder_path: &str) -> Result<Option<Self>, String> {
        let conn = open_conn()?;
        Self::fetch_with_conn(&conn, folder_path)
    }

    pub fn get_inode(album_id: i64, folder_path: &str) -> Result<Option<i64>, String> {
        let conn = open_conn()?;
        conn.query_row(
            "SELECT inode FROM afolders WHERE album_id = ?1 AND path = ?2",
            params![album_id, folder_path],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn fetch_with_conn(conn: &Connection, folder_path: &str) -> Result<Option<Self>, String> {
        conn.query_row(
            "SELECT id, album_id, name, path, created_at, modified_at, is_favorite, COALESCE(is_excluded_from_search, 0), has_subfolders
            FROM afolders
            WHERE path = ?1",
            params![folder_path],
            Self::from_row,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    /// fetch a folder row from db (by id)
    pub fn get_by_id(id: i64) -> Result<Option<Self>, String> {
        let conn = open_conn()?;
        let result = conn
            .query_row(
                "SELECT id, album_id, name, path, created_at, modified_at, is_favorite, COALESCE(is_excluded_from_search, 0), has_subfolders
                FROM afolders
                WHERE id = ?1",
                params![id],
                Self::from_row,
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// fetch all folder rows in the current library database
    pub fn get_all() -> Result<Vec<Self>, String> {
        let conn = open_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, album_id, name, path, created_at, modified_at, is_favorite, COALESCE(is_excluded_from_search, 0), has_subfolders
                FROM afolders",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![], Self::from_row)
            .map_err(|e| e.to_string())?;

        let mut folders = Vec::new();
        for folder in rows {
            folders.push(folder.map_err(|e| e.to_string())?);
        }
        Ok(folders)
    }

    pub fn get_in_album(album_id: i64) -> Result<Vec<Self>, String> {
        let conn = open_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, album_id, name, path, created_at, modified_at, is_favorite,
                    COALESCE(is_excluded_from_search, 0), has_subfolders
             FROM afolders WHERE album_id = ?1"
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map([album_id], Self::from_row).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn get_all_with_scan_state() -> Result<Vec<Self>, String> {
        let mut folders = Self::get_all()?;
        let unvisited = FolderScanState::unvisited_deferred_folders()?;
        for folder in &mut folders {
            folder.is_unscanned = folder.id.is_some_and(|id| unvisited.contains(&id));
        }
        Ok(folders)
    }

    fn insert_with_conn(&self, conn: &Connection) -> Result<usize, String> {
        conn.execute(
            "INSERT INTO afolders (album_id, name, path, created_at, modified_at, is_favorite, is_excluded_from_search, has_subfolders)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                self.album_id, self.name, self.path,
                self.created_at, self.modified_at,
                self.is_favorite, self.is_excluded_from_search, self.has_subfolders
            ],
        )
        .map_err(|e| e.to_string())
    }

    /// insert the folder to db if not exists
    pub fn add_to_db(album_id: i64, folder_path: &str) -> Result<Self, String> {
        let conn = open_conn()?;
        Self::add_to_db_with_conn(&conn, album_id, folder_path)
    }

    pub fn add_to_db_with_conn(
        conn: &Connection,
        album_id: i64,
        folder_path: &str,
    ) -> Result<Self, String> {
        if let Ok(Some(folder)) = Self::fetch_with_conn(conn, folder_path) {
            Self::update_inode_with_conn(conn, album_id, folder_path)?;
            return Ok(folder);
        }
        Self::new(album_id, folder_path)?.insert_with_conn(conn)?;
        Self::update_inode_with_conn(conn, album_id, folder_path)?;
        let new_folder = Self::fetch_with_conn(conn, folder_path)?;
        new_folder.ok_or_else(|| "Inserted folder could not be read back".to_string())
    }

    fn update_inode_with_conn(
        conn: &Connection,
        album_id: i64,
        folder_path: &str,
    ) -> Result<(), String> {
        let inode = t_utils::FileInfo::new(folder_path)
            .ok()
            .map(|info| info.inode as i64)
            .filter(|inode| *inode != 0);
        if let Some(inode) = inode {
            let unchanged: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM afolders WHERE album_id = ?2 AND path = ?3 AND inode = ?1)",
                    params![inode, album_id, folder_path],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            if unchanged {
                return Ok(());
            }
            conn.execute(
                "UPDATE afolders SET inode = ?1 WHERE album_id = ?2 AND path = ?3",
                params![inode, album_id, folder_path],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn get_paths_by_album_id(album_id: i64) -> Result<Vec<String>, String> {
        let conn = open_conn()?;
        let mut stmt = conn
            .prepare("SELECT path FROM afolders WHERE album_id = ?1")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![album_id], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        rows.map(|row| row.map_err(|e| e.to_string())).collect()
    }

    /// Remove folders absent from a successful full traversal.  Delete only
    /// missing roots; `delete_folder` removes each root's descendants too.
    pub fn delete_unseen_in_album(
        album_id: i64,
        seen_folders: &[FolderSubfolderState],
    ) -> Result<usize, String> {
        let album = Album::get_album_by_id(album_id)?;
        let seen_paths = seen_folders
            .iter()
            .map(|folder| folder.path.as_str())
            .collect::<HashSet<_>>();
        let missing_paths = Self::get_paths_by_album_id(album_id)?
            .into_iter()
            .filter(|path| !seen_paths.contains(path.as_str()) && !album.excludes_path(Path::new(path)))
            .collect::<Vec<_>>();
        let missing_paths = missing_folder_roots(missing_paths);

        let mut deleted_count = 0;
        for path in missing_paths {
            deleted_count += Self::delete_folder(&path)?;
        }

        Ok(deleted_count)
    }

    /// Remove known direct children of `parent_path` that were not found by a
    /// successful directory read. Descendants are removed together with their
    /// missing direct-child root.
    pub fn delete_unseen_direct_children(
        album_id: i64,
        parent_path: &str,
        seen_paths: &HashSet<String>,
    ) -> Result<usize, String> {
        let album = Album::get_album_by_id(album_id)?;
        let missing_children = Self::get_paths_by_album_id(album_id)?
            .into_iter()
            .filter(|path| {
                Path::new(path).parent() == Some(Path::new(parent_path))
                    && !seen_paths.contains(path)
                    && !album.excludes_path(Path::new(path))
            })
            .collect::<Vec<_>>();

        let folders = Self::get_all()?;
        let mut deleted_count = 0;
        for path in missing_children {
            let descendant_prefix = format!("{}{}", path, std::path::MAIN_SEPARATOR);
            for folder in folders.iter().filter(|folder| {
                folder.album_id == album_id
                    && (folder.path == path || folder.path.starts_with(&descendant_prefix))
            }) {
                if let Some(folder_id) = folder.id {
                    for file in AFile::get_files_by_folder_id(folder_id)? {
                        if let Some(file_id) = file.id {
                            AThumb::delete(file_id)?;
                        }
                    }
                }
            }
            deleted_count += Self::delete_folder(&path)?;
        }
        Ok(deleted_count)
    }

    /// Move a folder subtree by updating its paths and album ID.
    pub fn move_folder(old_path: &str, new_album_id: i64, new_path: &str) -> Result<usize, String> {
        let conn = open_conn()?;
        let result = conn
            .execute(
                "UPDATE afolders
                SET path = CONCAT(?3, SUBSTRING(path, LENGTH(?1) + 1)), album_id = ?2
                WHERE path = ?1 OR path LIKE ?4 ESCAPE '\\'",
                params![
                    old_path,
                    new_album_id,
                    new_path,
                    subtree_like_pattern(old_path),
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// Replace an existing destination folder subtree and move the source
    /// subtree in one transaction.
    pub fn replace_moved_folder(
        old_path: &str,
        new_album_id: i64,
        new_path: &str,
    ) -> Result<usize, String> {
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let destination_pattern = subtree_like_pattern(new_path);

        let destination_folder_ids: Vec<i64> = {
            let mut stmt = tx
                .prepare("SELECT id FROM afolders WHERE path = ?1 OR path LIKE ?2 ESCAPE '\\'")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![new_path, destination_pattern], |row| row.get(0))
                .map_err(|e| e.to_string())?;
            rows.filter_map(|row| row.ok()).collect()
        };

        let mut affected_persons = HashSet::new();
        for folder_id in destination_folder_ids {
            affected_persons.extend(person_ids_for_folder_on(&tx, folder_id)?);
            tx.execute(
                "DELETE FROM afiles WHERE folder_id = ?1",
                params![folder_id],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.execute(
            "DELETE FROM afolders WHERE path = ?1 OR path LIKE ?2 ESCAPE '\\'",
            params![new_path, destination_pattern],
        )
        .map_err(|e| e.to_string())?;

        let result = tx
            .execute(
                "UPDATE afolders
                SET path = CONCAT(?3, SUBSTRING(path, LENGTH(?1) + 1)), album_id = ?2
                WHERE path = ?1 OR path LIKE ?4 ESCAPE '\\'",
                params![
                    old_path,
                    new_album_id,
                    new_path,
                    subtree_like_pattern(old_path),
                ],
        )
            .map_err(|e| e.to_string())?;
        let needs_thumbnail = reconcile_affected_persons_on(&tx, &affected_persons)?;
        tx.commit().map_err(|e| e.to_string())?;
        refresh_person_thumbnails(needs_thumbnail);
        Ok(result)
    }

    pub fn replace_copied_folder(album_id: i64, folder_path: &str) -> Result<Self, String> {
        let folder = Self::new(album_id, folder_path)?;
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let destination_pattern = subtree_like_pattern(folder_path);

        let destination_folder_ids: Vec<i64> = {
            let mut stmt = tx
                .prepare("SELECT id FROM afolders WHERE path = ?1 OR path LIKE ?2 ESCAPE '\\'")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![folder_path, destination_pattern], |row| row.get(0))
                .map_err(|e| e.to_string())?;
            rows.filter_map(|row| row.ok()).collect()
        };
        let mut affected_persons = HashSet::new();
        for folder_id in destination_folder_ids {
            affected_persons.extend(person_ids_for_folder_on(&tx, folder_id)?);
            tx.execute(
                "DELETE FROM afiles WHERE folder_id = ?1",
                params![folder_id],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.execute(
            "DELETE FROM afolders WHERE path = ?1 OR path LIKE ?2 ESCAPE '\\'",
            params![folder_path, destination_pattern],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO afolders
            (album_id, name, path, created_at, modified_at, is_favorite, is_excluded_from_search)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                folder.album_id,
                folder.name,
                folder.path,
                folder.created_at,
                folder.modified_at,
                folder.is_favorite,
                folder.is_excluded_from_search
            ],
        )
        .map_err(|e| e.to_string())?;
        let needs_thumbnail = reconcile_affected_persons_on(&tx, &affected_persons)?;
        tx.commit().map_err(|e| e.to_string())?;
        refresh_person_thumbnails(needs_thumbnail);
        Self::fetch(folder_path)?
            .ok_or_else(|| format!("Copied folder missing from DB: {}", folder_path))
    }

    /// delete a folder and all its child folders and files from db
    pub fn delete_folder(folder_path: &str) -> Result<usize, String> {
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;

        // First, get all folder IDs that will be deleted (the folder itself and all children)
        let folder_ids: Vec<i64> = {
            let mut stmt = tx
                .prepare("SELECT id FROM afolders WHERE path = ?1 OR path LIKE ?2 ESCAPE '\\'")
                .map_err(|e| e.to_string())?;

            let path_pattern = subtree_like_pattern(folder_path);
            let rows = stmt
                .query_map(params![folder_path, path_pattern], |row| row.get(0))
                .map_err(|e| e.to_string())?;

            rows.filter_map(|r| r.ok()).collect()
        };

        // Delete all files in those folders
        let mut affected_persons = HashSet::new();
        for folder_id in &folder_ids {
            affected_persons.extend(person_ids_for_folder_on(&tx, *folder_id)?);
            tx.execute(
                "DELETE FROM afiles WHERE folder_id = ?1",
                params![folder_id],
            )
            .map_err(|e| e.to_string())?;
        }

        // Delete the folders (the folder and all its children)
        let path_pattern = subtree_like_pattern(folder_path);
        let result = tx
            .execute(
                "DELETE FROM afolders WHERE path = ?1 OR path LIKE ?2 ESCAPE '\\'",
                params![folder_path, path_pattern],
        )
            .map_err(|e| e.to_string())?;

        let needs_thumbnail = reconcile_affected_persons_on(&tx, &affected_persons)?;
        tx.commit().map_err(|e| e.to_string())?;
        refresh_person_thumbnails(needs_thumbnail);
        Ok(result)
    }

    // update a column value
    pub fn update_column(
        id: i64,
        column: &str,
        value: &dyn rusqlite::ToSql,
    ) -> Result<usize, String> {
        let conn = open_conn()?;
        let query = format!("UPDATE afolders SET {} = ?1 WHERE id = ?2", column);
        let result = conn
            .execute(&query, params![value, id])
            .map_err(|e| e.to_string())?;
        Ok(result)
    }

    // get a folder's is_favorite status
    pub fn get_is_favorite(folder_path: &str) -> Result<Option<bool>, String> {
        let conn = open_conn()?;
        let result = conn
            .query_row(
                "SELECT is_favorite FROM afolders WHERE path = ?1",
                params![folder_path],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(result)
    }

    pub fn get_flags_many(paths: &[String]) -> Result<HashMap<String, (i64, bool, bool, bool)>, String> {
        let mut flags = HashMap::new();
        if paths.is_empty() {
            return Ok(flags);
        }
        let conn = open_conn()?;
        for path_chunk in paths.chunks(500) {
            let placeholders = vec!["?"; path_chunk.len()].join(", ");
            let query = format!(
                "SELECT path, id, COALESCE(is_favorite, 0), COALESCE(is_excluded_from_search, 0),
                    EXISTS(SELECT 1 FROM folder_scan_state s
                        WHERE s.folder_id = afolders.id AND s.scanner = '{}')
                FROM afolders WHERE path IN ({})",
                FolderScanState::DIRECTORY_CONTENTS, placeholders
            );
            let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(rusqlite::params_from_iter(path_chunk.iter()), |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)? != 0, row.get::<_, i64>(3)? != 0, row.get::<_, bool>(4)?))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (path, id, favorite, excluded, scanned) = row.map_err(|e| e.to_string())?;
                flags.insert(path, (id, favorite, excluded, scanned));
            }
        }
        Ok(flags)
    }

    // get a folder's is_excluded_from_search status
    pub fn get_is_excluded_from_search(folder_path: &str) -> Result<Option<bool>, String> {
        let conn = open_conn()?;
        let result = conn
            .query_row(
                "SELECT COALESCE(is_excluded_from_search, 0) FROM afolders WHERE path = ?1",
                params![folder_path],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(result)
    }

    // get all favorite folders
    pub fn get_favorite_folders() -> Result<Vec<Self>, String> {
        let conn = open_conn()?;
        let sep = std::path::MAIN_SEPARATOR.to_string().replace('\'', "''");

        let query = format!(
            "SELECT af.id, af.album_id, af.name, af.path, af.created_at, af.modified_at, af.is_favorite,
                EXISTS (
                    SELECT 1 FROM afolders xf
                    WHERE COALESCE(xf.is_excluded_from_search, 0) = 1
                    AND xf.album_id = af.album_id
                    AND (
                        af.path = xf.path
                        OR instr(af.path, xf.path || '{}') = 1
                    )
                ),
                (SELECT COUNT(*) FROM afiles a
                 WHERE a.folder_id = af.id AND {}{})
            FROM afolders af
            WHERE af.is_favorite = 1
            ORDER BY af.name",
            sep,
            AFile::live_photo_companion_exclusion_condition(),
            AFile::album_filter_sql("a")
        );

        let mut stmt = conn.prepare(query.as_str()).map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![], |row| {
                Ok(Self {
                    id: Some(row.get(0)?),
                    album_id: row.get(1)?,
                    name: row.get(2)?,
                    path: row.get(3)?,
                    created_at: row.get(4)?,
                    modified_at: row.get(5)?,
                    is_favorite: row.get(6)?,
                    is_excluded_from_search: row.get(7)?,
                    file_count: row.get(8)?,
                    has_subfolders: None,
                    is_unscanned: false,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut folders = Vec::new();
        for folder in rows {
            folders.push(folder.map_err(|e| e.to_string())?);
        }

        Ok(folders)
    }
}

fn missing_folder_roots(mut missing_paths: Vec<String>) -> Vec<String> {
    missing_paths.sort_by_key(|path| path.len());
    let mut roots = Vec::new();
    for path in missing_paths {
        if roots
            .iter()
            .any(|root: &String| {
                Path::new(&path)
                    .strip_prefix(root)
                    .ok()
                    .is_some_and(|relative| !relative.as_os_str().is_empty())
            })
        {
            continue;
        }
        roots.push(path);
    }
    roots
}

#[derive(Default, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderScanCounts {
    pub skipped_count: u64,
    pub skipped_size: u64,
    pub failed_count: u64,
    pub failed_size: u64,
}

pub struct FolderScanState;

impl FolderScanState {
    pub const DIRECTORY_CONTENTS: &'static str = "directory_contents";
    // For directory_contents, any row means a scan was attempted. This value is
    // the persisted format tag, not a rescan trigger; only -1 requests legacy totals.
    pub const DIRECTORY_CONTENTS_VERSION: i64 = 2;
    // Migration-only sentinel; newly discovered directories never receive it.
    pub const LEGACY_DIRECTORY_COUNTS: i64 = -1;

    pub fn save_counts<'a>(counts: impl IntoIterator<Item = (i64, &'a FolderScanCounts)>) -> Result<(), String> {
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO folder_scan_state
                    (folder_id, scanner, version, updated_at, skipped_count, skipped_size, failed_count, failed_size)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(folder_id, scanner) DO UPDATE SET
                    version = excluded.version, updated_at = excluded.updated_at,
                    skipped_count = excluded.skipped_count, skipped_size = excluded.skipped_size,
                    failed_count = excluded.failed_count, failed_size = excluded.failed_size
                 WHERE version != excluded.version OR skipped_count != excluded.skipped_count
                    OR skipped_size != excluded.skipped_size OR failed_count != excluded.failed_count
                    OR failed_size != excluded.failed_size"
            ).map_err(|e| e.to_string())?;
            for (folder, counts) in counts {
                stmt.execute(params![folder, Self::DIRECTORY_CONTENTS,
                    Self::DIRECTORY_CONTENTS_VERSION,
                    chrono::Utc::now().timestamp_millis(), counts.skipped_count, counts.skipped_size,
                    counts.failed_count, counts.failed_size]).map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn album_counts(album_id: i64) -> Result<FolderScanCounts, String> {
        let conn = open_conn()?;
        // Choose history once while original directories still need backfill.
        let query = format!(
            "SELECT COALESCE(MIN(s.version),0)=?3 AND COALESCE(c.last_scan_time,0)>0,
                    COALESCE(c.skipped_count,0), COALESCE(c.skipped_size,0),
                    COALESCE(c.failed_count,0), COALESCE(c.failed_size,0),
                    COALESCE(SUM(s.skipped_count),0), COALESCE(SUM(s.skipped_size),0),
                    COALESCE(SUM(s.failed_count),0), COALESCE(SUM(s.failed_size),0)
             FROM afolders b JOIN albums c ON c.id=b.album_id
             LEFT JOIN folder_scan_state s ON s.folder_id=b.id AND s.scanner=?2
             WHERE b.album_id=?1 AND {} AND NOT ({})",
            AFile::search_exclusion_condition("b"), AFile::album_folder_excluded_predicate("b", "c"),
        );
        conn.query_row(&query, params![album_id, Self::DIRECTORY_CONTENTS, Self::LEGACY_DIRECTORY_COUNTS], |row| {
            let start = if row.get::<_, bool>(0)? { 1 } else { 5 };
            Ok(FolderScanCounts {
                skipped_count: row.get(start)?, skipped_size: row.get(start + 1)?,
                failed_count: row.get(start + 2)?, failed_size: row.get(start + 3)?,
            })
        }).map_err(|e| e.to_string())
    }

    pub const DEFERRED_ALBUM: &'static str = "deferred_album";
    pub const ALBUM_FAST_SKIP_SIG: &'static str = "album_fast_skip_sig";
    pub const FAST_SKIP_SIG: &'static str = "fast_skip_sig";

    /// Persist the scan configuration signature for individual completed folders
    /// so interrupted or cancelled scans still fast-skip completed folders on resume.
    pub fn save_folder_fast_skip_sigs(
        conn: &mut Connection,
        folder_ids: &[i64],
        sig: i64,
    ) -> Result<(), String> {
        if folder_ids.is_empty() {
            return Ok(());
        }
        let now = chrono::Utc::now().timestamp_millis();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO folder_scan_state (folder_id, scanner, version, updated_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(folder_id, scanner) DO UPDATE SET
                        version = excluded.version,
                        updated_at = excluded.updated_at
                     WHERE version != excluded.version",
                )
                .map_err(|e| e.to_string())?;
            for &folder_id in folder_ids {
                stmt.execute(params![folder_id, Self::FAST_SKIP_SIG, sig, now])
                    .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Check whether the last completed album scan used the exact same scan configuration signature.
    pub fn album_fast_skip_sig_matches(
        conn: &Connection,
        album_id: i64,
        album_path: &str,
        sig: i64,
    ) -> Result<bool, String> {
        let matched: Option<i64> = conn
            .query_row(
                "SELECT s.version
                 FROM folder_scan_state s
                 JOIN afolders f ON f.id = s.folder_id
                 WHERE f.album_id = ?1 AND f.path = ?2 AND s.scanner = ?3",
                params![album_id, album_path, Self::ALBUM_FAST_SKIP_SIG],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(matched == Some(sig))
    }

    /// Persist the scan configuration signature after a complete album scan.
    pub fn save_album_fast_skip_sig(
        conn: &Connection,
        album_id: i64,
        album_path: &str,
        sig: i64,
    ) -> Result<(), String> {
        let folder_id: Option<i64> = conn
            .query_row(
                "SELECT id FROM afolders WHERE album_id = ?1 AND path = ?2",
                params![album_id, album_path],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(folder_id) = folder_id else {
            return Ok(());
        };
        conn.execute(
            "INSERT INTO folder_scan_state (folder_id, scanner, version, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(folder_id, scanner) DO UPDATE SET
                version = excluded.version,
                updated_at = excluded.updated_at",
            params![
                folder_id,
                Self::ALBUM_FAST_SKIP_SIG,
                sig,
                chrono::Utc::now().timestamp_millis()
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn defer_album(album_id: i64, path: &str) -> Result<(), String> {
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let folder = AFolder::add_to_db_with_conn(&tx, album_id, path)?;
        tx.execute(
            "INSERT INTO folder_scan_state (folder_id, scanner, version, updated_at)
             VALUES (?1, ?2, 1, ?3)",
            params![folder.id.ok_or("New folder has no id")?, Self::DEFERRED_ALBUM,
                chrono::Utc::now().timestamp_millis()],
        ).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    /// A deferred album stays on demand until its first complete album scan.
    pub fn deferred_albums() -> Result<HashSet<i64>, String> {
        let conn = open_conn()?;
        let mut stmt = conn.prepare(
            "SELECT DISTINCT a.id FROM albums a
             JOIN afolders f ON f.album_id = a.id
             JOIN folder_scan_state s ON s.folder_id = f.id
             WHERE s.scanner = ?1 AND s.version = 1 AND COALESCE(a.last_scan_time, 0) = 0"
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map([Self::DEFERRED_ALBUM], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<HashSet<_>, _>>().map_err(|e| e.to_string())
    }

    /// Only unvisited directories in deferred albums; never materialize other albums' folders.
    pub fn unvisited_deferred_folders() -> Result<HashSet<i64>, String> {
        let conn = open_conn()?;
        let mut stmt = conn.prepare(
            "SELECT f.id FROM afolders f
             WHERE f.album_id IN (
                 SELECT root.album_id FROM folder_scan_state marker
                 JOIN afolders root ON root.id=marker.folder_id
                 JOIN albums a ON a.id=root.album_id
                 WHERE marker.scanner=?1 AND marker.version=1 AND COALESCE(a.last_scan_time,0)=0
             ) AND NOT EXISTS (
                 SELECT 1 FROM folder_scan_state s WHERE s.folder_id=f.id AND s.scanner=?2
             )"
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![Self::DEFERRED_ALBUM, Self::DIRECTORY_CONTENTS], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<HashSet<_>, _>>().map_err(|e| e.to_string())
    }

    /// None means never scanned. Failures are retried on filesystem changes or explicit refresh.
    pub fn directory_scan_failed(folder_id: i64) -> Result<Option<bool>, String> {
        let conn = open_conn()?;
        conn.query_row(
            "SELECT failed_count > 0 FROM folder_scan_state WHERE folder_id=?1 AND scanner=?2",
            params![folder_id, Self::DIRECTORY_CONTENTS], |row| row.get(0),
        ).optional().map_err(|e| e.to_string())
    }

    pub const LIVE_PHOTO_PAIRING: &'static str = "live_photo_pairing";
    pub const LIVE_PHOTO_PAIRING_VERSION: i64 = 5;

    pub fn folders_needing_version(scanner: &str, version: i64) -> Result<HashSet<i64>, String> {
        let conn = open_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT f.id
                 FROM afolders f
                 LEFT JOIN folder_scan_state state
                   ON state.folder_id = f.id AND state.scanner = ?1
                 WHERE COALESCE(state.version, 0) < ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![scanner, version], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<HashSet<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn needs_version(folder_id: i64, scanner: &str, version: i64) -> Result<bool, String> {
        let conn = open_conn()?;
        let current = conn
            .query_row(
                "SELECT version FROM folder_scan_state WHERE folder_id = ?1 AND scanner = ?2",
                params![folder_id, scanner],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .unwrap_or(0);
        Ok(current < version)
    }

    pub fn mark_completed(folder_id: i64, scanner: &str, version: i64) -> Result<(), String> {
        let conn = open_conn()?;
        conn.execute(
            "INSERT INTO folder_scan_state (folder_id, scanner, version, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(folder_id, scanner) DO UPDATE SET
               version = excluded.version,
               updated_at = excluded.updated_at",
            params![
                folder_id,
                scanner,
                version,
                chrono::Utc::now().timestamp_millis()
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub(crate) type FileGps = (Option<f64>, Option<f64>, Option<f64>);

/// Define the album file struct
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct AFile {
    // e_* stores extracted source metadata, not exclusively EXIF.
    pub id: Option<i64>, // unique id (autoincrement by db)
    pub folder_id: i64,  // folder id (from folders table)

    // file basic info
    pub name: String,                 // file name
    pub name_pinyin: Option<String>,  // file name pinyin(for sort)
    pub size: i64,                    // physical file size
    #[serde(default)]
    pub companion_size: i64,
    pub file_type: Option<i64>,       // file type (0: all, 1: image, 2: video, 3: audio, 4: other)
    pub format_label: Option<String>, // normalized file format label (from file content)
    pub created_at: Option<i64>,      // file create timestamp
    pub modified_at: Option<i64>,     // file modified timestamp
    pub inode: Option<i64>,           // filesystem inode (for rename detection)
    pub taken_date: Option<i64>,      // taken date timestamp (e_date_time || modified_at)

    // Image/video properties
    pub width: Option<u32>,    // image/video width
    pub height: Option<u32>,   // image/video height
    pub duration: Option<i64>, // video duration
    pub icc_profile: Option<String>,
    pub color_space: Option<String>,
    pub bit_depth: Option<u16>,

    // extra info
    pub is_favorite: Option<bool>, // is favorite
    pub rating: Option<i32>,       // 0-5 stars
    pub culling_flag: Option<i32>, // 0: unreviewed, 1: pick, 2: reject
    pub rotate: Option<i32>,       // rotate angle (0, 90, 180, 270)
    pub comments: Option<String>,  // comments
    pub has_tags: Option<bool>,    // has tags
    pub has_faces: Option<i32>,    // has faces (0: unprocessed, 1: has faces, 2: no faces)

    // Camera and lens metadata (legacy e_* names)
    pub e_make: Option<String>,  // camera make
    pub e_model: Option<String>, // camera model
    pub e_lens_make: Option<String>,
    pub e_lens_model: Option<String>,

    // Capture metadata (legacy e_* names)
    pub e_date_time: Option<String>,
    pub e_exposure_bias: Option<String>,
    pub e_exposure_time: Option<String>,
    pub e_f_number: Option<String>,
    pub e_focal_length: Option<String>,
    pub e_iso_speed: Option<String>,
    pub e_flash: Option<String>,
    pub e_orientation: Option<u32>,

    // Descriptive metadata (effective values; may come from EXIF, IPTC or XMP)
    pub e_title: Option<String>,
    pub e_headline: Option<String>,
    pub e_description: Option<String>,
    pub e_artist: Option<String>,
    pub e_copyright: Option<String>,

    // Source software metadata
    pub e_software: Option<String>,

    // gps info
    pub gps_latitude: Option<f64>,
    pub gps_longitude: Option<f64>,
    pub gps_altitude: Option<f64>,

    // geo info (from http://www.geonames.org/)
    pub geo_name: Option<String>,   // Location name
    pub geo_admin1: Option<String>, // Administrative district 1
    pub geo_admin2: Option<String>, // Administrative district 2
    pub geo_cc: Option<String>,     // Country code

    // IPTC Core structured location metadata
    pub e_sublocation: Option<String>,
    pub e_city: Option<String>,
    pub e_state: Option<String>,
    pub e_country: Option<String>,
    pub e_country_code: Option<String>,

    // output only
    pub file_path: Option<String>,          // file path (for webview)
    pub album_id: Option<i64>,              // album id (for webview)
    pub album_name: Option<String>,         // album name (for webview)
    pub has_thumbnail: Option<bool>,        // has thumbnail (for webview)
    pub has_collections: Option<bool>,      // belongs to one or more collections
    pub has_embedding: Option<bool>,        // has embedding (for webview)
    pub last_scan_time: Option<i64>,        // last scan timestamp
    pub content_identifier: Option<String>, // Apple Live Photo content identifier
    pub media_subtype: Option<String>,      // live_photo, motion_photo, raw_jpeg_pair, ...
    pub live_photo_video_id: Option<i64>,   // paired Live Photo MOV file id
    pub live_photo_video_path: Option<String>, // paired Live Photo MOV path
    #[serde(default = "default_album_visible")]
    pub album_accessible: bool, // output-only; never controls catalog visibility
    #[serde(default = "default_album_visible")]
    pub album_visible: bool, // output-only: visibility under this album's filters
    pub motion_photo_offset: Option<i64>,   // byte offset of embedded MP4 (Android Motion Photo)
    #[serde(default)]
    pub cloud_only: bool, // online-only placeholder when last scanned
    #[serde(default)]
    pub metadata_pending: bool, // content extraction or schema backfill is pending
    #[serde(default)]
    pub edit_version_id: Option<String>,
    #[serde(default)]
    pub paired_edit_version_id: Option<String>,
    #[serde(default)]
    pub edit_dimensions: Option<[u32; 2]>,
    #[serde(default)]
    pub paired_edit_dimensions: Option<[u32; 2]>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ACollection {
    pub id: i64,
    pub name: String,
    pub sort_order: i64,
    pub count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ACollectionOrder {
    pub id: i64,
    pub sort_order: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AFileCollection {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct ACollectionSelectionCount {
    pub collection_id: i64,
    pub count: i64,
}

impl ACollection {
    fn now_ts() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0)
    }

    fn from_row(row: &rusqlite::Row) -> Result<Self, rusqlite::Error> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            sort_order: row.get(2)?,
            count: row.get(3)?,
            created_at: row.get(4)?,
            updated_at: row.get(5)?,
        })
    }

    fn ensure_exists(conn: &Connection, id: i64) -> Result<(), String> {
        let exists: Option<i64> = conn
            .query_row(
                "SELECT id FROM acollections WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        if exists.is_some() {
            Ok(())
        } else {
            Err("Collection not found".to_string())
        }
    }

    fn ensure_name_available(conn: &Connection, name: &str, exclude_id: Option<i64>) -> Result<(), String> {
        let existing: Option<i64> = conn
            .query_row(
                "SELECT id FROM acollections WHERE name = ?1 COLLATE NOCASE AND (?2 IS NULL OR id != ?2)",
                params![name, exclude_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if existing.is_some() {
            Err("A collection with this name already exists".to_string())
        } else {
            Ok(())
        }
    }

    /// Collection counts are populated lazily after explicit sidebar activation.
    pub fn list() -> Result<Vec<Self>, String> {
        let conn = open_conn()?;
        let query = "SELECT id, name, sort_order, 0 AS count, created_at, updated_at
             FROM acollections
             ORDER BY sort_order ASC, id ASC";
        let mut stmt = conn
            .prepare(query)
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map([], Self::from_row)
            .map_err(|e| e.to_string())?;
        let mut collections = Vec::new();
        for row in rows {
            collections.push(row.map_err(|e| e.to_string())?);
        }
        Ok(collections)
    }

    /// Count visible files for every collection in one grouped query.
    pub fn get_counts() -> Result<HashMap<i64, i64>, String> {
        let conn = open_conn()?;
        let query = format!(
            "SELECT cf.collection_id, COUNT(DISTINCT a.id)
             FROM acollections_files cf
             JOIN afiles a ON a.id = cf.file_id
             JOIN afolders b ON b.id = a.folder_id
             WHERE {}{} AND {}
             GROUP BY cf.collection_id",
            AFile::live_photo_companion_exclusion_condition(),
            AFile::album_filter_sql("a"),
            AFile::search_exclusion_condition("b"),
        );
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<HashMap<_, _>, _>>().map_err(|e| e.to_string())
    }

    pub fn create(name: &str) -> Result<Self, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Collection name cannot be empty".to_string());
        }

        let conn = open_conn()?;
        Self::ensure_name_available(&conn, trimmed, None)?;
        let sort_order: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM acollections",
                [],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        let now = Self::now_ts();
        conn.execute(
            "INSERT INTO acollections (name, sort_order, created_at, updated_at) VALUES (?1, ?2, ?3, ?4)",
            params![trimmed, sort_order, now, now],
        )
        .map_err(|e| e.to_string())?;

        let id = conn.last_insert_rowid();
        Self::get(id)
    }

    pub fn get(id: i64) -> Result<Self, String> {
        let conn = open_conn()?;
        conn.query_row(
            "SELECT c.id, c.name, c.sort_order, COUNT(a.id) AS count, c.created_at, c.updated_at
            FROM acollections c
            LEFT JOIN acollections_files cf ON cf.collection_id = c.id
            LEFT JOIN afiles a ON a.id = cf.file_id
                AND a.id NOT IN (
                    SELECT live_photo_video_id FROM afiles WHERE live_photo_video_id IS NOT NULL
                )
            WHERE c.id = ?1
            GROUP BY c.id",
            params![id],
            Self::from_row,
        )
        .map_err(|e| e.to_string())
    }

    pub fn rename(id: i64, name: &str) -> Result<usize, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Collection name cannot be empty".to_string());
        }

        let conn = open_conn()?;
        Self::ensure_name_available(&conn, trimmed, Some(id))?;
        let changed = conn
            .execute(
                "UPDATE acollections SET name = ?1, updated_at = ?2 WHERE id = ?3",
                params![trimmed, Self::now_ts(), id],
            )
            .map_err(|e| e.to_string())?;
        if changed == 0 {
            Err("Collection not found".to_string())
        } else {
            Ok(changed)
        }
    }

    pub fn delete(id: i64) -> Result<usize, String> {
        let conn = open_conn()?;
        let changed = conn
            .execute("DELETE FROM acollections WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        if changed == 0 {
            Err("Collection not found".to_string())
        } else {
            Ok(changed)
        }
    }

    pub fn reorder(items: Vec<ACollectionOrder>) -> Result<usize, String> {
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let now = Self::now_ts();
        let mut changed = 0;
        for item in items {
            changed += tx
                .execute(
                    "UPDATE acollections SET sort_order = ?1, updated_at = ?2 WHERE id = ?3",
                    params![item.sort_order, now, item.id],
                )
                .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(changed)
    }

    pub fn add_files(collection_id: i64, file_ids: Vec<i64>) -> Result<(Vec<i64>, Vec<i64>), String> {
        let unique_file_ids: Vec<i64> = file_ids
            .into_iter()
            .filter(|id| *id > 0)
            .collect::<HashSet<i64>>()
            .into_iter()
            .collect();
        if unique_file_ids.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }

        let mut conn = open_conn()?;
        Self::ensure_exists(&conn, collection_id)?;

        // Find which file ids already exist in this collection
        let placeholders = unique_file_ids
            .iter()
            .map(|_| "?")
            .collect::<Vec<_>>()
            .join(",");
        let existing_sql = format!(
            "SELECT file_id FROM acollections_files WHERE collection_id = ?1 AND file_id IN ({})",
            placeholders
        );
        let mut params_for_existing: Vec<Box<dyn rusqlite::types::ToSql>> =
            vec![Box::new(collection_id)];
        for id in &unique_file_ids {
            params_for_existing.push(Box::new(*id));
        }
        let existing: HashSet<i64> = {
            let mut stmt = conn.prepare(&existing_sql).map_err(|e| e.to_string())?;
            let param_refs: Vec<&dyn rusqlite::types::ToSql> =
                params_for_existing.iter().map(|p| p.as_ref()).collect();
            let rows = stmt
                .query_map(&param_refs[..], |row| row.get::<_, i64>(0))
                .map_err(|e| e.to_string())?;
            let mut set = HashSet::new();
            for row in rows {
                set.insert(row.map_err(|e| e.to_string())?);
            }
            set
        };

        let new_file_ids: Vec<i64> = unique_file_ids
            .iter()
            .filter(|id| !existing.contains(id))
            .copied()
            .collect();
        let skipped_file_ids: Vec<i64> = unique_file_ids
            .iter()
            .filter(|id| existing.contains(id))
            .copied()
            .collect();

        if new_file_ids.is_empty() {
            return Ok((Vec::new(), skipped_file_ids));
        }

        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let now = Self::now_ts();
        let mut added_file_ids = Vec::new();
        for file_id in new_file_ids {
            let added = tx
                .execute(
                    "INSERT OR IGNORE INTO acollections_files (collection_id, file_id, added_at)
                    SELECT ?1, id, ?3 FROM afiles WHERE id = ?2",
                    params![collection_id, file_id, now],
                )
                .map_err(|e| e.to_string())?;
            if added > 0 {
                added_file_ids.push(file_id);
            }
        }
        tx.execute(
            "UPDATE acollections SET updated_at = ?1 WHERE id = ?2",
            params![now, collection_id],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((added_file_ids, skipped_file_ids))
    }

    pub fn remove_files(collection_id: i64, file_ids: Vec<i64>) -> Result<usize, String> {
        let unique_file_ids: HashSet<i64> = file_ids.into_iter().filter(|id| *id > 0).collect();
        if unique_file_ids.is_empty() {
            return Ok(0);
        }

        let mut conn = open_conn()?;
        Self::ensure_exists(&conn, collection_id)?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let now = Self::now_ts();
        let mut changed = 0;
        for file_id in unique_file_ids {
            changed += tx
                .execute(
                    "DELETE FROM acollections_files WHERE collection_id = ?1 AND file_id = ?2",
                    params![collection_id, file_id],
                )
                .map_err(|e| e.to_string())?;
        }
        tx.execute(
            "UPDATE acollections SET updated_at = ?1 WHERE id = ?2",
            params![now, collection_id],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(changed)
    }

    pub fn clear(collection_id: i64) -> Result<usize, String> {
        let conn = open_conn()?;
        Self::ensure_exists(&conn, collection_id)?;
        let changed = conn
            .execute(
                "DELETE FROM acollections_files WHERE collection_id = ?1",
                params![collection_id],
            )
            .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE acollections SET updated_at = ?1 WHERE id = ?2",
            params![Self::now_ts(), collection_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(changed)
    }

    pub fn file_ids(collection_id: i64) -> Result<Vec<i64>, String> {
        let conn = open_conn()?;
        Self::ensure_exists(&conn, collection_id)?;
        let mut stmt = conn
            .prepare(
                "SELECT file_id FROM acollections_files
                WHERE collection_id = ?1
                ORDER BY added_at DESC, file_id DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![collection_id], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        let mut ids = Vec::new();
        for id in rows {
            ids.push(id.map_err(|e| e.to_string())?);
        }
        Ok(ids)
    }

    pub fn for_file(file_id: i64) -> Result<Vec<AFileCollection>, String> {
        let conn = open_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT c.id, c.name
                FROM acollections_files cf
                JOIN acollections c ON c.id = cf.collection_id
                WHERE cf.file_id = ?1
                ORDER BY c.sort_order ASC, c.id ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![file_id], |row| {
                Ok(AFileCollection {
                    id: row.get(0)?,
                    name: row.get(1)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut collections = Vec::new();
        for row in rows {
            collections.push(row.map_err(|e| e.to_string())?);
        }
        Ok(collections)
    }

    pub fn get_selection_counts(file_ids: &[i64]) -> Result<Vec<ACollectionSelectionCount>, String> {
        if file_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "CREATE TEMP TABLE IF NOT EXISTS selected_file_ids (id INTEGER PRIMARY KEY)",
            [],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM selected_file_ids", [])
            .map_err(|e| e.to_string())?;
        populate_selected_file_ids(&tx, file_ids)?;

        let counts = {
            let mut stmt = tx
                .prepare(
                    "SELECT cf.collection_id, COUNT(*)
                     FROM acollections_files cf
                     INNER JOIN selected_file_ids selected ON selected.id = cf.file_id
                     GROUP BY cf.collection_id",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |row| {
                    Ok(ACollectionSelectionCount {
                        collection_id: row.get(0)?,
                        count: row.get(1)?,
                    })
                })
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };

        tx.execute("DELETE FROM selected_file_ids", [])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(counts)
    }
}

/// Define the timeline marker struct for scrollbar markers
#[derive(Debug, Serialize, Deserialize)]
pub struct ATimeLine {
    pub year: Option<i32>,
    pub month: Option<i32>,
    pub date: Option<i32>,
    pub position: i64, // Row index in the sorted fileList
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TagFilter {
    pub ids: Vec<i64>,
    #[serde(default)]
    pub any: bool,
    /// Tags (including their subtags) that a file must not have.
    #[serde(default)]
    pub exclude: Vec<i64>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct BrowserFilters {
    pub favorite: Option<i64>,
    pub rating: Option<i64>,
    pub culling: Option<i64>,
    pub tags: Option<i64>,
    #[serde(default, rename = "ratingOp")]
    pub rating_op: String,
}

/// Define the query parameters struct for file queries
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct QueryParams {
    #[serde(default)]
    pub browser_filters: BrowserFilters,
    pub search_file_name: String, // filename and metadata text search
    pub search_file_type: i64,
    pub sort_type: i64,
    pub sort_order: i64,
    #[serde(default)]
    pub random_seed: i64,
    pub search_all_subfolders: String,
    pub search_folder: String,
    pub start_date: i64,
    pub end_date: i64,
    #[serde(default)]
    pub added_since: i64,
    pub calendar_sort: i64, // 0=taken asc … 5=modified desc (sort / 2 → column)
    #[serde(default)]
    pub folder_sort: i64, // 0=name asc, 1=name desc, 2=date asc, 3=date desc
    #[serde(default)]
    pub category_sort: i64, // 0=name asc, 1=name desc, 2=count asc, 3=count desc
    pub make: String,
    pub model: String,
    pub lens_make: String,
    pub lens_model: String,
    #[serde(default)]
    pub location_cc: Option<String>,
    #[serde(default)]
    pub location_depth: i64,
    pub location_admin1: String,
    pub location_name: String,
    pub is_favorite: bool,
    pub rating: i64,
    #[serde(default = "default_culling_flag")]
    pub culling_flag: i64,
    pub tag_id: i64,
    #[serde(default)]
    pub tag_filter: Option<TagFilter>,
    #[serde(default)]
    pub person_id: i64,
    #[serde(default)]
    pub person_group_id: i64,
    // GPS bounding box filter (e.g. for "photos in this map area")
    #[serde(default)]
    pub gps_min_lat: Option<f64>,
    #[serde(default)]
    pub gps_max_lat: Option<f64>,
    #[serde(default)]
    pub gps_min_lon: Option<f64>,
    #[serde(default)]
    pub gps_max_lon: Option<f64>,
    #[serde(default)]
    pub group_by: i64,
}

impl QueryParams {
    fn has_person_filter(&self) -> bool {
        self.person_id > 0 || self.person_group_id > 0
    }
}

fn default_culling_flag() -> i64 {
    -1
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SmartRule {
    pub id: String,
    pub field: String,
    pub operator: String,
    pub value: JsonValue,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SmartQueryParams {
    #[serde(default)]
    pub browser_filters: BrowserFilters,
    #[serde(default = "default_smart_query_version")]
    pub version: i32,
    #[serde(default = "default_smart_query_match")]
    pub r#match: String,
    #[serde(default)]
    pub rules: Vec<SmartRule>,
    #[serde(default)]
    pub favorites_only: bool,
    #[serde(default)]
    pub file_type: i64,
    pub sort_type: i64,
    pub sort_order: i64,
    #[serde(default)]
    pub random_seed: i64,
    #[serde(default)]
    pub calendar_sort: i64,
    #[serde(default)]
    pub folder_sort: i64,
    #[serde(default)]
    pub category_sort: i64,
    #[serde(default)]
    pub group_by: i64,
    #[serde(default)]
    pub gps_min_lat: Option<f64>,
    #[serde(default)]
    pub gps_max_lat: Option<f64>,
    #[serde(default)]
    pub gps_min_lon: Option<f64>,
    #[serde(default)]
    pub gps_max_lon: Option<f64>,
}

fn default_smart_query_version() -> i32 {
    1
}

fn default_smart_query_match() -> String {
    "all".to_string()
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupedQueryResult {
    pub rows: Vec<GroupedQueryRow>,
    pub groups: Vec<GroupedQueryGroup>,
    pub total_item_count: i64,
    pub total_row_count: i64,
    pub total_size: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupedQueryGroup {
    pub group_id: String,
    pub label: String,
    pub count: i64,
    pub size: i64,
    pub row_index: i64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum GroupedQueryRow {
    #[serde(rename_all = "camelCase")]
    Group {
        row_id: String,
        group_id: String,
        label: String,
        count: i64,
        size: i64,
    },
    #[serde(rename_all = "camelCase")]
    Item {
        row_id: String,
        group_id: String,
        file_index: i64,
        file: AFile,
    },
}

#[derive(Debug, Clone)]
struct QueryGroup {
    id: String,
    label: String,
    count: i64,
    size: i64,
}

const GROUP_BY_FOLDER_PATH: i64 = 1;
const GROUP_BY_DATE_DAY: i64 = 2;
const GROUP_BY_DATE_MONTH: i64 = 3;
const GROUP_BY_RATING: i64 = 4;
const GROUP_BY_LOCATION: i64 = 5;
const GROUP_BY_CAMERA: i64 = 6;
const GROUP_BY_LENS: i64 = 7;
const GROUP_BY_DATE_YEAR: i64 = 8;
const GROUP_BY_FILE_TYPE: i64 = 9;
const GROUP_BY_CULLING: i64 = 10;

/// Define the AI image search parameters struct
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ImageSearchParams {
    #[serde(default)]
    pub scope_file_ids: Option<Vec<i64>>,
    pub search_text: String,  // search image text (for AI search)
    pub file_id: Option<i64>, // file id (for similar image search)
    pub threshold: f32,       // search threshold
    #[serde(default)]
    pub file_type: i64, // file type bitmask (0=all, 1=image, 2=video, 4=raw)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryVisibleCounts {
    pub all: i64,
    pub favorite: i64,
    pub today: i64,
    pub rated: i64,
    pub unrated: i64,
    pub recently_added: i64,
    pub rating_1: i64,
    pub rating_2: i64,
    pub rating_3: i64,
    pub rating_4: i64,
    pub rating_5: i64,
    pub pick: i64,
    pub reject: i64,
    pub unreviewed: i64,
}

/// What a scan may do with a file without downloading it.
#[derive(Debug, PartialEq)]
pub(crate) enum CloudScanAction {
    /// Local file: the regular scan, which reads the content.
    Read,
    /// Local file awaiting metadata extraction: read it even if unchanged.
    ReadPending,
    /// Unknown online-only file: record what the directory entry tells us.
    InsertStub,
    /// Unchanged online-only file: only mark it as seen.
    MarkSeen,
    /// Changed online-only file: store the new size and dates, keep the rest.
    UpdateStat,
}

pub(crate) fn cloud_scan_action(cloud_only: bool, stored: Option<&AFile>, size: i64, modified: Option<i64>) -> CloudScanAction {
    match (cloud_only, stored) {
        (false, Some(file)) if file.metadata_pending => CloudScanAction::ReadPending,
        (false, _) => CloudScanAction::Read,
        (true, None) => CloudScanAction::InsertStub,
        (true, Some(file)) if file.size == size && file.modified_at == modified => CloudScanAction::MarkSeen,
        (true, Some(_)) => CloudScanAction::UpdateStat,
    }
}

pub(crate) struct MetadataRefresh {
    pub file: AFile,
    pub size_delta: i64,
    pub skipped: bool,
    pub warning: Option<String>,
}

pub(crate) struct ExtractedNewFile {
    pub(crate) folder_id: i64,
    pub(crate) file_path: String,
    pub(crate) file_type: i64,
    pub(crate) last_scan_time: i64,
    pub(crate) file: AFile,
    pub(crate) embedded_text: Option<[Option<String>; 10]>,
    pub(crate) is_cloud_stub: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ExistingScanThumb {
    pub(crate) error_code: i32,
    pub(crate) thumb_key: Option<String>,
    pub(crate) thumb_mtime: Option<i64>,
    pub(crate) thumb_size: Option<i64>,
    pub(crate) has_blob: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ExistingScanRow {
    pub(crate) id: i64,
    pub(crate) size: i64,
    pub(crate) modified_at: Option<i64>,
    pub(crate) inode: Option<i64>,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
    pub(crate) e_orientation: Option<u32>,
    pub(crate) e_date_time: Option<String>,
    pub(crate) comments: Option<String>,
    pub(crate) motion_photo_offset: Option<i64>,
    pub(crate) cloud_only: bool,
    pub(crate) metadata_pending: bool,
    pub(crate) has_embedding: bool,
    pub(crate) paired_jpeg: Option<(i64, String)>,
    pub(crate) thumb: Option<ExistingScanThumb>,
    pub(crate) xmp_fingerprint: Option<String>,
    pub(crate) xmp_dirty: i64,
    pub(crate) edit_active: Option<String>,
    pub(crate) edit_sidecar_stamp: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct PendingEmbeddingRow {
    pub file_id: i64,
    pub file_type: i64,
    pub album_id: Option<i64>,
    pub folder_path: Option<String>,
    pub name: String,
    pub thumb_data: Option<Vec<u8>>,
    pub thumb_key: Option<String>,
    pub thumb_error_code: Option<i64>,
}

impl AFile {
    pub fn get_library_visible_counts(id: Option<&str>) -> Result<LibraryVisibleCounts, String> {
        if let Some(id) = id {
            let _lease = t_storage::DbConnectionLease::acquire()?;
            let db_path = t_storage::get_library_db_path(id)?;
            let conn = Connection::open_with_flags(
                db_path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            ).map_err(|e| e.to_string())?;
            return Self::get_library_visible_counts_on(&conn);
        }
        let conn = open_conn()?;
        Self::get_library_visible_counts_on(&conn)
    }

    fn get_library_visible_counts_on(conn: &Connection) -> Result<LibraryVisibleCounts, String> {
        let today = chrono::Local::now().format("%m-%d").to_string();
        let query = format!(
            "SELECT COUNT(*),
                COALESCE(SUM(a.is_favorite=1),0),
                COALESCE(SUM(strftime('%m-%d',a.taken_date,'unixepoch','localtime')=?1),0),
                COALESCE(SUM(a.rating>0),0),
                COALESCE(SUM(a.rating=0),0),
                COALESCE(SUM(a.rating=1),0),
                COALESCE(SUM(a.rating=2),0),
                COALESCE(SUM(a.rating=3),0),
                COALESCE(SUM(a.rating=4),0),
                COALESCE(SUM(a.rating=5),0),
                COALESCE(SUM(a.culling_flag=1),0),
                COALESCE(SUM(a.culling_flag=2),0),
                COALESCE(SUM(a.culling_flag=0),0),
                COALESCE(SUM(a.added_at >= ?2),0)
             FROM afiles a JOIN afolders b ON b.id=a.folder_id
             WHERE {} AND {}{}",
            Self::search_exclusion_condition("b"),
            Self::live_photo_companion_exclusion_condition(),
            Self::album_filter_sql("a")
        );
        conn.query_row(
            &query,
            params![today, chrono::Utc::now().timestamp() - 30 * 24 * 60 * 60],
            |r| {
                Ok(LibraryVisibleCounts {
                    all: r.get(0)?,
                    favorite: r.get(1)?,
                    today: r.get(2)?,
                    rated: r.get(3)?,
                    unrated: r.get(4)?,
                    rating_1: r.get(5)?,
                    rating_2: r.get(6)?,
                    rating_3: r.get(7)?,
                    rating_4: r.get(8)?,
                    rating_5: r.get(9)?,
                    pick: r.get(10)?,
                    reject: r.get(11)?,
                    unreviewed: r.get(12)?,
                    recently_added: r.get(13)?,
                })
            },
        )
        .map_err(|e| e.to_string())
    }

    /// Exclude files whose folder path is the excluded folder itself or one of its children.
    /// The caller must pass the alias for the file's joined afolders row.
    pub(crate) fn search_exclusion_condition(folder_alias: &str) -> String {
        let sep = std::path::MAIN_SEPARATOR.to_string().replace('\'', "''");
        format!(
            "(CASE
                WHEN NOT EXISTS (
                    SELECT 1 FROM afolders
                    WHERE is_excluded_from_search = 1
                )
                THEN 1
                ELSE NOT EXISTS (
                    SELECT 1 FROM afolders xf
                    WHERE xf.is_excluded_from_search = 1
                    AND xf.album_id = {folder_alias}.album_id
                    AND (
                        {folder_alias}.path = xf.path
                        OR instr({folder_alias}.path, xf.path || '{}') = 1
                    )
                )
            END)",
            sep
        )
    }

    #[cfg(test)]
    fn new(folder_id: i64, file_path: &str, file_type: i64) -> Result<Self, String> {
        Self::new_with_raw_info(folder_id, file_path, file_type, None)
    }

    /// Catalog entry for an online-only file, built from its directory entry alone.
    fn cloud_stub(folder_id: i64, file_path: &str, file_type: i64, last_scan_time: i64) -> Result<Self, String> {
        let metadata = std::fs::metadata(file_path).map_err(|e| e.to_string())?;
        Self::cloud_stub_with_metadata(folder_id, file_path, file_type, last_scan_time, &metadata)
    }

    fn cloud_stub_with_metadata(
        folder_id: i64,
        file_path: &str,
        file_type: i64,
        last_scan_time: i64,
        metadata: &std::fs::Metadata,
    ) -> Result<Self, String> {
        let info = t_utils::FileInfo::from_metadata_and_file(file_path, metadata, None);
        Ok(Self {
            folder_id,
            name_pinyin: Some(t_utils::natural_sort_key(&info.file_name.to_lowercase())),
            name: info.file_name,
            size: info.file_size,
            file_type: Some(file_type),
            created_at: info.created,
            modified_at: info.modified,
            inode: Some(info.inode as i64),
            taken_date: info.modified,
            rating: Some(0),
            culling_flag: Some(0),
            has_tags: Some(false),
            has_faces: Some(0),
            last_scan_time: Some(last_scan_time),
            cloud_only: true,
            metadata_pending: true,
            album_accessible: true,
            album_visible: true,
            ..Default::default()
        })
    }

    /// Follow a rename without reading the file (online-only files).
    pub fn update_path(file_id: i64, file_path: &str, last_scan_time: i64) -> Result<Option<Self>, String> {
        let name = t_utils::get_file_name(file_path);
        open_conn()?.execute(
            "UPDATE afiles SET name = ?1, name_pinyin = ?2, last_scan_time = ?3, cloud_only = ?4 WHERE id = ?5",
            // A file that vanished since the walk is not online-only.
            params![name, t_utils::natural_sort_key(&name.to_lowercase()), last_scan_time, t_utils::is_cloud_only_path(file_path), file_id],
        ).map_err(|e| e.to_string())?;
        Self::get_file_info(file_id)
    }

    fn new_with_raw_info(folder_id: i64, file_path: &str, file_type: i64, raw_info: Option<t_libraw::RawInfo>) -> Result<Self, String> {
        Self::new_with_raw_info_and_status_with_metadata(folder_id, file_path, file_type, raw_info, None).map(|(file, _)| file)
    }

    fn new_with_raw_info_and_status(folder_id: i64, file_path: &str, file_type: i64, raw_info: Option<t_libraw::RawInfo>) -> Result<(Self, bool), String> {
        Self::new_with_raw_info_and_status_with_metadata(folder_id, file_path, file_type, raw_info, None)
    }

    fn read_header_prefix(file: &mut std::fs::File, file_size: u64) -> Option<Vec<u8>> {
        use std::io::Read;
        let target = (file_size as usize).min(128 * 1024);
        let mut buf = vec![0u8; target];
        let mut total = 0usize;
        while total < target {
            match file.read(&mut buf[total..]) {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return None,
            }
        }
        buf.truncate(total);
        Some(buf)
    }

    fn new_with_raw_info_and_status_with_metadata(
        folder_id: i64,
        file_path: &str,
        file_type: i64,
        raw_info: Option<t_libraw::RawInfo>,
        pre_metadata: Option<&std::fs::Metadata>,
    ) -> Result<(Self, bool), String> {
        let owned_metadata;
        let fs_metadata = match pre_metadata {
            Some(meta) => meta,
            None => {
                owned_metadata = std::fs::metadata(file_path).map_err(|e| e.to_string())?;
                &owned_metadata
            }
        };

        let raw_info = if file_type == 3 {
            raw_info.or_else(|| t_libraw::get_raw_info(file_path).ok())
        } else { None };

        // Open image/RAW files once and pre-read up to 128 KiB so FileInfo (Windows
        // file index), Motion Photo EOI detection, dimension probing, EXIF, and
        // embedded metadata all share the single handle + header buffer without
        // redundant `stat`, `File::open`, or full-file `mmap` calls.
        let (mut open_file, file_header) = if file_type == 1 || file_type == 3 {
            match std::fs::File::open(file_path) {
                Ok(mut f) => {
                    let hdr = Self::read_header_prefix(&mut f, fs_metadata.len());
                    (Some(f), hdr)
                }
                Err(_) => (None, None),
            }
        } else {
            (None, None)
        };
        let file_info =
            t_utils::FileInfo::from_metadata_and_file(file_path, fs_metadata, open_file.as_ref());

        // get dimensions and duration based on file type
        let (mut width, mut height, mut duration) = (0u32, 0u32, 0u64);

        let mut icc_profile = None;
        let mut color_space = None;
        let mut bit_depth = None;

        // Initialize metadata fields
        let mut taken_date: Option<i64> = None;
        let mut e_make: Option<String> = None;
        let mut e_model: Option<String> = None;
        let mut e_date_time: Option<String> = None;
        let mut e_software: Option<String> = None;
        let mut e_artist: Option<String> = None;
        let mut e_copyright: Option<String> = None;
        let mut e_description: Option<String> = None;
        let mut e_lens_make: Option<String> = None;
        let mut e_lens_model: Option<String> = None;
        let mut e_exposure_bias: Option<String> = None;
        let mut e_exposure_time: Option<String> = None;
        let mut e_f_number: Option<String> = None;
        let mut e_focal_length: Option<String> = None;
        let mut e_iso_speed: Option<String> = None;
        let mut e_flash: Option<String> = None;
        let mut e_orientation: Option<u32> = None;
        let mut e_title = None;
        let mut e_headline = None;
        let mut e_sublocation = None;
        let mut e_city = None;
        let mut e_state = None;
        let mut e_country = None;
        let mut e_country_code = None;
        let mut gps_latitude: Option<f64> = None;
        let mut gps_longitude: Option<f64> = None;
        let mut gps_altitude: Option<f64> = None;
        let mut content_identifier: Option<String> = None;
        let mut media_subtype: Option<String> = None;
        let mut motion_photo_offset: Option<i64> = None;

        let file_header_deref = file_header.as_deref();

        if file_type == 1
            && matches!(
                Path::new(file_path)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str(),
                "heic" | "heif" | "hif" | "jpg" | "jpeg"
            )
        {
            content_identifier = file_header_deref
                .map(Self::metadata_scan_slice)
                .and_then(crate::metadata::apple_sidecar::apple_content_identifier_from_bytes);
        }

        // Android Motion Photo: JPEG with an embedded MP4 appended after EOI.
        if file_type == 1 && t_image::is_jpeg_path(file_path) {
            // Zero records that this JPEG has been checked and is not a Motion Photo.
            // NULL is reserved for JPEGs indexed before Motion Photo support, so a
            // later rescan can detect them once.
            motion_photo_offset = Some(0);
            let detected_offset = if let Some(ref mut f) = open_file {
                crate::t_motion_photo::detect_motion_photo_from_open_file(
                    Path::new(file_path),
                    f,
                    fs_metadata.len(),
                    file_header_deref,
                )
            } else {
                crate::t_motion_photo::detect_motion_photo(Path::new(file_path))
            };
            if let Some(offset) = detected_offset {
                media_subtype = Some("motion_photo".to_string());
                motion_photo_offset = Some(offset as i64);
            }
        }

        match file_type {
            1 => {
                let (w, h) = if let Some(hdr) = file_header_deref {
                    t_image::get_image_dimensions_from_header(file_path, hdr)?
                } else {
                    t_image::get_image_dimensions(file_path)?
                };
                width = w;
                height = h;
            }
            2 => {
                let video_metadata = t_video::get_video_metadata(file_path)?;
                width = video_metadata.width;
                height = video_metadata.height;
                duration = video_metadata.duration;
                e_make = video_metadata.e_make;
                e_model = video_metadata.e_model;
                e_date_time = video_metadata.e_date_time;
                e_software = video_metadata.e_software;
                gps_latitude = video_metadata.gps_latitude;
                gps_longitude = video_metadata.gps_longitude;
                gps_altitude = video_metadata.gps_altitude;
                content_identifier = video_metadata.content_identifier;
            }
            3 => {
                let (w, h) = match raw_info.as_ref().and_then(|info| info.dimensions)
                    .filter(|(w, h)| *w > 0 && *h > 0) {
                    Some(dimensions) => dimensions,
                    None => t_image::get_raw_dimensions(file_path)?,
                };
                width = w;
                height = h;
            }
            _ => {}
        };

        let format_label = if let Some(hdr) = file_header_deref {
            if file_type == 3 {
                Some("RAW".to_string())
            } else {
                t_utils::detect_label_from_header(hdr, file_type)
            }
        } else {
            t_utils::detect_file_format_label(file_path, file_type)
        };

        let (deep, embedded_read_ok) = if matches!(file_type, 1 | 2 | 3) {
            match crate::metadata::embedded::try_read_with_header(
                Path::new(file_path),
                Some(fs_metadata),
                file_header_deref,
                open_file.as_ref(),
            ) {
                Ok(meta) => (meta, true),
                Err(_) => (Default::default(), false),
            }
        } else {
            (Default::default(), true)
        };

        if file_type == 1 || file_type == 3 {
            // Image file — reuse the pre-read header when it contains EXIF.
            // Some older JPEGs place EXIF after large APP segments (such as an
            // ICC profile), beyond this header buffer. Fall back to scanning
            // the full JPEG so their capture settings are indexed as well.
            let exif = if let Some(hdr) = file_header_deref {
                t_image::read_exif_from_bytes_permissive(hdr).or_else(|| {
                    (file_type == 1 && t_image::is_jpeg_path(file_path))
                        .then(|| t_image::read_exif_permissive(file_path))
                        .flatten()
                })
            } else {
                t_image::read_exif_permissive(file_path)
            };

            // Extracts EXIF orientation field.
            // 1: Horizontal (normal)
            // 2: Mirror horizontal
            // 3: Rotate 180
            // 4: Mirror vertical
            // 5: Mirror horizontal and rotate 270 CW
            // 6: Rotate 90 CW
            // 7: Mirror horizontal and rotate 90 CW
            // 8: Rotate 270 CW
            e_orientation = exif.as_ref().and_then(|exif_data| {
                exif_data
                    .get_field(CaptureField::Orientation.exif(), In::PRIMARY)
                    .or_else(|| exif_data.fields().find(|f| f.tag == CaptureField::Orientation.exif()))
                    .and_then(|field| field.value.get_uint(0))
                    .map(|v| v as u32)
            });

            // 2. Binary Scan Fallback if still None or 1
            if e_orientation.is_none() || e_orientation == Some(1) {
                if let Some(hdr) = file_header_deref {
                    if let Some(bo) = t_image::scan_orientation_binary(hdr) {
                        e_orientation = Some(bo as u32);
                    }
                }
            }

            if e_orientation.is_none() {
                e_orientation = Some(1);
            }

            // Process flash data
            e_flash = exif.as_ref().and_then(|exif_data| {
                exif_data
                    .get_field(CaptureField::Flash.exif(), In::PRIMARY)
                    .and_then(|field| field.value.get_uint(0))
                    .map(|val| {
                        if val & 1 == 1 {
                            "Fired".to_string()
                        } else {
                            "Not fired".to_string()
                        }
                    })
            });

            // Extract GPS data
            let (lat, lon, alt) = Self::extract_gps_data(&exif);
            gps_latitude = lat;
            gps_longitude = lon;
            gps_altitude = alt;

            (e_date_time, taken_date) = Self::photo_capture_date(
                &exif, file_header_deref, &deep,
                raw_info.as_ref().and_then(|info| info.meta.timestamp), file_info.modified,
            );

            e_make = Self::get_exif_field(&exif, CaptureField::Make.exif());
            e_model = Self::get_exif_field(&exif, CaptureField::Model.exif());
            e_software = Self::get_exif_field(&exif, CaptureField::Software.exif());
            e_artist = Self::get_exif_field(&exif, CaptureField::Artist.exif());
            e_copyright = Self::get_exif_field(&exif, CaptureField::Copyright.exif());
            e_description = Self::get_exif_field(&exif, CaptureField::ImageDescription.exif());
            e_lens_make = Self::get_exif_field(&exif, CaptureField::LensMake.exif());
            e_lens_model = Self::get_exif_field(&exif, CaptureField::LensModel.exif());
            e_exposure_bias = Self::get_exif_field(&exif, CaptureField::ExposureBiasValue.exif());
            e_exposure_time = Self::get_exif_field(&exif, CaptureField::ExposureTime.exif());
            e_f_number = Self::get_exif_field(&exif, CaptureField::FNumber.exif());
            e_focal_length = Self::get_exif_field(&exif, CaptureField::FocalLength.exif());
            e_iso_speed = Self::get_exif_field(&exif, CaptureField::PhotographicSensitivity.exif());

            // The editor uses little_exif to preserve metadata. Some legacy
            // JPEGs are accepted by that reader but rejected by kamadak-exif,
            // which previously made capture settings appear only after an edit
            // was saved as a new image. Only use the same reader when
            // kamadak-exif found none of the capture settings, so a record
            // never combines partial values from two parsers.
            if t_image::is_jpeg_path(file_path)
                && e_exposure_time.is_none()
                && e_f_number.is_none()
                && e_focal_length.is_none()
                && e_iso_speed.is_none()
            {
                let capture_settings = t_image::read_capture_settings_with_little_exif(file_path);
                e_exposure_time = e_exposure_time.or(capture_settings.exposure_time);
                e_f_number = e_f_number.or(capture_settings.f_number);
                e_focal_length = e_focal_length.or(capture_settings.focal_length);
                e_iso_speed = e_iso_speed.or(capture_settings.iso_speed);
            }

            // Fallback: infer lens make from lens model prefix when LensMake is missing.
            if e_lens_make.is_none() {
                if let Some(model) = e_lens_model.as_deref() {
                    e_lens_make = t_lens::infer_lens_make(model).map(|s| s.to_string());
                }
            }

            // For RAW files, LibRaw is the primary metadata source.
            // It reads the file directly and does not rely on the embedded JPEG
            // that the permissive EXIF reader scans, so it is robust against
            // RAW files whose EXIF data is stored outside the preview image.
            if file_type == 3 {
                if let Some(meta) = raw_info.as_ref().map(|info| info.meta.clone()) {
                    if e_make.is_none() {
                        e_make = meta.make;
                    }
                    if e_model.is_none() {
                        e_model = meta.model;
                    }
                    if e_software.is_none() {
                        e_software = meta.software;
                    }
                    if e_artist.is_none() {
                        e_artist = meta.artist;
                    }
                    if e_description.is_none() {
                        e_description = meta.description;
                    }
                    if e_iso_speed.is_none() {
                        e_iso_speed = meta.iso_speed;
                    }
                    if e_exposure_time.is_none() {
                        e_exposure_time = meta.shutter;
                    }
                    if e_f_number.is_none() {
                        e_f_number = meta.aperture;
                    }
                    if e_focal_length.is_none() {
                        e_focal_length = meta.focal_len;
                    }
                    if e_flash.is_none() {
                        e_flash = meta.flash_used;
                    }
                    if e_lens_make.is_none() {
                        e_lens_make = meta.lens_make;
                    }
                    if e_lens_model.is_none() {
                        e_lens_model = meta.lens_model;
                    }
                }
            }

            // Binary String Fallback if metadata is still missing (Industry standard for tough files)
            if e_make.is_none()
                || e_model.is_none()
                || e_software.is_none()
                || e_lens_make.is_none()
                || e_lens_model.is_none()
            {
                if let Some(data) = file_header_deref {
                    let tiff_base = Self::find_tiff_base(data);
                    if e_make.is_none() {
                        e_make = Self::scrape_ascii_from_tag(data, tiff_base, 0x010f);
                    }
                    if e_model.is_none() {
                        e_model = Self::scrape_ascii_from_tag(data, tiff_base, 0x0110);
                    }
                    if e_software.is_none() {
                        e_software = Self::scrape_ascii_from_tag(data, tiff_base, 0x0131);
                    }
                    if e_lens_model.is_none() {
                        e_lens_model = Self::scrape_ascii_from_tag(data, tiff_base, 0xa434);
                    }
                    if e_lens_make.is_none() {
                        e_lens_make = Self::scrape_ascii_from_tag(data, tiff_base, 0xa433);
                    }
                    // Extra Orientation fallback for Sony MakerNotes (Tag 0x2000)
                    if e_orientation.is_none() || e_orientation == Some(1) {
                        if let Some(so) = Self::scrape_u16_from_tag(data, 0x2000) {
                            if (1..=8).contains(&so) {
                                e_orientation = Some(so as u32);
                            }
                        }
                    }
                }
            }

            if e_lens_make.is_none() {
                if let Some(model) = e_lens_model.as_deref() {
                    e_lens_make = t_lens::infer_lens_make(model).map(|s| s.to_string());
                }
            }
        }

        // Deep metadata supplements missing fields without replacing values
        // already supplied by EXIF, video probing, or LibRaw.
        if matches!(file_type, 1 | 2 | 3) {
            icc_profile = deep.icc_profile;
            color_space = deep.color_space;
            bit_depth = deep.bit_depth;
            e_make = e_make.or(deep.make);
            e_model = e_model.or(deep.model);
            e_artist = e_artist.or(deep.artist);
            e_copyright = e_copyright.or(deep.copyright);
            e_description = e_description.or(deep.description);
            e_software = e_software.or(deep.software);
            e_title = deep.title;
            e_headline = deep.headline;
            e_sublocation = deep.sublocation;
            e_city = deep.city;
            e_state = deep.state;
            e_country = deep.country;
            e_country_code = deep.country_code;
            e_lens_make = e_lens_make.or(deep.lens_make);
            e_lens_model = e_lens_model.or(deep.lens_model);
            if e_lens_make.is_none() {
                e_lens_make = e_lens_model.as_deref().and_then(t_lens::infer_lens_make).map(str::to_owned);
            }
            if file_type == 2 {
                e_date_time = e_date_time.or(deep.date);
                taken_date = e_date_time.as_deref()
                    .and_then(t_utils::meta_date_to_timestamp).or(file_info.modified);
            }
            if gps_latitude.is_none() && gps_longitude.is_none() {
                gps_latitude = deep.latitude;
                gps_longitude = deep.longitude;
            }
            gps_altitude = gps_altitude.or(deep.altitude);
        }

        let (geo_name, geo_admin1, geo_admin2, geo_cc) = Self::geocode(gps_latitude, gps_longitude);

        // RAW and TIFF dimensions already match their decoder output.
        let should_swap_dimensions_for_orientation = file_type != 3
            && !t_image::is_heic_path(file_path)
            && !t_libraw::is_tiff_path(file_path);

        let file = Self {
            id: None,
            folder_id,

            name: file_info.file_name.clone(),
            name_pinyin: Some(t_utils::natural_sort_key(
                &file_info.file_name.to_lowercase(),
            )), // natural sort key (case-insensitive, pinyin + zero-padded numbers)
            size: file_info.file_size,
            companion_size: 0,
            file_type: Some(file_type),
            format_label,
            created_at: file_info.created,
            modified_at: file_info.modified,
            inode: Some(file_info.inode as i64),

            taken_date,
            width: e_orientation
                .map(|orientation| {
                    if should_swap_dimensions_for_orientation && orientation > 4 {
                        height
                    } else {
                        width
                    }
                })
                .or(Some(width)),
            height: e_orientation
                .map(|orientation| {
                    if should_swap_dimensions_for_orientation && orientation > 4 {
                        width
                    } else {
                        height
                    }
                })
                .or(Some(height)),
            duration: Some(duration as i64),
            icc_profile,
            color_space,
            bit_depth,

            is_favorite: None,
            rating: Some(0),
            culling_flag: Some(0),
            rotate: None,
            comments: t_ai_png::extract_comment(file_path),
            has_tags: Some(false),
            has_faces: Some(0),

            e_make,
            e_model,
            e_lens_make,
            e_lens_model,
            e_date_time,
            e_exposure_bias,
            e_exposure_time,
            e_f_number,
            e_focal_length,
            e_iso_speed,
            e_flash,
            e_orientation,
            e_title,
            e_headline,
            e_description,
            e_artist,
            e_copyright,
            e_software,
            gps_latitude,
            gps_longitude,
            gps_altitude,

            geo_name,
            geo_admin1,
            geo_admin2,
            geo_cc,

            e_sublocation,
            e_city,
            e_state,
            e_country,
            e_country_code,

            file_path: None,
            album_id: None,
            album_name: None,
            has_thumbnail: None,
            has_collections: None,
            has_embedding: None,
            last_scan_time: Some(0),
            content_identifier,
            media_subtype,
            live_photo_video_id: None,
            live_photo_video_path: None,
            motion_photo_offset,
            album_accessible: true,
            album_visible: true,
            cloud_only: false,
            metadata_pending: false,
            edit_version_id: None,
            paired_edit_version_id: None,
            edit_dimensions: None,
            paired_edit_dimensions: None,
        };

        Ok((file, embedded_read_ok))
    }

    // A display date and its timestamp always come from the same valid candidate.
    fn photo_capture_date(
        exif: &Option<exif::Exif>,
        header: Option<&[u8]>,
        deep: &crate::metadata::embedded::Metadata,
        raw_timestamp: Option<i64>,
        modified: Option<i64>,
    ) -> (Option<String>, Option<i64>) {
        let tiff_base = header.and_then(Self::find_tiff_base);
        let read = |tag, binary_tag, backend: Option<&str>| {
            let parse = |date: String| t_utils::meta_date_to_timestamp(&date).map(|taken| (date, taken));
            Self::get_exif_field(exif, tag).and_then(parse)
                .or_else(|| header.and_then(|bytes| Self::scrape_ascii_from_tag(bytes, tiff_base, binary_tag)).and_then(parse))
                .or_else(|| backend.map(str::to_owned).and_then(parse))
        };
        let selected = read(CaptureField::DateTimeOriginal.exif(), 0x9003, deep.date.as_deref())
            // Preserve LibRaw's native capture timestamp ahead of weaker image dates.
            .or_else(|| raw_timestamp.and_then(|taken| {
                let local = chrono::DateTime::from_timestamp(taken, 0)?.with_timezone(&chrono::Local);
                Some((local.format("%Y:%m:%d %H:%M:%S").to_string(), taken))
            }))
            .or_else(|| read(CaptureField::DateTimeDigitized.exif(), 0x9004, deep.digitized_date.as_deref()))
            .or_else(|| read(exif::Tag::DateTime, 0x0132, None));
        match selected {
            Some((date, taken)) => (Some(date), Some(taken)),
            None => (None, modified),
        }
    }

    /// Read native capture text and timestamp without extracting dimensions or geocoding.
    /// Shared by date-organized imports and restoration after an XMP date override is removed.
    pub(crate) fn native_capture_date(
        file_path: &str,
        file_type: i64,
        raw_info: Option<&t_libraw::RawInfo>,
    ) -> Result<(Option<String>, Option<i64>), String> {
        let modified = t_utils::systemtime_to_timestamp(
            std::fs::metadata(file_path).map_err(|e| e.to_string())?.modified().ok());
        let date = if file_type == 2 {
            let date = t_video::get_video_metadata(file_path)?.e_date_time
                .or_else(|| crate::metadata::embedded::read(Path::new(file_path)).date);
            let taken = date.as_deref().and_then(t_utils::meta_date_to_timestamp).or(modified);
            (date, taken)
        } else if file_type == 1 || file_type == 3 {
            use std::io::Read;
            let header = std::fs::File::open(file_path).ok().and_then(|mut file| {
                let mut bytes = vec![0; 128 * 1024];
                file.read(&mut bytes).ok().map(|n| { bytes.truncate(n); bytes })
            });
            let exif = if let Some(bytes) = header.as_deref() {
                t_image::read_exif_from_bytes_permissive(bytes).or_else(|| {
                    (file_type == 1 && t_image::is_jpeg_path(file_path))
                        .then(|| t_image::read_exif_permissive(file_path)).flatten()
                })
            } else { t_image::read_exif_permissive(file_path) };
            let has_original = Self::get_exif_field(&exif, CaptureField::DateTimeOriginal.exif())
                .as_deref().and_then(t_utils::meta_date_to_timestamp).is_some();
            // Keep the common EXIF path cheap; use the backend only for a missing/invalid original.
            let deep = if has_original { Default::default() }
                else { crate::metadata::embedded::read(Path::new(file_path)) };
            let raw_timestamp = if file_type == 3 && !has_original {
                match raw_info {
                    Some(info) => info.meta.timestamp,
                    None => t_libraw::get_raw_meta(file_path).ok().and_then(|meta| meta.timestamp),
                }
            } else { None };
            Self::photo_capture_date(&exif, header.as_deref(), &deep, raw_timestamp, modified)
        } else { (None, modified) };
        Ok(date)
    }

    /// Read the same timestamp used by scans before deciding an import destination.
    pub fn capture_timestamp_with_raw_info(file_path: &str, file_type: i64, raw_info: Option<&t_libraw::RawInfo>) -> Result<i64, String> {
        Self::native_capture_date(file_path, file_type, raw_info)?.1
            .ok_or_else(|| format!("Could not read a date from: {}", file_path))
    }

    pub(crate) fn geocode(
        latitude: Option<f64>,
        longitude: Option<f64>,
    ) -> (Option<String>, Option<String>, Option<String>, Option<String>) {
        let Some(result) = latitude
            .zip(longitude)
            .filter(|(lat, lon)| *lat != 0.0 || *lon != 0.0)
            .and_then(|point| t_utils::GEOCODER.search(point))
        else {
            return (None, None, None, None);
        };
        (
            Some(result.record.name.to_string()),
            Some(result.record.admin1.to_string()),
            Some(result.record.admin2.to_string()),
            Some(result.record.cc.to_string()),
        )
    }

    pub(crate) fn extract_gps_data(exif: &Option<exif::Exif>) -> FileGps {
        let Some(exif_data) = exif else {
            return (None, None, None);
        };

        let lat_val = exif_data
            .get_field(CaptureField::GPSLatitude.exif(), In::PRIMARY)
            .or_else(|| exif_data.fields().find(|f| f.tag == CaptureField::GPSLatitude.exif()))
            .and_then(|f| Self::gps_rational_values(&f.value));
        let lat_ref = exif_data
            .get_field(CaptureField::GPSLatitudeRef.exif(), In::PRIMARY)
            .or_else(|| exif_data.fields().find(|f| f.tag == CaptureField::GPSLatitudeRef.exif()))
            .map(|f| f.display_value().to_string());
        let lon_val = exif_data
            .get_field(CaptureField::GPSLongitude.exif(), In::PRIMARY)
            .or_else(|| exif_data.fields().find(|f| f.tag == CaptureField::GPSLongitude.exif()))
            .and_then(|f| Self::gps_rational_values(&f.value));
        let lon_ref = exif_data
            .get_field(CaptureField::GPSLongitudeRef.exif(), In::PRIMARY)
            .or_else(|| exif_data.fields().find(|f| f.tag == CaptureField::GPSLongitudeRef.exif()))
            .map(|f| f.display_value().to_string());

        let (gps_lat, gps_lon) = if let (Some(lat_v), Some(lat_r), Some(lon_v), Some(lon_r)) =
            (lat_val, lat_ref, lon_val, lon_ref)
        {
            (
                Self::dms_to_decimal(&lat_v, &lat_r),
                Self::dms_to_decimal(&lon_v, &lon_r),
            )
        } else {
            (None, None)
        };

        let altitude = exif_data
            .get_field(CaptureField::GPSAltitude.exif(), In::PRIMARY)
            .or_else(|| exif_data.fields().find(|f| f.tag == CaptureField::GPSAltitude.exif()))
            .and_then(|field| {
                Self::gps_rational_values(&field.value).and_then(|values| values.first().copied())
            })
            .map(|alt| {
                let below_sea = exif_data
                    .get_field(Tag::GPSAltitudeRef, In::PRIMARY)
                    .or_else(|| exif_data.fields().find(|f| f.tag == Tag::GPSAltitudeRef))
                    .and_then(|field| match &field.value {
                        Value::Byte(v) => v.first().copied(),
                        Value::Short(v) => v.first().map(|&n| n as u8),
                        _ => None,
                    })
                    == Some(1);
                if below_sea { -alt.abs() } else { alt }
            });

        (gps_lat, gps_lon, altitude)
    }

    /// Reads a GPS rational field, accepting both RATIONAL (type 5) and SRATIONAL
    /// (type 10). The EXIF spec mandates RATIONAL for GPS latitude/longitude, but
    /// some vendor firmware (e.g. vivo's MediaTek camera) writes SRATIONAL, and
    /// rejecting it silently drops the whole coordinate pair.
    fn gps_rational_values(value: &Value) -> Option<Vec<f64>> {
        let values = match value {
            Value::Rational(v) => v
                .iter()
                .map(|r| r.num as f64 / r.denom as f64)
                .collect::<Vec<_>>(),
            Value::SRational(v) => v
                .iter()
                .map(|r| r.num as f64 / r.denom as f64)
                .collect::<Vec<_>>(),
            _ => return None,
        };
        // Unknown GPS values may be encoded as 0/0. SQLite stores NaN as NULL,
        // so normalize before comparing or persisting metadata.
        values.iter().all(|value| value.is_finite()).then_some(values)
    }

    /// Converts DMS (degrees, minutes, seconds) to decimal degrees.
    fn dms_to_decimal(dms: &[f64], reference: &str) -> Option<f64> {
        if dms.len() != 3 {
            return None;
        }

        let mut decimal = dms[0] + dms[1] / 60.0 + dms[2] / 3600.0;
        if !decimal.is_finite() {
            return None;
        }

        // Some writers pad or quote the hemisphere reference; normalize it before
        // deciding the sign, otherwise a south/west coordinate would stay positive.
        let reference =
            reference.trim_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace());
        if reference.starts_with('S') || reference.starts_with('W') {
            decimal = -decimal;
        }
        Some(decimal)
    }

    /// Formats DMS coordinates as a string (e.g., "40°42'45\"N").
    // fn format_dms(dms: &[exif::Rational], reference: &str) -> String {
    //     if dms.len() < 3 {
    //         return String::new();
    //     }
    //     let degrees = dms[0].num as f64 / dms[0].denom as f64;
    //     let minutes = dms[1].num as f64 / dms[1].denom as f64;
    //     let seconds = dms[2].num as f64 / dms[2].denom as f64;
    //     format!("{:.0}°{:.0}′{:.0}″{}", degrees, minutes, seconds, reference.trim())
    // }

    /// Extracts an EXIF field as a string.
    pub fn get_exif_field(exif: &Option<exif::Exif>, tag: Tag) -> Option<String> {
        let ex = exif.as_ref()?;
        let field = ex
            .get_field(tag, In::PRIMARY)
            .or_else(|| ex.fields().find(|f| f.tag == tag))?;

        let raw = match &field.value {
            Value::Ascii(vec) => {
                let mut bytes = Vec::new();
                for line in vec {
                    let cleaned: Vec<u8> = line.iter().cloned().take_while(|&b| b != 0).collect();
                    bytes.extend(cleaned);
                }
                String::from_utf8_lossy(&bytes).into_owned()
            }
            _ => field.display_value().with_unit(exif.as_ref()?).to_string(),
        };

        let cleaned = raw
            .replace(['"', '\''], "")
            .lines()
            .map(|line| {
                let mut s = line.trim().to_string();
                while let Some(last) = s.chars().last() {
                    if last.is_ascii_punctuation() && last != ')' && last != '(' {
                        s.pop();
                    } else {
                        break;
                    }
                }
                s
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");

        let final_str = cleaned.trim();
        if final_str.is_empty() {
            None
        } else {
            Some(final_str.to_string())
        }
    }

    /// Returns the exclusive end offset of JPEG pre-scan metadata segments
    /// (stopping at SOS `0xFFDA` or EOI `0xFFD9`) when `data` is a JPEG whose
    /// header fits inside `data`, or `data.len()` otherwise.
    fn metadata_scan_slice(data: &[u8]) -> &[u8] {
        if let Some((_, sos_end)) = crate::metadata::embedded::jpeg_header_status(data) {
            &data[..sos_end]
        } else {
            data
        }
    }

    fn find_4byte_pattern(data: &[u8], start: usize, end: usize, target: [u8; 4]) -> Option<usize> {
        let limit = end.min(data.len()).saturating_sub(11);
        let b0 = target[0];
        let b1 = target[1];
        let b2 = target[2];
        let b3 = target[3];
        let mut i = start;
        while i < limit {
            if data[i] == b0
                && data[i + 1] == b1
                && data[i + 2] == b2
                && data[i + 3] == b3
            {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    fn find_tiff_base(data: &[u8]) -> Option<usize> {
        let scan = Self::metadata_scan_slice(data);
        let mut i = 0usize;
        let limit = scan.len().saturating_sub(3);
        while i < limit {
            let b = scan[i];
            if (b == b'I' && scan[i + 1] == b'I' && scan[i + 2] == 0x2a && scan[i + 3] == 0x00)
                || (b == b'M' && scan[i + 1] == b'M' && scan[i + 2] == 0x00 && scan[i + 3] == 0x2a)
            {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    fn scrape_ascii_from_tag(data: &[u8], tiff_base: Option<usize>, tag_id: u16) -> Option<String> {
        let tiff_base = tiff_base?;
        let scan = Self::metadata_scan_slice(data);
        if tiff_base + 8 > scan.len() {
            return None;
        }

        let is_le = scan[tiff_base] == b'I';
        let target = if is_le {
            [(tag_id & 0xFF) as u8, (tag_id >> 8) as u8, 0x02, 0x00]
        } else {
            [(tag_id >> 8) as u8, (tag_id & 0xFF) as u8, 0x00, 0x02]
        };

        if let Some(pos) = Self::find_4byte_pattern(scan, tiff_base + 8, scan.len(), target) {
            let count = if is_le {
                u32::from_le_bytes(scan[pos + 4..pos + 8].try_into().ok()?)
            } else {
                u32::from_be_bytes(scan[pos + 4..pos + 8].try_into().ok()?)
            } as usize;

            if count > 1 && count < 256 {
                let mut start = if is_le {
                    u32::from_le_bytes(scan[pos + 8..pos + 12].try_into().ok()?)
                } else {
                    u32::from_be_bytes(scan[pos + 8..pos + 12].try_into().ok()?)
                } as usize;

                // If count <= 4, the value is stored directly in the offset field
                if count <= 4 {
                    start = pos + 8;
                } else {
                    // Offset is relative to TIFF header start
                    start += tiff_base;
                }

                if start + count <= data.len() {
                    let bytes = &data[start..start + (count - 1).min(count)]; // Skip null terminator
                    let s = String::from_utf8_lossy(bytes)
                        .trim()
                        .trim_matches('\0')
                        .trim()
                        .to_string();
                    if !s.is_empty()
                        && s.chars().all(|c| c.is_ascii_graphic() || c.is_whitespace())
                    {
                        return Some(s);
                    }
                }
            }
        }
        None
    }

    /// Helper to scrape U16 values (like Orientation) from raw bytes
    fn scrape_u16_from_tag(data: &[u8], tag_id: u16) -> Option<u16> {
        let scan = Self::metadata_scan_slice(data);
        let target_le = [(tag_id & 0xFF) as u8, (tag_id >> 8) as u8, 0x03, 0x00];
        let target_be = [(tag_id >> 8) as u8, (tag_id & 0xFF) as u8, 0x00, 0x03];

        for (is_le, target) in [(true, target_le), (false, target_be)] {
            if let Some(pos) = Self::find_4byte_pattern(scan, 0, scan.len(), target) {
                let val = if is_le {
                    u16::from_le_bytes(scan[pos + 8..pos + 10].try_into().ok()?)
                } else {
                    u16::from_be_bytes(scan[pos + 8..pos + 10].try_into().ok()?)
                };
                return Some(val);
            }
        }
        None
    }

    /// insert a file into db
    fn insert(&self) -> Result<usize, String> {
        let conn = open_conn()?;
        self.insert_with_conn(&conn)
    }

    fn insert_with_conn(&self, conn: &Connection) -> Result<usize, String> {
        let result = conn.execute(
            "INSERT INTO afiles (
                folder_id,
                name, name_pinyin, size, file_type, format_label, created_at, modified_at, inode, taken_date,
                width, height, duration, icc_profile, color_space, bit_depth,
                is_favorite, rating, rotate, comments, has_tags,
                e_make, e_model, e_lens_make, e_lens_model,
                e_date_time, e_exposure_bias, e_exposure_time, e_f_number, e_focal_length, e_iso_speed, e_flash, e_orientation,
                e_title, e_headline, e_description, e_artist, e_copyright,
                e_software,
                gps_latitude, gps_longitude, gps_altitude,
                geo_name, geo_admin1, geo_admin2, geo_cc,
                e_sublocation, e_city, e_state, e_country, e_country_code,
                last_scan_time, content_identifier, media_subtype, motion_photo_offset, cloud_only, metadata_pending, added_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32, ?33, ?34, ?35, ?36, ?37, ?38, ?39, ?40, ?41, ?42, ?43, ?44, ?45, ?46, ?47, ?48, ?49, ?50, ?51, ?52, ?53, ?54, ?55, ?56, ?57, ?58)
            ON CONFLICT(folder_id, name) DO NOTHING",
            params![
                self.folder_id,

                self.name,
                self.name_pinyin,
                self.size,
                self.file_type,
                self.format_label,
                self.created_at,
                self.modified_at,
                self.inode,
                self.taken_date,

                self.width,
                self.height,
                self.duration,
                self.icc_profile,
                self.color_space,
                self.bit_depth,

                self.is_favorite,
                self.rating,
                self.rotate,
                self.comments,
                self.has_tags,

                self.e_make,
                self.e_model,
                self.e_lens_make,
                self.e_lens_model,

                self.e_date_time,
                self.e_exposure_bias,
                self.e_exposure_time,
                self.e_f_number,
                self.e_focal_length,
                self.e_iso_speed,
                self.e_flash,
                self.e_orientation,

                self.e_title,
                self.e_headline,
                self.e_description,
                self.e_artist,
                self.e_copyright,

                self.e_software,

                self.gps_latitude,
                self.gps_longitude,
                self.gps_altitude,

                self.geo_name,
                self.geo_admin1,
                self.geo_admin2,
                self.geo_cc,

                self.e_sublocation,
                self.e_city,
                self.e_state,
                self.e_country,
                self.e_country_code,

                self.last_scan_time,
                self.content_identifier,
                self.media_subtype,
                self.motion_photo_offset,
                self.cloud_only,
                self.metadata_pending,
                chrono::Utc::now().timestamp(),
            ]
        ).map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// update a file into db
    fn update(file_id: i64, file: &Self, import_xmp: bool, embedded_read_ok: bool) -> Result<usize, String> {
        let mut conn = open_conn()?;
        Self::update_with_conn(&mut conn, file_id, file, import_xmp, embedded_read_ok)
    }

    fn update_with_conn(conn: &mut Connection, file_id: i64, file: &Self, import_xmp: bool, embedded_read_ok: bool) -> Result<usize, String> {
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("UPDATE axmp_sync_control SET paused=paused+1", []).map_err(|e| e.to_string())?;
        let preserve_iptc_location = import_xmp || !embedded_read_ok;
        let result = tx.execute(
            "UPDATE afiles SET
                name = ?1, name_pinyin = ?2, size = ?3, file_type = ?4, format_label = ?5, created_at = ?6, modified_at = ?7, inode = ?8,
                taken_date = CASE WHEN ?47 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 512) != 0 THEN taken_date ELSE ?9 END,
                width = ?10, height = ?11, duration = ?12, icc_profile = ?13, color_space = ?14, bit_depth = ?15,
                rating = ?16,
                e_make = ?17, e_model = ?18, e_lens_make = ?19, e_lens_model = ?20,
                e_date_time = CASE WHEN ?47 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 512) != 0 THEN e_date_time ELSE ?21 END,
                e_exposure_bias = ?22, e_exposure_time = ?23, e_f_number = ?24, e_focal_length = ?25, e_iso_speed = ?26, e_flash = ?27, e_orientation = ?28,
                e_title = COALESCE(e_title, NULLIF(?29, '')),
                e_headline = COALESCE(e_headline, NULLIF(?30, '')), e_description = ?31,
                e_artist = COALESCE(e_artist, NULLIF(?32, '')),
                e_copyright = COALESCE(e_copyright, NULLIF(?33, '')),
                e_software = ?34,
                gps_latitude = CASE WHEN ?47 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 1024) != 0 THEN gps_latitude ELSE ?35 END,
                gps_longitude = CASE WHEN ?47 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 1024) != 0 THEN gps_longitude ELSE ?36 END,
                gps_altitude = CASE WHEN ?47 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 1024) != 0 THEN gps_altitude ELSE ?37 END,
                geo_name = CASE WHEN ?47 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 1024) != 0 THEN geo_name ELSE ?38 END,
                geo_admin1 = CASE WHEN ?47 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 1024) != 0 THEN geo_admin1 ELSE ?39 END,
                geo_admin2 = CASE WHEN ?47 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 1024) != 0 THEN geo_admin2 ELSE ?40 END,
                geo_cc = CASE WHEN ?47 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 1024) != 0 THEN geo_cc ELSE ?41 END,
                e_sublocation = CASE WHEN ?53 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 2048) != 0 THEN e_sublocation ELSE NULLIF(?48, '') END,
                e_city = CASE WHEN ?53 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 4096) != 0 THEN e_city ELSE NULLIF(?49, '') END,
                e_state = CASE WHEN ?53 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 8192) != 0 THEN e_state ELSE NULLIF(?50, '') END,
                e_country = CASE WHEN ?53 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 16384) != 0 THEN e_country ELSE NULLIF(?51, '') END,
                e_country_code = CASE WHEN ?53 OR (COALESCE((SELECT dirty FROM axmp_imports WHERE file_id=?46), 0) & 32768) != 0 THEN e_country_code ELSE NULLIF(?52, '') END,
                last_scan_time = ?42, content_identifier = ?43, media_subtype = ?44, motion_photo_offset = ?45, metadata_pending = 0
            WHERE id = ?46",
            params![
                file.name,
                file.name_pinyin,
                file.size,
                file.file_type,
                file.format_label,
                file.created_at,
                file.modified_at,
                file.inode,
                file.taken_date,

                file.width,
                file.height,
                file.duration,
                file.icc_profile,
                file.color_space,
                file.bit_depth,

                file.rating,

                file.e_make,
                file.e_model,
                file.e_lens_make,
                file.e_lens_model,

                file.e_date_time,
                file.e_exposure_bias,
                file.e_exposure_time,
                file.e_f_number,
                file.e_focal_length,
                file.e_iso_speed,
                file.e_flash,
                file.e_orientation,

                file.e_title,
                file.e_headline,
                file.e_description,
                file.e_artist,
                file.e_copyright,

                file.e_software,

                file.gps_latitude,
                file.gps_longitude,
                file.gps_altitude,

                file.geo_name,
                file.geo_admin1,
                file.geo_admin2,
                file.geo_cc,

                file.last_scan_time,
                file.content_identifier,
                file.media_subtype,
                file.motion_photo_offset,
                file_id,
                import_xmp,
                file.e_sublocation,
                file.e_city,
                file.e_state,
                file.e_country,
                file.e_country_code,
                preserve_iptc_location,
            ]
        ).map_err(|e| e.to_string())?;
        if !import_xmp {
            tx.execute("UPDATE axmp_imports SET fingerprint=NULL WHERE file_id=?1 AND fingerprint IS NOT NULL", [file_id])
                .map_err(|e| e.to_string())?;
        }
        tx.execute("UPDATE axmp_sync_control SET paused=paused-1", []).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(result)
    }

    // delete a file from db
    pub fn delete(id: i64) -> Result<usize, String> {
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let affected_persons = person_ids_for_file_on(&tx, id)?;
        tx.execute(
            "UPDATE afiles SET media_subtype = NULL, live_photo_video_id = NULL WHERE live_photo_video_id = ?1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM athumbs WHERE file_id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        let result = tx
            .execute("DELETE FROM afiles WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        let needs_thumbnail = reconcile_affected_persons_on(&tx, &affected_persons)?;
        tx.commit().map_err(|e| e.to_string())?;
        refresh_person_thumbnails(needs_thumbnail);
        Ok(result)
    }

    pub fn batch_delete(ids: &[i64]) -> Result<usize, String> {
        if ids.is_empty() {
            return Ok(0);
        }

        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut deleted = 0;
        let mut affected_persons = HashSet::new();
        for &id in ids {
            affected_persons.extend(person_ids_for_file_on(&tx, id)?);
        }
        {
            let mut thumb_stmt = tx
                .prepare_cached("DELETE FROM athumbs WHERE file_id = ?1")
                .map_err(|e| e.to_string())?;
            let mut file_stmt = tx
                .prepare_cached("DELETE FROM afiles WHERE id = ?1")
                .map_err(|e| e.to_string())?;
            let mut unpair_stmt = tx.prepare_cached(
                "UPDATE afiles SET media_subtype=NULL, live_photo_video_id=NULL
                 WHERE live_photo_video_id=?1",
            ).map_err(|e| e.to_string())?;
            for id in ids {
                unpair_stmt.execute(params![id]).map_err(|e| e.to_string())?;
                thumb_stmt.execute(params![id]).map_err(|e| e.to_string())?;
                deleted += file_stmt.execute(params![id]).map_err(|e| e.to_string())?;
            }
        }
        let needs_thumbnail = reconcile_affected_persons_on(&tx, &affected_persons)?;
        tx.commit().map_err(|e| e.to_string())?;
        refresh_person_thumbnails(needs_thumbnail);
        Ok(deleted)
    }

    pub fn update_moved_file_group(
        moved_files: &[(i64, &str)],
        replaced_file_ids: &[i64],
        new_folder_id: i64,
    ) -> Result<usize, String> {
        let mut conn = open_conn()?;
        Self::update_moved_file_group_on(&mut conn, moved_files, replaced_file_ids, new_folder_id)
    }

    fn update_moved_file_group_on(
        conn: &mut Connection,
        moved_files: &[(i64, &str)],
        replaced_file_ids: &[i64],
        new_folder_id: i64,
    ) -> Result<usize, String> {
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut updated = 0usize;

        let has_pair_cols = crate::metadata::xmp::table_has_columns(
            &tx,
            "afiles",
            &["media_subtype", "live_photo_video_id"],
        )?;
        let mut affected_persons = HashSet::new();
        for &replaced_file_id in replaced_file_ids {
            affected_persons.extend(person_ids_for_file_on(&tx, replaced_file_id)?);
        }
        {
            let mut unpair_stmt = if has_pair_cols {
                Some(
                    tx.prepare_cached(
                        "UPDATE afiles SET media_subtype=NULL, live_photo_video_id=NULL
                         WHERE live_photo_video_id=?1",
                    )
                    .map_err(|e| e.to_string())?,
                )
            } else {
                None
            };
            let mut thumb_delete_stmt = tx
                .prepare_cached("DELETE FROM athumbs WHERE file_id = ?1")
                .map_err(|e| e.to_string())?;
            let mut file_delete_stmt = tx
                .prepare_cached("DELETE FROM afiles WHERE id = ?1")
                .map_err(|e| e.to_string())?;
            for replaced_file_id in replaced_file_ids {
                if let Some(unpair_stmt) = unpair_stmt.as_mut() {
                    unpair_stmt
                        .execute(params![replaced_file_id])
                        .map_err(|e| e.to_string())?;
                }
                thumb_delete_stmt
                    .execute(params![replaced_file_id])
                    .map_err(|e| e.to_string())?;
                file_delete_stmt
                    .execute(params![replaced_file_id])
                    .map_err(|e| e.to_string())?;
            }
        }

        {
            let mut update_stmt = tx
                .prepare_cached("UPDATE afiles SET folder_id = ?1, name = ?2, name_pinyin = ?3 WHERE id = ?4")
                .map_err(|e| e.to_string())?;
            for (file_id, path) in moved_files {
                let name = t_utils::get_file_name(path);
                updated += update_stmt
                    .execute(params![new_folder_id, name, t_utils::natural_sort_key(&name.to_lowercase()), file_id])
                    .map_err(|e| e.to_string())?;
            }
        }

        if has_pair_cols {
            // Clear any pairing whose partner is not in the destination folder.
            let mut clear_self = tx
                .prepare_cached(
                    "UPDATE afiles SET media_subtype = NULL, live_photo_video_id = NULL
                     WHERE id = ?1 AND live_photo_video_id IS NOT NULL
                       AND NOT EXISTS (SELECT 1 FROM afiles p WHERE p.id = afiles.live_photo_video_id AND p.folder_id = ?2)",
                )
                .map_err(|e| e.to_string())?;
            let mut clear_owner = tx
                .prepare_cached(
                    "UPDATE afiles SET media_subtype = NULL, live_photo_video_id = NULL
                     WHERE live_photo_video_id = ?1 AND folder_id != ?2",
                )
                .map_err(|e| e.to_string())?;
            for (file_id, _) in moved_files {
                clear_self
                    .execute(params![file_id, new_folder_id])
                    .map_err(|e| e.to_string())?;
                clear_owner
                    .execute(params![file_id, new_folder_id])
                    .map_err(|e| e.to_string())?;
            }
        }

        let needs_thumbnail = reconcile_affected_persons_on(&tx, &affected_persons)?;
        tx.commit().map_err(|e| e.to_string())?;
        refresh_person_thumbnails(needs_thumbnail);
        Ok(updated)
    }

    /// get all file IDs for a specific album
    /// Returns a map of file path to file ID
    // pub fn get_all_ids_in_album(album_id: i64) -> Result<HashMap<String, i64>, String> {
    //     let conn = open_conn()?;
    //     let mut stmt = conn
    //         .prepare(
    //             "SELECT a.id, b.path, a.name
    //             FROM afiles a
    //             JOIN afolders b ON a.folder_id = b.id
    //             WHERE b.album_id = ?1",
    //         )
    //         .map_err(|e| e.to_string())?;

    //     let rows = stmt
    //         .query_map(params![album_id], |row| {
    //             Ok((
    //                 row.get::<_, i64>(0)?,
    //                 row.get::<_, String>(1)?,
    //                 row.get::<_, String>(2)?,
    //             ))
    //         })
    //         .map_err(|e| e.to_string())?;

    //     let mut files = HashMap::new();
    //     for row in rows {
    //         if let Ok((id, folder_path, name)) = row {
    //             let full_path = t_utils::get_file_path(&folder_path, &name);
    //             files.insert(full_path, id);
    //         }
    //     }
    //     Ok(files)
    // }

    const ITEM_SIZE_SQL: &'static str =
        "a.size + COALESCE((SELECT size FROM afiles WHERE id = a.live_photo_video_id), 0)";

    fn item_size(file: &Self) -> i64 {
        file.size + file.companion_size
    }

    // Helper function to build the count SQL query
    fn build_count_query() -> String {
        "SELECT COUNT(*), SUM(a.size + COALESCE(lpv_size.size, 0))
            FROM afiles a
            LEFT JOIN afiles lpv_size ON lpv_size.id = a.live_photo_video_id
            LEFT JOIN afolders b ON a.folder_id = b.id
            LEFT JOIN albums c ON b.album_id = c.id"
            .to_string()
    }

    pub(crate) fn live_photo_companion_exclusion_condition() -> String {
        format!("a.id NOT IN (SELECT primary_file.live_photo_video_id FROM afiles primary_file
            WHERE primary_file.live_photo_video_id IS NOT NULL AND {})", Self::album_scan_predicate("primary_file"))
    }

    // build the base SQL query
    fn build_base_query() -> String {
        format!(
            "SELECT a.id, a.folder_id,
                a.name, a.name_pinyin, a.size, a.file_type, a.format_label, a.created_at, a.modified_at, a.inode, a.taken_date,
                a.width, a.height, a.duration, a.icc_profile, a.color_space, a.bit_depth,
                a.is_favorite, a.rating, a.culling_flag, a.rotate, a.comments, a.has_tags, a.has_faces,
                a.e_make, a.e_model, a.e_lens_make, a.e_lens_model,
                a.e_date_time, a.e_exposure_bias, a.e_exposure_time, a.e_f_number, a.e_focal_length, a.e_iso_speed, a.e_flash, a.e_orientation,
                a.e_title, a.e_headline, a.e_description, a.e_artist, a.e_copyright,
                a.e_software,
                a.gps_latitude, a.gps_longitude, a.gps_altitude,
                a.geo_name, a.geo_admin1, a.geo_admin2, a.geo_cc,
                b.path,
                c.id AS album_id,
                c.name AS album_name,
                (SELECT 1 FROM athumbs t WHERE t.file_id = a.id LIMIT 1) AS has_thumbnail,
                (SELECT 1 FROM acollections_files cf WHERE cf.file_id = a.id LIMIT 1) AS has_collections,
                CASE WHEN a.embeds IS NOT NULL THEN 1 ELSE 0 END AS has_embedding,
                a.last_scan_time,
                a.content_identifier,
                a.media_subtype,
                a.live_photo_video_id,
                lpf.path AS live_photo_video_folder,
                {} AS album_visible,
                a.motion_photo_offset,
                a.cloud_only,
                a.metadata_pending,
                COALESCE(lpv.size, 0),
                lpv.name AS live_photo_video_name,
                a.e_sublocation,
                a.e_city,
                a.e_state,
                a.e_country,
                a.e_country_code,
                json_extract(ed.active, '$.version.id') AS edit_version_id,
                json_extract(ped.active, '$.version.id') AS paired_edit_version_id,
                json_extract(ed.active, '$.version.outputSize') AS edit_dimensions,
                json_extract(ped.active, '$.version.outputSize') AS paired_edit_dimensions
            FROM afiles a
            LEFT JOIN afolders b ON a.folder_id = b.id
            LEFT JOIN albums c ON b.album_id = c.id
            LEFT JOIN afiles lpv ON a.live_photo_video_id = lpv.id
            LEFT JOIN afolders lpf ON lpv.folder_id = lpf.id
            LEFT JOIN aimage_edits ed ON ed.file_id = a.id
            LEFT JOIN aimage_edits ped ON ped.file_id = a.live_photo_video_id AND a.media_subtype = 'raw_jpeg_pair'",
            Self::album_joined_filter_predicate("a", "b", "c")
        )
    }

    // Function to construct `Self` from a database row
    fn from_row(row: &rusqlite::Row) -> Result<Self, rusqlite::Error> {
        Ok(Self {
            id: Some(row.get(0)?),
            folder_id: row.get(1)?,

            name: row.get(2)?,
            name_pinyin: row.get(3)?,
            size: row.get(4)?,
            companion_size: row.get(64)?,
            file_type: row.get(5)?,
            format_label: row.get(6)?,
            created_at: row.get(7)?,
            modified_at: row.get(8)?,
            inode: row.get(9)?,
            taken_date: row.get(10)?,

            width: row.get(11)?,
            height: row.get(12)?,
            duration: row.get(13)?,
            icc_profile: row.get(14)?,
            color_space: row.get(15)?,
            bit_depth: row.get(16)?,

            is_favorite: row.get(17)?,
            rating: row.get(18)?,
            culling_flag: row.get(19)?,
            rotate: row.get(20)?,
            comments: row.get(21)?,
            has_tags: row.get(22)?,
            has_faces: row.get::<_, Option<i32>>(23)?,

            e_make: row.get(24)?,
            e_model: row.get(25)?,
            e_lens_make: row.get(26)?,
            e_lens_model: row.get(27)?,

            e_date_time: row.get(28)?,
            e_exposure_bias: row.get(29)?,
            e_exposure_time: row.get(30)?,
            e_f_number: row.get(31)?,
            e_focal_length: row.get(32)?,
            e_iso_speed: row.get(33)?,
            e_flash: row.get(34)?,
            e_orientation: row.get(35)?,

            e_title: row.get(36)?,
            e_headline: row.get(37)?,
            e_description: row.get(38)?,
            e_artist: row.get(39)?,
            e_copyright: row.get(40)?,

            e_software: row.get(41)?,

            gps_latitude: row.get(42)?,
            gps_longitude: row.get(43)?,
            gps_altitude: row.get(44)?,

            geo_name: row.get(45)?,
            geo_admin1: row.get(46)?,
            geo_admin2: row.get(47)?,
            geo_cc: row.get(48)?,

            e_sublocation: row.get(66)?,
            e_city: row.get(67)?,
            e_state: row.get(68)?,
            e_country: row.get(69)?,
            e_country_code: row.get(70)?,

            file_path: Some(t_utils::get_file_path(
                row.get::<_, String>(49)?.as_str(),
                row.get::<_, String>(2)?.as_str(),
            )),
            album_id: row.get(50)?,
            album_name: row.get(51)?,
            has_thumbnail: row.get::<_, Option<i64>>(52)?.map(|v| v == 1),
            has_collections: row.get::<_, Option<i64>>(53)?.map(|v| v == 1),
            has_embedding: row.get::<_, Option<i64>>(54)?.map(|v| v == 1),
            last_scan_time: row.get(55)?,
            content_identifier: row.get(56)?,
            media_subtype: row.get(57)?,
            live_photo_video_id: row.get(58)?,
            live_photo_video_path: row.get::<_, Option<String>>(59)?
                .zip(row.get::<_, Option<String>>(65)?)
                .map(|(folder, name)| t_utils::get_file_path(&folder, &name)),
            album_accessible: row.get::<_, Option<i64>>(50)?.is_none_or(t_utils::album_accessible),
            album_visible: row.get(60)?,
            motion_photo_offset: row.get(61)?,
            cloud_only: row.get(62)?,
            metadata_pending: row.get(63)?,
            edit_version_id: row.get("edit_version_id").unwrap_or_default(),
            paired_edit_version_id: row.get("paired_edit_version_id").unwrap_or_default(),
            edit_dimensions: row.get::<_, Option<String>>("edit_dimensions").ok().flatten().and_then(|v| serde_json::from_str(&v).ok()),
            paired_edit_dimensions: row.get::<_, Option<String>>("paired_edit_dimensions").ok().flatten().and_then(|v| serde_json::from_str(&v).ok()),
        })
    }

    // query the count and sum by sql
    fn query_count_and_sum(
        sql: &str,
        params: &[&dyn rusqlite::ToSql],
    ) -> Result<(i64, i64), String> {
        let conn = open_conn()?;
        let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;

        let result = stmt
            .query_row(params, |row| {
                let count: i64 = row.get(0)?;
                let sum: i64 = row.get(1).unwrap_or(0); // Handles NULL from SUM
                Ok((count, sum))
            })
            .map_err(|e| e.to_string())?;

        Ok(result)
    }

    /// query files by sql
    fn query_files(sql: &str, params: &[&dyn rusqlite::ToSql]) -> Result<Vec<Self>, String> {
        let conn = open_conn()?;

        let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params, Self::from_row)
            .map_err(|e| e.to_string())?;

        let mut files = Vec::new();
        for file in rows {
            files.push(file.map_err(|e| e.to_string())?);
        }

        Ok(files)
    }

    fn query_file_ids(sql: &str, params: &[&dyn rusqlite::ToSql]) -> Result<Vec<i64>, String> {
        let conn = open_conn()?;
        let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params, |row| row.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;

        let mut ids = Vec::new();
        for id in rows {
            ids.push(id.map_err(|e| e.to_string())?);
        }
        Ok(ids)
    }

    fn append_condition(where_clause: String, condition: &str) -> String {
        if where_clause.trim().is_empty() {
            format!(" WHERE {}", condition)
        } else {
            format!("{} AND {}", where_clause, condition)
        }
    }

    pub fn get_collection_count_and_sum(
        collection_id: i64,
        params: &QueryParams,
    ) -> Result<(i64, i64), String> {
        let (joins, where_clause, sql_params) = Self::build_search_query_parts(params);
        let where_clause = Self::append_condition(where_clause, "cf.collection_id = ?");
        let collection_join = " INNER JOIN acollections_files cf ON a.id = cf.file_id";

        let sql = if params.has_person_filter() {
            format!(
                "SELECT COUNT(*), SUM(size) FROM (SELECT a.id, {item_size} AS size FROM afiles a
                LEFT JOIN afolders b ON a.folder_id = b.id
                LEFT JOIN albums c ON b.album_id = c.id
                {}{}{} GROUP BY a.id)",
                collection_join, joins, where_clause,
                item_size = Self::ITEM_SIZE_SQL
            )
        } else {
            format!(
                "{}{}{}{}",
                Self::build_count_query(),
                collection_join,
                joins,
                where_clause
            )
        };

        let mut final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        final_params.push(&collection_id);
        Self::query_count_and_sum(&sql, &final_params)
    }

    pub fn get_collection_files(
        collection_id: i64,
        params: &QueryParams,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<Self>, String> {
        let (joins, where_clause, sql_params) = Self::build_search_query_parts(params);
        let where_clause = Self::append_condition(where_clause, "cf.collection_id = ?");

        let mut query = Self::build_base_query();
        query.push_str(" INNER JOIN acollections_files cf ON a.id = cf.file_id");
        query.push_str(&joins);
        query.push_str(&where_clause);

        if params.has_person_filter() {
            query.push_str(" GROUP BY a.id");
        }

        query.push_str(&format!(" ORDER BY {}", Self::build_order_clause(params)));
        query.push_str(" LIMIT ? OFFSET ?");

        let mut final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        final_params.push(&collection_id);
        final_params.push(&limit);
        final_params.push(&offset);
        Self::query_files(&query, &final_params)
    }

    fn query_collection_groups(
        collection_id: i64,
        params: &QueryParams,
    ) -> Result<Vec<QueryGroup>, String> {
        let Some((group_id_expr, sort_expr)) =
            Self::group_key_and_sort_expr(params.group_by, params.calendar_sort)
        else {
            return Ok(Vec::new());
        };
        let (joins, where_clause, sql_params) = Self::build_search_query_parts(params);
        let where_clause = Self::append_condition(where_clause, "cf.collection_id = ?");
        let sql = format!(
            "SELECT group_id, group_id AS label, COUNT(*), COALESCE(SUM(size), 0)
             FROM (
                SELECT DISTINCT a.id, {item_size} AS size, {group_id_expr} AS group_id, {sort_expr} AS group_sort
                FROM afiles a
                LEFT JOIN afolders b ON a.folder_id = b.id
                LEFT JOIN albums c ON b.album_id = c.id
                INNER JOIN acollections_files cf ON a.id = cf.file_id
                {joins}{where_clause}
             )
             GROUP BY group_id
             ORDER BY {}",
            Self::group_order_clause(params),
            item_size = Self::ITEM_SIZE_SQL
        );
        let mut final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        final_params.push(&collection_id);
        let conn = open_conn()?;
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(&final_params[..], |row| {
                Ok(QueryGroup {
                    id: row.get(0)?,
                    label: row.get(1)?,
                    count: row.get(2)?,
                    size: row.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut groups = Vec::new();
        for group in rows {
            groups.push(group.map_err(|e| e.to_string())?);
        }
        Ok(groups)
    }

    fn get_collection_files_in_group(
        collection_id: i64,
        params: &QueryParams,
        group_id: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<Self>, String> {
        if limit <= 0 {
            return Ok(Vec::new());
        }
        let Some((group_id_expr, _)) =
            Self::group_key_and_sort_expr(params.group_by, params.calendar_sort)
        else {
            return Ok(Vec::new());
        };
        let (joins, where_clause, sql_params) = Self::build_search_query_parts(params);
        let where_clause = Self::append_condition(where_clause, "cf.collection_id = ?");

        let mut query = Self::build_base_query();
        query.push_str(" INNER JOIN acollections_files cf ON a.id = cf.file_id");
        query.push_str(&joins);
        query.push_str(&where_clause);
        query.push_str(&format!(" AND {} = ?", group_id_expr));
        query.push_str(" GROUP BY a.id");
        query.push_str(&format!(" ORDER BY {}", Self::build_order_clause(params)));
        query.push_str(" LIMIT ? OFFSET ?");

        let group_id = group_id.to_string();
        let mut final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        final_params.push(&collection_id);
        final_params.push(&group_id);
        final_params.push(&limit);
        final_params.push(&offset);
        Self::query_files(&query, &final_params)
    }

    pub fn get_collection_grouped_query_rows(
        collection_id: i64,
        params: &QueryParams,
        offset: i64,
        limit: i64,
    ) -> Result<GroupedQueryResult, String> {
        let groups = Self::query_collection_groups(collection_id, params)?;
        Self::build_grouped_query_result(
            groups,
            offset,
            limit,
            |group, group_file_offset, group_file_limit| {
                Self::get_collection_files_in_group(
                    collection_id,
                    params,
                    &group.id,
                    group_file_offset,
                    group_file_limit,
                )
            },
        )
    }

    pub fn get_collection_group_file_ids(
        collection_id: i64,
        params: &QueryParams,
        group_id: &str,
    ) -> Result<Vec<i64>, String> {
        let Some((group_id_expr, _)) =
            Self::group_key_and_sort_expr(params.group_by, params.calendar_sort)
        else {
            return Ok(Vec::new());
        };
        let (joins, where_clause, sql_params) = Self::build_search_query_parts(params);
        let where_clause = Self::append_condition(where_clause, "cf.collection_id = ?");
        let query = format!(
            "SELECT a.id
             FROM afiles a
             LEFT JOIN afolders b ON a.folder_id = b.id
             LEFT JOIN albums c ON b.album_id = c.id
             INNER JOIN acollections_files cf ON a.id = cf.file_id
             {joins}{where_clause} AND {group_id_expr} = ?
             GROUP BY a.id
             ORDER BY {}",
            Self::build_order_clause(params)
        );
        let group_id = group_id.to_string();
        let mut final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        final_params.push(&collection_id);
        final_params.push(&group_id);
        Self::query_file_ids(&query, &final_params)
    }

    pub fn get_collection_query_file_ids(
        collection_id: i64,
        params: &QueryParams,
    ) -> Result<Vec<i64>, String> {
        let (joins, where_clause, sql_params) = Self::build_search_query_parts(params);
        let where_clause = Self::append_condition(where_clause, "cf.collection_id = ?");
        let query = format!(
            "SELECT a.id
             FROM afiles a
             LEFT JOIN afolders b ON a.folder_id = b.id
             LEFT JOIN albums c ON b.album_id = c.id
             INNER JOIN acollections_files cf ON a.id = cf.file_id
             {joins}{where_clause}
             GROUP BY a.id
             ORDER BY {}",
            Self::build_order_clause(params)
        );
        let mut final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        final_params.push(&collection_id);
        Self::query_file_ids(&query, &final_params)
    }

    /// fetch a file info from db by folder_id and file name
    pub fn fetch(folder_id: i64, file_path: &str) -> Result<Option<Self>, String> {
        let conn = open_conn()?;
        Self::fetch_with_conn(&conn, folder_id, file_path)
    }

    pub fn fetch_ids_for_target_name(folder_id: i64, file_path: &str) -> Result<Vec<i64>, String> {
        let conn = open_conn()?;
        let name = t_utils::get_file_name(file_path);
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let sql = "SELECT id FROM afiles WHERE folder_id = ?1 AND name = ?2 COLLATE NOCASE";
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let sql = "SELECT id FROM afiles WHERE folder_id = ?1 AND name = ?2";
        let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![folder_id, name], |row| row.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn fetch_with_conn(
        conn: &Connection,
        folder_id: i64,
        file_path: &str,
    ) -> Result<Option<Self>, String> {
        let sql = format!(
            "{} WHERE a.folder_id = ?1 AND a.name = ?2",
            Self::build_base_query()
        );
        conn.query_row(
            &sql,
            params![folder_id, t_utils::get_file_name(file_path)],
            Self::from_row,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    // Browser filters support All, Images (including RAW), RAW only and Videos.
    // Other historical selections are treated as All without rewriting settings.
    fn build_browser_file_type_condition(mask: i64) -> Option<String> {
        match mask {
            2 | 4 | 5 => Self::build_file_type_condition(mask),
            _ => None,
        }
    }

    fn build_file_type_condition(mask: i64) -> Option<String> {
        if mask <= 0 {
            return None;
        }

        let mut conditions = Vec::new();
        if mask & 1 == 1 {
            conditions.push("a.file_type = 1".to_string());
        }
        if mask & 2 == 2 {
            conditions.push("a.file_type = 2".to_string());
        }
        if mask & 4 == 4 {
            conditions.push("a.file_type = 3".to_string());
        }

        if conditions.is_empty() || conditions.len() == 3 {
            None
        } else {
            Some(format!("({})", conditions.join(" OR ")))
        }
    }

    /// The scan and all query surfaces share the same exclusion rules. Retained
    /// excluded rows are protected from sweep so restoring a rule restores metadata.
    fn album_scan_predicate(alias: &str) -> String {
        Self::album_query_predicate(alias)
    }

    fn album_media_predicate(file: &str, album: &str) -> String {
        format!("(({album}.file_types & CASE {file}.file_type WHEN 1 THEN 1 WHEN 2 THEN 2 WHEN 3 THEN 4 ELSE 0 END) != 0
            AND ({file}.file_type = 2 OR IFNULL({file}.width, 0) <= 0 OR IFNULL({file}.height, 0) <= 0
                OR {file}.width >= COALESCE({album}.small_image_filter, 0)
                OR {file}.height >= COALESCE({album}.small_image_filter, 0)))")
    }

    fn album_folder_excluded_predicate(folder: &str, album: &str) -> String {
        format!("EXISTS (SELECT 1 FROM json_each({album}.excluded_folders) excluded
            WHERE replace({folder}.path, char(92), '/') = rtrim(replace({album}.path, char(92), '/'), '/') || '/' || excluded.value
            OR substr(replace({folder}.path, char(92), '/'), 1,
                length(rtrim(replace({album}.path, char(92), '/'), '/') || '/' || excluded.value || '/'))
                = rtrim(replace({album}.path, char(92), '/'), '/') || '/' || excluded.value || '/')")
    }

    // Reuse the base query's existing joins for output visibility.
    fn album_joined_filter_predicate(file: &str, folder: &str, album: &str) -> String {
        format!("({album}.id IS NOT NULL AND {} AND NOT ({}))",
            Self::album_media_predicate(file, album),
            Self::album_folder_excluded_predicate(folder, album))
    }

    // Single-folder queries should not materialize exclusions across the library.
    fn album_filter_predicate(alias: &str) -> String {
        format!("EXISTS (SELECT 1 FROM afolders scope_folder JOIN albums scope_album
            ON scope_album.id = scope_folder.album_id WHERE scope_folder.id = {alias}.folder_id AND {})",
            Self::album_joined_filter_predicate(alias, "scope_folder", "scope_album"))
    }

    fn album_query_predicate(alias: &str) -> String {
        // Materialize excluded folder IDs once per bulk query, not per file.
        format!("(EXISTS (SELECT 1 FROM afolders scope_folder JOIN albums scope_album
            ON scope_album.id = scope_folder.album_id WHERE scope_folder.id = {alias}.folder_id AND {})
            AND {alias}.folder_id NOT IN (
                SELECT excluded_folder.id FROM afolders excluded_folder JOIN albums excluded_album
                ON excluded_album.id = excluded_folder.album_id
                WHERE excluded_album.excluded_folders != '[]' AND {}))",
            Self::album_media_predicate(alias, "scope_album"),
            Self::album_folder_excluded_predicate("excluded_folder", "excluded_album"))
    }

    pub fn is_album_visible(file_id: i64) -> Result<bool, String> {
        Self::is_album_visible_on(&*open_conn()?, file_id)
    }

    fn is_album_visible_on(conn: &Connection, file_id: i64) -> Result<bool, String> {
        conn.query_row(&format!("SELECT EXISTS (SELECT 1 FROM afiles a
            JOIN afolders b ON b.id=a.folder_id JOIN albums c ON c.id=b.album_id
            WHERE a.id=?1 AND {})", Self::album_joined_filter_predicate("a", "b", "c")),
            params![file_id], |row| row.get(0)).map_err(|e| e.to_string())
    }

    fn append_album_filter(conditions: &mut Vec<String>) {
        conditions.push(Self::album_query_predicate("a"));
    }

    pub(crate) fn album_filter_sql(alias: &str) -> String {
        format!(" AND {}", Self::album_query_predicate(alias))
    }

    /// insert a file into db if not exists
    /// Returns (file, status)
    /// status: 0 - existing, 1 - new, 2 - updated
    pub fn add_to_db(
        folder_id: i64,
        file_path: &str,
        file_type: i64,
        last_scan_time: i64,
    ) -> Result<(Self, i32), String> {
        Self::add_to_db_with_raw_info(folder_id, file_path, file_type, last_scan_time, None)
    }

    /// SQL predicate for rows ready for background CLIP embedding without waiting
    /// on thumbnail generation: either a valid thumbnail already exists, or the row is
    /// a standard image format directly decodable by `preprocess_original_image_to_chw`.
    fn embedding_ready_condition() -> &'static str {
        "((t.file_id IS NOT NULL AND COALESCE(t.error_code, 0) = 0) OR (
            a.file_type = 1 AND (
                LOWER(a.name) LIKE '%.jpg'
                OR LOWER(a.name) LIKE '%.jpeg'
                OR LOWER(a.name) LIKE '%.png'
                OR LOWER(a.name) LIKE '%.webp'
                OR LOWER(a.name) LIKE '%.bmp'
                OR LOWER(a.name) LIKE '%.gif'
                OR LOWER(a.name) LIKE '%.tif'
                OR LOWER(a.name) LIKE '%.tiff'
            )
        ))"
    }

    pub(crate) fn count_pending_embeddings() -> Result<u64, String> {
        let conn = open_conn()?;
        let sql = format!(
            "SELECT COUNT(*)
             FROM afiles a
             JOIN afolders f ON f.id = a.folder_id
             LEFT JOIN athumbs t ON t.file_id = a.id
             WHERE a.embeds IS NULL
               AND a.cloud_only = 0
               AND a.file_type IN (1, 3)
               AND {}
               AND {}
               AND {}{}",
            Self::embedding_ready_condition(),
            Self::search_exclusion_condition("f"),
            Self::live_photo_companion_exclusion_condition(),
            Self::album_filter_sql("a"),
        );
        let count: i64 = conn
            .query_row(&sql, [], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        Ok(count.max(0) as u64)
    }

    pub(crate) fn fetch_pending_embedding_rows(
        after_id: i64,
        limit: i64,
    ) -> Result<Vec<PendingEmbeddingRow>, String> {
        let conn = open_conn()?;
        let sql = format!(
            "SELECT a.id, a.file_type, f.album_id, f.path, a.name, t.thumb_data, t.thumb_key, t.error_code
             FROM afiles a
             JOIN afolders f ON f.id = a.folder_id
             LEFT JOIN athumbs t ON t.file_id = a.id
             WHERE a.embeds IS NULL
               AND a.cloud_only = 0
               AND a.file_type IN (1, 3)
               AND {}
               AND {}
               AND {}{}
               AND a.id > ?1
             ORDER BY a.id ASC
             LIMIT ?2",
            Self::embedding_ready_condition(),
            Self::search_exclusion_condition("f"),
            Self::live_photo_companion_exclusion_condition(),
            Self::album_filter_sql("a"),
        );
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![after_id, limit], |row| {
                Ok(PendingEmbeddingRow {
                    file_id: row.get(0)?,
                    file_type: row.get::<_, Option<i64>>(1)?.unwrap_or(1),
                    album_id: row.get(2)?,
                    folder_path: row.get(3)?,
                    name: row.get(4)?,
                    thumb_data: row.get(5)?,
                    thumb_key: row.get(6)?,
                    thumb_error_code: row.get(7)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    #[cfg(test)]
    pub(crate) fn is_file_in_db(folder_id: i64, file_path: &str) -> Result<bool, String> {
        Ok(Self::fetch_id(folder_id, file_path)?.is_some())
    }

    /// Batch-fetch lightweight catalog, thumbnail, and sidecar state for a Phase 1 scan chunk.
    /// Returns `None` at positions whose `(folder_id, name)` is not yet in `afiles`.
    pub(crate) fn fetch_existing_scan_rows(
        conn: &Connection,
        lookups: &[(i64, String)],
    ) -> Result<Vec<Option<ExistingScanRow>>, String> {
        if lookups.is_empty() {
            return Ok(Vec::new());
        }
        let values_sql = std::iter::repeat_n("(?, ?, ?)", lookups.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "WITH lookup(idx, folder_id, name) AS (VALUES {values_sql})
             SELECT lookup.idx,
                    a.id, a.size, a.modified_at, a.inode, a.width, a.height,
                    a.e_orientation, a.e_date_time, a.comments, a.motion_photo_offset,
                    a.cloud_only, a.metadata_pending,
                    CASE WHEN a.embeds IS NOT NULL THEN 1 ELSE 0 END,
                    lpv.id, lpf.path, lpv.name,
                    t.id, t.error_code, t.thumb_key, t.thumb_mtime, t.thumb_size,
                    COALESCE(length(t.thumb_data), 0) > 0,
                    xi.fingerprint, COALESCE(xi.dirty, 0),
                    ed.active, ed.sidecar_stamp
             FROM lookup
             JOIN afiles a ON a.folder_id = lookup.folder_id AND a.name = lookup.name
             LEFT JOIN athumbs t ON t.file_id = a.id
             LEFT JOIN axmp_imports xi ON xi.file_id = a.id
             LEFT JOIN aimage_edits ed ON ed.file_id = a.id
             LEFT JOIN afiles lpv ON a.live_photo_video_id = lpv.id
                 AND a.media_subtype = 'raw_jpeg_pair' AND lpv.file_type = 1
             LEFT JOIN afolders lpf ON lpv.folder_id = lpf.id"
        );
        let mut params_vec: Vec<&dyn ToSql> = Vec::with_capacity(lookups.len() * 3);
        let indices: Vec<i64> = (0..lookups.len() as i64).collect();
        for (i, (folder_id, name)) in lookups.iter().enumerate() {
            params_vec.push(&indices[i]);
            params_vec.push(folder_id);
            params_vec.push(name);
        }

        let mut out = vec![None; lookups.len()];
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(params_vec), |row| {
                let idx = row.get::<_, i64>(0)? as usize;
                let paired_id = row.get::<_, Option<i64>>(14)?;
                let paired_folder = row.get::<_, Option<String>>(15)?;
                let paired_name = row.get::<_, Option<String>>(16)?;
                let paired_jpeg = match (paired_id, paired_folder, paired_name) {
                    (Some(id), Some(folder), Some(name)) => {
                        Some((id, t_utils::get_file_path(&folder, &name)))
                    }
                    _ => None,
                };
                let thumb_id = row.get::<_, Option<i64>>(17)?;
                let thumb = if thumb_id.is_some() {
                    Some(ExistingScanThumb {
                        error_code: row.get::<_, Option<i32>>(18)?.unwrap_or(0),
                        thumb_key: row.get(19)?,
                        thumb_mtime: row.get(20)?,
                        thumb_size: row.get(21)?,
                        has_blob: row.get::<_, Option<bool>>(22)?.unwrap_or(false),
                    })
                } else {
                    None
                };
                Ok((
                    idx,
                    ExistingScanRow {
                        id: row.get(1)?,
                        size: row.get(2)?,
                        modified_at: row.get(3)?,
                        inode: row.get(4)?,
                        width: row.get(5)?,
                        height: row.get(6)?,
                        e_orientation: row.get(7)?,
                        e_date_time: row.get(8)?,
                        comments: row.get(9)?,
                        motion_photo_offset: row.get(10)?,
                        cloud_only: row.get(11)?,
                        metadata_pending: row.get(12)?,
                        has_embedding: row.get(13)?,
                        paired_jpeg,
                        thumb,
                        xmp_fingerprint: row.get(23)?,
                        xmp_dirty: row.get(24)?,
                        edit_active: row.get(25)?,
                        edit_sidecar_stamp: row.get(26)?,
                    },
                ))
            })
            .map_err(|e| e.to_string())?;

        for row in rows {
            let (idx, scan_row) = row.map_err(|e| e.to_string())?;
            if idx < out.len() {
                out[idx] = Some(scan_row);
            }
        }
        Ok(out)
    }

    /// Update `last_scan_time` for unchanged existing files in a single transaction.
    pub(crate) fn batch_touch_last_scan_time(
        conn: &Connection,
        file_ids: &[i64],
        last_scan_time: i64,
    ) -> Result<(), String> {
        if file_ids.is_empty() {
            return Ok(());
        }
        conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
        let update_res = (|| -> Result<(), String> {
            for chunk in file_ids.chunks(500) {
                let placeholders = std::iter::repeat_n("?", chunk.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "UPDATE afiles SET last_scan_time = ? WHERE id IN ({placeholders})"
                );
                let mut params_vec: Vec<&dyn ToSql> = Vec::with_capacity(chunk.len() + 1);
                params_vec.push(&last_scan_time);
                for id in chunk {
                    params_vec.push(id);
                }
                conn.execute(&sql, params_from_iter(params_vec))
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        match update_res {
            Ok(()) => conn.execute_batch("COMMIT").map_err(|e| e.to_string()),
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    /// Update `last_scan_time` for all files in unchanged folders in a single transaction.
    pub(crate) fn batch_touch_last_scan_time_by_folders(
        conn: &Connection,
        folder_ids: &[i64],
        last_scan_time: i64,
    ) -> Result<(), String> {
        if folder_ids.is_empty() {
            return Ok(());
        }
        conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
        let update_res = (|| -> Result<(), String> {
            for chunk in folder_ids.chunks(500) {
                let placeholders = std::iter::repeat_n("?", chunk.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "UPDATE afiles SET last_scan_time = ? WHERE folder_id IN ({placeholders})"
                );
                let mut params_vec: Vec<&dyn ToSql> = Vec::with_capacity(chunk.len() + 1);
                params_vec.push(&last_scan_time);
                for id in chunk {
                    params_vec.push(id);
                }
                conn.execute(&sql, params_from_iter(params_vec))
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        match update_res {
            Ok(()) => conn.execute_batch("COMMIT").map_err(|e| e.to_string()),
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    /// Pure read-only metadata extraction for a brand-new file during Phase 1 scan.
    /// Safe to run on parallel background worker threads without holding any DB lock.
    pub(crate) fn extract_new_file_for_scan(
        folder_id: i64,
        file_path: &str,
        file_type: i64,
        last_scan_time: i64,
    ) -> Result<ExtractedNewFile, String> {
        let metadata = std::fs::metadata(file_path).map_err(|e| e.to_string())?;
        if t_utils::is_cloud_only(&metadata) {
            return Ok(ExtractedNewFile {
                folder_id,
                file_path: file_path.to_string(),
                file_type,
                last_scan_time,
                file: Self::cloud_stub_with_metadata(
                    folder_id,
                    file_path,
                    file_type,
                    last_scan_time,
                    &metadata,
                )?,
                embedded_text: None,
                is_cloud_stub: true,
            });
        }
        let mut new_file_struct = Self::new_with_raw_info_and_status_with_metadata(
            folder_id,
            file_path,
            file_type,
            None,
            Some(&metadata),
        )
        .map(|(file, _)| file)?;
        new_file_struct.last_scan_time = Some(last_scan_time);
        // Keep source text fields on `new_file_struct` so the batch INSERT writes
        // them directly into `afiles`, allowing InitialScan to skip per-file XMP
        // write transactions when there is no sidecar or organization metadata.
        let embedded_text = crate::metadata::xmp::is_xmp_import_enabled().then(|| [
            None,
            None,
            None,
            None,
            new_file_struct.comments.clone(),
            None,
            None,
            None,
            None,
            None,
        ]);
        Ok(ExtractedNewFile {
            folder_id,
            file_path: file_path.to_string(),
            file_type,
            last_scan_time,
            file: new_file_struct,
            embedded_text,
            is_cloud_stub: false,
        })
    }

    /// Insert a pre-extracted new file inside an active batch transaction.
    /// Does not run XMP import (which manages its own transaction).
    pub(crate) fn insert_extracted_new_file_in_tx(
        conn: &Connection,
        extracted: &mut ExtractedNewFile,
    ) -> Result<bool, String> {
        let inserted = extracted.file.insert_with_conn(conn)?;
        if inserted == 0 {
            return Ok(false);
        }
        let file_id = conn.last_insert_rowid();
        extracted.file.id = Some(file_id);
        extracted.file.file_path = Some(extracted.file_path.clone());
        extracted.file.has_thumbnail = Some(false);
        extracted.file.has_embedding = Some(false);
        Ok(true)
    }

    /// Finish post-insert XMP import outside the batch transaction so XMP
    /// writeback/merge can open its own SQLite transaction cleanly.
    pub(crate) fn finish_extracted_new_file_xmp(
        conn: &Connection,
        extracted: ExtractedNewFile,
        was_inserted: bool,
    ) -> Result<(Self, i32), String> {
        if !was_inserted {
            return Self::add_to_db(
                extracted.folder_id,
                &extracted.file_path,
                extracted.file_type,
                extracted.last_scan_time,
            );
        }
        let file_id = extracted.file.id.ok_or("Inserted file missing id")?;
        if !extracted.is_cloud_stub {
            let xmp_changed = Self::import_scanned_xmp_with_conn(
                conn,
                file_id,
                &extracted.file_path,
                crate::metadata::xmp::XmpImportMode::InitialScan,
                Some(extracted.file.e_software.as_deref()),
                extracted.embedded_text.as_ref(),
            )?;
            if xmp_changed {
                if let Some(refreshed) =
                    Self::fetch_with_conn(conn, extracted.folder_id, &extracted.file_path)?
                {
                    return Ok((refreshed, 1));
                }
            }
        }
        Ok((extracted.file, 1))
    }

    fn fetch_id(folder_id: i64, file_path: &str) -> Result<Option<i64>, String> {
        let conn = open_conn()?;
        let name = t_utils::get_file_name(file_path);
        conn.query_row(
            "SELECT id FROM afiles WHERE folder_id = ?1 AND name = ?2",
            params![folder_id, name],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn add_to_db_with_raw_info(
        folder_id: i64,
        file_path: &str,
        file_type: i64,
        last_scan_time: i64,
        raw_info: Option<t_libraw::RawInfo>,
    ) -> Result<(Self, i32), String> {
        let id = Self::fetch_id(folder_id, file_path)?;
        if let Some(id) = id {
            AThumb::with_generation_guard(id, 0, || {
                Self::add_to_db_with_raw_info_locked(
                    folder_id,
                    file_path,
                    file_type,
                    last_scan_time,
                    raw_info,
                )
            })
        } else {
            Self::add_to_db_with_raw_info_locked(
                folder_id,
                file_path,
                file_type,
                last_scan_time,
                raw_info,
            )
        }
    }

    fn add_to_db_with_raw_info_locked(
        folder_id: i64, file_path: &str, file_type: i64, last_scan_time: i64,
        raw_info: Option<t_libraw::RawInfo>,
    ) -> Result<(Self, i32), String> {
        let _xmp_scan = crate::metadata::xmp::sidecar_scan(last_scan_time);
        // Check if the file exists
        let mut existing_file = Self::fetch(folder_id, file_path)?;
        // Opening an online-only file downloads it: decide from its attributes first.
        let metadata = std::fs::metadata(file_path).map_err(|e| e.to_string())?;
        // Re-establish identity by the matched path after Relink, even for unchanged files.
        if let Some(file) = existing_file.as_mut().filter(|file| file.inode.is_none()) {
            #[cfg(unix)]
            let inode = {
                use std::os::unix::fs::MetadataExt;
                metadata.ino() as i64
            };
            #[cfg(windows)]
            let inode = t_utils::FileInfo::new(file_path)?.inode as i64;
            if inode != 0 && let Some(id) = file.id {
                Self::update_column(id, "inode", &inode)?;
                file.inode = Some(inode);
            }
        }
        let action = cloud_scan_action(
            t_utils::is_cloud_only(&metadata),
            existing_file.as_ref(),
            metadata.len() as i64,
            t_utils::systemtime_to_timestamp(metadata.modified().ok()),
        );
        let existing_id = existing_file.as_ref().and_then(|file| file.id);
        match action {
            CloudScanAction::Read => {}
            CloudScanAction::ReadPending => {
                let file_id = existing_id.ok_or("Existing DB record is missing file id")?;
                let file = Self::update_file_info(file_id, file_path, last_scan_time)?
                    .ok_or("File not found")?;
                // Metadata-only backfills retain valid thumbnails and embeddings.
                return Ok((file, 2));
            }
            CloudScanAction::InsertStub => {
                if Self::cloud_stub(folder_id, file_path, file_type, last_scan_time)?.insert()? == 0 {
                    // Lost an insert race; see the comment on the regular insert below.
                    return Self::add_to_db(folder_id, file_path, file_type, last_scan_time);
                }
                return Self::fetch(folder_id, file_path)?
                    .map(|file| (file, 1))
                    .ok_or_else(|| format!("Inserted file missing from DB: {}", file_path));
            }
            CloudScanAction::MarkSeen => {
                let file_id = existing_id.ok_or("Existing DB record is missing file id")?;
                open_conn()?.execute(
                    "UPDATE afiles SET last_scan_time = ?1, cloud_only = 1 WHERE id = ?2",
                    params![last_scan_time, file_id],
                ).map_err(|e| e.to_string())?;
                let file = existing_file.ok_or("File not found")?;
                return Ok((Self { cloud_only: true, last_scan_time: Some(last_scan_time), ..file }, 0));
            }
            CloudScanAction::UpdateStat => {
                let file_id = existing_id.ok_or("Existing DB record is missing file id")?;
                let info = t_utils::FileInfo::new(file_path)?;
                open_conn()?.execute(
                    "UPDATE afiles SET size = ?1, created_at = ?2, modified_at = ?3, last_scan_time = ?4,
                     cloud_only = 1, metadata_pending = 1 WHERE id = ?5",
                    params![info.file_size, info.created, info.modified, last_scan_time, file_id],
                ).map_err(|e| e.to_string())?;
                let file = existing_file.ok_or("File not found")?;
                // Status 0: keep the old thumbnail ([M1]); status 2 would invalidate it.
                return Ok((Self {
                    size: info.file_size, created_at: info.created, modified_at: info.modified,
                    last_scan_time: Some(last_scan_time), cloud_only: true, metadata_pending: true, ..file
                }, 0));
            }
        }
        if let Some(mut file) = existing_file {
            // The user brought the file back ("Always keep on this device").
            if file.cloud_only {
                if let Some(id) = file.id { Self::update_column(id, "cloud_only", &false)?; }
                file.cloud_only = false;
            }
            // Check the original version independently of preview availability.
            let file_info = t_utils::FileInfo::new(file_path)?;
            // Re-read legacy ISO dates using source-aware timezone handling.
            // Probe failure must not prevent marking the existing file as seen.
            if file_type == 2
                && let Some(id) = file.id
                && file.e_date_time.as_deref().and_then(t_utils::metadata_wallclock_date).is_some()
                && open_conn()?.query_row(
                    "SELECT (COALESCE(dirty, 0) & 512) = 0 FROM axmp_imports WHERE file_id = ?1",
                    [id],
                    |r| r.get::<_, bool>(0),
                ).unwrap_or(true)
                && let Some(date) = t_video::get_video_metadata(file_path).ok().and_then(|meta| meta.e_date_time)
                && let Some(taken) = t_utils::meta_date_to_timestamp(&date)
            {
                let migrate_conn = open_conn()?;
                let paused = migrate_conn
                    .execute("UPDATE axmp_sync_control SET paused = paused + 1", [])
                    .is_ok();
                let update_res = migrate_conn.execute(
                    "UPDATE afiles SET e_date_time = ?1, taken_date = ?2 WHERE id = ?3",
                    params![date, taken, id],
                );
                if paused {
                    let _ = migrate_conn.execute("UPDATE axmp_sync_control SET paused = paused - 1", []);
                }
                update_res.map_err(|e| e.to_string())?;
                file.e_date_time = Some(date);
                file.taken_date = Some(taken);
            }
            let modified = file.modified_at != file_info.modified || file.size != file_info.file_size;
            let needs_tiff_dimension_refresh = t_libraw::is_tiff_path(file_path)
                && file.e_orientation.unwrap_or(1) > 4
                && t_image::get_image_dimensions(file_path).is_ok_and(|(width, height)| {
                    file.width != Some(width) || file.height != Some(height)
                });
            // JPEGs indexed before Motion Photo support have no detection marker.
            // Recheck those files once on their next album scan.
            let needs_motion_photo_detection = file_type == 1
                && t_image::is_jpeg_path(file_path)
                && file.motion_photo_offset.is_none();

            if needs_motion_photo_detection
                && !modified
                && !needs_tiff_dimension_refresh
            {
                Self::refresh_motion_photo_detection(&mut file, file_path, last_scan_time)?;
                return Ok((file, 2));
            }

            if modified || needs_tiff_dimension_refresh {
                if let Some(file_id) = file.id {
                    if let Some(mut updated_file) =
                        Self::update_file_info(file_id, file_path, last_scan_time)?
                    {
                        if modified { updated_file.has_embedding = Some(false); }
                        return Ok((updated_file, 2));
                    }
                } else {
                    return Err(format!(
                        "Existing DB record is missing file id, skipping '{}'",
                        file_path
                    ));
                }
            } else {
                // The original is unchanged, but we still update last_scan_time
                // for the mark-and-sweep deletion logic.
                if let Some(file_id) = file.id {
                    let _ = Self::update_column(file_id, "last_scan_time", &last_scan_time);
                    if file.comments.is_none()
                    {
                        if let Some(comment) = t_ai_png::extract_comment(file_path) {
                            if let Ok(conn) = open_conn() {
                                if let Ok(true) = crate::metadata::xmp::import_scanned_description(file_id, comment, &conn) {
                                    if let Ok(Some(refreshed)) = Self::get_file_info(file_id) { file = refreshed; }
                                }
                            }
                        }
                    }
                    if Self::import_scanned_xmp(file_id, file_path, crate::metadata::xmp::XmpImportMode::RescanNonDestructive, None, None)? {
                        if let Some(refreshed) = Self::get_file_info(file_id)? { file = refreshed; }
                    }
                }
            }
            return Ok((file, 0));
        }

        // insert the new file into the database
        let mut new_file_struct = Self::new_with_raw_info(folder_id, file_path, file_type, raw_info)?;
        new_file_struct.last_scan_time = Some(last_scan_time);
        let embedded_text = crate::metadata::xmp::is_xmp_import_enabled().then(|| [
            new_file_struct.e_title.take(),
            new_file_struct.e_headline.take(),
            new_file_struct.e_artist.take(),
            new_file_struct.e_copyright.take(),
            new_file_struct.comments.take(),
            new_file_struct.e_sublocation.take(),
            new_file_struct.e_city.take(),
            new_file_struct.e_state.take(),
            new_file_struct.e_country.take(),
            new_file_struct.e_country_code.take(),
        ]);
        let inserted = new_file_struct.insert()?;

        // A concurrent folder sync or album scan may have inserted the same
        // path after the SELECT above. Re-enter the existing-file path so the
        // winning row is marked as seen by this scan and receives any required
        // metadata or thumbnail refresh.
        if inserted == 0 {
            return Self::add_to_db(folder_id, file_path, file_type, last_scan_time);
        }

        let new_file = Self::fetch(folder_id, file_path)?;
        if let Some(ref file) = new_file {
            if let Some(file_id) = file.id {
                if Self::import_scanned_xmp(
                    file_id, file_path, crate::metadata::xmp::XmpImportMode::InitialScan,
                    Some(new_file_struct.e_software.as_deref()),
                    embedded_text.as_ref(),
                )? {
                    if let Some(refreshed) = Self::fetch(folder_id, file_path)? {
                        return Ok((refreshed, 1));
                    }
                }
            }
        }
        new_file
            .map(|f| (f, 1))
            .ok_or_else(|| format!("Inserted file missing from DB: {}", file_path))
    }

    /// get a file info from db by file_id
    pub fn get_file_info(file_id: i64) -> Result<Option<Self>, String> {
        let conn = open_conn()?;

        // Prepare the SQL query using the base query and adding the condition for file ID
        let sql = format!("{} WHERE a.id = ?1", Self::build_base_query());

        // Execute the query with file_id as the parameter
        let result = conn
            .query_row(&sql, params![file_id], Self::from_row)
            .optional()
            .map_err(|e| e.to_string())?;

        Ok(result)
    }

    pub fn get_files_by_ids_ordered(file_ids: &[i64]) -> Result<Vec<Self>, String> {
        if file_ids.is_empty() {
            return Ok(Vec::new());
        }
        let fetched = Self::get_files_by_ids(file_ids)?;
        let mut by_id: HashMap<i64, Self> = fetched
            .into_iter()
            .filter_map(|f| f.id.map(|id| (id, f)))
            .collect();
        let mut ordered = Vec::with_capacity(file_ids.len());
        for &id in file_ids {
            if let Some(file) = by_id.remove(&id) {
                ordered.push(file);
            }
        }
        Ok(ordered)
    }

    pub fn get_files_by_ids(file_ids: &[i64]) -> Result<Vec<Self>, String> {
        let conn = open_conn()?;
        let valid_ids = file_ids
            .iter()
            .copied()
            .filter(|id| *id > 0)
            .collect::<Vec<_>>();
        let mut files = Vec::with_capacity(valid_ids.len());

        for ids in valid_ids.chunks(500) {
            let placeholders = std::iter::repeat_n("?", ids.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "{} WHERE a.id IN ({})",
                Self::build_base_query(),
                placeholders,
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(rusqlite::params_from_iter(ids.iter()), Self::from_row)
                .map_err(|e| e.to_string())?;
            for row in rows {
                files.push(row.map_err(|e| e.to_string())?);
            }
        }

        Ok(files)
    }

    /// Whether any catalog media row in a folder shares the sidecar's stem.
    /// This catches cloud-only owners that are absent from the filesystem scan.
    pub fn has_other_media_owner(folder_path: &str, stem: &str) -> Result<bool, String> {
        let conn = open_conn()?;
        conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM afiles a JOIN afolders f ON f.id = a.folder_id
                WHERE f.path = ?1
                  AND (lower(a.name) = lower(?2) OR lower(a.name) LIKE lower(?2) || '.%')
            )",
            params![folder_path, stem],
            |row| row.get::<_, bool>(0),
        ).map_err(|e| e.to_string())
    }

    /// Return primary media rows that still reference the given companion ids.
    /// Used by deletion cleanup so a client request cannot orphan a retained
    /// RAW/Live Photo sidecar or its metadata.
    pub fn primary_files_for_companions(companion_ids: &[i64]) -> Result<Vec<(i64, String, i64)>, String> {
        let mut ids = companion_ids.iter().copied().filter(|id| *id > 0).collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = open_conn()?;
        let mut owners = Vec::new();
        for ids in ids.chunks(500) {
            let placeholders = std::iter::repeat_n("?", ids.len()).collect::<Vec<_>>().join(",");
            let sql = format!(
                "SELECT a.id, f.path, a.name, a.live_photo_video_id
                 FROM afiles a JOIN afolders f ON f.id = a.folder_id
                 WHERE a.live_photo_video_id IN ({placeholders})
                   AND a.media_subtype IN ('raw_jpeg_pair', 'live_photo')"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt.query_map(rusqlite::params_from_iter(ids.iter()), |row| {
                let folder: String = row.get(1)?;
                let name: String = row.get(2)?;
                Ok((row.get(0)?, t_utils::get_file_path(&folder, &name), row.get(3)?))
            }).map_err(|e| e.to_string())?;
            for row in rows {
                owners.push(row.map_err(|e| e.to_string())?);
            }
        }
        Ok(owners)
    }

    fn mark_metadata_import_failed(
        conn: &Connection,
        file_id: i64,
        embedded_text: [Option<String>; 10],
    ) -> Result<(), String> {
        let [title, headline, artist, copyright, description, sublocation, city, state, country, country_code] = embedded_text;
        conn.execute(
            "UPDATE afiles SET metadata_pending=1,
                e_title=COALESCE(e_title, NULLIF(?2, '')),
                e_headline=COALESCE(e_headline, NULLIF(?3, '')),
                e_artist=COALESCE(e_artist, NULLIF(?4, '')),
                e_copyright=COALESCE(e_copyright, NULLIF(?5, '')),
                comments=COALESCE(comments, NULLIF(?6, '')),
                e_sublocation=COALESCE(e_sublocation, NULLIF(?7, '')),
                e_city=COALESCE(e_city, NULLIF(?8, '')),
                e_state=COALESCE(e_state, NULLIF(?9, '')),
                e_country=COALESCE(e_country, NULLIF(?10, '')),
                e_country_code=COALESCE(e_country_code, NULLIF(?11, ''))
             WHERE id=?1",
            params![file_id, title, headline, artist, copyright, description, sublocation, city, state, country, country_code],
        ).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn import_scanned_xmp(
        file_id: i64,
        file_path: &str,
        mode: crate::metadata::xmp::XmpImportMode,
        extracted_software: Option<Option<&str>>,
        embedded_text: Option<&[Option<String>; 10]>,
    ) -> Result<bool, String> {
        let conn = open_conn()?;
        Self::import_scanned_xmp_with_conn(&conn, file_id, file_path, mode, extracted_software, embedded_text)
    }

    fn import_scanned_xmp_with_conn(
        conn: &Connection,
        file_id: i64,
        file_path: &str,
        mode: crate::metadata::xmp::XmpImportMode,
        extracted_software: Option<Option<&str>>,
        embedded_text: Option<&[Option<String>; 10]>,
    ) -> Result<bool, String> {
        let edits_changed = match crate::t_image_edits::refresh(file_id, file_path, conn) {
            Ok(changed) => changed,
            Err(error) => {
                eprintln!("Edit version import failed for {file_path}: {error}");
                false
            }
        };
        let xmp_changed = if crate::metadata::xmp::is_xmp_import_enabled() {
            let result = if let Some(text) = embedded_text {
                crate::metadata::xmp::import_initial_scan(file_id, file_path, conn, extracted_software, text[4].as_deref())
            } else {
                crate::metadata::xmp::import_with_system(file_id, file_path, conn, mode, None, extracted_software, None)
            };
            match result {
                Ok(changed) => changed,
                Err(error) => {
                    Self::mark_metadata_import_failed(conn, file_id, embedded_text.cloned().unwrap_or_default())?;
                    remember_refresh_failure(refresh_failure_key("metadata", file_id), metadata_failure_version(file_path),
                        format!("XMP import failed: {error}"), true);
                    eprintln!("XMP import failed for {file_path}: {error}");
                    // The file is valid and must continue through scanning/import.
                    // Return the updated row so callers also see its retry marker.
                    true
                }
            }
        } else {
            false
        };
        let takeout_changed = match crate::metadata::google_takeout::import_for_file(file_id, file_path, conn) {
            Ok(changed) => changed,
            Err(error) => {
                eprintln!("Google Takeout JSON import failed for {file_path}: {error}");
                false
            }
        };
        Ok(xmp_changed || takeout_changed || edits_changed)
    }

    /// Called under the file's generation guard by scan/refresh/viewport work.
    pub(crate) fn refresh_metadata(
        file_id: i64,
        force_metadata: bool,
    ) -> Result<MetadataRefresh, String> {
        let old = Self::get_file_info(file_id)?.ok_or("File not found")?;
        let path = old.file_path.as_deref().ok_or("File path missing")?;
        if !old.album_accessible {
            return Ok(MetadataRefresh {
                file: old,
                size_delta: 0,
                skipped: true,
                warning: None,
            });
        }
        let info = fs::metadata(path).map_err(|e| e.to_string())?;
        let skipped = t_utils::is_cloud_only(&info);
        let checked = chrono::Utc::now().timestamp_millis();
        let sidecar_key = if force_metadata {
            checked
        } else {
            Path::new(path)
                .parent()
                .and_then(|dir| fs::metadata(dir).ok())
                .and_then(|meta| meta.modified().ok())
                .and_then(|mtime| mtime.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|dur| dur.as_nanos() as i64)
                .unwrap_or(checked)
        };
        let _scan = crate::metadata::xmp::sidecar_scan(sidecar_key);
        let version = metadata_failure_version(path);
        let failure_key = refresh_failure_key("metadata", file_id);
        if !force_metadata && old.metadata_pending {
            if let Some((message, warning)) = recent_refresh_failure(&failure_key, &version) {
                if warning {
                    return Ok(MetadataRefresh {
                        file: old,
                        size_delta: 0,
                        skipped,
                        warning: Some(message),
                    });
                }
                return Err(message);
            }
        }
        if !skipped && (force_metadata || old.needs_extraction(&info)) {
            let (updated, warning) =
                match Self::update_file_info_with_xmp_error(file_id, path, checked) {
                    Ok(result) => result,
                    Err(error) => {
                        let _ = Self::update_column(file_id, "metadata_pending", &true);
                        remember_refresh_failure(failure_key, version, error.clone(), false);
                        return Err(error);
                    }
                };
            if let Some(message) = warning.as_ref() {
                remember_refresh_failure(failure_key.clone(), version, message.clone(), true);
            } else if let Ok(mut failures) = REFRESH_FAILURES
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
            {
                failures.remove(&failure_key);
            }
            let file = updated.ok_or("File disappeared during refresh")?;
            return Ok(MetadataRefresh {
                size_delta: Self::item_size(&file) - Self::item_size(&old),
                file,
                skipped: false,
                warning,
            });
        }
        let mut system_metadata = None;
        if let Err(error) = open_conn().and_then(|conn| crate::t_image_edits::refresh(file_id, path, &conn)) {
            eprintln!("Edit version refresh failed for {path}: {error}");
        }
        let import_needed = crate::metadata::xmp::is_xmp_import_enabled()
            && old.metadata_needs_refresh(&mut system_metadata)?;
        let source_changed = old.size != info.len() as i64
            || old.modified_at != t_utils::systemtime_to_timestamp(info.modified().ok());
        if !import_needed && (!skipped || !source_changed) {
            return Ok(MetadataRefresh {
                file: old,
                size_delta: 0,
                skipped,
                warning: None,
            });
        }
        let warning = if import_needed {
            open_conn().and_then(|conn| {
                crate::metadata::xmp::import_with_system(
                    file_id,
                    path,
                    &conn,
                    crate::metadata::xmp::XmpImportMode::RefreshNonDestructive,
                    system_metadata,
                    None,
                    None,
                )
            })
            .err()
            .map(|e| format!("XMP import failed: {e}"))
        } else {
            None
        };
        // Checking an online-only original never hydrates it or consumes pending work.
        if skipped {
            let changed = old.size != info.len() as i64
                || old.modified_at != t_utils::systemtime_to_timestamp(info.modified().ok());
            open_conn()?.execute("UPDATE afiles SET cloud_only=1,metadata_pending=CASE WHEN ?2 THEN 1 ELSE metadata_pending END,
                size=?3,modified_at=?4 WHERE id=?1", params![file_id,changed,info.len() as i64,t_utils::systemtime_to_timestamp(info.modified().ok())])
                .map_err(|e| e.to_string())?;
        } else if warning.is_some() {
            Self::update_column(file_id, "metadata_pending", &true)?;
        }
        if let Some(message) = warning.as_ref() {
            remember_refresh_failure(failure_key, version, message.clone(), true);
        }
        Self::update_column(file_id, "last_scan_time", &checked)?;
        let file = Self::get_file_info(file_id)?.ok_or("File disappeared during refresh")?;
        Ok(MetadataRefresh {
            size_delta: Self::item_size(&file) - Self::item_size(&old),
            file,
            skipped,
            warning,
        })
    }

    pub(crate) fn needs_extraction(&self, info: &fs::Metadata) -> bool {
        self.metadata_pending
            || self.last_scan_time.unwrap_or(0) <= 0
            || self.cloud_only
            || self.size != info.len() as i64
            || self.modified_at != t_utils::systemtime_to_timestamp(info.modified().ok())
    }

    /// Check source versions without parsing media or downloading originals.
    /// Retain any system-attribute read for the import in this refresh request.
    fn metadata_needs_refresh(
        &self,
        system_metadata: &mut Option<crate::metadata::system::SystemMetadata>,
    ) -> Result<bool, String> {
        let old = self;
        let path = old.file_path.as_deref().ok_or("File path missing")?;
        let info = std::fs::metadata(path).map_err(|e| e.to_string())?;
        let scanned = old.last_scan_time.unwrap_or(0);
        if !t_utils::is_cloud_only(&info) && old.needs_extraction(&info) {
            return Ok(true);
        }
        if t_utils::is_cloud_only(&info)
            && (scanned <= 0
                || old.size != info.len() as i64
                || old.modified_at != t_utils::systemtime_to_timestamp(info.modified().ok()))
        {
            return Ok(true);
        }
        let sidecar = crate::metadata::xmp::find_xmp_sidecar(Path::new(path));
        let sidecar_info = sidecar.as_deref().and_then(|s| std::fs::metadata(s).ok());
        if let Some(modified) = sidecar_info.as_ref().and_then(|info| info.modified().ok()) {
            if chrono::DateTime::<chrono::Utc>::from(modified).timestamp_millis() > scanned {
                return Ok(true);
            }
        }
        if crate::metadata::xmp::is_xmp_import_enabled() {
            let system_fingerprint = if !t_utils::is_cloud_only(&info) {
                system_metadata
                    .insert(crate::metadata::system::read_system(Path::new(path)))
                    .fingerprint
                    .as_str()
            } else {
                ""
            };
            let previous: Option<String> = open_conn()?
                .query_row(
                    "SELECT fingerprint FROM axmp_imports WHERE file_id=?1",
                    [old.id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|error| error.to_string())?
                .flatten();
            return Ok(!crate::metadata::xmp::import_source_matches(
                previous.as_deref(),
                path,
                Some(&info),
                sidecar.as_deref(),
                sidecar_info.as_ref(),
                system_fingerprint,
            ));
        }
        Ok(false)
    }

    /// Update file info while preserving catalog edits and pairing.
    pub fn update_file_info(
        file_id: i64,
        file_path: &str,
        last_scan_time: i64,
    ) -> Result<Option<Self>, String> {
        let (file, error) = Self::update_file_info_with_xmp_error(file_id, file_path, last_scan_time)?;
        if let Some(error) = error { eprintln!("File metadata updated with warning: {error}"); }
        Ok(file)
    }

    /// Return successful file metadata even if the subsequent XMP import fails.
    fn is_transient_metadata_read_error(error: &str) -> bool {
        let lower = error.to_ascii_lowercase();
        lower.contains("resource temporarily unavailable")
            || lower.contains("stale")
            || lower.contains("busy")
            || lower.contains("used by another process")
            || lower.contains("no such file")
            || lower.contains("cannot find the file")
            || lower.contains("unexpected end of file")
            || lower.contains("failed to fill whole buffer")
    }

    fn extract_with_stability<T>(
        mut version_fn: impl FnMut() -> String,
        mut extract_fn: impl FnMut() -> Result<T, String>,
        retry_delay: Duration,
    ) -> Result<T, String> {
        const MAX_ATTEMPTS: usize = 3;
        for attempt in 0..MAX_ATTEMPTS {
            let version = version_fn();
            let extracted = extract_fn();
            let current = version_fn();
            if current == version {
                match extracted {
                    Ok(value) => return Ok(value),
                    Err(err)
                        if attempt + 1 < MAX_ATTEMPTS
                            && Self::is_transient_metadata_read_error(&err) =>
                    {
                        std::thread::sleep(retry_delay.saturating_mul(attempt as u32 + 1));
                        continue;
                    }
                    Err(err) => return Err(err),
                }
            }
            if attempt + 1 == MAX_ATTEMPTS {
                return Err(match extracted {
                    Err(err) => err,
                    Ok(_) => "Source changed during metadata extraction".into(),
                });
            }
            std::thread::sleep(retry_delay.saturating_mul(attempt as u32 + 1));
        }
        unreachable!()
    }

    pub fn update_file_info_with_xmp_error(
        file_id: i64,
        file_path: &str,
        last_scan_time: i64,
    ) -> Result<(Option<Self>, Option<String>), String> {
        let _xmp_scan = crate::metadata::xmp::sidecar_scan(last_scan_time);
        // get old file info
        let old_file_info =
            Self::get_file_info(file_id)?.ok_or_else(|| "File not found".to_string())?;
        let file_type = old_file_info.file_type.unwrap_or(0);

        // Retry briefly when file attributes revalidate during extraction (e.g. SMB stat caches
        // refreshing on open/read) or an external editor finishes writing an update.
        let (mut new_file_info, embedded_read_ok) = Self::extract_with_stability(
            || source_version(file_path),
            || Self::new_with_raw_info_and_status(old_file_info.folder_id, file_path, file_type, None),
            Duration::from_millis(120),
        )?;
        new_file_info.id = Some(file_id);
        new_file_info.is_favorite = old_file_info.is_favorite;
        new_file_info.rating = old_file_info.rating;
        new_file_info.rotate = old_file_info.rotate;
        if old_file_info.comments.is_some()
        {
            new_file_info.comments = old_file_info.comments;
        }
        new_file_info.has_tags = old_file_info.has_tags;
        new_file_info.has_thumbnail = old_file_info.has_thumbnail;
        new_file_info.has_embedding = old_file_info.has_embedding;
        // Live Photo / RAW+JPEG pairing is derived from the scan-time pairing
        // pass, not from re-extracting metadata, so retain it when this refresh
        // does not identify an embedded Motion Photo.
        if new_file_info.media_subtype.is_none()
            && matches!(
                old_file_info.media_subtype.as_deref(),
                Some("live_photo" | "raw_jpeg_pair")
            )
        {
            new_file_info.media_subtype = old_file_info.media_subtype.clone();
            new_file_info.live_photo_video_id = old_file_info.live_photo_video_id;
        }
        new_file_info.last_scan_time = Some(last_scan_time);

        // Source text is replaced atomically by the importer. Keep the last
        // successful values if the sidecar cannot be imported after extraction.
        let import_xmp = crate::metadata::xmp::is_xmp_import_enabled();
        let mut extracted_software = None;
        let mut embedded_text = Default::default();
        if import_xmp {
            embedded_text = [
                new_file_info.e_title.take(),
                new_file_info.e_headline.take(),
                new_file_info.e_artist.take(),
                new_file_info.e_copyright.take(),
                None,
                new_file_info.e_sublocation.take(),
                new_file_info.e_city.take(),
                new_file_info.e_state.take(),
                new_file_info.e_country.take(),
                new_file_info.e_country_code.take(),
            ];
            extracted_software = std::mem::replace(&mut new_file_info.e_software, old_file_info.e_software.clone());
        }

        // update the file info
        Self::update(file_id, &new_file_info, import_xmp, embedded_read_ok)?;
        Self::update_column(file_id, "cloud_only", &false)?;

        if let Err(error) = open_conn().and_then(|conn| crate::t_image_edits::refresh(file_id, file_path, &conn)) {
            eprintln!("Edit version refresh failed for {file_path}: {error}");
        }

        let mut import_error = None;
        if import_xmp {
            if let Err(error) = open_conn().and_then(|conn| {
                crate::metadata::xmp::import_with_system(
                    file_id,
                    file_path,
                    &conn,
                    crate::metadata::xmp::XmpImportMode::RefreshNonDestructive,
                    None,
                    Some(extracted_software.as_deref()),
                    Some(&new_file_info),
                )
            }) {
                // Keep successful metadata, but make the failed import retryable.
                Self::mark_metadata_import_failed(&*open_conn()?, file_id, embedded_text)?;
                let message = format!("XMP import failed: {error}");
                remember_refresh_failure(refresh_failure_key("metadata", file_id), metadata_failure_version(file_path), message.clone(), true);
                import_error = Some(message);
            }
        }

        let size_changed = old_file_info.size != new_file_info.size;
        let content_changed = size_changed
            || old_file_info.modified_at != new_file_info.modified_at;
        let geometry_changed = old_file_info.width != new_file_info.width
            || old_file_info.height != new_file_info.height
            || old_file_info.e_orientation != new_file_info.e_orientation;
        if content_changed || geometry_changed {
            AThumb::mark_stale(file_id)?;
        }
        // Match Relink's file identity rule: only invalidate faces when size or
        // geometry changes, so timestamp-only drift on cross-drive copies preserves
        // existing face assignments and names.
        if size_changed || geometry_changed {
            if let Err(error) = Face::invalidate_for_file(file_id) {
                eprintln!("Failed to invalidate faces for updated file {file_id}: {error}");
            }
        }
        if content_changed { Self::update_column(file_id, "embeds", &Option::<Vec<u8>>::None)?; }
        Ok((Self::get_file_info(file_id)?, import_error))
    }

    /// Backfill Motion Photo metadata without re-extracting all file metadata.
    fn refresh_motion_photo_detection(
        file: &mut Self,
        file_path: &str,
        last_scan_time: i64,
    ) -> Result<(), String> {
        let file_id = file
            .id
            .ok_or_else(|| "File is missing an id".to_string())?;
        if let Some(offset) = crate::t_motion_photo::detect_motion_photo(Path::new(file_path)) {
            file.media_subtype = Some("motion_photo".to_string());
            file.motion_photo_offset = Some(offset as i64);
        } else {
            // Preserve sidecar-derived pairings; they are maintained by the
            // dedicated Live Photo / RAW+JPEG pairing pass.
            if !matches!(
                file.media_subtype.as_deref(),
                Some("live_photo" | "raw_jpeg_pair")
            ) {
                file.media_subtype = None;
            }
            file.motion_photo_offset = Some(0);
        }
        file.last_scan_time = Some(last_scan_time);

        open_conn()?
            .execute(
                "UPDATE afiles
                 SET media_subtype = ?1, motion_photo_offset = ?2, last_scan_time = ?3
                 WHERE id = ?4",
                params![
                    file.media_subtype,
                    file.motion_photo_offset,
                    file.last_scan_time,
                    file_id,
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// update a file column value
    pub fn update_column(
        file_id: i64,
        column: &str,
        value: &dyn rusqlite::ToSql,
    ) -> Result<usize, String> {
        let conn = open_conn()?;
        Self::update_column_with_conn(&conn, file_id, column, value)
    }

    pub fn update_column_with_conn(
        conn: &Connection,
        file_id: i64,
        column: &str,
        value: &dyn rusqlite::ToSql,
    ) -> Result<usize, String> {
        let query = format!("UPDATE afiles SET {} = ?1 WHERE id = ?2", column);
        conn.execute(&query, params![value, file_id])
            .map_err(|e| e.to_string())
    }

    pub fn batch_rename_names(updates: &[(i64, String, String, String)]) -> Result<(), String> {
        let mut conn = open_conn()?;
        Self::batch_rename_names_with_conn(&mut conn, updates)
    }

    pub(crate) fn batch_rename_names_with_conn(
        conn: &mut Connection,
        updates: &[(i64, String, String, String)],
    ) -> Result<(), String> {
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        let mut staged = Vec::with_capacity(updates.len());
        for (id, old_name, _, _) in updates {
            let temporary = format!(".lap-rename-{}.tmp", uuid::Uuid::new_v4());
            let changed = tx
                .execute(
                    "UPDATE afiles SET name = ?1 WHERE id = ?2 AND name = ?3",
                    params![temporary, id, old_name],
                )
                .map_err(|error| error.to_string())?;
            if changed != 1 {
                return Err("A file changed during batch rename.".into());
            }
            staged.push(temporary);
        }
        for ((id, _, new_name, sort_key), temporary) in updates.iter().zip(&staged) {
            let changed = tx
                .execute(
                    "UPDATE afiles SET name = ?1, name_pinyin = ?2 WHERE id = ?3 AND name = ?4",
                    params![new_name, sort_key, id, temporary],
                )
                .map_err(|error| error.to_string())?;
            if changed != 1 {
                return Err("A file changed during batch rename.".into());
            }
        }
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn batch_update_names(updates: &[(i64, String, Option<String>)]) -> Result<usize, String> {
        if updates.is_empty() {
            return Ok(0);
        }

        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut changed = 0usize;
        for (file_id, name, name_pinyin) in updates {
            changed += tx
                .execute(
                    "UPDATE afiles SET name = ?1, name_pinyin = ?2 WHERE id = ?3",
                    params![name, name_pinyin, file_id],
                )
                .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(changed)
    }

    pub fn batch_update_metadata(
        file_ids: &[i64],
        is_favorite: Option<bool>,
        rating: Option<i32>,
        culling_flag: Option<i32>,
        rotate_delta: Option<i32>,
        comment: Option<&str>,
    ) -> Result<usize, String> {
        if file_ids.is_empty() {
            return Ok(0);
        }

        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut updated = 0;

        if let Some(value) = is_favorite {
            let mut stmt = tx
                .prepare_cached("UPDATE afiles SET is_favorite = ?1 WHERE id = ?2")
                .map_err(|e| e.to_string())?;
            for file_id in file_ids {
                updated += stmt
                    .execute(params![value, file_id])
                    .map_err(|e| e.to_string())?;
            }
        }
        if let Some(value) = rating {
            let clamped = value.clamp(0, 5);
            let mut stmt = tx
                .prepare_cached("UPDATE afiles SET rating = ?1 WHERE id = ?2")
                .map_err(|e| e.to_string())?;
            for file_id in file_ids {
                updated += stmt
                    .execute(params![clamped, file_id])
                    .map_err(|e| e.to_string())?;
            }
        }
        if let Some(value) = culling_flag {
            let clamped = value.clamp(0, 2);
            let mut stmt = tx
                .prepare_cached("UPDATE afiles SET culling_flag = ?1 WHERE id = ?2")
                .map_err(|e| e.to_string())?;
            for file_id in file_ids {
                updated += stmt
                    .execute(params![clamped, file_id])
                    .map_err(|e| e.to_string())?;
            }
        }
        if let Some(value) = rotate_delta {
            let mut stmt = tx
                .prepare_cached(
                    "UPDATE afiles
                     SET rotate = ((COALESCE(rotate, 0) + ?1) % 360 + 360) % 360
                     WHERE id = ?2",
                )
                .map_err(|e| e.to_string())?;
            for file_id in file_ids {
                updated += stmt
                    .execute(params![value, file_id])
                    .map_err(|e| e.to_string())?;
            }
        }
        if let Some(value) = comment {
            let mut stmt = tx
                .prepare_cached("UPDATE afiles SET comments = ?1 WHERE id = ?2")
                .map_err(|e| e.to_string())?;
            for file_id in file_ids {
                updated += stmt
                    .execute(params![value, file_id])
                    .map_err(|e| e.to_string())?;
            }
        }

        tx.commit().map_err(|e| e.to_string())?;
        Ok(updated)
    }

    pub fn pair_live_photos_in_folder(
        folder_id: i64,
        affected_names: &HashSet<String>,
        refresh_missing_identifiers: bool,
    ) -> Result<usize, String> {
        if let Some(folder) = AFolder::get_by_id(folder_id)? {
            let album = Album::get_album_by_id(folder.album_id)?;
            if album.excludes_path(Path::new(&folder.path)) { return Ok(0); }
            if album.file_types & 3 != 3 { return Self::clear_live_photo_pairs_in_folder(folder_id); }
        }
        #[derive(Clone)]
        struct Candidate {
            id: i64,
            name: String,
            file_type: i64,
            content_identifier: Option<String>,
            media_subtype: Option<String>,
            live_photo_video_id: Option<i64>,
        }

        fn lower_ext(name: &str) -> String {
            Path::new(name)
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
        }

        fn lower_stem(name: &str) -> Option<String> {
            Path::new(name)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .map(|stem| stem.to_ascii_lowercase())
        }

        fn video_match_stems(name: &str) -> Vec<String> {
            let Some(stem) = lower_stem(name) else {
                return Vec::new();
            };
            let mut stems = vec![stem.clone()];
            if let Some(stripped) = stem.strip_suffix("_hevc") {
                if !stripped.is_empty() {
                    stems.push(stripped.to_string());
                }
            }
            stems
        }

        fn is_live_photo_image(candidate: &Candidate) -> bool {
            if candidate.file_type != 1 {
                return false;
            }
            matches!(
                lower_ext(&candidate.name).as_str(),
                "heic" | "heif" | "hif" | "jpg" | "jpeg"
            )
        }

        fn is_live_photo_video(candidate: &Candidate) -> bool {
            if candidate.file_type != 2 || lower_ext(&candidate.name) != "mov" {
                return false;
            }
            has_content_identifier(candidate)
        }

        fn has_filename_video_candidate(
            candidate: &Candidate,
            video_stems: &HashSet<String>,
        ) -> bool {
            is_live_photo_image(candidate)
                && lower_stem(&candidate.name)
                    .map(|stem| video_stems.contains(&stem))
                    .unwrap_or(false)
        }

        fn has_content_identifier(candidate: &Candidate) -> bool {
            content_identifier_key(candidate).is_some()
        }

        fn content_identifier_key(candidate: &Candidate) -> Option<String> {
            let identifier = candidate
                .content_identifier
                .as_ref()
                .map(|identifier| identifier.trim())
                .filter(|identifier| !identifier.is_empty())?;
            Some(identifier.to_ascii_lowercase())
        }

        if affected_names.is_empty() {
            return Ok(0);
        }

        // Restrict pairing to the filename stems touched by this sync. Include
        // both the normal and _HEVC MOV forms for every affected stem.
        let mut affected_stems = HashSet::new();
        for name in affected_names {
            let Some(stem) = lower_stem(name) else {
                continue;
            };
            affected_stems.insert(stem.clone());
            if let Some(stripped) = stem.strip_suffix("_hevc") {
                if !stripped.is_empty() {
                    affected_stems.insert(stripped.to_string());
                }
            }
        }
        if affected_stems.is_empty() {
            return Ok(0);
        }

        let mut candidate_names = HashSet::new();
        for stem in affected_stems {
            for extension in ["heic", "heif", "hif", "jpg", "jpeg", "mov"] {
                candidate_names.insert(format!("{}.{}", stem, extension));
            }
            candidate_names.insert(format!("{}_hevc.mov", stem));
        }

        let conn = open_conn()?;
        {
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            tx.execute_batch(
                "CREATE TEMP TABLE IF NOT EXISTS live_photo_candidate_names (
                    name TEXT PRIMARY KEY
                );
                DELETE FROM live_photo_candidate_names;",
            )
            .map_err(|e| e.to_string())?;
            let mut stmt = tx
                .prepare_cached(
                    "INSERT OR IGNORE INTO live_photo_candidate_names (name) VALUES (?1)",
                )
                .map_err(|e| e.to_string())?;
            for name in candidate_names {
                stmt.execute(params![name]).map_err(|e| e.to_string())?;
            }
            drop(stmt);
            tx.commit().map_err(|e| e.to_string())?;
        }

        let folder_path: String = conn
            .query_row(
                "SELECT path FROM afolders WHERE id = ?1",
                params![folder_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;

        let candidates = {
            let mut stmt = conn
                .prepare(
                    &format!("SELECT a.id, a.name, a.file_type, a.content_identifier,
                            a.media_subtype, a.live_photo_video_id
                     FROM afiles a
                     JOIN live_photo_candidate_names candidates
                       ON a.name = candidates.name COLLATE NOCASE
                     WHERE a.folder_id = ?1 AND {}", Self::album_filter_predicate("a")),
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![folder_id], |row| {
                    Ok(Candidate {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        file_type: row.get::<_, Option<i64>>(2)?.unwrap_or(0),
                        content_identifier: row.get(3)?,
                        media_subtype: row.get(4)?,
                        live_photo_video_id: row.get(5)?,
                    })
                })
                .map_err(|e| e.to_string())?;

            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };

        let mut video_stems = HashSet::<String>::new();
        for candidate in &candidates {
            if candidate.file_type == 2 && lower_ext(&candidate.name) == "mov" {
                for stem in video_match_stems(&candidate.name) {
                    video_stems.insert(stem);
                }
            }
        }

        let mut image_stems = HashSet::<String>::new();
        for candidate in &candidates {
            if is_live_photo_image(candidate) {
                if let Some(stem) = lower_stem(&candidate.name) {
                    image_stems.insert(stem);
                }
            }
        }

        let mut candidates = candidates;
        let mut identifier_updates = Vec::<(i64, String)>::new();
        for candidate in candidates.iter_mut().filter(|candidate| {
            candidate.file_type == 2
                && lower_ext(&candidate.name) == "mov"
                && video_match_stems(&candidate.name)
                    .iter()
                    .any(|stem| image_stems.contains(stem))
        }) {
            if candidate.content_identifier.is_none()
                || (refresh_missing_identifiers && !has_content_identifier(candidate))
            {
                let file_path = PathBuf::from(&folder_path).join(&candidate.name);
                let file_path = file_path.to_string_lossy();
                // Probing an online-only video would download it; it is probed once local.
                if !t_utils::content_readable(&file_path) {
                    continue;
                }
                let identifier = t_video::get_video_metadata(&file_path)
                    .ok()
                    .and_then(|metadata| metadata.content_identifier)
                    .unwrap_or_default();
                identifier_updates.push((candidate.id, identifier.clone()));
                candidate.content_identifier = Some(identifier);
            }
        }

        let mut video_identifiers_by_stem = HashMap::<String, HashSet<String>>::new();
        for video in &candidates {
            if !is_live_photo_video(video) {
                continue;
            }
            let Some(identifier) = content_identifier_key(video) else {
                continue;
            };
            for stem in video_match_stems(&video.name) {
                video_identifiers_by_stem
                    .entry(stem)
                    .or_default()
                    .insert(identifier.clone());
            }
        }

        for image in candidates
            .iter_mut()
            .filter(|candidate| has_filename_video_candidate(candidate, &video_stems))
        {
            let Some(stem) = lower_stem(&image.name) else {
                continue;
            };
            let Some(video_identifiers) = video_identifiers_by_stem.get(&stem) else {
                continue;
            };
            if content_identifier_key(image)
                .is_some_and(|identifier| video_identifiers.contains(&identifier))
            {
                continue;
            }

            let file_path = PathBuf::from(&folder_path).join(&image.name);
            let file_path = file_path.to_string_lossy();
            // Reading an online-only image would download it; filename pairing still applies.
            if !t_utils::content_readable(&file_path) {
                continue;
            }
            let identifier = crate::metadata::apple_sidecar::scan_apple_content_identifiers(&file_path)
                .into_iter()
                .map(|identifier| identifier.to_ascii_lowercase())
                .find(|identifier| video_identifiers.contains(identifier))
                .unwrap_or_default();
            if image.content_identifier.as_deref() != Some(identifier.as_str()) {
                identifier_updates.push((image.id, identifier.clone()));
                image.content_identifier = Some(identifier);
            }
        }

        // Build filename candidates first. Content Identifier only confirms a
        // candidate pair; it must never select a MOV from another filename.
        let mut videos_by_stem = HashMap::<String, Vec<usize>>::new();
        for (index, video) in candidates.iter().enumerate() {
            if is_live_photo_video(video) {
                for stem in video_match_stems(&video.name) {
                    videos_by_stem.entry(stem).or_default().push(index);
                }
            }
        }

        // A copied Live Photo keeps its Content Identifier. Consume each MOV
        // once so copied filename pairs remain independent resources.
        let mut desired_pairs = HashMap::<i64, i64>::new();
        let mut used_video_ids = HashSet::<i64>::new();
        for image in candidates.iter().filter(|candidate| {
            has_filename_video_candidate(candidate, &video_stems)
                && has_content_identifier(candidate)
        }) {
            let Some(image_stem) = lower_stem(&image.name) else {
                continue;
            };
            let Some(image_identifier) = content_identifier_key(image) else {
                continue;
            };
            let matching_video = videos_by_stem
                .get(&image_stem)
                .into_iter()
                .flatten()
                .map(|index| &candidates[*index])
                .filter(|video| {
                    !used_video_ids.contains(&video.id)
                        && content_identifier_key(video).as_deref()
                            == Some(image_identifier.as_str())
                })
                .min_by_key(|video| {
                    (
                        lower_stem(&video.name).as_deref() != Some(image_stem.as_str()),
                        video.id,
                    )
                });
            if let Some(video) = matching_video {
                used_video_ids.insert(video.id);
                desired_pairs.insert(image.id, video.id);
            }
        }

        let changed_candidates = candidates
            .iter()
            .filter(|candidate| is_live_photo_image(candidate))
            .filter_map(|candidate| {
                let desired_video_id = desired_pairs.get(&candidate.id).copied();
                let is_current = match desired_video_id {
                    Some(video_id) => {
                        candidate.live_photo_video_id == Some(video_id)
                            && candidate.media_subtype.as_deref() == Some("live_photo")
                    }
                    None => {
                        candidate.live_photo_video_id.is_none()
                            && candidate.media_subtype.as_deref() != Some("live_photo")
                    }
                };
                (!is_current).then_some((candidate.id, desired_video_id))
            })
            .collect::<Vec<_>>();

        if changed_candidates.is_empty() && identifier_updates.is_empty() {
            return Ok(0);
        }

        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        {
            let mut update_identifier = tx
                .prepare_cached("UPDATE afiles SET content_identifier = ?1 WHERE id = ?2")
                .map_err(|e| e.to_string())?;
            for (file_id, identifier) in &identifier_updates {
                update_identifier
                    .execute(params![identifier, file_id])
                    .map_err(|e| e.to_string())?;
            }
        }
        for (image_id, video_id) in &changed_candidates {
            match video_id {
                Some(video_id) => tx
                    .execute(
                        "UPDATE afiles
                         SET media_subtype = 'live_photo', live_photo_video_id = ?1
                         WHERE id = ?2",
                        params![video_id, image_id],
                    )
                    .map_err(|e| e.to_string())?,
                None => tx
                    .execute(
                        "UPDATE afiles
                         SET media_subtype = NULL, live_photo_video_id = NULL
                         WHERE id = ?1",
                        params![image_id],
                    )
                    .map_err(|e| e.to_string())?,
            };
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(changed_candidates.len())
    }

    /// Returns whether a folder has a MOV candidate and any existing Live Photo
    /// associations. This lets a full album scan avoid loading every file in
    /// ordinary folders solely to decide whether pairing is needed.
    pub fn live_photo_folder_state(folder_id: i64) -> Result<(bool, bool), String> {
        let conn = open_conn()?;
        conn.query_row(
            "SELECT
                EXISTS(
                    SELECT 1 FROM afiles
                    WHERE folder_id = ?1
                      AND name LIKE '%.mov' COLLATE NOCASE
                ),
                EXISTS(
                    SELECT 1 FROM afiles
                    WHERE folder_id = ?1
                      AND media_subtype = 'live_photo'
                )",
            params![folder_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|error| error.to_string())
    }

    /// Removes stale image-to-video associations after a companion MOV has
    /// disappeared from a folder.
    pub fn clear_live_photo_pairs_in_folder(folder_id: i64) -> Result<usize, String> {
        let conn = open_conn()?;
        conn.execute(
            "UPDATE afiles
             SET media_subtype = NULL, live_photo_video_id = NULL
             WHERE folder_id = ?1 AND media_subtype = 'live_photo'",
            params![folder_id],
        )
        .map_err(|error| error.to_string())
    }

    pub fn live_photo_component_files(file_id: i64) -> Result<Vec<Self>, String> {
        Self::grouped_component_files(file_id, true)
    }

    pub(crate) fn grouped_component_files(file_id: i64, group_raw_pairs: bool) -> Result<Vec<Self>, String> {
        let Some(file) = Self::get_file_info(file_id)? else {
            return Ok(Vec::new());
        };
        if file.media_subtype.as_deref() == Some("raw_jpeg_pair") && !group_raw_pairs {
            return Ok(Vec::new());
        }
        let Some(video_id) = file.live_photo_video_id.filter(|id| *id > 0) else {
            return Ok(Vec::new());
        };
        let mut components = Self::get_files_by_ids(&[video_id])?;
        if file.media_subtype.as_deref() == Some("raw_jpeg_pair") {
            components.retain(|component| component.media_subtype.as_deref() != Some("live_photo"));
        }
        Ok(components)
    }

    pub(crate) fn reconcile_raw_jpeg_pairs(enabled: bool) -> Result<(), String> {
        if !enabled {
            let mut conn = open_conn()?;
            let tx = conn.transaction().map_err(|error| error.to_string())?;
            // Preserve searchability when ungrouping: copy the primary RAW's CLIP
            // embedding back to any companion (including .heic/.heif/.hif) that
            // skipped background embedding while paired.
            tx.execute(
                "UPDATE afiles
                 SET embeds = (
                     SELECT p.embeds FROM afiles p
                     WHERE p.media_subtype = 'raw_jpeg_pair'
                       AND p.live_photo_video_id = afiles.id
                       AND p.embeds IS NOT NULL
                     LIMIT 1
                 )
                 WHERE embeds IS NULL
                   AND id IN (
                     SELECT p.live_photo_video_id FROM afiles p
                     WHERE p.media_subtype = 'raw_jpeg_pair'
                       AND p.live_photo_video_id IS NOT NULL
                       AND p.embeds IS NOT NULL
                 )",
                [],
            ).map_err(|error| error.to_string())?;
            tx.execute(
                "UPDATE afiles SET media_subtype = NULL, live_photo_video_id = NULL
                 WHERE media_subtype = 'raw_jpeg_pair'",
                [],
            ).map_err(|error| error.to_string())?;
            tx.commit().map_err(|error| error.to_string())?;
            return Ok(());
        }
        // Visit every folder so pairs whose companion disappeared are cleared,
        // not only the folders that still have both file types.
        let folders = AFolder::get_all()?
            .into_iter()
            .filter(|folder| folder.album_id > 0)
            .filter_map(|folder| folder.id)
            .collect::<Vec<_>>();
        for folder_id in folders {
            Self::pair_raw_jpeg_in_folder(folder_id)?;
        }
        Ok(())
    }

    /// Returns true if `file_id` is hidden as a paired companion (Live Photo MOV
    /// or RAW+JPEG companion JPEG/HEIC) of an album-visible primary file.
    pub(crate) fn is_paired_companion(file_id: i64) -> Result<bool, String> {
        let conn = open_conn()?;
        conn.query_row(
            &format!(
                "SELECT EXISTS(
                    SELECT 1 FROM afiles primary_file
                    WHERE primary_file.live_photo_video_id = ?1
                      AND {}
                )",
                Self::album_scan_predicate("primary_file")
            ),
            params![file_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())
    }

    /// Returns all paired companion file IDs (`live_photo_video_id`) linked to a
    /// primary file within any of `folder_ids`.
    pub(crate) fn paired_companion_ids_in_folders(
        conn: &Connection,
        folder_ids: &[i64],
    ) -> Result<HashSet<i64>, String> {
        if folder_ids.is_empty() {
            return Ok(HashSet::new());
        }
        let placeholders = std::iter::repeat_n("?", folder_ids.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT DISTINCT live_photo_video_id
             FROM afiles
             WHERE folder_id IN ({placeholders})
               AND live_photo_video_id IS NOT NULL"
        );
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(folder_ids.iter()), |row| row.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<HashSet<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn pair_raw_jpeg_in_folder(folder_id: i64) -> Result<usize, String> {
        let small_image_filter = if let Some(folder) = AFolder::get_by_id(folder_id)? {
            let album = Album::get_album_by_id(folder.album_id)?;
            if album.excludes_path(Path::new(&folder.path)) {
                return Ok(0);
            }
            if album.file_types & 5 != 5 {
                return Self::clear_raw_jpeg_pairs_in_folder(folder_id);
            }
            album.small_image_filter.max(0) as u32
        } else {
            0
        };
        fn stem(name: &str) -> Option<String> {
            Path::new(name)
                .file_stem()?
                .to_str()
                .map(|value| value.to_ascii_lowercase())
        }
        fn ext(name: &str) -> String {
            Path::new(name)
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
        }
        struct PairCandidateRow {
            id: i64,
            name: String,
            file_type: i64,
            width: u32,
            height: u32,
            media_subtype: Option<String>,
            live_photo_video_id: Option<i64>,
            has_embeds: bool,
        }
        let mut conn = open_conn()?;
        let files: Vec<PairCandidateRow> = {
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, COALESCE(file_type, 0), COALESCE(width, 0), COALESCE(height, 0),
                            media_subtype, live_photo_video_id, embeds IS NOT NULL
                     FROM afiles
                     WHERE folder_id = ?1",
                )
                .map_err(|error| error.to_string())?;
            let rows = stmt
                .query_map(params![folder_id], |row| {
                    Ok(PairCandidateRow {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        file_type: row.get(2)?,
                        width: row.get::<_, i64>(3)?.max(0) as u32,
                        height: row.get::<_, i64>(4)?.max(0) as u32,
                        media_subtype: row.get(5)?,
                        live_photo_video_id: row.get(6)?,
                        has_embeds: row.get(7)?,
                    })
                })
                .map_err(|error| error.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?
        };

        let is_visible = |file: &PairCandidateRow| -> bool {
            if !matches!(file.file_type, 1 | 3) {
                return false;
            }
            if small_image_filter > 0
                && file.width > 0
                && file.height > 0
                && file.width < small_image_filter
                && file.height < small_image_filter
            {
                return false;
            }
            true
        };

        let mut companions = HashMap::<String, Vec<(i64, bool)>>::new();
        let mut raws = HashMap::<String, usize>::new();
        for file in &files {
            if !is_visible(file) {
                continue;
            }
            let file_ext = ext(&file.name);
            if file.media_subtype.as_deref() != Some("live_photo")
                && matches!(file_ext.as_str(), "jpg" | "jpeg" | "heic" | "heif" | "hif")
            {
                if let Some(file_stem) = stem(&file.name) {
                    companions
                        .entry(file_stem)
                        .or_default()
                        .push((file.id, file.has_embeds));
                }
            }
            if t_common::RAW_IMGS
                .iter()
                .any(|raw| raw.eq_ignore_ascii_case(&file_ext))
            {
                if let Some(file_stem) = stem(&file.name) {
                    *raws.entry(file_stem).or_default() += 1;
                }
            }
        }
        let mut updates = Vec::new();
        let mut embed_transfers = Vec::new();
        for file in &files {
            let file_ext = ext(&file.name);
            if !t_common::RAW_IMGS
                .iter()
                .any(|raw| raw.eq_ignore_ascii_case(&file_ext))
            {
                continue;
            }
            let Some(file_stem) = stem(&file.name) else {
                continue;
            };
            let candidates = companions.get(&file_stem);
            let desired = (is_visible(file)
                && raws.get(&file_stem) == Some(&1)
                && candidates.is_some_and(|c| c.len() == 1))
            .then(|| candidates.and_then(|c| c.first().copied()))
            .flatten();
            let desired_id = desired.map(|(cid, _)| cid);
            let current = (file.media_subtype.as_deref() == Some("raw_jpeg_pair"))
                .then_some(file.live_photo_video_id)
                .flatten();
            if desired_id != current {
                updates.push((file.id, desired_id));
            }
            if let Some((companion_id, companion_has_embeds)) = desired {
                if !file.has_embeds && companion_has_embeds {
                    embed_transfers.push((file.id, companion_id));
                }
            }
        }
        if updates.is_empty() && embed_transfers.is_empty() {
            return Ok(0);
        }
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        for (id, companion) in &updates {
            if let Some(companion) = companion {
                tx.execute(
                    "UPDATE afiles SET media_subtype = 'raw_jpeg_pair', live_photo_video_id = ?1 WHERE id = ?2",
                    params![companion, id],
                )
                .map_err(|error| error.to_string())?;
            } else {
                tx.execute(
                    "UPDATE afiles SET media_subtype = NULL, live_photo_video_id = NULL WHERE id = ?1 AND media_subtype = 'raw_jpeg_pair'",
                    params![id],
                )
                .map_err(|error| error.to_string())?;
            }
        }
        for (raw_id, companion_id) in &embed_transfers {
            tx.execute(
                "UPDATE afiles
                 SET embeds = (SELECT embeds FROM afiles WHERE id = ?1)
                 WHERE id = ?2 AND embeds IS NULL
                   AND EXISTS (SELECT 1 FROM afiles WHERE id = ?1 AND embeds IS NOT NULL)",
                params![companion_id, raw_id],
            )
            .map_err(|error| error.to_string())?;
        }
        tx.commit().map_err(|error| error.to_string())?;
        Ok(updates.len())
    }

    pub fn clear_raw_jpeg_pairs_in_folder(folder_id: i64) -> Result<usize, String> {
        open_conn()?.execute(
            "UPDATE afiles
             SET media_subtype = NULL, live_photo_video_id = NULL
             WHERE folder_id = ?1 AND media_subtype = 'raw_jpeg_pair'",
            params![folder_id],
        ).map_err(|error| error.to_string())
    }

    pub fn clear_raw_jpeg_pairs_in_album(album_id: i64) -> Result<usize, String> {
        open_conn()?.execute(
            "UPDATE afiles
             SET media_subtype = NULL, live_photo_video_id = NULL
             WHERE media_subtype = 'raw_jpeg_pair'
               AND folder_id IN (SELECT id FROM afolders WHERE album_id = ?1)",
            params![album_id],
        ).map_err(|error| error.to_string())
    }

    pub fn retain_excluded_image(album_id: i64, path: &str, width: u32, height: u32) -> Result<usize, String> {
        let path = Path::new(path);
        let parent = path.parent().ok_or("Image has no parent folder")?.to_string_lossy();
        let name = path.file_name().ok_or("Image has no filename")?.to_string_lossy();
        open_conn()?.execute("UPDATE afiles SET width=?1, height=?2
            WHERE name=?3 AND folder_id IN (SELECT id FROM afolders WHERE album_id=?4 AND path=?5)
            AND (width IS NOT ?1 OR height IS NOT ?2)",
            params![width, height, name.as_ref(), album_id, parent.as_ref()]).map_err(|e| e.to_string())
    }

    pub(crate) fn retain_skipped_scan_file(
        album_id: i64,
        path: &Path,
        scan_time: i64,
    ) -> Result<(), String> {
        let parent = path.parent().ok_or("File has no parent folder")?.to_string_lossy();
        let name = path.file_name().ok_or("File has no filename")?.to_string_lossy();
        open_conn()?.execute(
            "UPDATE afiles SET last_scan_time = ?1 WHERE name = ?2
             AND folder_id IN (SELECT id FROM afolders WHERE album_id = ?3 AND path = ?4)",
            params![scan_time, name.as_ref(), album_id, parent.as_ref()],
        ).map_err(|error| error.to_string())?;
        Ok(())
    }

    /// delete unseen files in an album (database only)
    pub fn delete_unseen_in_album(album_id: i64, current_scan_time: i64) -> Result<usize, String> {
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let scan_predicate = Self::album_scan_predicate("a");
        let affected_persons =
            person_ids_for_unseen_in_album_on(&tx, album_id, current_scan_time, &scan_predicate)?;
        let query = format!("DELETE FROM afiles AS a
            WHERE COALESCE(last_scan_time, 0) < ?1
            AND folder_id IN (SELECT id FROM afolders WHERE album_id = ?2)
            AND {}", scan_predicate);
        let result = tx
            .execute(&query, params![current_scan_time, album_id])
            .map_err(|e| e.to_string())?;
        let needs_thumbnail = reconcile_affected_persons_on(&tx, &affected_persons)?;
        tx.commit().map_err(|e| e.to_string())?;
        refresh_person_thumbnails(needs_thumbnail);
        Ok(result)
    }

    /// Get a file's has_tags status
    pub fn get_has_tags(file_id: i64) -> Result<bool, String> {
        let conn = open_conn()?;
        let result = conn
            .query_row(
                "SELECT has_tags FROM afiles WHERE id = ?1",
                params![file_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// get all taken dates from db
    pub fn get_taken_dates(sort: i64) -> Result<Vec<(String, i64)>, String> {
        let conn = open_conn()?;

        // sort encodes both the date column and direction:
        //   sort / 2  →  0=taken_date, 1=created_at, 2=modified_at
        //   sort % 2  →  0=ASC, 1=DESC
        let sort_type = sort / 2;
        let order_clause = if sort % 2 == 0 { "ASC" } else { "DESC" };

        let date_col = match sort_type {
            0 => "a.taken_date",
            1 => "a.created_at",
            2 => "a.modified_at",
            _ => "a.taken_date",
        };

        let date_expr = format!(
            "strftime('%Y-%m-%d', {}, 'unixepoch', 'localtime')",
            date_col
        );
        let query = format!(
            "SELECT {} AS group_date, COUNT(1)
            FROM afiles a
            JOIN afolders b ON a.folder_id = b.id
            WHERE {} IS NOT NULL AND ({} < 0 OR {} >= 86400) AND {}{} AND {}
            GROUP BY {}
            ORDER BY group_date {}",
            date_expr,
            date_col,
            date_col,
            date_col,
            Self::live_photo_companion_exclusion_condition(),
            Self::album_filter_sql("a"),
            Self::search_exclusion_condition("b"),
            date_expr,
            order_clause
        );

        let mut stmt = conn
            .prepare(&query)
            .map_err(|e| format!("Failed to prepare query: {}", e))?;

        // Use collect() to simplify result collection
        let results: Vec<(String, i64)> = stmt
            .query_map(params![], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| format!("Query execution failed: {}", e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to process rows: {}", e))?;

        Ok(results)
    }

    // helper to build search query conditions and params
    // Returns (joins_clause, where_clause, params)
    fn build_search_query_parts(params: &QueryParams) -> (String, String, Vec<Box<dyn ToSql>>) {
        let mut joins = Vec::new();
        let mut conditions: Vec<String> =
            vec![Self::live_photo_companion_exclusion_condition().to_string()];
        let mut sql_params: Vec<Box<dyn ToSql>> = Vec::new();

        if !params.search_file_name.is_empty() {
            let columns = [
                "a.name",
                "a.comments",
                "a.e_title",
                "a.e_headline",
                "a.e_artist",
                "a.e_copyright",
                "a.e_software",
                "a.e_sublocation",
                "a.e_city",
                "a.e_state",
                "a.e_country",
                "a.e_country_code",
            ];
            let matches = columns.map(|column| format!("{column} LIKE ? COLLATE NOCASE"));
            conditions.push(format!("({})", matches.join(" OR ")));
            let pattern = format!("%{}%", params.search_file_name);
            for _ in columns {
                sql_params.push(Box::new(pattern.clone()));
            }
        }

        if let Some(condition) = Self::build_browser_file_type_condition(params.search_file_type) {
            conditions.push(condition);
        }

        Self::append_album_filter(&mut conditions);

        if !params.search_all_subfolders.is_empty() {
            // Match path that starts with search_folder followed by '/' or end of string
            conditions.push("(b.path = ? OR b.path LIKE ? ESCAPE '\\')".to_string());
            sql_params.push(Box::new(params.search_all_subfolders.clone()));
            sql_params.push(Box::new(subtree_like_pattern(&params.search_all_subfolders)));
        }

        if !params.search_folder.is_empty() {
            conditions.push("(b.path = ?)".to_string());
            sql_params.push(Box::new(params.search_folder.clone()));
        }

        if params.added_since > 0 {
            conditions.push("a.added_at >= ?".to_string());
            sql_params.push(Box::new(params.added_since));
        }

        if params.start_date == -1 && params.end_date == -1 {
            // "On This Day" feature: find all photos taken on the same month and day as today
            let now = chrono::Local::now();
            let today_month_day = now.format("%m-%d").to_string();
            conditions
                .push("strftime('%m-%d', a.taken_date, 'unixepoch', 'localtime') = ?".to_string());
            sql_params.push(Box::new(today_month_day));
        } else if params.start_date < params.end_date {
            let date_col = match params.calendar_sort / 2 {
                0 => "a.taken_date",
                1 => "a.created_at",
                2 => "a.modified_at",
                _ => "a.taken_date",
            };
            conditions.push(format!("{} >= ? AND {} < ?", date_col, date_col));
            sql_params.push(Box::new(params.start_date));
            sql_params.push(Box::new(params.end_date));
        }

        if !params.make.is_empty() {
            conditions.push("UPPER(a.e_make) = UPPER(?)".to_string());
            sql_params.push(Box::new(params.make.clone()));
            if !params.model.is_empty() {
                conditions.push("a.e_model = ?".to_string());
                sql_params.push(Box::new(params.model.clone()));
            }
        }

        if !params.lens_make.is_empty() {
            conditions.push("UPPER(a.e_lens_make) = UPPER(?)".to_string());
            sql_params.push(Box::new(params.lens_make.clone()));
            if !params.lens_model.is_empty() {
                conditions.push("a.e_lens_model = ?".to_string());
                sql_params.push(Box::new(params.lens_model.clone()));
            }
        }

        if let Some(cc) = &params.location_cc {
            conditions.push("COALESCE(a.geo_cc, '') = ?".to_string());
            sql_params.push(Box::new(cc.clone()));
            // Match the sidebar's location-bearing records for unknown countries.
            if cc.is_empty() {
                conditions.push("(COALESCE(a.geo_admin1, '') <> '' OR COALESCE(a.geo_name, '') <> '')".to_string());
            }
        }

        if params.location_depth >= 2 || !params.location_admin1.is_empty() {
            conditions.push("COALESCE(a.geo_admin1, '') = ?".to_string());
            sql_params.push(Box::new(params.location_admin1.clone()));
            if params.location_depth >= 3 || !params.location_name.is_empty() {
                conditions.push("COALESCE(a.geo_name, '') = ?".to_string());
                sql_params.push(Box::new(params.location_name.clone()));
            }
        }

        if let (Some(min_lat), Some(max_lat), Some(min_lon), Some(max_lon)) = (
            params.gps_min_lat,
            params.gps_max_lat,
            params.gps_min_lon,
            params.gps_max_lon,
        ) {
            conditions.push("a.gps_latitude BETWEEN ? AND ?".to_string());
            sql_params.push(Box::new(min_lat));
            sql_params.push(Box::new(max_lat));

            if min_lon <= max_lon {
                conditions.push("a.gps_longitude BETWEEN ? AND ?".to_string());
                sql_params.push(Box::new(min_lon));
                sql_params.push(Box::new(max_lon));
            } else {
                // map view crosses the antimeridian (e.g. min=170, max=-170)
                conditions.push("(a.gps_longitude >= ? OR a.gps_longitude <= ?)".to_string());
                sql_params.push(Box::new(min_lon));
                sql_params.push(Box::new(max_lon));
            }
        }

        Self::append_browser_filters(&params.browser_filters, &mut conditions);
        if params.is_favorite {
            conditions.push("a.is_favorite = 1".to_string());
        }

        if params.rating == -2 {
            conditions.push("a.rating > 0".to_string());
        } else if params.rating == 0 {
            conditions.push("(a.rating = 0 OR a.rating IS NULL)".to_string());
        } else if params.rating > 0 {
            conditions.push("a.rating = ?".to_string());
            sql_params.push(Box::new(params.rating));
        }

        if (0..=2).contains(&params.culling_flag) {
            conditions.push("COALESCE(a.culling_flag, 0) = ?".to_string());
            sql_params.push(Box::new(params.culling_flag));
        }

        const TAG_SUBTREE_MATCH: &str = "EXISTS (WITH RECURSIVE descendants(id) AS (SELECT id FROM atags WHERE id=? UNION ALL SELECT t.id FROM atags t JOIN descendants d ON t.parent_id=d.id) SELECT 1 FROM afile_tags ft JOIN descendants d ON d.id=ft.tag_id WHERE ft.file_id=a.id)";
        if let Some(filter) = &params.tag_filter {
            let positive = |ids: &[i64]| -> std::collections::BTreeSet<i64> {
                ids.iter().copied().filter(|id| *id > 0).collect()
            };
            let ids = positive(&filter.ids);
            let excluded = positive(&filter.exclude);
            if !ids.is_empty() {
                let parts: Vec<&str> = ids.iter().map(|id| {
                    sql_params.push(Box::new(*id));
                    TAG_SUBTREE_MATCH
                }).collect();
                conditions.push(format!("({})", parts.join(if filter.any { " OR " } else { " AND " })));
            } else if excluded.is_empty() {
                conditions.push("0".to_string());
            }
            for id in excluded {
                sql_params.push(Box::new(id));
                conditions.push(format!("NOT {TAG_SUBTREE_MATCH}"));
            }
        } else if params.tag_id > 0 {
            conditions.push(TAG_SUBTREE_MATCH.to_string());
            sql_params.push(Box::new(params.tag_id));
        }


        if params.person_id > 0 {
            joins.push("INNER JOIN faces f ON a.id = f.file_id AND f.is_ignored = 0");
            conditions.push("f.person_id = ?".to_string());
            sql_params.push(Box::new(params.person_id));
        }
        if params.person_group_id > 0 {
            conditions.push(
                "EXISTS (SELECT 1 FROM faces fg
                 JOIN person_group_members pgm ON pgm.person_id = fg.person_id
                 WHERE fg.file_id = a.id AND fg.is_ignored = 0 AND pgm.group_id = ?)"
                    .to_string(),
            );
            sql_params.push(Box::new(params.person_group_id));
        }

        conditions.push(Self::search_exclusion_condition("b"));

        let joins_clause = if !joins.is_empty() {
            format!(" {}", joins.join(" "))
        } else {
            String::new()
        };

        let where_clause = if !conditions.is_empty() {
            format!(" WHERE {}", conditions.join(" AND "))
        } else {
            String::new()
        };

        (joins_clause, where_clause, sql_params)
    }

    // get query count and sum
    pub fn get_query_count_and_sum(params: &QueryParams) -> Result<(i64, i64), String> {
        let (joins, where_clause, sql_params) = Self::build_search_query_parts(params);

        let sql = if params.has_person_filter() {
            // Use subquery with GROUP BY to handle potential duplicate rows when joining faces
            format!(
                "SELECT COUNT(*), SUM(size) FROM (SELECT a.id, {item_size} AS size FROM afiles a
                LEFT JOIN afolders b ON a.folder_id = b.id
                LEFT JOIN albums c ON b.album_id = c.id
                {}{} GROUP BY a.id)",
                joins, where_clause,
                item_size = Self::ITEM_SIZE_SQL
            )
        } else {
            format!("{}{}{}", Self::build_count_query(), joins, where_clause)
        };

        let final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        Self::query_count_and_sum(&sql, &final_params)
    }

    fn get_query_files_direct(
        params: &QueryParams,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<Self>, String> {
        let (joins, where_clause, sql_params) = Self::build_search_query_parts(params);

        let mut query = Self::build_base_query();
        query.push_str(&joins);
        query.push_str(&where_clause);

        // fix issues that some files have multiple identical person_ids
        if params.has_person_filter() {
            query.push_str(" GROUP BY a.id");
        }

        // sort
        query.push_str(&format!(" ORDER BY {}", Self::build_order_clause(params)));

        // A non-positive limit returns the complete result set. Virtualized views
        // use positive limits; unified search needs all text matches.
        query.push_str(" LIMIT ? OFFSET ?");
        let resolved_limit = if limit > 0 { limit } else { -1 };

        let mut final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        final_params.push(&resolved_limit);
        final_params.push(&offset);
        Self::query_files(&query, &final_params)
    }

    #[cfg(not(test))]
    fn warm_query_id_cache_in_background(
        cache_key: QueryCacheKey,
        gen_counter: Arc<AtomicU64>,
        params: QueryParams,
    ) {
        let in_flight = IN_FLIGHT_QUERY_WARMUPS.get_or_init(|| Mutex::new(HashSet::new()));
        if let Ok(mut guard) = in_flight.lock() {
            if !guard.insert(cache_key.clone()) {
                return;
            }
        }
        let library_id = AThumb::get_current_library_id();
        std::thread::spawn(move || {
            let _ = crate::t_cmds::with_current_library(&library_id, || {
                if gen_counter.load(Ordering::Acquire) == cache_key.generation {
                    if let Ok(ids) = Self::query_file_ids_uncached(&params) {
                        if gen_counter.load(Ordering::Acquire) == cache_key.generation {
                            lru_put(query_id_cache(), cache_key.clone(), Arc::new(ids));
                        }
                    }
                }
                Ok::<(), String>(())
            });
            if let Ok(mut guard) = in_flight.lock() {
                guard.remove(&cache_key);
            }
        });
    }

    // get query files
    pub fn get_query_files(
        params: &QueryParams,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<Self>, String> {
        if limit <= 0 {
            return Self::get_query_files_direct(params, offset, limit);
        }

        let start = offset.max(0) as usize;
        let count = limit as usize;

        if let Ok((cache_key, gen_counter)) = make_query_cache_key(params) {
            if let Some(ids) = lru_get(query_id_cache(), &cache_key) {
                if start >= ids.len() {
                    return Ok(Vec::new());
                }
                let end = start.saturating_add(count).min(ids.len());
                return Self::get_files_by_ids_ordered(&ids[start..end]);
            }

            if offset <= 0 {
                // Keep initial page load (OFFSET 0) instantaneous (~2 ms), and warm
                // the ordered ID list in the background when there are more pages.
                let rows = Self::get_query_files_direct(params, offset, limit)?;
                #[cfg(not(test))]
                if rows.len() >= count {
                    Self::warm_query_id_cache_in_background(cache_key, gen_counter, params.clone());
                }
                return Ok(rows);
            }

            // Deep scroll cache miss: materialize the ordered ID list once (~640 KB
            // for 80K rows) so every subsequent jump to any offset is O(1) via PK lookup.
            let ids = Arc::new(Self::query_file_ids_uncached(params)?);
            if gen_counter.load(Ordering::Acquire) == cache_key.generation {
                lru_put(query_id_cache(), cache_key, ids.clone());
            }
            if start >= ids.len() {
                return Ok(Vec::new());
            }
            let end = start.saturating_add(count).min(ids.len());
            return Self::get_files_by_ids_ordered(&ids[start..end]);
        }

        Self::get_query_files_direct(params, offset, limit)
    }

    fn append_browser_filters(filters: &BrowserFilters, conditions: &mut Vec<String>) {
        for (value, column, max) in [(filters.favorite, "is_favorite", 1), (filters.culling, "culling_flag", 2)] {
            if let Some(value) = value.filter(|value| (0..=max).contains(value)) {
                conditions.push(format!("COALESCE(a.{column}, 0) = {value}"));
            }
        }
        if let Some(rating) = filters.rating.filter(|value| (0..=5).contains(value)) {
            let op = if rating == 0 { "=" } else { match filters.rating_op.as_str() { "eq" => "=", "lte" => "<=", _ => ">=" } };
            conditions.push(format!("COALESCE(a.rating, 0) {op} {rating}"));
        }
        if filters.rating == Some(-2) {
            conditions.push("COALESCE(a.rating, 0) > 0".into());
        }
        match filters.tags {
            Some(0) => conditions.push("NOT EXISTS (SELECT 1 FROM afile_tags ft WHERE ft.file_id=a.id)".into()),
            Some(1) => conditions.push("EXISTS (SELECT 1 FROM afile_tags ft WHERE ft.file_id=a.id)".into()),
            _ => {}
        }
    }

    fn group_key_and_sort_expr(group_by: i64, calendar_sort: i64) -> Option<(String, String)> {
        let date_col = match calendar_sort / 2 {
            1 => "a.created_at",
            2 => "a.modified_at",
            _ => "a.taken_date",
        };
        match group_by {
            GROUP_BY_FOLDER_PATH => {
                Some((
                    "COALESCE(b.path, 'unknown-folder')".to_string(),
                    "COALESCE(b.modified_at, b.created_at, 0)".to_string(),
                ))
            }
            GROUP_BY_DATE_DAY => {
                let day_bucket = format!("strftime('%s', date({date_col}, 'unixepoch', 'localtime'), 'utc')");
                Some((
                    format!("CASE WHEN {date_col} IS NULL THEN 'unknown-date' ELSE CAST({day_bucket} AS TEXT) END"),
                    "0".to_string(),
                ))
            }
            GROUP_BY_DATE_MONTH => {
                let month_bucket = format!("strftime('%s', date({date_col}, 'unixepoch', 'localtime', 'start of month'), 'utc')");
                Some((
                    format!("CASE WHEN {date_col} IS NULL THEN 'unknown-month' ELSE CAST({month_bucket} AS TEXT) END"),
                    "0".to_string(),
                ))
            }
            GROUP_BY_DATE_YEAR => {
                let year_bucket = format!("strftime('%s', date({date_col}, 'unixepoch', 'localtime', 'start of year'), 'utc')");
                Some((
                    format!("CASE WHEN {date_col} IS NULL THEN 'unknown-year' ELSE CAST({year_bucket} AS TEXT) END"),
                    "0".to_string(),
                ))
            }
            GROUP_BY_RATING => Some((
                "CAST(COALESCE(a.rating, 0) AS TEXT)".to_string(),
                "0".to_string(),
            )),
            GROUP_BY_LOCATION => Some((
                "CASE WHEN COALESCE(a.geo_name, a.geo_admin1, a.geo_cc, '') = '' THEN 'unknown-location' ELSE COALESCE(a.geo_name, a.geo_admin1, a.geo_cc) END".to_string(),
                "COALESCE(a.geo_cc, '')".to_string(),
            )),
            GROUP_BY_CAMERA => Some((
                "CASE WHEN TRIM(COALESCE(a.e_make, '') || ' ' || COALESCE(a.e_model, '')) = '' THEN 'unknown-camera' ELSE TRIM(COALESCE(a.e_make, '') || ' ' || COALESCE(a.e_model, '')) END".to_string(),
                "COALESCE(a.e_model, '')".to_string(),
            )),
            GROUP_BY_LENS => Some((
                "CASE WHEN COALESCE(a.e_lens_model, '') = '' THEN 'unknown-lens' ELSE a.e_lens_model END".to_string(),
                "COALESCE(a.e_lens_model, '')".to_string(),
            )),
            GROUP_BY_FILE_TYPE => Some((
                "CASE a.file_type WHEN 1 THEN 'image' WHEN 3 THEN 'raw' WHEN 2 THEN 'video' ELSE 'other' END".to_string(),
                "0".to_string(),
            )),
            GROUP_BY_CULLING => Some((
                "CAST(COALESCE(a.culling_flag, 0) AS TEXT)".to_string(),
                "0".to_string(),
            )),
            _ => None,
        }
    }

    fn group_order_clause_values(
        group_by: i64,
        folder_sort: i64,
        calendar_sort: i64,
        category_sort: i64,
    ) -> String {
        match group_by {
            GROUP_BY_DATE_DAY | GROUP_BY_DATE_MONTH | GROUP_BY_DATE_YEAR => {
                let dir = if calendar_sort % 2 == 1 {
                    "DESC"
                } else {
                    "ASC"
                };
                format!(
                    "CAST(group_id AS INTEGER) {}, label COLLATE NOCASE ASC",
                    dir
                )
            }
            GROUP_BY_FOLDER_PATH => match folder_sort {
                1 => "label COLLATE NOCASE DESC".to_string(),
                2 => "MAX(group_sort) ASC, label COLLATE NOCASE ASC".to_string(),
                3 => "MAX(group_sort) DESC, label COLLATE NOCASE ASC".to_string(),
                _ => "label COLLATE NOCASE ASC".to_string(),
            },
            GROUP_BY_RATING => "CAST(group_id AS INTEGER) DESC".to_string(),
            GROUP_BY_FILE_TYPE => "CASE group_id WHEN 'image' THEN 0 WHEN 'raw' THEN 1 WHEN 'video' THEN 2 ELSE 3 END".to_string(),
            GROUP_BY_CULLING => "CASE group_id WHEN '1' THEN 0 WHEN '2' THEN 1 ELSE 2 END".to_string(),
            GROUP_BY_LOCATION | GROUP_BY_CAMERA | GROUP_BY_LENS => match category_sort {
                1 => "CASE WHEN group_id LIKE 'unknown-%' THEN 1 ELSE 0 END, MAX(group_sort) COLLATE NOCASE DESC, label COLLATE NOCASE DESC".to_string(),
                2 => "CASE WHEN group_id LIKE 'unknown-%' THEN 1 ELSE 0 END, COUNT(*) ASC, label COLLATE NOCASE ASC".to_string(),
                3 => "CASE WHEN group_id LIKE 'unknown-%' THEN 1 ELSE 0 END, COUNT(*) DESC, label COLLATE NOCASE ASC".to_string(),
                _ => "CASE WHEN group_id LIKE 'unknown-%' THEN 1 ELSE 0 END, MAX(group_sort) COLLATE NOCASE ASC, label COLLATE NOCASE ASC".to_string(),
            },
            _ => "group_id ASC, label COLLATE NOCASE ASC".to_string(),
        }
    }

    fn synchronized_group_order(group_by: i64, folder_sort: i64, calendar_sort: i64, category_sort: i64, sort_order: i64) -> String {
        let order = i64::from(sort_order != 0);
        let dir = if order == 0 { "ASC" } else { "DESC" };
        match group_by {
            GROUP_BY_RATING => format!("CAST(group_id AS INTEGER) {dir}"),
            GROUP_BY_FILE_TYPE => format!("CASE group_id WHEN 'image' THEN 0 WHEN 'raw' THEN 1 WHEN 'video' THEN 2 ELSE 3 END {dir}"),
            GROUP_BY_CULLING => format!("CASE group_id WHEN '1' THEN 0 WHEN '2' THEN 1 ELSE 2 END {dir}"),
            _ => Self::group_order_clause_values(group_by,
                folder_sort / 2 * 2 + order, calendar_sort / 2 * 2 + order, category_sort / 2 * 2 + order),
        }
    }

    fn group_order_clause(params: &QueryParams) -> String {
        Self::synchronized_group_order(
            params.group_by,
            params.folder_sort,
            params.calendar_sort,
            params.category_sort,
            params.sort_order,
        )
    }

    fn smart_group_order_clause(params: &SmartQueryParams) -> String {
        Self::synchronized_group_order(
            params.group_by,
            params.folder_sort,
            params.calendar_sort,
            params.category_sort,
            params.sort_order,
        )
    }

    fn query_groups(params: &QueryParams) -> Result<Vec<QueryGroup>, String> {
        let Some((group_id_expr, sort_expr)) =
            Self::group_key_and_sort_expr(params.group_by, params.calendar_sort)
        else {
            return Ok(Vec::new());
        };
        let (joins, where_clause, sql_params) = Self::build_search_query_parts(params);
        let sql = format!(
            "SELECT group_id, group_id AS label, COUNT(*), COALESCE(SUM(size), 0)
             FROM (
                SELECT DISTINCT a.id, {item_size} AS size, {group_id_expr} AS group_id, {sort_expr} AS group_sort
                FROM afiles a
                LEFT JOIN afolders b ON a.folder_id = b.id
                LEFT JOIN albums c ON b.album_id = c.id
                {joins}{where_clause}
             )
             GROUP BY group_id
             ORDER BY {}",
            Self::group_order_clause(params),
            item_size = Self::ITEM_SIZE_SQL
        );
        let final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        let conn = open_conn()?;
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(&final_params[..], |row| {
                Ok(QueryGroup {
                    id: row.get(0)?,
                    label: row.get(1)?,
                    count: row.get(2)?,
                    size: row.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut groups = Vec::new();
        for group in rows {
            groups.push(group.map_err(|e| e.to_string())?);
        }
        Ok(groups)
    }

    fn build_grouped_query_result<F>(
        groups: Vec<QueryGroup>,
        offset: i64,
        limit: i64,
        mut get_files_in_group: F,
    ) -> Result<GroupedQueryResult, String>
    where
        F: FnMut(&QueryGroup, i64, i64) -> Result<Vec<Self>, String>,
    {
        let total_item_count = groups.iter().map(|group| group.count).sum::<i64>();
        let total_size = groups.iter().map(|group| group.size).sum::<i64>();
        let total_row_count = total_item_count + groups.len() as i64;
        let mut grouped_query_groups = Vec::with_capacity(groups.len());
        let mut group_row_cursor = 0_i64;
        for group in &groups {
            grouped_query_groups.push(GroupedQueryGroup {
                group_id: group.id.clone(),
                label: group.label.clone(),
                count: group.count,
                size: group.size,
                row_index: group_row_cursor,
            });
            group_row_cursor += group.count + 1;
        }

        let start = offset.max(0);
        let end = if limit <= 0 {
            start
        } else {
            (start + limit).min(total_row_count)
        };
        let mut rows = Vec::new();
        let mut row_cursor = 0_i64;
        let mut file_index_cursor = 0_i64;

        for group in groups {
            let header_row = row_cursor;
            let file_rows_start = header_row + 1;
            let file_rows_end = file_rows_start + group.count;

            if header_row >= start && header_row < end {
                rows.push(GroupedQueryRow::Group {
                    row_id: format!("group-row-{}", group.id),
                    group_id: group.id.clone(),
                    label: group.label.clone(),
                    count: group.count,
                    size: group.size,
                });
            }

            let file_overlap_start = start.max(file_rows_start);
            let file_overlap_end = end.min(file_rows_end);
            if file_overlap_start < file_overlap_end {
                let group_file_offset = file_overlap_start - file_rows_start;
                let group_file_limit = file_overlap_end - file_overlap_start;
                let files = get_files_in_group(&group, group_file_offset, group_file_limit)?;
                for (index, file) in files.into_iter().enumerate() {
                    let file_index = file_index_cursor + group_file_offset + index as i64;
                    let file_id = file.id.unwrap_or(file_index);
                    rows.push(GroupedQueryRow::Item {
                        row_id: format!("item-row-{}", file_id),
                        group_id: group.id.clone(),
                        file_index,
                        file,
                    });
                }
            }

            row_cursor = file_rows_end;
            file_index_cursor += group.count;
            if row_cursor >= end {
                break;
            }
        }

        Ok(GroupedQueryResult {
            rows,
            groups: grouped_query_groups,
            total_item_count,
            total_row_count,
            total_size,
        })
    }

    fn build_cached_grouped_index(params: &QueryParams) -> Result<Option<CachedGroupedIndex>, String> {
        let Some((group_id_expr, _)) =
            Self::group_key_and_sort_expr(params.group_by, params.calendar_sort)
        else {
            return Ok(None);
        };
        let groups = Self::query_groups(params)?;
        let total_item_count = groups.iter().map(|g| g.count).sum::<i64>();
        let total_size = groups.iter().map(|g| g.size).sum::<i64>();
        let total_row_count = total_item_count + groups.len() as i64;
        let mut grouped_query_groups = Vec::with_capacity(groups.len());
        let mut group_row_cursor = 0_i64;
        for group in &groups {
            grouped_query_groups.push(GroupedQueryGroup {
                group_id: group.id.clone(),
                label: group.label.clone(),
                count: group.count,
                size: group.size,
                row_index: group_row_cursor,
            });
            group_row_cursor += group.count + 1;
        }

        if groups.is_empty() {
            return Ok(Some(CachedGroupedIndex {
                groups,
                grouped_query_groups,
                group_spans: Vec::new(),
                ordered_file_ids: Vec::new(),
                total_item_count,
                total_row_count,
                total_size,
            }));
        }

        // Fetch all (group_id, file_id) pairs in one ordered scan instead of
        // re-scanning the entire catalog once per group on every scroll chunk.
        let (joins, where_clause, sql_params) = Self::build_search_query_parts(params);
        let mut sql = format!(
            "SELECT {group_id_expr}, a.id
             FROM afiles a
             LEFT JOIN afolders b ON a.folder_id = b.id
             LEFT JOIN albums c ON b.album_id = c.id
             {joins}{where_clause}"
        );
        if params.has_person_filter() {
            sql.push_str(" GROUP BY a.id");
        }
        sql.push_str(&format!(" ORDER BY {}", Self::build_order_clause(params)));

        let final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        let conn = open_conn()?;
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let mut by_group: HashMap<String, Vec<i64>> = HashMap::with_capacity(groups.len());
        let rows = stmt
            .query_map(&final_params[..], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (gid, fid) = row.map_err(|e| e.to_string())?;
            by_group.entry(gid).or_default().push(fid);
        }

        let mut ordered_file_ids = Vec::with_capacity(total_item_count.max(0) as usize);
        let mut group_spans = Vec::with_capacity(groups.len());
        for group in &groups {
            let start = ordered_file_ids.len();
            if let Some(ids) = by_group.remove(&group.id) {
                ordered_file_ids.extend(ids);
            }
            group_spans.push((start, ordered_file_ids.len() - start));
        }

        Ok(Some(CachedGroupedIndex {
            groups,
            grouped_query_groups,
            group_spans,
            ordered_file_ids,
            total_item_count,
            total_row_count,
            total_size,
        }))
    }

    fn get_or_build_grouped_index(
        params: &QueryParams,
    ) -> Result<Option<Arc<CachedGroupedIndex>>, String> {
        let Ok((cache_key, gen_counter)) = make_query_cache_key(params) else {
            return Ok(Self::build_cached_grouped_index(params)?.map(Arc::new));
        };
        if let Some(cached) = lru_get(grouped_query_cache(), &cache_key) {
            return Ok(Some(cached));
        }
        let Some(built) = Self::build_cached_grouped_index(params)? else {
            return Ok(None);
        };
        let arc = Arc::new(built);
        if gen_counter.load(Ordering::Acquire) == cache_key.generation {
            lru_put(grouped_query_cache(), cache_key, arc.clone());
        }
        Ok(Some(arc))
    }

    pub fn get_grouped_query_rows(
        params: &QueryParams,
        offset: i64,
        limit: i64,
    ) -> Result<GroupedQueryResult, String> {
        let Some(index) = Self::get_or_build_grouped_index(params)? else {
            return Ok(GroupedQueryResult {
                rows: Vec::new(),
                groups: Vec::new(),
                total_item_count: 0,
                total_row_count: 0,
                total_size: 0,
            });
        };

        let start = offset.max(0);
        let end = if limit <= 0 {
            start
        } else {
            (start + limit).min(index.total_row_count)
        };

        // Pass 1: collect only the file IDs visible in [start, end) so we load
        // all of them in a single primary-key IN (...) query.
        let mut needed_ids = Vec::new();
        let mut row_cursor = 0_i64;
        for (gi, group) in index.groups.iter().enumerate() {
            let file_rows_start = row_cursor + 1;
            let file_rows_end = file_rows_start + group.count;
            let overlap_start = start.max(file_rows_start);
            let overlap_end = end.min(file_rows_end);
            if overlap_start < overlap_end {
                let (span_start, span_len) = index.group_spans[gi];
                let local_start = (overlap_start - file_rows_start) as usize;
                let local_end = ((overlap_end - file_rows_start) as usize).min(span_len);
                if local_start < local_end {
                    needed_ids.extend_from_slice(
                        &index.ordered_file_ids[span_start + local_start..span_start + local_end],
                    );
                }
            }
            row_cursor = file_rows_end;
            if row_cursor >= end {
                break;
            }
        }

        let mut files_by_id: HashMap<i64, Self> = if needed_ids.is_empty() {
            HashMap::new()
        } else {
            Self::get_files_by_ids(&needed_ids)?
                .into_iter()
                .filter_map(|f| f.id.map(|id| (id, f)))
                .collect()
        };

        // Pass 2: assemble group headers and file rows in exact flattened order.
        let mut rows = Vec::with_capacity((end - start).max(0) as usize);
        let mut row_cursor = 0_i64;
        let mut file_index_cursor = 0_i64;
        for (gi, group) in index.groups.iter().enumerate() {
            let header_row = row_cursor;
            let file_rows_start = header_row + 1;
            let file_rows_end = file_rows_start + group.count;

            if header_row >= start && header_row < end {
                rows.push(GroupedQueryRow::Group {
                    row_id: format!("group-row-{}", group.id),
                    group_id: group.id.clone(),
                    label: group.label.clone(),
                    count: group.count,
                    size: group.size,
                });
            }

            let overlap_start = start.max(file_rows_start);
            let overlap_end = end.min(file_rows_end);
            if overlap_start < overlap_end {
                let (span_start, span_len) = index.group_spans[gi];
                let local_start = (overlap_start - file_rows_start) as usize;
                let local_end = ((overlap_end - file_rows_start) as usize).min(span_len);
                if local_start < local_end {
                    let group_file_offset = overlap_start - file_rows_start;
                    let mut emitted = 0_i64;
                    for &fid in
                        &index.ordered_file_ids[span_start + local_start..span_start + local_end]
                    {
                        if let Some(file) = files_by_id.remove(&fid) {
                            let file_index = file_index_cursor + group_file_offset + emitted;
                            let file_id = file.id.unwrap_or(file_index);
                            rows.push(GroupedQueryRow::Item {
                                row_id: format!("item-row-{}", file_id),
                                group_id: group.id.clone(),
                                file_index,
                                file,
                            });
                            emitted += 1;
                        }
                    }
                }
            }

            row_cursor = file_rows_end;
            file_index_cursor += group.count;
            if row_cursor >= end {
                break;
            }
        }

        Ok(GroupedQueryResult {
            rows,
            groups: index.grouped_query_groups.clone(),
            total_item_count: index.total_item_count,
            total_row_count: index.total_row_count,
            total_size: index.total_size,
        })
    }

    pub fn get_group_file_ids(params: &QueryParams, group_id: &str) -> Result<Vec<i64>, String> {
        let Some((group_id_expr, _)) =
            Self::group_key_and_sort_expr(params.group_by, params.calendar_sort)
        else {
            return Ok(Vec::new());
        };
        let (joins, where_clause, mut sql_params) = Self::build_search_query_parts(params);
        let mut query = format!(
            "SELECT a.id
             FROM afiles a
             LEFT JOIN afolders b ON a.folder_id = b.id
             LEFT JOIN albums c ON b.album_id = c.id
             {joins}{where_clause}"
        );
        if where_clause.is_empty() {
            query.push_str(&format!(" WHERE {} = ?", group_id_expr));
        } else {
            query.push_str(&format!(" AND {} = ?", group_id_expr));
        }
        sql_params.push(Box::new(group_id.to_string()));
        query.push_str(" GROUP BY a.id");
        query.push_str(&format!(" ORDER BY {}", Self::build_order_clause(params)));

        let final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        let conn = open_conn()?;
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(&final_params[..], |row| row.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;

        let mut ids = Vec::new();
        for id in rows {
            ids.push(id.map_err(|e| e.to_string())?);
        }
        Ok(ids)
    }

    /// Resolve a file's index in the flattened grouped result without loading
    /// the ID list for every preceding group.
    pub fn get_grouped_file_position(
        params: &QueryParams,
        file_id: i64,
    ) -> Result<Option<i64>, String> {
        if file_id <= 0 {
            return Ok(None);
        }
        let Some((group_id_expr, _)) =
            Self::group_key_and_sort_expr(params.group_by, params.calendar_sort)
        else {
            return Ok(None);
        };

        let (joins, where_clause, mut sql_params) = Self::build_search_query_parts(params);
        let mut query = format!(
            "SELECT {group_id_expr}
             FROM afiles a
             LEFT JOIN afolders b ON a.folder_id = b.id
             LEFT JOIN albums c ON b.album_id = c.id
             {joins}{where_clause}"
        );
        if where_clause.is_empty() {
            query.push_str(" WHERE a.id = ?");
        } else {
            query.push_str(" AND a.id = ?");
        }
        sql_params.push(Box::new(file_id));

        let final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        let conn = open_conn()?;
        let group_id = conn
            .query_row(&query, &final_params[..], |row| row.get::<_, String>(0))
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(group_id) = group_id else {
            return Ok(None);
        };

        let groups = Self::query_groups(params)?;
        let Some(group_index) = groups.iter().position(|group| group.id == group_id) else {
            return Ok(None);
        };
        let preceding_count = groups[..group_index]
            .iter()
            .map(|group| group.count)
            .sum::<i64>();
        let group_file_ids = Self::get_group_file_ids(params, &group_id)?;
        Ok(group_file_ids
            .iter()
            .position(|id| *id == file_id)
            .map(|index| preceding_count + index as i64))
    }

    fn query_file_ids_uncached(params: &QueryParams) -> Result<Vec<i64>, String> {
        let (joins, where_clause, sql_params) = Self::build_search_query_parts(params);
        let mut query = format!(
            "SELECT a.id
             FROM afiles a
             LEFT JOIN afolders b ON a.folder_id = b.id
             LEFT JOIN albums c ON b.album_id = c.id
             {joins}{where_clause}"
        );
        if params.has_person_filter() {
            query.push_str(" GROUP BY a.id");
        }
        query.push_str(&format!(" ORDER BY {}", Self::build_order_clause(params)));

        let final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        let conn = open_conn()?;
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(&final_params[..], |row| row.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;

        let mut ids = Vec::new();
        for id in rows {
            ids.push(id.map_err(|e| e.to_string())?);
        }
        Ok(ids)
    }

    pub fn get_query_file_ids(params: &QueryParams) -> Result<Vec<i64>, String> {
        if let Ok((cache_key, gen_counter)) = make_query_cache_key(params) {
            if let Some(ids) = lru_get(query_id_cache(), &cache_key) {
                return Ok((*ids).clone());
            }
            let ids = Arc::new(Self::query_file_ids_uncached(params)?);
            if gen_counter.load(Ordering::Acquire) == cache_key.generation {
                lru_put(query_id_cache(), cache_key, ids.clone());
            }
            return Ok((*ids).clone());
        }
        Self::query_file_ids_uncached(params)
    }

    fn build_order_clause_values(sort_type: i64, sort_order: i64, random_seed: i64) -> String {
        let dir = if sort_order == 1 { "DESC" } else { "ASC" };
        match sort_type {
            0 => format!("a.taken_date {}, a.id {}", dir, dir),
            1 => format!("a.created_at {}, a.id {}", dir, dir),
            2 => format!("a.modified_at {}, a.id {}", dir, dir),
            3 => format!("a.name_pinyin {}, a.id {}", dir, dir),
            4 => format!("{} {}, a.id {}", Self::ITEM_SIZE_SQL, dir, dir),
            5 => format!("a.width {}, a.height {}, a.id {}", dir, dir, dir),
            6 => format!("a.duration {}, a.id {}", dir, dir),
            // A seed makes random order stable for every request in one virtualized
            // result set, while a new query can supply a different order.
            7 => {
                // SQLite has no XOR operator. `(x | y) - (x & y)` is XOR for
                // non-negative values, so the seed changes the full ordering
                // instead of merely rotating it.
                let id_hash = "((a.id * 1103515245 + 12345) & 2147483647)";
                let seed = random_seed.rem_euclid(2_147_483_647);
                format!("((({id_hash} | {seed}) - ({id_hash} & {seed}))), a.id")
            }
            8 => format!("a.id {}", dir), // added order
            9 => "a.id ASC".to_string(), // internal: stable append order during scanning
            _ => format!("a.taken_date {}, a.id {}", dir, dir),
        }
    }

    fn build_order_clause(params: &QueryParams) -> String {
        Self::build_order_clause_values(params.sort_type, params.sort_order, params.random_seed)
    }

    fn smart_rule_string(value: &JsonValue) -> Option<String> {
        value
            .as_str()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    }

    fn smart_rule_i64(value: &JsonValue) -> Option<i64> {
        if let Some(value) = value.as_i64() {
            return Some(value);
        }
        value.as_str().and_then(|v| v.trim().parse::<i64>().ok())
    }

    fn smart_rule_bool(value: &JsonValue) -> Option<bool> {
        if let Some(value) = value.as_bool() {
            return Some(value);
        }
        match value.as_str()?.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" => Some(true),
            "false" | "no" | "0" => Some(false),
            _ => None,
        }
    }

    fn smart_rule_array(value: &JsonValue) -> Vec<JsonValue> {
        value
            .as_array()
            .cloned()
            .unwrap_or_else(|| vec![value.clone()])
    }

    fn smart_rule_string_array(value: &JsonValue) -> Vec<String> {
        Self::smart_rule_array(value)
            .iter()
            .filter_map(Self::smart_rule_string)
            .collect()
    }

    fn build_smart_extension_condition(
        value: &JsonValue,
        sql_params: &mut Vec<Box<dyn ToSql>>,
    ) -> Result<String, String> {
        let values = Self::smart_rule_string_array(value);
        if values.is_empty() {
            return Err("Extension value required".to_string());
        }
        let mut parts = Vec::new();
        for ext in values {
            let ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
            if ext.is_empty() {
                continue;
            }
            parts.push("LOWER(a.name) LIKE ?".to_string());
            sql_params.push(Box::new(format!("%.{}", ext)));
        }
        if parts.is_empty() {
            return Err("Extension value required".to_string());
        }
        Ok(format!("({})", parts.join(" OR ")))
    }

    fn build_smart_name_condition(
        column: &str,
        operator: &str,
        value: &JsonValue,
        sql_params: &mut Vec<Box<dyn ToSql>>,
    ) -> Result<String, String> {
        // An empty string is a complete rule: contains matches everything,
        // not_contains matches nothing. Only null or non-string values are errors.
        if value.as_str().map(str::trim).is_some_and(str::is_empty) {
            return Ok(match operator {
                "contains" | "has" => "1 = 1".to_string(),
                "not_contains" | "not_has" => "1 = 0".to_string(),
                _ => return Err(format!("Unsupported name operator: {}", operator)),
            });
        }
        let name =
            Self::smart_rule_string(value).ok_or_else(|| "Name value required".to_string())?;
        let name = name.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        match operator {
            "contains" | "has" => {
                sql_params.push(Box::new(format!("%{}%", name)));
                Ok(format!("{} LIKE ? ESCAPE '\\' COLLATE NOCASE", column))
            }
            "not_contains" | "not_has" => {
                sql_params.push(Box::new(format!("%{}%", name)));
                Ok(format!("{} NOT LIKE ? ESCAPE '\\' COLLATE NOCASE", column))
            }
            _ => Err(format!("Unsupported name operator: {}", operator)),
        }
    }

    fn smart_rule_date_column(field: &str) -> Result<&'static str, String> {
        match field {
            "date_taken" => Ok("a.taken_date"),
            "date_created" => Ok("a.created_at"),
            "date_modified" => Ok("a.modified_at"),
            _ => Err(format!("Unsupported date field: {}", field)),
        }
    }

    fn smart_rule_date_value(value: &JsonValue, key: &str) -> Option<i64> {
        value.get(key).and_then(Self::smart_rule_i64)
            .filter(|timestamp| chrono::Local.timestamp_opt(*timestamp, 0).single().is_some())
    }

    fn smart_rule_day_range(timestamp: i64) -> Result<(i64, i64), String> {
        let date = chrono::Local.timestamp_opt(timestamp, 0).single()
            .ok_or_else(|| "Invalid date value".to_string())?.date_naive();
        let next = date.succ_opt().ok_or_else(|| "Date out of range".to_string())?;
        let midnight = |date: chrono::NaiveDate| {
            chrono::Local.from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap())
                .earliest().map(|dt| dt.timestamp()).ok_or_else(|| "Invalid local date".to_string())
        };
        Ok((midnight(date)?, midnight(next)?))
    }

    fn smart_rule_relative_date_cutoff(value: &JsonValue) -> Result<i64, String> {
        let amount = value
            .get("amount")
            .and_then(Self::smart_rule_i64)
            .filter(|v| *v > 0)
            .ok_or_else(|| "Relative date amount required".to_string())?;
        let unit = value
            .get("unit")
            .and_then(JsonValue::as_str)
            .unwrap_or("day");
        let days_per_unit = match unit {
            "day" | "days" => 1,
            "month" | "months" => 30,
            "year" | "years" => 365,
            _ => return Err(format!("Unsupported relative date unit: {}", unit)),
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs() as i64;
        amount.checked_mul(days_per_unit).and_then(|days| days.checked_mul(86_400))
            .and_then(|seconds| now.checked_sub(seconds))
            .ok_or_else(|| "Relative date amount too large".to_string())
    }

    fn smart_rule_date_period_range(value: &JsonValue) -> Result<(i64, i64), String> {
        let period = value
            .as_str()
            .ok_or_else(|| "Date period value required".to_string())?;
        let today = chrono::Local::now().date_naive();
        let start_date = match period {
            "this_week" => {
                today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64)
            }
            "this_month" => chrono::NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
                .ok_or_else(|| "Invalid month date".to_string())?,
            "this_year" => chrono::NaiveDate::from_ymd_opt(today.year(), 1, 1)
                .ok_or_else(|| "Invalid year date".to_string())?,
            _ => return Err(format!("Unsupported date period: {}", period)),
        };
        let end_date = today + chrono::Duration::days(1);
        let start = chrono::Local
            .from_local_datetime(
                &start_date
                    .and_hms_opt(0, 0, 0)
                    .ok_or_else(|| "Invalid date period start".to_string())?,
            )
            .earliest()
            .ok_or_else(|| "Invalid local date period start".to_string())?
            .timestamp();
        let end = chrono::Local
            .from_local_datetime(
                &end_date
                    .and_hms_opt(0, 0, 0)
                    .ok_or_else(|| "Invalid date period end".to_string())?,
            )
            .earliest()
            .ok_or_else(|| "Invalid local date period end".to_string())?
            .timestamp();
        Ok((start, end))
    }

    fn build_smart_orientation_condition(value: &JsonValue) -> Result<String, String> {
        let orientation = Self::smart_rule_string(value)
            .ok_or_else(|| "Orientation value required".to_string())?;
        match orientation.as_str() {
            "landscape" => Ok("(a.width > 0 AND a.height > 0 AND a.width > a.height)".to_string()),
            "portrait" => Ok("(a.width > 0 AND a.height > 0 AND a.height > a.width)".to_string()),
            "square" => Ok("(a.width > 0 AND a.height > 0 AND a.width = a.height)".to_string()),
            _ => Err(format!("Unsupported orientation value: {}", orientation)),
        }
    }

    fn push_numeric_rule(
        conditions: &mut Vec<String>,
        sql_params: &mut Vec<Box<dyn ToSql>>,
        column: &str,
        operator: &str,
        value: &JsonValue,
    ) -> Result<(), String> {
        match operator {
            "eq" | "is" => {
                let Some(v) = Self::smart_rule_i64(value) else {
                    return Err("Numeric value required".to_string());
                };
                conditions.push(format!("{} = ?", column));
                sql_params.push(Box::new(v));
            }
            "neq" | "is_not" => {
                let Some(v) = Self::smart_rule_i64(value) else {
                    return Err("Numeric value required".to_string());
                };
                conditions.push(format!("{} != ?", column));
                sql_params.push(Box::new(v));
            }
            "gt" => {
                let Some(v) = Self::smart_rule_i64(value) else {
                    return Err("Numeric value required".to_string());
                };
                conditions.push(format!("{} > ?", column));
                sql_params.push(Box::new(v));
            }
            "gte" => {
                let Some(v) = Self::smart_rule_i64(value) else {
                    return Err("Numeric value required".to_string());
                };
                conditions.push(format!("{} >= ?", column));
                sql_params.push(Box::new(v));
            }
            "lt" => {
                let Some(v) = Self::smart_rule_i64(value) else {
                    return Err("Numeric value required".to_string());
                };
                conditions.push(format!("{} < ?", column));
                sql_params.push(Box::new(v));
            }
            "lte" => {
                let Some(v) = Self::smart_rule_i64(value) else {
                    return Err("Numeric value required".to_string());
                };
                conditions.push(format!("{} <= ?", column));
                sql_params.push(Box::new(v));
            }
            "between" => {
                let start = value
                    .get("min")
                    .or_else(|| value.get("start"))
                    .and_then(Self::smart_rule_i64)
                    .ok_or_else(|| "Range start value required".to_string())?;
                let end = value
                    .get("max")
                    .or_else(|| value.get("end"))
                    .and_then(Self::smart_rule_i64)
                    .ok_or_else(|| "Range end value required".to_string())?;
                conditions.push(format!("{} BETWEEN ? AND ?", column));
                sql_params.push(Box::new(start));
                sql_params.push(Box::new(end));
            }
            "empty" => conditions.push(format!("({} IS NULL OR {} = 0)", column, column)),
            "not_empty" => conditions.push(format!("({} IS NOT NULL AND {} > 0)", column, column)),
            _ => return Err(format!("Unsupported numeric operator: {}", operator)),
        }
        Ok(())
    }

    fn build_smart_rule_condition(
        rule: &SmartRule,
        _joins: &mut Vec<String>,
        _needs_group: &mut bool,
        sql_params: &mut Vec<Box<dyn ToSql>>,
    ) -> Result<String, String> {
        let field = rule.field.as_str();
        let operator = rule.operator.as_str();
        let value = &rule.value;

        if matches!(field, "rating" | "culling" | "width" | "height" | "duration" | "size")
            && !matches!(operator, "empty" | "not_empty") {
            let number = |value: &JsonValue| -> Result<i64, String> {
                Self::smart_rule_i64(value)
                    .filter(|v| *v >= 0 && (field != "rating" || *v <= 5) && (field != "culling" || *v <= 2))
                    .ok_or_else(|| format!("Invalid {} value", field))
            };
            if operator == "between" {
                let start = number(value.get("min").or_else(|| value.get("start")).unwrap_or(&JsonValue::Null))?;
                let end = number(value.get("max").or_else(|| value.get("end")).unwrap_or(&JsonValue::Null))?;
                if start > end { return Err("Range start must not exceed end".to_string()); }
            } else {
                number(value)?;
            }
        }

        match field {
            "folder_name" => Self::build_smart_name_condition("b.name", operator, value, sql_params),
            "name" => Self::build_smart_name_condition("a.name", operator, value, sql_params),
            "file_type" => {
                let mask = Self::smart_rule_i64(value)
                    .ok_or_else(|| "File type value required".to_string())?;
                let condition =
                    Self::build_file_type_condition(mask).unwrap_or_else(|| "1 = 1".to_string());
                Ok(if matches!(operator, "is_not" | "neq" | "not_in") {
                    format!("NOT {}", condition)
                } else {
                    condition
                })
            }
            "media_subtype" => {
                let subtype = Self::smart_rule_string(value)
                    .ok_or_else(|| "Media subtype value required".to_string())?;
                // "motion_photo" is the unified "dynamic photo" bucket that
                // covers both Apple Live Photos and Android Motion Photos;
                // "live_photo" maps to the same condition for backward
                // compatibility with previously saved rules.
                let (positive, negative) = match subtype.as_str() {
                    "live_photo" | "motion_photo" => (
                        "a.media_subtype IN ('live_photo', 'motion_photo')",
                        "(a.media_subtype IS NULL OR a.media_subtype NOT IN ('live_photo', 'motion_photo'))",
                    ),
                    "raw_jpeg_pair" => (
                        "a.media_subtype = 'raw_jpeg_pair'",
                        "(a.media_subtype IS NULL OR a.media_subtype != 'raw_jpeg_pair')",
                    ),
                    other => return Err(format!("Unsupported media subtype: {}", other)),
                };
                if matches!(operator, "is_not" | "neq" | "not_in") {
                    Ok(negative.to_string())
                } else if matches!(operator, "is" | "eq" | "in") {
                    Ok(positive.to_string())
                } else {
                    Err(format!("Unsupported media subtype operator: {}", operator))
                }
            }
            "extension" => {
                let condition = Self::build_smart_extension_condition(value, sql_params)?;
                Ok(if matches!(operator, "is_not" | "not_in" | "neq") {
                    format!("NOT {}", condition)
                } else {
                    condition
                })
            }
            "favorite" => {
                let desired = Self::smart_rule_bool(value).unwrap_or(true);
                let is_positive = matches!(operator, "is" | "eq");
                let value = if is_positive { desired } else { !desired };
                Ok(if value {
                    "a.is_favorite = 1".to_string()
                } else {
                    "(a.is_favorite = 0 OR a.is_favorite IS NULL)".to_string()
                })
            }
            "rating" => {
                let mut conditions = Vec::new();
                Self::push_numeric_rule(&mut conditions, sql_params, "COALESCE(a.rating, 0)", operator, value)?;
                Ok(conditions.pop().unwrap_or_else(|| "1 = 1".to_string()))
            }
            "culling" => {
                let mut conditions = Vec::new();
                Self::push_numeric_rule(
                    &mut conditions,
                    sql_params,
                    "COALESCE(a.culling_flag, 0)",
                    operator,
                    value,
                )?;
                Ok(conditions.pop().unwrap_or_else(|| "1 = 1".to_string()))
            }
            "date_taken" | "date_created" | "date_modified" => {
                let date_col = Self::smart_rule_date_column(field)?;
                match operator {
                    "is" | "eq" => {
                        let (start, end) = Self::smart_rule_date_period_range(value)?;
                        sql_params.push(Box::new(start));
                        sql_params.push(Box::new(end));
                        Ok(format!("{} >= ? AND {} < ?", date_col, date_col))
                    }
                    "before" | "lt" => {
                        let v = Self::smart_rule_date_value(value, "value")
                            .ok_or_else(|| "Date value required".to_string())?;
                        sql_params.push(Box::new(v));
                        Ok(format!("{} < ?", date_col))
                    }
                    "on" => {
                        let v = Self::smart_rule_date_value(value, "value")
                            .ok_or_else(|| "Date value required".to_string())?;
                        let (start, end) = Self::smart_rule_day_range(v)?;
                        sql_params.push(Box::new(start));
                        sql_params.push(Box::new(end));
                        Ok(format!("({} >= ? AND {} < ?)", date_col, date_col))
                    }
                    "after" | "gt" => {
                        let v = Self::smart_rule_date_value(value, "value")
                            .ok_or_else(|| "Date value required".to_string())?;
                        let (_, end) = Self::smart_rule_day_range(v)?;
                        sql_params.push(Box::new(end));
                        Ok(format!("{} >= ?", date_col))
                    }
                    "between" => {
                        let start = Self::smart_rule_date_value(value, "start")
                            .ok_or_else(|| "Date start value required".to_string())?;
                        let end = Self::smart_rule_date_value(value, "end")
                            .ok_or_else(|| "Date end value required".to_string())?;
                        if start >= end { return Err("Date range start must precede end".to_string()); }
                        sql_params.push(Box::new(start));
                        sql_params.push(Box::new(end));
                        Ok(format!("{} >= ? AND {} < ?", date_col, date_col))
                    }
                    "in_last" => {
                        let cutoff = Self::smart_rule_relative_date_cutoff(value)?;
                        sql_params.push(Box::new(cutoff));
                        Ok(format!("{} >= ?", date_col))
                    }
                    "older_than" => {
                        let cutoff = Self::smart_rule_relative_date_cutoff(value)?;
                        sql_params.push(Box::new(cutoff));
                        Ok(format!("{} < ?", date_col))
                    }
                    _ => Err(format!("Unsupported date operator: {}", operator)),
                }
            }
            "size" => {
                let mut conditions = Vec::new();
                Self::push_numeric_rule(&mut conditions, sql_params, Self::ITEM_SIZE_SQL, operator, value)?;
                Ok(conditions.pop().unwrap_or_else(|| "1 = 1".to_string()))
            }
            "width" => {
                let mut conditions = Vec::new();
                Self::push_numeric_rule(&mut conditions, sql_params, "a.width", operator, value)?;
                Ok(conditions.pop().unwrap_or_else(|| "1 = 1".to_string()))
            }
            "height" => {
                let mut conditions = Vec::new();
                Self::push_numeric_rule(&mut conditions, sql_params, "a.height", operator, value)?;
                Ok(conditions.pop().unwrap_or_else(|| "1 = 1".to_string()))
            }
            "duration" => {
                let mut conditions = Vec::new();
                Self::push_numeric_rule(
                    &mut conditions,
                    sql_params,
                    "a.duration",
                    operator,
                    value,
                )?;
                Ok(conditions.pop().unwrap_or_else(|| "1 = 1".to_string()))
            }
            "has_gps" => {
                let desired = Self::smart_rule_bool(value).unwrap_or(true);
                let is_positive = matches!(operator, "is" | "eq");
                let value = if is_positive { desired } else { !desired };
                Ok(if value {
                    "(a.gps_latitude IS NOT NULL AND a.gps_longitude IS NOT NULL)".to_string()
                } else {
                    "(a.gps_latitude IS NULL OR a.gps_longitude IS NULL)".to_string()
                })
            }
            "orientation" => {
                if operator != "is" && operator != "eq" {
                    return Err(format!("Unsupported orientation operator: {}", operator));
                }
                Self::build_smart_orientation_condition(value)
            }
            "tag" => {
                if operator == "empty" {
                    return Ok(
                        "NOT EXISTS (SELECT 1 FROM afile_tags at2 WHERE at2.file_id = a.id)"
                            .to_string(),
                    );
                }
                if operator == "not_empty" {
                    return Ok(
                        "EXISTS (SELECT 1 FROM afile_tags at2 WHERE at2.file_id = a.id)"
                            .to_string(),
                    );
                }
                let id =
                    Self::smart_rule_i64(value).ok_or_else(|| "Tag id required".to_string())?;
                if matches!(operator, "has" | "is" | "eq") {
                    sql_params.push(Box::new(id));
                    Ok("EXISTS (WITH RECURSIVE descendants(id) AS (SELECT id FROM atags WHERE id=? UNION ALL SELECT t.id FROM atags t JOIN descendants d ON t.parent_id=d.id) SELECT 1 FROM afile_tags ft JOIN descendants d ON d.id=ft.tag_id WHERE ft.file_id=a.id)".to_string())
                } else if matches!(operator, "not_has" | "is_not" | "neq") {
                    sql_params.push(Box::new(id));
                    Ok("NOT EXISTS (WITH RECURSIVE descendants(id) AS (SELECT id FROM atags WHERE id=? UNION ALL SELECT t.id FROM atags t JOIN descendants d ON t.parent_id=d.id) SELECT 1 FROM afile_tags ft JOIN descendants d ON d.id=ft.tag_id WHERE ft.file_id=a.id)".to_string())
                } else {
                    Err(format!("Unsupported tag operator: {}", operator))
                }
            }
            "person" => {
                if operator == "empty" {
                    return Ok("NOT EXISTS (SELECT 1 FROM faces f2 WHERE f2.file_id = a.id AND f2.person_id IS NOT NULL AND f2.is_ignored = 0)".to_string());
                }
                if operator == "not_empty" {
                    return Ok("EXISTS (SELECT 1 FROM faces f2 WHERE f2.file_id = a.id AND f2.person_id IS NOT NULL AND f2.is_ignored = 0)".to_string());
                }
                let id =
                    Self::smart_rule_i64(value).ok_or_else(|| "Person id required".to_string())?;
                if matches!(operator, "has" | "is" | "eq") {
                    sql_params.push(Box::new(id));
                    Ok("EXISTS (SELECT 1 FROM faces f2 WHERE f2.file_id = a.id AND f2.person_id = ? AND f2.is_ignored = 0)".to_string())
                } else if matches!(operator, "not_has" | "is_not" | "neq") {
                    sql_params.push(Box::new(id));
                    Ok("NOT EXISTS (SELECT 1 FROM faces f2 WHERE f2.file_id = a.id AND f2.person_id = ? AND f2.is_ignored = 0)".to_string())
                } else {
                    Err(format!("Unsupported person operator: {}", operator))
                }
            }
            "person_group" => {
                if operator == "empty" {
                    return Ok("NOT EXISTS (SELECT 1 FROM faces f2 JOIN person_group_members pgm ON pgm.person_id = f2.person_id WHERE f2.file_id = a.id AND f2.is_ignored = 0)".to_string());
                }
                if operator == "not_empty" {
                    return Ok("EXISTS (SELECT 1 FROM faces f2 JOIN person_group_members pgm ON pgm.person_id = f2.person_id WHERE f2.file_id = a.id AND f2.is_ignored = 0)".to_string());
                }
                let id = Self::smart_rule_i64(value)
                    .ok_or_else(|| "Person group id required".to_string())?;
                if matches!(operator, "has" | "is" | "eq") {
                    sql_params.push(Box::new(id));
                    Ok("EXISTS (SELECT 1 FROM faces f2 JOIN person_group_members pgm ON pgm.person_id = f2.person_id WHERE f2.file_id = a.id AND pgm.group_id = ? AND f2.is_ignored = 0)".to_string())
                } else if matches!(operator, "not_has" | "is_not" | "neq") {
                    sql_params.push(Box::new(id));
                    Ok("NOT EXISTS (SELECT 1 FROM faces f2 JOIN person_group_members pgm ON pgm.person_id = f2.person_id WHERE f2.file_id = a.id AND pgm.group_id = ? AND f2.is_ignored = 0)".to_string())
                } else {
                    Err(format!("Unsupported person group operator: {}", operator))
                }
            }
            "album" => {
                let id = Self::smart_rule_i64(value)
                    .ok_or_else(|| "Album id required".to_string())?;
                sql_params.push(Box::new(id));
                if matches!(operator, "is" | "eq") {
                    Ok("b.album_id = ?".to_string())
                } else if matches!(operator, "is_not" | "neq") {
                    Ok("b.album_id != ?".to_string())
                } else {
                    Err(format!("Unsupported album operator: {}", operator))
                }
            }
            "collection" => {
                if matches!(operator, "empty" | "not_empty") {
                    let condition = "EXISTS (SELECT 1 FROM acollections_files cf WHERE cf.file_id = a.id)";
                    return Ok(if operator == "empty" {
                        format!("NOT ({})", condition)
                    } else {
                        condition.to_string()
                    });
                }
                let id = Self::smart_rule_i64(value)
                    .ok_or_else(|| "Collection id required".to_string())?;
                sql_params.push(Box::new(id));
                let condition = "EXISTS (SELECT 1 FROM acollections_files cf WHERE cf.file_id = a.id AND cf.collection_id = ?)";
                if matches!(operator, "is" | "eq") {
                    Ok(condition.to_string())
                } else if matches!(operator, "is_not" | "neq") {
                    Ok(format!("NOT ({})", condition))
                } else {
                    Err(format!("Unsupported collection operator: {}", operator))
                }
            }
            "camera" | "lens" | "location" => {
                if matches!(operator, "empty" | "not_empty") {
                    let columns: &[&str] = match field {
                        "camera" => &["a.e_make", "a.e_model"],
                        "lens" => &["a.e_lens_make", "a.e_lens_model"],
                        _ => &["a.geo_cc", "a.geo_admin1", "a.geo_name"],
                    };
                    let condition = columns.iter()
                        .map(|column| format!("TRIM(COALESCE({}, '')) != ''", column))
                        .collect::<Vec<_>>().join(" OR ");
                    return Ok(if operator == "empty" {
                        format!("NOT ({})", condition)
                    } else {
                        format!("({})", condition)
                    });
                }
                let id = Self::smart_rule_string(value)
                    .ok_or_else(|| format!("{} id required", field))?;
                let parts: Vec<&str> = id.split("||").collect();
                let mut conditions = Vec::new();
                match field {
                    "camera" => {
                        if let Some(make) = parts.get(0).filter(|v| !v.is_empty()) {
                            conditions.push("UPPER(a.e_make) = UPPER(?)".to_string());
                            sql_params.push(Box::new((*make).to_string()));
                        }
                        if let Some(model) = parts.get(1).filter(|v| !v.is_empty()) {
                            conditions.push("a.e_model = ?".to_string());
                            sql_params.push(Box::new((*model).to_string()));
                        }
                    }
                    "lens" => {
                        if let Some(make) = parts.get(0).filter(|v| !v.is_empty()) {
                            conditions.push("UPPER(a.e_lens_make) = UPPER(?)".to_string());
                            sql_params.push(Box::new((*make).to_string()));
                        }
                        if let Some(model) = parts.get(1).filter(|v| !v.is_empty()) {
                            conditions.push("a.e_lens_model = ?".to_string());
                            sql_params.push(Box::new((*model).to_string()));
                        }
                    }
                    "location" => {
                        if let Some(cc) = parts.get(0).filter(|v| !v.is_empty()) {
                            conditions.push("a.geo_cc = ?".to_string());
                            sql_params.push(Box::new((*cc).to_string()));
                        }
                        if let Some(admin1) = parts.get(1).filter(|v| !v.is_empty()) {
                            conditions.push("a.geo_admin1 = ?".to_string());
                            sql_params.push(Box::new((*admin1).to_string()));
                        }
                        if let Some(name) = parts.get(2).filter(|v| !v.is_empty()) {
                            conditions.push("a.geo_name = ?".to_string());
                            sql_params.push(Box::new((*name).to_string()));
                        }
                    }
                    _ => {}
                }
                if conditions.is_empty() {
                    return Err(format!("{} id required", field));
                }
                let condition = format!("({})", conditions.join(" AND "));
                Ok(if matches!(operator, "not_has" | "is_not" | "neq") {
                    format!("NOT COALESCE({}, 0)", condition)
                } else {
                    condition
                })
            }
            _ => Err(format!("Unsupported smart rule field: {}", field)),
        }
    }

    fn build_smart_query_parts(
        params: &SmartQueryParams,
    ) -> Result<(String, String, Vec<Box<dyn ToSql>>, bool), String> {
        if params.rules.is_empty() {
            return Err("Smart query requires at least one rule".to_string());
        }

        let mut joins = Vec::new();
        let mut conditions = Vec::new();
        let mut sql_params: Vec<Box<dyn ToSql>> = Vec::new();
        let mut needs_group = false;

        for rule in &params.rules {
            conditions.push(Self::build_smart_rule_condition(
                rule,
                &mut joins,
                &mut needs_group,
                &mut sql_params,
            )?);
        }

        if let Some(condition) = Self::build_browser_file_type_condition(params.file_type) {
            conditions.push(condition);
        }
        Self::append_browser_filters(&params.browser_filters, &mut conditions);
        if params.favorites_only {
            conditions.push("a.is_favorite = 1".to_string());
        }
        Self::append_album_filter(&mut conditions);

        conditions.push(Self::search_exclusion_condition("b"));
        conditions.push(Self::live_photo_companion_exclusion_condition().to_string());

        if let (Some(min_lat), Some(max_lat), Some(min_lon), Some(max_lon)) = (
            params.gps_min_lat,
            params.gps_max_lat,
            params.gps_min_lon,
            params.gps_max_lon,
        ) {
            conditions.push("a.gps_latitude BETWEEN ? AND ?".to_string());
            sql_params.push(Box::new(min_lat));
            sql_params.push(Box::new(max_lat));

            if min_lon <= max_lon {
                conditions.push("a.gps_longitude BETWEEN ? AND ?".to_string());
                sql_params.push(Box::new(min_lon));
                sql_params.push(Box::new(max_lon));
            } else {
                conditions.push("(a.gps_longitude >= ? OR a.gps_longitude <= ?)".to_string());
                sql_params.push(Box::new(min_lon));
                sql_params.push(Box::new(max_lon));
            }
        }

        let joiner = if params.r#match == "any" {
            " OR "
        } else {
            " AND "
        };
        let rule_count = params.rules.len();
        let where_clause = if conditions.is_empty() {
            String::new()
        } else if rule_count > 0 {
            let (rule_conditions, trailing_conditions) = conditions.split_at(rule_count);
            let mut grouped = vec![format!("({})", rule_conditions.join(joiner))];
            grouped.extend(trailing_conditions.iter().cloned());
            format!(" WHERE {}", grouped.join(" AND "))
        } else {
            format!(" WHERE {}", conditions.join(" AND "))
        };

        let joins_clause = if joins.is_empty() {
            String::new()
        } else {
            format!(" {}", joins.join(" "))
        };

        Ok((joins_clause, where_clause, sql_params, needs_group))
    }

    pub fn get_smart_query_count_and_sum(params: &SmartQueryParams) -> Result<(i64, i64), String> {
        let (joins, where_clause, sql_params, needs_group) = Self::build_smart_query_parts(params)?;
        let sql = if needs_group {
            format!(
                "SELECT COUNT(*), SUM(size) FROM (SELECT a.id, {item_size} AS size FROM afiles a
                LEFT JOIN afolders b ON a.folder_id = b.id
                LEFT JOIN albums c ON b.album_id = c.id
                {}{} GROUP BY a.id)",
                joins, where_clause,
                item_size = Self::ITEM_SIZE_SQL
            )
        } else {
            format!("{}{}{}", Self::build_count_query(), joins, where_clause)
        };
        let final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        Self::query_count_and_sum(&sql, &final_params)
    }

    pub fn get_smart_query_files(
        params: &SmartQueryParams,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<Self>, String> {
        let (joins, where_clause, sql_params, needs_group) = Self::build_smart_query_parts(params)?;
        let mut query = Self::build_base_query();
        query.push_str(&joins);
        query.push_str(&where_clause);
        if needs_group {
            query.push_str(" GROUP BY a.id");
        }
        query.push_str(&format!(
            " ORDER BY {}",
            Self::build_order_clause_values(params.sort_type, params.sort_order, params.random_seed)
        ));
        query.push_str(" LIMIT ? OFFSET ?");

        let mut final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        final_params.push(&limit);
        final_params.push(&offset);
        Self::query_files(&query, &final_params)
    }

    fn query_smart_groups(params: &SmartQueryParams) -> Result<Vec<QueryGroup>, String> {
        let Some((group_id_expr, sort_expr)) =
            Self::group_key_and_sort_expr(params.group_by, params.calendar_sort)
        else {
            return Ok(Vec::new());
        };
        let (joins, where_clause, sql_params, _needs_group) =
            Self::build_smart_query_parts(params)?;
        let sql = format!(
            "SELECT group_id, group_id AS label, COUNT(*), COALESCE(SUM(size), 0)
             FROM (
                SELECT DISTINCT a.id, {item_size} AS size, {group_id_expr} AS group_id, {sort_expr} AS group_sort
                FROM afiles a
                LEFT JOIN afolders b ON a.folder_id = b.id
                LEFT JOIN albums c ON b.album_id = c.id
                {joins}{where_clause}
             )
             GROUP BY group_id
             ORDER BY {}",
            Self::smart_group_order_clause(params),
            item_size = Self::ITEM_SIZE_SQL
        );
        let final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        let conn = open_conn()?;
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(&final_params[..], |row| {
                Ok(QueryGroup {
                    id: row.get(0)?,
                    label: row.get(1)?,
                    count: row.get(2)?,
                    size: row.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut groups = Vec::new();
        for group in rows {
            groups.push(group.map_err(|e| e.to_string())?);
        }
        Ok(groups)
    }

    fn get_smart_query_files_in_group(
        params: &SmartQueryParams,
        group_id: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<Self>, String> {
        if limit <= 0 {
            return Ok(Vec::new());
        }
        let Some((group_id_expr, _)) =
            Self::group_key_and_sort_expr(params.group_by, params.calendar_sort)
        else {
            return Ok(Vec::new());
        };
        let (joins, where_clause, mut sql_params, _needs_group) =
            Self::build_smart_query_parts(params)?;

        let mut query = Self::build_base_query();
        query.push_str(&joins);
        query.push_str(&where_clause);
        if where_clause.is_empty() {
            query.push_str(&format!(" WHERE {} = ?", group_id_expr));
        } else {
            query.push_str(&format!(" AND {} = ?", group_id_expr));
        }
        sql_params.push(Box::new(group_id.to_string()));

        query.push_str(" GROUP BY a.id");
        query.push_str(&format!(
            " ORDER BY {}",
            Self::build_order_clause_values(params.sort_type, params.sort_order, params.random_seed)
        ));
        query.push_str(" LIMIT ? OFFSET ?");

        let mut final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        final_params.push(&limit);
        final_params.push(&offset);
        Self::query_files(&query, &final_params)
    }

    pub fn get_smart_grouped_query_rows(
        params: &SmartQueryParams,
        offset: i64,
        limit: i64,
    ) -> Result<GroupedQueryResult, String> {
        let groups = Self::query_smart_groups(params)?;
        Self::build_grouped_query_result(
            groups,
            offset,
            limit,
            |group, group_file_offset, group_file_limit| {
                Self::get_smart_query_files_in_group(
                    params,
                    &group.id,
                    group_file_offset,
                    group_file_limit,
                )
            },
        )
    }

    pub fn get_smart_group_file_ids(
        params: &SmartQueryParams,
        group_id: &str,
    ) -> Result<Vec<i64>, String> {
        let Some((group_id_expr, _)) =
            Self::group_key_and_sort_expr(params.group_by, params.calendar_sort)
        else {
            return Ok(Vec::new());
        };
        let (joins, where_clause, mut sql_params, _needs_group) =
            Self::build_smart_query_parts(params)?;
        let mut query = format!(
            "SELECT a.id
             FROM afiles a
             LEFT JOIN afolders b ON a.folder_id = b.id
             LEFT JOIN albums c ON b.album_id = c.id
             {joins}{where_clause}"
        );
        if where_clause.is_empty() {
            query.push_str(&format!(" WHERE {} = ?", group_id_expr));
        } else {
            query.push_str(&format!(" AND {} = ?", group_id_expr));
        }
        sql_params.push(Box::new(group_id.to_string()));
        query.push_str(" GROUP BY a.id");
        query.push_str(&format!(
            " ORDER BY {}",
            Self::build_order_clause_values(params.sort_type, params.sort_order, params.random_seed)
        ));

        let final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        let conn = open_conn()?;
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(&final_params[..], |row| row.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;

        let mut ids = Vec::new();
        for id in rows {
            ids.push(id.map_err(|e| e.to_string())?);
        }
        Ok(ids)
    }

    pub fn get_smart_query_file_ids(params: &SmartQueryParams) -> Result<Vec<i64>, String> {
        let (joins, where_clause, sql_params, needs_group) = Self::build_smart_query_parts(params)?;
        let mut query = format!(
            "SELECT a.id
             FROM afiles a
             LEFT JOIN afolders b ON a.folder_id = b.id
             LEFT JOIN albums c ON b.album_id = c.id
             {joins}{where_clause}"
        );
        if needs_group {
            query.push_str(" GROUP BY a.id");
        }
        query.push_str(&format!(
            " ORDER BY {}",
            Self::build_order_clause_values(params.sort_type, params.sort_order, params.random_seed)
        ));

        let final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        let conn = open_conn()?;
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(&final_params[..], |row| row.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;

        let mut ids = Vec::new();
        for id in rows {
            ids.push(id.map_err(|e| e.to_string())?);
        }
        Ok(ids)
    }

    pub fn get_smart_query_file_position(
        params: &SmartQueryParams,
        file_id: i64,
    ) -> Result<Option<i64>, String> {
        if file_id <= 0 {
            return Ok(None);
        }
        let (joins, where_clause, sql_params, needs_group) = Self::build_smart_query_parts(params)?;
        let query = format!(
            "WITH ranked_files AS (
                SELECT
                    a.id,
                    ROW_NUMBER() OVER (ORDER BY {}) - 1 AS position
                FROM afiles a
                LEFT JOIN afolders b ON a.folder_id = b.id
                LEFT JOIN albums c ON b.album_id = c.id
                {}
                {}
                {}
            )
            SELECT position FROM ranked_files WHERE id = ?",
            Self::build_order_clause_values(params.sort_type, params.sort_order, params.random_seed),
            joins,
            where_clause,
            if needs_group { " GROUP BY a.id" } else { "" }
        );

        let conn = open_conn()?;
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let mut final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        final_params.push(&file_id);

        stmt.query_row(final_params.as_slice(), |row| row.get(0))
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn get_smart_query_time_line(params: &SmartQueryParams) -> Result<Vec<ATimeLine>, String> {
        if params.sort_type > 2 {
            return Ok(Vec::new());
        }

        let (joins, where_clause, sql_params, needs_group) = Self::build_smart_query_parts(params)?;
        let (date_field, year_extract, month_extract, date_extract) = match params.sort_type {
            0 => (
                "a.taken_date",
                "CAST(strftime('%Y', a.taken_date, 'unixepoch', 'localtime') AS INTEGER)",
                "CAST(strftime('%m', a.taken_date, 'unixepoch', 'localtime') AS INTEGER)",
                "CAST(strftime('%d', a.taken_date, 'unixepoch', 'localtime') AS INTEGER)",
            ),
            1 => (
                "a.created_at",
                "CAST(strftime('%Y', a.created_at, 'unixepoch', 'localtime') AS INTEGER)",
                "CAST(strftime('%m', a.created_at, 'unixepoch', 'localtime') AS INTEGER)",
                "CAST(strftime('%d', a.created_at, 'unixepoch', 'localtime') AS INTEGER)",
            ),
            2 => (
                "a.modified_at",
                "CAST(strftime('%Y', a.modified_at, 'unixepoch', 'localtime') AS INTEGER)",
                "CAST(strftime('%m', a.modified_at, 'unixepoch', 'localtime') AS INTEGER)",
                "CAST(strftime('%d', a.modified_at, 'unixepoch', 'localtime') AS INTEGER)",
            ),
            _ => unreachable!(),
        };
        let order_clause = if params.sort_order == 0 {
            "ASC"
        } else {
            "DESC"
        };
        let query = format!(
            "WITH ranked_files AS (
                SELECT
                    ROW_NUMBER() OVER (ORDER BY {} {}) - 1 AS position,
                    {} AS year,
                    {} AS month,
                    {} AS date
                FROM afiles a
                LEFT JOIN afolders b ON a.folder_id = b.id
                {}
                {}
                {}
            )
            SELECT year, month, date, MIN(position) as position
            FROM ranked_files
            WHERE year IS NOT NULL
            GROUP BY year, month, date
            ORDER BY position ASC",
            date_field,
            order_clause,
            year_extract,
            month_extract,
            date_extract,
            joins,
            where_clause,
            if needs_group { " GROUP BY a.id" } else { "" }
        );

        let conn = open_conn()?;
        let final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let timelines = stmt
            .query_map(final_params.as_slice(), |row| {
                Ok(ATimeLine {
                    year: row.get(0)?,
                    month: row.get(1)?,
                    date: row.get(2)?,
                    position: row.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(timelines)
    }

    pub fn get_query_file_position(
        params: &QueryParams,
        file_id: i64,
    ) -> Result<Option<i64>, String> {
        if file_id <= 0 {
            return Ok(None);
        }

        let (joins, where_clause, sql_params) = Self::build_search_query_parts(params);
        let mut query = format!(
            "WITH ranked_files AS (
                SELECT
                    a.id,
                    ROW_NUMBER() OVER (ORDER BY {}) - 1 AS position
                FROM afiles a
                LEFT JOIN afolders b ON a.folder_id = b.id
                LEFT JOIN albums c ON b.album_id = c.id
                {}
                {}
                {}
            )
            SELECT position FROM ranked_files WHERE id = ?",
            Self::build_order_clause(params),
            joins,
            where_clause,
            if params.has_person_filter() {
                " GROUP BY a.id"
            } else {
                ""
            }
        );

        // Keep SQL clean when where/group are empty to avoid odd spacing.
        query = query.replace("\n                \n", "\n");

        let conn = open_conn()?;
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let mut final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        final_params.push(&file_id);

        stmt.query_row(final_params.as_slice(), |row| row.get(0))
            .optional()
            .map_err(|e| e.to_string())
    }

    // get query timeline markers
    pub fn get_query_time_line(params: &QueryParams) -> Result<Vec<ATimeLine>, String> {
        // Only process for time-based sorts (0=taken_date, 1=created_at, 2=modified_at)
        if params.sort_type > 2 {
            return Ok(Vec::new());
        }

        let (joins, where_clause, sql_params) = Self::build_search_query_parts(params);

        // Determine date field and extraction logic based on sort_type
        let (date_field, year_extract, month_extract, date_extract) = match params.sort_type {
            0 => (
                "a.taken_date",
                "CAST(strftime('%Y', a.taken_date, 'unixepoch', 'localtime') AS INTEGER)",
                "CAST(strftime('%m', a.taken_date, 'unixepoch', 'localtime') AS INTEGER)",
                "CAST(strftime('%d', a.taken_date, 'unixepoch', 'localtime') AS INTEGER)",
            ),
            1 => (
                "a.created_at",
                "CAST(strftime('%Y', a.created_at, 'unixepoch', 'localtime') AS INTEGER)",
                "CAST(strftime('%m', a.created_at, 'unixepoch', 'localtime') AS INTEGER)",
                "CAST(strftime('%d', a.created_at, 'unixepoch', 'localtime') AS INTEGER)",
            ),
            2 => (
                "a.modified_at",
                "CAST(strftime('%Y', a.modified_at, 'unixepoch', 'localtime') AS INTEGER)",
                "CAST(strftime('%m', a.modified_at, 'unixepoch', 'localtime') AS INTEGER)",
                "CAST(strftime('%d', a.modified_at, 'unixepoch', 'localtime') AS INTEGER)",
            ),
            _ => unreachable!(),
        };

        let order_clause = if params.sort_order == 0 {
            "ASC"
        } else {
            "DESC"
        };

        // Build query with ROW_NUMBER to calculate positions
        let query = format!(
            "WITH ranked_files AS (
                SELECT 
                    ROW_NUMBER() OVER (ORDER BY {} {}) - 1 AS position,
                    {} AS year,
                    {} AS month,
                    {} AS date
                FROM afiles a
                LEFT JOIN afolders b ON a.folder_id = b.id
                {}
                {}
            )
            SELECT year, month, date, MIN(position) as position
            FROM ranked_files
            WHERE year IS NOT NULL
            GROUP BY year, month, date
            ORDER BY position ASC",
            date_field,
            order_clause,
            year_extract,
            month_extract,
            date_extract,
            joins,
            where_clause
        );

        let conn = open_conn()?;
        let final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;

        let timelines = stmt
            .query_map(final_params.as_slice(), |row| {
                Ok(ATimeLine {
                    year: row.get(0)?,
                    month: row.get(1)?,
                    date: row.get(2)?,
                    position: row.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        Ok(timelines)
    }

    // get all files in a folder by folder id (DB only)
    pub fn get_files_by_folder_id(folder_id: i64) -> Result<Vec<Self>, String> {
        let sql = format!(
            "{} WHERE a.folder_id = ?1 ORDER BY a.name ASC",
            Self::build_base_query()
        );
        Self::query_files(&sql, &[&folder_id])
    }

    pub(crate) fn file_stats_in_folder(folder_id: i64) -> Result<HashMap<String, (i64, Option<i64>, i64)>, String> {
        let conn = open_conn()?;
        let mut stmt = conn.prepare("SELECT name, size, modified_at, COALESCE(last_scan_time, 0) FROM afiles WHERE folder_id = ?1")
            .map_err(|error| error.to_string())?;
        let rows = stmt.query_map([folder_id], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?, row.get(3)?))))
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|error| error.to_string())
    }

    /// Recheck only the opened folder; avoid loading full catalog records or
    /// scanning every file in the library during background mtime synchronization.
    pub fn refresh_cloud_state(folder_id: i64, folder_path: &str) -> Result<(bool, bool), String> {
        if !cfg!(any(target_os = "windows", target_os = "macos")) {
            return Ok((false, false));
        }
        let mut conn = open_conn()?;
        Self::refresh_cloud_state_on(&mut conn, folder_id, Path::new(folder_path))
    }

    fn refresh_cloud_state_on(conn: &mut Connection, folder_id: i64, folder_path: &Path) -> Result<(bool, bool), String> {
        let mut changed = Vec::new();
        let mut needs_indexing = false;
        {
            let mut stmt = conn.prepare(
                "SELECT id, name, cloud_only, metadata_pending FROM afiles WHERE folder_id = ?1",
            ).map_err(|e| e.to_string())?;
            let files = stmt.query_map([folder_id], |row| Ok((
                row.get::<_, i64>(0)?, row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?, row.get::<_, bool>(3)?,
            ))).map_err(|e| e.to_string())?;
            for file in files {
                let (id, name, was_cloud_only, pending) = file.map_err(|e| e.to_string())?;
                let Ok(metadata) = fs::metadata(folder_path.join(name)) else { continue };
                let cloud_only = t_utils::is_cloud_only(&metadata);
                needs_indexing |= !cloud_only && (was_cloud_only || pending);
                if cloud_only != was_cloud_only { changed.push((id, cloud_only)); }
            }
        }
        if !changed.is_empty() {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            {
                let mut update = tx.prepare("UPDATE afiles SET cloud_only = ?1 WHERE id = ?2")
                    .map_err(|e| e.to_string())?;
                for (id, cloud_only) in &changed {
                    update.execute(params![cloud_only, id]).map_err(|e| e.to_string())?;
                }
            }
            tx.commit().map_err(|e| e.to_string())?;
        }
        Ok((!changed.is_empty(), needs_indexing))
    }

    // --- AI Logic ---

    /// check ai status
    pub fn check_ai_status(state: &State<t_ai::AiState>) -> String {
        match state.0.try_lock() {
            Ok(engine) if engine.is_loaded() => "AI Models Loaded".into(),
            Ok(_) => "AI Engine Initialized (Models Not Loaded)".into(),
            Err(std::sync::TryLockError::WouldBlock) => "AI Models Loading or Busy".into(),
            Err(error) => format!("AI initialization failed: {}", error),
        }
    }

    /// get query embedding from search text or similar image id
    pub fn get_query_embedding(
        state: &State<t_ai::AiState>,
        params: &ImageSearchParams,
    ) -> Result<Option<Vec<f32>>, String> {
        if !params.search_text.is_empty() {
            let mut engine = state.0.lock().map_err(|e| e.to_string())?;
            Ok(Some(engine.encode_text(&params.search_text)?))
        } else if let Some(file_id) = params.file_id.filter(|&id| id > 0) {
            match Self::get_embedding_by_id(file_id) {
                Ok(emb) => Ok(Some(emb)),
                Err(_) => {
                    Self::generate_embedding(state, file_id)?;
                    Ok(Some(Self::get_embedding_by_id(file_id)?))
                }
            }
        } else {
            Ok(None)
        }
    }

    /// generate embedding for a file
    pub fn generate_embedding(
        state: &State<t_ai::AiState>,
        file_id: i64,
    ) -> Result<String, String> {
        // 1. Fetch file info to get path
        let file_opt = Self::get_file_info(file_id).map_err(|e| e.to_string())?;
        let file = file_opt.ok_or("File not found")?;

        // 2. Check if it's an image
        // file_type: 1 is image, 3 is HEIC
        if file.file_type != Some(1) && file.file_type != Some(3) {
            return Err("File is not an image".to_string());
        }

        let file_path = file.file_path.ok_or("File path not resolved")?;

        // 3. Check if embedding exists
        if let Ok(embeds) = Self::get_embedding_by_id(file_id) {
            if !embeds.is_empty() {
                return Ok("Embedding already exists".to_string());
            }
        }

        // Without a stored thumbnail, encoding reads (and would download) an online-only original.
        let thumb = AThumb::fetch(file_id);
        if !matches!(&thumb, Ok(Some(t)) if t.thumb_data.is_some()) && t_utils::is_cloud_only_path(&file_path) {
            return Err("Skipped: the original is online-only".to_string());
        }

        // 4. Generate embedding
        let mut engine = state.0.lock().map_err(|e| e.to_string())?;

        let encode_original = |engine: &mut t_ai::AiEngine| {
            if !t_utils::content_readable(&file_path) {
                return Err("Skipped: the original is not local".to_string());
            }
            engine.encode_image(&file_path)
        };

        // Optimized: Use thumbnail if available (much faster than loading original)
        // Fallback to original file if thumbnail is missing or fails to process
        let embedding = match thumb {
            Ok(Some(thumb)) if thumb.thumb_data.is_some() => {
                let thumb_bytes = thumb.thumb_data.as_ref().unwrap();
                match panic::catch_unwind(AssertUnwindSafe(|| {
                    engine.encode_image_from_bytes(thumb_bytes)
                })) {
                    Ok(res) => res.or_else(|_| {
                        // If thumbnail processing fails (e.g. corrupted), try original
                        match panic::catch_unwind(AssertUnwindSafe(|| {
                            encode_original(&mut engine)
                        })) {
                            Ok(res2) => res2,
                            Err(_) => Err(format!(
                                "Embedding panic while encoding original image: {}",
                                file_path
                            )),
                        }
                    }),
                    // If thumbnail path panics, still try original once.
                    Err(_) => match panic::catch_unwind(AssertUnwindSafe(|| {
                        encode_original(&mut engine)
                    })) {
                        Ok(res2) => res2,
                        Err(_) => Err(format!(
                            "Embedding panic while encoding original image: {}",
                            file_path
                        )),
                    },
                }
            }
            _ => match panic::catch_unwind(AssertUnwindSafe(|| encode_original(&mut engine))) {
                Ok(res) => res,
                Err(_) => Err(format!(
                    "Embedding panic while encoding original image: {}",
                    file_path
                )),
            },
        }?;

        // 5. Save to DB
        let _ =
            Self::update_embedding(file_id, embedding).map_err(|e| format!("DB Error: {}", e))?;

        Ok("Embedding generated and saved".to_string())
    }

    /// Update embedding for a file
    pub fn update_embedding(file_id: i64, embedding: Vec<f32>) -> Result<usize, String> {
        // Convert Vec<f32> to Vec<u8>
        let mut bytes = Vec::with_capacity(embedding.len() * 4);
        for val in embedding {
            bytes.extend_from_slice(&val.to_le_bytes());
        }

        let conn = open_conn()?;
        let result = with_query_cache_invalidation_suppressed(|| {
            conn.execute(
                "UPDATE afiles SET embeds = ?1 WHERE id = ?2",
                params![bytes, file_id],
            )
            .map_err(|e| e.to_string())
        })?;
        Ok(result)
    }

    pub(crate) fn update_embeddings_batch(entries: &[(i64, Vec<f32>)]) -> Result<usize, String> {
        if entries.is_empty() {
            return Ok(0);
        }
        let mut conn = open_conn()?;
        with_query_cache_invalidation_suppressed(|| {
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| e.to_string())?;
            let mut updated = 0usize;
            {
                let mut stmt = tx
                    .prepare("UPDATE afiles SET embeds = ?1 WHERE id = ?2")
                    .map_err(|e| e.to_string())?;
                for (file_id, embedding) in entries {
                    let mut bytes = Vec::with_capacity(embedding.len() * 4);
                    for val in embedding {
                        bytes.extend_from_slice(&val.to_le_bytes());
                    }
                    updated += stmt
                        .execute(params![bytes, file_id])
                        .map_err(|e| e.to_string())?;
                }
            }
            tx.commit().map_err(|e| e.to_string())?;
            Ok(updated)
        })
    }

    /// Run batched vision inference on a preprocessed tensor and persist the
    /// resulting embeddings in a single SQLite transaction (falling back to
    /// single-item embedding if batch inference fails).
    pub(crate) fn run_and_save_prepared_embeddings(
        state: &State<t_ai::AiState>,
        ready_ids: &[i64],
        tensor: Option<ndarray::Array4<f32>>,
        fallback_ids: &[i64],
    ) -> Result<usize, String> {
        let mut to_save: Vec<(i64, Vec<f32>)> = Vec::with_capacity(ready_ids.len());
        let mut extra_fallbacks: Vec<i64> = Vec::new();

        if let Some(batch_tensor) = tensor {
            if !ready_ids.is_empty() {
                let batch_result = {
                    let mut engine = state.0.lock().map_err(|e| e.to_string())?;
                    match panic::catch_unwind(AssertUnwindSafe(|| {
                        engine.run_vision_model_batch(batch_tensor)
                    })) {
                        Ok(Ok(embeddings)) if embeddings.len() >= ready_ids.len() => {
                            Some(embeddings)
                        }
                        Ok(Err(error)) => {
                            eprintln!("Batch embedding fallback to single-item: {error}");
                            None
                        }
                        _ => None,
                    }
                };

                if let Some(embeddings) = batch_result {
                    for (&file_id, embedding) in ready_ids.iter().zip(embeddings.into_iter()) {
                        to_save.push((file_id, embedding));
                    }
                } else {
                    extra_fallbacks.extend_from_slice(ready_ids);
                }
            }
        }

        let mut saved = 0usize;
        if !to_save.is_empty() {
            saved += Self::update_embeddings_batch(&to_save)?;
        }

        for &file_id in fallback_ids.iter().chain(extra_fallbacks.iter()) {
            if Self::generate_embedding(state, file_id).is_ok() {
                saved += 1;
            }
        }

        Ok(saved)
    }

    pub fn get_embedding_by_id(file_id: i64) -> Result<Vec<f32>, String> {
        let conn = open_conn()?;
        let embeds_blob: Vec<u8> = conn
            .query_row(
                "SELECT embeds FROM afiles WHERE id = ?1 AND embeds IS NOT NULL",
                params![file_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Image embedding not found".to_string())?;

        let embedding: Vec<f32> = embeds_blob
            .chunks_exact(4)
            .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect();

        Ok(embedding)
    }

    fn image_search_scope_condition(scope_file_ids: Option<&[i64]>) -> Result<(String, Option<String>), String> {
        let scope_json = scope_file_ids
            .map(|ids| serde_json::to_string(ids).map_err(|error| error.to_string()))
            .transpose()?;
        let clause = if scope_json.is_some() {
            " AND a.id IN (SELECT value FROM json_each(?))".to_string()
        } else {
            String::new()
        };
        Ok((clause, scope_json))
    }

    /// search similar images
    pub fn search_similar_images(
        state: &State<t_ai::AiState>,
        params: ImageSearchParams,
    ) -> Result<Vec<Self>, String> {
        if params.scope_file_ids.as_ref().is_some_and(Vec::is_empty) { return Ok(Vec::new()); }
        // 1. Determine Target Embedding
        let embedding_opt = Self::get_query_embedding(state, &params)?;
        let embedding =
            embedding_opt.ok_or_else(|| "No file_id or search_text provided".to_string())?;

        // 2. Perform Vector Search
        let conn = open_conn()?;

        let mut query = "SELECT a.id, a.embeds
            FROM afiles a
            LEFT JOIN afolders b ON a.folder_id = b.id
            WHERE a.embeds IS NOT NULL"
            .to_string();

        query.push_str(" AND ");
        query.push_str(&Self::search_exclusion_condition("b"));
        query.push_str(" AND ");
        query.push_str(&Self::live_photo_companion_exclusion_condition());

        query.push_str(&Self::album_filter_sql("a"));

        if let Some(ft_condition) = Self::build_browser_file_type_condition(params.file_type) {
            query.push_str(" AND ");
            query.push_str(&ft_condition);
        }

        let (scope_clause, scope_json) = Self::image_search_scope_condition(params.scope_file_ids.as_deref())?;
        query.push_str(&scope_clause);
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(rusqlite::params_from_iter(scope_json.iter()), |row| {
                let id: i64 = row.get(0)?;
                let embeds_blob: Vec<u8> = row.get(1)?;
                Ok((id, embeds_blob))
            })
            .map_err(|e| e.to_string())?;

        let mut scores: Vec<(i64, f32)> = Vec::new();

        let threshold = params.threshold.clamp(0.0, 1.0);
        let query_norm = embedding
            .iter()
            .map(|value| value * value)
            .sum::<f32>()
            .sqrt();

        // Calculate similarity
        for row in rows {
            let (id, embeds_blob) = row.map_err(|e| e.to_string())?;
            let score = Self::cosine_similarity_blob(&embedding, query_norm, &embeds_blob);

            if score > threshold {
                scores.push((id, score));
            }
        }

        // Sort by score descending
        scores.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        // Fetch full file info in batches, then restore similarity order.
        let result_ids = scores.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        let files = Self::get_files_by_ids(&result_ids)?;
        let mut files_by_id = files
            .into_iter()
            .filter_map(|file| file.id.map(|id| (id, file)))
            .collect::<HashMap<_, _>>();
        let results = result_ids
            .into_iter()
            .filter_map(|id| files_by_id.remove(&id))
            .collect::<Vec<_>>();

        println!("Returning {} files", results.len());

        Ok(results)
    }

    fn cosine_similarity_blob(query: &[f32], query_norm: f32, blob: &[u8]) -> f32 {
        if query_norm == 0.0 || blob.len() % 4 != 0 {
            return 0.0;
        }

        let file_len = blob.len() / 4;
        if file_len != query.len() {
            return 0.0;
        }

        let mut dot_product = 0.0_f32;
        let mut file_norm_squared = 0.0_f32;
        for (index, chunk) in blob.chunks_exact(4).enumerate() {
            let value = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            dot_product += query[index] * value;
            file_norm_squared += value * value;
        }

        let file_norm = file_norm_squared.sqrt();
        if file_norm == 0.0 {
            0.0
        } else {
            dot_product / (query_norm * file_norm)
        }
    }
}

/// Define the album thumbnail struct
#[derive(Debug, Serialize, Deserialize)]
pub struct AThumb {
    pub id: Option<i64>, // unique id (autoincrement by db)
    pub file_id: i64,    // file id (from files table)
    pub error_code: i64, // error code (0: success, 1: error, 2: legacy uncached image)

    #[serde(skip)]
    pub thumb_data: Option<Vec<u8>>, // thumbnail data (store into db as BLOB)

    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb_mtime: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb_size: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,

    // output only
    pub thumb_data_base64: Option<String>, // fetch thumbnail data as base64 string (for webview)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_version_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailCacheCleanupResult {
    pub files_removed: u64,
    pub bytes_freed: u64,
}

impl AThumb {
    pub(crate) fn edit_reference(file: &AFile, options: crate::t_raw_display::RawDisplayOptions) -> Option<Self> {
        let edit_version_id = if options.prefer_pair && file.media_subtype.as_deref() == Some("raw_jpeg_pair") {
            file.paired_edit_version_id.clone()
        } else {
            file.edit_version_id.clone()
        }?;
        Some(Self {
            id: None, file_id: file.id?, error_code: 0, thumb_data: None,
            thumb_key: None, thumb_mtime: None, thumb_size: None, updated_at: None,
            thumb_data_base64: None, edit_version_id: Some(edit_version_id),
        })
    }

    const CACHE_EXTENSIONS: [&'static str; 6] = ["jpg", "png", "gif", "webp", "bmp", "avif"];
    // Cache files are written before their database row is updated. Keep recent
    // unreferenced files so maintenance cannot race thumbnail generation.
    const CLEANUP_MIN_FILE_AGE: Duration = Duration::from_secs(5 * 60);

    fn cache_extension(data: &[u8]) -> Option<&'static str> {
        match crate::t_protocol::detect_image_mime(data) {
            "image/jpeg" if data.ends_with(&[0xFF, 0xD9]) => Some("jpg"),
            "image/png" => Some("png"),
            "image/gif" => Some("gif"),
            "image/webp" => Some("webp"),
            "image/bmp" => Some("bmp"),
            "image/avif" if !cfg!(target_os = "linux") => Some("avif"),
            _ => None,
        }
    }

    fn small_original_thumbnail(file_path: &str, orientation: i32, thumbnail_size: u32) -> Option<Vec<u8>> {
        // Backend consumers expect cached pixels to have the source orientation applied.
        if matches!(orientation, 2..=8) {
            return None;
        }
        // Avoid reading unsupported originals twice before decoding them.
        let extension = Path::new(file_path).extension()?.to_str()?.to_ascii_lowercase();
        if !matches!(extension.as_str(), "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "gif" | "webp" | "bmp" | "avif")
            || (cfg!(target_os = "linux") && extension == "avif")
        {
            return None;
        }
        let (width, height) = t_image::get_image_dimensions(file_path).ok()?;
        if !(1..=thumbnail_size).contains(&width) || !(1..=thumbnail_size).contains(&height) {
            return None;
        }
        let data = fs::read(file_path).ok()?;
        Self::cache_extension(&data).map(|_| data)
    }

    fn generation_lock_key(file_id: i64, _thumbnail_size: u32) -> String {
        // A file has one active thumbnail record. Serializing every size for a
        // file prevents an older in-flight request from overwriting a newer
        // thumbnail-size selection.
        file_id.to_string()
    }

    pub(crate) fn with_generation_guard<T>(
        id: i64,
        size: u32,
        action: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let _guard = Self::acquire_generation_guard(id, size);
        action()
    }

    fn acquire_generation_guard(file_id: i64, thumbnail_size: u32) -> ThumbGenerationGuard {
        let key = Self::generation_lock_key(file_id, thumbnail_size);
        let locks = thumb_generation_locks();
        let mut active = locks.active.lock().unwrap_or_else(|e| e.into_inner());

        loop {
            if !active.contains(&key) {
                active.insert(key.clone());
                return ThumbGenerationGuard { key };
            }

            active = locks
                .available
                .wait(active)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    pub(crate) fn set_current_thumb_view(view_id: u64) {
        CURRENT_THUMB_VIEW.fetch_max(view_id, Ordering::AcqRel);
    }

    pub(crate) fn try_begin_background_task(
        file_id: i64,
        thumbnail_size: u32,
        view_id: Option<u64>,
    ) -> bool {
        let key = Self::generation_lock_key(file_id, thumbnail_size);
        let Ok(mut tasks) = thumb_background_tasks().lock() else {
            return false;
        };
        if let Some(queued_view) = tasks.get_mut(&key) {
            *queued_view = queued_view.zip(view_id).map(|(queued, new)| queued.max(new));
            return false;
        }
        tasks.insert(key, view_id);
        true
    }

    fn drop_stale_background_task(file_id: i64, thumbnail_size: u32) -> bool {
        let key = Self::generation_lock_key(file_id, thumbnail_size);
        let Ok(mut tasks) = thumb_background_tasks().lock() else {
            return false;
        };
        let current_view = CURRENT_THUMB_VIEW.load(Ordering::Acquire);
        let stale = matches!(tasks.get(&key), Some(Some(view_id)) if *view_id < current_view);
        if stale {
            tasks.remove(&key);
        }
        stale
    }

    pub(crate) fn finish_background_task(file_id: i64, thumbnail_size: u32) {
        let key = Self::generation_lock_key(file_id, thumbnail_size);
        if let Ok(mut tasks) = thumb_background_tasks().lock() {
            tasks.remove(&key);
        }
    }

    fn now_ts() -> i64 {
        chrono::Utc::now().timestamp()
    }

    fn get_source_mtime(file_path: &str) -> Option<i64> {
        fs::metadata(file_path)
            .ok()
            .and_then(|m| t_utils::systemtime_to_timestamp(m.modified().ok()))
    }

    fn get_current_library_id() -> String {
        t_config::current_library_id().unwrap_or_else(|_| "default".to_string())
    }

    fn build_thumb_key(
        library_id: &str,
        file_id: i64,
        thumbnail_size: u32,
        source_mtime: Option<i64>,
        orientation: i32,
        raw_thumbnail_source: Option<RawDisplayOptions>,
    ) -> String {
        Self::build_thumb_key_with_companion(
            library_id,
            file_id,
            thumbnail_size,
            source_mtime,
            orientation,
            raw_thumbnail_source,
            None,
        )
    }

    fn build_thumb_key_with_companion(
        library_id: &str,
        file_id: i64,
        thumbnail_size: u32,
        source_mtime: Option<i64>,
        orientation: i32,
        raw_thumbnail_source: Option<RawDisplayOptions>,
        companion_override: Option<Option<(i64, &str)>>,
    ) -> String {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"lap-thumb-v1");
        hasher.update(library_id.as_bytes());
        hasher.update(&file_id.to_le_bytes());
        hasher.update(&thumbnail_size.to_le_bytes());
        let orientation = if raw_thumbnail_source.is_some() && orientation == 0 { 1 } else { orientation };
        hasher.update(&orientation.to_le_bytes());
        hasher.update(&source_mtime.unwrap_or_default().to_le_bytes());
        if let Some(prefer_embedded) = raw_thumbnail_source {
            hasher.update(prefer_embedded.cache_tag().as_bytes());
            let hash_companion = |hasher: &mut blake3::Hasher, comp_id: i64, path: &str| {
                hasher.update(&comp_id.to_le_bytes());
                hasher.update(path.as_bytes());
                if let Ok(metadata) = fs::metadata(path) {
                    hasher.update(&metadata.len().to_le_bytes());
                    let modified_nanos: i128 = metadata
                        .modified()
                        .ok()
                        .map(|time| match time.duration_since(UNIX_EPOCH) {
                            Ok(d) => d.as_nanos() as i128,
                            Err(e) => -(e.duration().as_nanos() as i128),
                        })
                        .unwrap_or(0);
                    hasher.update(&modified_nanos.to_le_bytes());
                }
            };
            match companion_override {
                Some(paired) => {
                    if prefer_embedded.prefer_pair
                        && let Some((comp_id, path)) = paired.filter(|(_, p)| Path::new(p).is_file())
                    {
                        hash_companion(&mut hasher, comp_id, path);
                    }
                }
                None => {
                    if let Some(companion) = crate::t_raw_display::paired_file(file_id, prefer_embedded) {
                        let comp_id = companion.id.unwrap_or_default();
                        if let Some(path) = companion.file_path.as_deref() {
                            hash_companion(&mut hasher, comp_id, path);
                        } else {
                            hasher.update(&comp_id.to_le_bytes());
                        }
                    }
                }
            }
        }
        let hash = hasher.finalize().to_hex().to_string();
        match raw_thumbnail_source {
            Some(options) => format!("{}{}", if options.embedded() { if options.auto_bright { 'b' } else { 'e' } } else if options.auto_bright { 'a' } else { 'r' }, hash),
            None => hash,
        }
    }

    fn get_file_album_id(file_id: i64) -> Result<Option<i64>, String> {
        AFile::get_file_info(file_id)
            .map(|file| file.and_then(|f| f.album_id))
            .map_err(|e| e.to_string())
    }

    fn get_thumb_cache_path_for_key(
        library_id: &str,
        album_id: i64,
        thumb_key: &str,
        extension: &str,
    ) -> Result<PathBuf, String> {
        if thumb_key.len() < 2 {
            return Err("Invalid thumbnail cache key".to_string());
        }

        let cache_root = crate::t_cache_storage::root()?
            .join(library_id)
            .join(album_id.to_string());
        Ok(cache_root
            .join(&thumb_key[0..2])
            .join(format!("{}.{}", thumb_key, extension)))
    }

    fn read_thumb_cache_bytes(
        library_id: &str,
        album_id: i64,
        thumb_key: &str,
        preferred_extension: &str,
    ) -> Result<Option<Vec<u8>>, String> {
        let _cache_access = crate::t_cache_storage::access()?;
        for extension in std::iter::once(preferred_extension)
            .chain(Self::CACHE_EXTENSIONS.into_iter().filter(|ext| *ext != preferred_extension))
        {
            let path =
                Self::get_thumb_cache_path_for_key(library_id, album_id, thumb_key, extension)?;
            let data = match fs::read(path) {
                Ok(data) => data,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.to_string()),
            };
            if Self::cache_extension(&data) == Some(extension) {
                return Ok(Some(data));
            }
        }
        Ok(None)
    }

    fn write_thumb_cache_bytes(
        library_id: &str,
        album_id: i64,
        thumb_key: &str,
        data: &[u8],
    ) -> Result<PathBuf, String> {
        let _cache_access = crate::t_cache_storage::access()?;
        let extension = Self::cache_extension(data).ok_or("Invalid thumbnail data")?;
        let path = Self::get_thumb_cache_path_for_key(library_id, album_id, thumb_key, extension)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let temp_path = path.with_extension(format!(
            "{}.{}.tmp",
            process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::write(&temp_path, data).map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let published = {
            use std::os::windows::ffi::OsStrExt;
            use windows::{core::PCWSTR, Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH}};
            let from: Vec<u16> = temp_path.as_os_str().encode_wide().chain(Some(0)).collect();
            let to: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) }
                .map_err(|e| e.to_string())
        };
        #[cfg(not(windows))]
        let published = fs::rename(&temp_path, &path).map_err(|e| e.to_string());
        if let Err(error) = published { let _ = fs::remove_file(&temp_path); return Err(error); }
        for other in Self::CACHE_EXTENSIONS.into_iter().filter(|other| *other != extension) {
            let _ = fs::remove_file(path.with_extension(other));
        }
        Ok(path)
    }

    fn delete_thumb_cache_for_key(
        library_id: &str,
        album_id: i64,
        thumb_key: &str,
    ) {
        let Ok(_cache_access) = crate::t_cache_storage::access() else { return; };
        for extension in Self::CACHE_EXTENSIONS {
            if let Ok(path) =
                Self::get_thumb_cache_path_for_key(library_id, album_id, thumb_key, extension)
            {
                let _ = fs::remove_file(path);
            }
        }
    }

    /// Remove cache files no longer referenced by the target library's `athumbs`
    /// table. When `library_id` is None (or empty), falls back to the current
    /// library. Only thumbnail files under that library's cache directory and
    /// older than `CLEANUP_MIN_FILE_AGE` are considered.
    pub fn clean_unused_cache(library_id: Option<&str>) -> Result<ThumbnailCacheCleanupResult, String> {
        // Resolve target library: explicit id (any library) or current (legacy behavior).
        let target_library_id = match library_id {
            Some(id) if !id.is_empty() => {
                crate::t_config::validate_registered_library_id(id)?;
                id.to_string()
            }
            _ => Self::get_current_library_id(),
        };

        // Read referenced thumb_keys from the target library's DB. When it's the
        // current library, reuse the pooled connection; otherwise open a transient
        // connection to that library's DB file (same pattern as get_library_info).
        let read_keys = |conn: &Connection| -> Result<HashSet<String>, String> {
            let mut stmt = conn.prepare("SELECT thumb_key FROM athumbs WHERE thumb_key IS NOT NULL")
                .map_err(|e| e.to_string())?;
            let rows = stmt.query_map([], |row| row.get(0)).map_err(|e| e.to_string())?;
            let mut keys = rows.collect::<Result<HashSet<String>, _>>().map_err(|e| e.to_string())?;
            if conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='aimage_edits')", [], |row| row.get::<_, bool>(0)).map_err(|e| e.to_string())? {
                let mut stmt = conn.prepare("SELECT json_extract(active, '$.version.id') FROM aimage_edits WHERE active IS NOT NULL")
                    .map_err(|e| e.to_string())?;
                let ids = stmt.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
                keys.extend(ids.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?);
            }
            Ok(keys)
        };
        let referenced_keys = if target_library_id == Self::get_current_library_id() {
            read_keys(&*open_conn()?)?
        } else {
            let _lease = t_storage::DbConnectionLease::acquire()?;
            let db_path = crate::t_storage::get_library_db_path(&target_library_id)?;
            let conn = rusqlite::Connection::open(&db_path)
                .map_err(|e| format!("Failed to open library DB: {}", e))?;
            read_keys(&conn)?
        };

        let _cache_access = crate::t_cache_storage::access()?;
        let cache_root = crate::t_cache_storage::root()?.join(&target_library_id);
        if !cache_root.is_dir() {
            return Ok(ThumbnailCacheCleanupResult {
                files_removed: 0,
                bytes_freed: 0,
            });
        }

        let mut result = ThumbnailCacheCleanupResult {
            files_removed: 0,
            bytes_freed: 0,
        };
        for entry in WalkDir::new(cache_root).into_iter().filter_map(|entry| entry.ok()) {
            if !entry.file_type().is_file() { continue; }
            let edited = entry.path().parent().and_then(Path::file_name)
                .is_some_and(|name| name == "edit-thumbnails" || name == "edit-previews");
            let Some(thumb_key) = entry.path().file_stem().and_then(|stem| stem.to_str()) else { continue; };
            if edited {
                if entry.path().extension().is_some() { continue; }
                let Some((version_id, _)) = thumb_key.split_once('_') else { continue; };
                if referenced_keys.contains(version_id) { continue; }
            } else {
                if !entry.path().extension().and_then(|ext| ext.to_str())
                    .is_some_and(|ext| Self::CACHE_EXTENSIONS.contains(&ext)) || referenced_keys.contains(thumb_key) {
                    continue;
                }
            }

            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let is_old_enough = metadata
                .modified()
                .ok()
                .and_then(|modified| SystemTime::now().duration_since(modified).ok())
                .is_some_and(|age| age >= Self::CLEANUP_MIN_FILE_AGE);
            if !is_old_enough {
                continue;
            }

            let byte_count = metadata.len();
            if fs::remove_file(entry.path()).is_ok() {
                result.files_removed += 1;
                result.bytes_freed += byte_count;
            }
        }

        Ok(result)
    }

    fn relocate_thumb_cache_for_key(
        library_id: &str,
        thumb_key: &str,
        old_album_id: i64,
        new_album_id: i64,
    ) -> Result<(), String> {
        let _cache_access = crate::t_cache_storage::access()?;
        for extension in Self::CACHE_EXTENSIONS {
            let old_path = Self::get_thumb_cache_path_for_key(
                library_id,
                old_album_id,
                thumb_key,
                extension,
            )?;
            if !old_path.exists() {
                continue;
            }

            let new_path = Self::get_thumb_cache_path_for_key(
                library_id,
                new_album_id,
                thumb_key,
                extension,
            )?;
            if let Some(parent) = new_path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }

            if fs::rename(&old_path, &new_path).is_err() {
                fs::copy(&old_path, &new_path).map_err(|e| e.to_string())?;
                let _ = fs::remove_file(old_path);
            }
        }
        Ok(())
    }

    pub fn get_thumb_keys_in_subtree(folder_path: &str) -> Result<Vec<String>, String> {
        let conn = open_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT t.thumb_key FROM athumbs t
                 JOIN afiles a ON t.file_id = a.id
                 JOIN afolders b ON a.folder_id = b.id
                 WHERE t.thumb_key IS NOT NULL AND (b.path = ?1 OR b.path LIKE ?2 ESCAPE '\\')",
            )
            .map_err(|e| e.to_string())?;
        let pattern = subtree_like_pattern(folder_path);
        let rows = stmt
            .query_map(params![folder_path, pattern], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        rows.map(|row| row.map_err(|e| e.to_string())).collect()
    }

    pub fn relocate_for_thumb_keys(thumb_keys: &[String], old_album_id: i64, new_album_id: i64) {
        if old_album_id == new_album_id {
            return;
        }

        let library_id = Self::get_current_library_id();
        for thumb_key in thumb_keys {
            if let Err(error) =
                Self::relocate_thumb_cache_for_key(&library_id, thumb_key, old_album_id, new_album_id)
            {
                eprintln!("Error while relocating folder thumbnail cache: {}", error);
            }
        }
    }

    pub fn relocate_for_file(
        file_id: i64,
        old_album_id: i64,
        new_album_id: i64,
    ) -> Result<(), String> {
        if old_album_id == new_album_id {
            return Ok(());
        }

        let Some(thumb_key) = Self::fetch_thumb_key(file_id)? else {
            return Ok(());
        };
        let library_id = Self::get_current_library_id();
        Self::relocate_thumb_cache_for_key(&library_id, &thumb_key, old_album_id, new_album_id)
    }

    /// Create a new thumbnail struct
    fn new_for_library(
        file_id: i64,
        file_path: &str,
        file_type: i64,
        orientation: i32,
        thumbnail_size: u32,
        prefer_embedded_raw_thumbnail: RawDisplayOptions,
        library_id: &str,
        known_duration: Option<u64>,
        seek_percent: Option<u8>,
        force_jpeg: bool,
    ) -> Result<Option<Self>, String> {
        if !t_utils::content_readable(file_path) {
            return Self::fetch_for_library(file_id, library_id);
        }
        if file_type == 3 {
            if let Some(companion) = crate::t_raw_display::paired_file(file_id, prefer_embedded_raw_thumbnail) {
                if let (Some(companion_id), Some(path)) = (companion.id, companion.file_path.as_deref()) {
                    if let Ok(Some(mut thumb)) = Self::new_for_library(
                        companion_id, path, 1, companion.e_orientation.unwrap_or(1) as i32,
                        thumbnail_size, RawDisplayOptions::default(), library_id, None, None, force_jpeg,
                    ) {
                        if thumb.error_code == 0 && thumb.thumb_data.is_some() {
                            thumb.file_id = file_id;
                            thumb.thumb_mtime = Self::get_source_mtime(file_path);
                            thumb.thumb_key = Some(Self::build_thumb_key(library_id, file_id, thumbnail_size,
                                thumb.thumb_mtime, orientation, Some(prefer_embedded_raw_thumbnail)));
                            return Ok(Some(thumb));
                        }
                    }
                }
            }
        }
        let (thumb_data, error_code) = match file_type {
            1 => {
                // image
                let original = (!force_jpeg)
                    .then(|| Self::small_original_thumbnail(file_path, orientation, thumbnail_size))
                    .flatten();
                if let Some(data) = original {
                    (Some(data), 0)
                } else if let Some(ext) = t_utils::get_file_extension(file_path) {
                    match ext.to_lowercase().as_str() {
                        "heic" | "heif" | "hif" => {
                            // heic/heif/hif
                            let res = match crate::t_heif::get_heif_thumbnail(
                                file_path,
                                orientation,
                                thumbnail_size,
                            ) {
                                Ok(Some(data)) => (Some(data), 0),
                                Ok(None) => (None, 1), // empty thumb
                                Err(_) => (None, 1),   // error
                            };
                            res
                        }
                        _ => {
                            // other images
                            match t_image::get_image_thumbnail_with_encoding(
                                file_path,
                                orientation,
                                thumbnail_size,
                                force_jpeg,
                            ) {
                                Ok(Some(data)) => (Some(data), 0),
                                Ok(None) => (None, 1),
                                Err(_) => (None, 1),
                            }
                        }
                    }
                } else {
                    (None, 1)
                }
            }
            2 => {
                // video
                match t_video::get_video_thumbnail_sync(
                    file_path,
                    thumbnail_size,
                    known_duration,
                    seek_percent,
                ) {
                    Ok(Some(data)) => (Some(data), 0),
                    Ok(None) => (None, 1),
                    Err(_) => (None, 1),
                }
            }
            3 => {
                // raw image
                match t_image::get_raw_thumbnail(
                    file_path,
                    orientation,
                    thumbnail_size,
                    prefer_embedded_raw_thumbnail,
                ) {
                    Ok(Some(data)) => (Some(data), 0),
                    Ok(None) => (None, 1),
                    Err(_) => (None, 1),
                }
            }
            _ => (None, 1),
        };

        let thumb_mtime = Self::get_source_mtime(file_path);
        // Retain the policy key on RAW failures too, so another policy retries
        // while repeated requests for the same broken source remain cached.
        let thumb_key = (file_type == 3 || thumb_data.is_some()).then(|| {
            Self::build_thumb_key(
                library_id,
                file_id,
                thumbnail_size,
                thumb_mtime,
                orientation,
                (file_type == 3).then_some(prefer_embedded_raw_thumbnail),
            )
        });

        Ok(Some(Self {
            id: None,
            file_id,
            error_code,
            thumb_data,
            thumb_key,
            thumb_mtime,
            thumb_size: Some(thumbnail_size as i64),
            updated_at: Some(Self::now_ts()),
            thumb_data_base64: None, edit_version_id: None,
        }))
    }

    // pub fn new(
    //     file_id: i64,
    //     file_path: &str,
    //     file_type: i64,
    //     orientation: i32,
    //     thumbnail_size: u32,
    // ) -> Result<Option<Self>, String> {
    //     let library_id = Self::get_current_library_id();
    //     Self::new_for_library(
    //         file_id,
    //         file_path,
    //         file_type,
    //         orientation,
    //         thumbnail_size,
    //         &library_id,
    //     )
    // }

    /// insert a thumbnail into db
    fn insert(&self) -> Result<usize, String> {
        let conn = open_conn()?;
        let result = conn
            .execute(
                "INSERT OR REPLACE INTO athumbs (file_id, error_code, thumb_data, thumb_key, thumb_mtime, thumb_size, updated_at) 
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    self.file_id,
                    self.error_code,
                    self.thumb_data,
                    self.thumb_key,
                    self.thumb_mtime,
                    self.thumb_size,
                    self.updated_at,
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(result) // 0: already exists, ignore, 1: inserted
    }

    fn hydrate_raw_bytes_for_library(mut thumb: Self, library_id: &str) -> Result<Self, String> {
        if thumb.thumb_data.is_none() {
            if let Some(key) = thumb.thumb_key.as_ref() {
                if let Some(file) = AFile::get_file_info(thumb.file_id)? {
                    if let Some(album_id) = file.album_id {
                        let extension = file
                            .file_path
                            .as_deref()
                            .is_some_and(t_image::should_use_png_thumbnail)
                            .then_some("png")
                            .unwrap_or("jpg");
                        thumb.thumb_data =
                            Self::read_thumb_cache_bytes(library_id, album_id, key, extension)?;
                    }
                }
            }
        }
        Ok(thumb)
    }

    fn hydrate_output_bytes_for_library(thumb: Self, library_id: &str) -> Result<Self, String> {
        let mut thumb = Self::hydrate_raw_bytes_for_library(thumb, library_id)?;
        thumb.thumb_data_base64 = thumb
            .thumb_data
            .as_ref()
            // Other cache formats use the thumbnail protocol, which sends their MIME type.
            .filter(|data| matches!(Self::cache_extension(data), Some("jpg" | "png")))
            .map(|data| general_purpose::STANDARD.encode(data));
        Ok(thumb)
    }

    /// Read raw cached thumbnail bytes for background CLIP embedding without
    /// querying `AFile::get_file_info` or base64-encoding the payload.
    pub(crate) fn read_cached_thumb_bytes_for_embedding(
        library_id: &str,
        row: &PendingEmbeddingRow,
    ) -> Option<Vec<u8>> {
        if row.thumb_error_code == Some(1) {
            return None;
        }
        if let Some(bytes) = row.thumb_data.as_ref().filter(|b| !b.is_empty()) {
            return Some(bytes.clone());
        }
        let key = row.thumb_key.as_deref()?;
        let album_id = row.album_id?;
        let extension = if t_image::should_use_png_thumbnail(&row.name) {
            "png"
        } else {
            "jpg"
        };
        Self::read_thumb_cache_bytes(library_id, album_id, key, extension)
            .ok()
            .flatten()
            .filter(|b| !b.is_empty())
    }

    pub(crate) fn cached_montage_bytes(file_id: i64, path: &str, orientation: i32, options: RawDisplayOptions) -> Option<Vec<u8>> {
        let thumb = Self::fetch(file_id).ok()??;
        if thumb.error_code != 0 || thumb.is_stale(path) || thumb.raw_display_is_stale(path, orientation, options) {
            return None;
        }
        thumb.thumb_data
    }

    /// fetch a thumbnail from db by file_id
    pub(crate) fn fetch_record(file_id: i64) -> Result<Option<(Self, bool)>, String> {
        Self::fetch_record_on(&*open_conn()?, file_id)
    }

    fn fetch_record_on(conn: &Connection, file_id: i64) -> Result<Option<(Self, bool)>, String> {
        conn.query_row(
            "SELECT id,file_id,error_code,thumb_key,thumb_mtime,thumb_size,updated_at,
            COALESCE(length(thumb_data),0)>0 FROM athumbs WHERE file_id=?1",
            [file_id],
            |row| {
                Ok((
                    Self {
                        id: row.get(0)?,
                        file_id: row.get(1)?,
                        error_code: row.get(2)?,
                        thumb_key: row.get(3)?,
                        thumb_mtime: row.get(4)?,
                        thumb_size: row.get(5)?,
                        updated_at: row.get(6)?,
                        thumb_data: None,
                        thumb_data_base64: None, edit_version_id: None,
                    },
                    row.get(7)?,
                ))
            },
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub(crate) fn mark_stale(file_id: i64) -> Result<(), String> {
        Self::mark_stale_on(&*open_conn()?, file_id)
    }

    fn mark_stale_on(conn: &Connection, file_id: i64) -> Result<(), String> {
        conn.execute(
            "UPDATE athumbs SET thumb_mtime=NULL WHERE file_id=?1",
            [file_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn cache_path_present(path: &Path) -> Result<bool, String> {
        match fs::metadata(path) {
            Ok(info) => Ok(info.is_file() && info.len() > 0),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.to_string()),
        }
    }

    pub(crate) fn auto_repair_allowed(file: &AFile, size: u32, options: RawDisplayOptions) -> bool {
        let (Some(id), Some(path)) = (file.id, file.file_path.as_deref()) else {
            return false;
        };
        let key = refresh_failure_key("thumbnail", id);
        let exists = REFRESH_FAILURES
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .is_ok_and(|failures| failures.contains_key(&key));
        !exists
            || recent_refresh_failure(
                &key,
                &Self::failure_version(
                    id,
                    path,
                    size,
                    file.e_orientation.unwrap_or(1) as i32,
                    options,
                ),
            )
            .is_none()
    }

    fn cache_file_present(
        &self,
        file: &AFile,
        library_id: &str,
        has_blob: bool,
    ) -> Result<bool, String> {
        if has_blob {
            return Ok(true);
        }
        let (Some(album), Some(key)) = (file.album_id, self.thumb_key.as_deref()) else {
            return Ok(false);
        };
        let _access = crate::t_cache_storage::access()?;
        for ext in Self::CACHE_EXTENSIONS {
            let path = Self::get_thumb_cache_path_for_key(library_id, album, key, ext)?;
            if Self::cache_path_present(&path)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn failure_version(
        file_id: i64,
        path: &str,
        size: u32,
        orientation: i32,
        options: RawDisplayOptions,
    ) -> String {
        format!(
            "{}:{}",
            source_version(path),
            Self::build_thumb_key(
                &t_config::current_library_id().unwrap_or_default(),
                file_id,
                size,
                Self::get_source_mtime(path),
                orientation,
                (t_utils::get_file_type(path) == Some(3)).then_some(options)
            )
        )
    }

    pub(crate) fn needs_refresh(
        file: &AFile,
        size: u32,
        options: RawDisplayOptions,
    ) -> Result<bool, String> {
        let Some(path) = file.file_path.as_deref() else {
            return Ok(false);
        };
        if !file.album_accessible || !t_utils::content_readable(path) {
            return Ok(false);
        }
        let id = file.id.ok_or("File id missing")?;
        let Some((thumb, has_blob)) = Self::fetch_record(id)? else {
            return Ok(true);
        };
        if thumb.error_code != 0 {
            return Ok(true);
        }
        if thumb.is_stale(path) {
            return Ok(true);
        }
        if thumb.thumb_size != Some(size as i64) {
            return Ok(true);
        }
        if thumb.raw_display_is_stale(path, file.e_orientation.unwrap_or(1) as i32, options) {
            return Ok(true);
        }
        Ok(!thumb.cache_file_present(file, &Self::get_current_library_id(), has_blob)?)
    }

    /// Evaluate thumbnail staleness for an already-fetched Phase 1 scan row without
    /// extra SQLite queries or redundant `fs::metadata` stats on the media file.
    pub(crate) fn existing_scan_needs_refresh(
        row: &ExistingScanRow,
        album_id: i64,
        album_accessible: bool,
        library_id: &str,
        file_type: i64,
        thumb_source_mtime: Option<i64>,
        content_is_readable: bool,
        size: u32,
        options: RawDisplayOptions,
        cache_access_ok: bool,
    ) -> Result<bool, String> {
        if !album_accessible || !content_is_readable {
            return Ok(false);
        }
        let Some(thumb) = &row.thumb else {
            return Ok(true);
        };
        if thumb.error_code != 0 {
            return Ok(true);
        }
        match (thumb.thumb_mtime, thumb_source_mtime) {
            (Some(cached_mtime), Some(source_mtime)) if cached_mtime != source_mtime => {
                return Ok(true);
            }
            (None, Some(_)) => return Ok(true),
            _ => {}
        }
        if thumb.thumb_size != Some(size as i64) {
            return Ok(true);
        }
        if file_type == 3 {
            let companion_override = row
                .paired_jpeg
                .as_ref()
                .map(|(id, path)| (*id, path.as_str()));
            let expected_key = Self::build_thumb_key_with_companion(
                library_id,
                row.id,
                thumb.thumb_size.unwrap_or(512).max(1) as u32,
                thumb_source_mtime,
                row.e_orientation.unwrap_or(1) as i32,
                Some(options),
                Some(companion_override),
            );
            if thumb.thumb_key.as_deref() != Some(expected_key.as_str()) {
                return Ok(true);
            }
        }
        if thumb.has_blob {
            return Ok(false);
        }
        if !cache_access_ok {
            return Ok(true);
        }
        let Some(key) = thumb.thumb_key.as_deref() else {
            return Ok(true);
        };
        for ext in Self::CACHE_EXTENSIONS {
            let path = Self::get_thumb_cache_path_for_key(library_id, album_id, key, ext)?;
            if Self::cache_path_present(&path)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn fetch(file_id: i64) -> Result<Option<Self>, String> {
        let library_id = Self::get_current_library_id();
        Self::fetch_for_library(file_id, &library_id)
    }

    pub fn fetch_for_library(file_id: i64, library_id: &str) -> Result<Option<Self>, String> {
        let conn = open_conn()?;
        let result = conn
            .query_row(
                "SELECT id, file_id, error_code, thumb_data, thumb_key, thumb_mtime, thumb_size, updated_at
                FROM athumbs WHERE file_id = ?1",
                params![file_id],
                |row| {
                    Ok(Self {
                        id: Some(row.get(0)?),
                        file_id: row.get(1)?,
                        error_code: row.get(2)?,
                        thumb_data: row.get(3)?,
                        thumb_key: row.get(4)?,
                        thumb_mtime: row.get(5)?,
                        thumb_size: row.get(6)?,
                        updated_at: row.get(7)?,
                        thumb_data_base64: None, edit_version_id: None,
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())?;
        result
            .map(|thumb| Self::hydrate_output_bytes_for_library(thumb, library_id))
            .transpose()
    }

    pub fn fetch_many(file_ids: &[i64]) -> Result<HashMap<i64, Self>, String> {
        let library_id = Self::get_current_library_id();
        Self::fetch_many_for_library(file_ids, &library_id)
    }

    pub(crate) fn fetch_many_raw_for_library(
        file_ids: &[i64],
        library_id: &str,
    ) -> Result<HashMap<i64, Self>, String> {
        if file_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let placeholders = std::iter::repeat_n("?", file_ids.len())
            .collect::<Vec<_>>()
            .join(",");
        let query = format!(
            "SELECT id, file_id, error_code, thumb_data, thumb_key, thumb_mtime, thumb_size, updated_at
            FROM athumbs WHERE file_id IN ({})",
            placeholders
        );
        let conn = open_conn()?;
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(file_ids.iter()), |row| {
                Ok(Self {
                    id: Some(row.get(0)?),
                    file_id: row.get(1)?,
                    error_code: row.get(2)?,
                    thumb_data: row.get(3)?,
                    thumb_key: row.get(4)?,
                    thumb_mtime: row.get(5)?,
                    thumb_size: row.get(6)?,
                    updated_at: row.get(7)?,
                    thumb_data_base64: None,
                    edit_version_id: None,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut thumbs = HashMap::with_capacity(file_ids.len());
        for row in rows {
            let thumb = Self::hydrate_raw_bytes_for_library(
                row.map_err(|e| e.to_string())?,
                library_id,
            )?;
            thumbs.insert(thumb.file_id, thumb);
        }
        Ok(thumbs)
    }

    pub fn fetch_many_for_library(
        file_ids: &[i64],
        library_id: &str,
    ) -> Result<HashMap<i64, Self>, String> {
        if file_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let placeholders = std::iter::repeat("?")
            .take(file_ids.len())
            .collect::<Vec<_>>()
            .join(",");
        let query = format!(
            "SELECT id, file_id, error_code, thumb_data, thumb_key, thumb_mtime, thumb_size, updated_at
            FROM athumbs WHERE file_id IN ({})",
            placeholders
        );
        let conn = open_conn()?;
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(file_ids.iter()), |row| {
                Ok(Self {
                    id: Some(row.get(0)?),
                    file_id: row.get(1)?,
                    error_code: row.get(2)?,
                    thumb_data: row.get(3)?,
                    thumb_key: row.get(4)?,
                    thumb_mtime: row.get(5)?,
                    thumb_size: row.get(6)?,
                    updated_at: row.get(7)?,
                    thumb_data_base64: None, edit_version_id: None,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut thumbs = HashMap::with_capacity(file_ids.len());
        for row in rows {
            let thumb = Self::hydrate_output_bytes_for_library(
                row.map_err(|e| e.to_string())?,
                library_id,
            )?;
            thumbs.insert(thumb.file_id, thumb);
        }
        Ok(thumbs)
    }

    fn raw_display_is_stale(&self, file_path: &str, orientation: i32, options: RawDisplayOptions) -> bool {
        if t_utils::get_file_type(file_path) != Some(3) {
            return false;
        }
        // Preserve offline-library thumbnails; regenerate once the source returns.
        if !std::path::Path::new(file_path).is_file() { return false; }
        let key = Self::build_thumb_key(&Self::get_current_library_id(), self.file_id,
            self.thumb_size.unwrap_or(512).max(1) as u32, Self::get_source_mtime(file_path),
            orientation, Some(options));
        self.thumb_key.as_deref() != Some(key.as_str())
    }

    pub(crate) fn is_stale(&self, file_path: &str) -> bool {
        // Scan/refresh checks the requested thumbnail size separately.
        let current_mtime = Self::get_source_mtime(file_path);
        self.is_stale_for_mtime(current_mtime)
    }

    pub(crate) fn is_stale_with_metadata(&self, metadata: &fs::Metadata) -> bool {
        let current_mtime = t_utils::systemtime_to_timestamp(metadata.modified().ok());
        self.is_stale_for_mtime(current_mtime)
    }

    fn is_stale_for_mtime(&self, current_mtime: Option<i64>) -> bool {
        match (self.thumb_mtime, current_mtime) {
            (Some(cached_mtime), Some(source_mtime)) => cached_mtime != source_mtime,
            (None, Some(_)) => true,
            // The album root may have been temporarily renamed outside Lap.
            // Keep existing thumbnails so they work again when the path returns.
            (_, None) => false,
        }
    }

    fn fetch_thumb_key(file_id: i64) -> Result<Option<String>, String> {
        let conn = open_conn()?;
        conn.query_row(
            "SELECT thumb_key FROM athumbs WHERE file_id = ?1",
            params![file_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    fn create_cache_backed_thumb_for_library(
        file_id: i64,
        file_path: &str,
        file_type: i64,
        orientation: i32,
        thumbnail_size: u32,
        prefer_embedded_raw_thumbnail: RawDisplayOptions,
        library_id: &str,
        known_duration: Option<u64>,
        seek_percent: Option<u8>,
        force_jpeg: bool,
    ) -> Result<Option<Self>, String> {
        // Reading an online-only original would download it; keep whatever is cached.
        if t_utils::is_cloud_only_path(file_path) {
            return Self::fetch_for_library(file_id, library_id);
        }
        let source_version = Self::failure_version(file_id, file_path, thumbnail_size, orientation, prefer_embedded_raw_thumbnail);
        let mut athumb = match Self::new_for_library(
            file_id,
            file_path,
            file_type,
            orientation,
            thumbnail_size,
            prefer_embedded_raw_thumbnail,
            library_id,
            known_duration,
            seek_percent,
            force_jpeg,
        ) {
            Ok(Some(athumb)) => athumb,
            _ => Self {
                id: None,
                file_id,
                error_code: 1,
                thumb_data: None,
                thumb_key: None,
                thumb_mtime: Self::get_source_mtime(file_path),
                thumb_size: Some(thumbnail_size as i64),
                updated_at: Some(Self::now_ts()),
                thumb_data_base64: None, edit_version_id: None,
            },
        };

        if source_version != Self::failure_version(file_id, file_path, thumbnail_size, orientation, prefer_embedded_raw_thumbnail) {
            return Err("Source changed during thumbnail generation".into());
        }
        if athumb.error_code == 1 {
            remember_refresh_failure(refresh_failure_key("thumbnail", file_id),
                Self::failure_version(file_id, file_path, thumbnail_size, orientation, prefer_embedded_raw_thumbnail),
                "Thumbnail generation failed".into(), false);
            if Self::fetch_record(file_id)?.is_some_and(|(old, _)| old.error_code == 0) {
                return Ok(Some(athumb));
            }
        }
        if athumb.error_code == 0 {
            if let Ok(mut failures) = REFRESH_FAILURES.get_or_init(|| Mutex::new(HashMap::new())).lock() {
                failures.remove(&refresh_failure_key("thumbnail", file_id));
            }
            if let (Some(data), Some(key)) = (athumb.thumb_data.as_ref(), athumb.thumb_key.as_ref())
            {
                let album_id = Self::get_file_album_id(file_id)?
                    .ok_or_else(|| format!("Album not found for thumbnail file: {}", file_id))?;
                Self::write_thumb_cache_bytes(library_id, album_id, key, data)?;
                athumb.thumb_data = None;
            }
        }

        athumb.insert()?;
        Self::fetch_for_library(file_id, library_id)
    }

    /// Browsing only fills missing cache entries. Source changes and explicit
    /// invalidation markers are consumed by scan/refresh, never by cache reads.
    pub fn get_thumb_if_available(
        file_id: i64,
        file_path: &str,
        force_regenerate: bool,
        album_accessible: bool,
    ) -> Result<Option<Self>, String> {
        Self::fetch(file_id)?
            .map(|thumb| Self::resolve_fetched_thumb_if_available(
                thumb, file_path, force_regenerate, album_accessible,
            ))
            .transpose()
            .map(Option::flatten)
    }

    pub fn resolve_fetched_thumb_if_available(
        thumbnail: Self,
        file_path: &str,
        force_regenerate: bool,
        album_accessible: bool,
    ) -> Result<Option<Self>, String> {
        // Legacy rows have no cache bytes. Let browsing refill them when the original is readable.
        if thumbnail.error_code == 2 {
            return Ok(None);
        }
        if !album_accessible {
            return Ok(Some(thumbnail));
        }
        // Fast path: when not force-regenerating and we already have cached bytes
        // (or a non-zero error state), return immediately without hitting the
        // filesystem or SMB share via `is_cloud_only_path`.
        if !force_regenerate
            && (thumbnail.error_code != 0
                || thumbnail.thumb_data.as_ref().is_some_and(|data| !data.is_empty()))
        {
            return Ok(Some(thumbnail));
        }
        if t_utils::is_cloud_only_path(file_path) {
            return Ok(Some(thumbnail));
        }
        if force_regenerate {
            return Ok(if t_utils::content_readable(file_path) { None } else { Some(thumbnail) });
        }
        Ok(None)
    }

    pub fn schedule_background_generation_for_library(
        app_handle: tauri::AppHandle,
        file_id: i64,
        file_path: String,
        file_type: i64,
        orientation: i32,
        thumbnail_size: u32,
        prefer_embedded_raw_thumbnail: RawDisplayOptions,
        album_id: i64,
        force_regenerate: bool,
        seek_percent: Option<u8>,
        view_id: Option<u64>,
    ) {
        if !t_utils::album_accessible(album_id) {
            return;
        }
        if !Self::try_begin_background_task(file_id, thumbnail_size, view_id) {
            return;
        }

        let library_id = Self::get_current_library_id();
        tauri::async_runtime::spawn(async move {
            let Ok(_generation_permit) =
                thumb_background_generation_permits().acquire_owned().await
            else {
                Self::finish_background_task(file_id, thumbnail_size);
                return;
            };
            if Self::drop_stale_background_task(file_id, thumbnail_size) {
                return;
            }
            let event_library = library_id.clone();
            let generated = tauri::async_runtime::spawn_blocking(move || {
                crate::t_cmds::with_current_library(&library_id, || {
                    if !t_utils::content_readable(&file_path) {
                        return Ok((None, false));
                    }
                    let had_cache = Self::fetch_record(file_id)?.is_some();
                    let result = Self::get_or_create_thumb(
                        file_id,
                        &file_path,
                        file_type,
                        orientation,
                        thumbnail_size,
                        prefer_embedded_raw_thumbnail,
                        force_regenerate,
                        None,
                        seek_percent,
                        false,
                    )?;
                    Ok((result, had_cache))
                })
            })
            .await;
            if let Ok(Ok((Some(_), had_cache))) = generated {
                if album_id > 0 {
                    let _ = app_handle.emit("thumbnail_ready", serde_json::json!({
                        "library_id": event_library, "album_id": album_id, "file_ids": [file_id], "invalidate": force_regenerate || had_cache, "metadata_changed": false,
                    }));
                }
            }
            Self::finish_background_task(file_id, thumbnail_size);
        });
    }

    /// Generate thumbnail for a file that was just indexed in Phase 1, skipping
    /// redundant metadata refresh and sidecar directory rescans.
    pub(crate) fn generate_thumbnail_for_scanned_file(
        file_id: i64,
        size: u32,
        options: RawDisplayOptions,
    ) -> Result<(bool, Option<String>), String> {
        Self::with_generation_guard(file_id, size, || {
            let file = AFile::get_file_info(file_id)?.ok_or("File not found")?;
            if !file.album_accessible || file.cloud_only {
                return Ok((true, None));
            }
            let needed = match Self::needs_refresh(&file, size, options) {
                Ok(needed) => needed,
                Err(error) => return Ok((false, Some(error))),
            };
            let error = if needed {
                let file_path = file.file_path.as_deref().unwrap_or_default();
                Self::store_scanned_thumb(&file, file_id, file_path, size, options).err()
            } else {
                None
            };
            Ok((false, error))
        })
    }

    /// get or create a thumbnail
    pub(crate) fn refresh_file_and_thumbnail(
        file_id: i64,
        size: u32,
        options: RawDisplayOptions,
        force_metadata: bool,
    ) -> Result<(MetadataRefresh, Option<String>), String> {
        Self::with_generation_guard(file_id, size, || {
            let mut refresh = AFile::refresh_metadata(file_id, force_metadata)?;
            if refresh.skipped {
                return Ok((refresh, None));
            }
            let needed = match Self::needs_refresh(&refresh.file, size, options) {
                Ok(needed) => needed,
                Err(error) => return Ok((refresh, Some(error))),
            };
            let error = if needed {
                let file = &refresh.file;
                match Self::get_or_create_thumb_locked(
                    file_id,
                    file.file_path.as_deref().unwrap_or_default(),
                    file.file_type.unwrap_or(0),
                    file.e_orientation.unwrap_or(1) as i32,
                    size,
                    options,
                    true,
                    file.duration.map(|d| d as u64),
                    None,
                    false,
                ) {
                    Ok(Some(thumb)) if thumb.error_code != 1 => {
                        refresh.file.has_thumbnail = Some(true);
                        None
                    }
                    Ok(_) => Some("Thumbnail generation failed".into()),
                    Err(error) => Some(error),
                }
            } else {
                None
            };
            Ok((refresh, error))
        })
    }

    pub fn get_or_create_thumb(
        file_id: i64,
        file_path: &str,
        file_type: i64,
        orientation: i32,
        thumbnail_size: u32,
        prefer_embedded_raw_thumbnail: RawDisplayOptions,
        force_regenerate: bool,
        known_duration: Option<u64>,
        seek_percent: Option<u8>,
        force_jpeg: bool,
    ) -> Result<Option<Self>, String> {
        let before = Self::fetch_record(file_id)?.and_then(|(t, _)| t.id);
        Self::with_generation_guard(file_id, thumbnail_size, || {
            let file = AFile::get_file_info(file_id)?.ok_or("File not found")?;
            let current = Self::fetch_record(file_id)?.and_then(|(t, _)| t.id);
            Self::get_or_create_thumb_locked(
                file_id,
                file.file_path.as_deref().unwrap_or(file_path),
                file.file_type.unwrap_or(file_type),
                file.e_orientation.unwrap_or(orientation.max(1) as u32) as i32,
                thumbnail_size,
                prefer_embedded_raw_thumbnail,
                force_regenerate && before == current,
                file.duration.map(|d| d as u64).or(known_duration),
                seek_percent,
                force_jpeg,
            )
        })
    }

    fn get_or_create_thumb_locked(
        file_id: i64,
        file_path: &str,
        file_type: i64,
        orientation: i32,
        thumbnail_size: u32,
        options: RawDisplayOptions,
        force: bool,
        duration: Option<u64>,
        seek: Option<u8>,
        force_jpeg: bool,
    ) -> Result<Option<Self>, String> {
        let accessible = Self::get_file_album_id(file_id)?.is_none_or(t_utils::album_accessible);
        if !accessible || !t_utils::content_readable(file_path) {
            return Self::fetch(file_id);
        }
        if !force
            && recent_refresh_failure(
                &refresh_failure_key("thumbnail", file_id),
                &Self::failure_version(file_id, file_path, thumbnail_size, orientation, options),
            )
            .is_some()
        {
            return Self::fetch(file_id);
        }
        if !force {
            if let Some(thumb) = Self::get_thumb_if_available(
                file_id,
                file_path,
                false,
                accessible,
            )? {
                return Ok(Some(thumb));
            }
        }
        Self::create_cache_backed_thumb_for_library(
            file_id,
            file_path,
            file_type,
            orientation,
            thumbnail_size,
            options,
            &Self::get_current_library_id(),
            duration,
            seek,
            force_jpeg,
        )
    }

    /// Generate and persist a cache-backed thumbnail without reading back or base64-encoding
    /// the cached output (used by background album scan tasks that only need completion status).
    fn store_scanned_thumb(
        file: &AFile,
        file_id: i64,
        file_path: &str,
        size: u32,
        options: RawDisplayOptions,
    ) -> Result<(), String> {
        let before_meta = fs::metadata(file_path).map_err(|e| e.to_string())?;
        if !before_meta.is_file() || t_utils::is_cloud_only(&before_meta) {
            return Ok(());
        }
        let before_sig = (before_meta.len(), before_meta.modified().ok());
        let source_mtime = t_utils::systemtime_to_timestamp(before_meta.modified().ok());

        let library_id = Self::get_current_library_id();
        let file_type = file.file_type.unwrap_or(0);
        let orientation = file.e_orientation.unwrap_or(1) as i32;
        let duration = file.duration.map(|d| d as u64);

        let mut athumb = match Self::new_for_library(
            file_id,
            file_path,
            file_type,
            orientation,
            size,
            options,
            &library_id,
            duration,
            None,
            false,
        ) {
            Ok(Some(athumb)) => athumb,
            _ => Self {
                id: None,
                file_id,
                error_code: 1,
                thumb_data: None,
                thumb_key: None,
                thumb_mtime: source_mtime,
                thumb_size: Some(size as i64),
                updated_at: Some(Self::now_ts()),
                thumb_data_base64: None,
                edit_version_id: None,
            },
        };

        let after_meta = fs::metadata(file_path).map_err(|e| e.to_string())?;
        if (after_meta.len(), after_meta.modified().ok()) != before_sig {
            return Err("Source changed during thumbnail generation".into());
        }

        if athumb.error_code == 1 {
            remember_refresh_failure(
                refresh_failure_key("thumbnail", file_id),
                Self::failure_version(file_id, file_path, size, orientation, options),
                "Thumbnail generation failed".into(),
                false,
            );
            if Self::fetch_record(file_id)?.is_some_and(|(old, _)| old.error_code == 0) {
                return Err("Thumbnail generation failed".into());
            }
            athumb.insert()?;
            return Err("Thumbnail generation failed".into());
        }

        if athumb.error_code == 0 {
            if let Ok(mut failures) = REFRESH_FAILURES
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
            {
                failures.remove(&refresh_failure_key("thumbnail", file_id));
            }
            if let (Some(data), Some(key)) = (athumb.thumb_data.as_ref(), athumb.thumb_key.as_ref())
            {
                let album_id = match file.album_id {
                    Some(id) => id,
                    None => Self::get_file_album_id(file_id)?
                        .ok_or_else(|| format!("Album not found for thumbnail file: {}", file_id))?,
                };
                Self::write_thumb_cache_bytes(&library_id, album_id, key, data)?;
                athumb.thumb_data = None;
            }
        }

        athumb.insert()?;
        Ok(())
    }

    /// delete a thumbnail from db
    pub fn delete(file_id: i64) -> Result<usize, String> {
        if let Ok(Some(key)) = Self::fetch_thumb_key(file_id) {
            let library_id = Self::get_current_library_id();
            if let Ok(Some(file)) = AFile::get_file_info(file_id) {
                if let Some(album_id) = file.album_id {
                    Self::delete_thumb_cache_for_key(&library_id, album_id, &key);
                }
            }
        }
        let conn = open_conn()?;
        let result = conn
            .execute("DELETE FROM athumbs WHERE file_id = ?1", params![file_id])
            .map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// get the thumbnail count of the folder
    pub fn get_folder_thumb_count(file_type: i64, folder_id: i64) -> Result<i64, String> {
        let conn = open_conn()?;

        let mut conditions: Vec<String> = Vec::new();
        let mut params: Vec<&dyn rusqlite::ToSql> = Vec::new();

        conditions.push("a.folder_id = ?".to_string());
        params.push(&folder_id);
        conditions.push(AFile::live_photo_companion_exclusion_condition());

        if let Some(condition) = AFile::build_browser_file_type_condition(file_type) {
            conditions.push(condition);
        }

        let mut query =
            "SELECT COUNT(b.id) FROM afiles a JOIN athumbs b ON a.id = b.file_id".to_string();
        if !conditions.is_empty() {
            query.push_str(" WHERE ");
            query.push_str(&conditions.join(" AND "));
        }

        let result = conn
            .query_row(&query, rusqlite::params_from_iter(params), |row| row.get(0))
            .map_err(|e| e.to_string())?;

        Ok(result)
    }
}

/// Define the Tag struct
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ATag {
    pub id: i64,
    pub name: String,
    pub count: Option<i64>,
    pub parent_id: Option<i64>,
    pub path: String,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ATagSelectionCount {
    pub tag_id: i64,
    pub count: i64,
}

#[derive(Debug, Serialize)]
pub struct ATagFileState {
    pub file_id: i64,
    pub has_tags: bool,
}

impl ATag {
    /// Function to construct `Self` from a database row
    fn from_row(row: &rusqlite::Row) -> Result<Self, rusqlite::Error> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            count: row.get(2)?,
            parent_id: row.get(3)?,
            path: row.get(4)?,
            source: row.get(5)?,
        })
    }

    pub fn add(name: &str, parent_id: Option<i64>) -> Result<Self, String> {
        let name = crate::t_tags::validate_name(name)?;
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        crate::t_tags::ensure_parent(&tx, parent_id)?;
        if crate::t_tags::find(&tx, name, parent_id)?.is_some() {
            return Err("A tag with this name already exists at this level".into());
        }
        tx.execute(
            "INSERT INTO atags(name,parent_id) VALUES(?1,?2)",
            params![name, parent_id],
        )
        .map_err(|e| e.to_string())?;
        let id = tx.last_insert_rowid();
        let path = crate::t_tags::path(&tx, id)?;
        crate::t_tags::clear_deleted_path(&tx, &path, parent_id.is_none())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(Self {
            id,
            name: name.into(),
            parent_id,
            path,
            count: Some(0),
            source: None,
        })
    }

    pub fn move_tag(id: i64, parent: Option<i64>) -> Result<(), String> {
        crate::t_tags::move_on(&*open_conn()?, id, parent)
    }

    /// Get all tags from the db
    pub fn get_all(sort: i64) -> Result<Vec<Self>, String> {
        let conn = open_conn()?;
        let order_clause = match sort {
            1 => "atags.name COLLATE NOCASE DESC",
            _ => "atags.name COLLATE NOCASE ASC",
        };
        let query = format!("{} SELECT atags.id,atags.name,0,atags.parent_id,paths.path,atags.source FROM atags JOIN paths ON paths.id=atags.id ORDER BY {order_clause},atags.id", crate::t_tags::PATHS);
        let mut stmt = conn.prepare(query.as_str()).map_err(|e| e.to_string())?;

        let tags_iter = stmt
            .query_map([], Self::from_row)
            .map_err(|e| e.to_string())?;

        let mut tags = Vec::new();
        for tag in tags_iter {
            tags.push(tag.map_err(|e| e.to_string())?);
        }
        Ok(tags)
    }

    /// Count visible files for every tag in one grouped query.
    pub fn get_counts() -> Result<HashMap<i64, i64>, String> {
        Self::get_counts_on(&*open_conn()?)
    }

    fn get_counts_on(conn: &Connection) -> Result<HashMap<i64, i64>, String> {
        let query = format!(
            "WITH RECURSIVE tree(root,id) AS (
                SELECT id,id FROM atags UNION ALL SELECT tree.root,t.id FROM atags t JOIN tree ON t.parent_id=tree.id)
             SELECT tree.root, COUNT(DISTINCT a.id)
             FROM tree JOIN afile_tags ft ON ft.tag_id=tree.id
             JOIN afiles a ON a.id = ft.file_id
             JOIN afolders b ON b.id = a.folder_id
             WHERE {}{} AND {}
             GROUP BY tree.root",
            AFile::live_photo_companion_exclusion_condition(),
            AFile::album_filter_sql("a"),
            AFile::search_exclusion_condition("b"),
        );
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<HashMap<_, _>, _>>()
            .map_err(|e| e.to_string())
    }

    /// Full paths disambiguate equal names in different branches.
    pub fn get_name(tag_id: i64) -> Result<String, String> {
        crate::t_tags::path(&*open_conn()?, tag_id)
    }

    /// Get all tags for a specific file
    pub fn get_tags_for_file(file_id: i64) -> Result<Vec<Self>, String> {
        let conn = open_conn()?;
        let query = format!("{} SELECT paths.id,paths.name,0,paths.parent_id,paths.path,atags.source FROM paths JOIN atags ON atags.id=paths.id WHERE paths.ancestor_id IS NULL ORDER BY paths.path COLLATE NOCASE,paths.id", crate::t_tags::FILE_PATHS);
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;

        let tags_iter = stmt
            .query_map(params![file_id], Self::from_row)
            .map_err(|e| e.to_string())?;

        let mut tags = Vec::new();
        for tag in tags_iter {
            tags.push(tag.map_err(|e| e.to_string())?);
        }
        Ok(tags)
    }

    /// Add a tag to a file.
    pub fn add_tag_to_file(file_id: i64, tag_id: i64) -> Result<(), String> {
        let conn = open_conn()?;
        conn.execute(
            "INSERT OR IGNORE INTO afile_tags (file_id, tag_id) VALUES (?1, ?2)",
            params![file_id, tag_id],
        )
        .map_err(|e| e.to_string())?;

        // Update has_tags in afiles table
        conn.execute(
            "UPDATE afiles SET has_tags = 1 WHERE id = ?1",
            params![file_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Remove a tag from a file
    pub fn remove_tag_from_file(file_id: i64, tag_id: i64) -> Result<usize, String> {
        let conn = open_conn()?;
        let result = conn
            .execute(
                "DELETE FROM afile_tags WHERE file_id = ?1 AND tag_id = ?2",
                params![file_id, tag_id],
            )
            .map_err(|e| e.to_string())?;

        // Check if the file still has any tags
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM afile_tags WHERE file_id = ?1",
                params![file_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;

        if count == 0 {
            // If no tags left, set has_tags to false
            conn.execute(
                "UPDATE afiles SET has_tags = 0 WHERE id = ?1",
                params![file_id],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(result)
    }

    pub fn get_selection_counts(file_ids: &[i64]) -> Result<Vec<ATagSelectionCount>, String> {
        if file_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "CREATE TEMP TABLE IF NOT EXISTS selected_file_ids (id INTEGER PRIMARY KEY)",
            [],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM selected_file_ids", [])
            .map_err(|e| e.to_string())?;
        populate_selected_file_ids(&tx, file_ids)?;

        let counts = {
            let mut stmt = tx
                .prepare(
                    "SELECT ft.tag_id, COUNT(*)
                     FROM afile_tags ft
                     INNER JOIN selected_file_ids selected ON selected.id = ft.file_id
                     GROUP BY ft.tag_id",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |row| {
                    Ok(ATagSelectionCount {
                        tag_id: row.get(0)?,
                        count: row.get(1)?,
                    })
                })
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };

        tx.execute("DELETE FROM selected_file_ids", [])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(counts)
    }

    pub fn apply_to_files(
        file_ids: &[i64],
        add_tag_ids: &[i64],
        remove_tag_ids: &[i64],
    ) -> Result<Vec<ATagFileState>, String> {
        if file_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut add_stmt = tx
                .prepare_cached(
                    "INSERT OR IGNORE INTO afile_tags (file_id, tag_id) VALUES (?1, ?2)",
                )
                .map_err(|e| e.to_string())?;
            let mut remove_stmt = tx
                .prepare_cached("DELETE FROM afile_tags WHERE file_id = ?1 AND tag_id = ?2")
                .map_err(|e| e.to_string())?;
            for file_id in file_ids {
                for tag_id in add_tag_ids {
                    add_stmt
                        .execute(params![file_id, tag_id])
                        .map_err(|e| e.to_string())?;
                }
                for tag_id in remove_tag_ids {
                    remove_stmt
                        .execute(params![file_id, tag_id])
                        .map_err(|e| e.to_string())?;
                }
            }
        }

        let mut states = Vec::with_capacity(file_ids.len());
        {
            let mut update_stmt = tx
                .prepare_cached(
                    "UPDATE afiles
                    SET has_tags = EXISTS (
                        SELECT 1 FROM afile_tags WHERE afile_tags.file_id = afiles.id
                    )
                    WHERE id = ?1",
                )
                .map_err(|e| e.to_string())?;
            let mut state_stmt = tx
                .prepare_cached("SELECT COALESCE(has_tags, 0) FROM afiles WHERE id = ?1")
                .map_err(|e| e.to_string())?;
            for file_id in file_ids {
                update_stmt
                    .execute(params![file_id])
                    .map_err(|e| e.to_string())?;
                let has_tags = state_stmt
                    .query_row(params![file_id], |row| row.get(0))
                    .map_err(|e| e.to_string())?;
                states.push(ATagFileState {
                    file_id: *file_id,
                    has_tags,
                });
            }
        }

        tx.commit().map_err(|e| e.to_string())?;
        Ok(states)
    }

    /// Delete a tag from the database. This will also remove all its associations with files.
    pub fn delete(tag_id: i64) -> Result<usize, String> {
        Self::delete_batch(&[tag_id])
    }

    /// Delete multiple tags and their subtrees in a single transaction.
    pub fn delete_batch(tag_ids: &[i64]) -> Result<usize, String> {
        if tag_ids.is_empty() {
            return Ok(0);
        }
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut file_ids = std::collections::HashSet::new();
        let mut deleted = 0usize;
        for &tag_id in tag_ids {
            if !tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM atags WHERE id=?1)",
                    [tag_id],
                    |row| row.get::<_, bool>(0),
                )
                .map_err(|e| e.to_string())?
            {
                continue;
            }
            crate::t_tags::remember_deleted_subtree(&tx, tag_id)?;
            {
                let mut stmt = tx
                    .prepare(&format!(
                        "{} SELECT DISTINCT ft.file_id FROM afile_tags ft JOIN descendants d ON d.id=ft.tag_id",
                        crate::t_tags::DESCENDANTS
                    ))
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map(params![tag_id], |row| row.get::<_, i64>(0))
                    .map_err(|e| e.to_string())?;
                for row in rows {
                    file_ids.insert(row.map_err(|e| e.to_string())?);
                }
            }
            deleted += tx
                .execute("DELETE FROM atags WHERE id = ?1", params![tag_id])
                .map_err(|e| e.to_string())?;
        }
        if deleted > 0 && !file_ids.is_empty() {
            let mut stmt = tx
                .prepare_cached(
                    "UPDATE afiles
                     SET has_tags = EXISTS (
                         SELECT 1 FROM afile_tags WHERE afile_tags.file_id = afiles.id
                     )
                     WHERE id = ?1",
                )
                .map_err(|e| e.to_string())?;
            for file_id in file_ids {
                stmt.execute(params![file_id]).map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(deleted)
    }

    /// Rename the node and protect all descendant paths from automatic import.
    pub fn rename(tag_id: i64, new_name: &str) -> Result<usize, String> {
        let name = crate::t_tags::validate_name(new_name)?;
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let parent: Option<i64> = tx
            .query_row("SELECT parent_id FROM atags WHERE id=?1", [tag_id], |r| {
                r.get(0)
            })
            .map_err(|e| e.to_string())?;
        if crate::t_tags::find(&tx, name, parent)?.is_some_and(|id| id != tag_id) {
            return Err("A tag with this name already exists at this level".into());
        }
        crate::t_tags::protect_subtree(&tx, tag_id)?;
        let result = tx
            .execute(
                "UPDATE atags SET name=?1 WHERE id=?2",
                params![name, tag_id],
            )
            .map_err(|e| e.to_string())?;
        crate::t_tags::clear_deleted_subtree(&tx, tag_id)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(result)
    }
}

/// Person struct for face recognition
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Person {
    pub id: i64,
    pub name: Option<String>,
    pub count: usize,
    pub thumbnail: Option<String>, // Base64 encoded face thumbnail
    pub is_named: bool,
    pub is_hidden: bool,
    pub is_pinned: bool,
    #[serde(default)]
    pub birth_date: Option<String>,
    #[serde(default)]
    pub group_names: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PersonPage {
    pub persons: Vec<Person>,
    pub has_more: bool,
    pub total: usize,
    pub visible_total: Option<usize>,
    pub selected_person_visible: Option<bool>,
}

/// One face of a file, including its pixel-space bbox and current person.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileFaceItem {
    pub face_id: i64,
    pub file_id: i64,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub confidence: f32,
    pub person_id: Option<i64>,
    pub person_name: Option<String>,
    pub is_ignored: bool,
    pub assignment_source: i32,
    pub is_cover: bool,
    pub person_face_count: usize,
    pub person_is_named: bool,
    #[serde(default)]
    pub person_birth_date: Option<String>,
    #[serde(default)]
    pub file_taken_date: Option<i64>,
}

/// State captured before a single-face correction so it can be undone within
/// five seconds without losing memberships, rejections, or cover choices.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FaceActionUndoSnapshot {
    pub face_id: i64,
    pub person_id: Option<i64>,
    pub assignment_source: i32,
    pub is_ignored: bool,
    pub cover_face_id: Option<i64>,
    pub created_person_id: Option<i64>,
    pub previous_rejection_existed: bool,
    pub previous_person: Option<FaceActionPersonSnapshot>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FaceActionPersonSnapshot {
    pub id: i64,
    pub name: Option<String>,
    pub is_named: bool,
    pub is_hidden: bool,
    pub is_pinned: bool,
    pub created_at: Option<i64>,
    pub group_ids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonSuggestion {
    pub id: i64,
    pub name: String,
    pub count: usize,
    pub thumbnail: Option<String>,
}

/// Pagination request for the People sidebar.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonPageRequest {
    pub sort: i64,
    pub offset: usize,
    pub limit: usize,
    pub search: String,
    #[serde(default)]
    pub include_hidden: bool,
    #[serde(default)]
    pub only_favorite: bool,
    #[serde(default)]
    pub group_id: Option<i64>,
    #[serde(default)]
    pub min_unnamed_faces: i64,
    pub refresh_summary: Option<PersonPageRefreshSummary>,
}

/// Aggregate data requested when refreshing the People sidebar.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonPageRefreshSummary {
    pub selected_person_id: Option<i64>,
}

/// A custom many-to-many grouping of people.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonGroup {
    pub id: i64,
    pub name: String,
    pub sort_order: i64,
    pub created_at: i64,
    pub person_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonGroupMembership {
    pub person_id: i64,
    pub group_ids: Vec<i64>,
}

fn normalize_person_group_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Person group name is required".to_string());
    }
    if name.chars().any(|character| character.is_control() || character == '\0') {
        return Err("Person group name contains invalid characters".to_string());
    }
    if name.chars().count() > 100 {
        return Err("Person group name is too long".to_string());
    }
    Ok(name.to_string())
}

fn person_group_by_id_on(conn: &Connection, group_id: i64) -> Result<PersonGroup, String> {
    conn.query_row(
        "SELECT g.id, g.name, g.sort_order, g.created_at,
                (SELECT COUNT(*) FROM person_group_members pgm WHERE pgm.group_id = g.id)
         FROM person_groups g WHERE g.id = ?1",
        [group_id],
        |row| {
            Ok(PersonGroup {
                id: row.get(0)?,
                name: row.get(1)?,
                sort_order: row.get(2)?,
                created_at: row.get(3)?,
                person_count: row.get::<_, i64>(4)? as usize,
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())?
    .ok_or_else(|| format!("Person group {} not found", group_id))
}

fn person_group_named_file_ids_on(
    conn: &Connection,
    group_id: i64,
) -> Result<Vec<i64>, String> {
    let mut statement = conn
        .prepare(
            "SELECT DISTINCT f.file_id
             FROM faces f
             JOIN persons p ON p.id = f.person_id
             JOIN person_group_members pgm ON pgm.person_id = p.id
             WHERE pgm.group_id = ?1 AND f.is_ignored = 0
               AND p.is_named = 1 AND p.name IS NOT NULL AND TRIM(p.name) <> ''
             ORDER BY f.file_id",
        )
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([group_id], |row| row.get::<_, i64>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

fn person_ids_named_file_ids_on(
    conn: &Connection,
    person_ids: &[i64],
) -> Result<Vec<i64>, String> {
    if person_ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids = serde_json::to_string(person_ids).map_err(|e| e.to_string())?;
    let mut statement = conn
        .prepare(
            "SELECT DISTINCT f.file_id
             FROM faces f JOIN persons p ON p.id = f.person_id
             WHERE f.person_id IN (SELECT value FROM json_each(?1))
               AND f.is_ignored = 0
               AND p.is_named = 1 AND p.name IS NOT NULL AND TRIM(p.name) <> ''
             ORDER BY f.file_id",
        )
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([ids], |row| row.get::<_, i64>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

fn person_group_mapped_file_ids_on(conn: &Connection) -> Result<Vec<i64>, String> {
    let mut statement = conn
        .prepare(
            "SELECT DISTINCT f.file_id
             FROM faces f
             JOIN persons p ON p.id = f.person_id
             JOIN person_group_members pgm ON pgm.person_id = p.id
             WHERE f.is_ignored = 0 AND p.is_named = 1
               AND p.name IS NOT NULL AND TRIM(p.name) <> ''
             ORDER BY f.file_id",
        )
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([], |row| row.get::<_, i64>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

impl PersonGroup {
    pub fn get_all() -> Result<Vec<PersonGroup>, String> {
        let conn = open_conn()?;
        let mut statement = conn
            .prepare(
                "SELECT g.id, g.name, g.sort_order, g.created_at, COUNT(DISTINCT pgm.person_id)
                 FROM person_groups g
                 LEFT JOIN person_group_members pgm ON pgm.group_id = g.id
                 GROUP BY g.id
                 ORDER BY g.sort_order, g.id",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok(PersonGroup {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    sort_order: row.get(2)?,
                    created_at: row.get(3)?,
                    person_count: row.get::<_, i64>(4)? as usize,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn create(name: &str) -> Result<PersonGroup, String> {
        let name = normalize_person_group_name(name)?;
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let exists: i64 = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM person_groups WHERE name = ?1 COLLATE NOCASE)",
                [&name],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if exists != 0 {
            return Err("A person group with this name already exists".to_string());
        }
        let sort_order: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM person_groups",
                [],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        let now = people_now();
        tx.execute(
            "INSERT INTO person_groups(name, sort_order, created_at) VALUES (?1, ?2, ?3)",
            params![name, sort_order, now],
        )
        .map_err(|e| e.to_string())?;
        let id = tx.last_insert_rowid();
        tx.commit().map_err(|e| e.to_string())?;
        Ok(PersonGroup {
            id,
            name,
            sort_order,
            created_at: now,
            person_count: 0,
        })
    }

    pub fn rename(group_id: i64, name: &str) -> Result<PersonGroup, String> {
        let name = normalize_person_group_name(name)?;
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        person_group_by_id_on(&tx, group_id)?;
        let conflict: i64 = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM person_groups
                 WHERE name = ?1 COLLATE NOCASE AND id != ?2)",
                params![name, group_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if conflict != 0 {
            return Err("A person group with this name already exists".to_string());
        }
        let affected_files = if person_group_mapping_is_enabled() {
            person_group_named_file_ids_on(&tx, group_id)?
        } else {
            Vec::new()
        };
        tx.execute(
            "UPDATE person_groups SET name = ?1 WHERE id = ?2",
            params![name, group_id],
        )
        .map_err(|e| e.to_string())?;
        enqueue_person_group_xmp_files(&tx, affected_files)?;
        let group = person_group_by_id_on(&tx, group_id)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(group)
    }

    pub fn delete(group_id: i64) -> Result<(), String> {
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        person_group_by_id_on(&tx, group_id)?;
        let affected_files = if person_group_mapping_is_enabled() {
            person_group_named_file_ids_on(&tx, group_id)?
        } else {
            Vec::new()
        };
        tx.execute(
            "DELETE FROM person_group_members WHERE group_id = ?1",
            [group_id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM person_groups WHERE id = ?1", [group_id])
            .map_err(|e| e.to_string())?;
        enqueue_person_group_xmp_files(&tx, affected_files)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn reorder(group_ids: &[i64]) -> Result<(), String> {
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut existing: Vec<i64> = tx
            .prepare("SELECT id FROM person_groups ORDER BY sort_order, id")
            .map_err(|e| e.to_string())?
            .query_map([], |row| row.get(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let mut ordered = Vec::new();
        for group_id in group_ids {
            if existing.contains(group_id) && !ordered.contains(group_id) {
                ordered.push(*group_id);
            }
        }
        for group_id in existing.drain(..) {
            if !ordered.contains(&group_id) {
                ordered.push(group_id);
            }
        }
        for (index, group_id) in ordered.iter().enumerate() {
            tx.execute(
                "UPDATE person_groups SET sort_order = ?1 WHERE id = ?2",
                params![index as i64, group_id],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Replace each selected person's group membership with `group_ids`.
    pub fn set_person_groups(person_ids: &[i64], group_ids: &[i64]) -> Result<(), String> {
        let mut person_ids: Vec<i64> = person_ids.iter().copied().filter(|id| *id > 0).collect();
        person_ids.sort_unstable();
        person_ids.dedup();
        if person_ids.is_empty() {
            return Ok(());
        }
        let mut group_ids: Vec<i64> = group_ids.iter().copied().filter(|id| *id > 0).collect();
        group_ids.sort_unstable();
        group_ids.dedup();
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        for person_id in &person_ids {
            let exists: i64 = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM persons WHERE id = ?1)",
                    [person_id],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            if exists == 0 {
                return Err(format!("Person {} not found", person_id));
            }
        }
        for group_id in &group_ids {
            let exists: i64 = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM person_groups WHERE id = ?1)",
                    [group_id],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            if exists == 0 {
                return Err(format!("Person group {} not found", group_id));
            }
        }
        let affected_files = if person_group_mapping_is_enabled() {
            person_ids_named_file_ids_on(&tx, &person_ids)?
        } else {
            Vec::new()
        };
        let now = people_now();
        for person_id in &person_ids {
            tx.execute(
                "DELETE FROM person_group_members WHERE person_id = ?1",
                [person_id],
            )
            .map_err(|e| e.to_string())?;
            for group_id in &group_ids {
                tx.execute(
                    "INSERT OR IGNORE INTO person_group_members(group_id, person_id, created_at)
                     VALUES (?1, ?2, ?3)",
                    params![group_id, person_id, now],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        enqueue_person_group_xmp_files(&tx, affected_files)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn memberships(person_ids: &[i64]) -> Result<Vec<PersonGroupMembership>, String> {
        let mut person_ids: Vec<i64> = person_ids.iter().copied().filter(|id| *id > 0).collect();
        person_ids.sort_unstable();
        person_ids.dedup();
        if person_ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids = serde_json::to_string(&person_ids).map_err(|e| e.to_string())?;
        let conn = open_conn()?;
        let mut by_person: HashMap<i64, Vec<i64>> = person_ids
            .iter()
            .map(|person_id| (*person_id, Vec::new()))
            .collect();
        let mut statement = conn
            .prepare(
                "SELECT person_id, group_id FROM person_group_members
                 WHERE person_id IN (SELECT value FROM json_each(?1))
                 ORDER BY person_id, group_id",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([ids], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (person_id, group_id) = row.map_err(|e| e.to_string())?;
            if let Some(groups) = by_person.get_mut(&person_id) {
                groups.push(group_id);
            }
        }
        Ok(person_ids
            .into_iter()
            .map(|person_id| PersonGroupMembership {
                person_id,
                group_ids: by_person.remove(&person_id).unwrap_or_default(),
            })
            .collect())
    }
}

fn people_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn parse_face_embedding(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return None;
    }
    let mut values: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect();
    let norm: f32 = values.iter().map(|value| value * value).sum::<f32>().sqrt();
    if !norm.is_finite() || norm <= f32::EPSILON {
        return None;
    }
    for value in &mut values {
        *value /= norm;
    }
    Some(values)
}

fn face_embedding_bytes(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn person_centroid_from_faces_on(
    conn: &Connection,
    person_id: i64,
) -> Result<(Option<Vec<f32>>, i64), String> {
    let mut stmt = conn
        .prepare(
            "SELECT embedding FROM faces
             WHERE person_id = ?1 AND is_ignored = 0 ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([person_id], |row| row.get::<_, Option<Vec<u8>>>(0))
        .map_err(|e| e.to_string())?;
    let mut sum: Option<Vec<f32>> = None;
    let mut count = 0i64;
    for row in rows {
        let bytes = row.map_err(|e| e.to_string())?;
        let Some(embedding) = bytes.as_deref().and_then(parse_face_embedding) else {
            continue;
        };
        match sum.as_mut() {
            Some(acc) if acc.len() == embedding.len() => {
                for (value, added) in acc.iter_mut().zip(embedding.iter()) {
                    *value += *added;
                }
            }
            Some(_) => continue,
            None => sum = Some(embedding.clone()),
        }
        count += 1;
    }
    let centroid = match sum {
        Some(mut values) => {
            let norm: f32 = values.iter().map(|value| value * value).sum::<f32>().sqrt();
            if norm.is_finite() && norm > f32::EPSILON {
                for value in &mut values {
                    *value /= norm;
                }
                Some(values)
            } else {
                None
            }
        }
        None => None,
    };
    Ok((centroid, count))
}

fn recompute_person_centroid_on(conn: &Connection, person_id: i64) -> Result<(), String> {
    let (centroid, count) = person_centroid_from_faces_on(conn, person_id)?;
    let bytes = centroid.as_deref().map(face_embedding_bytes);
    conn.execute(
        "UPDATE persons SET centroid = ?1, centroid_count = ?2, updated_at = ?3
         WHERE id = ?4",
        params![bytes, count, people_now(), person_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn best_cover_face_on(conn: &Connection, person_id: i64) -> Result<Option<i64>, String> {
    conn.query_row(
        "SELECT id FROM faces
         WHERE person_id = ?1 AND is_ignored = 0
         ORDER BY quality_score DESC,
                  (json_extract(bbox, '$.width') * json_extract(bbox, '$.height')) DESC,
                  id ASC
         LIMIT 1",
        [person_id],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}

fn cleanup_empty_unnamed_on(conn: &Connection) -> Result<usize, String> {
    let has_persons = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'persons')",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap_or(0)
        != 0;
    let has_faces = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'faces')",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap_or(0)
        != 0;
    if !has_persons || !has_faces {
        return Ok(0);
    }
    let has_is_ignored = crate::metadata::xmp::table_has_columns(conn, "faces", &["is_ignored"])
        .unwrap_or(false);
    let sql = if has_is_ignored {
        "DELETE FROM persons
         WHERE is_named = 0
           AND NOT EXISTS (
               SELECT 1 FROM faces f
               WHERE f.person_id = persons.id AND f.is_ignored = 0
           )"
    } else {
        "DELETE FROM persons
         WHERE is_named = 0
           AND NOT EXISTS (SELECT 1 FROM faces f WHERE f.person_id = persons.id)"
    };
    conn.execute(sql, []).map_err(|e| e.to_string())
}

fn table_exists_on(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get::<_, i64>(0),
    )
    .unwrap_or(0)
        != 0
}

fn person_ids_for_file_on(conn: &Connection, file_id: i64) -> Result<HashSet<i64>, String> {
    if !table_exists_on(conn, "faces") {
        return Ok(HashSet::new());
    }
    let mut stmt = conn
        .prepare_cached("SELECT DISTINCT person_id FROM faces WHERE file_id = ?1 AND person_id IS NOT NULL")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([file_id], |row| row.get::<_, i64>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<HashSet<_>, _>>()
        .map_err(|e| e.to_string())
}

fn person_ids_for_folder_on(conn: &Connection, folder_id: i64) -> Result<HashSet<i64>, String> {
    if !table_exists_on(conn, "faces") {
        return Ok(HashSet::new());
    }
    let mut stmt = conn
        .prepare_cached(
            "SELECT DISTINCT f.person_id
             FROM faces f
             JOIN afiles a ON a.id = f.file_id
             WHERE a.folder_id = ?1 AND f.person_id IS NOT NULL",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([folder_id], |row| row.get::<_, i64>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<HashSet<_>, _>>()
        .map_err(|e| e.to_string())
}

fn person_ids_for_album_on(conn: &Connection, album_id: i64) -> Result<HashSet<i64>, String> {
    if !table_exists_on(conn, "faces") {
        return Ok(HashSet::new());
    }
    let mut stmt = conn
        .prepare_cached(
            "SELECT DISTINCT f.person_id
             FROM faces f
             JOIN afiles a ON a.id = f.file_id
             JOIN afolders fd ON fd.id = a.folder_id
             WHERE fd.album_id = ?1 AND f.person_id IS NOT NULL",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([album_id], |row| row.get::<_, i64>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<HashSet<_>, _>>()
        .map_err(|e| e.to_string())
}

fn person_ids_for_unseen_in_album_on(
    conn: &Connection,
    album_id: i64,
    current_scan_time: i64,
    scan_predicate: &str,
) -> Result<HashSet<i64>, String> {
    if !table_exists_on(conn, "faces") {
        return Ok(HashSet::new());
    }
    let query = format!(
        "SELECT DISTINCT f.person_id
         FROM faces f
         JOIN afiles a ON a.id = f.file_id
         WHERE COALESCE(a.last_scan_time, 0) < ?1
           AND a.folder_id IN (SELECT id FROM afolders WHERE album_id = ?2)
           AND {}
           AND f.person_id IS NOT NULL",
        scan_predicate
    );
    let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![current_scan_time, album_id], |row| row.get::<_, i64>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<HashSet<_>, _>>()
        .map_err(|e| e.to_string())
}

/// Reconcile only the specific `persons` rows affected by a file/folder/album
/// deletion or face invalidation. Avoids full-table scans when deleting items
/// that have no assigned faces.
fn reconcile_affected_persons_on(
    conn: &Connection,
    affected_person_ids: &HashSet<i64>,
) -> Result<Vec<i64>, String> {
    if affected_person_ids.is_empty()
        || !table_exists_on(conn, "persons")
        || !table_exists_on(conn, "faces")
    {
        return Ok(Vec::new());
    }

    let has_person_cols = crate::metadata::xmp::table_has_columns(
        conn,
        "persons",
        &["is_named", "cover_face_id", "thumbnail", "centroid", "centroid_count", "updated_at"],
    )
    .unwrap_or(false);
    let has_face_cols = crate::metadata::xmp::table_has_columns(
        conn,
        "faces",
        &["id", "file_id", "person_id", "is_ignored", "embedding", "bbox", "quality_score"],
    )
    .unwrap_or(false);
    if !has_person_cols || !has_face_cols {
        cleanup_empty_unnamed_on(conn)?;
        return Ok(Vec::new());
    }

    let now = people_now();
    let mut needs_thumbnail = Vec::new();
    for &person_id in affected_person_ids {
        let Some((is_named, cover_face_id)) = conn
            .query_row(
                "SELECT is_named, cover_face_id FROM persons WHERE id = ?1",
                [person_id],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?
        else {
            continue;
        };

        let has_remaining_face = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM faces WHERE person_id = ?1 AND is_ignored = 0)",
                [person_id],
                |row| row.get::<_, i64>(0),
            )
            .map_err(|e| e.to_string())?
            != 0;

        if !has_remaining_face {
            if is_named == 0 {
                conn.execute("DELETE FROM persons WHERE id = ?1", [person_id])
                    .map_err(|e| e.to_string())?;
            } else {
                conn.execute(
                    "UPDATE persons
                     SET cover_face_id = NULL, thumbnail = NULL,
                         centroid = NULL, centroid_count = 0, updated_at = ?1
                     WHERE id = ?2",
                    params![now, person_id],
                )
                .map_err(|e| e.to_string())?;
            }
            continue;
        }

        recompute_person_centroid_on(conn, person_id)?;
        let cover_valid = match cover_face_id {
            Some(fid) => {
                conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM faces
                     WHERE id = ?1 AND person_id = ?2 AND is_ignored = 0)",
                    params![fid, person_id],
                    |row| row.get::<_, i64>(0),
                )
                .map_err(|e| e.to_string())?
                    != 0
            }
            None => false,
        };
        if !cover_valid {
            let best = best_cover_face_on(conn, person_id)?;
            conn.execute(
                "UPDATE persons SET cover_face_id = ?1, thumbnail = NULL, updated_at = ?2
                 WHERE id = ?3",
                params![best, now, person_id],
            )
            .map_err(|e| e.to_string())?;
            if best.is_some() {
                needs_thumbnail.push(person_id);
            }
        }
    }

    Ok(needs_thumbnail)
}

/// Full-table reconciliation of `persons` used during `Face::reconcile_existing_faces`.
/// Cleans empty unnamed people, recomputes stale centroids, clears cached covers
/// and thumbnails on empty named people, and backfills/reselects covers (including
/// auto-clustered people whose `cover_face_id` was previously `NULL`).
fn reconcile_persons_with_changes_on(conn: &Connection) -> Result<(Vec<i64>, bool), String> {
    if !table_exists_on(conn, "persons") || !table_exists_on(conn, "faces") {
        return Ok((Vec::new(), false));
    }

    let mut changed = cleanup_empty_unnamed_on(conn)? > 0;

    let has_person_cols = crate::metadata::xmp::table_has_columns(
        conn,
        "persons",
        &["cover_face_id", "thumbnail", "centroid", "centroid_count", "updated_at"],
    )
    .unwrap_or(false);
    let has_face_cols = crate::metadata::xmp::table_has_columns(
        conn,
        "faces",
        &["id", "file_id", "person_id", "is_ignored", "embedding", "bbox", "quality_score"],
    )
    .unwrap_or(false);
    if !has_person_cols || !has_face_cols {
        return Ok((Vec::new(), changed));
    }

    let stale_centroid_ids: Vec<i64> = {
        let mut stmt = conn
            .prepare(
                "SELECT p.id
                 FROM persons p
                 WHERE p.centroid_count != (
                     SELECT COUNT(*) FROM faces f
                     WHERE f.person_id = p.id
                       AND f.is_ignored = 0
                       AND f.embedding IS NOT NULL
                 )
                    OR (p.centroid IS NOT NULL AND NOT EXISTS (
                        SELECT 1 FROM faces f
                        WHERE f.person_id = p.id
                          AND f.is_ignored = 0
                          AND f.embedding IS NOT NULL
                    ))",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    if !stale_centroid_ids.is_empty() {
        changed = true;
    }
    for person_id in stale_centroid_ids {
        recompute_person_centroid_on(conn, person_id)?;
    }

    let now = people_now();
    let cleared_empty_covers = conn
        .execute(
            "UPDATE persons
             SET cover_face_id = NULL, thumbnail = NULL, updated_at = ?1
             WHERE (cover_face_id IS NOT NULL OR thumbnail IS NOT NULL)
               AND NOT EXISTS (
                   SELECT 1 FROM faces f
                   WHERE f.person_id = persons.id AND f.is_ignored = 0
               )",
            params![now],
        )
        .map_err(|e| e.to_string())?;
    if cleared_empty_covers > 0 {
        changed = true;
    }

    // Reselect covers when cover_face_id points to a deleted/invalid face OR
    // is NULL (which auto-clustered people previously left unset even after
    // caching a thumbnail, hiding deleted-cover staleness).
    let stale_cover_ids: Vec<i64> = {
        let mut stmt = conn
            .prepare(
                "SELECT p.id
                 FROM persons p
                 WHERE (
                     p.cover_face_id IS NOT NULL
                     AND NOT EXISTS (
                         SELECT 1 FROM faces f
                         WHERE f.id = p.cover_face_id
                           AND f.person_id = p.id
                           AND f.is_ignored = 0
                     )
                 ) OR (
                     p.cover_face_id IS NULL
                     AND EXISTS (
                         SELECT 1 FROM faces f
                         WHERE f.person_id = p.id AND f.is_ignored = 0
                     )
                 )",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };

    let mut needs_thumbnail = Vec::with_capacity(stale_cover_ids.len());
    for person_id in stale_cover_ids {
        changed = true;
        let best = best_cover_face_on(conn, person_id)?;
        conn.execute(
            "UPDATE persons SET cover_face_id = ?1, thumbnail = NULL, updated_at = ?2
             WHERE id = ?3",
            params![best, now, person_id],
        )
        .map_err(|e| e.to_string())?;
        if best.is_some() {
            needs_thumbnail.push(person_id);
        }
    }

    Ok((needs_thumbnail, changed))
}

fn refresh_person_thumbnails(person_ids: Vec<i64>) {
    for person_id in person_ids {
        let _ = Person::update_thumbnail(person_id);
    }
}

/// Re-pick a cover if it was one of the faces that left the person, or if
/// the stored cover no longer belongs to a visible face of this person.
fn reselect_cover_on(
    conn: &Connection,
    person_id: i64,
    removed_or_changed: &HashSet<i64>,
) -> Result<bool, String> {
    let cover: Option<i64> = conn
        .query_row(
            "SELECT cover_face_id FROM persons WHERE id = ?1",
            [person_id],
            |row| row.get::<_, Option<i64>>(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .flatten();
    let Some(cover_face_id) = cover else {
        return Ok(false);
    };
    let still_valid = !removed_or_changed.contains(&cover_face_id)
        && conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM faces
                 WHERE id = ?1 AND person_id = ?2 AND is_ignored = 0)",
                params![cover_face_id, person_id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0)
            != 0;
    if still_valid {
        return Ok(false);
    }
    let best = best_cover_face_on(conn, person_id)?;
    conn.execute(
        "UPDATE persons SET cover_face_id = ?1, updated_at = ?2 WHERE id = ?3",
        params![best, people_now(), person_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(true)
}

fn person_by_id_on(conn: &Connection, person_id: i64) -> Result<Person, String> {
    conn.query_row(
        "SELECT p.id, p.name,
                (SELECT COUNT(DISTINCT f.file_id) FROM faces f
                 WHERE f.person_id = p.id AND f.is_ignored = 0),
                p.thumbnail, p.is_named, p.is_hidden, p.is_pinned, p.birth_date,
                COALESCE((SELECT group_concat(name, char(31)) FROM (
                    SELECT g.name FROM person_group_members m
                    JOIN person_groups g ON g.id = m.group_id
                    WHERE m.person_id = p.id ORDER BY g.sort_order ASC, g.id ASC
                )), '')
         FROM persons p WHERE p.id = ?1",
        [person_id],
        |row| {
            let thumbnail: Option<Vec<u8>> = row.get(3)?;
            let raw_groups: String = row.get(8)?;
            let group_names = if raw_groups.is_empty() {
                Vec::new()
            } else {
                raw_groups.split('\x1f').map(str::to_string).collect()
            };
            Ok(Person {
                id: row.get(0)?,
                name: row.get(1)?,
                count: row.get::<_, i64>(2)? as usize,
                thumbnail: thumbnail
                    .as_ref()
                    .map(|data| general_purpose::STANDARD.encode(data)),
                is_named: row.get::<_, i64>(4)? != 0,
                is_hidden: row.get::<_, i64>(5)? != 0,
                is_pinned: row.get::<_, i64>(6)? != 0,
                birth_date: row.get(7)?,
                group_names,
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())?
    .ok_or_else(|| format!("Person {} not found", person_id))
}

fn rewrite_person_rule_value(
    value: &JsonValue,
    source_ids: &HashSet<i64>,
    target_id: i64,
) -> Option<JsonValue> {
    let person_id = if let Some(id) = value.as_i64() {
        id
    } else {
        value.as_str()?.trim().parse::<i64>().ok()?
    };
    if !source_ids.contains(&person_id) {
        return None;
    }
    Some(if value.is_string() {
        JsonValue::String(target_id.to_string())
    } else {
        JsonValue::from(target_id)
    })
}

/// Rewrite Smart Album person rules after a merge. Returns the number of
/// rewritten rules. Kept free of config I/O so it can be unit tested.
pub(crate) fn rewrite_smart_album_person_rules(
    state: &mut t_config::LibraryState,
    source_ids: &[i64],
    target_id: i64,
) -> usize {
    let sources: HashSet<i64> = source_ids
        .iter()
        .copied()
        .filter(|id| *id != target_id)
        .collect();
    if sources.is_empty() {
        return 0;
    }
    let now = people_now();
    let mut rewritten = 0usize;
    for album in &mut state.smart_albums {
        let mut album_changed = false;
        for rule in &mut album.query.rules {
            if rule.field != "person" {
                continue;
            }
            if let Some(value) = rewrite_person_rule_value(&rule.value, &sources, target_id) {
                rule.value = value;
                album_changed = true;
                rewritten += 1;
            }
        }
        if album_changed {
            album.updated_at = now;
        }
    }
    rewritten
}

fn sync_smart_album_rules_after_merge(source_ids: &[i64], target_id: i64) -> Result<(), String> {
    let library_id = t_config::current_library_id()?;
    let mut state = match t_config::get_library_state(&library_id) {
        Ok(state) => state,
        // Isolated tests and headless callers may not have a config entry for
        // the library; there are no Smart Album rules to rewrite in that case.
        Err(error) if error.contains("Library not found") => return Ok(()),
        Err(error) => return Err(error),
    };
    if rewrite_smart_album_person_rules(&mut state, source_ids, target_id) > 0 {
        t_config::save_library_state(&library_id, state)?;
    }
    Ok(())
}

fn person_group_mapping_is_enabled() -> bool {
    crate::metadata::xmp::is_person_group_xmp_mapping_enabled()
}

fn person_group_xmp_mask() -> i32 {
    if person_group_mapping_is_enabled() {
        crate::metadata::schema::CatalogField::Tags.mask()
    } else {
        0
    }
}

fn enqueue_xmp_files(
    conn: &Connection,
    file_ids: impl IntoIterator<Item = i64>,
    mask: i32,
) -> Result<(), String> {
    let mut ids: Vec<i64> = file_ids.into_iter().filter(|id| *id > 0).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() || mask == 0 {
        return Ok(());
    }
    // Minimal test catalogs may not initialize the XMP queue; a real catalog
    // always has it after create_db/initialize.
    let has_queue = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master
             WHERE type='table' AND name='axmp_write_queue')",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap_or(0)
        != 0;
    if !has_queue {
        return Ok(());
    }
    crate::metadata::xmp::writeback::enqueue_files(
        conn,
        &ids,
        mask,
    )
}

fn enqueue_people_xmp_files(
    conn: &Connection,
    file_ids: impl IntoIterator<Item = i64>,
) -> Result<(), String> {
    enqueue_xmp_files(
        conn,
        file_ids,
        crate::metadata::schema::FACE_REGION_BIT | person_group_xmp_mask(),
    )
}

fn enqueue_person_group_xmp_files(
    conn: &Connection,
    file_ids: impl IntoIterator<Item = i64>,
) -> Result<(), String> {
    enqueue_xmp_files(conn, file_ids, person_group_xmp_mask())
}

pub(crate) fn enqueue_all_person_group_mapping_files() -> Result<(), String> {
    let conn = open_conn()?;
    let file_ids = person_group_mapped_file_ids_on(&conn)?;
    enqueue_xmp_files(
        &conn,
        file_ids,
        crate::metadata::schema::CatalogField::Tags.mask(),
    )
}

fn face_file_ids_for_person(conn: &Connection, person_id: i64) -> Result<Vec<i64>, String> {
    let mut statement = conn
        .prepare("SELECT DISTINCT file_id FROM faces WHERE person_id = ?1 ORDER BY file_id")
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([person_id], |row| row.get::<_, i64>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

fn manual_person_id_on(
    conn: &Connection,
    target_person_id: Option<i64>,
    new_name: Option<&str>,
    now: i64,
) -> Result<i64, String> {
    if let Some(person_id) = target_person_id.filter(|person_id| *person_id > 0) {
        let exists: i64 = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM persons WHERE id = ?1)",
                [person_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if exists == 0 {
            return Err(format!("Person {} not found", person_id));
        }
        return Ok(person_id);
    }
    let name = new_name.unwrap_or_default().trim();
    if name.is_empty() {
        return Err("A target person or new name is required".to_string());
    }
    let existing: Option<i64> = conn
        .query_row(
            "SELECT id FROM persons
             WHERE name IS NOT NULL AND TRIM(name) = ?1 COLLATE NOCASE
             ORDER BY is_named DESC, id LIMIT 1",
            [name],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(person_id) = existing {
        conn.execute(
            "UPDATE persons SET is_named = 1, updated_at = ?1 WHERE id = ?2",
            params![now, person_id],
        )
        .map_err(|e| e.to_string())?;
        return Ok(person_id);
    }
    conn.execute(
        "INSERT INTO persons (name, created_at, is_named, updated_at)
         VALUES (?1, ?2, 1, ?2)",
        params![name, now],
    )
    .map_err(|e| e.to_string())?;
    Ok(conn.last_insert_rowid())
}

#[derive(Deserialize)]
struct FaceBBoxWithConfidence {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    #[serde(default)]
    confidence: f32,
}

impl Person {
    /// Set or clear a person's birth date (`YYYY`, `YYYY-MM`, or `YYYY-MM-DD`).
    /// Stored locally in SQLite only; never written to XMP sidecars.
    pub fn set_birth_date(person_id: i64, birth_date: Option<&str>) -> Result<usize, String> {
        let normalized = match birth_date.map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(value) => {
                let max_year = chrono::Datelike::year(&chrono::Utc::now());
                let parts: Vec<&str> = value.split('-').collect();
                let valid = match parts.as_slice() {
                    [y] => y.len() == 4 && y.parse::<i32>().is_ok_and(|yr| (1900..=max_year).contains(&yr)),
                    [y, m] => {
                        y.len() == 4
                            && y.parse::<i32>().is_ok_and(|yr| (1900..=max_year).contains(&yr))
                            && m.len() == 2
                            && m.parse::<u32>().is_ok_and(|mo| (1..=12).contains(&mo))
                    }
                    [y, m, d] => {
                        y.len() == 4
                            && y.parse::<i32>().is_ok_and(|yr| (1900..=max_year).contains(&yr))
                            && m.len() == 2
                            && m.parse::<u32>().is_ok_and(|mo| (1..=12).contains(&mo))
                            && d.len() == 2
                            && d.parse::<u32>().is_ok_and(|dy| (1..=31).contains(&dy))
                    }
                    _ => false,
                };
                if !valid {
                    return Err(format!("Invalid birth_date format: {value}"));
                }
                Some(value.to_string())
            }
        };
        let conn = open_conn()?;
        let now = chrono::Utc::now().timestamp();
        conn.execute(
            "UPDATE persons SET birth_date = ?1, updated_at = ?2 WHERE id = ?3",
            params![normalized, now, person_id],
        )
        .map_err(|e| e.to_string())
    }

    /// Get all persons with face counts and pre-stored thumbnail
    /// Optimized: single query, no runtime image processing
    pub fn get_all(sort: i64) -> Result<Vec<Self>, String> {
        let conn = open_conn()?;
        let visible_file_conditions = format!(
            "{} AND {} AND {}",
            AFile::album_filter_sql("a"),
            AFile::search_exclusion_condition("b"),
            AFile::live_photo_companion_exclusion_condition(),
        );

        // Single query with JOIN for visible face count, directly fetch pre-stored thumbnail
        let order_clause = match sort {
            1 => "p.is_pinned DESC, p.name DESC",
            2 => "p.is_pinned DESC, count ASC, p.name ASC",
            3 => "p.is_pinned DESC, count DESC, p.name ASC",
            _ => "p.is_pinned DESC, p.name ASC",
        };
        let query = format!(
            "SELECT p.id, p.name, COUNT(DISTINCT a.id) as count, p.thumbnail,
                    p.is_named, p.is_hidden, p.is_pinned, p.birth_date,
                    COALESCE((SELECT group_concat(name, char(31)) FROM (
                        SELECT g.name FROM person_group_members m
                        JOIN person_groups g ON g.id = m.group_id
                        WHERE m.person_id = p.id ORDER BY g.sort_order ASC, g.id ASC
                    )), '')
             FROM persons p
             JOIN faces f ON f.person_id = p.id AND f.is_ignored = 0
             JOIN afiles a ON a.id = f.file_id
             JOIN afolders b ON b.id = a.folder_id
             WHERE 1 = 1{}
             GROUP BY p.id
             ORDER BY {}",
            visible_file_conditions,
            order_clause,
        );
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;

        let persons_iter = stmt
            .query_map([], |row| {
                let thumb_data: Option<Vec<u8>> = row.get(3)?;
                let thumbnail = thumb_data
                    .as_ref()
                    .map(|data| general_purpose::STANDARD.encode(data));
                Ok(Self {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    count: row.get::<_, i64>(2)? as usize,
                    thumbnail,
                    is_named: row.get::<_, i64>(4)? != 0,
                    is_hidden: row.get::<_, i64>(5)? != 0,
                    is_pinned: row.get::<_, i64>(6)? != 0,
                    birth_date: row.get(7)?,
                    group_names: {
                        let raw: String = row.get(8)?;
                        if raw.is_empty() {
                            Vec::new()
                        } else {
                            raw.split('\x1f').map(str::to_string).collect()
                        }
                    },
                })
            })
            .map_err(|e| e.to_string())?;

        let mut persons = Vec::new();
        for person_result in persons_iter {
            persons.push(person_result.map_err(|e| e.to_string())?);
        }

        Ok(persons)
    }

    /// Get a single person's face thumbnail by id (Base64).
    /// Prefers the pre-stored thumbnail; generates it on-the-fly if missing.
    pub fn get_thumbnail(person_id: i64) -> Result<Option<String>, String> {
        let conn = open_conn()?;

        // Prefer the pre-stored thumbnail.
        let stored: Option<Vec<u8>> = conn
            .query_row(
                "SELECT thumbnail FROM persons WHERE id = ?1",
                params![person_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        if let Some(data) = stored {
            return Ok(Some(general_purpose::STANDARD.encode(data)));
        }

        // Fallback: generate from the person's best face (e.g. the thumbnail
        // was never computed during clustering, or the cover file was missing).
        let cover_face_id: Option<i64> = conn
            .query_row(
                "SELECT cover_face_id FROM persons WHERE id = ?1",
                params![person_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();

        let resolved_cover = cover_face_id.or_else(|| best_cover_face_on(&conn, person_id).ok().flatten());
        let generated = Self::generate_thumbnail(&conn, person_id, resolved_cover)?;
        if let Some(data) = &generated {
            let _ = conn.execute(
                "UPDATE persons SET thumbnail = ?1, cover_face_id = COALESCE(cover_face_id, ?2) WHERE id = ?3",
                params![data, resolved_cover, person_id],
            );
        }
        Ok(generated.map(|data| general_purpose::STANDARD.encode(data)))
    }

    pub fn get_page(request: &PersonPageRequest) -> Result<PersonPage, String> {
        let conn = open_conn()?;
        let limit = request.limit.clamp(1, 100);
        let search = request.search.trim();
        let search_pattern = format!(
            "%{}%",
            search
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let visible_file_conditions = format!(
            "{} AND {} AND {}",
            AFile::album_filter_sql("a"),
            AFile::search_exclusion_condition("b"),
            AFile::live_photo_companion_exclusion_condition(),
        );
        let hidden_condition = if request.include_hidden {
            "1 = 1"
        } else {
            "p.is_hidden = 0"
        };
        let favorite_condition = if request.only_favorite {
            "p.is_pinned = 1"
        } else {
            "1 = 1"
        };
        let group_condition = request
            .group_id
            .filter(|group_id| *group_id > 0)
            .map(|group_id| {
                format!(
                    "p.id IN (SELECT person_id FROM person_group_members WHERE group_id = {group_id})"
                )
            })
            .unwrap_or_else(|| "1 = 1".to_string());
        let min_unnamed_condition = if request.min_unnamed_faces > 1 {
            format!(
                "(p.is_named = 1 OR (SELECT COUNT(DISTINCT f.file_id) FROM faces f JOIN afiles a ON a.id = f.file_id JOIN afolders b ON b.id = a.folder_id WHERE f.person_id = p.id AND f.is_ignored = 0{}) >= {})",
                visible_file_conditions,
                request.min_unnamed_faces,
            )
        } else {
            "1 = 1".to_string()
        };
        let visible_person_condition = format!(
            "EXISTS (SELECT 1 FROM faces f JOIN afiles a ON a.id = f.file_id JOIN afolders b ON b.id = a.folder_id WHERE f.person_id = p.id AND f.is_ignored = 0{}) AND {hidden_condition} AND {favorite_condition} AND {min_unnamed_condition}",
            visible_file_conditions,
        );
        let total: i64 = conn
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM persons p WHERE (?1 = '' OR COALESCE(p.name, '') LIKE ?2 ESCAPE '\\' COLLATE NOCASE) AND {visible_person_condition} AND {group_condition}"
                ),
                params![search, search_pattern],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        let visible_total = if request.refresh_summary.is_some() {
            if search.is_empty() {
                Some(total as usize)
            } else {
                Some(
                    conn.query_row(
                        &format!("SELECT COUNT(*) FROM persons p WHERE {visible_person_condition} AND {group_condition}"),
                        [],
                        |row| row.get::<_, i64>(0),
                    )
                    .map_err(|e| e.to_string())? as usize,
                )
            }
        } else {
            None
        };
        let selected_person_visible = request.refresh_summary.as_ref()
            .and_then(|summary| summary.selected_person_id)
            .map(|person_id| {
                conn.query_row(
                    &format!(
                        "SELECT EXISTS(SELECT 1 FROM persons p WHERE p.id = ?1 AND {visible_person_condition} AND {group_condition})"
                    ),
                    params![person_id],
                    |row| row.get::<_, i64>(0),
                )
                .map(|visible| visible != 0)
                .map_err(|e| e.to_string())
            })
            .transpose()?;
        let name_asc = "rtrim(COALESCE(p.name, ''), '0123456789') COLLATE NOCASE ASC, CAST(substr(COALESCE(p.name, ''), length(rtrim(COALESCE(p.name, ''), '0123456789')) + 1) AS INTEGER) ASC, p.name ASC, p.id ASC";
        let name_desc = "rtrim(COALESCE(p.name, ''), '0123456789') COLLATE NOCASE DESC, CAST(substr(COALESCE(p.name, ''), length(rtrim(COALESCE(p.name, ''), '0123456789')) + 1) AS INTEGER) DESC, p.name DESC, p.id ASC";
        let sort_clause = match request.sort {
            1 => name_desc,
            2 => "count ASC, p.name ASC, p.id ASC",
            3 => "count DESC, p.name ASC, p.id ASC",
            _ => name_asc,
        };
        let order_clause = sort_clause;
        let having_clause = if request.min_unnamed_faces > 1 {
            format!("HAVING p.is_named = 1 OR COUNT(DISTINCT a.id) >= {}", request.min_unnamed_faces)
        } else {
            String::new()
        };
        let query = format!(
            "SELECT p.id, p.name, COUNT(DISTINCT a.id) as count, p.thumbnail,
                    p.is_named, p.is_hidden, p.is_pinned, p.birth_date,
                    COALESCE((SELECT group_concat(name, char(31)) FROM (
                        SELECT g.name FROM person_group_members m
                        JOIN person_groups g ON g.id = m.group_id
                        WHERE m.person_id = p.id ORDER BY g.sort_order ASC, g.id ASC
                    )), '')
             FROM persons p
             JOIN faces f ON f.person_id = p.id AND f.is_ignored = 0
             JOIN afiles a ON a.id = f.file_id
             JOIN afolders b ON b.id = a.folder_id
             WHERE (?1 = '' OR COALESCE(p.name, '') LIKE ?2 ESCAPE '\\' COLLATE NOCASE) AND {hidden_condition} AND {favorite_condition}{} AND {group_condition}
             GROUP BY p.id
             {having_clause}
             ORDER BY {order_clause}
             LIMIT ?3 OFFSET ?4",
            visible_file_conditions,
        );
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let persons_iter = stmt
            .query_map(params![search, search_pattern, (limit + 1) as i64, request.offset as i64], |row| {
                let thumb_data: Option<Vec<u8>> = row.get(3)?;
                Ok(Self {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    count: row.get::<_, i64>(2)? as usize,
                    thumbnail: thumb_data
                        .as_ref()
                        .map(|data| general_purpose::STANDARD.encode(data)),
                    is_named: row.get::<_, i64>(4)? != 0,
                    is_hidden: row.get::<_, i64>(5)? != 0,
                    is_pinned: row.get::<_, i64>(6)? != 0,
                    birth_date: row.get(7)?,
                    group_names: {
                        let raw: String = row.get(8)?;
                        if raw.is_empty() {
                            Vec::new()
                        } else {
                            raw.split('\x1f').map(str::to_string).collect()
                        }
                    },
                })
            })
            .map_err(|e| e.to_string())?;

        let mut persons = persons_iter
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let has_more = persons.len() > limit;
        if has_more {
            persons.pop();
        }

        Ok(PersonPage {
            persons,
            has_more,
            total: total as usize,
            visible_total,
            selected_person_visible,
        })
    }

    /// Generate thumbnail for a person from their cover face or best quality face
    /// Returns the thumbnail as JPEG bytes
    fn generate_thumbnail(
        conn: &Connection,
        person_id: i64,
        cover_face_id: Option<i64>,
    ) -> Result<Option<Vec<u8>>, String> {
        // 1. Determine which face to use
        let get_best_face = || -> Result<i64, String> {
            best_cover_face_on(conn, person_id)?
                .ok_or_else(|| "Person has no usable face".to_string())
        };

        let face_id = if let Some(fid) = cover_face_id {
            // Validate that cover_face_id actually belongs to this person
            let is_valid: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM faces WHERE id = ?1 AND person_id = ?2 AND is_ignored = 0)",
                    params![fid, person_id],
                    |row| row.get(0),
                )
                .unwrap_or(false);

            if is_valid {
                fid
            } else {
                match get_best_face() {
                    Ok(fid) => fid,
                    Err(_) => return Ok(None),
                }
            }
        } else {
            match get_best_face() {
                Ok(fid) => fid,
                Err(_) => return Ok(None),
            }
        };

        // 2. Get face info and file info
        let query = "
            SELECT f.id, faces.bbox, f.width, f.height, f.e_orientation, f.name, fd.path
            FROM faces 
            JOIN afiles f ON faces.file_id = f.id
            JOIN afolders fd ON f.folder_id = fd.id
            WHERE faces.id = ?1 AND faces.is_ignored = 0
        ";

        let row: Result<
            (
                i64,
                String,
                Option<u32>,
                Option<u32>,
                Option<i32>,
                String,
                String,
            ),
            _,
        > = conn.query_row(query, params![face_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
            ))
        });

        let (file_id, bbox_json, orig_w_opt, orig_h_opt, orientation_opt, file_name, folder_path) =
            match row {
                Ok(r) => r,
                Err(_) => return Ok(None),
            };

        let bbox: FaceBBox = match serde_json::from_str(&bbox_json) {
            Ok(b) => b,
            Err(_) => return Ok(None),
        };

        let orientation = orientation_opt.unwrap_or(1); // Default to Normal

        // 3. Load Image (Original or Thumbnail)
        let full_path = std::path::Path::new(&folder_path).join(&file_name);

        // Helper to load and rotate original image
        let load_original = || -> Option<(image::DynamicImage, u32, u32)> {
            if !t_utils::content_readable(&full_path.to_string_lossy()) { return None; }
            let mut dyn_img = image::open(&full_path).ok()?;
            dyn_img = match orientation {
                3 => dyn_img.rotate180(),
                6 => dyn_img.rotate90(),
                8 => dyn_img.rotate270(),
                _ => dyn_img,
            };
            let (w, h) = dyn_img.dimensions();
            Some((dyn_img, w, h))
        };

        // Helper to load thumbnail from cache-backed thumbnail storage
        let load_thumbnail = || -> Option<(image::DynamicImage, u32, u32)> {
            let data = AThumb::fetch(file_id).ok()??.thumb_data?;
            let img = image::load_from_memory(&data).ok()?;
            let (w, h) = img.dimensions();
            Some((img, w, h))
        };

        let (mut img, img_w, img_h) = match load_original().or_else(load_thumbnail) {
            Some(res) => res,
            None => return Ok(None),
        };

        // 4. Calculate Dimensions & BBox
        let (ref_w, ref_h) = if let (Some(ow), Some(oh)) = (orig_w_opt, orig_h_opt) {
            match orientation {
                6 | 8 => (oh, ow),
                _ => (ow, oh),
            }
        } else {
            (img_w, img_h)
        };

        let transformed_bbox = if orig_w_opt.is_some() && orig_h_opt.is_some() {
            let orig_w = orig_w_opt.unwrap();
            let orig_h = orig_h_opt.unwrap();
            match orientation {
                6 => FaceBBox {
                    x: orig_h as f32 - bbox.y - bbox.height,
                    y: bbox.x,
                    width: bbox.height,
                    height: bbox.width,
                },
                8 => FaceBBox {
                    x: bbox.y,
                    y: orig_w as f32 - bbox.x - bbox.width,
                    width: bbox.height,
                    height: bbox.width,
                },
                3 => FaceBBox {
                    x: orig_w as f32 - bbox.x - bbox.width,
                    y: orig_h as f32 - bbox.y - bbox.height,
                    width: bbox.width,
                    height: bbox.height,
                },
                _ => bbox,
            }
        } else {
            bbox
        };

        // 5. Crop and Resize
        let scale_x = img_w as f32 / ref_w as f32;
        let scale_y = img_h as f32 / ref_h as f32;
        let expansion = 0.2;

        let face_x = transformed_bbox.x * scale_x;
        let face_y = transformed_bbox.y * scale_y;
        let face_w = transformed_bbox.width * scale_x;
        let face_h = transformed_bbox.height * scale_y;

        let crop_x = (face_x - face_w * expansion).max(0.0) as u32;
        let crop_y = (face_y - face_h * expansion).max(0.0) as u32;
        let crop_w =
            (face_w * (1.0 + 2.0 * expansion)).min((img_w.saturating_sub(crop_x)) as f32) as u32;
        let crop_h =
            (face_h * (1.0 + 2.0 * expansion)).min((img_h.saturating_sub(crop_y)) as f32) as u32;

        if crop_w > 0 && crop_h > 0 && crop_x < img_w && crop_y < img_h {
            // Use crop() for DynamicImage type consistency
            let mut cropped = img.crop(
                crop_x,
                crop_y,
                crop_w.min(img_w - crop_x),
                crop_h.min(img_h - crop_y),
            );

            // Resize if too large
            let max_thumb_size = 200;
            if cropped.width() > max_thumb_size || cropped.height() > max_thumb_size {
                cropped = cropped.resize(
                    max_thumb_size,
                    max_thumb_size,
                    image::imageops::FilterType::Lanczos3,
                );
            }

            // Encode to JPEG (with RGB8 conversion for transparency support)
            let rgb_img = cropped.to_rgb8();
            let mut buffer = Cursor::new(Vec::new());
            if rgb_img.write_to(&mut buffer, ImageFormat::Jpeg).is_ok() {
                return Ok(Some(buffer.into_inner()));
            }
        }

        Ok(None)
    }

    /// Update thumbnail for a specific person
    #[allow(dead_code)]
    pub fn update_thumbnail(person_id: i64) -> Result<(), String> {
        let conn = open_conn()?;

        // Get cover_face_id for this person
        let cover_face_id: Option<i64> = conn
            .query_row(
                "SELECT cover_face_id FROM persons WHERE id = ?1",
                params![person_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();

        // Resolve cover_face_id if unset so future cover invalidations track which face owns the thumbnail.
        let resolved_cover = cover_face_id.or_else(|| best_cover_face_on(&conn, person_id).ok().flatten());

        // Generate thumbnail
        let thumbnail = Self::generate_thumbnail(&conn, person_id, resolved_cover)?;

        // Update in database
        conn.execute(
            "UPDATE persons SET thumbnail = ?1, cover_face_id = COALESCE(cover_face_id, ?2) WHERE id = ?3",
            params![thumbnail, resolved_cover, person_id],
        )
        .map_err(|e| e.to_string())?;

        Ok(())
    }

    /// Rename a person
    pub fn rename(person_id: i64, new_name: &str) -> Result<usize, String> {
        let conn = open_conn()?;
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let affected_files = face_file_ids_for_person(&tx, person_id)?;
        let is_named = if new_name.trim().is_empty() { 0 } else { 1 };
        let result = tx
            .execute(
                "UPDATE persons SET name = ?1, is_named = ?2, updated_at = ?3 WHERE id = ?4",
                params![new_name, is_named, people_now(), person_id],
            )
            .map_err(|e| e.to_string())?;
        if result > 0 {
            // A user-entered name locks the people in this group from future
            // automatic reassignment (XMP assignments stay protected).
            tx.execute(
                "UPDATE faces SET assignment_source = 1
                 WHERE person_id = ?1 AND assignment_source = 0",
                params![person_id],
            )
            .map_err(|e| e.to_string())?;
            enqueue_people_xmp_files(&tx, affected_files)?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// Delete a person (faces will have person_id set to NULL)
    pub fn delete(person_id: i64) -> Result<usize, String> {
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let affected_files = face_file_ids_for_person(&tx, person_id)?;
        tx.execute(
            "UPDATE faces SET person_id = NULL, assignment_source = 0
             WHERE person_id = ?1",
            params![person_id],
        )
        .map_err(|e| e.to_string())?;
        let result = tx
            .execute("DELETE FROM persons WHERE id = ?1", params![person_id])
            .map_err(|e| e.to_string())?;
        enqueue_people_xmp_files(&tx, affected_files)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// Merge one or more source people into `target_id` in a single
    /// transaction. The target survives; all of the source's non-ignored
    /// faces become manual assignments.
    pub fn merge(source_ids: Vec<i64>, target_id: i64) -> Result<Person, String> {
        let mut sources: Vec<i64> = source_ids
            .into_iter()
            .filter(|source_id| *source_id != target_id)
            .collect();
        sources.sort_unstable();
        sources.dedup();
        if sources.is_empty() {
            return Err("No source persons to merge".to_string());
        }

        let mut conn = open_conn()?;
        {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            let target_exists: i64 = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM persons WHERE id = ?1)",
                    [target_id],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            if target_exists == 0 {
                return Err(format!("Person {} not found", target_id));
            }
            let mut affected_files = Vec::new();
            for source_id in &sources {
                affected_files.extend(face_file_ids_for_person(&tx, *source_id)?);
            }
            if person_group_mapping_is_enabled() {
                // The target inherits the sources' group memberships, so its
                // existing files also gain those mapped XMP group keywords.
                affected_files.extend(face_file_ids_for_person(&tx, target_id)?);
            }

            for source_id in &sources {
                tx.execute(
                    "UPDATE faces SET person_id = ?1, assignment_source = 1
                     WHERE person_id = ?2 AND is_ignored = 0",
                    params![target_id, source_id],
                )
                .map_err(|e| e.to_string())?;
                tx.execute(
                    "INSERT OR IGNORE INTO person_group_members(group_id, person_id, created_at)
                     SELECT group_id, ?1, created_at FROM person_group_members
                     WHERE person_id = ?2",
                    params![target_id, source_id],
                )
                .map_err(|e| e.to_string())?;
                tx.execute(
                    "DELETE FROM person_group_members WHERE person_id = ?1",
                    [source_id],
                )
                .map_err(|e| e.to_string())?;
                tx.execute(
                    "INSERT OR IGNORE INTO face_rejections (face_id, person_id, created_at)
                     SELECT face_id, ?1, created_at FROM face_rejections
                     WHERE person_id = ?2",
                    params![target_id, source_id],
                )
                .map_err(|e| e.to_string())?;
            }

            // Keep the target cover if it has one; otherwise inherit the first
            // usable source cover (all source faces were just moved).
            let target_cover: Option<i64> = tx
                .query_row(
                    "SELECT cover_face_id FROM persons WHERE id = ?1",
                    [target_id],
                    |row| row.get::<_, Option<i64>>(0),
                )
                .map_err(|e| e.to_string())?;
            if target_cover.is_none() {
                for source_id in &sources {
                    let source_cover: Option<i64> = tx
                        .query_row(
                            "SELECT cover_face_id FROM persons WHERE id = ?1",
                            [source_id],
                            |row| row.get::<_, Option<i64>>(0),
                        )
                        .map_err(|e| e.to_string())?;
                    let Some(cover_face_id) = source_cover else {
                        continue;
                    };
                    let valid: i64 = tx
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM faces
                             WHERE id = ?1 AND person_id = ?2 AND is_ignored = 0)",
                            params![cover_face_id, target_id],
                            |row| row.get(0),
                        )
                        .map_err(|e| e.to_string())?;
                    if valid != 0 {
                        tx.execute(
                            "UPDATE persons SET cover_face_id = ?1 WHERE id = ?2",
                            params![cover_face_id, target_id],
                        )
                        .map_err(|e| e.to_string())?;
                        break;
                    }
                }
            }

            for source_id in &sources {
                tx.execute("DELETE FROM persons WHERE id = ?1", [source_id])
                    .map_err(|e| e.to_string())?;
            }
            // A rejection of a face that now belongs to the target would only
            // block future work, so remove those self-rejections.
            tx.execute(
                "DELETE FROM face_rejections
                 WHERE person_id = ?1
                   AND face_id IN (SELECT id FROM faces WHERE person_id = ?1)",
                [target_id],
            )
            .map_err(|e| e.to_string())?;
            recompute_person_centroid_on(&tx, target_id)?;
            enqueue_people_xmp_files(&tx, affected_files)?;
            tx.commit().map_err(|e| e.to_string())?;
        }

        // Smart Album definitions live in the per-library config rather than
        // SQLite, so this rewrite is the documented post-commit companion.
        sync_smart_album_rules_after_merge(&sources, target_id)?;
        let _ = Self::update_thumbnail(target_id);
        person_by_id_on(&conn, target_id)
    }

    #[allow(dead_code)]
    pub fn recompute_centroid(person_id: i64) -> Result<(), String> {
        let conn = open_conn()?;
        recompute_person_centroid_on(&conn, person_id)
    }

    #[allow(dead_code)]
    pub fn cleanup_empty_unnamed() -> Result<usize, String> {
        let conn = open_conn()?;
        cleanup_empty_unnamed_on(&conn)
    }

    pub fn search_names(
        query: impl AsRef<str>,
        limit: usize,
    ) -> Result<Vec<PersonSuggestion>, String> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let conn = open_conn()?;
        let search = query.as_ref().trim();
        let pattern = format!(
            "%{}%",
            search
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let visible_file_conditions = format!(
            "{} AND {} AND {}",
            AFile::album_filter_sql("a"),
            AFile::search_exclusion_condition("b"),
            AFile::live_photo_companion_exclusion_condition(),
        );
        let query = format!(
            "SELECT p.id, p.name, COUNT(DISTINCT a.id) as count, p.thumbnail
             FROM persons p
             JOIN faces f ON f.person_id = p.id AND f.is_ignored = 0
             JOIN afiles a ON a.id = f.file_id
             JOIN afolders b ON b.id = a.folder_id
             WHERE p.is_named = 1 AND p.name IS NOT NULL AND TRIM(p.name) != ''
               AND (?1 = '' OR p.name LIKE ?2 ESCAPE '\\' COLLATE NOCASE){}
             GROUP BY p.id
             ORDER BY CASE WHEN ?1 <> '' AND p.name = ?1 COLLATE NOCASE THEN 0 ELSE 1 END,
                      (p.is_named = 1) DESC, count DESC, p.name COLLATE NOCASE ASC, p.id ASC
             LIMIT ?3",
            visible_file_conditions,
        );
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(
                params![search, pattern, limit.min(50) as i64],
                |row| {
                    let thumbnail: Option<Vec<u8>> = row.get(3)?;
                    Ok(PersonSuggestion {
                        id: row.get(0)?,
                        name: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        count: row.get::<_, i64>(2)? as usize,
                        thumbnail: thumbnail
                            .as_ref()
                            .map(|data| general_purpose::STANDARD.encode(data)),
                    })
                },
            )
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn set_hidden(person_id: i64, hidden: bool) -> Result<(), String> {
        let conn = open_conn()?;
        conn.execute(
            "UPDATE persons SET is_hidden = ?1, updated_at = ?2 WHERE id = ?3",
            params![hidden as i64, people_now(), person_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_pinned(person_id: i64, pinned: bool) -> Result<(), String> {
        let conn = open_conn()?;
        conn.execute(
            "UPDATE persons SET is_pinned = ?1, updated_at = ?2 WHERE id = ?3",
            params![pinned as i64, people_now(), person_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_cover_face(person_id: i64, face_id: i64) -> Result<String, String> {
        let conn = open_conn()?;
        let valid: i64 = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM faces
                 WHERE id = ?1 AND person_id = ?2 AND is_ignored = 0)",
                params![face_id, person_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if valid == 0 {
            return Err("Face does not belong to this person".to_string());
        }
        let Some(thumbnail) = Self::generate_thumbnail(&conn, person_id, Some(face_id))? else {
            return Err("Failed to generate person thumbnail".to_string());
        };
        conn.execute(
            "UPDATE persons SET cover_face_id = ?1, thumbnail = ?2, updated_at = ?3
             WHERE id = ?4",
            params![face_id, thumbnail, people_now(), person_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(general_purpose::STANDARD.encode(thumbnail))
    }
}

/// Face struct for storing detected faces
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Face {
    pub id: i64,
    pub file_id: i64,
    pub bbox: String, // JSON: {"x": f32, "y": f32, "width": f32, "height": f32, "confidence": f32}
    pub embedding: Option<Vec<u8>>, // 512-dimensional float32 embedding as bytes
    pub person_id: Option<i64>,
    pub person_name: Option<String>,
    pub created_at: i64,
}

impl Face {
    /// Add a new face using an existing connection (avoids repeated open_conn during batch indexing)
    #[cfg(test)]
    pub fn add_with_conn(
        conn: &Connection,
        file_id: i64,
        bbox: &str,
        embedding: &[f32],
    ) -> Result<i64, String> {
        Self::add_with_quality_on(conn, file_id, bbox, embedding, None)
    }

    /// Add a new face (optionally setting `quality_score` and `embedding_version = 1`
    /// in the same statement to avoid a second UPDATE per face during batch indexing).
    pub(crate) fn add_with_quality_on(
        conn: &Connection,
        file_id: i64,
        bbox: &str,
        embedding: &[f32],
        quality_score: Option<f32>,
    ) -> Result<i64, String> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let embedding_bytes: Vec<u8> = embedding.iter().flat_map(|f| f.to_le_bytes()).collect();

        if let Ok(detected) = serde_json::from_str::<FaceBBoxWithConfidence>(bbox) {
            if let Ok(mut statement) = conn.prepare_cached(
                "SELECT id,bbox FROM faces
                 WHERE file_id=?1 AND embedding IS NULL
                   AND assignment_source IN (1,2) AND is_ignored=0",
            ) {
                if let Ok(rows) = statement.query_map([file_id], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                }) {
                    let mut best: Option<(i64, f32)> = None;
                    for row in rows.flatten() {
                        let Some(existing) =
                            serde_json::from_str::<FaceBBoxWithConfidence>(&row.1).ok()
                        else {
                            continue;
                        };
                        let intersection_width = ((detected.x + detected.width)
                            .min(existing.x + existing.width)
                            - detected.x.max(existing.x))
                        .max(0.0);
                        let intersection_height = ((detected.y + detected.height)
                            .min(existing.y + existing.height)
                            - detected.y.max(existing.y))
                        .max(0.0);
                        let intersection = intersection_width * intersection_height;
                        if intersection <= 0.0 {
                            continue;
                        }
                        let union = detected.width * detected.height
                            + existing.width * existing.height
                            - intersection;
                        let iou = if union > 0.0 { intersection / union } else { 0.0 };
                        if iou > 0.5 && best.map_or(true, |(_, best_iou)| iou > best_iou) {
                            best = Some((row.0, iou));
                        }
                    }
                    if let Some((face_id, _)) = best {
                        let changed = if let Some(score) = quality_score {
                            conn.execute(
                                "UPDATE faces SET embedding=?1, quality_score=?2, embedding_version=1
                                 WHERE id=?3 AND embedding IS NULL",
                                params![&embedding_bytes, score, face_id],
                            )
                        } else {
                            conn.execute(
                                "UPDATE faces SET embedding=?1, embedding_version=1
                                 WHERE id=?2 AND embedding IS NULL",
                                params![&embedding_bytes, face_id],
                            )
                        }
                        .map_err(|e| e.to_string())?;
                        if changed == 1 {
                            return Ok(face_id);
                        }
                    }
                }
            }
        }

        if let Some(score) = quality_score {
            let mut stmt = conn
                .prepare_cached(
                    "INSERT INTO faces (file_id, bbox, embedding, created_at, quality_score, embedding_version)
                     VALUES (?1, ?2, ?3, ?4, ?5, 1)",
                )
                .map_err(|e| e.to_string())?;
            stmt.execute(params![file_id, bbox, embedding_bytes, now, score])
                .map_err(|e| e.to_string())?;
        } else {
            let mut stmt = conn
                .prepare_cached(
                    "INSERT INTO faces (file_id, bbox, embedding, created_at) VALUES (?1, ?2, ?3, ?4)",
                )
                .map_err(|e| e.to_string())?;
            stmt.execute(params![file_id, bbox, embedding_bytes, now])
                .map_err(|e| e.to_string())?;
        }

        Ok(conn.last_insert_rowid())
    }

    /// Add a user-drawn face box. The face is always a protected manual
    /// assignment with no embedding until a later detector pass can fill it.
    pub fn add_manual(
        file_id: i64,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        target_person_id: Option<i64>,
        new_name: Option<&str>,
    ) -> Result<i64, String> {
        if ![x, y, width, height].iter().all(|value| value.is_finite()) {
            return Err("Face bounds must be finite numbers".to_string());
        }
        if x < 0.0 || y < 0.0 || width <= 0.0 || height <= 0.0 {
            return Err("Face bounds must have a non-negative origin and positive size".to_string());
        }
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let dimensions: Option<(Option<i64>, Option<i64>)> = tx
            .query_row(
                "SELECT width, height FROM afiles WHERE id = ?1",
                [file_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some((Some(image_width), Some(image_height))) = dimensions else {
            return Err("File or image dimensions not found".to_string());
        };
        if image_width <= 0 || image_height <= 0 {
            return Err("Image dimensions are unavailable".to_string());
        }
        let image_width = image_width as f64;
        let image_height = image_height as f64;
        if x + width > image_width + 1e-6 || y + height > image_height + 1e-6 {
            return Err("Face bounds must be inside the image".to_string());
        }

        let now = people_now();
        let person_id = manual_person_id_on(&tx, target_person_id, new_name, now)?;
        let bbox = serde_json::json!({
            "x": x,
            "y": y,
            "width": width,
            "height": height,
            "confidence": 1.0,
        })
        .to_string();
        tx.execute(
            "INSERT INTO faces
                (file_id, bbox, embedding, person_id, created_at,
                 assignment_source, is_ignored, embedding_version, quality_score)
             VALUES (?1, ?2, NULL, ?3, ?4, 1, 0, 1, 0.0)",
            params![file_id, bbox, person_id, now],
        )
        .map_err(|e| e.to_string())?;
        let face_id = tx.last_insert_rowid();
        // A file that was previously "scanned with no faces" gets another
        // pass so the detector can fill this protected placeholder's embedding.
        tx.execute(
            "UPDATE afiles SET has_faces = 0 WHERE id = ?1 AND has_faces = 2",
            [file_id],
        )
        .map_err(|e| e.to_string())?;

        let cover: Option<i64> = tx
            .query_row(
                "SELECT cover_face_id FROM persons WHERE id = ?1",
                [person_id],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();
        let valid_cover = match cover {
            Some(face_id) => {
                tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM faces
                     WHERE id = ?1 AND person_id = ?2 AND is_ignored = 0)",
                    params![face_id, person_id],
                    |row| row.get::<_, i64>(0),
                )
                .map_err(|e| e.to_string())?
                    != 0
            }
            None => false,
        };
        if !valid_cover {
            let best = best_cover_face_on(&tx, person_id)?;
            tx.execute(
                "UPDATE persons SET cover_face_id = ?1, updated_at = ?2 WHERE id = ?3",
                params![best, now, person_id],
            )
            .map_err(|e| e.to_string())?;
        }
        recompute_person_centroid_on(&tx, person_id)?;
        enqueue_people_xmp_files(&tx, [file_id])?;
        tx.commit().map_err(|e| e.to_string())?;
        let _ = Person::update_thumbnail(person_id);
        Ok(face_id)
    }

    /// Check if a file already has faces detected
    /// Check if a file has faces
    #[allow(dead_code)]
    pub fn file_has_faces(file_id: i64) -> Result<bool, String> {
        let conn = open_conn()?;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM faces WHERE file_id = ?1",
                params![file_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(count > 0)
    }

    /// Invalidate cached faces for a single file whose size or geometry changed,
    /// resetting `has_faces = 0` so the next face indexing pass re-detects it and
    /// reconciling only the affected people.
    pub fn invalidate_for_file(file_id: i64) -> Result<bool, String> {
        let mut conn = open_conn()?;
        let has_faces_table = table_exists_on(&conn, "faces");
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let affected_persons = if has_faces_table {
            person_ids_for_file_on(&tx, file_id)?
        } else {
            HashSet::new()
        };
        let deleted_faces = if has_faces_table {
            tx.execute("DELETE FROM faces WHERE file_id = ?1", params![file_id])
                .map_err(|e| e.to_string())?
        } else {
            0
        };
        let reset_flag = if crate::metadata::xmp::table_has_columns(&tx, "afiles", &["has_faces"])
            .unwrap_or(false)
        {
            tx.execute(
                "UPDATE afiles SET has_faces = 0 WHERE id = ?1 AND COALESCE(has_faces, 0) != 0",
                params![file_id],
            )
            .map_err(|e| e.to_string())?
        } else {
            0
        };
        let needs_thumbnail = if deleted_faces > 0 {
            reconcile_affected_persons_on(&tx, &affected_persons)?
        } else {
            Vec::new()
        };
        tx.commit().map_err(|e| e.to_string())?;
        refresh_person_thumbnails(needs_thumbnail);
        Ok(deleted_faces > 0 || reset_flag > 0)
    }

    /// Validate existing faces and reconcile people before starting face indexing.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn reconcile_existing_faces() -> Result<bool, String> {
        Self::reconcile_existing_faces_cancellable(|| false)
    }

    /// Validate existing faces and reconcile people before starting face indexing,
    /// checking `is_cancelled` periodically so large/NAS libraries stay responsive.
    /// Removes orphaned faces, faces belonging to missing or size-changed files in
    /// accessible albums, and malformed/out-of-bounds face boxes, then repairs
    /// affected `persons` covers, thumbnails, and centroids.
    pub fn reconcile_existing_faces_cancellable<C>(is_cancelled: C) -> Result<bool, String>
    where
        C: Fn() -> bool,
    {
        if is_cancelled() {
            return Ok(false);
        }

        // Phase 1: Inspect only files that actually have face rows, outside any write lock.
        let candidate_files = {
            let conn = open_conn()?;
            if !table_exists_on(&conn, "faces") {
                return Ok(false);
            }

            let mut stmt = conn
                .prepare(
                    "SELECT a.id, f.path, a.name, COALESCE(a.size, 0),
                            a.width, a.height, a.file_type, COALESCE(a.cloud_only, 0),
                            f.album_id, al.path
                     FROM afiles a
                     JOIN afolders f ON f.id = a.folder_id
                     JOIN albums al ON al.id = f.album_id
                     WHERE EXISTS (SELECT 1 FROM faces fc WHERE fc.file_id = a.id)",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, Option<i64>>(4)?,
                        row.get::<_, Option<i64>>(5)?,
                        row.get::<_, Option<i64>>(6)?,
                        row.get::<_, i64>(7)? != 0,
                        row.get::<_, i64>(8)?,
                        row.get::<_, String>(9)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };

        let mut album_accessible: HashMap<i64, bool> = HashMap::new();
        // (file_id, next_has_faces, mark_thumb_stale)
        // Missing/non-image files in accessible albums get has_faces = 2 so they do not
        // stay permanently "unprocessed", while size-changed existing files get 0 to re-index.
        let mut invalidate_files: Vec<(i64, i32, bool)> = Vec::new();
        let mut invalidated_file_set: HashSet<i64> = HashSet::new();

        for (
            idx,
            (
                file_id,
                folder_path,
                name,
                db_size,
                width,
                height,
                file_type,
                cloud_only,
                album_id,
                album_path,
            ),
        ) in candidate_files.into_iter().enumerate()
        {
            if idx % 256 == 0 && is_cancelled() {
                return Ok(false);
            }

            if file_type != Some(1)
                || width.unwrap_or(0) <= 0
                || height.unwrap_or(0) <= 0
            {
                if invalidated_file_set.insert(file_id) {
                    invalidate_files.push((file_id, 2, false));
                }
                continue;
            }

            let file_path = t_utils::get_file_path(&folder_path, &name);
            let meta = match inspect_album_file(
                &mut album_accessible,
                album_id,
                &album_path,
                &file_path,
            ) {
                AlbumFilePresence::Present(meta) => meta,
                AlbumFilePresence::MissingInAccessibleAlbum => {
                    if invalidated_file_set.insert(file_id) {
                        invalidate_files.push((file_id, 2, false));
                    }
                    continue;
                }
                AlbumFilePresence::AlbumOffline | AlbumFilePresence::TransientError => continue,
            };

            // Match Relink's identity rule: check byte size (not mtime) so copying
            // an album across drives/NAS preserves existing faces and named people.
            if !cloud_only && !t_utils::is_cloud_only(&meta) {
                let disk_size = meta.len() as i64;
                if db_size > 0 && disk_size != db_size && invalidated_file_set.insert(file_id) {
                    invalidate_files.push((file_id, 0, true));
                }
            }
        }

        if is_cancelled() {
            return Ok(false);
        }

        // Phase 2: Apply cleanups and reconcile people atomically.
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut changed = false;

        let orphan_deleted = tx
            .execute(
                "DELETE FROM faces
                 WHERE NOT EXISTS (
                     SELECT 1
                     FROM afiles a
                     JOIN afolders f ON f.id = a.folder_id
                     JOIN albums al ON al.id = f.album_id
                     WHERE a.id = faces.file_id
                 )",
                [],
            )
            .map_err(|e| e.to_string())?;
        if orphan_deleted > 0 {
            changed = true;
        }

        for (file_id, next_has_faces, mark_thumb_stale) in invalidate_files {
            let del = tx
                .execute("DELETE FROM faces WHERE file_id = ?1", params![file_id])
                .map_err(|e| e.to_string())?;
            let reset = tx
                .execute(
                    "UPDATE afiles SET has_faces = ?2 WHERE id = ?1 AND COALESCE(has_faces, 0) != ?2",
                    params![file_id, next_has_faces],
                )
                .map_err(|e| e.to_string())?;
            if mark_thumb_stale {
                let _ = AThumb::mark_stale_on(&tx, file_id);
            }
            if del > 0 || reset > 0 {
                changed = true;
            }
        }

        // Remove malformed or completely out-of-bounds face boxes in SQL without
        // loading every face row into memory.
        let invalid_bbox_deleted = tx
            .execute(
                "DELETE FROM faces
                 WHERE EXISTS (
                     SELECT 1 FROM afiles a
                     WHERE a.id = faces.file_id
                       AND (
                           faces.bbox IS NULL
                           OR json_valid(faces.bbox) = 0
                           OR typeof(json_extract(faces.bbox, '$.x')) NOT IN ('integer', 'real')
                           OR typeof(json_extract(faces.bbox, '$.y')) NOT IN ('integer', 'real')
                           OR typeof(json_extract(faces.bbox, '$.width')) NOT IN ('integer', 'real')
                           OR typeof(json_extract(faces.bbox, '$.height')) NOT IN ('integer', 'real')
                           OR json_extract(faces.bbox, '$.width') <= 0
                           OR json_extract(faces.bbox, '$.height') <= 0
                           OR json_extract(faces.bbox, '$.x') >= a.width
                           OR json_extract(faces.bbox, '$.y') >= a.height
                           OR (json_extract(faces.bbox, '$.x') + json_extract(faces.bbox, '$.width')) <= 0
                           OR (json_extract(faces.bbox, '$.y') + json_extract(faces.bbox, '$.height')) <= 0
                       )
                 )",
                [],
            )
            .map_err(|e| e.to_string())?;
        if invalid_bbox_deleted > 0 {
            changed = true;
        }

        let reset_empty_scanned = tx
            .execute(
                "UPDATE afiles SET has_faces = 0
                 WHERE has_faces = 1
                   AND NOT EXISTS (SELECT 1 FROM faces f WHERE f.file_id = afiles.id)",
                [],
            )
            .map_err(|e| e.to_string())?;
        if reset_empty_scanned > 0 {
            changed = true;
        }

        let (needs_thumbnail, persons_changed) = reconcile_persons_with_changes_on(&tx)?;
        if persons_changed {
            changed = true;
        }

        if is_cancelled() {
            return Ok(false);
        }

        tx.commit().map_err(|e| e.to_string())?;
        refresh_person_thumbnails(needs_thumbnail);
        Ok(changed)
    }

    /// Reset all face data: delete all faces and persons
    pub fn reset_all() -> Result<(), String> {
        let conn = open_conn()?;

        // Use a transaction
        conn.execute("BEGIN TRANSACTION", params![])
            .map_err(|e| e.to_string())?;

        if let Err(e) = conn.execute("DELETE FROM faces", params![]) {
            let _ = conn.execute("ROLLBACK", params![]);
            return Err(e.to_string());
        }

        if let Err(e) = conn.execute("DELETE FROM persons", params![]) {
            let _ = conn.execute("ROLLBACK", params![]);
            return Err(e.to_string());
        }

        // Reset has_faces flag in afiles
        if let Err(e) = conn.execute("UPDATE afiles SET has_faces = 0", params![]) {
            let _ = conn.execute("ROLLBACK", params![]);
            return Err(e.to_string());
        }

        // Vacuum to reclaim space (optional, but good for reset)
        // Note: VACUUM cannot be run inside a transaction in some SQLite versions/modes,
        // but here we just commit first.

        conn.execute("COMMIT", params![])
            .map_err(|e| e.to_string())?;

        Ok(())
    }

    /// Get faces for a specific file
    pub fn get_for_file(file_id: i64) -> Result<Vec<Self>, String> {
        let conn = open_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT f.id, f.file_id, f.bbox, f.embedding, f.person_id, f.created_at, p.name 
                 FROM faces f
                 LEFT JOIN persons p ON f.person_id = p.id
                 WHERE f.file_id = ?1 AND f.is_ignored = 0",
            )
            .map_err(|e| e.to_string())?;

        let faces = stmt
            .query_map([file_id], |row| {
                Ok(Self {
                    id: row.get(0)?,
                    file_id: row.get(1)?,
                    bbox: row.get(2)?,
                    embedding: row.get(3)?,
                    person_id: row.get(4)?,
                    created_at: row.get(5)?,
                    person_name: row.get(6)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        Ok(faces)
    }

    /// Remove faces from a person ("not this person"): unassign, lock the
    /// rejection and refresh centroid/cover, cleaning empty unnamed people.
    pub fn remove_from_person(face_ids: Vec<i64>, person_id: i64) -> Result<(), String> {
        if face_ids.is_empty() {
            return Ok(());
        }
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let now = people_now();
        let mut changed_ids = HashSet::new();
        let mut affected_files = HashSet::new();
        for face_id in face_ids {
            let changed = tx
                .execute(
                    "UPDATE faces SET person_id = NULL, assignment_source = 0
                     WHERE id = ?1 AND person_id = ?2 AND is_ignored = 0",
                    params![face_id, person_id],
                )
                .map_err(|e| e.to_string())?;
            if changed == 1 {
                if let Some(file_id) = tx
                    .query_row(
                        "SELECT file_id FROM faces WHERE id = ?1",
                        [face_id],
                        |row| row.get::<_, i64>(0),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?
                {
                    affected_files.insert(file_id);
                }
                tx.execute(
                    "INSERT OR IGNORE INTO face_rejections (face_id, person_id, created_at)
                     VALUES (?1, ?2, ?3)",
                    params![face_id, person_id, now],
                )
                .map_err(|e| e.to_string())?;
                changed_ids.insert(face_id);
            }
        }
        let mut cover_changed = false;
        if !changed_ids.is_empty() {
            recompute_person_centroid_on(&tx, person_id)?;
            cover_changed = reselect_cover_on(&tx, person_id, &changed_ids)?;
            cleanup_empty_unnamed_on(&tx)?;
            enqueue_people_xmp_files(&tx, affected_files)?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        if cover_changed {
            let _ = Person::update_thumbnail(person_id);
        }
        Ok(())
    }

    /// Move faces to another existing person, or create a named person.
    pub fn reassign(
        face_ids: Vec<i64>,
        target_person_id: Option<i64>,
        new_name: Option<String>,
    ) -> Result<Person, String> {
        if face_ids.is_empty() {
            return Err("No faces to reassign".to_string());
        }
        let mut conn = open_conn()?;
        let (target_id, cover_changed) = {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            let now = people_now();
            let target_id = match target_person_id {
                Some(id) => {
                    let exists: i64 = tx
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM persons WHERE id = ?1)",
                            [id],
                            |row| row.get(0),
                        )
                        .map_err(|e| e.to_string())?;
                    if exists == 0 {
                        return Err(format!("Person {} not found", id));
                    }
                    id
                }
                None => {
                    let name = new_name.unwrap_or_default().trim().to_string();
                    if name.is_empty() {
                        return Err("A target person or new name is required".to_string());
                    }
                    tx.execute(
                        "INSERT INTO persons (name, created_at, is_named, updated_at)
                         VALUES (?1, ?2, 1, ?2)",
                        params![name, now],
                    )
                    .map_err(|e| e.to_string())?;
                    tx.last_insert_rowid()
                }
            };

            let mut changed_ids = HashSet::new();
            let mut old_persons = HashSet::new();
            let mut affected_files = HashSet::new();
            for face_id in face_ids {
                let Some((old_person, file_id)) = tx
                    .query_row(
                        "SELECT person_id, file_id FROM faces WHERE id = ?1",
                        [face_id],
                        |row| Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, i64>(1)?)),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?
                else {
                    continue;
                };
                let changed = tx
                    .execute(
                        "UPDATE faces SET person_id = ?1, assignment_source = 1
                         WHERE id = ?2",
                        params![target_id, face_id],
                    )
                    .map_err(|e| e.to_string())?;
                if changed == 1 {
                    changed_ids.insert(face_id);
                    affected_files.insert(file_id);
                    if let Some(old_id) = old_person.filter(|old_id| *old_id != target_id) {
                        old_persons.insert(old_id);
                        tx.execute(
                            "INSERT OR IGNORE INTO face_rejections
                                (face_id, person_id, created_at)
                             VALUES (?1, ?2, ?3)",
                            params![face_id, old_id, now],
                        )
                        .map_err(|e| e.to_string())?;
                    }
                }
            }

            recompute_person_centroid_on(&tx, target_id)?;
            let mut cover_changed = Vec::new();
            for old_id in old_persons {
                recompute_person_centroid_on(&tx, old_id)?;
                if reselect_cover_on(&tx, old_id, &changed_ids)? {
                    cover_changed.push(old_id);
                }
            }
            cleanup_empty_unnamed_on(&tx)?;
            enqueue_people_xmp_files(&tx, affected_files)?;
            tx.commit().map_err(|e| e.to_string())?;
            (target_id, cover_changed)
        };
        for old_id in cover_changed {
            let _ = Person::update_thumbnail(old_id);
        }
        let _ = Person::update_thumbnail(target_id);
        person_by_id_on(&conn, target_id)
    }

    /// Ignore or restore faces. Ignored faces are unassigned and excluded from
    /// clustering, counts and searches; restoring puts them back in the pool.
    pub fn set_ignored(face_ids: Vec<i64>, ignored: bool) -> Result<(), String> {
        if face_ids.is_empty() {
            return Ok(());
        }
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut changed_ids = HashSet::new();
        let mut old_persons = HashSet::new();
        let mut affected_files = HashSet::new();
        for face_id in face_ids {
            let Some((old_person, file_id)) = tx
                .query_row(
                    "SELECT person_id, file_id FROM faces WHERE id = ?1",
                    [face_id],
                    |row| Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, i64>(1)?)),
                )
                .optional()
                .map_err(|e| e.to_string())?
            else {
                continue;
            };
            let sql = if ignored {
                "UPDATE faces SET is_ignored = 1, person_id = NULL, assignment_source = 0
                 WHERE id = ?1 AND is_ignored = 0"
            } else {
                "UPDATE faces SET is_ignored = 0, person_id = NULL, assignment_source = 0
                 WHERE id = ?1 AND is_ignored = 1"
            };
            let changed = tx.execute(sql, [face_id]).map_err(|e| e.to_string())?;
            if changed == 1 {
                changed_ids.insert(face_id);
                affected_files.insert(file_id);
                if let Some(old_id) = old_person {
                    old_persons.insert(old_id);
                }
            }
        }

        let mut cover_changed = Vec::new();
        for old_id in old_persons {
            recompute_person_centroid_on(&tx, old_id)?;
            if reselect_cover_on(&tx, old_id, &changed_ids)? {
                cover_changed.push(old_id);
            }
        }
        cleanup_empty_unnamed_on(&tx)?;
        enqueue_people_xmp_files(&tx, affected_files)?;
        tx.commit().map_err(|e| e.to_string())?;
        for old_id in cover_changed {
            let _ = Person::update_thumbnail(old_id);
        }
        Ok(())
    }

    /// Capture the pre-action state for a single-face correction. The caller
    /// can fill `created_person_id` when the action creates a new person.
    pub fn action_undo_snapshot(face_id: i64) -> Result<FaceActionUndoSnapshot, String> {
        let conn = open_conn()?;
        let face: Option<(Option<i64>, i64, i64)> = conn
            .query_row(
                "SELECT person_id, assignment_source, is_ignored FROM faces WHERE id = ?1",
                [face_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some((person_id, assignment_source, is_ignored)) = face else {
            return Err("Face not found".to_string());
        };
        let mut snapshot = FaceActionUndoSnapshot {
            face_id,
            person_id,
            assignment_source: assignment_source as i32,
            is_ignored: is_ignored != 0,
            ..Default::default()
        };
        if let Some(person_id) = person_id {
            let person: Option<(Option<String>, i64, i64, i64, Option<i64>, Option<i64>)> = conn
                .query_row(
                    "SELECT name, is_named, is_hidden, is_pinned, created_at, cover_face_id
                     FROM persons WHERE id = ?1",
                    [person_id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                        ))
                    },
                )
                .optional()
                .map_err(|e| e.to_string())?;
            if let Some((name, is_named, is_hidden, is_pinned, created_at, cover_face_id)) = person {
                snapshot.cover_face_id = cover_face_id;
                let mut statement = conn
                    .prepare(
                        "SELECT group_id FROM person_group_members
                         WHERE person_id = ?1 ORDER BY group_id",
                    )
                    .map_err(|e| e.to_string())?;
                let group_ids = statement
                    .query_map([person_id], |row| row.get::<_, i64>(0))
                    .map_err(|e| e.to_string())?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| e.to_string())?;
                snapshot.previous_rejection_existed = conn
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM face_rejections
                         WHERE face_id = ?1 AND person_id = ?2)",
                        params![face_id, person_id],
                        |row| row.get::<_, i64>(0),
                    )
                    .map_err(|e| e.to_string())?
                    != 0;
                snapshot.previous_person = Some(FaceActionPersonSnapshot {
                    id: person_id,
                    name,
                    is_named: is_named != 0,
                    is_hidden: is_hidden != 0,
                    is_pinned: is_pinned != 0,
                    created_at,
                    group_ids,
                });
            }
        }
        Ok(snapshot)
    }

    /// Atomically undo a single-face removal, ignore, or move.
    pub fn undo_action(snapshot: &FaceActionUndoSnapshot) -> Result<(), String> {
        let mut conn = open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let face: Option<(i64, Option<i64>)> = tx
            .query_row(
                "SELECT file_id, person_id FROM faces WHERE id = ?1",
                [snapshot.face_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some((file_id, current_person_id)) = face else {
            return Err("Face not found".to_string());
        };
        let now = people_now();

        if let Some(previous) = &snapshot.previous_person {
            let exists: i64 = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM persons WHERE id = ?1)",
                    [previous.id],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            if exists == 0 {
                tx.execute(
                    "INSERT INTO persons
                        (id, name, created_at, is_named, is_hidden, is_pinned,
                         cover_face_id, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        previous.id,
                        previous.name,
                        previous.created_at.unwrap_or(now),
                        previous.is_named as i64,
                        previous.is_hidden as i64,
                        previous.is_pinned as i64,
                        snapshot.cover_face_id,
                        now
                    ],
                )
                .map_err(|e| e.to_string())?;
                if !previous.group_ids.is_empty() {
                    let group_ids =
                        serde_json::to_string(&previous.group_ids).map_err(|e| e.to_string())?;
                    tx.execute(
                        "INSERT OR IGNORE INTO person_group_members(group_id, person_id, created_at)
                         SELECT id, ?2, ?3 FROM person_groups
                         WHERE id IN (SELECT value FROM json_each(?1))",
                        params![group_ids, previous.id, now],
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
        }

        if let Some(previous_id) = snapshot.person_id {
            let exists: i64 = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM persons WHERE id = ?1)",
                    [previous_id],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            if exists == 0 {
                return Err("Previous person not found".to_string());
            }
        }

        tx.execute(
            "UPDATE faces SET person_id = ?1, assignment_source = ?2, is_ignored = ?3
             WHERE id = ?4",
            params![
                snapshot.person_id,
                snapshot.assignment_source,
                snapshot.is_ignored as i64,
                snapshot.face_id
            ],
        )
        .map_err(|e| e.to_string())?;
        if !snapshot.previous_rejection_existed {
            if let Some(previous_id) = snapshot.person_id {
                tx.execute(
                    "DELETE FROM face_rejections WHERE face_id = ?1 AND person_id = ?2",
                    params![snapshot.face_id, previous_id],
                )
                .map_err(|e| e.to_string())?;
            }
        }

        if let Some(previous_id) = snapshot.person_id {
            tx.execute(
                "UPDATE persons SET cover_face_id = ?1, updated_at = ?2 WHERE id = ?3",
                params![snapshot.cover_face_id, now, previous_id],
            )
            .map_err(|e| e.to_string())?;
            recompute_person_centroid_on(&tx, previous_id)?;
        }

        if let Some(created_id) = snapshot.created_person_id {
            if Some(created_id) != snapshot.person_id {
                tx.execute(
                    "DELETE FROM persons WHERE id = ?1
                     AND NOT EXISTS (SELECT 1 FROM faces WHERE person_id = ?1)",
                    [created_id],
                )
                .map_err(|e| e.to_string())?;
            }
        }

        if let Some(current_id) = current_person_id {
            if Some(current_id) != snapshot.person_id {
                let exists: i64 = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM persons WHERE id = ?1)",
                        [current_id],
                        |row| row.get(0),
                    )
                    .map_err(|e| e.to_string())?;
                if exists != 0 {
                    let mut changed = HashSet::new();
                    changed.insert(snapshot.face_id);
                    reselect_cover_on(&tx, current_id, &changed)?;
                    recompute_person_centroid_on(&tx, current_id)?;
                }
            }
        }

        let mut affected_people = Vec::new();
        if let Some(id) = snapshot.person_id {
            affected_people.push(id);
        }
        if let Some(id) = current_person_id {
            if !affected_people.contains(&id) {
                affected_people.push(id);
            }
        }
        if let Some(id) = snapshot.created_person_id {
            if !affected_people.contains(&id) {
                affected_people.push(id);
            }
        }
        enqueue_people_xmp_files(&tx, [file_id])?;
        tx.commit().map_err(|e| e.to_string())?;
        for person_id in affected_people {
            let exists: i64 = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM persons WHERE id = ?1)",
                    [person_id],
                    |row| row.get(0),
                )
                .unwrap_or(0);
            if exists != 0 {
                let _ = Person::update_thumbnail(person_id);
            }
        }
        Ok(())
    }

    /// All face boxes of a file, including ignored faces so the viewer can
    /// show and restore them. The bbox is in original image pixel space.
    pub fn get_by_file(file_id: i64) -> Result<Vec<FileFaceItem>, String> {
        let conn = open_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT f.id, f.file_id, f.bbox, f.person_id, p.name,
                        f.is_ignored, f.assignment_source,
                        CASE WHEN p.cover_face_id = f.id THEN 1 ELSE 0 END,
                        COALESCE((SELECT COUNT(*) FROM faces pf
                                  WHERE pf.person_id = p.id AND pf.is_ignored = 0), 0),
                        COALESCE(p.is_named, 0),
                        p.birth_date,
                        a.taken_date
                 FROM faces f
                 LEFT JOIN persons p ON p.id = f.person_id
                 LEFT JOIN afiles a ON a.id = f.file_id
                 WHERE f.file_id = ?1 ORDER BY f.id",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([file_id], |row| {
                let bbox_json: Option<String> = row.get(2)?;
                let bbox = bbox_json
                    .as_deref()
                    .and_then(|value| serde_json::from_str::<FaceBBoxWithConfidence>(value).ok())
                    .unwrap_or(FaceBBoxWithConfidence {
                        x: 0.0,
                        y: 0.0,
                        width: 0.0,
                        height: 0.0,
                        confidence: 0.0,
                    });
                Ok(FileFaceItem {
                    face_id: row.get(0)?,
                    file_id: row.get(1)?,
                    x: bbox.x,
                    y: bbox.y,
                    width: bbox.width,
                    height: bbox.height,
                    confidence: bbox.confidence,
                    person_id: row.get(3)?,
                    person_name: row.get(4)?,
                    is_ignored: row.get::<_, i64>(5)? != 0,
                    assignment_source: row.get::<_, i64>(6)? as i32,
                    is_cover: row.get::<_, i64>(7)? != 0,
                    person_face_count: row.get::<_, i64>(8)? as usize,
                    person_is_named: row.get::<_, i64>(9)? != 0,
                    person_birth_date: row.get(10)?,
                    file_taken_date: row.get(11)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    fn indexable_image_conditions(folder_alias: &str) -> String {
        format!(
            "a.file_type = 1 AND a.width IS NOT NULL AND a.height IS NOT NULL AND a.width > 0 AND a.height > 0 AND {} AND {}{}",
            AFile::search_exclusion_condition(folder_alias),
            AFile::live_photo_companion_exclusion_condition(),
            AFile::album_filter_sql("a"),
        )
    }

    /// Get all image files that haven't been processed for faces yet
    pub fn get_unprocessed_image_files() -> Result<Vec<UnprocessedImageFile>, String> {
        let conn = open_conn()?;
        let query = format!(
            "SELECT a.id, f.path, a.name, a.width, a.height, f.album_id, al.path
             FROM afiles a
             JOIN afolders f ON a.folder_id = f.id
             JOIN albums al ON al.id = f.album_id
             WHERE (a.has_faces IS NULL OR a.has_faces = 0)
               AND {}
             ORDER BY a.id",
            Self::indexable_image_conditions("f"),
        );
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;

        let files = stmt
            .query_map([], |row| {
                let folder_path: String = row.get(1)?;
                let name: String = row.get(2)?;
                Ok(UnprocessedImageFile {
                    file_id: row.get(0)?,
                    file_path: t_utils::get_file_path(&folder_path, &name),
                    width: row.get(3)?,
                    height: row.get(4)?,
                    album_id: row.get(5)?,
                    album_path: row.get(6)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        Ok(files)
    }

    /// Mark a file as scanned using an existing connection
    pub fn mark_scanned_with_conn(
        conn: &Connection,
        file_id: i64,
        status: i32,
    ) -> Result<(), String> {
        let mut stmt = conn
            .prepare_cached("UPDATE afiles SET has_faces = ?1 WHERE id = ?2")
            .map_err(|e| e.to_string())?;
        stmt.execute(params![status, file_id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Get statistics for face indexing
    /// Returns (processed_count, total_faces)
    pub fn get_stats() -> Result<(usize, usize), String> {
        let (_, processed, _, faces) = Self::get_stats_full()?;
        Ok((processed, faces))
    }

    /// Get full statistics for face indexing
    /// Returns (total_images, processed_images, unprocessed_images, total_faces)
    pub fn get_stats_full() -> Result<(usize, usize, usize, usize), String> {
        let conn = open_conn()?;
        let indexable_conditions = Self::indexable_image_conditions("b");
        let visible_file_conditions = format!(
            "{} AND {} AND {}",
            AFile::album_filter_sql("a"),
            AFile::search_exclusion_condition("b"),
            AFile::live_photo_companion_exclusion_condition(),
        );

        let (total, processed): (i64, i64) = conn
            .query_row(
                &format!(
                    "SELECT COUNT(*), COALESCE(SUM(CASE WHEN a.has_faces > 0 THEN 1 ELSE 0 END), 0)
                     FROM afiles a
                     JOIN afolders b ON b.id = a.folder_id
                     JOIN albums al ON al.id = b.album_id
                     WHERE {}",
                    indexable_conditions
                ),
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap_or((0, 0));

        let faces: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM faces f JOIN afiles a ON a.id = f.file_id JOIN afolders b ON b.id = a.folder_id WHERE f.is_ignored = 0 AND {}", visible_file_conditions.trim_start_matches(" AND ")),
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        let unprocessed = (total - processed).max(0);

        Ok((
            total as usize,
            processed as usize,
            unprocessed as usize,
            faces as usize,
        ))
    }
}

pub(crate) enum AlbumFilePresence {
    Present(std::fs::Metadata),
    MissingInAccessibleAlbum,
    AlbumOffline,
    TransientError,
}

/// Inspect whether a catalog file exists on disk without hydrating cloud placeholders.
/// Re-checks `album_path` live when a file appears missing so a mid-run drive/NAS
/// disconnect flips the cache to offline instead of falsely treating files as deleted.
pub(crate) fn inspect_album_file(
    album_accessible: &mut HashMap<i64, bool>,
    album_id: i64,
    album_path: &str,
    file_path: &str,
) -> AlbumFilePresence {
    let is_accessible = *album_accessible
        .entry(album_id)
        .or_insert_with(|| t_utils::directory_accessible(album_path));
    if !is_accessible {
        return AlbumFilePresence::AlbumOffline;
    }

    let meta = match std::fs::symlink_metadata(file_path) {
        Ok(meta) if meta.file_type().is_symlink() => match std::fs::metadata(file_path) {
            Ok(target_meta) => Ok(target_meta),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Err(true),
            Err(_) => Err(false),
        },
        Ok(meta) => Ok(meta),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Err(true),
        Err(_) => Err(false),
    };

    match meta {
        Ok(meta) if meta.is_file() => AlbumFilePresence::Present(meta),
        Ok(_) | Err(true) => {
            if t_utils::directory_accessible(album_path) {
                AlbumFilePresence::MissingInAccessibleAlbum
            } else {
                album_accessible.insert(album_id, false);
                AlbumFilePresence::AlbumOffline
            }
        }
        Err(false) => AlbumFilePresence::TransientError,
    }
}

pub struct UnprocessedImageFile {
    pub file_id: i64,
    pub file_path: String,
    pub width: i64,
    pub height: i64,
    pub album_id: i64,
    pub album_path: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ACamera {
    pub make: String,
    pub models: Vec<String>,
    pub counts: Vec<i64>,
}

fn sort_labeled_counts(labels: &mut Vec<String>, counts: &mut Vec<i64>, sort: i64) {
    let mut pairs: Vec<(String, i64)> = labels.drain(..).zip(counts.drain(..)).collect();

    match sort {
        1 => pairs.sort_by(|a, b| b.0.cmp(&a.0)),
        2 => pairs.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0))),
        3 => pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0))),
        _ => pairs.sort_by(|a, b| a.0.cmp(&b.0)),
    }

    for (label, count) in pairs {
        labels.push(label);
        counts.push(count);
    }
}

impl ACamera {
    // get all camera makes and models from db
    pub fn get_from_db(sort: i64) -> Result<Vec<Self>, String> {
        let conn = open_conn()?;
        let query = format!("SELECT UPPER(a.e_make), a.e_model, count(a.id) as count
            FROM afiles a
            JOIN afolders b ON a.folder_id = b.id
            WHERE a.e_make IS NOT NULL AND a.e_model IS NOT NULL
                AND {}{} AND {}
            GROUP BY UPPER(a.e_make), a.e_model
            ORDER BY UPPER(a.e_make), a.e_model", AFile::live_photo_companion_exclusion_condition(), AFile::album_filter_sql("a"), AFile::search_exclusion_condition("b"));

        let mut stmt = conn.prepare(query.as_str()).map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![], |row| {
                let make: String = row.get(0)?;
                let model: String = row.get(1)?;
                let count: i64 = row.get(2)?;
                Ok((make, model, count))
            })
            .map_err(|e| e.to_string())?;

        let mut hash_map: HashMap<String, (Vec<String>, Vec<i64>)> = HashMap::new();

        for row_result in rows {
            let (make, model, count) = row_result.map_err(|e| e.to_string())?;
            let entry = hash_map
                .entry(make)
                .or_insert_with(|| (Vec::new(), Vec::new()));
            entry.0.push(model); // Push model to Vec<String>
            entry.1.push(count); // Push count to Vec<i64>
        }

        let mut cameras: Vec<Self> = hash_map
            .into_iter()
            .map(|(make, (mut models, mut counts))| {
                sort_labeled_counts(&mut models, &mut counts, sort);
                Self {
                    make,
                    models,
                    counts,
                }
            })
            .collect();

        match sort {
            1 => cameras.sort_by(|a, b| b.make.cmp(&a.make)),
            2 => cameras.sort_by(|a, b| {
                a.counts
                    .iter()
                    .sum::<i64>()
                    .cmp(&b.counts.iter().sum::<i64>())
                    .then_with(|| a.make.cmp(&b.make))
            }),
            3 => cameras.sort_by(|a, b| {
                b.counts
                    .iter()
                    .sum::<i64>()
                    .cmp(&a.counts.iter().sum::<i64>())
                    .then_with(|| a.make.cmp(&b.make))
            }),
            _ => cameras.sort_by(|a, b| a.make.cmp(&b.make)),
        }

        Ok(cameras)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ALens {
    pub make: String,
    pub models: Vec<String>,
    pub counts: Vec<i64>,
}

impl ALens {
    // get all lens makes and models from db
    pub fn get_from_db(sort: i64) -> Result<Vec<Self>, String> {
        let conn = open_conn()?;
        let query = format!("SELECT UPPER(a.e_lens_make), a.e_lens_model, count(a.id) as count
            FROM afiles a
            JOIN afolders b ON a.folder_id = b.id
            WHERE a.e_lens_make IS NOT NULL AND a.e_lens_model IS NOT NULL
                AND {}{} AND {}
            GROUP BY UPPER(a.e_lens_make), a.e_lens_model
            ORDER BY UPPER(a.e_lens_make), a.e_lens_model", AFile::live_photo_companion_exclusion_condition(), AFile::album_filter_sql("a"), AFile::search_exclusion_condition("b"));

        let mut stmt = conn.prepare(query.as_str()).map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![], |row| {
                let make: String = row.get(0)?;
                let model: String = row.get(1)?;
                let count: i64 = row.get(2)?;
                Ok((make, model, count))
            })
            .map_err(|e| e.to_string())?;

        let mut hash_map: HashMap<String, (Vec<String>, Vec<i64>)> = HashMap::new();

        for row_result in rows {
            let (make, model, count) = row_result.map_err(|e| e.to_string())?;
            let entry = hash_map
                .entry(make)
                .or_insert_with(|| (Vec::new(), Vec::new()));
            entry.0.push(model);
            entry.1.push(count);
        }

        let mut lenses: Vec<Self> = hash_map
            .into_iter()
            .map(|(make, (mut models, mut counts))| {
                sort_labeled_counts(&mut models, &mut counts, sort);
                Self {
                    make,
                    models,
                    counts,
                }
            })
            .collect();

        match sort {
            1 => lenses.sort_by(|a, b| b.make.cmp(&a.make)),
            2 => lenses.sort_by(|a, b| {
                a.counts
                    .iter()
                    .sum::<i64>()
                    .cmp(&b.counts.iter().sum::<i64>())
                    .then_with(|| a.make.cmp(&b.make))
            }),
            3 => lenses.sort_by(|a, b| {
                b.counts
                    .iter()
                    .sum::<i64>()
                    .cmp(&a.counts.iter().sum::<i64>())
                    .then_with(|| a.make.cmp(&b.make))
            }),
            _ => lenses.sort_by(|a, b| a.make.cmp(&b.make)),
        }

        Ok(lenses)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ALocation {
    pub cc: String,
    pub admin1: String,
    pub names: Vec<String>,
    pub counts: Vec<i64>,
}

impl ALocation {
    // get all location admin1 and names from db
    pub fn get_from_db(sort: i64) -> Result<Vec<Self>, String> {
        let conn = open_conn()?;

        let query = format!("SELECT COALESCE(a.geo_cc, ''), COALESCE(a.geo_admin1, ''), COALESCE(a.geo_name, ''), count(a.id) as count
            FROM afiles a
            JOIN afolders b ON a.folder_id = b.id
            WHERE (COALESCE(a.geo_cc, '') <> ''
                OR COALESCE(a.geo_admin1, '') <> ''
                OR COALESCE(a.geo_name, '') <> '')
                AND {}{} AND {}
            GROUP BY COALESCE(a.geo_cc, ''), COALESCE(a.geo_admin1, ''), COALESCE(a.geo_name, '')
            ORDER BY a.geo_cc, a.geo_admin1, a.geo_name", AFile::live_photo_companion_exclusion_condition(), AFile::album_filter_sql("a"), AFile::search_exclusion_condition("b"));

        let mut stmt = conn.prepare(query.as_str()).map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![], |row| {
                let cc: String = row.get(0)?;
                let admin1: String = row.get(1)?;
                let name: String = row.get(2)?;
                let count: i64 = row.get(3)?;
                Ok((cc, admin1, name, count))
            })
            .map_err(|e| e.to_string())?;

        let mut hash_map: HashMap<(String, String), (Vec<String>, Vec<i64>)> = HashMap::new();

        for row in rows {
            let (cc, admin1, name, count) = row.map_err(|e| e.to_string())?;
            let entry = hash_map
                .entry((cc, admin1))
                .or_insert_with(|| (Vec::new(), Vec::new()));
            entry.0.push(name); // Push name to Vec<String>
            entry.1.push(count); // Push count to Vec<i64>
        }

        let mut locations: Vec<Self> = hash_map
            .into_iter()
            .map(|((cc, admin1), (mut names, mut counts))| {
                sort_labeled_counts(&mut names, &mut counts, sort);
                Self {
                    cc,
                    admin1,
                    names,
                    counts,
                }
            })
            .collect();

        // Sort the locations by admin1
        match sort {
            1 => locations.sort_by(|a, b| b.admin1.cmp(&a.admin1)),
            2 => locations.sort_by(|a, b| {
                a.counts
                    .iter()
                    .sum::<i64>()
                    .cmp(&b.counts.iter().sum::<i64>())
                    .then_with(|| a.admin1.cmp(&b.admin1))
            }),
            3 => locations.sort_by(|a, b| {
                b.counts
                    .iter()
                    .sum::<i64>()
                    .cmp(&a.counts.iter().sum::<i64>())
                    .then_with(|| a.admin1.cmp(&b.admin1))
            }),
            _ => locations.sort_by(|a, b| a.admin1.cmp(&b.admin1)),
        }

        Ok(locations)
    }
}

/// A map thumbnail cluster. `file_id` identifies a representative image for
/// the cluster, while `count` contains every matching photo in the cell.
#[derive(Debug, Serialize, Deserialize)]
pub struct AGpsMapPoint {
    pub rank: i64,
    pub lat: f64,
    pub lon: f64,
    pub count: i64,
    pub file_id: i64,
}

impl AGpsMapPoint {
    pub fn get_map_points_from_db(params: &QueryParams) -> Result<Vec<Self>, String> {
        let conn = open_conn()?;
        let (joins, where_clause, sql_params) = AFile::build_search_query_parts(params);
        let query = format!(
            "SELECT AVG(gps_latitude) AS lat, AVG(gps_longitude) AS lon, COUNT(*) AS cnt, id AS file_id, MIN(query_rank) AS query_rank
             FROM (
                 SELECT a.id, a.gps_latitude, a.gps_longitude, ROW_NUMBER() OVER (ORDER BY {}) AS query_rank
                 FROM afiles a
                 LEFT JOIN afolders b ON a.folder_id = b.id
                 LEFT JOIN albums c ON b.album_id = c.id
                 {}{} AND a.gps_latitude IS NOT NULL AND a.gps_longitude IS NOT NULL
                 GROUP BY a.id
             )
             GROUP BY ROUND(gps_latitude, 2), ROUND(gps_longitude, 2)",
            AFile::build_order_clause(params), joins, where_clause,
        );
        let final_params: Vec<&dyn ToSql> = sql_params.iter().map(|p| p.as_ref()).collect();
        let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
        let points = stmt
            .query_map(final_params.as_slice(), |row| {
                Ok(Self {
                    lat: row.get(0)?,
                    lon: row.get(1)?,
                    count: row.get(2)?,
                    file_id: row.get(3)?,
                    rank: row.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        Ok(points)
    }
}

const MAX_IDLE_DB_CONNECTIONS: usize = 16;
/// get connection to the db
static CONN_POOL: Mutex<Vec<(String, Connection)>> = Mutex::new(Vec::new());
/// Path of the library db currently known to be corrupt. Corruption state is stored per-path
/// (not a bare bool) so `is_database_corrupted()` is always relative to the *current* library:
/// when the current library changes (switch / remove / hide), a stale mark for another path no
/// longer matches, so a healthy library is never falsely reported as corrupt.
static CORRUPTED_DB_PATH: Mutex<Option<String>> = Mutex::new(None);

/// Message returned when the current library is flagged corrupt. Shared so callers (e.g.
/// switch_library) can decide from the returned error itself instead of re-reading the global flag.
pub const DB_CORRUPTED_MSG: &str = "Database is corrupted. Please switch to another library.";

/// Lock the corruption mark, recovering the guard if the mutex was poisoned. The guarded value is
/// a plain `Option<String>` that is always safe to read, so a poison must never fail *open* into
/// reporting a known-corrupt library as healthy.
fn corrupted_path_guard() -> std::sync::MutexGuard<'static, Option<String>> {
    CORRUPTED_DB_PATH
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Cheap, path-relative corruption check for the hot `open_conn` path: the caller has already
/// resolved the current db path, so this does no config read (just a mutex + string compare).
fn is_path_corrupted(path: &str) -> bool {
    corrupted_path_guard().as_deref() == Some(path)
}

pub fn is_database_corrupted() -> bool {
    match t_storage::get_current_db_path() {
        Ok(path) => is_path_corrupted(&path),
        Err(e) => {
            // This bool is the sole signal behind the startup guards and the UI banner; a transient
            // config-read failure must be diagnosable rather than silently reported as healthy.
            eprintln!("is_database_corrupted: failed to resolve current db path: {}", e);
            false
        }
    }
}

fn mark_db_corrupted(path: &str) {
    *corrupted_path_guard() = Some(path.to_string());
}

fn clear_db_corrupted(path: &str) {
    let mut guard = corrupted_path_guard();
    if guard.as_deref() == Some(path) {
        *guard = None;
    }
}

/// Check existing data pages before migrations; never modify or rebuild the database.
fn database_is_corrupt(path: &str) -> Result<bool, String> {
    let check = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|conn| {
            conn.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0))
        });
    match check {
        Ok(result) => Ok(result != "ok"),
        Err(error) if matches!(error.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
        ) => Ok(true),
        Err(error) => Err(error.to_string()),
    }
}

/// Detect corruption errors surfaced by initialization after the integrity check.
fn is_corruption_error(err: &str) -> bool {
    let err = err.to_lowercase();
    err.contains("database disk image is malformed") || err.contains("file is not a database")
}

/// A pooled connection that returns to the global pool on Drop.
pub(crate) struct PooledConn(
    Option<(String, Connection)>,
    t_storage::DbConnectionLease,
    Arc<crate::metadata::xmp::writeback::QueueNotification>,
    Arc<AtomicU64>,
    Arc<AtomicBool>,
);

impl PooledConn {
    fn new(entry: (String, Connection), lease: t_storage::DbConnectionLease) -> Self {
        let generation = catalog_write_gen_for_path(&entry.0);
        let catalog_dirty = Arc::new(AtomicBool::new(false));
        let hook_gen = Arc::clone(&generation);
        let hook_dirty = Arc::clone(&catalog_dirty);
        let notification =
            crate::metadata::xmp::writeback::observe_queue_with_callback(&entry.1, move |table| {
                if note_catalog_table_mutation(&hook_gen, table) {
                    hook_dirty.store(true, Ordering::Release);
                }
            });
        Self(Some(entry), lease, notification, generation, catalog_dirty)
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_DB_PATH: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

impl Drop for PooledConn {
    fn drop(&mut self) {
        if let Some((_, conn)) = &mut self.0 {
            // Never return a connection with an uncommitted transaction to the pool.
            if !conn.is_autocommit() {
                let _ = conn.execute_batch("ROLLBACK");
            }
        }
        // `update_hook` fires before COMMIT, so a concurrent WAL reader can observe
        // the pre-commit snapshot under the pre-commit generation. Bump generation
        // again after the connection finishes its transaction so any stale snapshot
        // cached during the write is invalidated immediately.
        if self.4.swap(false, Ordering::AcqRel) {
            self.3.fetch_add(1, Ordering::Release);
        }
        if let Some((path, _)) = &self.0 {
            self.2.returned(path);
        }
        #[cfg(test)]
        if TEST_DB_PATH.with(|path| path.borrow().is_some()) {
            return;
        }
        if let Some(entry) = self.0.take() {
            if entry.1.is_autocommit() {
                if let Ok(mut pool) = CONN_POOL.lock() {
                    // Excess idle connections retain database/WAL file descriptors.
                    if pool.len() < MAX_IDLE_DB_CONNECTIONS {
                        pool.push(entry);
                    }
                }
            }
        }
    }
}

impl Deref for PooledConn {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.0.as_ref().unwrap().1
    }
}

impl DerefMut for PooledConn {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.0.as_mut().unwrap().1
    }
}

fn setup_conn(conn: &Connection) -> Result<(), String> {
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| format!("Failed to set SQLite busy timeout: {}", e))?;
    conn.query_row("PRAGMA journal_mode = WAL", [], |row| {
        row.get::<_, String>(0)
    })
    .map_err(|e| format!("Failed to enable WAL mode: {}", e))?;
    conn.execute("PRAGMA synchronous = NORMAL", [])
        .map_err(|e| format!("Failed to set SQLite synchronous mode: {}", e))?;
    conn.execute("PRAGMA foreign_keys = ON", [])
        .map_err(|e| format!("Failed to enable foreign keys: {}", e))?;
    Ok(())
}

fn create_conn() -> Result<(String, Connection), String> {
    let path = t_storage::get_current_db_path()
        .map_err(|e| format!("Failed to get the database file path: {}", e))?;
    let conn = Connection::open(&path)
        .map_err(|e| format!("Failed to open database connection: {}", e))?;
    setup_conn(&conn)?;
    Ok((path, conn))
}

pub(crate) fn clear_conn_pool() {
    invalidate_query_page_caches();
    if let Ok(mut pool) = CONN_POOL.lock() {
        pool.clear();
    }
}

pub(crate) fn open_conn() -> Result<PooledConn, String> {
    let lease = t_storage::DbConnectionLease::acquire()?;
    #[cfg(test)]
    if let Some(path) = TEST_DB_PATH.with(|path| path.borrow().clone()) {
        let conn = Connection::open(&path).map_err(|e| e.to_string())?;
        setup_conn(&conn)?;
        return Ok(PooledConn::new((path, conn), lease));
    }
    let current_path = t_storage::get_current_db_path()
        .map_err(|e| format!("Failed to get the database file path: {}", e))?;
    if is_path_corrupted(&current_path) {
        return Err(DB_CORRUPTED_MSG.to_string());
    }
    if let Ok(mut pool) = CONN_POOL.lock() {
        // Only reuse connections pointing to the same DB file
        while let Some((path, conn)) = pool.pop() {
            if path == current_path {
                return Ok(PooledConn::new((path, conn), lease));
            }
            // Stale connection for a different library — drop it
        }
    }
    Ok(PooledConn::new(create_conn()?, lease))
}

/// create all tables if not exists
pub fn create_db() -> Result<(), String> {
    let _lease = t_storage::DbConnectionLease::acquire()?;
    let path = t_storage::get_current_db_path()?;
    // Re-evaluating this library: clear any stale corrupt mark for it before checking.
    clear_db_corrupted(&path);
    if Path::new(&path).exists() {
        // An inconclusive pre-check (Err) must NOT abort: a read-only quick_check can fail on a
        // perfectly healthy WAL db that needs recovery after an unclean shutdown. Fall through to
        // create_db_internal, which opens read-write (running WAL recovery + migrations) and whose
        // is_corruption_error fallback below still catches genuine corruption.
        match database_is_corrupt(&path) {
            Ok(true) => {
                eprintln!("create_db: corruption detected for '{}'", path);
                mark_db_corrupted(&path);
                return Err(DB_CORRUPTED_MSG.to_string());
            }
            Ok(false) => {}
            Err(e) => {
                eprintln!("create_db: integrity pre-check skipped ({}); falling back to migration open", e)
            }
        }
    }
    // Catch page-level corruption that surfaces while the migrations open the db read-write, so
    // the flag is raised and the UI shows the switch-library banner instead of raw errors.
    match create_db_internal() {
        Ok(()) => {
            crate::metadata::xmp::writeback::database_changed(&path);
            Ok(())
        }
        Err(err) if is_corruption_error(&err) => {
            eprintln!("create_db: database corruption detected for '{}': {}", path, err);
            mark_db_corrupted(&path);
            Err(DB_CORRUPTED_MSG.to_string())
        }
        Err(err) => Err(err),
    }
}

fn create_db_internal() -> Result<(), String> {
    let conn = open_conn()?;

    // albums table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS albums (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            path TEXT NOT NULL,
            created_at INTEGER,
            modified_at INTEGER,
            display_order_id INTEGER,
            cover_file_id INTEGER,
            description TEXT,
            indexed INTEGER DEFAULT 0,
            total INTEGER DEFAULT 0,
            skipped_count INTEGER NOT NULL DEFAULT 0,
            skipped_size INTEGER NOT NULL DEFAULT 0,
            failed_count INTEGER NOT NULL DEFAULT 0,
            failed_size INTEGER NOT NULL DEFAULT 0,
            merged_count INTEGER NOT NULL DEFAULT 0,
            merged_size INTEGER NOT NULL DEFAULT 0,
            last_scan_time INTEGER DEFAULT 0
        )",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_albums_name ON albums(name)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_albums_path ON albums(path)",
        [],
    )
    .map_err(|e| e.to_string())?;

    // folders table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS afolders (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            album_id INTEGER NOT NULL,
            name TEXT NOT NULL,
            path TEXT NOT NULL,
            created_at INTEGER,
            modified_at INTEGER,
            is_favorite INTEGER,
            is_excluded_from_search INTEGER DEFAULT 0,
            has_subfolders INTEGER,
            inode INTEGER,
            FOREIGN KEY (album_id) REFERENCES albums(id) ON DELETE CASCADE
        )",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afolders_album_id ON afolders(album_id)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afolders_name ON afolders(name)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afolders_path ON afolders(path)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afolders_is_favorite ON afolders(is_favorite)",
        [],
    )
    .map_err(|e| e.to_string())?;

    // files table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS afiles (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            folder_id INTEGER NOT NULL,
            name TEXT NOT NULL,
            name_pinyin TEXT,
            size INTEGER NOT NULL,
            file_type INTEGER,
            format_label TEXT,
            created_at INTEGER,
            modified_at INTEGER,
            inode INTEGER,
            taken_date INTEGER,
            width INTEGER,
            height INTEGER,
            duration INTEGER,
            icc_profile TEXT,
            color_space TEXT,
            bit_depth INTEGER,
            is_favorite INTEGER,
            rating INTEGER NOT NULL DEFAULT 0,
            culling_flag INTEGER NOT NULL DEFAULT 0,
            rotate INTEGER,
            comments TEXT,
            has_tags INTEGER,
            has_faces INTEGER DEFAULT 0,
            e_make TEXT,
            e_model TEXT,
            e_lens_make TEXT,
            e_lens_model TEXT,
            e_date_time TEXT,
            e_exposure_bias TEXT,
            e_exposure_time TEXT,
            e_f_number TEXT,
            e_focal_length TEXT,
            e_iso_speed TEXT,
            e_flash TEXT,
            e_orientation INTEGER,
            e_title TEXT,
            e_headline TEXT,
            e_description TEXT,
            e_artist TEXT,
            e_copyright TEXT,
            e_software TEXT,
            gps_latitude REAL,
            gps_longitude REAL,
            gps_altitude REAL,
            geo_name TEXT,
            geo_admin1 TEXT,
            geo_admin2 TEXT,
            geo_cc TEXT,
            e_sublocation TEXT,
            e_city TEXT,
            e_state TEXT,
            e_country TEXT,
            e_country_code TEXT,
            embeds BLOB,
            last_scan_time INTEGER DEFAULT 0,
            content_identifier TEXT,
            media_subtype TEXT,
            live_photo_video_id INTEGER,
            motion_photo_offset INTEGER,
            cloud_only INTEGER NOT NULL DEFAULT 0,
            metadata_pending INTEGER NOT NULL DEFAULT 0,
            added_at INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (folder_id) REFERENCES afolders(id) ON DELETE CASCADE
        )",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_folder_id ON afiles(folder_id)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_name ON afiles(name)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_name_pinyin ON afiles(name_pinyin)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_file_type ON afiles(file_type)",
        [],
    )
    .map_err(|e| e.to_string())?;

    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_taken_date ON afiles(taken_date)",
        [],
    )
    .map_err(|e| e.to_string())?;
    // Map viewport queries filter by both coordinates. Keep non-geotagged media
    // out of this index so large libraries stay responsive while panning.
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_gps_coordinates
         ON afiles(gps_latitude, gps_longitude)
         WHERE gps_latitude IS NOT NULL AND gps_longitude IS NOT NULL",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_is_favorite ON afiles(is_favorite)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_has_tags ON afiles(has_tags)",
        [],
    )
    .map_err(|e| e.to_string())?;

    // Migration: Add has_faces column if it doesn't exist
    // We try to add it, if it fails it likely exists.
    // Ideally we should check strict versioning but for now this is robust enough for simple addition.
    let _ = conn.execute(
        "ALTER TABLE afiles ADD COLUMN has_faces INTEGER DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE afiles ADD COLUMN rating INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE afiles ADD COLUMN culling_flag INTEGER NOT NULL DEFAULT 0",
        [],
    );

    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_rating ON afiles(rating)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_culling_flag ON afiles(culling_flag)",
        [],
    )
    .map_err(|e| e.to_string())?;

    // Create index for has_faces
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_has_faces ON afiles(has_faces)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_make_model ON afiles(e_make, e_model)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_lens_make_model ON afiles(e_lens_make, e_lens_model)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_artist ON afiles(e_artist COLLATE NOCASE)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_geo_name ON afiles(geo_name)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_geo_admin1 ON afiles(geo_admin1)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_geo_admin2 ON afiles(geo_admin2)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_geo_cc ON afiles(geo_cc)",
        [],
    )
    .map_err(|e| e.to_string())?;

    // file thumbnail table
    // NOTE: New columns (thumb_key, thumb_mtime, thumb_size, updated_at) are added
    // by migration v3. They are included here so that fresh databases get the full
    // schema immediately; for existing databases CREATE TABLE IF NOT EXISTS is a
    // no-op and migration v3 will ALTER TABLE to add them.
    conn.execute(
        "CREATE TABLE IF NOT EXISTS athumbs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            file_id INTEGER NOT NULL UNIQUE,
            error_code INTEGER NOT NULL,
            thumb_data BLOB,
            thumb_key TEXT,
            thumb_mtime INTEGER,
            thumb_size INTEGER,
            updated_at INTEGER,
            FOREIGN KEY (file_id) REFERENCES afiles(id) ON DELETE CASCADE
        )",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_athumbs_file_id ON athumbs(file_id)",
        [],
    )
    .map_err(|e| e.to_string())?;
    // thumb_key index: may fail on pre-migration DBs where the column doesn't
    // exist yet. Migration v3 will create it after adding the column.
    let _ = conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_athumbs_thumb_key ON athumbs(thumb_key)",
        [],
    );

    // tags table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS atags (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL UNIQUE
        )",
        [],
    )
    .map_err(|e| e.to_string())?;
    // file_tags table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS afile_tags (
            file_id INTEGER NOT NULL,
            tag_id INTEGER NOT NULL,
            PRIMARY KEY (file_id, tag_id),
            FOREIGN KEY (file_id) REFERENCES afiles(id) ON DELETE CASCADE,
            FOREIGN KEY (tag_id) REFERENCES atags(id) ON DELETE CASCADE
        )",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afile_tags_file_id ON afile_tags(file_id)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afile_tags_tag_id ON afile_tags(tag_id)",
        [],
    )
    .map_err(|e| e.to_string())?;

    // collections table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS acollections (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            sort_order INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        )",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_acollections_sort ON acollections(sort_order, id)",
        [],
    )
    .map_err(|e| e.to_string())?;

    // collection files table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS acollections_files (
            collection_id INTEGER NOT NULL,
            file_id INTEGER NOT NULL,
            added_at INTEGER NOT NULL,
            PRIMARY KEY (collection_id, file_id),
            FOREIGN KEY (collection_id) REFERENCES acollections(id) ON DELETE CASCADE,
            FOREIGN KEY (file_id) REFERENCES afiles(id) ON DELETE CASCADE
        )",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_acollections_files_file ON acollections_files(file_id)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_acollections_files_collection_added ON acollections_files(collection_id, added_at DESC, file_id)",
        [],
    )
    .map_err(|e| e.to_string())?;

    // persons table (for face recognition)
    conn.execute(
        "CREATE TABLE IF NOT EXISTS persons (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT,
            cover_face_id INTEGER,
            thumbnail BLOB,
            created_at INTEGER,
            is_named INTEGER NOT NULL DEFAULT 0,
            is_hidden INTEGER NOT NULL DEFAULT 0,
            is_pinned INTEGER NOT NULL DEFAULT 0,
            centroid BLOB,
            centroid_count INTEGER NOT NULL DEFAULT 0,
            updated_at INTEGER,
            birth_date TEXT
        )",
        [],
    )
    .map_err(|e| e.to_string())?;
    if !crate::metadata::xmp::table_has_columns(&conn, "persons", &["birth_date"]).unwrap_or(true) {
        let _ = conn.execute("ALTER TABLE persons ADD COLUMN birth_date TEXT", []);
    }

    // Migration: add thumbnail column if not exists (for existing databases)
    let _ = conn.execute("ALTER TABLE persons ADD COLUMN thumbnail BLOB", []);
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_persons_name ON persons(name)",
        [],
    )
    .map_err(|e| e.to_string())?;
    // faces table (for face recognition)
    conn.execute(
        "CREATE TABLE IF NOT EXISTS faces (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            file_id INTEGER NOT NULL,
            bbox TEXT,
            embedding BLOB,
            person_id INTEGER,
            created_at INTEGER,
            assignment_source INTEGER NOT NULL DEFAULT 0,
            is_ignored INTEGER NOT NULL DEFAULT 0,
            embedding_version INTEGER NOT NULL DEFAULT 1,
            quality_score REAL NOT NULL DEFAULT 0.0,
            FOREIGN KEY (file_id) REFERENCES afiles(id) ON DELETE CASCADE,
            FOREIGN KEY (person_id) REFERENCES persons(id) ON DELETE SET NULL
        )",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_faces_file_id ON faces(file_id)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_faces_person_id ON faces(person_id)",
        [],
    )
    .map_err(|e| e.to_string())?;
    // person groups (many-to-many with people)
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS person_groups (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL UNIQUE COLLATE NOCASE,
            sort_order INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS person_group_members (
            group_id INTEGER NOT NULL,
            person_id INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            PRIMARY KEY (group_id, person_id),
            FOREIGN KEY (group_id) REFERENCES person_groups(id) ON DELETE CASCADE,
            FOREIGN KEY (person_id) REFERENCES persons(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_pgm_person
            ON person_group_members(person_id);",
    )
    .map_err(|e| e.to_string())?;
    // file hashes table (for deduplication)
    conn.execute(
        "CREATE TABLE IF NOT EXISTS file_hashes (
            file_id INTEGER PRIMARY KEY,
            hash TEXT NOT NULL,
            content_hash TEXT,
            file_size INTEGER NOT NULL,
            mtime INTEGER NOT NULL,
            computed_at INTEGER NOT NULL,
            FOREIGN KEY (file_id) REFERENCES afiles(id) ON DELETE CASCADE
        )",
        [],
    )
    .map_err(|e| e.to_string())?;
    let has_content_hash: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('file_hashes') WHERE name = 'content_hash')",
            [],
            |row| row.get(0),
        )
        .unwrap_or(false);
    if !has_content_hash {
        conn.execute("ALTER TABLE file_hashes ADD COLUMN content_hash TEXT", [])
            .map_err(|e| e.to_string())?;
    }
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_file_hashes_hash_size ON file_hashes(hash, file_size)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_file_hashes_content_hash ON file_hashes(content_hash) WHERE content_hash IS NOT NULL",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_file_hashes_mtime ON file_hashes(mtime)",
        [],
    )
    .map_err(|e| e.to_string())?;

    // duplicate groups table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS duplicate_groups (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            hash TEXT NOT NULL,
            file_size INTEGER NOT NULL,
            file_count INTEGER NOT NULL,
            total_size INTEGER NOT NULL,
            reviewed INTEGER NOT NULL DEFAULT 0,
            updated_at INTEGER NOT NULL
        )",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE UNIQUE INDEX IF NOT EXISTS uidx_duplicate_groups_hash_size ON duplicate_groups(hash, file_size)",
        [],
    )
    .map_err(|e| e.to_string())?;

    // duplicate group items table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS duplicate_group_items (
            group_id INTEGER NOT NULL,
            file_id INTEGER NOT NULL,
            is_keep INTEGER NOT NULL DEFAULT 0,
            is_selected INTEGER NOT NULL DEFAULT 0,
            score REAL NOT NULL DEFAULT 0,
            PRIMARY KEY (group_id, file_id),
            FOREIGN KEY (group_id) REFERENCES duplicate_groups(id) ON DELETE CASCADE,
            FOREIGN KEY (file_id) REFERENCES afiles(id) ON DELETE CASCADE
        )",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_dup_items_group ON duplicate_group_items(group_id)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_dup_items_file ON duplicate_group_items(file_id)",
        [],
    )
    .map_err(|e| e.to_string())?;

    // Run schema migrations after base tables are ensured.
    crate::t_migration::check_and_migrate(&conn)?;
    crate::metadata::xmp::initialize(&conn)?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_content_identifier ON afiles(content_identifier)",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_afiles_live_photo_video_id ON afiles(live_photo_video_id)",
        [],
    )
    .map_err(|e| e.to_string())?;

    Ok(())
}

#[cfg(test)]
mod favorites_filter_tests {
    use super::*;

    #[test]
    fn favorite_filter_intersects_any_smart_rules_without_changing_them() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE albums(id INTEGER PRIMARY KEY, path TEXT, file_types INTEGER, small_image_filter INTEGER, excluded_folders TEXT);
            INSERT INTO albums VALUES(1, '/', 7, NULL, '[]');
            CREATE TABLE afolders(id INTEGER PRIMARY KEY, album_id INTEGER, path TEXT, is_excluded_from_search INTEGER);
            INSERT INTO afolders VALUES(1, 1, '/photos', 0);
            CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, live_photo_video_id INTEGER, width INTEGER, height INTEGER, file_type INTEGER, rating INTEGER, is_favorite INTEGER);
            INSERT INTO afiles VALUES(1,1,NULL,1000,1000,1,5,1), (2,1,NULL,1000,1000,1,4,0), (3,1,NULL,1000,1000,1,0,1);").unwrap();
        let mut params: SmartQueryParams = serde_json::from_value(serde_json::json!({
            "sortType":0,"sortOrder":0,"match":"any",
            "rules":[{"id":"five","field":"rating","operator":"eq","value":5},
                     {"id":"four","field":"rating","operator":"eq","value":4}]
        })).unwrap();
        let ids = |params: &SmartQueryParams| {
            let (joins, conditions, values, _) = AFile::build_smart_query_parts(params).unwrap();
            let sql = format!("SELECT a.id FROM afiles a JOIN afolders b ON b.id=a.folder_id {joins}{conditions} ORDER BY a.id");
            let mut stmt = conn.prepare(&sql).unwrap();
            stmt.query_map(params_from_iter(values.iter()), |row| row.get::<_, i64>(0))
                .unwrap().collect::<Result<Vec<_>, _>>().unwrap()
        };
        assert_eq!(ids(&params), vec![1, 2]);
        params.favorites_only = true;
        assert_eq!(ids(&params), vec![1]);
        assert_eq!(params.rules.len(), 2);
        params.favorites_only = false;
        assert_eq!(ids(&params), vec![1, 2]);
        conn.execute_batch("UPDATE afiles SET file_type=3 WHERE id=2;").unwrap();
        for mode in ["any", "all"] {
            params.r#match = mode.to_string();
            params.file_type = 4;
            assert_eq!(ids(&params), if mode == "any" { vec![2] } else { vec![] });
            params.file_type = 2;
            assert!(ids(&params).is_empty());
            params.file_type = 0;
            assert_eq!(ids(&params), if mode == "any" { vec![1, 2] } else { vec![] });
        }
        assert_eq!(params.rules.len(), 2);
    }
}

#[cfg(test)]
mod tag_tree_query_tests {
    use super::*;

    #[test]
    fn added_order_pagination_ignores_file_dates_and_rescans() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afiles(id INTEGER PRIMARY KEY AUTOINCREMENT, taken_date INTEGER, last_scan_time INTEGER);
            INSERT INTO afiles(taken_date, last_scan_time) VALUES(300, 1), (100, 1), (200, 1);
            UPDATE afiles SET last_scan_time=2 WHERE id=1;").unwrap();
        for (direction, expected) in [(0, vec![1_i64, 2, 3]), (1, vec![3_i64, 2, 1])] {
            let order = AFile::build_order_clause_values(8, direction, 0);
            let mut ids = Vec::new();
            for offset in [0, 2] {
                let mut stmt = conn.prepare(&format!(
                    "SELECT a.id FROM afiles a ORDER BY {order} LIMIT 2 OFFSET ?1"
                )).unwrap();
                ids.extend(stmt.query_map([offset], |row| row.get::<_, i64>(0))
                    .unwrap().collect::<Result<Vec<_>, _>>().unwrap());
            }
            assert_eq!(ids, expected);
        }
        assert_eq!(AFile::build_order_clause_values(9, 1, 0), "a.id ASC");
    }

    #[test]
    fn subtree_filter_deduplicates_and_honors_visibility() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE albums(id INTEGER PRIMARY KEY, path TEXT, file_types INTEGER, small_image_filter INTEGER, excluded_folders TEXT);
            INSERT INTO albums VALUES(1, '/', 7, NULL, '[]');
            CREATE TABLE afolders(id INTEGER PRIMARY KEY, album_id INTEGER, path TEXT, is_excluded_from_search INTEGER);
            INSERT INTO afolders VALUES(1, 1, '/visible', 0), (2, 1, '/excluded', 1);
            CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, live_photo_video_id INTEGER, width INTEGER, height INTEGER);
            INSERT INTO afiles VALUES(1,1,NULL,1000,1000), (2,1,NULL,100,100), (3,1,NULL,1000,1000), (4,2,NULL,1000,1000), (5,1,3,1000,1000), (6,1,NULL,1000,1000);
            ALTER TABLE afiles ADD COLUMN file_type INTEGER DEFAULT 1;
            CREATE TABLE atags(id INTEGER PRIMARY KEY, parent_id INTEGER);
            INSERT INTO atags VALUES(10,NULL), (11,10), (12,NULL);
            CREATE TABLE afile_tags(file_id INTEGER, tag_id INTEGER, PRIMARY KEY(file_id,tag_id));
            INSERT INTO afile_tags VALUES(1,10), (1,11), (2,10), (3,10), (4,10), (5,10), (6,12);").unwrap();
        let params: QueryParams = serde_json::from_value(serde_json::json!({
            "searchFileName":"", "searchFileType":0, "sortType":0, "sortOrder":0,
            "searchAllSubfolders":"", "searchFolder":"", "startDate":0, "endDate":0,
            "calendarSort":0, "make":"", "model":"", "lensMake":"", "lensModel":"",
            "locationAdmin1":"", "locationName":"", "isFavorite":false, "rating":-1,
            "tagId":10, "personId":0
        })).unwrap();
        for (filter, expected) in [(160, vec![1_i64, 5]), (0, vec![1_i64, 2, 5])] {
            conn.execute("UPDATE albums SET small_image_filter=?1", params![filter]).unwrap();
            let (joins, conditions, values) = AFile::build_search_query_parts(&params);
            let mut stmt = conn.prepare(&format!("SELECT a.id FROM afiles a JOIN afolders b ON b.id = a.folder_id {joins} {conditions} ORDER BY a.id")).unwrap();
            let ids: Vec<i64> = stmt.query_map(rusqlite::params_from_iter(values.iter()), |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
            assert_eq!(ids, expected);
            let counts=ATag::get_counts_on(&conn).unwrap();
            assert_eq!(counts[&10],expected.len() as i64);
            assert_eq!(counts[&11],1);
            assert_eq!(counts[&12],1);
        }
    }
}

#[cfg(test)]
mod album_filter_tests {
    use super::*;

    #[test]
    fn browser_file_types_preserve_smart_album_masks() {
        for mask in [0, 1, 3, 6, 7, -1, 8] {
            assert_eq!(AFile::build_browser_file_type_condition(mask), None);
        }
        for mask in [2, 4, 5] {
            assert_eq!(AFile::build_browser_file_type_condition(mask), AFile::build_file_type_condition(mask));
            assert!(AFile::build_browser_file_type_condition(mask).is_some());
        }
        assert_eq!(AFile::build_file_type_condition(1).as_deref(), Some("(a.file_type = 1)"));
        assert_eq!(AFile::build_file_type_condition(3).as_deref(), Some("(a.file_type = 1 OR a.file_type = 2)"));
    }


    fn fixture() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE albums(id INTEGER PRIMARY KEY, path TEXT, file_types INTEGER, small_image_filter INTEGER, excluded_folders TEXT);
            INSERT INTO albums VALUES(1, '/photos', 7, 160, '[\"Exports\",\"100%_done\",\"客户\"]'), (2, '/other', 7, 0, '[]');
            CREATE TABLE afolders(id INTEGER PRIMARY KEY, album_id INTEGER, path TEXT);
            INSERT INTO afolders VALUES(1,1,'/photos'),(2,1,'/photos/Exports/nested'),(3,1,'/photos/Exports-old'),
                (4,1,'/photos/Other/Exports'),(5,1,'/photos/100%_done'),(6,1,'/photos/100XXdone'),
                (7,1,'/photos/客户/深层'),(8,2,'/other');
            CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, file_type INTEGER,
                width INTEGER, height INTEGER, live_photo_video_id INTEGER, last_scan_time INTEGER DEFAULT 0, rating INTEGER DEFAULT 5);
            INSERT INTO afiles(id,folder_id,file_type,width,height,live_photo_video_id) VALUES
                (1,1,1,159,159,NULL),(2,1,1,160,100,NULL),(3,1,1,100,160,NULL),(4,1,1,NULL,100,NULL),
                (5,1,1,0,100,NULL),(6,2,1,1000,1000,NULL),(7,3,1,1000,1000,NULL),(8,4,1,1000,1000,NULL),
                (9,5,1,1000,1000,NULL),(10,6,1,1000,1000,NULL),(11,7,1,1000,1000,NULL),
                (12,8,1,10,10,NULL),(13,1,3,1000,1000,14),(14,1,1,1000,1000,NULL),(15,1,2,1000,1000,NULL);").unwrap();
        conn.execute_batch("ALTER TABLE albums ADD COLUMN name TEXT DEFAULT '';
            ALTER TABLE albums ADD COLUMN description TEXT DEFAULT '';
            ALTER TABLE albums ADD COLUMN indexed INTEGER DEFAULT 10;
            ALTER TABLE afiles ADD COLUMN media_subtype TEXT;
            UPDATE afiles SET media_subtype='raw_jpeg_pair' WHERE id=13;").unwrap();
        conn
    }

    #[test]
    fn recently_added_query_uses_insertion_time_and_keeps_other_scope_filters() {
        let conn = fixture();
        conn.execute_batch(
            "ALTER TABLE afolders ADD COLUMN is_excluded_from_search INTEGER DEFAULT 0;
            ALTER TABLE afiles ADD COLUMN added_at INTEGER DEFAULT 0;
            UPDATE afiles SET added_at=100 WHERE id=2;
            UPDATE afiles SET added_at=99 WHERE id=3;
            UPDATE afiles SET added_at=101 WHERE id IN (6,7);",
        )
        .unwrap();
        let mut params: QueryParams = serde_json::from_value(serde_json::json!({
            "searchFileName":"","searchFileType":0,"sortType":0,"sortOrder":0,
            "searchAllSubfolders":"","searchFolder":"","startDate":0,"endDate":0,
            "calendarSort":0,"make":"","model":"","lensMake":"","lensModel":"",
            "locationAdmin1":"","locationName":"","isFavorite":false,"rating":-1,
            "tagId":0,"addedSince":100
        }))
        .unwrap();
        let query = |params: &QueryParams| {
            let (joins, conditions, values) = AFile::build_search_query_parts(params);
            let sql = format!(
                "SELECT a.id FROM afiles a JOIN afolders b ON b.id=a.folder_id {joins}{conditions} ORDER BY a.id"
            );
            conn.prepare(&sql)
                .unwrap()
                .query_map(params_from_iter(values.iter()), |row| row.get::<_, i64>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert_eq!(query(&params), vec![2, 7]); // Excluded subfolders stay excluded.
        params.search_folder = "/photos".into();
        assert_eq!(query(&params), vec![2]);
    }

    #[test]
    fn text_search_matches_creator_copyright_and_software() {
        let conn = fixture();
        conn.execute_batch(
            "ALTER TABLE afolders ADD COLUMN is_excluded_from_search INTEGER DEFAULT 0;
             ALTER TABLE afiles ADD COLUMN name TEXT;
             ALTER TABLE afiles ADD COLUMN comments TEXT;
             ALTER TABLE afiles ADD COLUMN e_title TEXT;
             ALTER TABLE afiles ADD COLUMN e_headline TEXT;
             ALTER TABLE afiles ADD COLUMN e_artist TEXT;
             ALTER TABLE afiles ADD COLUMN e_copyright TEXT;
             ALTER TABLE afiles ADD COLUMN e_software TEXT;
             ALTER TABLE afiles ADD COLUMN e_sublocation TEXT;
             ALTER TABLE afiles ADD COLUMN e_city TEXT;
             ALTER TABLE afiles ADD COLUMN e_state TEXT;
             ALTER TABLE afiles ADD COLUMN e_country TEXT;
             ALTER TABLE afiles ADD COLUMN e_country_code TEXT;
             UPDATE afiles SET e_artist = 'Morgan Rivera' WHERE id IN (6, 7);
             UPDATE afiles SET e_copyright = 'Copyright Night Studio' WHERE id = 8;
             UPDATE afiles SET e_software = 'Photo Editor 5' WHERE id = 10;
             UPDATE afiles SET e_headline = 'Summer headline' WHERE id = 12;
             UPDATE afiles SET e_sublocation = 'Fushimi Inari', e_city = 'Kyoto', e_state = 'Kansai', e_country = 'Japan', e_country_code = 'JPN' WHERE id = 2;",
        ).unwrap();
        let mut params: QueryParams = serde_json::from_value(serde_json::json!({
            "searchFileName":"","searchFileType":0,"sortType":0,"sortOrder":0,
            "searchAllSubfolders":"","searchFolder":"","startDate":0,"endDate":0,
            "calendarSort":0,"make":"","model":"","lensMake":"","lensModel":"",
            "locationAdmin1":"","locationName":"","isFavorite":false,"rating":-1,
            "tagId":0,"personId":0
        })).unwrap();

        for (term, expected) in [
            ("RIVERA", vec![7]),
            ("night studio", vec![8]),
            ("editor 5", vec![10]),
            ("headline", vec![12]),
            ("fushimi", vec![2]),
            ("KYOTO", vec![2]),
            ("kansai", vec![2]),
            ("japan", vec![2]),
            ("jpn", vec![2]),
            ("unmatched", vec![]),
        ] {
            params.search_file_name = term.into();
            let (joins, conditions, values) = AFile::build_search_query_parts(&params);
            let mut stmt = conn.prepare(&format!(
                "SELECT a.id FROM afiles a JOIN afolders b ON b.id=a.folder_id {joins}{conditions} ORDER BY a.id"
            )).unwrap();
            let ids = stmt.query_map(params_from_iter(values.iter()), |row| row.get::<_, i64>(0))
                .unwrap().collect::<Result<Vec<_>, _>>().unwrap();
            assert_eq!(ids, expected, "search term {term}");
        }
    }

    #[test]
    fn iptc_location_update_refreshes_unedited_fields_and_preserves_local_edits_and_failures() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afiles(
                id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT, name_pinyin TEXT, size INTEGER,
                file_type INTEGER, format_label TEXT, created_at INTEGER, modified_at INTEGER, inode INTEGER,
                taken_date INTEGER, width INTEGER, height INTEGER, duration INTEGER,
                icc_profile TEXT, color_space TEXT, bit_depth INTEGER,
                rating INTEGER, e_make TEXT, e_model TEXT, e_lens_make TEXT, e_lens_model TEXT,
                e_date_time TEXT, e_exposure_bias TEXT, e_exposure_time TEXT, e_f_number TEXT,
                e_focal_length TEXT, e_iso_speed TEXT, e_flash TEXT, e_orientation INTEGER,
                e_title TEXT, e_headline TEXT, e_description TEXT, e_artist TEXT, e_copyright TEXT,
                e_software TEXT, gps_latitude REAL, gps_longitude REAL, gps_altitude REAL,
                geo_name TEXT, geo_admin1 TEXT, geo_admin2 TEXT, geo_cc TEXT,
                e_sublocation TEXT, e_city TEXT, e_state TEXT, e_country TEXT, e_country_code TEXT,
                last_scan_time INTEGER, content_identifier TEXT, media_subtype TEXT,
                motion_photo_offset INTEGER, metadata_pending INTEGER DEFAULT 0,
                is_favorite INTEGER DEFAULT 0, culling_flag INTEGER DEFAULT 0, comments TEXT, has_tags INTEGER DEFAULT 0
             );
             CREATE TABLE atags(id INTEGER PRIMARY KEY, name TEXT, source TEXT, parent_id INTEGER);
             CREATE TABLE afile_tags(file_id INTEGER, tag_id INTEGER);
             INSERT INTO afiles(id, folder_id, name, file_type, e_city, e_country) VALUES(1, 1, 'a.jpg', 1, 'Paris', 'France');",
        ).unwrap();
        crate::metadata::xmp::initialize(&conn).unwrap();

        let make_file = |city: Option<&str>, country: Option<&str>| AFile {
            id: Some(1),
            folder_id: 1,
            name: "a.jpg".into(),
            name_pinyin: Some("a.jpg".into()),
            size: 100,
            companion_size: 0,
            file_type: Some(1),
            format_label: Some("JPG".into()),
            created_at: Some(1),
            modified_at: Some(1),
            inode: Some(1),
            taken_date: Some(1),
            width: Some(100),
            height: Some(100),
            duration: Some(0),
            icc_profile: None,
            color_space: None,
            bit_depth: None,
            is_favorite: None,
            rating: Some(0),
            culling_flag: Some(0),
            rotate: None,
            comments: None,
            has_tags: Some(false),
            has_faces: Some(0),
            e_make: None,
            e_model: None,
            e_lens_make: None,
            e_lens_model: None,
            e_date_time: None,
            e_exposure_bias: None,
            e_exposure_time: None,
            e_f_number: None,
            e_focal_length: None,
            e_iso_speed: None,
            e_flash: None,
            e_orientation: None,
            e_title: None,
            e_headline: None,
            e_description: None,
            e_artist: None,
            e_copyright: None,
            e_software: None,
            gps_latitude: None,
            gps_longitude: None,
            gps_altitude: None,
            geo_name: None,
            geo_admin1: None,
            geo_admin2: None,
            geo_cc: None,
            e_sublocation: None,
            e_city: city.map(str::to_owned),
            e_state: None,
            e_country: country.map(str::to_owned),
            e_country_code: None,
            file_path: None,
            album_id: None,
            album_name: None,
            has_thumbnail: None,
            has_collections: None,
            has_embedding: None,
            last_scan_time: Some(2),
            content_identifier: None,
            media_subtype: None,
            live_photo_video_id: None,
            live_photo_video_path: None,
            album_accessible: true,
            album_visible: true,
            motion_photo_offset: None,
            cloud_only: false,
            metadata_pending: false,
            edit_version_id: None,
            paired_edit_version_id: None,
            edit_dimensions: None,
            paired_edit_dimensions: None,
        };
        let read_loc = |conn: &Connection| {
            conn.query_row("SELECT e_city, e_country FROM afiles WHERE id=1", [], |r| {
                Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?))
            }).unwrap()
        };

        // 1. External edit (Paris -> Lyon) with XMP import off updates unedited field.
        AFile::update_with_conn(&mut conn, 1, &make_file(Some("Lyon"), Some("France")), false, true).unwrap();
        assert_eq!(read_loc(&conn), (Some("Lyon".into()), Some("France".into())));

        // 2. Extraction failure preserves last successful values.
        AFile::update_with_conn(&mut conn, 1, &make_file(None, None), false, false).unwrap();
        assert_eq!(read_loc(&conn), (Some("Lyon".into()), Some("France".into())));

        // 3. External deletion clears unedited field when extraction succeeds.
        AFile::update_with_conn(&mut conn, 1, &make_file(None, Some("France")), false, true).unwrap();
        assert_eq!(read_loc(&conn), (None, Some("France".into())));

        // 4. Local edit and explicit local clear (with dirty bits 4096 / 16384) are preserved.
        conn.execute("UPDATE afiles SET e_city='Marseille', e_country='' WHERE id=1", []).unwrap();
        conn.execute(
            "INSERT INTO axmp_imports(file_id, dirty) VALUES(1, 4096 | 16384)
             ON CONFLICT(file_id) DO UPDATE SET dirty = excluded.dirty",
            [],
        ).unwrap();
        AFile::update_with_conn(&mut conn, 1, &make_file(Some("Nice"), Some("Italy")), false, true).unwrap();
        assert_eq!(read_loc(&conn), (Some("Marseille".into()), Some("".into())));
    }

    #[test]
    fn offline_album_remains_in_all_files_folder_search_and_smart_queries() {
        let conn = fixture();
        conn.execute_batch(
            "ALTER TABLE afolders ADD COLUMN is_excluded_from_search INTEGER DEFAULT 0;
            ALTER TABLE afiles ADD COLUMN is_favorite INTEGER DEFAULT 1;
            ALTER TABLE afiles ADD COLUMN taken_date INTEGER DEFAULT 0;
            ALTER TABLE afiles ADD COLUMN culling_flag INTEGER DEFAULT 0;
            ALTER TABLE afiles ADD COLUMN added_at INTEGER DEFAULT 0;",
        )
        .unwrap();
        let before = AFile::get_library_visible_counts_on(&conn).unwrap().all;
        let mut album: Album = serde_json::from_value(serde_json::json!({
            "id":1,"name":"Offline","path":"/lap-test-unmounted-volume/photos",
            "file_types":7,"small_image_filter":0,"excluded_folders":[]
        }))
        .unwrap();
        t_utils::refresh_album_accessibility(&mut album);
        assert!(!album.is_accessible);
        assert_eq!(
            AFile::get_library_visible_counts_on(&conn).unwrap().all,
            before
        );
        let mut params: QueryParams = serde_json::from_value(serde_json::json!({
            "searchFileName":"","searchFileType":0,"sortType":0,"sortOrder":0,
            "searchAllSubfolders":"","searchFolder":"","startDate":0,"endDate":0,
            "calendarSort":0,"make":"","model":"","lensMake":"","lensModel":"",
            "locationAdmin1":"","locationName":"","isFavorite":false,"rating":-1,
            "tagId":0,"personId":0
        }))
        .unwrap();
        let query_ids = |params: &QueryParams| {
            let (joins, conditions, values) = AFile::build_search_query_parts(params);
            let sql = format!(
                "SELECT a.id FROM afiles a JOIN afolders b ON b.id=a.folder_id {}{} ORDER BY a.id",
                joins, conditions
            );
            let mut stmt = conn.prepare(&sql).unwrap();
            stmt.query_map(params_from_iter(values.iter()), |r| r.get::<_, i64>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        let all = query_ids(&params);
        assert!(all.contains(&2));
        params.search_folder = "/photos".into();
        assert!(query_ids(&params).contains(&2));
        params.search_folder.clear();
        assert_eq!(all, query_ids(&params)); // #351: returning to All Files must retain rows.
        let smart: SmartQueryParams = serde_json::from_value(serde_json::json!({"sortType":0,"sortOrder":0,"rules":[{"id":"rating","field":"rating","operator":"eq","value":5}]})).unwrap();
        let (joins, conditions, values, _) = AFile::build_smart_query_parts(&smart).unwrap();
        let sql = format!(
            "SELECT a.id FROM afiles a JOIN afolders b ON b.id=a.folder_id {}{} ORDER BY a.id",
            joins, conditions
        );
        let ids = conn
            .prepare(&sql)
            .unwrap()
            .query_map(params_from_iter(values.iter()), |r| r.get::<_, i64>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(ids.contains(&2));
        album.path = std::env::temp_dir().to_string_lossy().to_string();
        t_utils::refresh_album_accessibility(&mut album);
        assert!(album.is_accessible);
        assert_eq!(
            AFile::get_library_visible_counts_on(&conn).unwrap().all,
            before
        );
        assert_eq!(all, query_ids(&params));
    }

    fn visible(conn: &Connection) -> Vec<i64> {
        let query = |predicate: String| {
            let sql = format!("SELECT a.id FROM afiles a WHERE {} AND {} ORDER BY a.id",
                AFile::live_photo_companion_exclusion_condition(), predicate);
            conn.prepare(&sql).unwrap().query_map([], |row| row.get(0)).unwrap()
                .collect::<Result<Vec<i64>, _>>().unwrap()
        };
        let bulk = query(AFile::album_query_predicate("a"));
        assert_eq!(bulk, query(AFile::album_filter_predicate("a")));
        let joined_sql = format!("SELECT a.id FROM afiles a LEFT JOIN afolders b ON b.id=a.folder_id
            LEFT JOIN albums c ON c.id=b.album_id WHERE {} AND {} ORDER BY a.id",
            AFile::live_photo_companion_exclusion_condition(), AFile::album_joined_filter_predicate("a", "b", "c"));
        let joined = conn.prepare(&joined_sql).unwrap().query_map([], |row| row.get::<_,i64>(0)).unwrap()
            .collect::<Result<Vec<_>,_>>().unwrap();
        assert_eq!(bulk, joined);
        bulk
    }

    #[test]
    fn lightweight_visibility_matches_album_rules_and_missing_files() {
        let conn = fixture();
        assert!(!AFile::is_album_visible_on(&conn, 999).unwrap());
        assert!(!AFile::is_album_visible_on(&conn, 1).unwrap());
        assert!(!AFile::is_album_visible_on(&conn, 6).unwrap());
        assert!(AFile::is_album_visible_on(&conn, 2).unwrap());
        assert!(AFile::is_album_visible_on(&conn, 12).unwrap());
        conn.execute("UPDATE albums SET file_types=2 WHERE id=1", []).unwrap();
        assert!(!AFile::is_album_visible_on(&conn, 2).unwrap());
        assert!(AFile::is_album_visible_on(&conn, 15).unwrap());
    }

    #[test]
    fn excluded_paths_match_exact_relative_folder_subtrees() {
        let excluded = vec![
            "Exports".to_string(),
            "客户".to_string(),
            "Trip/2024/RAW".to_string(),
        ];
        for path in [
            "/photos/Exports",
            "/photos/Exports/nested",
            "/photos/客户/子目录",
            "/photos/Trip/2024/RAW",
            "/photos/Trip/2024/RAW/sub/img.cr3",
        ] {
            assert!(Album::path_is_excluded(Path::new("/photos"), &excluded, Path::new(path)), "{path}");
        }
        for path in [
            "/photos",
            "/photos/Exports-old",
            "/photos/Other/Exports",
            "/other/Exports",
            "/photos/Trip",
            "/photos/Trip/2024",
            "/photos/Trip/2024/RAW-2",
            "/photos/Other/Trip/2024/RAW",
        ] {
            assert!(!Album::path_is_excluded(Path::new("/photos"), &excluded, Path::new(path)), "{path}");
        }
    }

    #[test]
    fn album_filters_use_own_pixels_and_exact_first_level_folders() {
        let conn = fixture();
        // Pixel thresholds are scoped to each album.
        assert_eq!(visible(&conn), vec![2,3,4,5,7,8,10,12,13,15]);
        conn.execute("UPDATE albums SET small_image_filter=0 WHERE id=1", []).unwrap();
        assert!(visible(&conn).contains(&1));
    }

    #[test]
    fn album_filters_small_images_include_raw_but_never_hide_videos() {
        let conn = fixture();
        conn.execute("UPDATE afiles SET width=100,height=100 WHERE id IN (13,15)", []).unwrap();
        let ids = visible(&conn);
        assert!(!ids.contains(&1)); // Small regular image.
        assert!(!ids.contains(&13)); // Small RAW image.
        assert!(ids.contains(&15)); // Small video stays visible.
        conn.execute("UPDATE albums SET file_types=5 WHERE id=1", []).unwrap();
        assert!(!visible(&conn).contains(&15)); // Video type exclusion still applies.
    }

    #[test]
    fn paired_item_sizes_sum_components_without_changing_physical_sizes() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afiles(id INTEGER PRIMARY KEY, size INTEGER, live_photo_video_id INTEGER);
             INSERT INTO afiles VALUES (1,100,2),(2,200,NULL),(3,400,4),(4,50,NULL),(5,25,NULL);",
        ).unwrap();
        let query = format!(
            "SELECT a.size, {} FROM afiles a WHERE a.id IN (1,3,5) ORDER BY a.id",
            AFile::ITEM_SIZE_SQL,
        );
        let mut stmt = conn.prepare(&query).unwrap();
        let sizes = stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
            .unwrap().collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(sizes, [(100, 300), (400, 450), (25, 25)]);
        conn.execute("UPDATE afiles SET live_photo_video_id = NULL WHERE id = 3", []).unwrap();
        let size: i64 = conn.query_row(
            &format!("SELECT {} FROM afiles a WHERE id = 3", AFile::ITEM_SIZE_SQL),
            [], |row| row.get(0),
        ).unwrap();
        assert_eq!(size, 400);
    }

    #[test]
    fn album_filters_keep_photos_when_paired_raw_is_excluded() {
        let conn = fixture();
        conn.execute("UPDATE albums SET file_types=1 WHERE id=1", []).unwrap();
        let ids = visible(&conn);
        assert!(ids.contains(&14));
        assert!(!ids.contains(&13));
        assert!(!ids.contains(&15));
        conn.execute("UPDATE albums SET file_types=4 WHERE id=1", []).unwrap();
        assert_eq!(visible(&conn), vec![12,13]);
        conn.execute("UPDATE albums SET file_types=2 WHERE id=1", []).unwrap();
        assert_eq!(visible(&conn), vec![12,15]);
    }

    #[test]
    fn album_filters_sweep_preserves_all_excluded_metadata() {
        let conn = fixture();
        conn.execute("UPDATE albums SET file_types=1 WHERE id=1", []).unwrap();
        conn.execute(&format!("DELETE FROM afiles AS a WHERE last_scan_time < 1 AND {}",
            AFile::album_scan_predicate("a")), []).unwrap();
        let retained: Vec<(i64,i64)> = conn.prepare("SELECT id,rating FROM afiles ORDER BY id").unwrap()
            .query_map([], |row| Ok((row.get(0)?,row.get(1)?))).unwrap().collect::<Result<_,_>>().unwrap();
        assert_eq!(retained, vec![(1,5),(6,5),(9,5),(11,5),(13,5),(15,5)]);
        conn.execute("UPDATE albums SET file_types=7,excluded_folders='[]',small_image_filter=0", []).unwrap();
        assert_eq!(visible(&conn), vec![1,6,9,11,13,15]);
    }

    #[test]
    fn album_filters_save_is_atomic_and_preserves_ratings_on_reinclusion() {
        let mut conn = fixture();
        Album::edit_on(&mut conn,1,"Album","Description",1,320,&["Exports".into()]).unwrap();
        assert_eq!(conn.query_row("SELECT indexed FROM albums WHERE id=1", [], |row| row.get::<_,i64>(0)).unwrap(),0);
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM afiles", [], |row| row.get::<_,i64>(0)).unwrap(),15);
        assert!(conn.query_row("SELECT live_photo_video_id FROM afiles WHERE id=13", [], |row| row.get::<_,Option<i64>>(0)).unwrap().is_none());
        Album::edit_on(&mut conn,1,"Album","Description",7,0,&[]).unwrap();
        assert_eq!(conn.query_row("SELECT rating FROM afiles WHERE id=13", [], |row| row.get::<_,i64>(0)).unwrap(),5);
        assert!(visible(&conn).contains(&13));
    }

    #[test]
    fn album_filters_reject_invalid_scope_without_touching_database() {
        assert!(Album::edit(1,"name","",0,0,&[]).is_err());
        assert!(Album::edit(1,"name","",8,0,&[]).is_err());
        assert!(Album::edit(1,"name","",7,200,&[]).is_err());
        for path in ["", ".", "..", "../sibling", "a/../b", "a/./b", "a//b", "trailing/", "parent\\child", "/absolute"] {
            assert!(Album::edit(1,"name","",7,0,&[path.into()]).is_err(), "{path}");
        }
        let normalized = Album::normalize_excluded_folders(&[
            "Trip/2024/RAW".into(),
            "Trip".into(),
            "Exports".into(),
            "Exports".into(),
        ]).unwrap();
        assert_eq!(normalized, vec!["Exports", "Trip"]);
        assert_eq!(
            Album::normalize_excluded_folders(&["Trip/2024/RAW".into(), "Trip/2024-old".into()]).unwrap(),
            vec!["Trip/2024-old", "Trip/2024/RAW"]
        );
    }

    #[test]
    fn album_filters_exclude_nested_relative_folders_in_sql_queries() {
        let mut conn = fixture();
        conn.execute_batch(
            "INSERT INTO afolders VALUES (90, 1, '/photos/Trip/2024/RAW'), (91, 1, '/photos/Trip/2024/RAW/Day1'), (92, 1, '/photos/Trip/2024/JPEG');
             INSERT INTO afiles (id, folder_id, file_type, width, height, live_photo_video_id) VALUES
               (901, 90, 3, 1000, 1000, NULL),
               (902, 91, 3, 1000, 1000, NULL),
               (903, 92, 1, 1000, 1000, NULL);"
        ).unwrap();
        let before = visible(&conn);
        assert!(before.contains(&901) && before.contains(&902) && before.contains(&903));
        Album::edit_on(&mut conn, 1, "Album", "Description", 7, 0, &["Trip/2024/RAW".into()]).unwrap();
        let after = visible(&conn);
        assert!(!after.contains(&901));
        assert!(!after.contains(&902));
        assert!(after.contains(&903));
    }
}

#[cfg(test)]
mod raw_display_cache_tests {
    use super::*;
    use crate::t_raw_display::RawPreviewMode;

    #[test]
    fn small_webp_is_cached_byte_for_byte_and_large_images_are_resized() {
        let path = std::env::temp_dir().join(format!("lap-thumb-{}.webp", uuid::Uuid::new_v4()));
        image::RgbImage::new(16, 8).save(&path).unwrap();
        let original = fs::read(&path).unwrap();
        let copied = AThumb::small_original_thumbnail(path.to_str().unwrap(), 1, 16);
        let larger_than_limit = AThumb::small_original_thumbnail(path.to_str().unwrap(), 1, 15);
        let rotated = AThumb::small_original_thumbnail(path.to_str().unwrap(), 6, 16);
        fs::remove_file(path).unwrap();
        assert!(rotated.is_none());
        assert_eq!(AThumb::cache_extension(&original), Some("webp"));
        assert_eq!(copied, Some(original));
        assert!(larger_than_limit.is_none());
    }

    #[test]
    fn small_tiff_uses_jpeg_thumbnail_encoding() {
        let path = std::env::temp_dir().join(format!("lap-thumb-{}.tiff", uuid::Uuid::new_v4()));
        image::RgbImage::new(16, 8).save(&path).unwrap();
        let copied = AThumb::small_original_thumbnail(path.to_str().unwrap(), 1, 16);
        let converted = t_image::get_image_thumbnail(path.to_str().unwrap(), 1, 16);
        fs::remove_file(path).unwrap();
        assert!(copied.is_none());
        assert_eq!(AThumb::cache_extension(&converted.unwrap().unwrap()), Some("jpg"));
    }

    #[test]
    fn jpeg_repair_encodes_png_pixels_with_source_orientation_applied() {
        let path = std::env::temp_dir().join(format!("lap-thumb-{}.png", uuid::Uuid::new_v4()));
        image::RgbImage::new(16, 8).save(&path).unwrap();
        let repaired = t_image::get_image_thumbnail_with_encoding(path.to_str().unwrap(), 6, 16, true);
        fs::remove_file(path).unwrap();
        let data = repaired.unwrap().unwrap();
        assert_eq!(AThumb::cache_extension(&data), Some("jpg"));
        let decoded = image::load_from_memory(&data).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (8, 16));
    }

    #[test]
    fn legacy_small_image_row_is_treated_as_a_cache_miss() {
        let legacy = AThumb {
            id: Some(1), file_id: 42, error_code: 2, thumb_data: None,
            thumb_key: None, thumb_mtime: Some(123), thumb_size: Some(256),
            updated_at: Some(123), thumb_data_base64: None, edit_version_id: None,
        };
        assert!(AThumb::resolve_fetched_thumb_if_available(legacy, "small.jpg", false, true)
            .unwrap().is_none());
    }

    #[test]
    fn unavailable_original_preserves_cached_thumbnail_even_during_forced_refresh() {
        let thumb = AThumb {
            id: Some(1),
            file_id: 42,
            error_code: 0,
            thumb_data: Some(vec![1, 2, 3]),
            thumb_key: Some("offline-cache-key".into()),
            thumb_mtime: Some(123),
            thumb_size: Some(256),
            updated_at: Some(123),
            thumb_data_base64: Some("AQID".into()), edit_version_id: None,
        };
        let retained = AThumb::resolve_fetched_thumb_if_available(
            thumb,
            "/lap-test-unmounted-volume/image.jpg",
            true,
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(retained.thumb_data, Some(vec![1, 2, 3]));
        assert_eq!(retained.thumb_key.as_deref(), Some("offline-cache-key"));
        assert_eq!(retained.thumb_size, Some(256));
    }

    /// Set LAP_CLOUD_ONLY_FILE to run: a forced refresh must keep the cached thumbnail of an online-only file.
    #[test]
    fn forced_refresh_keeps_cached_thumbnail_of_online_only_file() {
        let Ok(path) = std::env::var("LAP_CLOUD_ONLY_FILE") else { return };
        let thumb = AThumb {
            id: Some(1), file_id: 42, error_code: 0,
            thumb_data: Some(vec![1, 2, 3]), thumb_key: Some("cloud-cache-key".into()),
            thumb_mtime: Some(123), thumb_size: Some(256), updated_at: Some(123),
            thumb_data_base64: Some("AQID".into()), edit_version_id: None,
        };
        let retained = AThumb::resolve_fetched_thumb_if_available(
            thumb, &path, true, true,
        ).unwrap().unwrap();
        assert_eq!(retained.thumb_data, Some(vec![1, 2, 3]));
        assert!(crate::t_utils::is_cloud_only_path(&path), "the thumbnail check downloaded the file");
    }

    /// Set LAP_CLOUD_ONLY_FILE to run: an online-only file keeps its thumbnail even when its date
    /// changed remotely, and a small image is not served from its original.
    #[test]
    fn online_only_thumbnail_skips_staleness_and_original_display() {
        let Ok(path) = std::env::var("LAP_CLOUD_ONLY_FILE") else { return };
        // file_id -1: nothing to delete in the real catalog if the guard is missing.
        let thumb = |error_code| AThumb {
            id: Some(1), file_id: -1, error_code, thumb_data: None, thumb_key: None,
            thumb_mtime: Some(123), thumb_size: Some(256), updated_at: Some(123), thumb_data_base64: None, edit_version_id: None,
        };
        let resolve = |t| AThumb::resolve_fetched_thumb_if_available(
            t, &path, false, true,
        ).unwrap();
        assert_eq!(resolve(thumb(0)).map(|t| t.error_code), Some(0), "a stale-dated cached thumbnail was dropped");
        assert_eq!(resolve(thumb(2)).map(|t| t.error_code), None, "a legacy small image has no cached bytes");
        assert!(crate::t_utils::is_cloud_only_path(&path));
    }

    #[test]
    fn known_offline_album_returns_cache_without_validating_or_deleting_it() {
        let original = std::env::temp_dir().join(format!("lap-offline-thumb-{}.jpg", uuid::Uuid::new_v4()));
        std::fs::write(&original, b"readable original").unwrap();
        let thumb = AThumb {
            id: Some(1), file_id: 42, error_code: 0,
            thumb_data: Some(vec![1, 2, 3]), thumb_key: Some("offline-cache-key".into()),
            thumb_mtime: Some(123), thumb_size: Some(256), updated_at: Some(123),
            thumb_data_base64: Some("AQID".into()), edit_version_id: None,
        };
        // Even an apparently readable source must not be probed or regenerated
        // once its album has been classified as offline.
        let retained = AThumb::resolve_fetched_thumb_if_available(
            thumb, original.to_str().unwrap(), true, false,
        ).unwrap().unwrap();
        assert_eq!(retained.thumb_data, Some(vec![1, 2, 3]));
        assert_eq!(retained.thumb_key.as_deref(), Some("offline-cache-key"));
        std::fs::remove_file(original).unwrap();
    }

    #[test]
    fn raw_display_cache_separates_modes_and_normalizes_missing_orientation() {
        let key = |mode, orientation| AThumb::build_thumb_key(
            "raw-display-test", 42, 512, Some(123), orientation,
            Some(RawDisplayOptions { mode, prefer_pair: false, auto_bright: false }),
        );
        for mode in [RawPreviewMode::Embedded, RawPreviewMode::Rendered] {
            let bright_key = AThumb::build_thumb_key("raw-display-test", 42, 512, Some(123), 1,
                Some(RawDisplayOptions { mode, prefer_pair: false, auto_bright: true }));
            assert_ne!(key(mode, 1), bright_key);
        }
        assert_ne!(key(RawPreviewMode::Embedded, 1), key(RawPreviewMode::Rendered, 1));
        assert_eq!(key(RawPreviewMode::Embedded, 0), key(RawPreviewMode::Embedded, 1));
        assert_ne!(key(RawPreviewMode::Embedded, 6), key(RawPreviewMode::Embedded, 1));
    }
}

#[cfg(test)]
mod file_move_tests {
    use super::*;

    #[test]
    fn moving_a_pair_uses_its_final_names_and_keeps_unreplaced_files() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afiles(
                 id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT, name_pinyin TEXT,
                 UNIQUE(folder_id, name)
             );
             CREATE TABLE athumbs(file_id INTEGER);
             INSERT INTO afiles VALUES
                 (1,1,'A.NEF','old'), (2,1,'A.JPG','old'),
                 (3,2,'A.NEF','existing'), (4,2,'A.JPG','existing'),
                 (5,2,'A(1).NEF','replaced');
             INSERT INTO athumbs VALUES (1), (4), (5);",
        ).unwrap();
        let moved = [(1, "/destination/A(1).NEF"), (2, "/destination/A(1).JPG")];
        assert_eq!(AFile::update_moved_file_group_on(&mut conn, &moved, &[5], 2).unwrap(), 2);

        for (id, name) in [(1, "A(1).NEF"), (2, "A(1).JPG")] {
            let actual = conn.query_row(
                "SELECT folder_id, name, name_pinyin FROM afiles WHERE id=?1",
                [id],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
            ).unwrap();
            assert_eq!(actual, (2, name.to_owned(), t_utils::natural_sort_key(&name.to_lowercase())));
        }
        let remaining = conn.query_row(
            "SELECT COUNT(*) FROM afiles WHERE id IN (3,4)",
            [],
            |row| row.get::<_, i64>(0),
        ).unwrap();
        assert_eq!(remaining, 2);
        let thumbs = conn.prepare("SELECT file_id FROM athumbs ORDER BY file_id").unwrap()
            .query_map([], |row| row.get::<_, i64>(0)).unwrap()
            .collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(thumbs, [1, 4]);
    }
}

#[cfg(test)]
mod batch_rename_tests {
    use super::*;

    fn fixture() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT, name_pinyin TEXT, rating INTEGER);
            CREATE UNIQUE INDEX uidx_afiles_folder_id_name ON afiles(folder_id, name);
            INSERT INTO afiles VALUES(1,1,'Trip_1.jpg','old1',5),(2,1,'Trip_2.jpg','old2',4),(3,1,'taken.jpg','old3',3);").unwrap();
        conn
    }

    fn names(conn: &Connection) -> Vec<(String, String, i64)> {
        conn.prepare("SELECT name, name_pinyin, rating FROM afiles ORDER BY id").unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap()
            .collect::<Result<_, _>>().unwrap()
    }

    #[test]
    fn shifts_and_swaps_names_with_the_real_unique_index() {
        for targets in [["Trip_2.jpg", "Trip_3.jpg"], ["Trip_2.jpg", "Trip_1.jpg"]] {
            let mut conn = fixture();
            let updates = vec![(1, "Trip_1.jpg".into(), targets[0].into(), "new1".into()),
                (2, "Trip_2.jpg".into(), targets[1].into(), "new2".into())];
            AFile::batch_rename_names_with_conn(&mut conn, &updates).unwrap();
            assert_eq!(names(&conn), vec![(targets[0].into(), "new1".into(), 5), (targets[1].into(), "new2".into(), 4), ("taken.jpg".into(), "old3".into(), 3)]);
        }
    }

    #[test]
    fn stale_names_and_final_collisions_roll_back_every_column() {
        for (old, target) in [("stale.jpg", "Trip_3.jpg"), ("Trip_2.jpg", "taken.jpg")] {
            let mut conn = fixture();
            let before = names(&conn);
            let updates = vec![(1, "Trip_1.jpg".into(), "Trip_2.jpg".into(), "new1".into()),
                (2, old.into(), target.into(), "new2".into())];
            assert!(AFile::batch_rename_names_with_conn(&mut conn, &updates).is_err());
            assert_eq!(names(&conn), before);
        }
    }
}

#[cfg(test)]
mod smart_rule_semantics_tests {
    use super::*;

    fn condition(field: &str, operator: &str, value: JsonValue) -> Result<(String, Vec<Box<dyn ToSql>>), String> {
        let rule = SmartRule { id: "test".into(), field: field.into(), operator: operator.into(), value };
        let mut values = Vec::new();
        let sql = AFile::build_smart_rule_condition(&rule, &mut Vec::new(), &mut false, &mut values)?;
        Ok((sql, values))
    }

    #[test]
    fn missing_metadata_and_zero_dimensions_have_consistent_semantics() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afiles(id INTEGER, rating INTEGER, width INTEGER, height INTEGER,
            e_make TEXT, e_model TEXT, e_lens_make TEXT, e_lens_model TEXT, geo_cc TEXT, geo_admin1 TEXT, geo_name TEXT);
            INSERT INTO afiles VALUES
                (1,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL),
                (2,0,0,0,'Canon',NULL,'Canon',NULL,'JP',NULL,NULL),
                (3,3,100,100,'Nikon','Z','Nikon','Lens','US','CA','LA'),
                (4,5,100,0,'Canon','R','Canon','Lens','JP','Tokyo','Tokyo');").unwrap();
        for (field, operator, value, expected) in [
            ("rating", "is", serde_json::json!(0), vec![1_i64,2]),
            ("rating", "is_not", serde_json::json!(0), vec![3,4]),
            ("rating", "empty", JsonValue::Null, vec![1,2]),
            ("orientation", "is", serde_json::json!("square"), vec![3]),
            ("orientation", "is", serde_json::json!("landscape"), vec![]),
            ("camera", "is_not", serde_json::json!("Canon||R"), vec![1,2,3]),
            ("lens", "is_not", serde_json::json!("Canon||Lens"), vec![1,2,3]),
            ("location", "is_not", serde_json::json!("JP||Tokyo||Tokyo"), vec![1,2,3]),
            ("width", "is", serde_json::json!(100), vec![3,4]),
        ] {
            let (sql, values) = condition(field, operator, value).unwrap();
            let mut stmt = conn.prepare(&format!("SELECT a.id FROM afiles a WHERE {sql} ORDER BY a.id")).unwrap();
            let actual = stmt.query_map(params_from_iter(values.iter()), |row| row.get::<_,i64>(0))
                .unwrap().collect::<Result<Vec<_>,_>>().unwrap();
            assert_eq!(actual, expected, "{field} {operator}");
        }
    }

    #[test]
    fn ignored_faces_do_not_satisfy_or_break_person_rules() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afiles(id INTEGER);
             CREATE TABLE faces(file_id INTEGER, person_id INTEGER, is_ignored INTEGER);
             INSERT INTO afiles VALUES (1),(2),(3),(4);
             INSERT INTO faces VALUES
                 (1,1,0),
                 (2,1,1),
                 (3,NULL,0),
                 (4,1,0),(4,1,1);",
        )
        .unwrap();
        for (operator, value, expected) in [
            ("empty", JsonValue::Null, vec![2_i64, 3]),
            ("not_empty", JsonValue::Null, vec![1, 4]),
            ("has", serde_json::json!(1), vec![1, 4]),
            ("not_has", serde_json::json!(1), vec![2, 3]),
        ] {
            let (sql, values) = condition("person", operator, value).unwrap();
            let mut stmt = conn
                .prepare(&format!("SELECT a.id FROM afiles a WHERE {sql} ORDER BY a.id"))
                .unwrap();
            let actual = stmt
                .query_map(params_from_iter(values.iter()), |row| row.get::<_, i64>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(actual, expected, "person {operator}");
        }
    }

    #[test]
    fn person_group_rules_follow_live_memberships_and_ignore_ignored_faces() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afiles(id INTEGER);
             CREATE TABLE faces(file_id INTEGER, person_id INTEGER, is_ignored INTEGER);
             CREATE TABLE person_groups(id INTEGER);
             CREATE TABLE person_group_members(group_id INTEGER, person_id INTEGER);
             INSERT INTO afiles VALUES (1),(2),(3),(4),(5);
             INSERT INTO person_groups VALUES (10);
             INSERT INTO person_group_members VALUES (10,1),(10,2);
             INSERT INTO faces VALUES
                 (1,1,0),
                 (2,1,1),
                 (3,2,0),
                 (4,2,0),(4,1,1),
                 (5,NULL,0);",
        )
        .unwrap();
        for (operator, expected) in [
            ("has", vec![1_i64, 3, 4]),
            ("not_has", vec![2, 5]),
            ("empty", vec![2, 5]),
            ("not_empty", vec![1, 3, 4]),
        ] {
            let (sql, values) = condition("person_group", operator, serde_json::json!(10)).unwrap();
            let mut stmt = conn
                .prepare(&format!("SELECT a.id FROM afiles a WHERE {sql} ORDER BY a.id"))
                .unwrap();
            let actual = stmt
                .query_map(params_from_iter(values.iter()), |row| row.get::<_, i64>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(actual, expected, "person_group {operator}");
        }
        assert!(condition("person_group", "has", serde_json::json!(null)).is_err());
    }

    #[test]
    fn invalid_numbers_ranges_and_relative_overflow_are_rejected() {
        for (field, operator, value) in [
            ("width", "is", serde_json::json!(-1)),
            ("height", "is", serde_json::json!(1.5)),
            ("duration", "is", serde_json::json!("")),
            ("rating", "is", serde_json::json!(6)),
            ("culling", "is", serde_json::json!(3)),
            ("size", "between", serde_json::json!({})),
            ("width", "between", serde_json::json!({"min":2000,"max":1000})),
            ("date_taken", "between", serde_json::json!({"start":20,"end":10})),
            ("date_taken", "in_last", serde_json::json!({"amount":i64::MAX,"unit":"year"})),
        ] {
            assert!(condition(field, operator, value).is_err(), "{field} {operator}");
        }
    }

    #[test]
    fn date_on_and_after_use_local_day_boundaries_and_keep_period_rules() {
        let chosen = chrono::Local.with_ymd_and_hms(2024, 3, 10, 12, 0, 0).earliest().unwrap().timestamp();
        let (start, end) = AFile::smart_rule_day_range(chosen).unwrap();
        assert_eq!(chrono::Local.timestamp_opt(start,0).unwrap().date_naive(), chrono::NaiveDate::from_ymd_opt(2024,3,10).unwrap());
        assert_eq!(chrono::Local.timestamp_opt(end,0).unwrap().date_naive(), chrono::NaiveDate::from_ymd_opt(2024,3,11).unwrap());
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afiles(id INTEGER, taken_date INTEGER);").unwrap();
        for (id, timestamp) in [(1,start-1),(2,start),(3,chosen),(4,end-1),(5,end)] {
            conn.execute("INSERT INTO afiles VALUES (?,?)", params![id,timestamp]).unwrap();
        }
        for (operator, expected) in [("on",vec![2_i64,3,4]),("after",vec![5]),("before",vec![1])] {
            let (sql, values) = condition("date_taken", operator, serde_json::json!({"value":start})).unwrap();
            let mut stmt = conn.prepare(&format!("SELECT a.id FROM afiles a WHERE {sql} ORDER BY a.id")).unwrap();
            let actual = stmt.query_map(params_from_iter(values.iter()), |row| row.get::<_,i64>(0))
                .unwrap().collect::<Result<Vec<_>,_>>().unwrap();
            assert_eq!(actual, expected, "{operator}");
        }
        for period in ["this_week","this_month","this_year"] {
            assert!(condition("date_taken", "is", serde_json::json!(period)).is_ok());
        }
    }
}

#[cfg(test)]
mod smart_empty_metadata_tests {
    use super::*;

    #[test]
    fn empty_rules_handle_missing_partial_and_multiple_memberships() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afiles(id INTEGER PRIMARY KEY, e_make TEXT, e_model TEXT,
                e_lens_make TEXT, e_lens_model TEXT, geo_cc TEXT, geo_admin1 TEXT, geo_name TEXT);
             CREATE TABLE acollections_files(file_id INTEGER, collection_id INTEGER);
             INSERT INTO afiles VALUES
                (1,NULL,NULL,NULL,NULL,NULL,NULL,NULL),
                (2,'','','','','','',''),
                (3,' ',' ',' ',' ',' ',' ',' '),
                (4,'Canon',NULL,'Canon',NULL,'JP',NULL,NULL),
                (5,NULL,'Model',NULL,'Lens',NULL,NULL,'Tokyo'),
                (6,NULL,NULL,NULL,NULL,NULL,'Tokyo',NULL);
             INSERT INTO acollections_files VALUES(4,10),(4,20),(5,20);"
        ).unwrap();
        for (field, present) in [
            ("collection", vec![4_i64, 5]),
            ("camera", vec![4, 5]),
            ("lens", vec![4, 5]),
            ("location", vec![4, 5, 6]),
        ] {
            for operator in ["empty", "not_empty"] {
                // Empty operators must not require a picker value, nor use a stale one.
                for value in [JsonValue::Null, serde_json::json!(123)] {
                    let rule = SmartRule { id: "test".into(), field: field.into(), operator: operator.into(), value };
                    let mut values = Vec::new();
                    let condition = AFile::build_smart_rule_condition(&rule, &mut Vec::new(), &mut false, &mut values).unwrap();
                    assert!(values.is_empty());
                    let mut stmt = conn.prepare(&format!("SELECT a.id FROM afiles a WHERE {condition} ORDER BY a.id")).unwrap();
                    let actual = stmt.query_map([], |row| row.get::<_, i64>(0)).unwrap()
                        .collect::<Result<Vec<_>, _>>().unwrap();
                    let expected: Vec<i64> = (1..=6).filter(|id| present.contains(id) == (operator == "not_empty")).collect();
                    assert_eq!(actual, expected, "{field} {operator}");
                }
            }
        }
    }
}

#[cfg(test)]
mod smart_folder_name_tests {
    use super::*;

    #[test]
    fn folder_name_matches_across_paths_independently_of_file_names() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afolders(id INTEGER PRIMARY KEY, name TEXT, path TEXT);
             CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT);
             INSERT INTO afolders VALUES
                (1,'Houses','/work/Houses'), (2,'houses','/personal/houses'),
                (3,'Trips','/work/Houses/Trips'), (4,'Other','/other');
             INSERT INTO afiles VALUES
                (1,1,'photo.jpg'), (2,2,'image.jpg'), (3,3,'child.jpg'), (4,4,'Houses.jpg');"
        ).unwrap();
        for (field, operator, expected) in [
            ("folder_name", "contains", vec![1, 2]),
            ("folder_name", "not_contains", vec![3, 4]),
            ("name", "contains", vec![4]),
        ] {
            let rule: SmartRule = serde_json::from_value(serde_json::json!({
                "id": "test", "field": field, "operator": operator, "value": "Houses"
            })).unwrap();
            let mut params = Vec::new();
            let condition = AFile::build_smart_rule_condition(
                &rule, &mut Vec::new(), &mut false, &mut params,
            ).unwrap();
            let ids: Vec<i64> = conn.prepare(&format!(
                "SELECT a.id FROM afiles a JOIN afolders b ON b.id = a.folder_id WHERE {} ORDER BY a.id",
                condition,
            )).unwrap().query_map(rusqlite::params_from_iter(params.iter()), |row| row.get(0))
                .unwrap().collect::<Result<_, _>>().unwrap();
            assert_eq!(ids, expected);
        }
    }
    #[test]
    fn name_filters_treat_like_metacharacters_literally() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE names(name TEXT);
            INSERT INTO names VALUES ('Project_1'), ('ProjectA1'), ('100%'), ('1000'), ('Back\\slash'), ('Backslash');").unwrap();
        for column in ["a.name", "b.name"] {
            for name in ["Project_1", "100%", r"Back\slash"] {
                for operator in ["contains", "not_contains"] {
                    let mut params = Vec::new();
                    let condition = AFile::build_smart_name_condition(
                        column, operator, &serde_json::json!(name), &mut params,
                    ).unwrap();
                    let alias = column.split('.').next().unwrap();
                    let matches: Vec<String> = conn.prepare(&format!(
                        "SELECT name FROM names {} WHERE {}", alias, condition,
                    )).unwrap().query_map(rusqlite::params_from_iter(params.iter()), |row| row.get(0))
                        .unwrap().collect::<Result<_, _>>().unwrap();
                    if operator == "contains" {
                        assert_eq!(matches, vec![name]);
                    } else {
                        assert_eq!(matches.len(), 5);
                        assert!(!matches.iter().any(|value| value == name));
                    }
                }
            }
        }
    }

    #[test]
    fn empty_name_filters_match_all_or_none_instead_of_erroring() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE names(name TEXT);
            INSERT INTO names VALUES ('Project_1'), ('Houses'), ('photo.jpg');").unwrap();
        for (operator, expected) in [("contains", 3), ("not_contains", 0)] {
            for value in [serde_json::json!(""), serde_json::json!("   ")] {
                let mut params = Vec::new();
                let condition = AFile::build_smart_name_condition(
                    "name", operator, &value, &mut params,
                ).unwrap();
                assert_eq!(condition, if operator == "contains" { "1 = 1" } else { "1 = 0" });
                let matches: usize = conn.prepare(&format!(
                    "SELECT COUNT(*) FROM names WHERE {}", condition,
                )).unwrap().query_row([], |row| row.get(0)).unwrap();
                assert_eq!(matches, expected);
            }
        }
        // Non-string values remain a hard error rather than silently matching all.
        assert!(AFile::build_smart_name_condition("name", "contains", &serde_json::json!(null), &mut Vec::new()).is_err());
        assert!(AFile::build_smart_name_condition("name", "contains", &serde_json::json!(5), &mut Vec::new()).is_err());
    }

}

#[cfg(test)]
mod gps_rational_tests {
    use super::*;

    #[test]
    fn unsigned_gps_rationals_reject_nan_and_infinity() {
        for num in [0, 1] {
            assert_eq!(AFile::gps_rational_values(&Value::Rational(vec![exif::Rational { num, denom: 0 }])), None);
        }
        assert_eq!(AFile::gps_rational_values(&Value::Rational(vec![exif::Rational { num: 3, denom: 2 }])), Some(vec![1.5]));
    }

    #[test]
    fn signed_gps_rationals_reject_nan_and_infinity() {
        for num in [0, -1] {
            assert_eq!(AFile::gps_rational_values(&Value::SRational(vec![exif::SRational { num, denom: 0 }])), None);
        }
        assert_eq!(AFile::gps_rational_values(&Value::SRational(vec![exif::SRational { num: -3, denom: 2 }])), Some(vec![-1.5]));
    }
}

#[cfg(test)]
mod cloud_scan_tests {
    use super::*;

    fn stored(size: i64, modified: i64, pending: bool) -> AFile {
        AFile { size, modified_at: Some(modified), metadata_pending: pending, ..Default::default() }
    }

    #[test]
    fn online_only_files_are_never_read() {
        assert_eq!(cloud_scan_action(true, None, 10, Some(1)), CloudScanAction::InsertStub);
        assert_eq!(cloud_scan_action(true, Some(&stored(10, 1, false)), 10, Some(1)), CloudScanAction::MarkSeen);
        assert_eq!(cloud_scan_action(true, Some(&stored(10, 1, true)), 10, Some(1)), CloudScanAction::MarkSeen);
        assert_eq!(cloud_scan_action(true, Some(&stored(10, 1, false)), 11, Some(1)), CloudScanAction::UpdateStat);
        assert_eq!(cloud_scan_action(true, Some(&stored(10, 1, false)), 10, Some(2)), CloudScanAction::UpdateStat);
    }

    #[test]
    fn local_files_are_read_and_pending_ones_in_full() {
        assert_eq!(cloud_scan_action(false, None, 10, Some(1)), CloudScanAction::Read);
        assert_eq!(cloud_scan_action(false, Some(&stored(10, 1, false)), 10, Some(1)), CloudScanAction::Read);
        assert_eq!(cloud_scan_action(false, Some(&stored(10, 1, true)), 10, Some(1)), CloudScanAction::ReadPending);
    }
    #[test]
    fn cloud_state_refresh_preserves_pending_work_and_ignores_missing_or_unrelated_files() {
        let root = std::env::temp_dir().join(format!("lap-cloud-state-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("local.jpg"), b"metadata check only").unwrap();
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT,
            cloud_only INTEGER, metadata_pending INTEGER);
            INSERT INTO afiles VALUES (1,1,'local.jpg',1,1), (2,1,'missing.jpg',1,1),
                                      (3,2,'local.jpg',1,1);").unwrap();
        assert_eq!(AFile::refresh_cloud_state_on(&mut conn, 1, &root).unwrap(), (true, true));
        let states: Vec<(i64, bool, bool)> = conn.prepare(
            "SELECT id, cloud_only, metadata_pending FROM afiles ORDER BY id"
        ).unwrap().query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap().collect::<Result<_, _>>().unwrap();
        assert_eq!(states, vec![(1,false,true), (2,true,true), (3,true,true)]);
        // The flag update must not consume pending work if indexing is interrupted.
        assert_eq!(AFile::refresh_cloud_state_on(&mut conn, 1, &root).unwrap(), (false, true));
        conn.execute("UPDATE afiles SET metadata_pending = 0 WHERE id = 1", []).unwrap();
        let writes = conn.total_changes();
        assert_eq!(AFile::refresh_cloud_state_on(&mut conn, 1, &root).unwrap(), (false, false));
        assert_eq!(conn.total_changes(), writes, "unchanged folders must not write to the DB");
        fs::remove_dir_all(root).unwrap();
    }

}

#[cfg(test)]
mod file_refresh_policy_tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("lap-refresh-policy-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn thumbnail_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE athumbs(id INTEGER PRIMARY KEY,file_id INTEGER,error_code INTEGER,
            thumb_data BLOB,thumb_key TEXT,thumb_mtime INTEGER,thumb_size INTEGER,updated_at INTEGER);
            INSERT INTO athumbs VALUES(1,10,0,zeroblob(1048576),'cached-key',123,512,123);").unwrap();
        conn
    }
    #[test]
    #[ignore = "requires LAP_NIKON_LENS_SAMPLES and an isolated test process"]
    fn explicit_refresh_backfills_lens_on_unchanged_files() {
        let fixture = Fixture::new();
        let profile = fixture.0.join("profile");
        t_config::set_app_identifier(profile.to_str().unwrap());
        assert!(t_config::get_app_data_dir().unwrap().starts_with(&fixture.0));
        create_db().unwrap();
        for path in std::env::var("LAP_NIKON_LENS_SAMPLES").unwrap().split(';') {
            let parent = Path::new(path).parent().unwrap().to_str().unwrap();
            let folder = {
                let conn = open_conn().unwrap();
                conn.execute("INSERT INTO albums(name,path) VALUES('fixture',?1)", [parent]).unwrap();
                let album = conn.last_insert_rowid();
                conn.execute("INSERT INTO afolders(album_id,name,path) VALUES(?1,'fixture',?2)", params![album,parent]).unwrap();
                conn.last_insert_rowid()
            };
            let mut file = AFile::new(folder, path, 3).unwrap();
            let expected_lens = file.e_lens_model.take().expect("sample must have a known lens");
            let expected_make = file.e_lens_make.take();
            file.last_scan_time = Some(i64::MAX);
            file.rating = Some(4);
            file.is_favorite = Some(true);
            file.comments = Some("Keep this comment".into());
            file.insert().unwrap();
            let id = AFile::fetch(folder, path).unwrap().unwrap().id.unwrap();
            let background = AFile::refresh_metadata(id, false).unwrap();
            assert!(background.file.e_lens_model.is_none());
            let refreshed = AFile::refresh_metadata(id, true).unwrap();
            assert!(!refreshed.skipped);
            assert_eq!(refreshed.size_delta, 0);
            assert_eq!(refreshed.file.e_lens_model.as_deref(), Some(expected_lens.as_str()));
            assert_eq!(refreshed.file.e_lens_make, expected_make);
            assert_eq!(refreshed.file.rating, Some(4));
            assert_eq!(refreshed.file.is_favorite, Some(true));
            assert_eq!(refreshed.file.comments.as_deref(), Some("Keep this comment"));
            println!("Refreshed unchanged {path}: {expected_lens}");
        }
        clear_conn_pool();
    }

    #[test]
    fn metadata_uses_source_version_and_pending_without_backfilling_unknown_fields() {
        let f = Fixture::new();
        let path = f.0.join("a.jpg");
        fs::write(&path, b"image").unwrap();
        let info = fs::metadata(&path).unwrap();
        let mut file = AFile {
            size: info.len() as i64,
            modified_at: t_utils::systemtime_to_timestamp(info.modified().ok()),
            last_scan_time: Some(i64::MAX),
            ..Default::default()
        };
        assert!(!file.needs_extraction(&info));
        file.metadata_pending = true;
        assert!(file.needs_extraction(&info));
        file.metadata_pending = false;
        file.cloud_only = true;
        assert!(file.needs_extraction(&info));
        file.cloud_only = false;
        file.size += 1;
        assert!(file.needs_extraction(&info));
        file.size -= 1;
        file.modified_at = Some(1);
        assert!(file.needs_extraction(&info));
    }
    #[test]
    fn lightweight_cache_query_does_not_return_legacy_blob_or_base64() {
        let conn = thumbnail_db();
        let (thumb, has_blob) = AThumb::fetch_record_on(&conn, 10).unwrap().unwrap();
        assert!(has_blob);
        assert!(thumb.thumb_data.is_none());
        assert!(thumb.thumb_data_base64.is_none());
        assert_eq!(thumb.thumb_key.as_deref(), Some("cached-key"));
        assert!(AThumb::fetch_record_on(&conn, 99).unwrap().is_none());
    }
    #[test]
    fn browsing_retains_cached_versions_and_invalidation_markers_without_writes() {
        let f = Fixture::new();
        let path = f.0.join("changed.jpg");
        fs::write(&path, b"not readable metadata: browsing must not extract it").unwrap();
        for stamp in [Some(1), None] {
            for key in [Some("stored-key".to_string()), None] {
                let cached = AThumb {
                    id: Some(1), file_id: 10, error_code: 0,
                    thumb_data: Some(vec![1, 2, 3]), thumb_data_base64: Some("AQID".into()), edit_version_id: None,
                    thumb_key: key.clone(), thumb_mtime: stamp, thumb_size: Some(256), updated_at: Some(1),
                };
                let result = AThumb::resolve_fetched_thumb_if_available(cached, path.to_str().unwrap(), false, true)
                    .unwrap().unwrap();
                assert_eq!(result.thumb_key, key);
                assert_eq!(result.thumb_mtime, stamp);
                assert_eq!(result.thumb_size, Some(256));
                assert_eq!(result.updated_at, Some(1));
                assert_eq!(result.thumb_data, Some(vec![1, 2, 3]));
                assert!(result.is_stale(path.to_str().unwrap()), "scan/refresh must still see stale cache");
            }
        }
        for data in [None, Some(Vec::new())] {
            let cached = AThumb { id: Some(1), file_id: 10, error_code: 0, thumb_data: data,
                thumb_data_base64: None, edit_version_id: None, thumb_key: Some("missing-cache".into()), thumb_mtime: Some(1),
                thumb_size: Some(256), updated_at: Some(1) };
            assert!(AThumb::resolve_fetched_thumb_if_available(cached, path.to_str().unwrap(), false, true).unwrap().is_none());
        }
    }

    #[test]
    fn missing_empty_and_nonempty_cache_files_are_checked_without_decoding() {
        let f = Fixture::new();
        let path = f.0.join("cached.jpg");
        assert!(!AThumb::cache_path_present(&path).unwrap());
        fs::write(&path, b"").unwrap();
        assert!(!AThumb::cache_path_present(&path).unwrap());
        fs::write(&path, b"decoder validates these bytes only when displayed").unwrap();
        assert!(AThumb::cache_path_present(&path).unwrap());
        assert!(!AThumb::cache_path_present(&f.0).unwrap());
    }
    #[test]
    fn marking_cache_stale_preserves_previous_bytes_and_key() {
        let conn = thumbnail_db();
        AThumb::mark_stale_on(&conn, 10).unwrap();
        let (thumb, has_blob) = AThumb::fetch_record_on(&conn, 10).unwrap().unwrap();
        assert!(has_blob);
        assert_eq!(thumb.thumb_key.as_deref(), Some("cached-key"));
        assert_eq!(thumb.thumb_mtime, None);
        let f = Fixture::new();
        let path = f.0.join("a.jpg");
        fs::write(&path, b"original").unwrap();
        assert!(thumb.is_stale(path.to_str().unwrap()));
        assert_eq!(
            conn.query_row(
                "SELECT length(thumb_data) FROM athumbs WHERE file_id=10",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1048576
        );
    }
    #[test]
    fn failure_cache_expires_and_source_version_changes_allow_a_retry() {
        let key = uuid::Uuid::new_v4().to_string();
        remember_refresh_failure(key.clone(), "v1".into(), "decode failed".into(), false);
        assert_eq!(
            recent_refresh_failure(&key, "v1"),
            Some(("decode failed".into(), false))
        );
        assert_eq!(recent_refresh_failure(&key, "v2"), None);
        remember_refresh_failure(key.clone(), "v2".into(), "XMP failed".into(), true);
        REFRESH_FAILURES
            .get()
            .unwrap()
            .lock()
            .unwrap()
            .get_mut(&key)
            .unwrap()
            .at = std::time::Instant::now() - Duration::from_secs(31);
        assert_eq!(recent_refresh_failure(&key, "v2"), None);
    }

    #[test]
    fn stable_metadata_extraction_retries_after_stat_revalidation_and_transient_reads() {
        // First read sees stale pre-open version (SMB stat cache), second read stabilizes.
        let mut versions = ["v1", "v2", "v2", "v2"].into_iter();
        let mut attempts = 0usize;
        let value = AFile::extract_with_stability(
            || versions.next().unwrap_or("v2").to_string(),
            || {
                attempts += 1;
                Ok(attempts)
            },
            Duration::ZERO,
        )
        .unwrap();
        assert_eq!(value, 2);
        assert_eq!(attempts, 2);

        // Transient mid-replace IO error retries and succeeds on next attempt.
        let mut attempts = 0usize;
        let value = AFile::extract_with_stability(
            || "v1".to_string(),
            || {
                attempts += 1;
                if attempts == 1 {
                    Err("Resource temporarily unavailable".into())
                } else {
                    Ok("recovered")
                }
            },
            Duration::ZERO,
        )
        .unwrap();
        assert_eq!(value, "recovered");
        assert_eq!(attempts, 2);

        // Continuously changing source still fails after max attempts.
        let mut seq = 0usize;
        let err = AFile::extract_with_stability(
            || {
                seq += 1;
                format!("v{seq}")
            },
            || Ok(()),
            Duration::ZERO,
        )
        .unwrap_err();
        assert_eq!(err, "Source changed during metadata extraction");
    }
}

#[cfg(test)]
mod location_group_tests {
    use super::*;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("lap-location-group-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            TEST_DB_PATH.with(|path| path.replace(None));
            clear_conn_pool();
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn seed(conn: &Connection) {
        conn.execute_batch(
            "CREATE TABLE albums (id INTEGER PRIMARY KEY, path TEXT,
                file_types INTEGER NOT NULL DEFAULT 7,
                small_image_filter INTEGER NOT NULL DEFAULT 0,
                excluded_folders TEXT NOT NULL DEFAULT '[]');
             CREATE TABLE afolders (id INTEGER PRIMARY KEY, album_id INTEGER, path TEXT,
                is_excluded_from_search INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE afiles (id INTEGER PRIMARY KEY, folder_id INTEGER, file_type INTEGER,
                width INTEGER, height INTEGER, geo_cc TEXT, geo_admin1 TEXT, geo_name TEXT,
                live_photo_video_id INTEGER);
             INSERT INTO albums (id, path) VALUES (1, '/library');
             INSERT INTO afolders (id, album_id, path) VALUES (1, 1, '/library');
             -- No location at all: must never reach the sidebar.
             INSERT INTO afiles (id, folder_id, file_type) VALUES (1, 1, 1);
             INSERT INTO afiles (id, folder_id, file_type, geo_cc) VALUES (2, 1, 1, 'US');
             INSERT INTO afiles (id, folder_id, file_type, geo_cc, geo_admin1)
                 VALUES (3, 1, 1, 'US', 'California');
             INSERT INTO afiles (id, folder_id, file_type, geo_cc, geo_admin1, geo_name)
                 VALUES (4, 1, 1, 'US', 'California', 'San Francisco');
             INSERT INTO afiles (id, folder_id, file_type, geo_cc, geo_admin1, geo_name)
                 VALUES (5, 1, 1, 'DE', 'Berlin', 'Berlin');
             -- Live Photo video components stay out of the counts.
             INSERT INTO afiles (id, folder_id, file_type, geo_cc, geo_admin1, geo_name)
                 VALUES (6, 1, 1, 'IT', 'Lazio', 'Rome');
             INSERT INTO afiles (id, folder_id, file_type, live_photo_video_id) VALUES (7, 1, 2, 6);",
        )
        .unwrap();
    }

    #[test]
    fn unknown_country_query_matches_sidebar_count() {
        let fixture = Fixture::new();
        TEST_DB_PATH.with(|path| {
            path.replace(Some(
                fixture.0.join("catalog.db").to_str().unwrap().to_string(),
            ))
        });
        let conn = open_conn().unwrap();
        seed(&conn);
        conn.execute_batch("INSERT INTO afiles (id, folder_id, file_type, geo_admin1) VALUES (8, 1, 1, 'California');
            INSERT INTO afiles (id, folder_id, file_type, geo_cc, geo_admin1, geo_name) VALUES (9, 1, 1, '', '', 'Paris');
            INSERT INTO afiles (id, folder_id, file_type, geo_cc, geo_admin1, geo_name) VALUES (10, 1, 1, '', '', '');").unwrap();
        let mut params: QueryParams = serde_json::from_value(serde_json::json!({
            "searchFileName":"", "searchFileType":0, "sortType":0, "sortOrder":0,
            "searchAllSubfolders":"", "searchFolder":"", "startDate":0, "endDate":0,
            "calendarSort":0, "make":"", "model":"", "lensMake":"", "lensModel":"",
            "locationCc":"", "locationDepth":1, "locationAdmin1":"", "locationName":"",
            "isFavorite":false, "rating":-1, "tagId":0, "personId":0
        }))
        .unwrap();
        let sidebar_count: i64 = ALocation::get_from_db(0)
            .unwrap()
            .iter()
            .filter(|location| location.cc.is_empty())
            .flat_map(|location| location.counts.iter())
            .sum();
        assert_eq!(sidebar_count, 2);
        for (depth, admin1, name, expected) in [
            (1, "", "", vec![8_i64, 9]),
            (2, "", "", vec![9]),
            (3, "", "Paris", vec![9]),
        ] {
            params.location_depth = depth;
            params.location_admin1 = admin1.into();
            params.location_name = name.into();
            let (joins, conditions, values) = AFile::build_search_query_parts(&params);
            let mut stmt = conn.prepare(&format!("SELECT a.id FROM afiles a JOIN afolders b ON b.id = a.folder_id {joins} {conditions} ORDER BY a.id")).unwrap();
            let ids: Vec<i64> = stmt
                .query_map(rusqlite::params_from_iter(values.iter()), |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert_eq!(ids, expected);
            if depth == 1 {
                assert_eq!(ids.len() as i64, sidebar_count);
            }
        }
    }

    #[test]
    fn sidebar_groups_partial_locations_and_skips_files_without_any_location() {
        let fixture = Fixture::new();
        TEST_DB_PATH.with(|path| {
            path.replace(Some(
                fixture.0.join("catalog.db").to_str().unwrap().to_string(),
            ))
        });
        {
            let conn = open_conn().unwrap();
            seed(&conn);
        }

        let mut grouped: Vec<(String, String, Vec<String>, Vec<i64>)> = ALocation::get_from_db(0)
            .unwrap()
            .into_iter()
            .map(|location| {
                (
                    location.cc,
                    location.admin1,
                    location.names,
                    location.counts,
                )
            })
            .collect();
        grouped.sort();

        assert_eq!(
            grouped,
            vec![
                ("DE".into(), "Berlin".into(), vec!["Berlin".into()], vec![1]),
                ("US".into(), "".into(), vec!["".into()], vec![1]),
                (
                    "US".into(),
                    "California".into(),
                    vec!["".into(), "San Francisco".into()],
                    vec![1, 1]
                ),
            ]
        );
    }
}


#[cfg(test)]
mod multi_tag_filter_tests {
    use super::*;

    #[test]
    fn all_any_empty_and_subtree_filters() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE albums(id INTEGER PRIMARY KEY, path TEXT, file_types INTEGER, small_image_filter INTEGER, excluded_folders TEXT);
            INSERT INTO albums VALUES(1,'/',7,NULL,'[]');
            CREATE TABLE afolders(id INTEGER PRIMARY KEY, album_id INTEGER, path TEXT, is_excluded_from_search INTEGER);
            INSERT INTO afolders VALUES(1,1,'/photos',0);
            CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, live_photo_video_id INTEGER, width INTEGER, height INTEGER, file_type INTEGER);
            INSERT INTO afiles VALUES(1,1,NULL,1000,1000,1),(2,1,NULL,1000,1000,1),(3,1,NULL,1000,1000,1);
            CREATE TABLE atags(id INTEGER PRIMARY KEY,parent_id INTEGER);
            INSERT INTO atags VALUES(10,NULL),(11,10),(20,NULL);
            CREATE TABLE afile_tags(file_id INTEGER, tag_id INTEGER, PRIMARY KEY(file_id,tag_id));
            INSERT INTO afile_tags VALUES(1,11),(1,20),(2,10),(3,20);").unwrap();
        let mut params: QueryParams = serde_json::from_value(serde_json::json!({
            "searchFileName":"","searchFileType":0,"sortType":0,"sortOrder":0,
            "searchAllSubfolders":"","searchFolder":"","startDate":0,"endDate":0,
            "calendarSort":0,"make":"","model":"","lensMake":"","lensModel":"",
            "locationAdmin1":"","locationName":"","isFavorite":false,"rating":-1,"tagId":0
        })).unwrap();
        for (ids, any, expected) in [
            (vec![10,20],false,vec![1_i64]),
            (vec![10,20],true,vec![1,2,3]),
            (vec![10,11],false,vec![1]),
            (vec![10,10],true,vec![1,2]),
            (vec![],false,vec![]),
            (vec![],true,vec![]),
        ] {
            params.tag_filter = Some(TagFilter { ids, any, exclude: vec![] });
            let (joins, conditions, values) = AFile::build_search_query_parts(&params);
            let mut stmt = conn.prepare(&format!("SELECT a.id FROM afiles a JOIN afolders b ON b.id=a.folder_id {joins}{conditions} ORDER BY a.id")).unwrap();
            let actual = stmt.query_map(rusqlite::params_from_iter(values.iter()), |row| row.get::<_,i64>(0)).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
            assert_eq!(actual, expected);
        }
        for (ids, any, exclude, expected) in [
            // one tag without another
            (vec![10], false, vec![20], vec![2_i64]),
            // excluding a parent also excludes files tagged with its children
            (vec![20], false, vec![10], vec![3]),
            // exclusion applies to the whole OR group
            (vec![10, 20], true, vec![11], vec![2, 3]),
            // only exclusions: everything else stays visible
            (vec![], false, vec![20], vec![2]),
            (vec![], true, vec![10, 20], vec![]),
            (vec![], false, vec![0, -1], vec![]),
        ] {
            params.tag_filter = Some(TagFilter { ids, any, exclude });
            let (joins, conditions, values) = AFile::build_search_query_parts(&params);
            let mut stmt = conn.prepare(&format!("SELECT a.id FROM afiles a JOIN afolders b ON b.id=a.folder_id {joins}{conditions} ORDER BY a.id")).unwrap();
            let actual = stmt.query_map(rusqlite::params_from_iter(values.iter()), |row| row.get::<_,i64>(0)).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
            assert_eq!(actual, expected);
        }
        // Requests saved before exclusions existed still deserialize.
        let legacy: TagFilter = serde_json::from_value(serde_json::json!({"ids": [10]})).unwrap();
        assert!(legacy.exclude.is_empty());
    }
}

#[cfg(test)]
mod browser_filter_tests {
    use super::*;

    #[test]
    fn rating_comparisons() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afiles(id INTEGER, rating INTEGER); CREATE TABLE atags(id INTEGER, parent_id INTEGER);
            CREATE TABLE afile_tags(file_id INTEGER, tag_id INTEGER);
            INSERT INTO afiles VALUES(1,0),(2,3),(3,4),(4,5);
            INSERT INTO atags VALUES(10,NULL),(11,10),(20,NULL);
            INSERT INTO afile_tags VALUES(2,11),(3,10),(3,20),(4,20);").unwrap();
        let count = |filters: BrowserFilters| {
            let mut conditions = Vec::new();
            AFile::append_browser_filters(&filters, &mut conditions);
            conn.query_row(&format!("SELECT COUNT(*) FROM afiles a WHERE {}", conditions.join(" AND ")), [], |row| row.get::<_, i64>(0)).unwrap()
        };
        for (op, expected) in [("gte", 2), ("eq", 1), ("lte", 3)] {
            assert_eq!(count(BrowserFilters { rating: Some(4), rating_op: op.into(), ..Default::default() }), expected);
        }
    }

    #[test]
    fn filters_intersect_and_untagged_uses_membership() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afiles(id INTEGER, is_favorite INTEGER, rating INTEGER, culling_flag INTEGER);
            CREATE TABLE afile_tags(file_id INTEGER, tag_id INTEGER);
            INSERT INTO afiles VALUES(1,1,0,1),(2,1,0,1),(3,0,0,1),(4,1,5,1);
            INSERT INTO afile_tags VALUES(2,10);").unwrap();
        let filters = BrowserFilters { favorite: Some(1), rating: Some(0), culling: Some(1), tags: Some(0), ..Default::default() };
        let mut conditions = Vec::new();
        AFile::append_browser_filters(&filters, &mut conditions);
        let sql = format!("SELECT a.id FROM afiles a WHERE {}", conditions.join(" AND "));
        let ids = conn.prepare(&sql).unwrap().query_map([], |row| row.get::<_, i64>(0)).unwrap()
            .collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(ids, vec![1]);
        conditions.clear();
        AFile::append_browser_filters(&BrowserFilters::default(), &mut conditions);
        assert!(conditions.is_empty());
        AFile::append_browser_filters(&BrowserFilters { rating: Some(-2), ..Default::default() }, &mut conditions);
        let sql = format!("SELECT COUNT(*) FROM afiles a WHERE {}", conditions.join(" AND "));
        assert_eq!(conn.query_row(&sql, [], |row| row.get::<_, i64>(0)).unwrap(), 1);
    }
}

#[cfg(test)]
mod synchronized_group_sort_tests {
    use super::*;

    #[test]
    fn group_direction_follows_item_direction_without_changing_group_basis() {
        for group in [GROUP_BY_DATE_DAY, GROUP_BY_DATE_MONTH, GROUP_BY_DATE_YEAR, GROUP_BY_FOLDER_PATH,
            GROUP_BY_RATING, GROUP_BY_FILE_TYPE, GROUP_BY_CULLING, GROUP_BY_LOCATION, GROUP_BY_CAMERA, GROUP_BY_LENS] {
            let asc = AFile::synchronized_group_order(group, 0, 0, 0, 0);
            let desc = AFile::synchronized_group_order(group, 0, 0, 0, 1);
            assert_ne!(asc, desc, "group {group}");
            assert!(asc.contains("ASC"), "{asc}");
            assert!(desc.contains("DESC"), "{desc}");
        }
        assert!(AFile::synchronized_group_order(GROUP_BY_FOLDER_PATH, 3, 0, 0, 0).contains("MAX(group_sort) ASC"));
        assert!(AFile::synchronized_group_order(GROUP_BY_CAMERA, 0, 0, 2, 1).contains("COUNT(*) DESC"));
    }

    #[test]
    fn group_order_applies_to_real_sqlite_rows() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE grouped(group_id TEXT, label TEXT, group_sort TEXT);
             INSERT INTO grouped VALUES
                ('folder-b', 'B', '2'),
                ('folder-a', 'A', '1'),
                ('5', 'Five', '5'),
                ('1', 'One', '1'),
                ('unknown-camera', 'Unknown', '0'),
                ('Canon', 'Canon', '2'),
                ('Sony', 'Sony', '1');"
        ).unwrap();

        let ids = |group_by: i64, folder_sort: i64, category_sort: i64, sort_order: i64, scope: &str| {
            let order = AFile::synchronized_group_order(group_by, folder_sort, 0, category_sort, sort_order);
            let sql = format!("SELECT group_id FROM grouped WHERE {scope} GROUP BY group_id, label ORDER BY {order}");
            conn.prepare(&sql).unwrap()
                .query_map([], |row| row.get::<_, String>(0)).unwrap()
                .collect::<Result<Vec<_>, _>>().unwrap()
        };

        assert_eq!(ids(GROUP_BY_FOLDER_PATH, 2, 0, 0, "group_id LIKE 'folder-%'"), vec!["folder-a", "folder-b"]);
        assert_eq!(ids(GROUP_BY_FOLDER_PATH, 2, 0, 1, "group_id LIKE 'folder-%'"), vec!["folder-b", "folder-a"]);
        assert_eq!(ids(GROUP_BY_RATING, 0, 0, 0, "group_id IN ('1','5')"), vec!["1", "5"]);
        assert_eq!(ids(GROUP_BY_RATING, 0, 0, 1, "group_id IN ('1','5')"), vec!["5", "1"]);
        assert_eq!(ids(GROUP_BY_CAMERA, 0, 0, 0, "group_id IN ('Canon','Sony','unknown-camera')"), vec!["Sony", "Canon", "unknown-camera"]);
        assert_eq!(ids(GROUP_BY_CAMERA, 0, 0, 1, "group_id IN ('Canon','Sony','unknown-camera')"), vec!["Canon", "Sony", "unknown-camera"]);
    }
}

#[cfg(test)]
mod scoped_image_search_tests {
    use super::*;

    #[test]
    fn scope_restricts_embedding_candidates_including_empty_scope() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afiles(id INTEGER, embeds BLOB); INSERT INTO afiles VALUES(1,x'00'),(2,x'00'),(3,x'00');").unwrap();
        for (scope, expected) in [(Some(&[1_i64, 3][..]), vec![1, 3]), (Some(&[][..]), vec![])] {
            let (clause, scope_json): (String, Option<String>) = AFile::image_search_scope_condition(scope).unwrap();
            let sql = format!("SELECT a.id FROM afiles a WHERE a.embeds IS NOT NULL{clause} ORDER BY a.id");
            let mut stmt = conn.prepare(&sql).unwrap();
            let ids = stmt.query_map(rusqlite::params_from_iter(scope_json.iter()), |row| row.get::<_, i64>(0))
                .unwrap().collect::<Result<Vec<_>, _>>().unwrap();
            assert_eq!(ids, expected);
        }
    }
}

#[cfg(test)]
mod album_relink_tests {
    use super::*;
    struct Catalog {
        dir: PathBuf,
        conn: rusqlite::Connection,
        old: String,
        target: String,
    }
    impl Drop for Catalog {
        fn drop(&mut self) {
            if let Ok(empty) = rusqlite::Connection::open_in_memory() {
                drop(std::mem::replace(&mut self.conn, empty));
            }
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
    impl Catalog {
        fn apply(&mut self) -> Result<(), String> {
            let locations = Album::relink_locations(&self.conn, 1, &self.old)?;
            let target = t_utils::validate_relink_location(&self.old, &self.target, &locations)?;
            Album::apply_relink(&mut self.conn, 1, &self.old, target.to_str().unwrap(), &locations)
        }

        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("lap-relink-{}", uuid::Uuid::new_v4()));
            let old = dir.join("offline").to_str().unwrap().to_owned();
            let target = dir.join("new");
            fs::create_dir_all(target.join("child")).unwrap();
            fs::write(target.join("same.jpg"), b"123").unwrap();
            fs::write(target.join("child/changed.jpg"), b"12345").unwrap();
            let conn = rusqlite::Connection::open(dir.join("catalog.db")).unwrap();
            conn.execute_batch("PRAGMA foreign_keys=ON;
                CREATE TABLE albums(id INTEGER PRIMARY KEY,path TEXT UNIQUE);
                CREATE TABLE afolders(id INTEGER PRIMARY KEY,album_id INTEGER REFERENCES albums(id) ON DELETE CASCADE,path TEXT,name TEXT,inode INTEGER);
                CREATE TABLE afiles(id INTEGER PRIMARY KEY,folder_id INTEGER REFERENCES afolders(id) ON DELETE CASCADE,name TEXT,size INTEGER,rating INTEGER,comments TEXT,inode INTEGER);
                CREATE TABLE tags(file_id INTEGER REFERENCES afiles(id) ON DELETE CASCADE,tag TEXT);
                CREATE TABLE collections(file_id INTEGER REFERENCES afiles(id) ON DELETE CASCADE,collection TEXT);").unwrap();
            conn.execute("INSERT INTO albums VALUES(1,?1)", [&old])
                .unwrap();
            conn.execute("INSERT INTO afolders(id,album_id,path,name) VALUES(10,1,?1,'offline')", [&old])
                .unwrap();
            conn.execute(
                "INSERT INTO afolders(id,album_id,path,name) VALUES(11,1,?1,'child')",
                [Path::new(&old).join("child").to_str().unwrap()],
            )
            .unwrap();
            conn.execute_batch("INSERT INTO afiles(id,folder_id,name,size,rating,comments) VALUES(100,10,'same.jpg',3,5,'keep'),(101,11,'changed.jpg',3,4,'changed'),(102,11,'missing.jpg',4,3,'missing');
                INSERT INTO tags VALUES(102,'important'); INSERT INTO collections VALUES(100,'archive');").unwrap();
            Self {
                dir,
                conn,
                old,
                target: target.to_str().unwrap().to_owned(),
            }
        }
    }
    #[test]
    fn relink_invalidates_old_inodes_before_scanning_another_filesystem() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                TEST_DB_PATH.with(|path| path.replace(None));
            }
        }
        let mut c = Catalog::new();
        let inode = t_utils::FileInfo::new(&c.target).unwrap().inode as i64;
        assert_ne!(inode, 0);
        c.conn
            .execute("UPDATE afolders SET inode=?1 WHERE id=11", [inode])
            .unwrap();
        c.conn.execute("UPDATE afiles SET inode=123", []).unwrap();
        c.conn
            .execute(
                "INSERT INTO afolders(id,album_id,path,name,inode) VALUES(12,1,?1,'legacy',?2)",
                params![c.dir.join("legacy").to_str().unwrap(), inode],
            )
            .unwrap();
        c.apply().unwrap();
        assert_eq!(
            c.conn
                .query_row(
                    "SELECT COUNT(*) FROM afolders WHERE inode IS NOT NULL",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert_eq!(
            c.conn
                .query_row(
                    "SELECT COUNT(*) FROM afiles WHERE inode IS NOT NULL",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        TEST_DB_PATH
            .with(|path| path.replace(Some(c.dir.join("catalog.db").to_str().unwrap().to_owned())));
        let _reset = Reset;
        let target = fs::canonicalize(&c.target).unwrap();
        assert!(
            AFolder::migrate_path_by_inode(1, target.to_str().unwrap(), Some(inode))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            c.conn
                .query_row("SELECT COUNT(*) FROM afiles", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );
        assert_eq!(
            c.conn
                .query_row("SELECT tag FROM tags WHERE file_id=102", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "important"
        );
    }

    #[test]
    fn relink_commit_rechecks_catalog_changes_without_touching_the_filesystem() {
        let mut c = Catalog::new();
        let locations = Album::relink_locations(&c.conn, 1, &c.old).unwrap();
        let target = t_utils::validate_relink_location(&c.old, &c.target, &locations).unwrap();
        c.conn
            .execute(
                "INSERT INTO albums VALUES(2,?1)",
                [target.to_str().unwrap()],
            )
            .unwrap();
        assert_eq!(
            Album::apply_relink(&mut c.conn, 1, &c.old, target.to_str().unwrap(), &locations)
                .unwrap_err(),
            "album.relink.errors.changed"
        );
        assert_eq!(
            c.conn
                .query_row("SELECT path FROM albums WHERE id=1", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            c.old
        );
        c.conn.execute("DELETE FROM albums WHERE id=2", []).unwrap();
        // Losing access after preflight must not trigger a filesystem probe under commit locks.
        fs::remove_dir_all(&target).unwrap();
        Album::apply_relink(&mut c.conn, 1, &c.old, target.to_str().unwrap(), &locations).unwrap();
        assert_eq!(
            c.conn
                .query_row("SELECT path FROM albums WHERE id=1", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            target.to_str().unwrap()
        );
    }

    #[test]
    fn relink_checks_offline_catalog_and_preserves_identities_and_missing_metadata() {
        let mut c = Catalog::new();
        let catalog = Album::relink_catalog(&c.conn, 1, &c.old, true).unwrap();
        assert_eq!(catalog.files, 3); assert_eq!(catalog.folders, 2); assert_eq!(catalog.size, 10);
        assert_eq!(catalog.entries.len(), 3);
        let before: Vec<(i64, i64, String, i64, String)> = c
            .conn
            .prepare("SELECT id,folder_id,name,rating,comments FROM afiles ORDER BY id")
            .unwrap()
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        c.apply().unwrap();
        let after: Vec<(i64, i64, String, i64, String)> = c
            .conn
            .prepare("SELECT id,folder_id,name,rating,comments FROM afiles ORDER BY id")
            .unwrap()
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(before, after);
        let path: String = c
            .conn
            .query_row("SELECT path FROM afolders WHERE id=11", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            Path::new(&path),
            fs::canonicalize(&c.target).unwrap().join("child")
        );
        assert_eq!(
            c.conn
                .query_row("SELECT tag FROM tags WHERE file_id=102", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "important"
        );
        assert_eq!(
            c.conn
                .query_row(
                    "SELECT collection FROM collections WHERE file_id=100",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
            "archive"
        );
        assert!(!Path::new(&c.old).exists());
        assert_eq!(
            fs::read(Path::new(&c.target).join("same.jpg")).unwrap(),
            b"123"
        );
    }
    #[test]
    fn relink_catalog_reads_100_000_rows_into_one_path_index() {
        let c = Catalog::new();
        c.conn.execute_batch("WITH RECURSIVE n(id) AS (SELECT 1000 UNION ALL SELECT id+1 FROM n WHERE id<100999) INSERT INTO afiles(id,folder_id,name,size,rating,comments) SELECT id,10,printf('image-%d.jpg',id),1,0,'' FROM n;").unwrap();
        let catalog = Album::relink_catalog(&c.conn, 1, &c.old, true).unwrap();
        assert_eq!(catalog.files, 100003);
        assert_eq!(catalog.entries.len(), 100003);
    }

    #[test]
    fn mixed_historical_roots_are_missing_and_preserved_during_relink() {
        let mut c = Catalog::new();
        let legacy = c.dir.join("legacy").to_str().unwrap().to_owned();
        c.conn.execute("INSERT INTO afolders(id,album_id,path,name) VALUES(12,1,?1,'legacy')", [&legacy]).unwrap();
        c.conn.execute("INSERT INTO afiles(id,folder_id,name,size,rating,comments) VALUES(103,12,'same.jpg',3,5,'historic metadata')", []).unwrap();
        c.conn.execute("INSERT INTO afolders(id,album_id,path,name) VALUES(13,1,?1,'duplicate root')", [format!("{}{}", c.old, std::path::MAIN_SEPARATOR)]).unwrap();
        c.conn.execute("INSERT INTO afiles(id,folder_id,name,size,rating,comments) VALUES(104,13,'same.jpg',3,4,'duplicate metadata')", []).unwrap();
        let catalog = Album::relink_catalog(&c.conn, 1, &c.old, true).unwrap();
        assert_eq!(catalog.files, 5);
        assert_eq!(catalog.unmatched, 1);
        assert_eq!(catalog.entries[Path::new("same.jpg")].len(), 2);
        c.apply().unwrap();
        assert_eq!(c.conn.query_row("SELECT path FROM afolders WHERE id=12", [], |r| r.get::<_,String>(0)).unwrap(), legacy);
        assert_eq!(c.conn.query_row("SELECT comments FROM afiles WHERE id=103", [], |r| r.get::<_,String>(0)).unwrap(), "historic metadata");
        assert_eq!(c.conn.query_row("SELECT COUNT(*) FROM afiles", [], |r| r.get::<_,i64>(0)).unwrap(), 5);
    }

    #[test]
    fn root_folder_migration_updates_the_album_root_in_the_same_transaction() {
        let mut c = Catalog::new();
        let renamed = c.dir.join("renamed").to_str().unwrap().to_owned();
        AFolder::apply_path_migrations(&mut c.conn, 1, vec![(c.old.clone(), renamed.clone())]).unwrap();
        let album: String = c.conn.query_row("SELECT path FROM albums WHERE id=1", [], |r| r.get(0)).unwrap();
        assert_eq!(album, renamed);
        assert_eq!(c.conn.query_row("SELECT COUNT(*) FROM afiles", [], |r| r.get::<_,i64>(0)).unwrap(), 3);
    }

    #[test]
    fn relink_preserves_outside_records_without_guessing_the_root() {
        let mut c = Catalog::new();
        let renamed = c.dir.join("renamed");
        c.conn.execute("UPDATE afolders SET path=?1 WHERE id=10", [renamed.to_str().unwrap()]).unwrap();
        c.conn.execute("UPDATE afolders SET path=?1 WHERE id=11", [renamed.join("child").to_str().unwrap()]).unwrap();
        let catalog = Album::relink_catalog(&c.conn, 1, &c.old, true).unwrap();
        assert_eq!(catalog.unmatched, 3);
        assert!(catalog.entries.is_empty());
        c.apply().unwrap();
        assert_eq!(c.conn.query_row("SELECT path FROM afolders WHERE id=10", [], |r| r.get::<_,String>(0)).unwrap(), renamed.to_str().unwrap());
        assert_eq!(c.conn.query_row("SELECT COUNT(*) FROM afiles", [], |r| r.get::<_,i64>(0)).unwrap(), 3);
    }

    #[test]
    fn relink_rejects_overlap_inaccessible_and_stale_locations() {
        let c = Catalog::new();
        assert!(Album::relink_locations(&c.conn, 1, "stale").is_err());
        assert!(t_utils::validate_relink_location(&c.old, &c.old, &[]).is_err());
        c.conn
            .execute(
                "INSERT INTO albums VALUES(2,?1)",
                [Path::new(&c.target).join("child").to_str().unwrap()],
            )
            .unwrap();
        assert!(t_utils::validate_relink_location(
            &c.old,
            &c.target,
            &Album::relink_locations(&c.conn, 1, &c.old).unwrap()
        )
        .unwrap_err()
        .contains("album.relink.errors.overlap"));
        c.conn.execute("DELETE FROM albums WHERE id=2", []).unwrap();
        assert!(t_utils::validate_relink_location(
            &c.old,
            Path::new(&c.target).join("child").to_str().unwrap(),
            &[],
        )
        .is_ok());
    }
    #[test]
    fn relink_rolls_back_all_folder_updates_when_a_later_update_fails() {
        let mut c = Catalog::new();
        c.conn.execute_batch("CREATE TRIGGER reject_relink BEFORE UPDATE OF path ON afolders WHEN OLD.id=11 BEGIN SELECT RAISE(ABORT,'rejected'); END;").unwrap();
        assert!(c.apply().is_err());
        let root: String = c
            .conn
            .query_row("SELECT path FROM afolders WHERE id=10", [], |r| r.get(0))
            .unwrap();
        let album: String = c
            .conn
            .query_row("SELECT path FROM albums WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(root, c.old);
        assert_eq!(album, c.old);
    }
}

#[cfg(test)]
mod capture_date_tests {
    use super::*;

    struct Photo {
        dir: PathBuf,
        path: PathBuf,
    }
    impl Drop for Photo {
        fn drop(&mut self) {
            TEST_DB_PATH.with(|path| path.replace(None));
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
    impl Photo {
        fn new(original: Option<&str>, digitized: Option<&str>, modified: Option<&str>) -> Self {
            let dir = std::env::temp_dir().join(format!("lap-capture-date-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&dir).unwrap();
            let path = dir.join("developed.jpg");
            image::RgbImage::new(2, 2).save(&path).unwrap();
            let fields: Vec<_> = [(Tag::DateTimeOriginal, original), (Tag::DateTimeDigitized, digitized), (Tag::DateTime, modified)]
                .into_iter().filter_map(|(tag, date)| date.map(|date| exif::Field {
                    tag, ifd_num: In::PRIMARY, value: Value::Ascii(vec![date.as_bytes().to_vec()]),
                })).collect();
            if !fields.is_empty() {
                let mut writer = exif::experimental::Writer::new();
                for field in &fields { writer.push_field(field); }
                let mut tiff = std::io::Cursor::new(Vec::new());
                writer.write(&mut tiff, true).unwrap();
                let tiff = tiff.into_inner();
                let jpeg = fs::read(&path).unwrap();
                let mut output = jpeg[..2].to_vec();
                output.extend_from_slice(&[0xff, 0xe1]);
                output.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
                output.extend_from_slice(b"Exif\0\0");
                output.extend_from_slice(&tiff);
                output.extend_from_slice(&jpeg[2..]);
                fs::write(&path, output).unwrap();
            }
            Self { dir, path }
        }
    }

    #[test]
    fn capture_dates_match_for_scan_import_and_native_refresh() {
        let original = "2020:01:02 03:04:05";
        let digitized = "2021:02:03 04:05:06";
        let modified = "2026:12:01 08:00:00";
        for (original, digitized, modify, expected) in [
            (Some(original), Some(digitized), Some(modified), Some(original)),
            (None, Some(digitized), Some(modified), Some(digitized)),
            (Some("invalid"), Some(digitized), Some(modified), Some(digitized)),
            (None, None, Some(modified), Some(modified)),
            (None, None, None, None),
        ] {
            let photo = Photo::new(original, digitized, modify);
            let path = photo.path.to_str().unwrap();
            let file = AFile::new(0, path, 1).unwrap();
            let taken = expected.and_then(t_utils::meta_date_to_timestamp)
                .or_else(|| t_utils::FileInfo::new(path).unwrap().modified);
            assert_eq!(file.e_date_time.as_deref(), expected);
            assert_eq!(file.taken_date, taken);
            assert_eq!(AFile::native_capture_date(path, 1, None).unwrap(), (file.e_date_time.clone(), taken));
            assert_eq!(Some(AFile::capture_timestamp_with_raw_info(path, 1, None).unwrap()), taken);
        }
    }

    #[test]
    fn capture_date_prefers_backend_original_over_native_create_date_and_preserves_raw_timestamp() {
        let photo = Photo::new(None, Some("2021:02:03 04:05:06"), Some("2026:12:01 08:00:00"));
        let exif = t_image::read_exif_permissive(photo.path.to_str().unwrap());
        let header = fs::read(&photo.path).unwrap();
        let original = "2020:01:02 03:04:05";
        let deep = crate::metadata::embedded::Metadata { date: Some(original.into()), ..Default::default() };
        let taken = t_utils::meta_date_to_timestamp(original).unwrap();
        assert_eq!(AFile::photo_capture_date(&exif, Some(&header), &deep, None, Some(1)), (Some(original.into()), Some(taken)));
        let selected = AFile::photo_capture_date(&exif, Some(&header), &Default::default(), Some(taken), Some(1));
        assert_eq!(selected.1, Some(taken));
        assert_eq!(selected.0.as_deref().and_then(t_utils::meta_date_to_timestamp), Some(taken));
        let deep = crate::metadata::embedded::read(&photo.path);
        assert_eq!(deep.digitized_date.as_deref().and_then(t_utils::meta_date_to_timestamp), t_utils::meta_date_to_timestamp("2021:02:03 04:05:06"));
        let raw_info = t_libraw::RawInfo {
            dimensions: Some((2, 2)),
            meta: t_libraw::RawMeta {
                make: None, model: None, software: None, artist: None, description: None,
                timestamp: Some(taken), iso_speed: None, shutter: None, aperture: None,
                focal_len: None, flash_used: None, lens_make: None, lens_model: None,
            },
        };
        let path = photo.path.to_str().unwrap();
        let file = AFile::new_with_raw_info(0, path, 3, Some(raw_info.clone())).unwrap();
        assert_eq!(AFile::native_capture_date(path, 3, Some(&raw_info)).unwrap(), (file.e_date_time, file.taken_date));
        assert_eq!(AFile::capture_timestamp_with_raw_info(path, 3, Some(&raw_info)).unwrap(), taken);
    }

    #[test]
    fn explicit_refresh_repairs_saved_dates_without_losing_catalog_edits() {
        let original = "2020:01:02 03:04:05";
        let exported = "2026:12:01 08:00:00";
        let photo = Photo::new(None, Some(original), Some(exported));
        TEST_DB_PATH.with(|path| path.replace(Some(photo.dir.join("catalog.db").to_str().unwrap().to_owned())));
        create_db_internal().unwrap();
        let conn = open_conn().unwrap();
        conn.execute("INSERT INTO albums(id,name,path) VALUES(910627,'fixture',?1)", [photo.dir.to_str().unwrap()]).unwrap();
        let folder = AFolder::add_to_db(910627, photo.dir.to_str().unwrap()).unwrap();
        let mut old = AFile::new(folder.id.unwrap(), photo.path.to_str().unwrap(), 1).unwrap();
        old.e_date_time = Some(exported.into());
        old.taken_date = t_utils::meta_date_to_timestamp(exported);
        old.rating = Some(4);
        old.is_favorite = Some(true);
        old.comments = Some("Keep this comment".into());
        old.insert().unwrap();
        let id = AFile::fetch(folder.id.unwrap(), photo.path.to_str().unwrap()).unwrap().unwrap().id.unwrap();
        conn.execute_batch("INSERT INTO atags(id,name) VALUES(910627,'keep');
            INSERT INTO acollections(id,name,created_at,updated_at) VALUES(910627,'keep',0,0);").unwrap();
        conn.execute("INSERT INTO afile_tags(file_id,tag_id) VALUES(?1,910627)", [id]).unwrap();
        conn.execute("INSERT INTO acollections_files(collection_id,file_id,added_at) VALUES(910627,?1,0)", [id]).unwrap();
        let refreshed = AFile::refresh_metadata(id, true).unwrap();
        assert!(!refreshed.skipped);
        assert_eq!(refreshed.file.id, Some(id));
        assert_eq!(refreshed.file.e_date_time.as_deref(), Some(original));
        assert_eq!(refreshed.file.taken_date, t_utils::meta_date_to_timestamp(original));
        assert_eq!(refreshed.file.rating, Some(4));
        assert_eq!(refreshed.file.is_favorite, Some(true));
        assert_eq!(refreshed.file.comments.as_deref(), Some("Keep this comment"));
        for table in ["afile_tags", "acollections_files"] {
            assert_eq!(conn.query_row(&format!("SELECT COUNT(*) FROM {table} WHERE file_id=?1"), [id], |r| r.get::<_, i64>(0)).unwrap(), 1);
        }
    }

    #[test]
    fn edited_capture_date_and_gps_survive_xmp_save_and_explicit_refresh() {
        struct RestoreImport(bool);
        impl Drop for RestoreImport {
            fn drop(&mut self) {
                crate::metadata::xmp::set_xmp_import_enabled(self.0);
            }
        }
        let _restore = RestoreImport(crate::metadata::xmp::is_xmp_import_enabled());

        for (import_enabled, exif_date) in [(true, None), (false, None), (false, Some("2020:01:02 03:04:05"))] {
            crate::metadata::xmp::set_xmp_import_enabled(import_enabled);
            let photo = Photo::new(None, exif_date, None);
            TEST_DB_PATH.with(|path| path.replace(Some(photo.dir.join("catalog.db").to_str().unwrap().to_owned())));
            create_db_internal().unwrap();
            let conn = open_conn().unwrap();
            conn.execute("INSERT INTO albums(id,name,path) VALUES(910628,'fixture',?1)", [photo.dir.to_str().unwrap()]).unwrap();
            let folder = AFolder::add_to_db(910628, photo.dir.to_str().unwrap()).unwrap();
            let file = AFile::new(folder.id.unwrap(), photo.path.to_str().unwrap(), 1).unwrap();
            file.insert().unwrap();
            let id = AFile::fetch(folder.id.unwrap(), photo.path.to_str().unwrap()).unwrap().unwrap().id.unwrap();

            let edited = "2026:12:11 23:34:07";
            let edited_ts = t_utils::meta_date_to_timestamp(edited).unwrap();
            conn.execute(
                "UPDATE afiles SET e_date_time=?1, taken_date=?2, gps_latitude=35.6762, gps_longitude=139.6503 WHERE id=?3",
                params![edited, edited_ts, id],
            ).unwrap();
            conn.execute(
                "INSERT INTO axmp_imports(file_id, dirty) VALUES(?1, ?2)
                 ON CONFLICT(file_id) DO UPDATE SET dirty = dirty | excluded.dirty",
                params![id, crate::metadata::schema::CAPTURE_DATE_BIT | crate::metadata::schema::GPS_BIT],
            ).unwrap();

            assert_eq!(crate::metadata::xmp::save_batch(&conn, &[id]).saved_ids, vec![id]);

            let refreshed = AFile::refresh_metadata(id, true).unwrap();
            assert_eq!(
                refreshed.file.e_date_time.as_deref(),
                Some(edited),
                "import_enabled={import_enabled}: e_date_time lost after save + refresh"
            );
            assert_eq!(
                refreshed.file.taken_date,
                Some(edited_ts),
                "import_enabled={import_enabled}: taken_date lost after save + refresh"
            );
            assert!(
                (refreshed.file.gps_latitude.unwrap() - 35.6762).abs() < 1e-4,
                "import_enabled={import_enabled}: gps_latitude lost after save + refresh"
            );
        }
    }
}

#[cfg(test)]
pub(crate) mod scan_test_support {
    use super::*;

    pub struct Catalog(pub PathBuf);
    impl Catalog {
        pub fn new() -> Self {
            let id = uuid::Uuid::new_v4().to_string();
            let fixture = Self(std::env::temp_dir().join(format!("lap-directory-scan-{id}")));
            fs::create_dir_all(&fixture.0).unwrap();
            TEST_DB_PATH.with(|path| path.replace(Some(fixture.0.join("catalog.db").to_str().unwrap().to_owned())));
            crate::t_config::set_test_library_id(Some(format!("test-library-{id}")));
            create_db_internal().unwrap();
            fixture
        }

        pub fn album(&self, name: &str, scan_immediately: bool) -> (Album, AFolder) {
            let path = self.0.join(name);
            fs::create_dir_all(&path).unwrap();
            let path = path.to_str().unwrap();
            let album = Album::add_album_to_db(path).unwrap();
            let id = album.id.unwrap();
            Album::edit(id, name, "", 7, 0, &[]).unwrap();
            if !scan_immediately { FolderScanState::defer_album(id, path).unwrap(); }
            (Album::get_album_by_id(id).unwrap(), AFolder::add_to_db(id, path).unwrap())
        }
    }
    impl Drop for Catalog {
        fn drop(&mut self) {
            TEST_DB_PATH.with(|path| path.replace(None));
            crate::t_config::set_test_library_id(None);
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod directory_scan_tests {
    use super::*;
    use super::scan_test_support::Catalog;

    #[test]
    fn migrations_26_27_preserve_legacy_counts_until_backfill_and_ignore_new_folders() {
        let fixture = Catalog::new();
        let (album, root) = fixture.album("legacy", true);
        let id = album.id.unwrap();
        let child_path = fixture.0.join("legacy/child");
        fs::create_dir(&child_path).unwrap();
        let child = AFolder::add_to_db(id, child_path.to_str().unwrap()).unwrap();
        let conn = open_conn().unwrap();
        conn.execute("UPDATE albums SET last_scan_time=123,skipped_count=95,skipped_size=950,failed_count=2,failed_size=20 WHERE id=?1", [id]).unwrap();
        for column in ["skipped_count", "skipped_size", "failed_count", "failed_size"] {
            conn.execute(&format!("ALTER TABLE folder_scan_state DROP COLUMN {column}"), []).unwrap();
        }
        conn.execute_batch("PRAGMA user_version=25;").unwrap();
        crate::t_migration::check_and_migrate(&conn).unwrap();
        crate::t_migration::check_and_migrate(&conn).unwrap();
        assert_eq!(conn.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0)).unwrap(), 30);
        let history = FolderScanCounts { skipped_count: 95, skipped_size: 950, failed_count: 2, failed_size: 20 };
        assert_eq!(FolderScanState::album_counts(id).unwrap(), history);
        assert_eq!(FolderScanState::directory_scan_failed(root.id.unwrap()).unwrap(), Some(false));
        let current = FolderScanCounts { skipped_count: 1, skipped_size: 10, ..Default::default() };
        FolderScanState::save_counts([(root.id.unwrap(), &current)]).unwrap();
        assert_eq!(FolderScanState::album_counts(id).unwrap(), history);
        FolderScanState::save_counts([(child.id.unwrap(), &FolderScanCounts::default())]).unwrap();
        assert_eq!(FolderScanState::album_counts(id).unwrap(), current);
        let added = fixture.0.join("legacy/new");
        fs::create_dir(&added).unwrap();
        AFolder::add_to_db(id, added.to_str().unwrap()).unwrap();
        assert_eq!(FolderScanState::album_counts(id).unwrap(), current);
        FolderScanState::save_counts([(root.id.unwrap(), &FolderScanCounts::default())]).unwrap();
        assert_eq!(FolderScanState::album_counts(id).unwrap(), FolderScanCounts::default());
    }

    #[test]
    fn deferred_album_tracks_visits_and_full_scan_cleans_only_its_marker() {
        let fixture = Catalog::new();
        let (album, root) = fixture.album("deferred", false);
        let id = album.id.unwrap();
        let child_path = fixture.0.join("deferred/child");
        fs::create_dir(&child_path).unwrap();
        let child = AFolder::add_to_db(id, child_path.to_str().unwrap()).unwrap();
        let (other, _) = fixture.album("other", false);
        assert!(FolderScanState::deferred_albums().unwrap().contains(&id));
        let unvisited = FolderScanState::unvisited_deferred_folders().unwrap();
        assert!(unvisited.contains(&root.id.unwrap()) && unvisited.contains(&child.id.unwrap()));
        assert!(AFolder::get_all_with_scan_state().unwrap().iter().find(|f| f.id == root.id).unwrap().is_unscanned);
        FolderScanState::save_counts([(root.id.unwrap(), &FolderScanCounts::default())]).unwrap();
        assert!(!AFolder::get_all_with_scan_state().unwrap().iter().find(|f| f.id == root.id).unwrap().is_unscanned);
        assert!(FolderScanState::unvisited_deferred_folders().unwrap().contains(&child.id.unwrap()));
        Album::update_last_scan_time(id, 123).unwrap();
        let deferred = FolderScanState::deferred_albums().unwrap();
        assert!(!deferred.contains(&id));
        assert!(deferred.contains(&other.id.unwrap()));
        let conn = open_conn().unwrap();
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM folder_scan_state s JOIN afolders f ON f.id=s.folder_id WHERE f.album_id=?1 AND s.scanner=?2", params![id, FolderScanState::DEFERRED_ALBUM], |row| row.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(FolderScanState::directory_scan_failed(root.id.unwrap()).unwrap(), Some(false));
    }

    #[test]
    fn visible_counts_bind_the_album_scope_and_keep_global_queries_working() {
        let fixture = Catalog::new();
        let (first, first_folder) = fixture.album("first", true);
        let (second, second_folder) = fixture.album("second", true);
        let conn = open_conn().unwrap();
        for (folder_id, name) in [(first_folder.id.unwrap(), "a.jpg"), (first_folder.id.unwrap(), "b.jpg"), (second_folder.id.unwrap(), "c.jpg")] {
            conn.execute("INSERT INTO afiles(folder_id,name,size,file_type) VALUES(?1,?2,0,1)", params![folder_id, name]).unwrap();
        }
        let all = Album::get_visible_counts(None).unwrap();
        assert_eq!(all.get(&first.id.unwrap()), Some(&2));
        assert_eq!(all.get(&second.id.unwrap()), Some(&1));
        let scoped = Album::get_visible_counts(first.id).unwrap();
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped.get(&first.id.unwrap()), Some(&2));
        assert!(Album::get_visible_counts(Some(i64::MAX)).unwrap().is_empty());
    }

    #[test]
    fn failed_counts_are_an_attempted_scan_for_every_previous_state() {
        let fixture = Catalog::new();
        let (album, folder) = fixture.album("failures", false);
        let id = folder.id.unwrap();
        assert_eq!(FolderScanState::directory_scan_failed(id).unwrap(), None);
        for version in [-1, 0, 2] {
            let conn = open_conn().unwrap();
            conn.execute("INSERT INTO folder_scan_state(folder_id,scanner,version,updated_at) VALUES(?1,?2,?3,0) ON CONFLICT(folder_id,scanner) DO UPDATE SET version=excluded.version", params![id, FolderScanState::DIRECTORY_CONTENTS, version]).unwrap();
            let counts = FolderScanCounts { failed_count: 1, failed_size: 99, ..Default::default() };
            FolderScanState::save_counts([(id, &counts)]).unwrap();
            assert!(!FolderScanState::needs_version(id, FolderScanState::DIRECTORY_CONTENTS, 2).unwrap());
            assert_eq!(FolderScanState::directory_scan_failed(id).unwrap(), Some(true));
            assert!(!FolderScanState::unvisited_deferred_folders().unwrap().contains(&id));
            assert_eq!(FolderScanState::album_counts(album.id.unwrap()).unwrap(), counts);
            assert_eq!(serde_json::to_value(&counts).unwrap(), serde_json::json!({"skippedCount":0,"skippedSize":0,"failedCount":1,"failedSize":99}));
            let updated: i64 = conn.query_row("SELECT updated_at FROM folder_scan_state WHERE folder_id=?1 AND scanner=?2", params![id, FolderScanState::DIRECTORY_CONTENTS], |row| row.get(0)).unwrap();
            FolderScanState::save_counts([(id, &counts)]).unwrap();
            assert_eq!(conn.query_row("SELECT updated_at FROM folder_scan_state WHERE folder_id=?1 AND scanner=?2", params![id, FolderScanState::DIRECTORY_CONTENTS], |row| row.get::<_,i64>(0)).unwrap(), updated);
        }
    }
}

#[cfg(test)]
mod people_management_tests {
    use super::*;
    use crate::t_config::{
        CustomSmartAlbumState, LibraryState, SmartAlbumRuleState,
    };
    use crate::t_sqlite::scan_test_support::Catalog;

    fn fixture() -> (Catalog, i64, PathBuf) {
        let catalog = Catalog::new();
        let (_album, folder) = catalog.album("people", false);
        let folder_id = folder.id.unwrap();
        let folder_path = PathBuf::from(&folder.path);
        (catalog, folder_id, folder_path)
    }

    fn add_file(conn: &Connection, folder_id: i64, name: &str) -> i64 {
        conn.execute(
            "INSERT INTO afiles (folder_id, name, size, file_type, width, height, has_faces)
             VALUES (?1, ?2, 0, 1, 100, 100, 1)",
            params![folder_id, name],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn add_person(
        conn: &Connection,
        name: Option<&str>,
        is_named: bool,
        hidden: bool,
        pinned: bool,
    ) -> i64 {
        conn.execute(
            "INSERT INTO persons
                (name, created_at, is_named, is_hidden, is_pinned)
             VALUES (?1, 0, ?2, ?3, ?4)",
            params![name, is_named as i64, hidden as i64, pinned as i64],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn add_face(
        conn: &Connection,
        file_id: i64,
        embedding: Option<&[f32]>,
        person_id: Option<i64>,
        assignment_source: i32,
        quality_score: f64,
    ) -> i64 {
        let embedding_bytes = embedding.map(face_embedding_bytes);
        let bbox = serde_json::json!({
            "x": 10.0, "y": 20.0, "width": 30.0, "height": 40.0, "confidence": 0.9
        })
        .to_string();
        conn.execute(
            "INSERT INTO faces
                (file_id, bbox, embedding, person_id, created_at,
                 assignment_source, is_ignored, embedding_version, quality_score)
             VALUES (?1, ?2, ?3, ?4, 0, ?5, 0, 1, ?6)",
            params![file_id, bbox, embedding_bytes, person_id, assignment_source, quality_score],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn page_request(include_hidden: bool) -> PersonPageRequest {
        PersonPageRequest {
            sort: 0,
            offset: 0,
            limit: 10,
            search: String::new(),
            include_hidden,
            only_favorite: false,
            group_id: None,
            min_unnamed_faces: 0,
            refresh_summary: None,
        }
    }

    #[test]
    fn opening_legacy_library_migrates_people_columns_before_new_indexes() {
        let _catalog = Catalog::new();
        {
            let conn = open_conn().unwrap();
            // Simulate a Beta library (people tables without the Phase 1
            // columns) that still has the new indexes from an earlier build.
            conn.execute_batch(
                "DROP INDEX IF EXISTS idx_persons_hidden_pinned;
                 DROP INDEX IF EXISTS idx_faces_unassigned;
                 DROP INDEX IF EXISTS idx_faces_person_ignored;
                 ALTER TABLE persons DROP COLUMN is_hidden;
                 ALTER TABLE faces DROP COLUMN is_ignored;
                 PRAGMA user_version = 28;",
            )
            .unwrap();
        }
        create_db_internal().unwrap();
        let conn = open_conn().unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('persons') WHERE name = 'is_hidden'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('faces') WHERE name = 'is_ignored'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index'
                 AND name IN ('idx_persons_hidden_pinned', 'idx_faces_unassigned',
                              'idx_faces_person_ignored')",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            3
        );
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            30
        );
    }

    #[test]
    fn merge_moves_faces_merges_rejections_inherits_cover_and_rewrites_smart_rules() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let v1 = vec![1.0f32, 0.0, 0.0, 0.0];
        let v2 = vec![0.0f32, 1.0, 0.0, 0.0];

        let alice = add_person(&conn, Some("Alice"), true, false, false);
        let alice_file = add_file(&conn, folder_id, "alice.jpg");
        let alice_face = add_face(&conn, alice_file, Some(&v1), Some(alice), 1, 0.4);
        let bob = add_person(&conn, Some("Bob"), true, false, false);
        let bob_file = add_file(&conn, folder_id, "bob.jpg");
        let bob_face = add_face(&conn, bob_file, Some(&v2), Some(bob), 1, 0.6);
        conn.execute(
            "UPDATE persons SET cover_face_id = ?1 WHERE id = ?2",
            params![bob_face, bob],
        )
        .unwrap();
        let stranger_file = add_file(&conn, folder_id, "stranger.jpg");
        let stranger_face =
            add_face(&conn, stranger_file, Some(&v1), None, 0, 0.1);

        conn.execute(
            "INSERT INTO face_rejections (face_id, person_id, created_at)
             VALUES (?1, ?2, 0), (?3, ?4, 0), (?5, ?6, 0)",
            params![
                stranger_face,
                bob,
                alice_face,
                alice,
                bob_face,
                alice
            ],
        )
        .unwrap();

        let merged = Person::merge(vec![bob], alice).unwrap();
        assert_eq!(merged.id, alice);
        assert_eq!(merged.name.as_deref(), Some("Alice"));
        assert!(merged.is_named);
        assert_eq!(merged.count, 2);

        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM persons WHERE id = ?1",
                [bob],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        let (owner, source): (Option<i64>, i64) = conn
            .query_row(
                "SELECT person_id, assignment_source FROM faces WHERE id = ?1",
                [bob_face],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((owner, source), (Some(alice), 1));
        let (cover, centroid_count): (Option<i64>, i64) = conn
            .query_row(
                "SELECT cover_face_id, centroid_count FROM persons WHERE id = ?1",
                [alice],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(cover, Some(bob_face), "target inherits the source cover");
        assert_eq!(centroid_count, 2);
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM face_rejections WHERE face_id = ?1 AND person_id = ?2",
                params![stranger_face, alice],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1,
            "source rejections are rewritten to the surviving person"
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM face_rejections
                 WHERE person_id = ?1 AND face_id IN (?2, ?3)",
                params![alice, alice_face, bob_face],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            0,
            "self-rejections are removed"
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM face_rejections WHERE person_id = ?1",
                [bob],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );

        let mut state = LibraryState::default();
        let mut album = CustomSmartAlbumState::default();
        album.id = "smart-people".into();
        album.name = "People".into();
        album.query.rules = vec![
            SmartAlbumRuleState {
                id: "r-number".into(),
                field: "person".into(),
                operator: "has".into(),
                value: serde_json::json!(bob),
            },
            SmartAlbumRuleState {
                id: "r-string".into(),
                field: "person".into(),
                operator: "not_has".into(),
                value: serde_json::json!(bob.to_string()),
            },
            SmartAlbumRuleState {
                id: "r-tag".into(),
                field: "tag".into(),
                operator: "has".into(),
                value: serde_json::json!(bob),
            },
            SmartAlbumRuleState {
                id: "r-unrelated".into(),
                field: "person".into(),
                operator: "has".into(),
                value: serde_json::json!(999),
            },
        ];
        state.smart_albums.push(album);
        assert_eq!(rewrite_smart_album_person_rules(&mut state, &[bob], alice), 2);
        let rules = &state.smart_albums[0].query.rules;
        assert_eq!(rules[0].value, serde_json::json!(alice));
        assert_eq!(rules[1].value, serde_json::json!(alice.to_string()));
        assert_eq!(rules[2].value, serde_json::json!(bob));
        assert_eq!(rules[3].value, serde_json::json!(999));
        assert!(state.smart_albums[0].updated_at > 0);
    }

    #[test]
    fn removing_faces_records_rejections_refreshes_cover_and_cleans_empty_unnamed() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let v1 = vec![1.0f32, 0.0, 0.0, 0.0];
        let person = add_person(&conn, None, false, false, false);
        let file1 = add_file(&conn, folder_id, "one.jpg");
        let file2 = add_file(&conn, folder_id, "two.jpg");
        let face1 = add_face(&conn, file1, Some(&v1), Some(person), 0, 0.2);
        let face2 = add_face(&conn, file2, Some(&v1), Some(person), 0, 0.9);
        conn.execute(
            "UPDATE persons SET cover_face_id = ?1 WHERE id = ?2",
            params![face1, person],
        )
        .unwrap();
        Person::recompute_centroid(person).unwrap();

        Face::remove_from_person(vec![face1], person).unwrap();
        let (owner, source): (Option<i64>, i64) = conn
            .query_row(
                "SELECT person_id, assignment_source FROM faces WHERE id = ?1",
                [face1],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((owner, source), (None, 0));
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM face_rejections WHERE face_id = ?1 AND person_id = ?2",
                params![face1, person],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        let (cover, centroid_count): (Option<i64>, i64) = conn
            .query_row(
                "SELECT cover_face_id, centroid_count FROM persons WHERE id = ?1",
                [person],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(cover, Some(face2), "higher quality face becomes cover");
        assert_eq!(centroid_count, 1);

        Face::remove_from_person(vec![face2], person).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM persons WHERE id = ?1",
                [person],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            0,
            "empty unnamed people are removed automatically"
        );
    }

    #[test]
    fn reassign_to_a_new_name_then_to_an_existing_person() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let v1 = vec![1.0f32, 0.0, 0.0, 0.0];
        let alice = add_person(&conn, Some("Alice"), true, false, false);
        let file = add_file(&conn, folder_id, "face.jpg");
        let face = add_face(&conn, file, Some(&v1), Some(alice), 1, 0.5);

        let created = Face::reassign(vec![face], None, Some("  Charlie  ".into())).unwrap();
        assert_eq!(created.name.as_deref(), Some("Charlie"));
        assert!(created.is_named);
        assert_eq!(created.count, 1);
        let charlie = created.id;
        let (owner, source): (Option<i64>, i64) = conn
            .query_row(
                "SELECT person_id, assignment_source FROM faces WHERE id = ?1",
                [face],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((owner, source), (Some(charlie), 1));
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM face_rejections WHERE face_id = ?1 AND person_id = ?2",
                params![face, alice],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM persons WHERE id = ?1",
                [alice],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1,
            "named source people are kept even when empty"
        );

        let moved = Face::reassign(vec![face], Some(alice), None).unwrap();
        assert_eq!(moved.id, alice);
        assert_eq!(moved.count, 1);
        assert_eq!(
            conn.query_row(
                "SELECT assignment_source FROM faces WHERE id = ?1",
                [face],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM face_rejections WHERE face_id = ?1 AND person_id = ?2",
                params![face, charlie],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
    }

    #[test]
    fn ignoring_faces_unassigns_them_and_get_by_file_reports_the_overlay_data() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let v1 = vec![1.0f32, 0.0, 0.0, 0.0];
        let alice = add_person(&conn, Some("Alice"), true, false, false);
        let file = add_file(&conn, folder_id, "ignored.jpg");
        let face = add_face(&conn, file, Some(&v1), Some(alice), 0, 0.5);
        conn.execute(
            "UPDATE faces SET bbox = ?1 WHERE id = ?2",
            params![
                serde_json::json!({
                    "x": 12.5, "y": 13.5, "width": 14.5, "height": 15.5, "confidence": 0.87
                })
                .to_string(),
                face
            ],
        )
        .unwrap();

        Face::set_ignored(vec![face], true).unwrap();
        let (ignored, owner, source): (i64, Option<i64>, i64) = conn
            .query_row(
                "SELECT is_ignored, person_id, assignment_source FROM faces WHERE id = ?1",
                [face],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!((ignored, owner, source), (1, None, 0));
        let items = Face::get_by_file(file).unwrap();
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.face_id, face);
        assert_eq!((item.x, item.y, item.width, item.height), (12.5, 13.5, 14.5, 15.5));
        assert!((item.confidence - 0.87).abs() < 1e-6);
        assert!(item.is_ignored);
        assert_eq!(item.person_id, None);
        assert_eq!(item.assignment_source, 0);

        Face::set_ignored(vec![face], false).unwrap();
        let (ignored, owner, source): (i64, Option<i64>, i64) = conn
            .query_row(
                "SELECT is_ignored, person_id, assignment_source FROM faces WHERE id = ?1",
                [face],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!((ignored, owner, source), (0, None, 0));
    }

    #[test]
    fn get_page_excludes_hidden_empty_and_ignored_people_and_filters_favorites() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let v1 = vec![1.0f32, 0.0, 0.0, 0.0];

        let zed = add_person(&conn, Some("Zed"), true, false, true);
        let zed_file = add_file(&conn, folder_id, "zed.jpg");
        add_face(&conn, zed_file, Some(&v1), Some(zed), 1, 0.5);
        let hidden = add_person(&conn, Some("Hidden"), true, true, true);
        let hidden_file = add_file(&conn, folder_id, "hidden.jpg");
        add_face(&conn, hidden_file, Some(&v1), Some(hidden), 1, 0.5);
        let alpha = add_person(&conn, Some("Alpha"), true, false, false);
        let alpha_file = add_file(&conn, folder_id, "alpha.jpg");
        add_face(&conn, alpha_file, Some(&v1), Some(alpha), 1, 0.5);
        add_person(&conn, Some("Empty"), true, false, false);
        let ignored_person = add_person(&conn, Some("Ignored"), true, false, false);
        let ignored_file = add_file(&conn, folder_id, "ignored.jpg");
        let ignored_face =
            add_face(&conn, ignored_file, Some(&v1), Some(ignored_person), 0, 0.5);
        conn.execute("UPDATE faces SET is_ignored = 1 WHERE id = ?1", [ignored_face])
            .unwrap();

        let mut request = page_request(false);
        request.refresh_summary = Some(PersonPageRefreshSummary {
            selected_person_id: Some(hidden),
        });
        let page = Person::get_page(&request).unwrap();
        let ids: Vec<i64> = page.persons.iter().map(|person| person.id).collect();
        assert_eq!(ids, vec![alpha, zed]);
        assert_eq!(page.total, 2);
        assert_eq!(page.visible_total, Some(2));
        assert_eq!(page.selected_person_visible, Some(false));
        assert!(!page.persons[0].is_pinned);
        assert!(page.persons[1].is_pinned);

        let mut fav_request = page_request(false);
        fav_request.only_favorite = true;
        let fav_page = Person::get_page(&fav_request).unwrap();
        let fav_ids: Vec<i64> = fav_page.persons.iter().map(|person| person.id).collect();
        assert_eq!(fav_ids, vec![zed]);

        let mut request = page_request(true);
        request.refresh_summary = Some(PersonPageRefreshSummary {
            selected_person_id: Some(hidden),
        });
        let page = Person::get_page(&request).unwrap();
        let ids: Vec<i64> = page.persons.iter().map(|person| person.id).collect();
        assert_eq!(ids, vec![alpha, hidden, zed]);
        assert_eq!(page.total, 3);
        assert_eq!(page.selected_person_visible, Some(true));
        assert!(page.persons[1].is_hidden);
    }

    #[test]
    fn name_search_returns_named_people_sorted_by_photo_count() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let v1 = vec![1.0f32, 0.0, 0.0, 0.0];
        let theo = add_person(&conn, Some("Theo"), true, false, false);
        for name in ["theo-1.jpg", "theo-2.jpg"] {
            let file = add_file(&conn, folder_id, name);
            add_face(&conn, file, Some(&v1), Some(theo), 1, 0.5);
        }
        let theodore = add_person(&conn, Some("Theodore"), true, false, false);
        let file = add_file(&conn, folder_id, "theodore.jpg");
        add_face(&conn, file, Some(&v1), Some(theodore), 1, 0.5);
        let alice = add_person(&conn, Some("Alice"), true, false, false);
        let file = add_file(&conn, folder_id, "alice.jpg");
        add_face(&conn, file, Some(&v1), Some(alice), 1, 0.5);
        add_person(&conn, None, false, false, false);

        let suggestions = Person::search_names("the", 10).unwrap();
        assert_eq!(
            suggestions.iter().map(|item| item.id).collect::<Vec<_>>(),
            vec![theo, theodore]
        );
        assert_eq!(
            suggestions.iter().map(|item| item.count).collect::<Vec<_>>(),
            vec![2, 1]
        );
        assert_eq!(suggestions[0].name, "Theo");
        assert!(Person::search_names("the", 0).unwrap().is_empty());
        let all = Person::search_names("", 10).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].id, theo);
        assert!(all.iter().all(|item| !item.name.is_empty()));
    }

    #[test]
    fn rename_marks_named_faces_manual_and_delete_returns_them_to_the_pool() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let v1 = vec![1.0f32, 0.0, 0.0, 0.0];
        let person = add_person(&conn, None, false, false, false);
        let file = add_file(&conn, folder_id, "person.jpg");
        let face = add_face(&conn, file, Some(&v1), Some(person), 0, 0.5);

        Person::rename(person, "Alice").unwrap();
        let (name, is_named): (Option<String>, i64) = conn
            .query_row(
                "SELECT name, is_named FROM persons WHERE id = ?1",
                [person],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(name.as_deref(), Some("Alice"));
        assert_eq!(is_named, 1);
        assert_eq!(
            conn.query_row(
                "SELECT assignment_source FROM faces WHERE id = ?1",
                [face],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );

        Person::delete(person).unwrap();
        let (owner, source): (Option<i64>, i64) = conn
            .query_row(
                "SELECT person_id, assignment_source FROM faces WHERE id = ?1",
                [face],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((owner, source), (None, 0));
    }

    #[test]
    fn deleting_files_cleans_empty_unnamed_people_but_keeps_named_ones() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let v1 = vec![1.0f32, 0.0, 0.0, 0.0];
        let unnamed = add_person(&conn, None, false, false, false);
        let unnamed_file = add_file(&conn, folder_id, "unnamed.jpg");
        add_face(&conn, unnamed_file, Some(&v1), Some(unnamed), 0, 0.5);
        let named = add_person(&conn, Some("Alice"), true, false, false);
        let named_file = add_file(&conn, folder_id, "named.jpg");
        add_face(&conn, named_file, Some(&v1), Some(named), 1, 0.5);

        AFile::delete(unnamed_file).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM persons WHERE id = ?1",
                [unnamed],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        AFile::delete(named_file).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM persons WHERE id = ?1",
                [named],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert_eq!(Person::cleanup_empty_unnamed().unwrap(), 0);
        let page = Person::get_page(&page_request(true)).unwrap();
        assert!(page.persons.is_empty(), "empty named people are not listed");
    }

    #[test]
    fn best_cover_prefers_quality_and_set_cover_returns_a_thumbnail() {
        let (_catalog, folder_id, folder_path) = fixture();
        let conn = open_conn().unwrap();
        let v1 = vec![1.0f32, 0.0, 0.0, 0.0];
        let person = add_person(&conn, Some("Dana"), true, false, false);
        let file = add_file(&conn, folder_id, "portrait.jpg");
        image::save_buffer(
            folder_path.join("portrait.jpg"),
            &vec![180u8; 100 * 100 * 3],
            100,
            100,
            image::ColorType::Rgb8,
        )
        .unwrap();
        let low_quality = add_face(&conn, file, Some(&v1), Some(person), 1, 0.1);
        let high_quality = add_face(&conn, file, Some(&v1), Some(person), 1, 0.9);
        for (face_id, x, size) in [(low_quality, 0.0, 60.0), (high_quality, 20.0, 20.0)] {
            conn.execute(
                "UPDATE faces SET bbox = ?1 WHERE id = ?2",
                params![
                    serde_json::json!({
                        "x": x, "y": x, "width": size, "height": size, "confidence": 0.9
                    })
                    .to_string(),
                    face_id
                ],
            )
            .unwrap();
        }
        conn.execute(
            "UPDATE persons SET cover_face_id = ?1 WHERE id = ?2",
            params![low_quality, person],
        )
        .unwrap();
        assert_eq!(
            best_cover_face_on(&conn, person).unwrap(),
            Some(high_quality)
        );

        let thumbnail = Person::set_cover_face(person, high_quality).unwrap();
        assert!(!thumbnail.is_empty());
        let bytes = general_purpose::STANDARD.decode(thumbnail).unwrap();
        assert!(bytes.starts_with(&[0xFF, 0xD8]), "cover returns JPEG base64");
        assert_eq!(
            conn.query_row(
                "SELECT cover_face_id FROM persons WHERE id = ?1",
                [person],
                |row| row.get::<_, Option<i64>>(0)
            )
            .unwrap(),
            Some(high_quality)
        );
        assert!(Person::set_cover_face(person, 999_999).is_err());
    }

    #[test]
    fn people_edits_enqueue_face_region_writeback_only_when_auto_save_is_on() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let alice_file = add_file(&conn, folder_id, "alice.jpg");
        let bob_file = add_file(&conn, folder_id, "bob.jpg");
        let alice = add_person(&conn, Some("Alice"), true, false, false);
        let bob = add_person(&conn, Some("Bob"), true, false, false);
        let alice_face = add_face(&conn, alice_file, None, Some(alice), 1, 0.0);
        let bob_face = add_face(&conn, bob_file, None, Some(bob), 1, 0.0);

        let clear_queue = || {
            conn.execute("DELETE FROM axmp_write_queue", [])
                .map_err(|error| error.to_string())
        };
        let queued = || -> Vec<i64> {
            conn.prepare("SELECT file_id FROM axmp_write_queue ORDER BY file_id")
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        let queued_mask = |file_id: i64| -> Option<i32> {
            conn.query_row(
                "SELECT mask FROM axmp_write_queue WHERE file_id=?1",
                [file_id],
                |row| row.get(0),
            )
            .optional()
            .unwrap()
        };

        // Auto Save XMP defaults to Off: edits still happen but never queue writes.
        clear_queue().unwrap();
        assert_eq!(Person::rename(alice, "Alicia").unwrap(), 1);
        assert!(queued().is_empty());

        conn.execute("UPDATE axmp_sync_control SET enabled=1", [])
            .unwrap();
        clear_queue().unwrap();
        Person::rename(alice, "Alice Again").unwrap();
        assert_eq!(queued(), vec![alice_file]);
        assert_ne!(
            queued_mask(alice_file).unwrap() & crate::metadata::schema::FACE_REGION_BIT,
            0
        );

        // Merge: source files move to the target name and must be rewritten.
        clear_queue().unwrap();
        Person::merge(vec![bob], alice).unwrap();
        assert_eq!(queued(), vec![bob_file]);
        assert_ne!(
            queued_mask(bob_file).unwrap() & crate::metadata::schema::FACE_REGION_BIT,
            0
        );

        // Remove from person: the named face disappears from this file.
        clear_queue().unwrap();
        Face::remove_from_person(vec![bob_face], alice).unwrap();
        assert_eq!(queued(), vec![bob_file]);
        let (person_id, source): (Option<i64>, i64) = conn
            .query_row(
                "SELECT person_id,assignment_source FROM faces WHERE id=?1",
                [bob_face],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((person_id, source), (None, 0));

        // Reassign: a face moved onto a named person is written again.
        clear_queue().unwrap();
        Face::reassign(vec![bob_face], Some(alice), None).unwrap();
        assert_eq!(queued(), vec![bob_file]);
        assert_eq!(
            conn.query_row(
                "SELECT person_id FROM faces WHERE id=?1",
                [bob_face],
                |row| row.get::<_, Option<i64>>(0),
            )
            .unwrap(),
            Some(alice)
        );

        // Ignore: the ignored face is filtered out and its file is queued for removal.
        clear_queue().unwrap();
        Face::set_ignored(vec![bob_face], true).unwrap();
        assert_eq!(queued(), vec![bob_file]);

        // Edits during disabled Auto Save stay silent.
        clear_queue().unwrap();
        conn.execute("UPDATE axmp_sync_control SET enabled=0", [])
            .unwrap();
        Face::set_ignored(vec![bob_face], false).unwrap();
        Person::rename(alice, "No Queue").unwrap();
        assert!(queued().is_empty());
        let _ = alice_face;
    }

    #[test]
    fn person_groups_crud_reorder_and_batch_membership() {
        let (_catalog, _folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let alice = add_person(&conn, Some("Alice"), true, false, false);
        let bob = add_person(&conn, Some("Bob"), true, false, false);

        let family = PersonGroup::create("  Family  ").unwrap();
        assert_eq!(family.name, "Family");
        assert_eq!(family.sort_order, 0);
        assert_eq!(family.person_count, 0);
        let friends = PersonGroup::create("Friends").unwrap();
        assert_eq!(friends.sort_order, 1);
        assert!(PersonGroup::create("family").is_err());
        assert!(PersonGroup::create("   ").is_err());

        let groups = PersonGroup::get_all().unwrap();
        assert_eq!(
            groups.iter().map(|group| group.name.as_str()).collect::<Vec<_>>(),
            vec!["Family", "Friends"]
        );
        assert_eq!(PersonGroup::rename(family.id, "Relatives").unwrap().name, "Relatives");
        assert!(PersonGroup::rename(friends.id, "relatives").is_err());
        PersonGroup::reorder(&[friends.id, family.id]).unwrap();
        let groups = PersonGroup::get_all().unwrap();
        assert_eq!(
            groups.iter().map(|group| group.name.as_str()).collect::<Vec<_>>(),
            vec!["Friends", "Relatives"]
        );
        assert_eq!(
            groups.iter().map(|group| group.sort_order).collect::<Vec<_>>(),
            vec![0, 1]
        );

        PersonGroup::set_person_groups(&[alice, bob], &[family.id, friends.id]).unwrap();
        let memberships = PersonGroup::memberships(&[alice, bob]).unwrap();
        assert_eq!(memberships.len(), 2);
        assert_eq!(memberships[0].group_ids.len(), 2);
        assert_eq!(memberships[1].group_ids.len(), 2);
        assert_eq!(
            PersonGroup::get_all()
                .unwrap()
                .iter()
                .map(|group| group.person_count)
                .collect::<Vec<_>>(),
            vec![2, 2]
        );

        PersonGroup::set_person_groups(&[alice], &[friends.id]).unwrap();
        let alice_memberships = PersonGroup::memberships(&[alice]).unwrap();
        assert_eq!(alice_memberships[0].group_ids, vec![friends.id]);
        let bob_memberships = PersonGroup::memberships(&[bob]).unwrap();
        assert_eq!(bob_memberships[0].group_ids.len(), 2);

        PersonGroup::set_person_groups(&[bob], &[]).unwrap();
        assert!(PersonGroup::memberships(&[bob]).unwrap()[0].group_ids.is_empty());
        PersonGroup::delete(friends.id).unwrap();
        assert_eq!(PersonGroup::get_all().unwrap().len(), 1);
        assert!(PersonGroup::memberships(&[alice]).unwrap()[0].group_ids.is_empty());
        assert!(PersonGroup::delete(friends.id).is_err());
    }

    #[test]
    fn merge_person_inherits_source_group_memberships_in_the_transaction() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let file = add_file(&conn, folder_id, "merge-groups.jpg");
        let target = add_person(&conn, Some("Alice"), true, false, false);
        let source = add_person(&conn, Some("Alicia"), true, false, false);
        add_face(&conn, file, None, Some(target), 1, 0.0);
        add_face(&conn, file, None, Some(source), 1, 0.0);
        let family = PersonGroup::create("Family").unwrap();
        let friends = PersonGroup::create("Friends").unwrap();
        PersonGroup::set_person_groups(&[target], &[family.id]).unwrap();
        PersonGroup::set_person_groups(&[source], &[family.id, friends.id]).unwrap();

        Person::merge(vec![source], target).unwrap();

        let mut group_ids = PersonGroup::memberships(&[target]).unwrap()[0]
            .group_ids
            .clone();
        group_ids.sort_unstable();
        let mut expected = vec![family.id, friends.id];
        expected.sort_unstable();
        assert_eq!(group_ids, expected, "target inherits the union of source groups");
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM person_group_members WHERE person_id=?1",
                [source],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
            0
        );
        assert_eq!(
            PersonGroup::get_all()
                .unwrap()
                .iter()
                .map(|group| group.person_count)
                .collect::<Vec<_>>(),
            vec![1, 1]
        );
    }

    #[test]
    fn person_page_filters_people_by_group() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let first = add_file(&conn, folder_id, "group-page-1.jpg");
        let second = add_file(&conn, folder_id, "group-page-2.jpg");
        let third = add_file(&conn, folder_id, "group-page-3.jpg");
        let alice = add_person(&conn, Some("Alice"), true, false, false);
        let bob = add_person(&conn, Some("Bob"), true, false, false);
        let carol = add_person(&conn, Some("Carol"), true, false, false);
        add_face(&conn, first, None, Some(alice), 1, 0.0);
        add_face(&conn, first, None, Some(bob), 1, 0.0);
        add_face(&conn, second, None, Some(alice), 1, 0.0);
        add_face(&conn, third, None, Some(carol), 1, 0.0);
        let family = PersonGroup::create("Family").unwrap();
        PersonGroup::set_person_groups(&[alice, bob], &[family.id]).unwrap();

        let page = Person::get_page(&PersonPageRequest {
            sort: 0,
            offset: 0,
            limit: 10,
            search: String::new(),
            include_hidden: false,
            only_favorite: false,
            min_unnamed_faces: 0,
            group_id: Some(family.id),
            refresh_summary: Some(PersonPageRefreshSummary {
                selected_person_id: Some(alice),
            }),
        })
        .unwrap();
        assert_eq!(
            page.persons.iter().map(|person| person.name.as_deref()).collect::<Vec<_>>(),
            vec![Some("Alice"), Some("Bob")]
        );
        assert_eq!(page.total, 2);
        assert_eq!(page.persons[0].count, 2);
        assert_eq!(page.persons[1].count, 1);

        let all = Person::get_page(&PersonPageRequest {
            group_id: None,
            refresh_summary: None,
            ..PersonPageRequest {
                sort: 0,
                offset: 0,
                limit: 10,
                search: String::new(),
                include_hidden: false,
                only_favorite: false,
                group_id: None,
                min_unnamed_faces: 0,
                refresh_summary: None,
            }
        })
        .unwrap();
        assert_eq!(all.total, 3);
    }

    #[test]
    fn group_photo_query_counts_each_file_once_and_excludes_ignored_faces() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let first = add_file(&conn, folder_id, "group-photo-1.jpg");
        let second = add_file(&conn, folder_id, "group-photo-2.jpg");
        let third = add_file(&conn, folder_id, "group-photo-3.jpg");
        let fourth = add_file(&conn, folder_id, "group-photo-4.jpg");
        let alice = add_person(&conn, Some("Alice"), true, false, false);
        let bob = add_person(&conn, Some("Bob"), true, false, false);
        let carol = add_person(&conn, Some("Carol"), true, false, false);
        add_face(&conn, first, None, Some(alice), 1, 0.0);
        add_face(&conn, first, None, Some(alice), 1, 0.0);
        add_face(&conn, first, None, Some(bob), 1, 0.0);
        add_face(&conn, second, None, Some(alice), 1, 0.0);
        add_face(&conn, third, None, Some(carol), 1, 0.0);
        let ignored = add_face(&conn, fourth, None, Some(bob), 1, 0.0);
        conn.execute("UPDATE faces SET is_ignored=1 WHERE id=?1", [ignored])
            .unwrap();
        let family = PersonGroup::create("Family").unwrap();
        PersonGroup::set_person_groups(&[alice, bob], &[family.id]).unwrap();

        let params: QueryParams = serde_json::from_value(serde_json::json!({
            "searchFileName":"", "searchFileType":0, "sortType":0, "sortOrder":0,
            "searchAllSubfolders":"", "searchFolder":"", "startDate":0, "endDate":0,
            "calendarSort":0, "make":"", "model":"", "lensMake":"", "lensModel":"",
            "locationAdmin1":"", "locationName":"", "isFavorite":false, "rating":-1,
            "tagId":0, "personId":0, "personGroupId":family.id
        }))
        .unwrap();
        let (count, _) = AFile::get_query_count_and_sum(&params).unwrap();
        assert_eq!(count, 2, "duplicate faces must not inflate the group count");
        let mut ids: Vec<i64> = AFile::get_query_files(&params, 0, 100)
            .unwrap()
            .into_iter()
            .map(|file| file.id.unwrap())
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, vec![first, second]);
        assert_eq!(AFile::get_query_file_ids(&params).unwrap(), ids);
    }

    #[test]
    fn manual_face_add_creates_or_reuses_a_named_person_and_validates_bounds() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let file = add_file(&conn, folder_id, "manual-face.jpg");
        conn.execute("UPDATE afiles SET has_faces=2 WHERE id=?1", [file])
            .unwrap();

        for (x, y, width, height, target, name) in [
            (-1.0, 0.0, 10.0, 10.0, None, Some("Alice")),
            (0.0, -1.0, 10.0, 10.0, None, Some("Alice")),
            (0.0, 0.0, 0.0, 10.0, None, Some("Alice")),
            (0.0, 0.0, 10.0, 0.0, None, Some("Alice")),
            (0.0, 0.0, 101.0, 10.0, None, Some("Alice")),
            (95.0, 0.0, 10.0, 10.0, None, Some("Alice")),
            (0.0, 0.0, f64::NAN, 10.0, None, Some("Alice")),
            (10.0, 20.0, 30.0, 40.0, None, None),
            (10.0, 20.0, 30.0, 40.0, None, Some("   ")),
            (10.0, 20.0, 30.0, 40.0, Some(999_999), None),
        ] {
            assert!(
                Face::add_manual(file, x, y, width, height, target, name).is_err(),
                "invalid bounds/person input must be rejected: {x},{y},{width},{height}"
            );
        }
        assert!(Face::add_manual(999_999, 10.0, 20.0, 30.0, 40.0, None, Some("Alice")).is_err());
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM faces", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            0
        );

        let face_id = Face::add_manual(file, 10.0, 20.0, 30.0, 40.0, None, Some("  Alice  "))
            .unwrap();
        let (bbox, embedding_null, source, ignored, name, is_named): (
            String,
            i64,
            i64,
            i64,
            String,
            i64,
        ) = conn
            .query_row(
                "SELECT f.bbox, f.embedding IS NULL, f.assignment_source, f.is_ignored,
                        p.name, p.is_named
                 FROM faces f JOIN persons p ON p.id=f.person_id WHERE f.id=?1",
                [face_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(embedding_null, 1);
        assert_eq!(source, 1);
        assert_eq!(ignored, 0);
        assert_eq!(name, "Alice");
        assert_eq!(is_named, 1);
        let bbox: serde_json::Value = serde_json::from_str(&bbox).unwrap();
        assert_eq!(bbox["x"].as_f64(), Some(10.0));
        assert_eq!(bbox["y"].as_f64(), Some(20.0));
        assert_eq!(bbox["width"].as_f64(), Some(30.0));
        assert_eq!(bbox["height"].as_f64(), Some(40.0));
        assert_eq!(
            conn.query_row(
                "SELECT cover_face_id FROM persons WHERE name='Alice'",
                [],
                |row| row.get::<_, Option<i64>>(0),
            )
            .unwrap(),
            Some(face_id)
        );
        assert_eq!(
            conn.query_row("SELECT has_faces FROM afiles WHERE id=?1", [file], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap(),
            0
        );

        let same_person_face =
            Face::add_manual(file, 50.0, 60.0, 20.0, 20.0, None, Some("alice")).unwrap();
        let alice_id: i64 = conn
            .query_row("SELECT id FROM persons WHERE name='Alice'", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT person_id FROM faces WHERE id=?1",
                [same_person_face],
                |row| row.get::<_, Option<i64>>(0),
            )
            .unwrap(),
            Some(alice_id),
            "a case-insensitive existing name reuses the named person"
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM persons WHERE LOWER(name)='alice'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
            1
        );

        let bob = add_person(&conn, Some("Bob"), true, false, false);
        let bob_face =
            Face::add_manual(file, 5.0, 5.0, 10.0, 10.0, Some(bob), Some("Ignored Name")).unwrap();
        let bob_face_person: Option<i64> = conn
            .query_row(
                "SELECT person_id FROM faces WHERE id=?1",
                [bob_face],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(bob_face_person, Some(bob));
        assert_eq!(
            conn.query_row(
                "SELECT cover_face_id FROM persons WHERE id=?1",
                [bob],
                |row| row.get::<_, Option<i64>>(0),
            )
            .unwrap(),
            Some(bob_face),
            "an existing person without a cover receives the new manual face"
        );
    }

    #[test]
    fn manual_face_enqueues_xmp_writeback_only_when_auto_save_is_on() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let file = add_file(&conn, folder_id, "manual-face-xmp.jpg");
        conn.execute("DELETE FROM axmp_write_queue", []).unwrap();
        conn.execute("UPDATE axmp_sync_control SET enabled=1", [])
            .unwrap();

        Face::add_manual(file, 10.0, 10.0, 20.0, 20.0, None, Some("Alice")).unwrap();
        let mask: i32 = conn
            .query_row(
                "SELECT mask FROM axmp_write_queue WHERE file_id=?1",
                [file],
                |row| row.get(0),
            )
            .unwrap();
        assert_ne!(
            mask & crate::metadata::schema::FACE_REGION_BIT,
            0,
            "manual face changes must use the durable XMP write queue"
        );

        conn.execute("DELETE FROM axmp_write_queue", []).unwrap();
        conn.execute("UPDATE axmp_sync_control SET enabled=0", [])
            .unwrap();
        Face::add_manual(file, 40.0, 40.0, 20.0, 20.0, None, Some("Bob")).unwrap();
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM axmp_write_queue", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap(),
            0
        );
    }

    #[test]
    fn file_face_items_report_cover_ownership_and_person_face_count() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let file = add_file(&conn, folder_id, "face-overlay-metadata.jpg");
        let alice = add_person(&conn, Some("Alice"), true, false, false);
        let bob = add_person(&conn, Some("Bob"), true, false, false);
        let alice_cover = add_face(&conn, file, None, Some(alice), 1, 0.0);
        let alice_other = add_face(&conn, file, None, Some(alice), 1, 0.0);
        let bob_face = add_face(&conn, file, None, Some(bob), 1, 0.0);
        let loose = add_face(&conn, file, None, None, 0, 0.0);
        conn.execute(
            "UPDATE persons SET cover_face_id=?1 WHERE id=?2",
            params![alice_cover, alice],
        )
        .unwrap();

        let items = Face::get_by_file(file).unwrap();
        let by_id = |id: i64| items.iter().find(|item| item.face_id == id).unwrap();
        assert!(by_id(alice_cover).is_cover);
        assert!(!by_id(alice_other).is_cover);
        assert_eq!(by_id(alice_cover).person_face_count, 2);
        assert_eq!(by_id(alice_other).person_face_count, 2);
        assert!(by_id(alice_cover).person_is_named);
        assert_eq!(by_id(alice_cover).person_name.as_deref(), Some("Alice"));
        assert_eq!(by_id(bob_face).person_face_count, 1);
        assert!(by_id(bob_face).person_is_named);
        assert!(!by_id(bob_face).is_cover);
        assert_eq!(by_id(loose).person_face_count, 0);
        assert!(!by_id(loose).is_cover);
        assert!(!by_id(loose).person_is_named);
        assert!(by_id(loose).person_id.is_none());
    }

    #[test]
    fn undo_face_action_restores_rejections_cover_and_cleans_created_person() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let file = add_file(&conn, folder_id, "face-overlay-undo.jpg");
        let alice = add_person(&conn, Some("Alice"), true, false, false);
        let bob = add_person(&conn, Some("Bob"), true, false, false);
        let alice_cover = add_face(&conn, file, None, Some(alice), 1, 0.0);
        let alice_other = add_face(&conn, file, None, Some(alice), 1, 0.0);
        let loose = add_face(&conn, file, None, None, 0, 0.0);
        conn.execute(
            "UPDATE persons SET cover_face_id=?1 WHERE id=?2",
            params![alice_cover, alice],
        )
        .unwrap();
        conn.execute("DELETE FROM face_rejections", []).unwrap();

        let remove_snapshot = Face::action_undo_snapshot(alice_cover).unwrap();
        assert_eq!(remove_snapshot.person_id, Some(alice));
        assert_eq!(remove_snapshot.cover_face_id, Some(alice_cover));
        Face::remove_from_person(vec![alice_cover], alice).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM face_rejections WHERE face_id=?1 AND person_id=?2",
                params![alice_cover, alice],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
            1
        );
        Face::undo_action(&remove_snapshot).unwrap();
        let (person, source, ignored, cover): (Option<i64>, i64, i64, Option<i64>) = conn
            .query_row(
                "SELECT f.person_id, f.assignment_source, f.is_ignored, p.cover_face_id
                 FROM faces f JOIN persons p ON p.id=f.person_id WHERE f.id=?1",
                [alice_cover],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(person, Some(alice));
        assert_eq!(source, 1);
        assert_eq!(ignored, 0);
        assert_eq!(cover, Some(alice_cover));
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM face_rejections WHERE face_id=?1 AND person_id=?2",
                params![alice_cover, alice],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
            0,
            "undo removes the rejection written by the removed-face action"
        );

        let move_snapshot = Face::action_undo_snapshot(alice_cover).unwrap();
        let new_person = Face::reassign(
            vec![alice_cover],
            None,
            Some("New Person".to_string()),
        )
        .unwrap();
        let mut move_snapshot = move_snapshot;
        move_snapshot.created_person_id = Some(new_person.id);
        assert_ne!(
            conn.query_row(
                "SELECT cover_face_id FROM persons WHERE id=?1",
                [alice],
                |row| row.get::<_, Option<i64>>(0),
            )
            .unwrap(),
            Some(alice_cover)
        );
        Face::undo_action(&move_snapshot).unwrap();
        let (person, source, ignored, cover): (Option<i64>, i64, i64, Option<i64>) = conn
            .query_row(
                "SELECT f.person_id, f.assignment_source, f.is_ignored, p.cover_face_id
                 FROM faces f JOIN persons p ON p.id=f.person_id WHERE f.id=?1",
                [alice_cover],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!((person, source, ignored), (Some(alice), 1, 0));
        assert_eq!(cover, Some(alice_cover));
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM persons WHERE id=?1",
                [new_person.id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
            0,
            "the person created by the move is deleted when undo leaves it empty"
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM face_rejections WHERE face_id=?1 AND person_id=?2",
                params![alice_cover, alice],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
            0
        );
        assert_eq!(
            conn.query_row(
                "SELECT person_id FROM faces WHERE id=?1",
                [alice_other],
                |row| row.get::<_, Option<i64>>(0),
            )
            .unwrap(),
            Some(alice)
        );

        let ignore_snapshot = Face::action_undo_snapshot(alice_cover).unwrap();
        Face::set_ignored(vec![alice_cover], true).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT person_id, is_ignored FROM faces WHERE id=?1",
                [alice_cover],
                |row| Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, i64>(1)?)),
            )
            .unwrap(),
            (None, 1)
        );
        Face::undo_action(&ignore_snapshot).unwrap();
        let (person, ignored, cover): (Option<i64>, i64, Option<i64>) = conn
            .query_row(
                "SELECT f.person_id, f.is_ignored, p.cover_face_id
                 FROM faces f JOIN persons p ON p.id=f.person_id WHERE f.id=?1",
                [alice_cover],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!((person, ignored, cover), (Some(alice), 0, Some(alice_cover)));

        let loose_snapshot = Face::action_undo_snapshot(loose).unwrap();
        Face::reassign(vec![loose], Some(bob), None).unwrap();
        Face::undo_action(&loose_snapshot).unwrap();
        let (person, source): (Option<i64>, i64) = conn
            .query_row(
                "SELECT person_id, assignment_source FROM faces WHERE id=?1",
                [loose],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((person, source), (None, 0));
    }

    #[test]
    fn undo_face_action_recreates_a_deleted_unnamed_person_and_its_groups() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let file = add_file(&conn, folder_id, "face-overlay-undo-unnamed.jpg");
        let unnamed = add_person(&conn, None, false, false, false);
        let face_id = add_face(&conn, file, None, Some(unnamed), 0, 0.0);
        conn.execute(
            "UPDATE persons SET cover_face_id=?1 WHERE id=?2",
            params![face_id, unnamed],
        )
        .unwrap();
        let family = PersonGroup::create("Family").unwrap();
        PersonGroup::set_person_groups(&[unnamed], &[family.id]).unwrap();

        let snapshot = Face::action_undo_snapshot(face_id).unwrap();
        Face::remove_from_person(vec![face_id], unnamed).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM persons WHERE id=?1",
                [unnamed],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
            0,
            "an unnamed person is deleted immediately after losing its last face"
        );
        Face::undo_action(&snapshot).unwrap();
        let (name, is_named, cover): (Option<String>, i64, Option<i64>) = conn
            .query_row(
                "SELECT name, is_named, cover_face_id FROM persons WHERE id=?1",
                [unnamed],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(name, None);
        assert_eq!(is_named, 0);
        assert_eq!(cover, Some(face_id));
        let (person, ignored): (Option<i64>, i64) = conn
            .query_row(
                "SELECT person_id, is_ignored FROM faces WHERE id=?1",
                [face_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((person, ignored), (Some(unnamed), 0));
        assert_eq!(
            PersonGroup::memberships(&[unnamed]).unwrap()[0].group_ids,
            vec![family.id]
        );
    }

    #[test]
    fn reconcile_existing_faces_removes_missing_and_modified_files_and_repairs_persons() {
        let (_catalog, folder_id, folder_path) = fixture();
        let conn = open_conn().unwrap();

        let kept_path = folder_path.join("kept.jpg");
        let mtime_only_path = folder_path.join("mtime-only.jpg");
        let removed_path = folder_path.join("removed.jpg");
        let replaced_path = folder_path.join("replaced.jpg");
        std::fs::write(&kept_path, b"kept-image-bytes").unwrap();
        std::fs::write(&mtime_only_path, b"copied-same-size").unwrap();
        std::fs::write(&removed_path, b"removed-image-bytes").unwrap();
        std::fs::write(&replaced_path, b"old-bytes").unwrap();

        let sync_stat = |file_id: i64, path: &std::path::Path| {
            let meta = std::fs::metadata(path).unwrap();
            let mtime = t_utils::systemtime_to_timestamp(meta.modified().ok());
            conn.execute(
                "UPDATE afiles SET size = ?1, modified_at = ?2 WHERE id = ?3",
                params![meta.len() as i64, mtime, file_id],
            )
            .unwrap();
        };

        let kept_file = add_file(&conn, folder_id, "kept.jpg");
        let mtime_only_file = add_file(&conn, folder_id, "mtime-only.jpg");
        let removed_file = add_file(&conn, folder_id, "removed.jpg");
        let replaced_file = add_file(&conn, folder_id, "replaced.jpg");
        sync_stat(kept_file, &kept_path);
        sync_stat(mtime_only_file, &mtime_only_path);
        sync_stat(removed_file, &removed_path);
        sync_stat(replaced_file, &replaced_path);
        // Simulate timestamp drift from copying to another drive/NAS (same byte size).
        conn.execute("UPDATE afiles SET modified_at = 1 WHERE id = ?1", [mtime_only_file])
            .unwrap();

        let emb_a = vec![1.0f32, 0.0, 0.0, 0.0];
        let emb_b = vec![0.0f32, 1.0, 0.0, 0.0];
        let emb_c = vec![0.0f32, 0.0, 1.0, 0.0];

        let alice = add_person(&conn, Some("Alice"), true, false, false);
        let auto_cluster = add_person(&conn, None, false, false, false);
        let gone = add_person(&conn, Some("Gone"), true, false, false);
        let unnamed = add_person(&conn, None, false, false, false);

        let alice_kept = add_face(&conn, kept_file, Some(&emb_a), Some(alice), 1, 0.8);
        let alice_removed = add_face(&conn, removed_file, Some(&emb_a), Some(alice), 1, 0.9);
        // Auto-clustered person with cover_face_id = NULL but stale thumbnail cached.
        let auto_kept = add_face(&conn, mtime_only_file, Some(&emb_a), Some(auto_cluster), 0, 0.7);
        let _auto_removed = add_face(&conn, removed_file, Some(&emb_a), Some(auto_cluster), 0, 0.95);
        let gone_face = add_face(&conn, removed_file, Some(&emb_b), Some(gone), 1, 0.9);
        let _unnamed_face = add_face(&conn, replaced_file, Some(&emb_c), Some(unnamed), 0, 0.9);
        // Out-of-bounds bbox on kept_file should be pruned by SQL validation.
        conn.execute(
            "INSERT INTO faces (file_id, bbox, embedding, person_id, created_at, assignment_source, is_ignored, embedding_version, quality_score)
             VALUES (?1, ?2, NULL, NULL, 0, 0, 0, 1, 0.0)",
            params![kept_file, r#"{"x":500.0,"y":500.0,"width":20.0,"height":20.0,"confidence":0.9}"#],
        )
        .unwrap();

        conn.execute(
            "UPDATE persons SET cover_face_id = ?1, thumbnail = X'FFD8FFD9', centroid = ?2, centroid_count = 2 WHERE id = ?3",
            params![alice_removed, face_embedding_bytes(&emb_a), alice],
        )
        .unwrap();
        conn.execute(
            "UPDATE persons SET cover_face_id = NULL, thumbnail = X'FFD8FFD9', centroid = ?1, centroid_count = 2 WHERE id = ?2",
            params![face_embedding_bytes(&emb_a), auto_cluster],
        )
        .unwrap();
        conn.execute(
            "UPDATE persons SET cover_face_id = ?1, thumbnail = X'FFD8FFD9', centroid = ?2, centroid_count = 1 WHERE id = ?3",
            params![gone_face, face_embedding_bytes(&emb_b), gone],
        )
        .unwrap();

        // Simulate files deleted/replaced after an album relink or external edit.
        std::fs::remove_file(&removed_path).unwrap();
        std::fs::write(&replaced_path, b"brand-new-larger-image-content").unwrap();

        // Cancellation before starting leaves everything untouched.
        assert!(!Face::reconcile_existing_faces_cancellable(|| true).unwrap());
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM faces WHERE file_id = ?1", [removed_file], |r| r.get::<_, i64>(0)).unwrap(),
            3
        );

        assert!(Face::reconcile_existing_faces().unwrap());

        let has_faces = |id: i64| -> i64 {
            conn.query_row("SELECT has_faces FROM afiles WHERE id = ?1", [id], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(has_faces(kept_file), 1);
        assert_eq!(has_faces(mtime_only_file), 1, "mtime-only drift must not wipe faces");
        assert_eq!(
            has_faces(removed_file),
            2,
            "missing file in an accessible album must not stay unprocessed"
        );
        assert_eq!(
            has_faces(replaced_file),
            0,
            "replaced file on disk must be reset for re-indexing"
        );

        let face_count = |id: i64| -> i64 {
            conn.query_row("SELECT COUNT(*) FROM faces WHERE file_id = ?1", [id], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(face_count(kept_file), 1, "out-of-bounds bbox must be removed");
        assert_eq!(face_count(mtime_only_file), 1);
        assert_eq!(face_count(removed_file), 0);
        assert_eq!(face_count(replaced_file), 0);

        // Alice survives with reselected cover and updated centroid count.
        let (alice_cover, alice_cc): (Option<i64>, i64) = conn
            .query_row(
                "SELECT cover_face_id, centroid_count FROM persons WHERE id = ?1",
                [alice],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((alice_cover, alice_cc), (Some(alice_kept), 1));

        // Auto-clustered person with previously NULL cover_face_id gets cover backfilled and stale thumb cleared.
        let (auto_cover, auto_thumb, auto_cc): (Option<i64>, Option<Vec<u8>>, i64) = conn
            .query_row(
                "SELECT cover_face_id, thumbnail, centroid_count FROM persons WHERE id = ?1",
                [auto_cluster],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((auto_cover, auto_thumb, auto_cc), (Some(auto_kept), None, 1));

        // Named person with 0 remaining faces has cover, thumbnail, and centroid cleared,
        // and no longer appears in Person::get_all.
        let (gone_cover, gone_thumb, gone_centroid, gone_cc): (
            Option<i64>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            i64,
        ) = conn
            .query_row(
                "SELECT cover_face_id, thumbnail, centroid, centroid_count FROM persons WHERE id = ?1",
                [gone],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((gone_cover, gone_thumb, gone_centroid, gone_cc), (None, None, None, 0));

        // Unnamed person with 0 remaining faces is deleted.
        let unnamed_exists: i64 = conn
            .query_row("SELECT COUNT(*) FROM persons WHERE id = ?1", [unnamed], |r| r.get(0))
            .unwrap();
        assert_eq!(unnamed_exists, 0);

        let all_persons = Person::get_all(0).unwrap();
        assert_eq!(all_persons.len(), 2);
        assert!(all_persons.iter().any(|p| p.id == alice));
        assert!(all_persons.iter().any(|p| p.id == auto_cluster));
    }

    #[test]
    fn reconcile_existing_faces_preserves_faces_for_offline_album() {
        let catalog = Catalog::new();
        let (album, folder) = catalog.album("offline", false);
        let folder_id = folder.id.unwrap();
        let conn = open_conn().unwrap();
        let file = add_file(&conn, folder_id, "missing-because-offline.jpg");
        let person = add_person(&conn, Some("OfflinePerson"), true, false, false);
        let face_id = add_face(&conn, file, None, Some(person), 1, 0.9);
        conn.execute(
            "UPDATE persons SET cover_face_id = ?1 WHERE id = ?2",
            params![face_id, person],
        )
        .unwrap();

        // Take the album root offline.
        std::fs::remove_dir_all(&album.path).unwrap();

        assert!(!Face::reconcile_existing_faces().unwrap());
        let still_there: i64 = conn
            .query_row("SELECT COUNT(*) FROM faces WHERE id = ?1", [face_id], |r| r.get(0))
            .unwrap();
        assert_eq!(still_there, 1);
    }

    #[test]
    fn delete_unseen_in_album_reconciles_person_cover_centroid_and_thumbnail() {
        let catalog = Catalog::new();
        let (album, folder) = catalog.album("relink-sweep", false);
        let album_id = album.id.unwrap();
        let folder_id = folder.id.unwrap();
        let conn = open_conn().unwrap();

        let kept_file = add_file(&conn, folder_id, "kept.jpg");
        let stale_file = add_file(&conn, folder_id, "stale.jpg");
        conn.execute("UPDATE afiles SET last_scan_time = 200 WHERE id = ?1", [kept_file])
            .unwrap();
        conn.execute("UPDATE afiles SET last_scan_time = 100 WHERE id = ?1", [stale_file])
            .unwrap();

        let emb = vec![1.0f32, 0.0, 0.0, 0.0];
        let person = add_person(&conn, Some("Bob"), true, false, false);
        let kept_face = add_face(&conn, kept_file, Some(&emb), Some(person), 1, 0.7);
        let stale_face = add_face(&conn, stale_file, Some(&emb), Some(person), 1, 0.95);
        conn.execute(
            "UPDATE persons SET cover_face_id = ?1, thumbnail = X'FFD8FFD9', centroid = ?2, centroid_count = 2 WHERE id = ?3",
            params![stale_face, face_embedding_bytes(&emb), person],
        )
        .unwrap();

        let deleted = AFile::delete_unseen_in_album(album_id, 200).unwrap();
        assert_eq!(deleted, 1);

        let (cover, thumb, cc): (Option<i64>, Option<Vec<u8>>, i64) = conn
            .query_row(
                "SELECT cover_face_id, thumbnail, centroid_count FROM persons WHERE id = ?1",
                [person],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(cover, Some(kept_face));
        assert_eq!(thumb, None);
        assert_eq!(cc, 1);
    }

    #[test]
    fn face_stats_and_unprocessed_queue_exclude_zero_or_null_dimensions() {
        let (_catalog, folder_id, _folder_path) = fixture();
        let conn = open_conn().unwrap();

        let valid_unprocessed = add_file(&conn, folder_id, "valid-unprocessed.jpg");
        let valid_scanned = add_file(&conn, folder_id, "valid-scanned.jpg");
        let zero_dim = add_file(&conn, folder_id, "zero-dim.afdesign");
        let null_dim = add_file(&conn, folder_id, "null-dim.jpg");
        conn.execute(
            "UPDATE afiles SET has_faces = 0 WHERE id IN (?1, ?2, ?3)",
            params![valid_unprocessed, zero_dim, null_dim],
        )
        .unwrap();
        conn.execute("UPDATE afiles SET has_faces = 2 WHERE id = ?1", [valid_scanned])
            .unwrap();
        conn.execute("UPDATE afiles SET width = 0, height = 0 WHERE id = ?1", [zero_dim])
            .unwrap();
        conn.execute("UPDATE afiles SET width = NULL, height = NULL WHERE id = ?1", [null_dim])
            .unwrap();

        let (total, processed, unprocessed, _faces) = Face::get_stats_full().unwrap();
        let queue = Face::get_unprocessed_image_files().unwrap();
        assert_eq!((total, processed, unprocessed), (2, 1, 1));
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].file_id, valid_unprocessed);
    }

    #[test]
    fn inspect_album_file_rechecks_album_root_on_mid_run_disconnect() {
        let catalog = Catalog::new();
        let (album, folder) = catalog.album("mid-run-offline", false);
        let album_id = album.id.unwrap();
        let folder_path = std::path::PathBuf::from(&folder.path);

        let present_path = folder_path.join("present.jpg");
        let missing_path = folder_path.join("missing.jpg");
        let dir_path = folder_path.join("not-a-file");
        std::fs::write(&present_path, b"bytes").unwrap();
        std::fs::create_dir_all(&dir_path).unwrap();

        let mut cache: HashMap<i64, bool> = HashMap::new();
        assert!(matches!(
            inspect_album_file(&mut cache, album_id, &album.path, &present_path.to_string_lossy()),
            AlbumFilePresence::Present(_)
        ));
        assert_eq!(cache.get(&album_id), Some(&true));

        assert!(matches!(
            inspect_album_file(&mut cache, album_id, &album.path, &missing_path.to_string_lossy()),
            AlbumFilePresence::MissingInAccessibleAlbum
        ));
        assert!(matches!(
            inspect_album_file(&mut cache, album_id, &album.path, &dir_path.to_string_lossy()),
            AlbumFilePresence::MissingInAccessibleAlbum
        ));

        // Simulate drive/NAS disconnect mid-run while cache still says true.
        std::fs::remove_dir_all(&album.path).unwrap();
        assert!(matches!(
            inspect_album_file(&mut cache, album_id, &album.path, &present_path.to_string_lossy()),
            AlbumFilePresence::AlbumOffline
        ));
        assert_eq!(
            cache.get(&album_id),
            Some(&false),
            "mid-run disconnect must flip cached accessibility to false"
        );
    }

    #[test]
    fn pending_embedding_rows_join_thumbnails_and_read_cache_without_base64() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let album_id: i64 = conn
            .query_row("SELECT album_id FROM afolders WHERE id = ?1", [folder_id], |r| r.get(0))
            .unwrap();
        let library_id = AThumb::get_current_library_id();

        let img_with_cache = add_file(&conn, folder_id, "cached.jpg");
        let img_no_thumb = add_file(&conn, folder_id, "unthumbnailed.jpg");
        let raw_with_blob = add_file(&conn, folder_id, "blob.nef");
        let cloud_file = add_file(&conn, folder_id, "cloud.jpg");
        let done_file = add_file(&conn, folder_id, "done.jpg");
        let raw_no_thumb = add_file(&conn, folder_id, "missing_thumb.nef");
        let raw_err_thumb = add_file(&conn, folder_id, "error_thumb.nef");

        conn.execute(
            "UPDATE afiles SET file_type = 3 WHERE id IN (?1, ?2, ?3)",
            params![raw_with_blob, raw_no_thumb, raw_err_thumb],
        )
        .unwrap();
        conn.execute("UPDATE afiles SET cloud_only = 1 WHERE id = ?1", [cloud_file]).unwrap();
        conn.execute("UPDATE afiles SET embeds = X'0000803F' WHERE id = ?1", [done_file]).unwrap();

        let cache_bytes = b"\xff\xd8\xff\xe0cached-jpg\xff\xd9".to_vec();
        let thumb_key = format!("test-embed-cache-{}", img_with_cache);
        AThumb::write_thumb_cache_bytes(&library_id, album_id, &thumb_key, &cache_bytes).unwrap();
        conn.execute(
            "INSERT INTO athumbs (file_id, error_code, thumb_data, thumb_key) VALUES (?1, 0, NULL, ?2)",
            params![img_with_cache, thumb_key],
        )
        .unwrap();

        let blob_bytes = b"\xff\xd8\xff\xe0blob-jpg\xff\xd9".to_vec();
        conn.execute(
            "INSERT INTO athumbs (file_id, error_code, thumb_data, thumb_key) VALUES (?1, 0, ?2, NULL)",
            params![raw_with_blob, blob_bytes],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO athumbs (file_id, error_code, thumb_data, thumb_key) VALUES (?1, 1, NULL, NULL)",
            params![raw_err_thumb],
        )
        .unwrap();

        // RAWs without a valid thumbnail are excluded so sweeps don't waste work or inflate totals.
        assert_eq!(AFile::count_pending_embeddings().unwrap(), 3);
        let rows = AFile::fetch_pending_embedding_rows(0, 256).unwrap();
        let ids: Vec<i64> = rows.iter().map(|r| r.file_id).collect();
        assert_eq!(ids, vec![img_with_cache, img_no_thumb, raw_with_blob]);
        assert!(rows[1].folder_path.is_some());

        assert_eq!(
            AThumb::read_cached_thumb_bytes_for_embedding(&library_id, &rows[0]).as_deref(),
            Some(cache_bytes.as_slice())
        );
        assert!(AThumb::read_cached_thumb_bytes_for_embedding(&library_id, &rows[1]).is_none());
        assert_eq!(
            AThumb::read_cached_thumb_bytes_for_embedding(&library_id, &rows[2]).as_deref(),
            Some(blob_bytes.as_slice())
        );
    }

    #[test]
    fn query_page_cache_serves_deep_offsets_and_invalidates_on_catalog_writes_only() {
        let (_catalog, folder_id, _path) = fixture();
        let conn = open_conn().unwrap();
        let mut ids = Vec::new();
        for i in 0..10 {
            let id = add_file(&conn, folder_id, &format!("photo_{i:02}.jpg"));
            conn.execute(
                "UPDATE afiles SET taken_date = ?1 WHERE id = ?2",
                params![1_700_000_000i64 + i * 100, id],
            )
            .unwrap();
            ids.push(id);
        }

        let mut params = QueryParams {
            browser_filters: BrowserFilters::default(),
            search_file_name: String::new(),
            search_file_type: 0,
            sort_type: 0,
            sort_order: 1, // DESC
            random_seed: 0,
            search_all_subfolders: String::new(),
            search_folder: String::new(),
            start_date: 0,
            end_date: 0,
            added_since: 0,
            calendar_sort: 0,
            folder_sort: 0,
            category_sort: 0,
            make: String::new(),
            model: String::new(),
            lens_make: String::new(),
            lens_model: String::new(),
            location_cc: None,
            location_depth: 0,
            location_admin1: String::new(),
            location_name: String::new(),
            is_favorite: false,
            rating: -1,
            culling_flag: -1,
            tag_id: 0,
            tag_filter: None,
            person_id: 0,
            person_group_id: 0,
            gps_min_lat: None,
            gps_max_lat: None,
            gps_min_lon: None,
            gps_max_lon: None,
            group_by: 0,
        };

        // Deep offset populates cache and preserves exact DESC ordering.
        let page = AFile::get_query_files(&params, 3, 4).unwrap();
        let got: Vec<i64> = page.iter().filter_map(|f| f.id).collect();
        let expected: Vec<i64> = ids.iter().rev().skip(3).take(4).copied().collect();
        assert_eq!(got, expected);

        // Background embedding update MUST NOT invalidate the query cache generation.
        let db_path = current_cache_db_path().unwrap();
        let db_gen = catalog_write_gen_for_path(&db_path);
        let gen_before = db_gen.load(Ordering::Acquire);
        AFile::update_embedding(ids[0], vec![0.25, 0.5, 0.75]).unwrap();
        assert_eq!(
            db_gen.load(Ordering::Acquire),
            gen_before,
            "embedding writes must not bust the scroll query cache"
        );

        // Grouped query slices accurately across groups.
        params.group_by = GROUP_BY_RATING;
        conn.execute("UPDATE afiles SET rating = 5 WHERE id IN (?1, ?2)", params![ids[8], ids[9]])
            .unwrap();
        let grouped = AFile::get_grouped_query_rows(&params, 0, 20).unwrap();
        assert_eq!(grouped.total_item_count, 10);
        assert_eq!(grouped.groups.len(), 2);
        assert_eq!(grouped.total_row_count, 12);
        // Slice starting mid-way into second group.
        let grouped_mid = AFile::get_grouped_query_rows(&params, 4, 5).unwrap();
        assert_eq!(grouped_mid.rows.len(), 5);

        // Catalog insert MUST increment generation and immediately reflect in results.
        let gen_before_insert = db_gen.load(Ordering::Acquire);
        let newest = add_file(&conn, folder_id, "photo_newest.jpg");
        conn.execute(
            "UPDATE afiles SET taken_date = ?1 WHERE id = ?2",
            params![1_700_009_999i64, newest],
        )
        .unwrap();
        assert!(db_gen.load(Ordering::Acquire) > gen_before_insert);
        params.group_by = 0;
        let first_after = AFile::get_query_files(&params, 0, 2).unwrap();
        assert_eq!(first_after[0].id, Some(newest));
    }

    #[test]
    fn resolve_fetched_thumb_fast_path_returns_cached_bytes_without_disk_stat() {
        let cached_thumb = AThumb {
            id: Some(1),
            file_id: 42,
            error_code: 0,
            thumb_data: Some(vec![0xFF, 0xD8, 0xFF, 0xD9]),
            thumb_data_base64: None,
            thumb_key: Some("k".into()),
            thumb_mtime: Some(123),
            thumb_size: Some(512),
            updated_at: Some(123),
            edit_version_id: None,
        };
        // Non-existent path would fail fs::metadata; fast path returns cached bytes immediately.
        let resolved = AThumb::resolve_fetched_thumb_if_available(
            cached_thumb,
            "/definitely/nonexistent/smb/photo.nef",
            false,
            true,
        )
        .unwrap();
        assert!(resolved.is_some());
    }

    #[test]
    fn raw_jpeg_paired_companions_excluded_from_search_and_fast_skip() {
        let catalog = Catalog::new();
        let (album, folder) = catalog.album("raw_pair_bg", false);
        let album_id = album.id.unwrap();
        let folder_id = folder.id.unwrap();

        let conn = open_conn().unwrap();
        conn.execute(
            "UPDATE afolders SET modified_at = 1000, inode = 999 WHERE id = ?1",
            params![folder_id],
        )
        .unwrap();

        let raw_id = add_file(&conn, folder_id, "IMG_0001.CR3");
        let comp_jpg_id = add_file(&conn, folder_id, "IMG_0001.JPG");
        let standalone_jpg_id = add_file(&conn, folder_id, "IMG_0002.JPG");
        let unthumb_heic_id = add_file(&conn, folder_id, "IMG_0003.HEIC");
        let unthumb_psd_id = add_file(&conn, folder_id, "IMG_0004.PSD");

        conn.execute(
            "UPDATE afiles SET file_type = 3, inode = 1, metadata_pending = 0 WHERE id = ?1",
            params![raw_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE afiles SET file_type = 1, inode = 2, metadata_pending = 0, embeds = X'01020304' WHERE id = ?1",
            params![comp_jpg_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE afiles SET file_type = 1, inode = 3, metadata_pending = 0 WHERE id = ?1",
            params![standalone_jpg_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE afiles SET file_type = 1, inode = 4, metadata_pending = 0 WHERE id = ?1",
            params![unthumb_heic_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE afiles SET file_type = 1, inode = 5, metadata_pending = 0 WHERE id = ?1",
            params![unthumb_psd_id],
        )
        .unwrap();

        // Give RAW and standalone JPG thumbnails; leave companion JPG, HEIC, and PSD without thumbnails.
        for &fid in &[raw_id, standalone_jpg_id] {
            conn.execute(
                "INSERT INTO athumbs (file_id, error_code, thumb_size) VALUES (?1, 0, 512)",
                params![fid],
            )
            .unwrap();
        }

        // Before pairing: RAW (has thumb) and standalone JPG are pending; unthumbnailed HEIC/PSD wait for thumbs.
        assert_eq!(AFile::count_pending_embeddings().unwrap(), 2);
        let pending_before: Vec<i64> = AFile::fetch_pending_embedding_rows(0, 64)
            .unwrap()
            .into_iter()
            .map(|r| r.file_id)
            .collect();
        assert_eq!(pending_before, vec![raw_id, standalone_jpg_id]);

        // Pair RAW+JPEG: companion becomes hidden AND transfers its CLIP embedding onto the RAW.
        assert_eq!(AFile::pair_raw_jpeg_in_folder(folder_id).unwrap(), 1);
        assert!(AFile::is_paired_companion(comp_jpg_id).unwrap());
        assert!(!AFile::is_paired_companion(raw_id).unwrap());
        let paired_set = AFile::paired_companion_ids_in_folders(&conn, &[folder_id]).unwrap();
        assert_eq!(paired_set.len(), 1);
        assert!(paired_set.contains(&comp_jpg_id));

        // Only standalone JPG remains pending (RAW inherited companion's embedding).
        assert_eq!(AFile::count_pending_embeddings().unwrap(), 1);
        let pending_after: Vec<i64> = AFile::fetch_pending_embedding_rows(0, 64)
            .unwrap()
            .into_iter()
            .map(|r| r.file_id)
            .collect();
        assert_eq!(pending_after, vec![standalone_jpg_id]);

        // Once non-companion files have thumbnails & embeddings, folder is clean for fast-skip
        // even though the paired companion JPEG has no standalone thumbnail row.
        for &fid in &[standalone_jpg_id, unthumb_heic_id, unthumb_psd_id] {
            conn.execute(
                "UPDATE afiles SET embeds = X'05060708' WHERE id = ?1",
                params![fid],
            )
            .unwrap();
        }
        for &fid in &[unthumb_heic_id, unthumb_psd_id] {
            conn.execute(
                "INSERT INTO athumbs (file_id, error_code, thumb_size) VALUES (?1, 0, 512)",
                params![fid],
            )
            .unwrap();
        }
        let fast_skip = FolderFastSkipInfo::fetch_for_album(&conn, album_id, 512, 0, true).unwrap();
        let info = fast_skip.get(&folder.path).unwrap();
        assert!(info.is_clean);
        assert_eq!(info.file_count, 4);
        assert_eq!(info.raw_count, 1);
        assert_eq!(info.image_count, 3);
        assert_eq!(info.embedded_count, 4);

        // Clearing pairing restores the companion JPEG to visible counts.
        AFile::reconcile_raw_jpeg_pairs(false).unwrap();
        assert!(!AFile::is_paired_companion(comp_jpg_id).unwrap());
        let fast_skip_unpaired = FolderFastSkipInfo::fetch_for_album(&conn, album_id, 512, 0, true).unwrap();
        let info_unpaired = fast_skip_unpaired.get(&folder.path).unwrap();
        assert_eq!(info_unpaired.file_count, 5);
        assert!(!info_unpaired.is_clean);
    }

    #[test]
    fn migrate_path_by_inode_preserves_album_when_trailing_slash_root_shares_inode() {
        let dir = std::env::temp_dir().join(format!("lap-inode-slash-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("catalog.db");
        let db_str = db_path.to_str().unwrap().to_string();
        let root = dir.join("Pictures").to_str().unwrap().to_string();
        let child = dir.join("Pictures").join("Camera").to_str().unwrap().to_string();
        let root_with_sep = format!("{root}{}", std::path::MAIN_SEPARATOR);
        let inode: i64 = 4_611_686_018_427_394_645;

        let mut conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE albums(id INTEGER PRIMARY KEY, path TEXT UNIQUE);
             CREATE TABLE afolders(id INTEGER PRIMARY KEY, album_id INTEGER REFERENCES albums(id) ON DELETE CASCADE, path TEXT, name TEXT, inode INTEGER);
             CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER REFERENCES afolders(id) ON DELETE CASCADE, name TEXT, size INTEGER);",
        )
        .unwrap();
        conn.execute("INSERT INTO albums(id, path) VALUES (1, ?1)", [&root])
            .unwrap();
        conn.execute(
            "INSERT INTO afolders(id, album_id, path, name, inode) VALUES (10, 1, ?1, '', ?2)",
            params![&root, inode],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO afolders(id, album_id, path, name, inode) VALUES (11, 1, ?1, 'Camera', ?2)",
            params![&child, inode + 1],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO afolders(id, album_id, path, name, inode) VALUES (13, 1, ?1, '', ?2)",
            params![&root_with_sep, inode],
        )
        .unwrap();
        conn.execute_batch(
            "INSERT INTO afiles(id, folder_id, name, size) VALUES
                (100, 10, 'root.jpg', 100),
                (101, 11, 'a.jpg', 200),
                (102, 11, 'b.jpg', 300);",
        )
        .unwrap();

        TEST_DB_PATH.with(|path| path.replace(Some(db_str.clone())));
        struct Guard;
        impl Drop for Guard {
            fn drop(&mut self) {
                TEST_DB_PATH.with(|path| path.replace(None));
            }
        }
        let _guard = Guard;

        // Scanning the root directory must NOT treat the trailing-slash alias
        // as a move that deletes the album subtree via ON DELETE CASCADE.
        assert!(AFolder::migrate_path_by_inode(1, &root, Some(inode))
            .unwrap()
            .is_none());
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM afiles", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM afolders", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );

        // Even calling apply_path_migrations directly with a trailing-slash alias
        // must be a safe no-op rather than wiping child folders.
        AFolder::apply_path_migrations(&mut conn, 1, vec![(root_with_sep, root.clone())]).unwrap();
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM afiles", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod folder_switch_performance_tests {
    use super::*;

    #[test]
    fn leaving_a_view_drops_only_its_queued_thumbnails() {
        let base = 1_000_000;
        let ids = [-9001, -9002, -9003];
        AThumb::set_current_thumb_view(base);
        assert!(AThumb::try_begin_background_task(ids[0], 512, Some(base)));
        assert!(AThumb::try_begin_background_task(ids[1], 512, Some(base)));
        assert!(AThumb::try_begin_background_task(ids[2], 512, None));
        assert!(!AThumb::drop_stale_background_task(ids[0], 512));

        AThumb::set_current_thumb_view(base + 1);
        assert!(!AThumb::try_begin_background_task(ids[1], 512, Some(base + 1)));
        assert!(AThumb::drop_stale_background_task(ids[0], 512));
        assert!(!AThumb::drop_stale_background_task(ids[1], 512));
        assert!(!AThumb::drop_stale_background_task(ids[2], 512));
        assert!(AThumb::try_begin_background_task(ids[0], 512, Some(base + 1)));
        for id in ids {
            AThumb::finish_background_task(id, 512);
        }
    }

    #[test]
    fn reselecting_a_known_folder_does_not_wait_for_a_writer() {
        let fixture = scan_test_support::Catalog::new();
        let (album, _) = fixture.album("photos", false);
        let path = fixture.0.join("photos").to_string_lossy().into_owned();
        AFolder::add_to_db(album.id.unwrap(), &path).unwrap();
        let writer = open_conn().unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let started = std::time::Instant::now();
        AFolder::add_to_db(album.id.unwrap(), &path).unwrap();
        assert!(started.elapsed() < Duration::from_secs(1));
        writer.execute_batch("ROLLBACK").unwrap();
    }
}
