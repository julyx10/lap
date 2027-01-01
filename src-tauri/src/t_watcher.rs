use crate::t_config;
use crate::t_log;
use crate::t_sqlite::{AFolder, Album};
use crate::t_utils;
use notify::event::ModifyKind;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tauri::Emitter;

const DEBOUNCE_QUIET_WINDOW: Duration = Duration::from_millis(1200);
const DEBOUNCE_MAX_WAIT: Duration = Duration::from_millis(4000);
const SUPPRESS_TTL: Duration = Duration::from_secs(3);
const FULL_SYNC_DIR_THRESHOLD: usize = 24;

#[derive(Clone, Debug)]
struct WatchedAlbum {
    album_id: i64,
    root_path: PathBuf,
    normalized_root: String,
}

#[derive(Default)]
struct PendingBatch {
    library_id: String,
    dirty_dirs: HashMap<i64, HashSet<PathBuf>>,
    rescan_needed: bool,
    first_event_at: Option<Instant>,
    last_event_at: Option<Instant>,
}

struct WatcherRuntime {
    watcher: Option<RecommendedWatcher>,
    app_handle: Option<tauri::AppHandle>,
    library_id: String,
    watched_albums: Vec<WatchedAlbum>,
    group_raw_jpeg_pairs: bool,
}

impl Default for WatcherRuntime {
    fn default() -> Self {
        Self {
            watcher: None,
            app_handle: None,
            library_id: String::new(),
            watched_albums: Vec::new(),
            group_raw_jpeg_pairs: true,
        }
    }
}

static WATCHER_RUNTIME: LazyLock<Mutex<WatcherRuntime>> =
    LazyLock::new(|| Mutex::new(WatcherRuntime::default()));
static PENDING_BATCH: LazyLock<(Mutex<PendingBatch>, Condvar)> =
    LazyLock::new(|| (Mutex::new(PendingBatch::default()), Condvar::new()));
static SUPPRESSED_PATHS: LazyLock<Mutex<HashMap<String, Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static WATCHER_ENABLED: AtomicBool = AtomicBool::new(true);
static WATCHER_GENERATION: AtomicU64 = AtomicU64::new(0);
static DEBOUNCER_STARTED: AtomicBool = AtomicBool::new(false);

fn normalize_path_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim_end_matches(['\\', '/']);
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        trimmed.replace('/', "\\").to_lowercase()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        trimmed.to_string()
    }
}

fn path_sep_char() -> char {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        '\\'
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        '/'
    }
}

fn is_relevant_event_kind(kind: &EventKind) -> bool {
    match kind {
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Any | EventKind::Other => true,
        EventKind::Modify(
            ModifyKind::Data(_) | ModifyKind::Name(_) | ModifyKind::Any | ModifyKind::Other,
        ) => true,
        EventKind::Access(_) | EventKind::Modify(_) => false,
    }
}

fn is_ignored_path(path: &Path) -> bool {
    for component in path.components() {
        if let Component::Normal(os_name) = component {
            let name = os_name.to_string_lossy();
            if name.starts_with('.') {
                return true;
            }
        }
    }
    let Some(file_name) = path.file_name().map(|n| n.to_string_lossy()) else {
        return false;
    };
    let lower = file_name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "thumbs.db" | "desktop.ini" | "ehthumbs.db" | "icon\r"
    ) {
        return true;
    }
    if lower.starts_with("~$") || lower.starts_with(".lap-") {
        return true;
    }
    matches!(
        Path::new(&lower).extension().and_then(|e| e.to_str()),
        Some("tmp" | "temp" | "part" | "crdownload" | "swp" | "swo" | "bak" | "download")
    )
}

fn find_owning_album(albums: &[WatchedAlbum], path: &Path) -> Option<i64> {
    let norm = normalize_path_key(path);
    let sep = path_sep_char();
    let mut best: Option<(usize, i64)> = None;
    for album in albums {
        let root = album.normalized_root.as_str();
        if root.is_empty() {
            continue;
        }
        let matches = norm == root
            || (norm.len() > root.len()
                && norm.starts_with(root)
                && norm.as_bytes()[root.len()] == sep as u8);
        if matches {
            if best.is_none_or(|(best_len, _)| root.len() > best_len) {
                best = Some((root.len(), album.album_id));
            }
        }
    }
    best.map(|(_, id)| id)
}

