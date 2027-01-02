/**
 * Database storage, backup, and restore operations.
 * Handles custom DB storage directory, migration, backup/restore of library databases.
 * project: Lap
 * author:  julyx10
 * date:    2026-01-15
 */
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;
use zip::ZipWriter;
use zip::read::ZipArchive;
use zip::write::FileOptions;

use crate::t_config::{self, AppConfig, Library, LibraryState};

static DB_MIGRATION_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

// Admission and draining share one lock so a connection cannot slip past migration.
static ACTIVE_CONNECTIONS: Mutex<usize> = Mutex::new(0);
static CONNECTIONS_RETURNED: Condvar = Condvar::new();

pub(crate) struct DbConnectionLease;

impl DbConnectionLease {
    pub(crate) fn acquire() -> Result<Self, String> {
        let mut active = ACTIVE_CONNECTIONS.lock().map_err(|e| e.to_string())?;
        if is_db_migration_in_progress() {
            return Err("Database storage migration is in progress.".into());
        }
        *active += 1;
        Ok(Self)
    }
}

impl Drop for DbConnectionLease {
    fn drop(&mut self) {
        let mut active = ACTIVE_CONNECTIONS.lock().unwrap_or_else(|e| e.into_inner());
        *active -= 1;
        CONNECTIONS_RETURNED.notify_all();
    }
}

struct DbMigrationGuard;

impl DbMigrationGuard {
    fn acquire() -> Result<Self, String> {
        DB_MIGRATION_IN_PROGRESS
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| "Database storage migration is already in progress.".to_string())?;
        let guard = Self;
        let active = ACTIVE_CONNECTIONS.lock().map_err(|e| e.to_string())?;
        let (active, _) = CONNECTIONS_RETURNED
            .wait_timeout_while(active, Duration::from_secs(5), |count| *count > 0)
            .map_err(|e| e.to_string())?;
        if *active > 0 {
            return Err("Database is busy. Please retry after current operations finish.".into());
        }
        crate::t_sqlite::clear_conn_pool();
        Ok(guard)
    }
}

impl Drop for DbMigrationGuard {
    fn drop(&mut self) {
        DB_MIGRATION_IN_PROGRESS.store(false, Ordering::SeqCst);
    }
}

fn get_db_storage_dir_from_config(config: &AppConfig) -> Result<PathBuf, String> {
    if let Some(dir) = config.db_storage_dir.as_deref() {
        let path = PathBuf::from(dir);
        fs::create_dir_all(&path)
            .map_err(|e| format!("Failed to create database storage directory: {}", e))?;
        Ok(path)
    } else {
        t_config::get_libraries_dir()
    }
}

pub(crate) fn get_library_db_path_from_config(config: &AppConfig, library_id: &str) -> Result<String, String> {
    let db_dir = get_db_storage_dir_from_config(config)?;
    Ok(db_dir
        .join(format!("{}.db", library_id))
        .to_string_lossy()
        .into_owned())
}

pub fn get_db_storage_dir() -> Result<String, String> {
    let config = t_config::load_app_config()?;
    get_db_storage_dir_from_config(&config).map(|p| p.to_string_lossy().into_owned())
}

pub fn is_using_custom_db_storage() -> Result<bool, String> {
    let config = t_config::load_app_config()?;
    Ok(config.db_storage_dir.is_some())
}

pub fn is_db_migration_in_progress() -> bool {
    DB_MIGRATION_IN_PROGRESS.load(Ordering::SeqCst)
}

/// Get the database file path for a library
pub fn get_library_db_path(library_id: &str) -> Result<String, String> {
    if is_db_migration_in_progress() {
        return Err("Database storage migration is in progress.".to_string());
    }
    let config = t_config::load_app_config()?;
    get_library_db_path_from_config(&config, library_id)
}

/// Get the current library's database file path
pub fn get_current_db_path() -> Result<String, String> {
    if is_db_migration_in_progress() {
        return Err("Database storage migration is in progress.".to_string());
    }
    let config = t_config::load_shared_app_config()?;
    get_library_db_path_from_config(&config, &config.current_library_id)
}