fn is_path_suppressed(path: &Path, now: Instant) -> bool {
    let key = normalize_path_key(path);
    let Ok(mut map) = SUPPRESSED_PATHS.lock() else {
        return false;
    };
    if map.len() > 256 {
        map.retain(|_, expiry| *expiry > now);
    }
    if let Some(expiry) = map.get(&key) {
        if *expiry > now {
            return true;
        }
        map.remove(&key);
    }
    false
}

/// Temporarily suppresses filesystem watcher events for a path being written by Lap itself
/// (such as XMP sidecars, moves, copies, or renames).
pub fn suppress_path(path: &Path) {
    let expiry = Instant::now() + SUPPRESS_TTL;
    let key = normalize_path_key(path);
    if let Ok(mut map) = SUPPRESSED_PATHS.lock() {
        map.insert(key, expiry);
        if let Some(parent) = path.parent() {
            let parent_key = normalize_path_key(parent);
            map.entry(parent_key).or_insert(expiry);
        }
    }
}

pub fn set_watch_albums_enabled(enabled: bool) {
    WATCHER_ENABLED.store(enabled, Ordering::Release);
}

pub fn set_group_raw_jpeg_pairs(enabled: bool) {
    if let Ok(mut rt) = WATCHER_RUNTIME.lock() {
        rt.group_raw_jpeg_pairs = enabled;
    }
}

pub fn stop_watches() {
    WATCHER_GENERATION.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut rt) = WATCHER_RUNTIME.lock() {
        rt.watcher = None;
        rt.watched_albums.clear();
    }
    let (lock, cvar) = &*PENDING_BATCH;
    if let Ok(mut pending) = lock.lock() {
        pending.dirty_dirs.clear();
        pending.rescan_needed = false;
        pending.first_event_at = None;
        pending.last_event_at = None;
        cvar.notify_all();
    }
}

fn ensure_debouncer_thread() {
    if DEBOUNCER_STARTED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    std::thread::Builder::new()
        .name("lap-fs-watcher-debounce".to_string())
        .spawn(debouncer_loop)
        .ok();
}

fn handle_raw_notify_event(event: notify::Result<Event>) {
    if !WATCHER_ENABLED.load(Ordering::Acquire) {
        return;
    }
    let event = match event {
        Ok(ev) => ev,
        Err(err) => {
            t_log::warn("watcher", &format!("Filesystem watcher error: {err}"));
            return;
        }
    };

    let rescan = event.need_rescan();
    if !rescan && !is_relevant_event_kind(&event.kind) {
        return;
    }

    let (library_id, albums) = match WATCHER_RUNTIME.lock() {
        Ok(rt) => (rt.library_id.clone(), rt.watched_albums.clone()),
        Err(_) => return,
    };
    if library_id.is_empty() || albums.is_empty() {
        return;
    }

    let now = Instant::now();
    let mut additions: Vec<(i64, PathBuf)> = Vec::new();
    if !rescan {
        for path in &event.paths {
            if is_ignored_path(path) || is_path_suppressed(path, now) {
                continue;
            }
            let Some(album_id) = find_owning_album(&albums, path) else {
                continue;
            };
            let target_dir = if path.is_dir() {
                path.clone()
            } else {
                match path.parent() {
                    Some(parent) => parent.to_path_buf(),
                    None => continue,
                }
            };
            additions.push((album_id, target_dir));
        }
        if additions.is_empty() {
            return;
        }
    }

    let (lock, cvar) = &*PENDING_BATCH;
    if let Ok(mut pending) = lock.lock() {
        if pending.library_id != library_id {
            pending.library_id = library_id;
            pending.dirty_dirs.clear();
            pending.rescan_needed = false;
            pending.first_event_at = None;
            pending.last_event_at = None;
        }
        if rescan {
            pending.rescan_needed = true;
        } else {
            for (album_id, dir) in additions {
                pending.dirty_dirs.entry(album_id).or_default().insert(dir);
            }
        }
        if pending.first_event_at.is_none() {
            pending.first_event_at = Some(now);
        }
        pending.last_event_at = Some(now);
        cvar.notify_all();
    }
}