fn checkpoint_db(path: &Path) -> Result<(), String> {
    if !path
        .try_exists()
        .map_err(|e| format!("Failed to inspect database '{}': {}", path.display(), e))?
    {
        return Ok(());
    }

    let conn = rusqlite::Connection::open(path)
        .map_err(|e| format!("Failed to open database for checkpoint: {}", e))?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| format!("Failed to set SQLite busy timeout: {}", e))?;

    let run_checkpoint = |mode: &str| -> Result<(), String> {
        let pragma = format!("PRAGMA wal_checkpoint({})", mode);
        conn.query_row(&pragma, [], |row| row.get::<_, i64>(0))
            .map_err(|e| format!("Failed to checkpoint database with mode {}: {}", mode, e))
            .and_then(|busy| {
                if busy == 0 {
                    Ok(())
                } else {
                    Err("Database checkpoint is busy. Please retry later.".into())
                }
            })
    };

    if let Err(truncate_err) = run_checkpoint("TRUNCATE") {
        eprintln!("{}", truncate_err);
        run_checkpoint("RESTART")?;
    }

    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbStorageChangeResult {
    pub path: String,
    pub cleanup_warnings: Vec<String>,
}

pub fn change_db_storage_dir(new_dir: &str) -> Result<DbStorageChangeResult, String> {
    migrate_db_storage(Some(new_dir))
}

pub fn reset_db_storage_dir() -> Result<DbStorageChangeResult, String> {
    migrate_db_storage(None)
}

fn migrate_db_storage(new_dir: Option<&str>) -> Result<DbStorageChangeResult, String> {
    let _migration_guard = DbMigrationGuard::acquire()?;
    let config = t_config::load_app_config()?;
    let target_dir = match new_dir {
        Some(dir) => PathBuf::from(dir),
        None => t_config::get_libraries_dir()?,
    };
    fs::create_dir_all(&target_dir)
        .map_err(|e| format!("Failed to create target database directory: {}", e))?;
    let current_dir = get_db_storage_dir_from_config(&config)?;
    let current_dir = crate::t_utils::strip_windows_verbatim_prefix(
        fs::canonicalize(&current_dir).map_err(|e| e.to_string())?,
    );
    let target_dir = crate::t_utils::strip_windows_verbatim_prefix(
        fs::canonicalize(&target_dir).map_err(|e| e.to_string())?,
    );
    let path = target_dir.to_string_lossy().into_owned();

    let mut migrated_libraries = Vec::new();
    if current_dir != target_dir {
        for library in &config.libraries {
            let source = current_dir.join(format!("{}.db", library.id));
            if !source
                .try_exists()
                .map_err(|e| format!("Failed to inspect database '{}': {}", source.display(), e))?
            {
                continue;
            }
            checkpoint_db(&source)?;
            copy_library_database(&source, &target_dir, &library.id)?;
            migrated_libraries.push(library.clone());
        }
    }
    t_config::update_app_config(|config| {
        config.db_storage_dir = new_dir.map(|_| path.clone());
        Ok(())
    })?;

    let cleanup_warnings = if current_dir != target_dir {
        cleanup_old_databases(&current_dir, &migrated_libraries)
    } else {
        Vec::new()
    };
    Ok(DbStorageChangeResult {
        path,
        cleanup_warnings,
    })
}

fn copy_library_database(source: &Path, target_dir: &Path, library_id: &str) -> Result<(), String> {
    let target = target_dir.join(format!("{}.db", library_id));
    // Finish copying before replacing the destination; keep the source on every failure.
    let staged = target_dir.join(format!(".{}-{}.tmp", library_id, Uuid::new_v4()));
    let result = (|| {
        fs::copy(source, &staged)
            .map_err(|e| format!("Failed to copy database '{}': {}", source.display(), e))?;
        fs::OpenOptions::new()
            .write(true)
            .open(&staged)
            .and_then(|file| file.sync_all())
            .map_err(|e| format!("Failed to flush database copy: {}", e))?;
        for suffix in [".db-wal", ".db-shm", ".db"] {
            let stale = target_dir.join(format!("{}{}", library_id, suffix));
            match fs::remove_file(&stale) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("Failed to replace '{}': {}", stale.display(), e)),
            }
        }
        fs::rename(&staged, &target)
            .map_err(|e| format!("Failed to install database '{}': {}", target.display(), e))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&staged);
    }
    result
}