fn debouncer_loop() {
    let (lock, cvar) = &*PENDING_BATCH;
    loop {
        let flush_payload = {
            let mut pending = match lock.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            loop {
                let has_work = pending.rescan_needed || !pending.dirty_dirs.is_empty();
                if !has_work {
                    pending = match cvar.wait(pending) {
                        Ok(g) => g,
                        Err(e) => e.into_inner(),
                    };
                    continue;
                }
                let now = Instant::now();
                let last_at = pending.last_event_at.unwrap_or(now);
                let first_at = pending.first_event_at.unwrap_or(now);
                let quiet_remaining = DEBOUNCE_QUIET_WINDOW.saturating_sub(now.duration_since(last_at));
                let max_remaining = DEBOUNCE_MAX_WAIT.saturating_sub(now.duration_since(first_at));
                let wait_for = quiet_remaining.min(max_remaining);
                if wait_for.is_zero() {
                    let lib = pending.library_id.clone();
                    let rescan = pending.rescan_needed;
                    let dirs = std::mem::take(&mut pending.dirty_dirs);
                    pending.rescan_needed = false;
                    pending.first_event_at = None;
                    pending.last_event_at = None;
                    break (lib, rescan, dirs);
                }
                let (next_guard, _) = match cvar.wait_timeout(pending, wait_for) {
                    Ok(res) => res,
                    Err(e) => e.into_inner(),
                };
                pending = next_guard;
            }
        };

        let (library_id, rescan_needed, dirty_dirs) = flush_payload;
        if !WATCHER_ENABLED.load(Ordering::Acquire) {
            continue;
        }
        let (app_handle, current_lib, group_raw_pairs, albums) = match WATCHER_RUNTIME.lock() {
            Ok(rt) => (
                rt.app_handle.clone(),
                rt.library_id.clone(),
                rt.group_raw_jpeg_pairs,
                rt.watched_albums.clone(),
            ),
            Err(_) => continue,
        };
        let Some(app_handle) = app_handle else {
            continue;
        };
        if current_lib != library_id
            || t_config::current_library_id().as_deref() != Ok(library_id.as_str())
        {
            continue;
        }

        let total_dir_count: usize = dirty_dirs.values().map(HashSet::len).sum();
        if rescan_needed || total_dir_count > FULL_SYNC_DIR_THRESHOLD {
            t_utils::start_folder_mtime_sync(app_handle);
            continue;
        }

        flush_dirty_directories(
            &app_handle,
            &library_id,
            group_raw_pairs,
            &albums,
            dirty_dirs,
        );
    }
}

fn find_nearest_tracked_ancestor(dir: &Path, album_root: &Path) -> Option<(Option<i64>, PathBuf)> {
    let mut cursor = dir.to_path_buf();
    loop {
        if cursor.is_dir() {
            let cursor_str = cursor.to_string_lossy();
            if let Ok(Some(folder)) = AFolder::fetch(&cursor_str) {
                return Some((folder.id, cursor));
            }
        }
        if normalize_path_key(&cursor) == normalize_path_key(album_root) {
            break;
        }
        if !cursor.pop() {
            break;
        }
    }
    None
}