fn cleanup_old_databases(directory: &Path, libraries: &[Library]) -> Vec<String> {
    let mut warnings = Vec::new();
    for library in libraries {
        for suffix in [".db", ".db-wal", ".db-shm"] {
            let source = directory.join(format!("{}{}", library.id, suffix));
            if let Err(e) = fs::remove_file(&source) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    let warning = format!("{}: {}", source.display(), e);
                    eprintln!(
                        "Database migrated, but old file cleanup failed: {}",
                        warning
                    );
                    warnings.push(warning);
                }
            }
        }
    }
    warnings
}

// ============================================================================
// Backup / Restore
// ============================================================================

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbStorageInfo {
    pub library_id: String,
    pub library_name: String,
    pub db_file_size: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupResult {
    pub file_path: String,
    pub file_size: i64,
    pub library_count: usize,
    pub library_names: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupMetaLibrary {
    pub name: String,
    pub db_size: i64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupMetaData {
    pub created_at: i64,
    pub libraries: Vec<BackupMetaLibrary>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreSelection {
    pub library_name: String,
    pub should_rename: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreResult {
    pub restored_count: usize,
    pub restored_names: Vec<String>,
}

pub fn get_db_storage_info() -> Result<Vec<DbStorageInfo>, String> {
    let config = t_config::load_app_config()?;

    let mut results = Vec::new();
    for lib in &config.libraries {
        let db_path = get_library_db_path_from_config(&config, &lib.id)?;
        let db_file_size = {
            let p = Path::new(&db_path);
            if p.exists() {
                fs::metadata(p).ok().map(|m| m.len() as i64).unwrap_or(0)
            } else {
                0
            }
        };

        results.push(DbStorageInfo {
            library_id: lib.id.clone(),
            library_name: lib.name.clone(),
            db_file_size,
        });
    }

    Ok(results)
}

pub fn backup_databases(library_ids: &[String], dest_path: &str) -> Result<BackupResult, String> {
    let _migration_guard = DbMigrationGuard::acquire()?;
    let config = t_config::load_app_config()?;

    let selected: Vec<&Library> = library_ids
        .iter()
        .filter_map(|id| config.libraries.iter().find(|l| l.id == *id))
        .collect();

    if selected.is_empty() {
        return Err("No libraries selected for backup.".to_string());
    }

    for lib in &selected {
        let db_path = get_library_db_path_from_config(&config, &lib.id)?;
        checkpoint_db(Path::new(&db_path))?;
    }

    let dest = Path::new(dest_path);
    let staged_dest = dest.with_file_name(format!(
        ".{}.lap-backup-{}.tmp",
        dest.file_name().and_then(|n| n.to_str()).unwrap_or("backup"),
        Uuid::new_v4()
    ));

    let mut used_zip_names: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut planned_entries: Vec<(&Library, String, i64)> = Vec::with_capacity(selected.len());
    for lib in &selected {
        let db_path = get_library_db_path_from_config(&config, &lib.id).ok();
        let size = db_path
            .as_ref()
            .and_then(|p| fs::metadata(p).ok())
            .map(|m| m.len() as i64)
            .unwrap_or(0);
        let safe_name = sanitize_filename(&lib.name);
        let base_name = if safe_name.is_empty() {
            "library".to_string()
        } else {
            safe_name
        };
        let mut zip_path = format!("{}.db", base_name);
        let mut suffix = 2usize;
        while !used_zip_names.insert(zip_path.to_lowercase()) {
            zip_path = format!("{}_{}.db", base_name, suffix);
            suffix += 1;
        }
        planned_entries.push((lib, zip_path, size));
    }

    let write_res = (|| -> Result<(i64, Vec<String>), String> {
        let file = fs::File::create(&staged_dest)
            .map_err(|e| format!("Failed to create backup file: {}", e))?;
        let mut zip = ZipWriter::new(file);

        let backup_info = serde_json::json!({
            "createdAt": SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0),
            "libraries": planned_entries.iter().map(|(lib, entry_name, size)| {
                serde_json::json!({ "name": lib.name, "dbSize": size, "entryName": entry_name })
            }).collect::<Vec<_>>()
        });

        let info_json = serde_json::to_string_pretty(&backup_info)
            .map_err(|e| format!("Failed to serialize backup info: {}", e))?;

        let options =
            FileOptions::<'_, ()>::default().compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("backup-info.json", options)
            .map_err(|e| format!("Failed to write backup-info.json to zip: {}", e))?;
        zip.write_all(info_json.as_bytes())
            .map_err(|e| format!("Failed to write backup-info.json content: {}", e))?;

        let app_config_path = t_config::get_config_file_path()?;
        if app_config_path.exists() {
            let mut config_file = fs::File::open(&app_config_path)
                .map_err(|e| format!("Failed to read config file: {}", e))?;
            let options =
                FileOptions::<'_, ()>::default().compression_method(zip::CompressionMethod::Deflated);
            zip.start_file("app-config.json", options)
                .map_err(|e| format!("Failed to write app-config.json to zip: {}", e))?;
            std::io::copy(&mut config_file, &mut zip)
                .map_err(|e| format!("Failed to write app-config.json content: {}", e))?;
        }

        let mut library_names = Vec::new();
        for (lib, zip_path, _) in &planned_entries {
            let db_path = get_library_db_path_from_config(&config, &lib.id)?;
            let path = Path::new(&db_path);
            if !path.exists() {
                continue;
            }

            let mut db_file = fs::File::open(path)
                .map_err(|e| format!("Failed to read database '{}': {}", lib.name, e))?;
            let options =
                FileOptions::<'_, ()>::default().compression_method(zip::CompressionMethod::Deflated);
            zip.start_file(zip_path, options)
                .map_err(|e| format!("Failed to write {} to zip: {}", zip_path, e))?;
            std::io::copy(&mut db_file, &mut zip)
                .map_err(|e| format!("Failed to write {} content: {}", zip_path, e))?;

            library_names.push(lib.name.clone());
        }

        let file = zip
            .finish()
            .map_err(|e| format!("Failed to finalize backup zip: {}", e))?;
        let _ = file.sync_all();
        let final_size = file.metadata().map(|m| m.len() as i64).unwrap_or(0);
        Ok((final_size, library_names))
    })();

    let (final_size, library_names) = match write_res {
        Ok(res) => res,
        Err(err) => {
            let _ = fs::remove_file(&staged_dest);
            return Err(err);
        }
    };

    #[cfg(unix)]
    if let Err(err) = fs::rename(&staged_dest, dest) {
        let _ = fs::remove_file(&staged_dest);
        return Err(format!("Failed to finalize backup file: {}", err));
    }

    #[cfg(windows)]
    {
        let backup = if dest.exists() {
            let backup_path = dest.with_file_name(format!(
                ".{}.lap-bak-{}",
                dest.file_name().and_then(|n| n.to_str()).unwrap_or("backup"),
                Uuid::new_v4()
            ));
            if let Err(err) = fs::rename(dest, &backup_path) {
                let _ = fs::remove_file(&staged_dest);
                return Err(format!("Failed to backup existing destination file: {}", err));
            }
            Some(backup_path)
        } else {
            None
        };
        if let Err(err) = fs::rename(&staged_dest, dest) {
            if let Some(backup_path) = backup {
                let _ = fs::rename(&backup_path, dest);
            }
            let _ = fs::remove_file(&staged_dest);
            return Err(format!("Failed to finalize backup file: {}", err));
        }
        if let Some(backup_path) = backup {
            let _ = fs::remove_file(&backup_path);
        }
    }

    Ok(BackupResult {
        file_path: dest_path.to_string(),
        file_size: final_size,
        library_count: library_names.len(),
        library_names,
    })
}

pub fn parse_backup_file(path: &str) -> Result<BackupMetaData, String> {
    let file = fs::File::open(path).map_err(|e| format!("Failed to open backup file: {}", e))?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| format!("Failed to read backup zip: {}", e))?;

    let info_index = archive
        .index_for_name("backup-info.json")
        .ok_or_else(|| "Invalid backup file: missing backup-info.json".to_string())?;
    let mut info_file = archive
        .by_index(info_index)
        .map_err(|e| format!("Failed to read backup-info.json: {}", e))?;
    let mut info_content = String::new();
    info_file
        .read_to_string(&mut info_content)
        .map_err(|e| format!("Failed to read backup-info.json: {}", e))?;

    let info: BackupMetaData = serde_json::from_str(&info_content)
        .map_err(|e| format!("Failed to parse backup-info.json: {}", e))?;

    Ok(info)
}

pub fn restore_databases(
    backup_path: &str,
    selections: &[RestoreSelection],
) -> Result<RestoreResult, String> {
    let _migration_guard = DbMigrationGuard::acquire()?;
    let config = t_config::load_app_config()?;

    let file =
        fs::File::open(backup_path).map_err(|e| format!("Failed to open backup file: {}", e))?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| format!("Failed to read backup zip: {}", e))?;

    let mut manifest_entries: std::collections::HashMap<String, std::collections::VecDeque<String>> =
        std::collections::HashMap::new();
    if let Some(info_index) = archive.index_for_name("backup-info.json") {
        if let Ok(mut info_file) = archive.by_index(info_index) {
            let mut info_content = String::new();
            if info_file.read_to_string(&mut info_content).is_ok() {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&info_content) {
                    if let Some(libs) = val.get("libraries").and_then(|v| v.as_array()) {
                        for lib in libs {
                            if let (Some(name), Some(entry_name)) = (
                                lib.get("name").and_then(|v| v.as_str()),
                                lib.get("entryName").and_then(|v| v.as_str()),
                            ) {
                                manifest_entries
                                    .entry(name.to_string())
                                    .or_default()
                                    .push_back(entry_name.to_string());
                            }
                        }
                    }
                }
            }
        }
    }

    let mut restored_names = Vec::new();
    let mut restored_libraries = Vec::new();
    let mut written_db_paths: Vec<PathBuf> = Vec::new();
    let mut existing_names: std::collections::HashSet<String> =
        config.libraries.iter().map(|l| l.name.clone()).collect();

    let restore_res: Result<(), String> = (|| {
        for selection in selections {
            let entry_name = manifest_entries
                .get_mut(&selection.library_name)
                .and_then(|q| q.pop_front())
                .unwrap_or_else(|| format!("{}.db", sanitize_filename(&selection.library_name)));
            let Some(entry_index) = archive.index_for_name(&entry_name) else {
                continue;
            };

            let final_lib_name = if selection.should_rename {
                resolve_unique_name(&selection.library_name, &existing_names)
            } else {
                selection.library_name.clone()
            };

            let lib_id = Uuid::new_v4().to_string();
            let now = chrono::Utc::now().timestamp();
            let new_lib = Library {
                id: lib_id.clone(),
                name: final_lib_name.clone(),
                created_at: now,
                state: LibraryState::default(),
                hidden: false,
            };

            let db_path = get_library_db_path_from_config(&config, &lib_id)?;
            let db_path_obj = PathBuf::from(&db_path);
            if let Some(parent) = db_path_obj.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create directory for library: {}", e))?;
            }
            let staged_db = db_path_obj.with_extension(format!("db.part-{}", Uuid::new_v4()));
            let mut entry = archive
                .by_index(entry_index)
                .map_err(|e| format!("Failed to read zip entry '{}': {}", entry_name, e))?;
            let copy_res = (|| -> Result<(), String> {
                let mut header = [0u8; 16];
                entry
                    .read_exact(&mut header)
                    .map_err(|_| format!("Backup entry '{}' is not a valid SQLite database", entry_name))?;
                if &header != b"SQLite format 3\0" {
                    return Err(format!("Backup entry '{}' is not a valid SQLite database", entry_name));
                }
                let mut out = fs::File::create(&staged_db).map_err(|e| {
                    format!("Failed to write database file for '{}': {}", final_lib_name, e)
                })?;
                out.write_all(&header).map_err(|e| {
                    format!("Failed to write database file for '{}': {}", final_lib_name, e)
                })?;
                std::io::copy(&mut entry, &mut out).map_err(|e| {
                    format!("Failed to write database file for '{}': {}", final_lib_name, e)
                })?;
                out.sync_all().map_err(|e| {
                    format!("Failed to sync database file for '{}': {}", final_lib_name, e)
                })?;
                Ok(())
            })();
            if let Err(err) = copy_res {
                let _ = fs::remove_file(&staged_db);
                return Err(err);
            }
            if let Err(err) = fs::rename(&staged_db, &db_path_obj) {
                let _ = fs::remove_file(&staged_db);
                return Err(format!(
                    "Failed to finalize database file for '{}': {}",
                    final_lib_name, err
                ));
            }
            written_db_paths.push(db_path_obj);
            restored_libraries.push(new_lib);
            existing_names.insert(final_lib_name.clone());
            restored_names.push(final_lib_name);
        }

        t_config::update_app_config(|config| {
            config.libraries.extend(restored_libraries);
            Ok(())
        })
    })();

    if let Err(err) = restore_res {
        for path in written_db_paths {
            let _ = fs::remove_file(path);
        }
        return Err(err);
    }
    Ok(RestoreResult {
        restored_count: restored_names.len(),
        restored_names,
    })
}

fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn resolve_unique_name(name: &str, existing: &std::collections::HashSet<String>) -> String {
    if !existing.contains(name) {
        return name.to_string();
    }
    for i in 1..=999 {
        let candidate = format!("{} ({})", name, i);
        if !existing.contains(&candidate) {
            return candidate;
        }
    }
    format!("{} ({})", name, rand::random::<u16>())
}

#[cfg(test)]
mod migration_tests {
    use super::*;

    struct TestDir(PathBuf);
    impl TestDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("lap-storage-test-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn migration_waits_for_connections_and_reopens_admission() {
        let lease = DbConnectionLease::acquire().unwrap();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _guard = DbMigrationGuard::acquire().unwrap();
            ready_tx.send(()).unwrap();
            finish_rx.recv().unwrap();
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !is_db_migration_in_progress() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(DbConnectionLease::acquire().is_err());
        assert!(ready_rx.recv_timeout(Duration::from_millis(50)).is_err());
        drop(lease);
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(DbConnectionLease::acquire().is_err());
        finish_tx.send(()).unwrap();
        worker.join().unwrap();
        let lease = DbConnectionLease::acquire().unwrap();
        // A timed-out migration must also reopen admission without touching storage.
        assert!(DbMigrationGuard::acquire().is_err());
        assert!(!is_db_migration_in_progress());
        drop(lease);
        assert!(DbConnectionLease::acquire().is_ok());
    }

    #[test]
    fn checkpoint_rejects_busy_database_then_copies_committed_data() {
        let source_dir = TestDir::new();
        let target_dir = TestDir::new();
        let source = source_dir.0.join("default.db");
        let writer = rusqlite::Connection::open(&source).unwrap();
        writer
            .execute_batch(
                "PRAGMA journal_mode=WAL; CREATE TABLE test(value); INSERT INTO test VALUES (1);",
            )
            .unwrap();
        let reader = rusqlite::Connection::open(&source).unwrap();
        reader.execute_batch("BEGIN; SELECT * FROM test;").unwrap();
        writer.execute("INSERT INTO test VALUES (2)", []).unwrap();
        assert!(checkpoint_db(&source).is_err());
        reader.execute_batch("ROLLBACK").unwrap();
        checkpoint_db(&source).unwrap();
        fs::write(target_dir.0.join("default.db-wal"), "stale").unwrap();
        copy_library_database(&source, &target_dir.0, "default").unwrap();
        assert!(source.exists());
        assert!(!target_dir.0.join("default.db-wal").exists());
        let copy = rusqlite::Connection::open(target_dir.0.join("default.db")).unwrap();
        assert_eq!(
            copy.query_row("SELECT COUNT(*) FROM test", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            2
        );
    }

    #[test]
    fn copy_failure_keeps_source_and_cleanup_failure_is_reported() {
        let source_dir = TestDir::new();
        let target_dir = TestDir::new();
        let source = source_dir.0.join("default.db");
        fs::write(&source, "source data").unwrap();
        // A metadata error (a file used as a directory) must not mean "missing".
        assert!(checkpoint_db(&source.join("default.db")).is_err());
        fs::create_dir(target_dir.0.join("default.db-wal")).unwrap();
        assert!(copy_library_database(&source, &target_dir.0, "default").is_err());
        assert_eq!(fs::read_to_string(&source).unwrap(), "source data");
        assert_eq!(fs::read_dir(&target_dir.0).unwrap().count(), 1);
        let libraries = AppConfig::default().libraries;
        let warnings = cleanup_old_databases(&target_dir.0, &libraries);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("default.db-wal"));
        assert!(cleanup_old_databases(&source_dir.0, &libraries).is_empty());
        assert!(!source.exists());
    }
}