fn flush_dirty_directories(
    app_handle: &tauri::AppHandle,
    library_id: &str,
    group_raw_pairs: bool,
    albums: &[WatchedAlbum],
    dirty_dirs: HashMap<i64, HashSet<PathBuf>>,
) {
    let album_roots: HashMap<i64, PathBuf> = albums
        .iter()
        .map(|a| (a.album_id, a.root_path.clone()))
        .collect();

    let mut any_changed = false;
    let mut aggregate = t_utils::FolderMtimeSyncResult::default();

    for (album_id, dirs) in dirty_dirs {
        if t_utils::album_scan_active(album_id) || t_utils::album_removal_pending(album_id) {
            continue;
        }
        let Some(album_root) = album_roots.get(&album_id) else {
            continue;
        };

        // Partition into direct tracked folders vs tree-refresh ancestors (for new/deleted subfolders).
        let mut direct_targets: HashMap<String, (i64, PathBuf)> = HashMap::new();
        let mut tree_targets: HashMap<String, PathBuf> = HashMap::new();

        for dir in dirs {
            let dir_str = dir.to_string_lossy().to_string();
            let existing = crate::t_cmds::with_current_library(library_id, || {
                AFolder::fetch(&dir_str)
            })
            .ok()
            .flatten();

            if dir.is_dir() {
                if let Some(folder) = existing {
                    if let Some(fid) = folder.id {
                        direct_targets.insert(normalize_path_key(&dir), (fid, dir));
                        continue;
                    }
                }
            }

            // New or deleted subfolder: walk up to nearest tracked ancestor for a tree refresh.
            let ancestor = crate::t_cmds::with_current_library(library_id, || {
                Ok(find_nearest_tracked_ancestor(&dir, album_root))
            })
            .ok()
            .flatten();

            if let Some((_, ancestor_path)) = ancestor {
                tree_targets.insert(normalize_path_key(&ancestor_path), ancestor_path);
            }
        }

        // Remove any direct target already covered by a tree target at the same path.
        for key in tree_targets.keys() {
            direct_targets.remove(key);
        }

        for (_, (folder_id, dir_path)) in direct_targets {
            if t_utils::album_scan_active(album_id) || t_utils::album_removal_pending(album_id) {
                break;
            }
            let dir_str = dir_path.to_string_lossy().to_string();
            match t_utils::sync_single_folder(
                app_handle,
                library_id,
                album_id,
                Some(folder_id),
                &dir_str,
                group_raw_pairs,
                None,
            ) {
                Ok(res) => {
                    if res.dirty_folder_count > 0
                        || res.new_folder_count > 0
                        || res.deleted_folder_count > 0
                    {
                        any_changed = true;
                        aggregate.dirty_folder_count += res.dirty_folder_count;
                        aggregate.new_folder_count += res.new_folder_count;
                        aggregate.new_file_count += res.new_file_count;
                        aggregate.updated_file_count += res.updated_file_count;
                        aggregate.deleted_file_count += res.deleted_file_count;
                        aggregate.rename_count += res.rename_count;
                        aggregate.deleted_folder_count += res.deleted_folder_count;
                    }
                }
                Err(err) => {
                    t_log::warn(
                        "watcher",
                        &format!("Watcher sync failed for '{}': {err}", dir_str),
                    );
                }
            }
        }

        for (_, ancestor_path) in tree_targets {
            if t_utils::album_scan_active(album_id) || t_utils::album_removal_pending(album_id) {
                break;
            }
            let ancestor_str = ancestor_path.to_string_lossy().to_string();
            match t_utils::sync_single_folder(
                app_handle,
                library_id,
                album_id,
                None,
                &ancestor_str,
                group_raw_pairs,
                None,
            ) {
                Ok(res) => {
                    if res.dirty_folder_count > 0
                        || res.new_folder_count > 0
                        || res.deleted_folder_count > 0
                    {
                        any_changed = true;
                        aggregate.dirty_folder_count += res.dirty_folder_count;
                        aggregate.new_folder_count += res.new_folder_count;
                        aggregate.new_file_count += res.new_file_count;
                        aggregate.updated_file_count += res.updated_file_count;
                        aggregate.deleted_file_count += res.deleted_file_count;
                        aggregate.rename_count += res.rename_count;
                        aggregate.deleted_folder_count += res.deleted_folder_count;
                    }
                }
                Err(err) => {
                    t_log::warn(
                        "watcher",
                        &format!("Watcher tree sync failed for '{}': {err}", ancestor_str),
                    );
                }
            }
        }
    }

    if any_changed {
        let _ = app_handle.emit("library-folder-sync-finished", &aggregate);
        let _ = app_handle.emit(
            "library-total-refreshed",
            serde_json::json!({ "source": "watcher" }),
        );
    }
}

/// Rebuilds filesystem watches for all currently accessible albums in the active library.
/// Runs asynchronously on a background thread so startup and library switching never block.
pub fn refresh_watches(app_handle: &tauri::AppHandle) {
    let generation = WATCHER_GENERATION
        .fetch_add(1, Ordering::SeqCst)
        .wrapping_add(1);
    let app = app_handle.clone();

    tauri::async_runtime::spawn_blocking(move || {
        if !WATCHER_ENABLED.load(Ordering::Acquire) {
            if let Ok(mut rt) = WATCHER_RUNTIME.lock() {
                rt.watcher = None;
                rt.watched_albums.clear();
                rt.app_handle = Some(app);
            }
            return;
        }

        let Ok(library_id) = t_config::current_library_id() else {
            return;
        };
        let albums = match crate::t_cmds::with_current_library(&library_id, Album::get_all_albums) {
            Ok(list) => list,
            Err(_) => return,
        };

        if WATCHER_GENERATION.load(Ordering::SeqCst) != generation {
            return;
        }

        ensure_debouncer_thread();

        let mut next_watcher = match notify::recommended_watcher(handle_raw_notify_event) {
            Ok(w) => w,
            Err(err) => {
                t_log::warn("watcher", &format!("Could not create filesystem watcher: {err}"));
                return;
            }
        };

        let mut watched = Vec::new();
        for album in albums {
            let Some(album_id) = album.id else {
                continue;
            };
            if !t_utils::directory_accessible(&album.path) {
                continue;
            }
            let root = PathBuf::from(&album.path);
            match next_watcher.watch(&root, RecursiveMode::Recursive) {
                Ok(()) => {
                    watched.push(WatchedAlbum {
                        album_id,
                        normalized_root: normalize_path_key(&root),
                        root_path: root,
                    });
                }
                Err(err) => {
                    t_log::warn(
                        "watcher",
                        &format!(
                            "Skipping live watch for album {} ('{}'): {}",
                            album_id, album.path, err
                        ),
                    );
                }
            }
        }

        if WATCHER_GENERATION.load(Ordering::SeqCst) != generation {
            return;
        }

        if let Ok(mut rt) = WATCHER_RUNTIME.lock() {
            rt.app_handle = Some(app);
            rt.library_id = library_id;
            rt.watched_albums = watched;
            rt.watcher = Some(next_watcher);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, CreateKind, DataChange, MetadataKind, RemoveKind};

    #[test]
    fn event_filter_ignores_access_metadata_and_temp_files() {
        assert!(is_relevant_event_kind(&EventKind::Create(CreateKind::File)));
        assert!(is_relevant_event_kind(&EventKind::Remove(RemoveKind::File)));
        assert!(is_relevant_event_kind(&EventKind::Modify(ModifyKind::Data(
            DataChange::Content
        ))));
        assert!(!is_relevant_event_kind(&EventKind::Access(AccessKind::Any)));
        assert!(!is_relevant_event_kind(&EventKind::Modify(
            ModifyKind::Metadata(MetadataKind::Any)
        )));

        assert!(is_ignored_path(Path::new("/photos/.DS_Store")));
        assert!(is_ignored_path(Path::new("/photos/Thumbs.db")));
        assert!(is_ignored_path(Path::new("/photos/desktop.ini")));
        assert!(is_ignored_path(Path::new("/photos/photo.jpg.tmp")));
        assert!(is_ignored_path(Path::new("/photos/download.crdownload")));
        assert!(is_ignored_path(Path::new("/photos/.hidden/img.jpg")));
        assert!(is_ignored_path(Path::new("/photos/~$doc.jpg")));

        assert!(!is_ignored_path(Path::new("/photos/2026/DSC_0001.NEF")));
        assert!(!is_ignored_path(Path::new("/photos/2026/DSC_0001.xmp")));
    }

    #[test]
    fn owning_album_prefers_longest_prefix_and_respects_boundaries() {
        let a1 = PathBuf::from(if cfg!(windows) { r"C:\Photos" } else { "/photos" });
        let a2 = PathBuf::from(if cfg!(windows) {
            r"C:\Photos\Studio"
        } else {
            "/photos/studio"
        });
        let albums = vec![
            WatchedAlbum {
                album_id: 1,
                normalized_root: normalize_path_key(&a1),
                root_path: a1.clone(),
            },
            WatchedAlbum {
                album_id: 2,
                normalized_root: normalize_path_key(&a2),
                root_path: a2.clone(),
            },
        ];

        assert_eq!(find_owning_album(&albums, &a1.join("img.jpg")), Some(1));
        assert_eq!(find_owning_album(&albums, &a2.join("raw.nef")), Some(2));
        // Sibling directory with shared string prefix must NOT match album 1.
        let sibling = PathBuf::from(if cfg!(windows) {
            r"C:\Photos2\img.jpg"
        } else {
            "/photos2/img.jpg"
        });
        assert_eq!(find_owning_album(&albums, &sibling), None);
    }

    #[test]
    fn self_write_suppression_matches_path_and_parent() {
        let path = PathBuf::from(if cfg!(windows) {
            r"C:\Temp\lap-test-suppress\photo.xmp"
        } else {
            "/tmp/lap-test-suppress/photo.xmp"
        });
        suppress_path(&path);
        assert!(is_path_suppressed(&path, Instant::now()));
        assert!(!is_path_suppressed(
            &path,
            Instant::now() + SUPPRESS_TTL + Duration::from_secs(1)
        ));
    }

    #[test]
    fn real_fs_watcher_detects_created_file() {
        let dir = std::env::temp_dir().join(format!("lap-watcher-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(event) = res {
                if is_relevant_event_kind(&event.kind) {
                    let _ = tx.send(event);
                }
            }
        })
        .unwrap();
        watcher
            .watch(&dir, RecursiveMode::Recursive)
            .unwrap();

        let file_path = dir.join("sample.jpg");
        std::fs::write(&file_path, b"fake-jpeg").unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut saw_file = false;
        while Instant::now() < deadline {
            if let Ok(event) = rx.recv_timeout(Duration::from_millis(200)) {
                if event
                    .paths
                    .iter()
                    .any(|p| p.file_name() == file_path.file_name())
                {
                    saw_file = true;
                    break;
                }
            }
        }
        drop(watcher);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(saw_file, "expected OS watcher to deliver created file event");
    }
}
