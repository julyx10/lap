use crate::t_sqlite::{AFile, QueryParams};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::Emitter;

// ----------------------------------------------------------------------------
// Types and Structs
// ----------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DedupScanStatus {
    pub state: String, // "running", "idle", "finished", "error"
    pub processed: u64,
    pub total: u64,
    pub groups: u64,
    pub is_scanning: bool,
    pub skipped: u64, // online-only files left unhashed
}

impl Default for DedupScanStatus {
    fn default() -> Self {
        Self {
            state: "idle".to_string(),
            processed: 0,
            total: 0,
            groups: 0,
            is_scanning: false,
            skipped: 0,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DedupDeleteResult {
    pub deleted_file_ids: Vec<i64>,
    pub affected_folder_paths: Vec<String>,
    pub deleted_count: usize,
    pub failed_count: usize,
    pub errors: Vec<String>,
    pub trash_failed_file_ids: Vec<i64>,
    pub preview: Option<DedupDeletePreview>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DedupDeletePreview {
    pub token: String,
    pub item_count: usize,
    pub raw_companion_count: usize,
    pub file_count: usize,
    pub preview_file_ids: Vec<i64>,
    pub bytes: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupDeleteRequest {
    pub group_ids: Option<Vec<i64>>,
    pub file_ids: Option<Vec<i64>>,
    pub similar_group_id: Option<i64>,
    pub delete_all: bool,
    pub permanently: bool,
    #[serde(default)]
    pub group_raw_pairs: bool,
    #[serde(default)]
    pub preview: bool,
    pub plan_token: Option<String>,
}

#[derive(Default)]
pub struct DedupState {
    pub is_scanning: Arc<AtomicBool>,
    pub cancel_flag: Arc<AtomicBool>,
    pub status: Arc<Mutex<DedupScanStatus>>,
}

#[derive(Clone)]
struct KeepCandidate {
    id: i64,
    is_raw_pair: bool,
    taken_date: i64,
    created_at: i64,
}

const LIVE_PHOTO_MEMBER_SQL: &str =
    "(a.media_subtype IS 'live_photo' AND a.live_photo_video_id IS NOT NULL)
    OR EXISTS (SELECT 1 FROM afiles still WHERE still.media_subtype = 'live_photo'
               AND still.live_photo_video_id = a.id)";

fn pair_member_sql(group_raw_pairs: bool) -> String {
    if group_raw_pairs {
        format!("({LIVE_PHOTO_MEMBER_SQL}) OR ({RAW_PAIR_MEMBER_SQL})")
    } else {
        LIVE_PHOTO_MEMBER_SQL.to_owned()
    }
}

const RAW_PAIR_MEMBER_SQL: &str = "(a.media_subtype IS 'raw_jpeg_pair' AND EXISTS
    (SELECT 1 FROM afiles jpeg WHERE jpeg.id = a.live_photo_video_id))
    OR EXISTS (SELECT 1 FROM afiles raw WHERE raw.media_subtype = 'raw_jpeg_pair'
               AND raw.live_photo_video_id = a.id)";

// ----------------------------------------------------------------------------
// Core Logic
// ----------------------------------------------------------------------------

pub fn start_scan(
    app_handle: tauri::AppHandle,
    dedup_state: tauri::State<'_, DedupState>,
    query_params: Option<QueryParams>,
    collection_id: Option<i64>,
    file_ids: Option<Vec<i64>>,
    keep_rules: Option<KeepRules>,
    group_raw_pairs: bool,
    ignore_jpeg_metadata: bool,
) -> Result<(), String> {
    if file_ids.is_some() && (collection_id.is_some() || query_params.is_some()) {
        return Err("File ID scope cannot be combined with query or collection scope.".into());
    }

    if dedup_state
        .is_scanning
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("A deduplication scan is already running.".into());
    }
    dedup_state.cancel_flag.store(false, Ordering::SeqCst);

    let status_clone = dedup_state.status.clone();
    let is_scanning_clone = dedup_state.is_scanning.clone();
    let cancel_flag_clone = dedup_state.cancel_flag.clone();

    // Reset status
    {
        let mut status = status_clone.lock().unwrap();
        status.state = "running".to_string();
        status.processed = 0;
        status.total = 0;
        status.groups = 0;
        status.skipped = 0;
        status.is_scanning = true;
    }

    std::thread::spawn(move || {
        let result = scan_and_hash_files(
            &app_handle,
            &status_clone,
            &cancel_flag_clone,
            query_params,
            collection_id,
            file_ids,
            keep_rules,
            group_raw_pairs,
            ignore_jpeg_metadata,
        );

        let mut final_status = status_clone.lock().unwrap();
        match result {
            Ok(_) => {
                if cancel_flag_clone.load(Ordering::SeqCst) {
                    final_status.state = "idle".to_string();
                } else {
                    final_status.state = "finished".to_string();
                }
            }
            Err(e) => {
                eprintln!("Dedup scan error: {}", e);
                final_status.state = "error".to_string();
            }
        }

        is_scanning_clone.store(false, Ordering::SeqCst);
        final_status.is_scanning = false;
        let _ = app_handle.emit("dedup-scan-progress", final_status.clone());
    });

    Ok(())
}

fn scan_and_hash_files(
    app_handle: &tauri::AppHandle,
    status_mutex: &Arc<Mutex<DedupScanStatus>>,
    cancel_flag: &Arc<AtomicBool>,
    query_params: Option<QueryParams>,
    collection_id: Option<i64>,
    file_ids: Option<Vec<i64>>,
    keep_rules: Option<KeepRules>,
    group_raw_pairs: bool,
    ignore_jpeg_metadata: bool,
) -> Result<(), String> {
    let mut conn = get_db_conn()?;
    ensure_content_hash_column(&conn)?;
    let has_scope = collection_id.is_some() || file_ids.is_some() || query_params.is_some();

    let mut files_to_check = if let Some(file_ids) = file_ids {
        AFile::get_files_by_ids(&file_ids)?
    } else if let Some(collection_id) = collection_id {
        get_files_by_collection(collection_id, query_params.as_ref())?
    } else if let Some(params) = query_params.as_ref() {
        get_files_by_query(params)?
    } else {
        get_files_for_dedup_scan(&conn, ignore_jpeg_metadata)?
    };

    if has_scope {
        let companion_ids = files_to_check
            .iter()
            .filter_map(|file| {
                let subtype = file.media_subtype.as_deref();
                (subtype == Some("live_photo")
                    || (group_raw_pairs && subtype == Some("raw_jpeg_pair")))
                .then_some(file.live_photo_video_id)
                .flatten()
            })
            .collect::<Vec<_>>();
        let mut seen_ids: HashSet<_> = files_to_check.iter().filter_map(|file| file.id).collect();
        files_to_check.extend(
            AFile::get_files_by_ids(&companion_ids)?
                .into_iter()
                .filter(|file| file.id.is_some_and(|id| seen_ids.insert(id))),
        );
    }
    let files_to_check = filter_suspicious_files(files_to_check, ignore_jpeg_metadata);
    let scoped_file_ids = if has_scope {
        Some(
            files_to_check
                .iter()
                .filter_map(|file| file.id)
                .collect::<Vec<i64>>(),
        )
    } else {
        None
    };
    if files_to_check.is_empty() {
        rebuild_duplicate_groups(
            &mut conn,
            scoped_file_ids.as_deref(),
            None,
            group_raw_pairs,
            ignore_jpeg_metadata,
        )?;
        return Ok(());
    }

    let total_files = files_to_check.len() as u64;
    {
        let mut status = status_mutex.lock().unwrap();
        status.total = total_files;
        status.processed = 0;
    }
    let _ = app_handle.emit("dedup-scan-progress", status_mutex.lock().unwrap().clone());

    // Step 3: Hash them outside of write transactions so concurrent DB writes
    // (e.g. ratings/tags) do not block on SQLite's write lock during disk I/O.
    let mut processed = 0;
    let mut skipped = 0u64;
    let mut progress_throttle =
        crate::t_common::ProgressThrottle::new(0, 10, Duration::from_millis(100));

    let mut pending_writes: Vec<HashWrite> = Vec::with_capacity(HASH_WRITE_BATCH_SIZE);

    for file in files_to_check {
        if cancel_flag.load(Ordering::SeqCst) {
            break;
        }

        // Only hash if mtime/size changed, hash is missing, or JPEG content_hash is needed
        let needs_hash = check_if_needs_hash(&conn, &file, ignore_jpeg_metadata)?;

        if needs_hash {
            if let Some(path) = &file.file_path {
                if crate::t_utils::is_cloud_only_path(path) {
                    // Hashing reads the whole file; Lap must not trigger a download.
                    // A hash from before a remote change would still group the file as a duplicate.
                    pending_writes.push(HashWrite::Delete(file.id.unwrap()));
                    skipped += 1;
                } else {
                    let hash_result = if ignore_jpeg_metadata && is_jpeg_file(&file) {
                        compute_jpeg_hashes(path)
                    } else {
                        compute_blake3_hash(path).map(|hash| (hash, None))
                    };
                    match hash_result {
                        Ok((hash, content_hash)) => {
                            let now = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .unwrap()
                                .as_secs() as i64;
                            let mtime = file.modified_at.unwrap_or(0);

                            pending_writes.push(HashWrite::Upsert {
                                file_id: file.id.unwrap(),
                                hash,
                                content_hash,
                                file_size: file.size,
                                mtime,
                                computed_at: now,
                            });
                        }
                        Err(e) => {
                            pending_writes.push(HashWrite::Delete(file.id.unwrap()));
                            skipped += 1;
                            eprintln!("Failed to hash file {}: {}", path, e);
                        }
                    }
                }

                if pending_writes.len() >= HASH_WRITE_BATCH_SIZE {
                    flush_hash_writes(&mut conn, &mut pending_writes)?;
                }
            }
        }

        processed += 1;
        if progress_throttle.should_emit(processed, false) {
            let mut status = status_mutex.lock().unwrap();
            status.processed = processed;
            drop(status);
            let _ = app_handle.emit("dedup-scan-progress", status_mutex.lock().unwrap().clone());
        }
    }

    flush_hash_writes(&mut conn, &mut pending_writes)?;
    {
        let mut status = status_mutex.lock().unwrap();
        status.skipped = skipped;
        status.processed = processed;
    }
    // Flush the final partial batch on cancellation as well as normal completion.
    if progress_throttle.should_emit(processed, true) {
        let _ = app_handle.emit("dedup-scan-progress", status_mutex.lock().unwrap().clone());
    }

    // Step 4: Rebuild duplicate groups
    if !cancel_flag.load(Ordering::SeqCst) {
        rebuild_duplicate_groups(
            &mut conn,
            scoped_file_ids.as_deref(),
            keep_rules,
            group_raw_pairs,
            ignore_jpeg_metadata,
        )?;

        // Count total groups
        let groups_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM duplicate_groups", [], |row| {
                row.get(0)
            })
            .unwrap_or(0);

        {
            let mut status = status_mutex.lock().unwrap();
            status.processed = processed;
            status.groups = groups_count as u64;
        }
        let _ = app_handle.emit("dedup-scan-progress", status_mutex.lock().unwrap().clone());
    }

    Ok(())
}

fn get_db_conn() -> Result<crate::t_sqlite::PooledConn, String> {
    crate::t_sqlite::open_conn()
}

fn ensure_content_hash_column(conn: &Connection) -> Result<(), String> {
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
        "CREATE INDEX IF NOT EXISTS idx_file_hashes_content_hash ON file_hashes(content_hash) WHERE content_hash IS NOT NULL",
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn is_jpeg_file(file: &AFile) -> bool {
    if file.file_type != Some(1) {
        return false;
    }
    if let Some(label) = file.format_label.as_deref().filter(|s| !s.is_empty()) {
        return ["JPG", "JPEG", "JPE", "JFIF"]
            .iter()
            .any(|fmt| label.eq_ignore_ascii_case(fmt));
    }
    crate::t_image::is_jpeg_path(&file.name)
}

const JPEG_SQL_PREDICATE: &str = "(
    file_type = 1
    AND (
        UPPER(COALESCE(format_label, '')) IN ('JPG', 'JPEG', 'JPE', 'JFIF')
        OR (
            COALESCE(format_label, '') = ''
            AND (
                LOWER(name) LIKE '%.jpg'
                OR LOWER(name) LIKE '%.jpeg'
                OR LOWER(name) LIKE '%.jpe'
                OR LOWER(name) LIKE '%.jfif'
            )
        )
    )
)";

fn get_files_for_dedup_scan(conn: &Connection, ignore_jpeg_metadata: bool) -> Result<Vec<AFile>, String> {
    let where_clause = if ignore_jpeg_metadata {
        format!(
            "WITH dup_sizes AS (
                 SELECT size FROM afiles
                 WHERE size > 0
                 GROUP BY size
                 HAVING COUNT(size) > 1
             ),
             dup_jpeg_dims AS (
                 SELECT width, height FROM afiles
                 WHERE size > 0 AND COALESCE(width, 0) > 0 AND COALESCE(height, 0) > 0 AND {JPEG_SQL_PREDICATE}
                 GROUP BY width, height
                 HAVING COUNT(*) > 1
             )
             SELECT a.id, a.folder_id,
                    a.name, a.name_pinyin, a.size, a.file_type, a.format_label, a.created_at, a.modified_at, a.inode, a.taken_date,
                    a.width, a.height, a.duration, a.icc_profile, a.color_space, a.bit_depth,
                    a.is_favorite, a.rating, a.rotate, a.comments, a.has_tags, a.has_faces,
                    a.e_make, a.e_model, a.e_lens_make, a.e_lens_model,
                    a.e_date_time, a.e_exposure_bias, a.e_exposure_time, a.e_f_number, a.e_focal_length, a.e_iso_speed, a.e_flash, a.e_orientation,
                    a.e_title, a.e_headline, a.e_description, a.e_artist, a.e_copyright,
                    a.e_software,
                    a.gps_latitude, a.gps_longitude, a.gps_altitude,
                    a.geo_name, a.geo_admin1, a.geo_admin2, a.geo_cc,
                    f.path || '/' || a.name as file_path,
                    a.e_sublocation, a.e_city, a.e_state, a.e_country, a.e_country_code
             FROM afiles a
             JOIN afolders f ON a.folder_id = f.id
             WHERE a.size IN (SELECT size FROM dup_sizes)
                OR (
                    a.size > 0
                    AND a.file_type = 1
                    AND (
                        UPPER(COALESCE(a.format_label, '')) IN ('JPG', 'JPEG', 'JPE', 'JFIF')
                        OR (
                            COALESCE(a.format_label, '') = ''
                            AND (
                                LOWER(a.name) LIKE '%.jpg'
                                OR LOWER(a.name) LIKE '%.jpeg'
                                OR LOWER(a.name) LIKE '%.jpe'
                                OR LOWER(a.name) LIKE '%.jfif'
                            )
                        )
                    )
                    AND (a.width, a.height) IN (SELECT width, height FROM dup_jpeg_dims)
                )
             ORDER BY a.size DESC"
        )
    } else {
        "SELECT a.id, a.folder_id,
                a.name, a.name_pinyin, a.size, a.file_type, a.format_label, a.created_at, a.modified_at, a.inode, a.taken_date,
                a.width, a.height, a.duration, a.icc_profile, a.color_space, a.bit_depth,
                a.is_favorite, a.rating, a.rotate, a.comments, a.has_tags, a.has_faces,
                a.e_make, a.e_model, a.e_lens_make, a.e_lens_model,
                a.e_date_time, a.e_exposure_bias, a.e_exposure_time, a.e_f_number, a.e_focal_length, a.e_iso_speed, a.e_flash, a.e_orientation,
                a.e_title, a.e_headline, a.e_description, a.e_artist, a.e_copyright,
                a.e_software,
                a.gps_latitude, a.gps_longitude, a.gps_altitude,
                a.geo_name, a.geo_admin1, a.geo_admin2, a.geo_cc,
                f.path || '/' || a.name as file_path,
                a.e_sublocation, a.e_city, a.e_state, a.e_country, a.e_country_code
         FROM afiles a
         JOIN afolders f ON a.folder_id = f.id
         WHERE a.size IN (
             SELECT size FROM afiles
             GROUP BY size
             HAVING COUNT(size) > 1 AND size > 0
         )
         ORDER BY a.size DESC"
            .to_string()
    };
    let mut stmt = conn.prepare(&where_clause).map_err(|e| e.to_string())?;

    let iter = stmt
        .query_map([], |row| {
            Ok(AFile {
                id: row.get(0)?,
                folder_id: row.get(1)?,

                name: row.get(2)?,
                name_pinyin: row.get(3)?,
                size: row.get(4)?,
                companion_size: 0,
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
                culling_flag: None,
                rotate: row.get(19)?,
                comments: row.get(20)?,
                has_tags: row.get(21)?,
                has_faces: row.get(22)?,

                e_make: row.get(23)?,
                e_model: row.get(24)?,
                e_lens_make: row.get(25)?,
                e_lens_model: row.get(26)?,

                e_date_time: row.get(27)?,
                e_exposure_bias: row.get(28)?,
                e_exposure_time: row.get(29)?,
                e_f_number: row.get(30)?,
                e_focal_length: row.get(31)?,
                e_iso_speed: row.get(32)?,
                e_flash: row.get(33)?,
                e_orientation: row.get(34)?,

                e_title: row.get(35)?,
                e_headline: row.get(36)?,
                e_description: row.get(37)?,
                e_artist: row.get(38)?,
                e_copyright: row.get(39)?,

                e_software: row.get(40)?,

                gps_latitude: row.get(41)?,
                gps_longitude: row.get(42)?,
                gps_altitude: row.get(43)?,

                geo_name: row.get(44)?,
                geo_admin1: row.get(45)?,
                geo_admin2: row.get(46)?,
                geo_cc: row.get(47)?,

                e_sublocation: row.get(49)?,
                e_city: row.get(50)?,
                e_state: row.get(51)?,
                e_country: row.get(52)?,
                e_country_code: row.get(53)?,

                file_path: row.get(48)?,
                album_id: None,
                album_name: None,
                has_thumbnail: None,
                has_collections: None,
                has_embedding: None,
                last_scan_time: Some(0),
                content_identifier: None,
                media_subtype: None,
                live_photo_video_id: None,
                live_photo_video_path: None,
                album_accessible: true,
                album_visible: true,
                motion_photo_offset: None,
                cloud_only: false,
                metadata_pending: false,
            })
        })
        .map_err(|e| e.to_string())?;

    let mut files = Vec::new();
    for f in iter {
        if let Ok(file) = f {
            files.push(file);
        }
    }

    Ok(files)
}

pub fn get_files_by_query(params: &QueryParams) -> Result<Vec<AFile>, String> {
    let mut all_files = Vec::new();
    let mut offset: i64 = 0;
    let chunk_size: i64 = 2000;

    loop {
        let files = AFile::get_query_files(params, offset, chunk_size)?;
        let fetched = files.len() as i64;
        if fetched == 0 {
            break;
        }
        all_files.extend(files);
        if fetched < chunk_size {
            break;
        }
        offset += chunk_size;
    }

    Ok(all_files)
}

pub fn get_files_by_collection(
    collection_id: i64,
    params: Option<&QueryParams>,
) -> Result<Vec<AFile>, String> {
    let params =
        params.ok_or_else(|| "Collection dedup query parameters are required".to_string())?;
    let mut all_files = Vec::new();
    let mut offset: i64 = 0;
    let chunk_size: i64 = 2000;

    loop {
        let files = AFile::get_collection_files(collection_id, params, offset, chunk_size)?;
        let fetched = files.len() as i64;
        if fetched == 0 {
            break;
        }
        all_files.extend(files);
        if fetched < chunk_size {
            break;
        }
        offset += chunk_size;
    }

    Ok(all_files)
}

fn filter_suspicious_files(files: Vec<AFile>, ignore_jpeg_metadata: bool) -> Vec<AFile> {
    let mut size_count: HashMap<i64, usize> = HashMap::new();
    let mut jpeg_dim_count: HashMap<(u32, u32), usize> = HashMap::new();
    let mut total_jpegs = 0usize;
    for file in &files {
        if file.size > 0 {
            *size_count.entry(file.size).or_insert(0) += 1;
            if ignore_jpeg_metadata && is_jpeg_file(file) {
                total_jpegs += 1;
                let (w, h) = (file.width.unwrap_or(0), file.height.unwrap_or(0));
                if w > 0 && h > 0 {
                    *jpeg_dim_count.entry((w, h)).or_insert(0) += 1;
                }
            }
        }
    }

    files
        .into_iter()
        .filter(|file| {
            if file.size <= 0 {
                return false;
            }
            if size_count.get(&file.size).copied().unwrap_or(0) > 1 {
                return true;
            }
            if ignore_jpeg_metadata && is_jpeg_file(file) {
                let (w, h) = (file.width.unwrap_or(0), file.height.unwrap_or(0));
                if w > 0 && h > 0 {
                    return jpeg_dim_count.get(&(w, h)).copied().unwrap_or(0) > 1;
                }
                return total_jpegs > 1;
            }
            false
        })
        .collect()
}

fn check_if_needs_hash(
    conn: &Connection,
    file: &AFile,
    ignore_jpeg_metadata: bool,
) -> Result<bool, String> {
    let mtime = file.modified_at.unwrap_or(0);
    let id = file.id.unwrap();

    let stored: Option<(i64, i64, Option<String>)> = conn
        .query_row(
            "SELECT mtime, file_size, content_hash FROM file_hashes WHERE file_id = ?1",
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    match stored {
        Some((stored_mtime, stored_size, stored_content_hash)) => {
            if stored_mtime != mtime || stored_size != file.size {
                return Ok(true);
            }
            if ignore_jpeg_metadata && is_jpeg_file(file) && stored_content_hash.is_none() {
                return Ok(true);
            }
            Ok(false)
        }
        None => Ok(true),
    }
}

const HASH_WRITE_BATCH_SIZE: usize = 32;

const VALID_FILE_HASH_CONDITION: &str =
    "fh.file_size = a.size AND fh.mtime = COALESCE(a.modified_at, 0)";

enum HashWrite {
    Upsert {
        file_id: i64,
        hash: String,
        content_hash: Option<String>,
        file_size: i64,
        mtime: i64,
        computed_at: i64,
    },
    Delete(i64),
}

fn flush_hash_writes(conn: &mut Connection, writes: &mut Vec<HashWrite>) -> Result<(), String> {
    if writes.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    {
        let mut upsert_stmt = tx
            .prepare_cached(
                "INSERT OR REPLACE INTO file_hashes (file_id, hash, content_hash, file_size, mtime, computed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .map_err(|e| e.to_string())?;
        let mut delete_stmt = tx
            .prepare_cached("DELETE FROM file_hashes WHERE file_id = ?1")
            .map_err(|e| e.to_string())?;

        for write in writes.iter() {
            match write {
                HashWrite::Upsert {
                    file_id,
                    hash,
                    content_hash,
                    file_size,
                    mtime,
                    computed_at,
                } => {
                    upsert_stmt
                        .execute(params![
                            file_id,
                            hash,
                            content_hash,
                            file_size,
                            mtime,
                            computed_at
                        ])
                        .map_err(|e| e.to_string())?;
                }
                HashWrite::Delete(file_id) => {
                    delete_stmt
                        .execute(params![file_id])
                        .map_err(|e| e.to_string())?;
                }
            }
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    writes.clear();
    Ok(())
}

fn compute_blake3_hash(path: &str) -> Result<String, io::Error> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();

    // Read in chunks
    let mut buffer = [0; 65536];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }

    Ok(hasher.finalize().to_hex().to_string())
}

fn extract_exif_orientation(exif_payload: &[u8]) -> Option<u8> {
    if !exif_payload.starts_with(b"Exif\0\0") {
        return None;
    }
    let tiff = &exif_payload[6..];
    if tiff.len() < 8 {
        return None;
    }
    let le = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let read_u16 = |off: usize| -> Option<u16> {
        let slice = tiff.get(off..off + 2)?;
        Some(if le {
            u16::from_le_bytes([slice[0], slice[1]])
        } else {
            u16::from_be_bytes([slice[0], slice[1]])
        })
    };
    let read_u32 = |off: usize| -> Option<u32> {
        let slice = tiff.get(off..off + 4)?;
        Some(if le {
            u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]])
        } else {
            u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]])
        })
    };
    if read_u16(2)? != 42 {
        return None;
    }
    let ifd_off = read_u32(4)? as usize;
    let count = read_u16(ifd_off)? as usize;
    for i in 0..count {
        let entry_off = ifd_off.checked_add(2)?.checked_add(i.checked_mul(12)?)?;
        if entry_off + 12 > tiff.len() {
            break;
        }
        let tag = read_u16(entry_off)?;
        if tag == 0x0112 {
            let field_type = read_u16(entry_off + 2)?;
            let field_count = read_u32(entry_off + 4)?;
            if field_type == 3 && field_count == 1 {
                let val = read_u16(entry_off + 8)?;
                if (1..=8).contains(&val) {
                    return Some(val as u8);
                }
            }
            return None;
        }
    }
    None
}

fn read_exact_hashed<R: Read>(
    reader: &mut R,
    buf: &mut [u8],
    full_hasher: &mut blake3::Hasher,
) -> Result<bool, io::Error> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = reader.read(&mut buf[filled..])?;
        if n == 0 {
            if filled > 0 {
                full_hasher.update(&buf[..filled]);
            }
            return Ok(false);
        }
        filled += n;
    }
    full_hasher.update(buf);
    Ok(true)
}

fn drain_to_hasher<R: Read>(
    reader: &mut R,
    full_hasher: &mut blake3::Hasher,
) -> Result<(), io::Error> {
    let mut buf = [0u8; 65536];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        full_hasher.update(&buf[..n]);
    }
    Ok(())
}

/// Computes both the full-file BLAKE3 hash and (for valid JPEGs) a metadata-agnostic
/// BLAKE3 content hash in a single streaming pass.
///
/// Metadata segments (EXIF, XMP, IPTC, JFIF, COM) are skipped while preserving:
/// - EXIF Orientation (tag 0x0112, defaulting to 1 when absent)
/// - ICC_PROFILE (APP2) and Adobe color transform (APP14)
/// - All JPEG encoding tables (DQT, DHT, DAC, DRI, SOF*) and SOS..EOF image bitstream.
fn compute_jpeg_hashes(path: &str) -> Result<(String, Option<String>), io::Error> {
    let mut reader = BufReader::with_capacity(65536, File::open(path)?);
    let mut full_hasher = blake3::Hasher::new();

    let mut soi = [0u8; 2];
    if !read_exact_hashed(&mut reader, &mut soi, &mut full_hasher)? || soi != [0xFF, 0xD8] {
        drain_to_hasher(&mut reader, &mut full_hasher)?;
        return Ok((full_hasher.finalize().to_hex().to_string(), None));
    }

    let mut kept_segments: Vec<u8> = Vec::with_capacity(4096);
    kept_segments.extend_from_slice(&soi);
    let mut orientation: Option<u8> = None;

    loop {
        let mut byte = [0u8; 1];
        if !read_exact_hashed(&mut reader, &mut byte, &mut full_hasher)? {
            return Ok((full_hasher.finalize().to_hex().to_string(), None));
        }
        if byte[0] != 0xFF {
            drain_to_hasher(&mut reader, &mut full_hasher)?;
            return Ok((full_hasher.finalize().to_hex().to_string(), None));
        }
        let marker = loop {
            if !read_exact_hashed(&mut reader, &mut byte, &mut full_hasher)? {
                return Ok((full_hasher.finalize().to_hex().to_string(), None));
            }
            if byte[0] != 0xFF {
                break byte[0];
            }
        };

        if marker == 0x00 || marker == 0xD9 {
            drain_to_hasher(&mut reader, &mut full_hasher)?;
            return Ok((full_hasher.finalize().to_hex().to_string(), None));
        }

        // Standalone markers without length
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            kept_segments.push(0xFF);
            kept_segments.push(marker);
            continue;
        }

        let mut len_bytes = [0u8; 2];
        if !read_exact_hashed(&mut reader, &mut len_bytes, &mut full_hasher)? {
            return Ok((full_hasher.finalize().to_hex().to_string(), None));
        }
        let seg_len = u16::from_be_bytes(len_bytes) as usize;
        if seg_len < 2 {
            drain_to_hasher(&mut reader, &mut full_hasher)?;
            return Ok((full_hasher.finalize().to_hex().to_string(), None));
        }
        let payload_len = seg_len - 2;
        let mut payload = vec![0u8; payload_len];
        if !read_exact_hashed(&mut reader, &mut payload, &mut full_hasher)? {
            return Ok((full_hasher.finalize().to_hex().to_string(), None));
        }

        if marker == 0xDA {
            // Start of Scan: hash normalized header + SOS + remaining bitstream
            let mut content_hasher = blake3::Hasher::new();
            content_hasher.update(b"lap-jpeg-content-v1:");
            content_hasher.update(&[orientation.unwrap_or(1)]);
            content_hasher.update(&kept_segments);
            content_hasher.update(&[0xFF, marker, len_bytes[0], len_bytes[1]]);
            content_hasher.update(&payload);

            let mut buf = [0u8; 65536];
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                full_hasher.update(&buf[..n]);
                content_hasher.update(&buf[..n]);
            }

            return Ok((
                full_hasher.finalize().to_hex().to_string(),
                Some(content_hasher.finalize().to_hex().to_string()),
            ));
        }

        let keep = match marker {
            0xE1 => {
                if orientation.is_none() && payload.starts_with(b"Exif\0\0") {
                    orientation = extract_exif_orientation(&payload);
                }
                false
            }
            0xE2 => payload.starts_with(b"ICC_PROFILE\0"),
            0xEE => payload.starts_with(b"Adobe"),
            0xE0 | 0xE3..=0xED | 0xEF | 0xFE => false,
            _ => true,
        };
        if keep {
            kept_segments.extend_from_slice(&[0xFF, marker, len_bytes[0], len_bytes[1]]);
            kept_segments.extend_from_slice(&payload);
        }
    }
}

fn rebuild_duplicate_groups(
    conn: &mut Connection,
    scope_file_ids: Option<&[i64]>,
    keep_rules: Option<KeepRules>,
    group_raw_pairs: bool,
    ignore_jpeg_metadata: bool,
) -> Result<(), String> {
    ensure_content_hash_column(conn)?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;

    // Remove existing items and groups to rebuild clean
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS dedup_component_matches (
             file_id INTEGER PRIMARY KEY REFERENCES afiles(id) ON DELETE CASCADE
         );
         DELETE FROM dedup_component_matches;",
    )
    .map_err(|error| error.to_string())?;
    tx.execute("DELETE FROM duplicate_group_items", [])
        .map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM duplicate_groups", [])
        .map_err(|e| e.to_string())?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;

    if let Some(scope_ids) = scope_file_ids {
        tx.execute("DROP TABLE IF EXISTS temp_scope_ids", [])
            .map_err(|e| e.to_string())?;
        tx.execute(
            "CREATE TEMP TABLE temp_scope_ids (file_id INTEGER PRIMARY KEY)",
            [],
        )
        .map_err(|e| e.to_string())?;

        if scope_ids.is_empty() {
            tx.commit().map_err(|e| e.to_string())?;
            return Ok(());
        }

        let mut insert_stmt = tx
            .prepare("INSERT OR IGNORE INTO temp_scope_ids (file_id) VALUES (?1)")
            .map_err(|e| e.to_string())?;
        for file_id in scope_ids {
            insert_stmt
                .execute(params![file_id])
                .map_err(|e| e.to_string())?;
        }
        drop(insert_stmt);
    }

    // Find dups using indexed columns so rebuild stays O(G * log N) on large libraries.
    enum GroupLookup {
        Full(String, i64),
        JpegContent(String),
    }

    let scope_join = if scope_file_ids.is_some() {
        "JOIN temp_scope_ids ts ON ts.file_id = fh.file_id"
    } else {
        ""
    };
    let mut groups_to_insert: Vec<(GroupLookup, String, i64, i64, i64)> = Vec::new();
    if ignore_jpeg_metadata {
        let jpeg_group_query = format!(
            "SELECT fh.content_hash, MAX(a.size), COUNT(a.id) AS cnt, SUM(a.size)
             FROM file_hashes fh
             JOIN afiles a ON a.id = fh.file_id
             {scope_join}
             WHERE fh.content_hash IS NOT NULL AND {VALID_FILE_HASH_CONDITION}
             GROUP BY fh.content_hash
             HAVING cnt > 1"
        );
        let mut stmt = tx.prepare(&jpeg_group_query).map_err(|e| e.to_string())?;
        let jpeg_rows = stmt
            .query_map([], |row| {
                let content_hash: String = row.get(0)?;
                let max_size: i64 = row.get(1)?;
                let count: i64 = row.get(2)?;
                let total_size: i64 = row.get(3)?;
                let key = format!("jpeg:{content_hash}");
                Ok((GroupLookup::JpegContent(content_hash), key, max_size, count, total_size))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        groups_to_insert.extend(jpeg_rows);

        let full_group_query = format!(
            "SELECT fh.hash, fh.file_size, COUNT(a.id) AS cnt, SUM(a.size)
             FROM file_hashes fh
             JOIN afiles a ON a.id = fh.file_id
             {scope_join}
             WHERE fh.content_hash IS NULL AND {VALID_FILE_HASH_CONDITION}
             GROUP BY fh.hash, fh.file_size
             HAVING cnt > 1"
        );
        let mut stmt = tx.prepare(&full_group_query).map_err(|e| e.to_string())?;
        let full_rows = stmt
            .query_map([], |row| {
                let hash: String = row.get(0)?;
                let size: i64 = row.get(1)?;
                let count: i64 = row.get(2)?;
                let total_size: i64 = row.get(3)?;
                let key = format!("file:{hash}:{size}");
                Ok((GroupLookup::Full(hash, size), key, size, count, total_size))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        groups_to_insert.extend(full_rows);
    } else {
        let full_group_query = format!(
            "SELECT fh.hash, fh.file_size, COUNT(a.id) AS cnt, SUM(a.size)
             FROM file_hashes fh
             JOIN afiles a ON a.id = fh.file_id
             {scope_join}
             WHERE {VALID_FILE_HASH_CONDITION}
             GROUP BY fh.hash, fh.file_size
             HAVING cnt > 1"
        );
        let mut stmt = tx.prepare(&full_group_query).map_err(|e| e.to_string())?;
        let full_rows = stmt
            .query_map([], |row| {
                let hash: String = row.get(0)?;
                let size: i64 = row.get(1)?;
                let count: i64 = row.get(2)?;
                let total_size: i64 = row.get(3)?;
                let key = hash.clone();
                Ok((GroupLookup::Full(hash, size), key, size, count, total_size))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        groups_to_insert.extend(full_rows);
    }

    let item_scope_join = if scope_file_ids.is_some() {
        "JOIN temp_scope_ids ts ON ts.file_id = a.id"
    } else {
        ""
    };
    let pair_sql = pair_member_sql(group_raw_pairs);
    let full_item_extra = if ignore_jpeg_metadata {
        " AND fh.content_hash IS NULL"
    } else {
        ""
    };
    let full_item_query = format!(
        "SELECT a.id, a.taken_date, a.created_at, {pair_sql}
         FROM file_hashes fh
         JOIN afiles a ON fh.file_id = a.id
         {item_scope_join}
         WHERE fh.hash = ?1 AND fh.file_size = ?2 AND {VALID_FILE_HASH_CONDITION}{full_item_extra}"
    );
    let jpeg_item_query = format!(
        "SELECT a.id, a.taken_date, a.created_at, {pair_sql}
         FROM file_hashes fh
         JOIN afiles a ON fh.file_id = a.id
         {item_scope_join}
         WHERE fh.content_hash = ?1 AND {VALID_FILE_HASH_CONDITION}"
    );
    let mut full_stmt = tx.prepare(&full_item_query).map_err(|e| e.to_string())?;
    let mut jpeg_stmt = tx.prepare(&jpeg_item_query).map_err(|e| e.to_string())?;

    for (lookup, group_key, max_size, count, total_size) in groups_to_insert {
        // Insert group
        tx.execute(
            "INSERT INTO duplicate_groups (hash, file_size, file_count, total_size, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![group_key, max_size, count, total_size, now],
        )
        .map_err(|e| e.to_string())?;

        let target_group_id = tx.last_insert_rowid();

        let mut keep_candidates: Vec<KeepCandidate> = Vec::new();
        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<(i64, i64, i64, bool)> {
            let id: i64 = row.get(0)?;
            let tk: i64 = row.get(1).unwrap_or(0);
            let ca: i64 = row.get(2).unwrap_or(0);
            Ok((id, tk, ca, row.get(3)?))
        };
        let rows_res: Result<Vec<_>, _> = match &lookup {
            GroupLookup::Full(hash, size) => full_stmt
                .query_map(params![hash, size], map_row)
                .map_err(|e| e.to_string())?
                .collect(),
            GroupLookup::JpegContent(content_hash) => jpeg_stmt
                .query_map(params![content_hash], map_row)
                .map_err(|e| e.to_string())?
                .collect(),
        };
        for (id, tk, ca, is_raw_pair) in rows_res.map_err(|e| e.to_string())? {
            keep_candidates.push(KeepCandidate {
                id,
                is_raw_pair,
                taken_date: tk,
                created_at: ca,
            });
        }

        keep_candidates.sort_by(compare_best_quality);

        let total_candidates = keep_candidates.len() as f64;
        for (i, candidate) in keep_candidates.iter().enumerate() {
            let is_keep = if i == 0 { 1 } else { 0 };
            let score = total_candidates - i as f64;

            tx.execute(
                "INSERT INTO duplicate_group_items (group_id, file_id, is_keep, is_selected, score)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![target_group_id, candidate.id, is_keep, 0, score],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    drop(full_stmt);
    drop(jpeg_stmt);

    // Keep the component match visible after splitting groups into safe deletion sets.
    tx.execute(
        &format!(
            "INSERT OR IGNORE INTO dedup_component_matches(file_id)
         SELECT i.file_id FROM duplicate_group_items i WHERE i.group_id IN (
             SELECT member.group_id FROM duplicate_group_items member
             JOIN afiles a ON a.id = member.file_id WHERE {pair_sql}
         )",
        ),
        [],
    )
    .map_err(|error| error.to_string())?;
    let pair_types = if group_raw_pairs {
        "'live_photo', 'raw_jpeg_pair'"
    } else {
        "'live_photo'"
    };
    split_pair_groups(&tx, pair_types)?;
    if let Some(rules) = keep_rules {
        apply_keep_rules(&tx, None, rules, group_raw_pairs)?;
    }
    retain_companion_group_keeper(&tx, pair_types)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

/// Split primary-file matches by the type and verified content of their companions.
fn split_pair_groups(conn: &Connection, pair_types: &str) -> Result<(), String> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT i.group_id, i.file_id, companion.id, h.hash, a.media_subtype
         FROM duplicate_group_items i
         JOIN afiles a ON a.id = i.file_id
         LEFT JOIN afiles companion ON a.media_subtype IN ({pair_types})
             AND companion.id = a.live_photo_video_id
         LEFT JOIN file_hashes h ON h.file_id = companion.id
             AND h.file_size = companion.size AND h.mtime = COALESCE(companion.modified_at, 0)
         WHERE EXISTS (
             SELECT 1 FROM duplicate_group_items p JOIN afiles raw ON raw.id = p.file_id
             WHERE p.group_id = i.group_id AND raw.media_subtype IN ({pair_types})
         )
         ORDER BY i.group_id, i.score DESC",
        ))
        .map_err(|e| e.to_string())?;
    let mut groups = std::collections::BTreeMap::<i64, Vec<_>>::new();
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (group, file, companion, hash, subtype) = row.map_err(|e| e.to_string())?;
        groups
            .entry(group)
            .or_default()
            .push((file, companion, hash, subtype));
    }
    for (group, members) in groups {
        let mut partitions = Vec::<Vec<i64>>::new();
        let mut by_hash = HashMap::new();
        let mut standalone = Vec::new();
        for (file, companion, hash, subtype) in members {
            if companion.is_none() {
                standalone.push(file);
                continue;
            }
            let index = match hash {
                Some(hash) => *by_hash.entry((subtype, hash)).or_insert(partitions.len()),
                None => partitions.len(),
            };
            if index == partitions.len() {
                partitions.push(Vec::new());
            }
            partitions[index].push(file);
        }
        if partitions.len() <= 1 {
            continue;
        }
        for (index, mut members) in partitions.into_iter().enumerate() {
            let target = if index == 0 {
                members.append(&mut standalone);
                group
            } else {
                conn.execute(
                    "INSERT INTO duplicate_groups(hash,file_size,file_count,total_size,updated_at)
                     SELECT hash || ':' || ?3,file_size,?2,file_size * ?2,updated_at FROM duplicate_groups WHERE id=?1",
                    params![group, members.len(), members[0]],
                ).map_err(|e| e.to_string())?;
                conn.last_insert_rowid()
            };
            for (rank, id) in members.into_iter().enumerate() {
                conn.execute(
                    "UPDATE duplicate_group_items SET group_id=?1, is_keep=?2 WHERE group_id=?3 AND file_id=?4",
                    params![target, rank == 0, group, id],
                ).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

/// Keep one surviving companion as a reference for independently removable copies.
fn retain_companion_group_keeper(conn: &Connection, pair_types: &str) -> Result<(), String> {
    conn.execute_batch(&format!(
        "DROP TABLE IF EXISTS temp_dedup_companion_keepers;
         CREATE TEMP TABLE temp_dedup_companion_keepers AS
         SELECT group_id, file_id FROM (
             SELECT i.group_id, i.file_id,
                 ROW_NUMBER() OVER (PARTITION BY i.group_id ORDER BY i.is_keep DESC, i.score DESC, i.file_id) AS rank
             FROM duplicate_group_items i
             JOIN afiles raw ON raw.live_photo_video_id = i.file_id AND raw.media_subtype IN ({pair_types})
             WHERE NOT EXISTS (SELECT 1 FROM duplicate_group_items r WHERE r.file_id = raw.id AND r.is_keep = 0)
         ) WHERE rank = 1;
         DELETE FROM duplicate_group_items AS i
         WHERE EXISTS (SELECT 1 FROM afiles raw WHERE raw.live_photo_video_id = i.file_id
                       AND raw.media_subtype IN ({pair_types}))
           AND NOT EXISTS (SELECT 1 FROM temp_dedup_companion_keepers k
                           WHERE k.group_id = i.group_id AND k.file_id = i.file_id);
         UPDATE duplicate_group_items AS i
         SET is_keep = EXISTS (SELECT 1 FROM temp_dedup_companion_keepers k
                               WHERE k.group_id = i.group_id AND k.file_id = i.file_id)
         WHERE EXISTS (SELECT 1 FROM temp_dedup_companion_keepers k WHERE k.group_id = i.group_id);
         UPDATE duplicate_group_items
         SET is_keep = 1 WHERE (group_id, file_id) IN (
             SELECT group_id, MIN(file_id) FROM duplicate_group_items
             GROUP BY group_id HAVING MAX(is_keep) = 0
         );
         DELETE FROM duplicate_group_items WHERE group_id IN (
             SELECT group_id FROM duplicate_group_items GROUP BY group_id HAVING COUNT(*) = 1
         );
         DELETE FROM duplicate_groups WHERE id NOT IN (SELECT group_id FROM duplicate_group_items);
         DROP TABLE temp_dedup_companion_keepers;",
    )).map_err(|e| e.to_string())
}

fn compare_best_quality(a: &KeepCandidate, b: &KeepCandidate) -> std::cmp::Ordering {
    b.is_raw_pair
        .cmp(&a.is_raw_pair)
        .then_with(|| (b.taken_date > 0).cmp(&(a.taken_date > 0)))
        .then_with(|| a.created_at.cmp(&b.created_at))
        .then_with(|| a.id.cmp(&b.id))
}

// ----------------------------------------------------------------------------
// Retrieval APIs
// ----------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
pub struct DedupGroup {
    pub id: i64,
    pub hash: String,
    pub file_size: i64,
    pub file_count: i64,
    pub total_size: i64,
    pub reviewed: i32,
    pub updated_at: i64,
    pub has_different_metadata: bool,
    pub items: Vec<DedupGroupItem>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DedupGroupItem {
    pub group_id: i64,
    pub file_id: i64,
    pub is_keep: i32,
    pub is_selected: i32,
    pub score: f64,
    pub can_set_keep: bool,
    pub can_delete: bool,
    pub is_live_photo_companion: bool,
    pub raw_pair_primary_id: Option<i64>,
    pub file: Option<AFile>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DedupOverview {
    pub total_groups: i64,
    pub total_files: i64,
    pub total_reclaimable_bytes: i64,
    pub pair_match_ids: Vec<i64>,
}

pub fn get_overview(group_raw_pairs: bool) -> Result<DedupOverview, String> {
    let mut conn = get_db_conn()?;
    // Consistent snapshot over read-only queries. Deferred keeps the whole overview off
    // the write lock, which the connection-level Immediate default would otherwise take
    // for the duration of every query below.
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Deferred)
        .map_err(|error| error.to_string())?;
    let conn = &tx;
    let total_groups = conn
        .query_row(
            "SELECT COUNT(*) FROM (
            SELECT group_id FROM duplicate_group_items GROUP BY group_id HAVING COUNT(*) > 1
        )",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    let candidates = bulk_duplicate_candidates(conn)?;
    let files = safe_dedup_delete_candidates(conn, candidates, group_raw_pairs, false)?;
    let total_files = files.len() as i64;
    let ids = files
        .into_iter()
        .map(|file| file.file_id)
        .collect::<Vec<_>>();
    let ids = serde_json::to_string(&ids).map_err(|error| error.to_string())?;
    let total_reclaimable_bytes = conn
        .query_row(
            "WITH selected AS (SELECT value AS id FROM json_each(?1)),
         physical AS (
             SELECT id FROM selected
             UNION
             SELECT c.id FROM selected s JOIN afiles a ON a.id = s.id
             JOIN afiles c ON c.id = a.live_photo_video_id
             JOIN afolders f ON f.id = c.folder_id
             WHERE ?2 OR a.media_subtype IS NOT 'raw_jpeg_pair'
         )
         SELECT COALESCE(SUM(a.size), 0) FROM physical p JOIN afiles a ON a.id = p.id",
            params![ids, group_raw_pairs],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;

    let has_pair_matches: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'dedup_component_matches')",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    let pair_match_ids = if has_pair_matches {
        let mut stmt = conn.prepare(
            "WITH eligible AS (
                 SELECT m.file_id, h.hash, h.file_size FROM dedup_component_matches m
                 JOIN afiles f ON f.id = m.file_id
                 JOIN file_hashes h ON h.file_id = f.id
                     AND h.file_size = f.size AND h.mtime = COALESCE(f.modified_at, 0)
             ), matched AS (
                 SELECT e.file_id FROM eligible e
                 JOIN (SELECT hash, file_size FROM eligible GROUP BY hash, file_size HAVING COUNT(*) > 1) g
                 ON e.hash = g.hash AND e.file_size = g.file_size
             )
             SELECT a.id FROM matched m JOIN afiles a ON a.id = m.file_id
             WHERE a.live_photo_video_id IS NOT NULL AND a.media_subtype IN ('live_photo', 'raw_jpeg_pair')
             UNION
             SELECT a.id FROM matched m JOIN afiles a ON a.live_photo_video_id = m.file_id
             WHERE a.media_subtype IN ('live_photo', 'raw_jpeg_pair')",
        ).map_err(|error| error.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get(0))
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?
    } else {
        Vec::new()
    };
    Ok(DedupOverview {
        total_groups,
        total_files,
        total_reclaimable_bytes,
        pair_match_ids,
    })
}

pub fn list_groups(
    page: u32,
    page_size: u32,
    sort_by: &str,
    filter: &str,
    group_raw_pairs: bool,
) -> Result<Vec<DedupGroup>, String> {
    let conn = get_db_conn()?;
    list_groups_with_conn(&conn, page, page_size, sort_by, filter, group_raw_pairs)
}

fn list_groups_with_conn(
    conn: &Connection,
    page: u32,
    page_size: u32,
    sort_by: &str,
    filter: &str,
    group_raw_pairs: bool,
) -> Result<Vec<DedupGroup>, String> {
    let offset = (page.saturating_sub(1)) * page_size;

    let order_clause = match sort_by {
        "size_desc" => "cur_size DESC",
        "size_asc" => "cur_size ASC",
        "count_desc" => "cur_count DESC",
        "count_asc" => "cur_count ASC",
        _ => "cur_size DESC",
    };

    let filter_clause = match filter {
        "unreviewed" => {
            "WHERE reviewed = 0 AND (SELECT COUNT(*) FROM duplicate_group_items WHERE group_id = duplicate_groups.id) > 1"
        }
        "reviewed" => {
            "WHERE reviewed = 1 AND (SELECT COUNT(*) FROM duplicate_group_items WHERE group_id = duplicate_groups.id) > 1"
        }
        _ => {
            "WHERE (SELECT COUNT(*) FROM duplicate_group_items WHERE group_id = duplicate_groups.id) > 1"
        }
    };

    let query = format!(
        "SELECT id, hash, file_size, 
                (SELECT COUNT(*) FROM duplicate_group_items WHERE group_id = duplicate_groups.id) as cur_count,
                COALESCE((SELECT SUM(a.size) FROM duplicate_group_items dgi JOIN afiles a ON a.id = dgi.file_id WHERE dgi.group_id = duplicate_groups.id), 0) as cur_size,
                reviewed, updated_at,
                COALESCE((
                    SELECT MIN(a.size) != MAX(a.size) OR COUNT(DISTINCT fh.hash) > 1
                    FROM duplicate_group_items dgi
                    JOIN afiles a ON a.id = dgi.file_id
                    LEFT JOIN file_hashes fh
                      ON fh.file_id = a.id
                     AND {VALID_FILE_HASH_CONDITION}
                    WHERE dgi.group_id = duplicate_groups.id
                ), 0) as diff_meta
         FROM duplicate_groups
         {}
         ORDER BY {}
         {}",
        filter_clause,
        order_clause,
        if page_size == 0 { "" } else { "LIMIT ?1 OFFSET ?2" }
    );

    let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
    let query_params = if page_size == 0 {
        Vec::new()
    } else {
        vec![page_size, offset]
    };
    let groups_iter = stmt
        .query_map(rusqlite::params_from_iter(query_params), |row| {
            Ok(DedupGroup {
                id: row.get(0)?,
                hash: row.get(1)?,
                file_size: row.get(2)?,
                file_count: row.get(3)?,
                total_size: row.get(4)?,
                reviewed: row.get(5)?,
                updated_at: row.get(6)?,
                has_different_metadata: row.get::<_, i64>(7).unwrap_or(0) != 0,
                items: Vec::new(),
            })
        })
        .map_err(|e| e.to_string())?;

    let protected_ids = protected_pair_delete_ids(&conn, group_raw_pairs)?;
    let mut groups = Vec::new();
    for g in groups_iter {
        if let Ok(mut group) = g {
            // Fetch items
            group.items = get_group_items(&conn, group.id, group_raw_pairs, &protected_ids)?;
            groups.push(group);
        }
    }

    Ok(groups)
}

pub fn group_items(group_id: i64, group_raw_pairs: bool) -> Result<Vec<DedupGroupItem>, String> {
    let conn = get_db_conn()?;
    let protected_ids = protected_pair_delete_ids(&conn, group_raw_pairs)?;
    get_group_items(&conn, group_id, group_raw_pairs, &protected_ids)
}

fn get_group_items(
    conn: &Connection,
    group_id: i64,
    group_raw_pairs: bool,
    protected_ids: &HashSet<i64>,
) -> Result<Vec<DedupGroupItem>, String> {
    let keep_locked = pair_keep_locked(conn, group_id, group_raw_pairs)?;
    let mut stmt = conn
        .prepare(
            "SELECT group_id, file_id, is_keep, is_selected, score,
                    EXISTS (SELECT 1 FROM afiles still WHERE still.media_subtype = 'live_photo'
                            AND still.live_photo_video_id = item.file_id),
                    (SELECT raw.id FROM afiles raw WHERE raw.media_subtype = 'raw_jpeg_pair'
                            AND raw.live_photo_video_id = item.file_id ORDER BY raw.id LIMIT 1)
         FROM duplicate_group_items item
         WHERE group_id = ?1
         ORDER BY is_keep DESC, score DESC",
        )
        .map_err(|e| e.to_string())?;

    let iter = stmt
        .query_map(params![group_id], |row| {
            Ok(DedupGroupItem {
                group_id: row.get(0)?,
                file_id: row.get(1)?,
                is_keep: row.get(2)?,
                is_selected: row.get(3)?,
                score: row.get(4)?,
                can_set_keep: !keep_locked,
                can_delete: false,
                is_live_photo_companion: row.get(5)?,
                raw_pair_primary_id: row.get(6)?,
                file: None, // Will populate shortly
            })
        })
        .map_err(|e| e.to_string())?;

    let items = iter.filter_map(Result::ok).collect();
    populate_group_item_files(
        conn,
        items,
        group_id,
        group_raw_pairs,
        keep_locked,
        protected_ids,
        AFile::get_files_by_ids,
    )
}

fn populate_group_item_files<F>(
    conn: &Connection,
    mut items: Vec<DedupGroupItem>,
    group_id: i64,
    group_raw_pairs: bool,
    keep_locked: bool,
    protected_ids: &HashSet<i64>,
    file_lookup: F,
) -> Result<Vec<DedupGroupItem>, String>
where
    F: FnOnce(&[i64]) -> Result<Vec<AFile>, String>,
{
    let ids = items.iter().map(|item| item.file_id).collect::<Vec<_>>();
    let Ok(files) = file_lookup(&ids) else {
        // Preserve the previous best-effort behavior: metadata errors leave the
        // group rows present with their default file/deletion state.
        return Ok(items);
    };
    let mut files_by_id = files
        .into_iter()
        .filter_map(|file| file.id.map(|id| (id, file)))
        .collect::<HashMap<_, _>>();

    for item in &mut items {
        let Some(file_info) = files_by_id.remove(&item.file_id) else {
            // A stale group reference does not prevent other files from loading.
            continue;
        };
        let subtype = file_info.media_subtype.as_deref();
        let grouped =
            subtype == Some("live_photo") || (group_raw_pairs && subtype == Some("raw_jpeg_pair"));
        item.can_delete = !protected_ids.contains(&item.file_id)
            && (!grouped || pair_has_exact_keep(conn, item.file_id, group_raw_pairs, false)?);
        if keep_locked && grouped {
            item.can_set_keep =
                pair_can_replace_keep(conn, group_id, item.file_id, group_raw_pairs)?;
        }
        item.file = Some(file_info);
    }

    Ok(items)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeepRules {
    pub folder_ids: Vec<i64>,
    pub prefer_format: PreferredFormat,
    pub preferred_date: PreferredDate,
    #[serde(default)]
    pub preferred_size: PreferredSize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PreferredFormat {
    Ignore,
    Raw,
    JpegHeic,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PreferredSize {
    Ignore,
    #[default]
    LargestDimensions,
    SmallestDimensions,
    LargestFileSize,
    SmallestFileSize,
}

impl PreferredSize {
    fn sort_key(&self, candidate: &RuleCandidate) -> (bool, i64) {
        let amount = match self {
            Self::Ignore => return (false, 0),
            Self::LargestDimensions | Self::SmallestDimensions => candidate
                .width
                .max(0)
                .saturating_mul(candidate.height.max(0)),
            Self::LargestFileSize | Self::SmallestFileSize => candidate.file_size,
        };
        if amount <= 0 {
            return (true, 0);
        }
        let rank = if matches!(self, Self::LargestDimensions | Self::LargestFileSize) {
            -amount
        } else {
            amount
        };
        (false, rank)
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PreferredDate {
    CreatedEarliest,
    CreatedLatest,
    ModifiedEarliest,
    ModifiedLatest,
}

impl PreferredDate {
    fn sort_key(self, candidate: &RuleCandidate) -> Option<i64> {
        let timestamp = match self {
            Self::CreatedEarliest | Self::CreatedLatest => candidate.created_at,
            Self::ModifiedEarliest | Self::ModifiedLatest => candidate.modified_at,
        };
        if timestamp <= 0 {
            return None;
        }
        Some(match self {
            Self::CreatedLatest | Self::ModifiedLatest => -timestamp,
            _ => timestamp,
        })
    }
}

struct RuleCandidate {
    group_id: i64,
    is_raw_pair: bool,
    file_id: i64,
    is_keep: i64,
    path: String,
    file_type: i64,
    format_label: Option<String>,
    width: i64,
    height: i64,
    created_at: i64,
    modified_at: i64,
    file_size: i64,
}

impl RuleCandidate {
    fn matches_format(&self, format: &PreferredFormat) -> bool {
        match format {
            PreferredFormat::Ignore => false,
            PreferredFormat::Raw => self.file_type == 3,
            PreferredFormat::JpegHeic if self.file_type == 1 => {
                match self.format_label.as_deref() {
                    Some(label) if !label.is_empty() => {
                        ["JPG", "JPEG", "JPE", "JFIF", "HEIC", "HEIF", "HIF"]
                            .iter()
                            .any(|format| label.eq_ignore_ascii_case(format))
                    }
                    _ => {
                        crate::t_image::is_jpeg_path(&self.path)
                            || crate::t_image::is_heic_path(&self.path)
                    }
                }
            }
            PreferredFormat::JpegHeic => false,
        }
    }
}

fn folder_contains_file(folder: &str, path: &str) -> bool {
    let normalize = |value: &str| {
        let value = value.replace('\\', "/");
        if cfg!(windows) {
            value.to_lowercase()
        } else {
            value
        }
    };
    let folder = normalize(folder);
    if folder.is_empty() {
        return false;
    }
    let path = normalize(path);
    path.strip_prefix(folder.trim_end_matches('/'))
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Re-select KEEP within existing groups only; no file or catalog metadata changes.
#[cfg(test)]
fn apply_keep_rules_on(
    conn: &Connection,
    similar_scope: Option<&str>,
    rules: KeepRules,
) -> Result<usize, String> {
    apply_keep_rules(conn, similar_scope, rules, similar_scope.is_none())
}

pub(crate) fn apply_keep_rules(
    conn: &Connection,
    similar_scope: Option<&str>,
    rules: KeepRules,
    group_raw_pairs: bool,
) -> Result<usize, String> {
    if similar_scope == Some("") {
        return Err("Missing similar result scope".into());
    }
    let mut preferred_paths = Vec::with_capacity(rules.folder_ids.len());
    if !rules.folder_ids.is_empty() {
        let mut stmt = conn
            .prepare("SELECT path FROM afolders WHERE id = ?1")
            .map_err(|e| e.to_string())?;
        for id in &rules.folder_ids {
            if let Some(path) = stmt
                .query_row([id], |row| row.get::<_, String>(0))
                .optional()
                .map_err(|e| e.to_string())?
            {
                preferred_paths.push(path);
            }
        }
    }
    let (items, groups, scope) = if similar_scope.is_some() {
        (
            "similarity_group_items",
            "similarity_groups",
            " JOIN similarity_scans s ON s.id=g.scan_id WHERE s.scope_key=?1",
        )
    } else {
        (
            "duplicate_group_items",
            "duplicate_groups",
            " WHERE ?1 = ''",
        )
    };
    let pair_sql = pair_member_sql(group_raw_pairs);
    let sql = format!(
        "SELECT i.group_id, i.file_id, i.is_keep, f.path || '/' || a.name, a.file_type, COALESCE(a.width,0), COALESCE(a.height,0), COALESCE(a.created_at,0), ({pair_sql}), a.format_label, COALESCE(a.modified_at,0), COALESCE(a.size,0) FROM {items} i JOIN {groups} g ON g.id=i.group_id JOIN afiles a ON a.id=i.file_id JOIN afolders f ON f.id=a.folder_id{scope} ORDER BY i.group_id, i.file_id"
    );
    let rows = {
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let result = stmt
            .query_map([similar_scope.unwrap_or("")], |r| {
                Ok(RuleCandidate {
                    group_id: r.get(0)?,
                    file_id: r.get(1)?,
                    is_keep: r.get(2)?,
                    path: r.get(3)?,
                    file_type: r.get(4)?,
                    width: r.get(5)?,
                    height: r.get(6)?,
                    created_at: r.get(7)?,
                    is_raw_pair: r.get(8)?,
                    format_label: r.get(9)?,
                    modified_at: r.get(10)?,
                    file_size: r.get(11)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        result
    };
    let mut grouped = std::collections::BTreeMap::new();
    for row in rows {
        grouped
            .entry(row.group_id)
            .or_insert_with(Vec::new)
            .push(row);
    }
    let folder_rank = |path: &str| {
        preferred_paths
            .iter()
            .position(|folder| folder_contains_file(folder, path))
            .unwrap_or(usize::MAX)
    };
    let mut changed = 0;
    for (group, mut candidates) in grouped {
        if candidates.len() < 2 {
            continue;
        }
        let similar = similar_scope.is_some();
        let rank = |candidate: &RuleCandidate| {
            let preferred_format = similar && candidate.matches_format(&rules.prefer_format);
            let size_rank = if similar
                || matches!(
                    rules.preferred_size,
                    PreferredSize::LargestFileSize | PreferredSize::SmallestFileSize
                )
            {
                rules.preferred_size.sort_key(candidate)
            } else {
                (false, 0)
            };
            (
                std::cmp::Reverse(candidate.is_raw_pair),
                folder_rank(&candidate.path),
                std::cmp::Reverse(preferred_format),
                size_rank,
            )
        };
        candidates.sort_by_cached_key(rank);
        let best_rank = rank(&candidates[0]);
        let tied =
            &candidates[..candidates.partition_point(|candidate| rank(candidate) == best_rank)];
        // The preferred date only breaks ties; files without a usable timestamp
        // rank last instead of disabling the rule for the whole tie.
        let winner = tied
            .iter()
            .min_by_key(|candidate| {
                let time = rules.preferred_date.sort_key(candidate);
                (
                    time.is_none(),
                    time.unwrap_or(0),
                    std::cmp::Reverse(candidate.is_keep),
                )
            })
            .unwrap();
        if winner.is_keep == 1 {
            continue;
        }
        let winner = winner.file_id;
        conn.execute(&format!("UPDATE {items} SET is_keep=CASE WHEN file_id=?2 THEN 1 ELSE 0 END WHERE group_id=?1"), params![group,winner]).map_err(|e| e.to_string())?;
        if similar_scope.is_some() {
            conn.execute(
                "UPDATE similarity_groups SET representative_file_id=?2 WHERE id=?1",
                params![group, winner],
            )
            .map_err(|e| e.to_string())?;
        }
        changed += 1;
    }
    Ok(changed)
}

fn pair_keep_locked(
    conn: &Connection,
    group_id: i64,
    group_raw_pairs: bool,
) -> Result<bool, String> {
    conn.query_row(
        &format!(
            "SELECT EXISTS (SELECT 1 FROM duplicate_group_items i JOIN afiles a ON a.id = i.file_id
         WHERE i.group_id = ?1 AND i.is_keep = 1 AND (({LIVE_PHOTO_MEMBER_SQL})
            OR (?2 AND a.media_subtype IS 'raw_jpeg_pair' AND EXISTS
                (SELECT 1 FROM afiles jpeg WHERE jpeg.id = a.live_photo_video_id))))"
        ),
        params![group_id, group_raw_pairs],
        |row| row.get(0),
    )
    .map_err(|e| e.to_string())
}

pub fn set_keep(group_id: i64, file_id: i64, group_raw_pairs: bool) -> Result<(), String> {
    let mut conn = get_db_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;

    if pair_keep_locked(&tx, group_id, group_raw_pairs)?
        && !pair_can_replace_keep(&tx, group_id, file_id, group_raw_pairs)?
    {
        return Err("The complete RAW pair must be kept".into());
    }

    // Clear is_keep for everyone in the group
    tx.execute(
        "UPDATE duplicate_group_items SET is_keep = 0 WHERE group_id = ?1",
        params![group_id],
    )
    .map_err(|e| e.to_string())?;

    // Set the target
    let changed = tx
        .execute(
            "UPDATE duplicate_group_items SET is_keep = 1 WHERE group_id = ?1 AND file_id = ?2",
            params![group_id, file_id],
        )
        .map_err(|e| e.to_string())?;

    if changed == 0 {
        return Err("Item not found in group".into());
    }

    // Mark group as reviewed
    tx.execute(
        "UPDATE duplicate_groups SET reviewed = 1 WHERE id = ?1",
        params![group_id],
    )
    .map_err(|e| e.to_string())?;

    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

/// A paired companion is deleted through its RAW. Older scan results can
/// still mark the companion KEEP independently, so protect its RAW as well.
fn raw_pair_protected_delete_ids(conn: &Connection) -> Result<HashSet<i64>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT live_photo_video_id FROM afiles
             WHERE media_subtype = 'raw_jpeg_pair' AND live_photo_video_id IS NOT NULL
             UNION
             SELECT raw.id FROM afiles raw
             JOIN duplicate_group_items keep ON keep.file_id = raw.live_photo_video_id
             WHERE raw.media_subtype = 'raw_jpeg_pair' AND keep.is_keep = 1
             UNION
             SELECT raw.id FROM afiles raw JOIN afiles still ON still.id = raw.live_photo_video_id
             WHERE raw.media_subtype = 'raw_jpeg_pair' AND still.media_subtype = 'live_photo'",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<HashSet<_>, _>>()
        .map_err(|e| e.to_string())
}

// Without the hint the planner scans the whole afiles table (hundreds of MB) to
// build a set that is usually empty; the live_photo_video_id index covers exactly
// the rows the predicate keeps. The index is created on every schema path.
const LIVE_PHOTO_COMPANION_IDS_SQL: &str = "SELECT live_photo_video_id FROM afiles \
     INDEXED BY idx_afiles_live_photo_video_id
     WHERE media_subtype = 'live_photo' AND live_photo_video_id IS NOT NULL";

fn protected_pair_delete_ids(
    conn: &Connection,
    group_raw_pairs: bool,
) -> Result<HashSet<i64>, String> {
    let mut protected_ids = if group_raw_pairs {
        raw_pair_protected_delete_ids(conn)?
    } else {
        HashSet::new()
    };
    {
        let mut stmt = conn
            .prepare(LIVE_PHOTO_COMPANION_IDS_SQL)
            .map_err(|error| error.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(|error| error.to_string())?;
        for id in rows {
            protected_ids.insert(id.map_err(|error| error.to_string())?);
        }
    }
    Ok(protected_ids)
}

fn pair_has_exact_keep(
    conn: &Connection,
    file_id: i64,
    raw_pairs: bool,
    similar: bool,
) -> Result<bool, String> {
    pair_has_exact_keep_in_group(conn, file_id, raw_pairs, similar, None)
}

fn pair_can_replace_keep(
    conn: &Connection,
    group_id: i64,
    file_id: i64,
    raw_pairs: bool,
) -> Result<bool, String> {
    let complete_pair: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM afiles a JOIN afiles companion ON companion.id=a.live_photo_video_id
          WHERE a.id=?1 AND (a.media_subtype='live_photo' OR (?2 AND a.media_subtype='raw_jpeg_pair')))",
        params![file_id, raw_pairs], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    Ok(complete_pair
        && pair_has_exact_keep_in_group(conn, file_id, raw_pairs, false, Some(group_id))?)
}

fn pair_has_exact_keep_in_group(
    conn: &Connection,
    file_id: i64,
    raw_pairs: bool,
    similar: bool,
    group_id: Option<i64>,
) -> Result<bool, String> {
    let mut stmt = conn.prepare_cached(
        "SELECT NOT EXISTS (
             SELECT 1 FROM afiles raw
             JOIN afiles jpeg ON jpeg.id = raw.live_photo_video_id
             WHERE raw.id = ?1 AND (raw.media_subtype = 'live_photo' OR (?2 AND NOT ?3 AND raw.media_subtype = 'raw_jpeg_pair'))
               AND NOT EXISTS (
                   SELECT 1 FROM duplicate_group_items dup
                   JOIN duplicate_group_items keep ON keep.group_id = dup.group_id AND keep.is_keep = 1
                   JOIN afiles kept_raw ON kept_raw.id = keep.file_id AND kept_raw.media_subtype = raw.media_subtype
                   JOIN afiles kept_jpeg ON kept_jpeg.id = kept_raw.live_photo_video_id
                   JOIN file_hashes h ON h.file_id = jpeg.id AND h.file_size = jpeg.size
                       AND h.mtime = COALESCE(jpeg.modified_at, 0)
                   JOIN file_hashes kh ON kh.file_id = kept_jpeg.id AND kh.file_size = kept_jpeg.size
                       AND kh.mtime = COALESCE(kept_jpeg.modified_at, 0)
                   JOIN file_hashes r ON r.file_id = raw.id AND r.file_size = raw.size
                       AND r.mtime = COALESCE(raw.modified_at, 0)
                   JOIN file_hashes kr ON kr.file_id = kept_raw.id AND kr.file_size = kept_raw.size
                       AND kr.mtime = COALESCE(kept_raw.modified_at, 0)
                   WHERE dup.file_id = raw.id AND (?4 IS NULL OR dup.group_id = ?4)
                     AND h.hash = kh.hash AND h.file_size = kh.file_size
                     AND r.hash = kr.hash AND r.file_size = kr.file_size
               )
         )",
    ).map_err(|e| e.to_string())?;
    stmt.query_row(params![file_id, raw_pairs, similar, group_id], |row| {
        row.get(0)
    })
    .map_err(|e| e.to_string())
}

#[cfg(test)]
fn raw_pair_has_exact_keep(conn: &Connection, file_id: i64) -> Result<bool, String> {
    pair_has_exact_keep(conn, file_id, true, false)
}

fn bulk_duplicate_candidates(
    conn: &Connection,
) -> Result<Vec<crate::t_cmds::BatchDeleteFile>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT a.id, f.path || '/' || a.name
         FROM duplicate_group_items dgi
         JOIN afiles a ON dgi.file_id = a.id
         JOIN afolders f ON a.folder_id = f.id
         WHERE dgi.is_keep = 0
           AND EXISTS (SELECT 1 FROM duplicate_group_items k
                       WHERE k.group_id = dgi.group_id AND k.is_keep = 1)",
        )
        .map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(crate::t_cmds::BatchDeleteFile {
                file_id: row.get(0)?,
                file_path: row.get(1)?,
            })
        })
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

pub(crate) fn safe_dedup_delete_candidates(
    conn: &Connection,
    mut files: Vec<crate::t_cmds::BatchDeleteFile>,
    group_raw_pairs: bool,
    similar: bool,
) -> Result<Vec<crate::t_cmds::BatchDeleteFile>, String> {
    files.sort_unstable_by_key(|file| file.file_id);
    files.dedup_by_key(|file| file.file_id);
    if files.is_empty() {
        return Ok(files);
    }
    let protected_ids = protected_pair_delete_ids(conn, group_raw_pairs)?;
    let ids = files.iter().map(|file| file.file_id).collect::<Vec<_>>();
    let ids = serde_json::to_string(&ids).map_err(|error| error.to_string())?;
    let mut stmt = conn.prepare(
        "SELECT a.id FROM json_each(?1) s JOIN afiles a ON a.id = s.value
         WHERE a.media_subtype = 'live_photo' OR (?2 AND NOT ?3 AND a.media_subtype = 'raw_jpeg_pair')",
    ).map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map(params![ids, group_raw_pairs, similar], |row| {
            row.get::<_, i64>(0)
        })
        .map_err(|error| error.to_string())?;
    let primaries = rows
        .collect::<Result<HashSet<_>, _>>()
        .map_err(|error| error.to_string())?;
    let mut safe = Vec::with_capacity(files.len());
    for file in files {
        if !protected_ids.contains(&file.file_id)
            && (!primaries.contains(&file.file_id)
                || pair_has_exact_keep(conn, file.file_id, group_raw_pairs, similar)?)
        {
            safe.push(file);
        }
    }
    Ok(safe)
}

fn delete_preview(
    conn: &Connection,
    files: &[crate::t_cmds::BatchDeleteFile],
    group_raw_pairs: bool,
) -> Result<(DedupDeletePreview, HashMap<i64, Vec<(i64, String)>>), String> {
    let mut stmt = conn
        .prepare(
            "SELECT a.size, a.media_subtype, c.id, f.path || '/' || c.name, c.size
         FROM afiles a
         LEFT JOIN afiles c ON c.id = a.live_photo_video_id
         LEFT JOIN afolders f ON f.id = c.folder_id
         WHERE a.id = ?1",
        )
        .map_err(|e| e.to_string())?;
    let mut components = HashMap::new();
    let mut bytes = 0i64;
    let mut raw_companion_count = 0;
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[u8::from(group_raw_pairs)]);
    let primary_ids: HashSet<_> = files.iter().map(|file| file.file_id).collect();
    let mut seen_components = HashSet::new();
    for file in files {
        let (size, subtype, id, path, companion_size) = stmt
            .query_row([file.file_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        bytes = bytes.saturating_add(size);
        hasher.update(&[0]);
        hasher.update(&file.file_id.to_le_bytes());
        hasher.update(&size.to_le_bytes());
        hasher.update(blake3::hash(file.file_path.as_bytes()).as_bytes());
        let is_raw_pair = subtype.as_deref() == Some("raw_jpeg_pair");
        if let (Some(id), Some(path)) = (id, path) {
            if (!is_raw_pair || group_raw_pairs)
                && !primary_ids.contains(&id)
                && seen_components.insert(id)
            {
                hasher.update(&[1]);
                hasher.update(&id.to_le_bytes());
                hasher.update(&companion_size.unwrap_or(0).to_le_bytes());
                hasher.update(blake3::hash(path.as_bytes()).as_bytes());
                bytes = bytes.saturating_add(companion_size.unwrap_or(0));
                raw_companion_count += usize::from(is_raw_pair);
                components.insert(file.file_id, vec![(id, path)]);
            }
        }
    }
    Ok((
        DedupDeletePreview {
            token: hasher.finalize().to_hex().to_string(),
            item_count: files.len(),
            raw_companion_count,
            file_count: files.len() + components.values().map(Vec::len).sum::<usize>(),
            preview_file_ids: files.iter().take(5).map(|file| file.file_id).collect(),
            bytes,
        },
        components,
    ))
}

pub(crate) fn similar_delete_candidates(
    conn: &Connection,
    group_id: i64,
    ids: &[i64],
    group_raw_pairs: bool,
) -> Result<Vec<crate::t_cmds::BatchDeleteFile>, String> {
    let mut stmt = conn.prepare(
        "SELECT a.id, f.path || '/' || a.name
         FROM similarity_group_items item
         JOIN similarity_groups g ON g.id = item.group_id
         JOIN afiles a ON a.id = item.file_id
         JOIN afolders f ON f.id = a.folder_id
         WHERE item.group_id = ?1 AND item.file_id = ?2 AND item.is_keep = 0
           AND EXISTS (SELECT 1 FROM similarity_group_items k
                       WHERE k.group_id = item.group_id AND k.is_keep = 1)
           AND NOT EXISTS (
               SELECT 1 FROM similarity_group_items k
               JOIN similarity_groups kg ON kg.id = k.group_id
               WHERE kg.scan_id = g.scan_id AND k.is_keep = 1
                 AND (k.file_id = a.id OR
                      (?3 AND a.media_subtype = 'raw_jpeg_pair' AND k.file_id = a.live_photo_video_id))
           )",
    ).map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    let mut seen_ids = HashSet::new();
    for &id in ids {
        if !seen_ids.insert(id) {
            continue;
        }
        let rows = stmt
            .query_map(params![group_id, id, group_raw_pairs], |row| {
                Ok(crate::t_cmds::BatchDeleteFile {
                    file_id: row.get(0)?,
                    file_path: row.get(1)?,
                })
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            files.push(row.map_err(|e| e.to_string())?);
        }
    }
    Ok(files)
}

pub fn delete(request: DedupDeleteRequest) -> Result<DedupDeleteResult, String> {
    let mut conn = get_db_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;

    let mut files_to_delete: Vec<crate::t_cmds::BatchDeleteFile> = Vec::new();
    let mut similar_requested_count = None;

    if let Some(group_id) = request.similar_group_id {
        if request.delete_all || request.group_ids.is_some() {
            return Err("Invalid similar dedup delete request".to_string());
        }
        let ids = request
            .file_ids
            .as_deref()
            .ok_or("Missing similar dedup file IDs")?;
        similar_requested_count = Some(ids.iter().collect::<HashSet<_>>().len());
        files_to_delete = similar_delete_candidates(&tx, group_id, ids, request.group_raw_pairs)?;
    } else if request.delete_all {
        files_to_delete = bulk_duplicate_candidates(&tx)?;
    } else if let Some(ids) = request.file_ids {
        let mut stmt = tx
            .prepare(
                "SELECT a.id, f.path || '/' || a.name
                 FROM duplicate_group_items dgi
                 JOIN afiles a ON dgi.file_id = a.id
                 JOIN afolders f ON a.folder_id = f.id
                 WHERE dgi.file_id = ?1 AND dgi.is_keep = 0
                   AND EXISTS (SELECT 1 FROM duplicate_group_items k
                               WHERE k.group_id = dgi.group_id AND k.is_keep = 1)",
            )
            .map_err(|e| e.to_string())?;
        for id in ids {
            let mut iter = stmt
                .query_map(params![id], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(|e| e.to_string())?;
            for row in &mut iter {
                let (file_id, file_path) = row.map_err(|e| e.to_string())?;
                files_to_delete.push(crate::t_cmds::BatchDeleteFile { file_id, file_path });
            }
        }
    } else if let Some(gids) = request.group_ids {
        for gid in gids {
            let mut stmt = tx
                .prepare(
                    "SELECT a.id, f.path || '/' || a.name
                    FROM duplicate_group_items dgi
                    JOIN afiles a ON dgi.file_id = a.id
                    JOIN afolders f ON a.folder_id = f.id
                    WHERE dgi.group_id = ?1 AND dgi.is_keep = 0 AND dgi.is_selected = 1",
                )
                .map_err(|e| e.to_string())?;

            let mut iter = stmt
                .query_map(params![gid], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(|e| e.to_string())?;
            for row in &mut iter {
                let (file_id, file_path) = row.map_err(|e| e.to_string())?;
                files_to_delete.push(crate::t_cmds::BatchDeleteFile { file_id, file_path });
            }
        }
    } else {
        let mut stmt = tx
            .prepare(
                "SELECT a.id, f.path || '/' || a.name
                 FROM duplicate_group_items dgi
                 JOIN afiles a ON dgi.file_id = a.id
                 JOIN afolders f ON a.folder_id = f.id
                 WHERE dgi.is_keep = 0 AND dgi.is_selected = 1",
            )
            .map_err(|e| e.to_string())?;
        let mut iter = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| e.to_string())?;
        for row in &mut iter {
            let (file_id, file_path) = row.map_err(|e| e.to_string())?;
            files_to_delete.push(crate::t_cmds::BatchDeleteFile { file_id, file_path });
        }
    }

    files_to_delete.sort_unstable_by_key(|file| file.file_id);
    files_to_delete.dedup_by_key(|file| file.file_id);
    let requested_count = similar_requested_count.unwrap_or(files_to_delete.len());
    let files_to_delete = safe_dedup_delete_candidates(
        &tx,
        files_to_delete,
        request.group_raw_pairs,
        request.similar_group_id.is_some(),
    )?;
    let skipped_count = requested_count - files_to_delete.len();
    let (preview, components) = delete_preview(&tx, &files_to_delete, request.group_raw_pairs)?;
    if request.preview {
        return Ok(DedupDeleteResult {
            deleted_file_ids: Vec::new(),
            affected_folder_paths: Vec::new(),
            deleted_count: 0,
            failed_count: skipped_count,
            errors: Vec::new(),
            trash_failed_file_ids: Vec::new(),
            preview: Some(preview),
        });
    }
    if request.plan_token.as_deref() != Some(preview.token.as_str()) {
        return Err("dedup_plan_changed: Open the confirmation again.".into());
    }
    tx.commit().map_err(|e| e.to_string())?;

    let candidate_ids: HashSet<i64> = files_to_delete.iter().map(|file| file.file_id).collect();
    let source_folders: Vec<(i64, String)> = files_to_delete
        .iter()
        .filter_map(|file| {
            file.file_path
                .rsplit_once('/')
                .map(|(folder, _)| (file.file_id, folder.to_string()))
        })
        .collect();
    let delete_result = crate::t_cmds::delete_files_with_components(
        files_to_delete,
        request.permanently,
        request.group_raw_pairs,
        Some(components),
    )?;
    let deleted_ids: HashSet<i64> = delete_result.deleted_file_ids.iter().copied().collect();
    let affected_folder_paths = source_folders
        .into_iter()
        .filter_map(|(id, path)| deleted_ids.contains(&id).then_some(path))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let deleted_count = delete_result
        .deleted_file_ids
        .iter()
        .filter(|file_id| candidate_ids.contains(file_id))
        .count();
    let deleted_file_ids = if request.delete_all {
        Vec::new()
    } else {
        delete_result.deleted_file_ids
    };
    let mut failures: Vec<String> = Vec::new();

    // Clean up empty groups. Report cleanup errors without hiding earlier partial deletes.
    match get_db_conn() {
        Ok(conn) => {
            if let Err(e) = conn.execute(
                "DELETE FROM duplicate_groups 
                 WHERE id NOT IN (SELECT DISTINCT group_id FROM duplicate_group_items)",
                [],
            ) {
                failures.push(format!("Failed to clean up empty duplicate groups: {}", e));
            }
        }
        Err(e) => failures.push(format!(
            "Failed to open DB for duplicate group cleanup: {}",
            e
        )),
    }

    Ok(DedupDeleteResult {
        deleted_file_ids,
        affected_folder_paths,
        deleted_count,
        failed_count: skipped_count + delete_result.failed_count + failures.len(),
        errors: failures,
        trash_failed_file_ids: delete_result.trash_failed_file_ids,
        preview: None,
    })
}

#[cfg(test)]
mod keep_rules_tests {
    use super::*;

    #[test]
    fn delete_preview_token_changes_when_a_paired_component_changes() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("\
            CREATE TABLE afolders(id INTEGER PRIMARY KEY, path TEXT);\
            INSERT INTO afolders VALUES(1, '/photos');\
            CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT,\
                size INTEGER, media_subtype TEXT, live_photo_video_id INTEGER);\
            INSERT INTO afiles VALUES(1, 1, 'a.raw', 100, 'raw_jpeg_pair', 2),\
                (2, 1, 'a.jpg', 20, NULL, NULL);\
        ").unwrap();
        let files = [crate::t_cmds::BatchDeleteFile {
            file_id: 1,
            file_path: "/photos/a.raw".into(),
        }];
        let preview = delete_preview(&conn, &files, true).unwrap().0;
        assert_eq!(preview.file_count, 2);
        conn.execute("UPDATE afiles SET name = 'renamed.jpg' WHERE id = 2", []).unwrap();
        let updated = delete_preview(&conn, &files, true).unwrap().0;
        assert_ne!(preview.token, updated.token);
        assert_eq!(updated.file_count, 2);
    }

    #[test]
    fn paired_companions_are_deleted_only_through_a_raw_without_a_keep_companion() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("
            CREATE TABLE afiles(id INTEGER PRIMARY KEY, media_subtype TEXT, live_photo_video_id INTEGER);
            INSERT INTO afiles VALUES (1,'raw_jpeg_pair',2),(2,NULL,NULL),
                (3,'raw_jpeg_pair',4),(4,NULL,NULL),(5,NULL,NULL);
            CREATE TABLE duplicate_group_items(file_id INTEGER, is_keep INTEGER);
            INSERT INTO duplicate_group_items VALUES (1,0),(2,1),(3,0),(4,0),(5,0);
        ").unwrap();
        assert_eq!(
            raw_pair_protected_delete_ids(&conn).unwrap(),
            HashSet::from([1, 2, 4])
        );
    }

    #[test]
    fn live_photo_companion_protection_reads_the_index_not_the_table() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("
            CREATE TABLE afiles(id INTEGER PRIMARY KEY, media_subtype TEXT, live_photo_video_id INTEGER);
            CREATE INDEX idx_afiles_live_photo_video_id ON afiles(live_photo_video_id);
            INSERT INTO afiles VALUES (1,'live_photo',2),(2,NULL,NULL),(3,'live_photo',NULL),(4,NULL,NULL);
        ").unwrap();
        assert_eq!(
            protected_pair_delete_ids(&conn, false).unwrap(),
            HashSet::from([2])
        );

        let plan: Vec<String> = conn
            .prepare(&format!(
                "EXPLAIN QUERY PLAN {LIVE_PHOTO_COMPANION_IDS_SQL}"
            ))
            .unwrap()
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(
            plan.iter()
                .any(|step| step.contains("idx_afiles_live_photo_video_id")),
            "expected the live photo companion index, got: {plan:?}"
        );
    }

    #[test]
    fn similar_delete_protects_keep_items_and_raw_pairs_in_the_current_scan() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afolders(id INTEGER PRIMARY KEY, path TEXT);
             INSERT INTO afolders VALUES (1,'/photos');
             CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT,
                                 media_subtype TEXT, live_photo_video_id INTEGER);
             INSERT INTO afiles VALUES (1,1,'a.raw','raw_jpeg_pair',2),(2,1,'a.jpg',NULL,NULL),
                 (3,1,'b.raw','raw_jpeg_pair',4),(4,1,'b.jpg',NULL,NULL),(5,1,'c.jpg',NULL,NULL);
             CREATE TABLE similarity_groups(id INTEGER PRIMARY KEY, scan_id INTEGER);
             INSERT INTO similarity_groups VALUES (10,1),(11,1),(20,2),(30,1);
             CREATE TABLE similarity_group_items(group_id INTEGER, file_id INTEGER, is_keep INTEGER);
             INSERT INTO similarity_group_items VALUES
                 (10,1,0),(10,3,0),(10,5,1),(11,2,1),(20,4,1),(30,3,0);",
        ).unwrap();
        let files = similar_delete_candidates(&conn, 10, &[1, 2, 3, 3, 5, 99], true).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file_id, 3);
        assert!(
            similar_delete_candidates(&conn, 30, &[3], true)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn live_photo_duplicate_sets_require_matching_movies_even_without_raw_grouping() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afiles(id INTEGER PRIMARY KEY, media_subtype TEXT,
                                  live_photo_video_id INTEGER, size INTEGER, modified_at INTEGER);
             INSERT INTO afiles VALUES
                (1,'live_photo',2,100,1),(2,NULL,NULL,200,1),
                (3,'live_photo',4,100,1),(4,NULL,NULL,200,1),
                (5,'live_photo',6,100,1),(6,NULL,NULL,200,1);
             CREATE TABLE duplicate_groups(id INTEGER PRIMARY KEY, hash TEXT, file_size INTEGER,
                                          file_count INTEGER, total_size INTEGER, updated_at INTEGER);
             INSERT INTO duplicate_groups VALUES (1,'still',100,3,300,0),(2,'movie',200,2,400,0);
             CREATE TABLE duplicate_group_items(group_id INTEGER, file_id INTEGER, is_keep INTEGER, score REAL);
             INSERT INTO duplicate_group_items VALUES (1,1,1,3),(1,3,0,2),(1,5,0,1),(2,2,1,1),(2,4,0,0);
             CREATE TABLE file_hashes(file_id INTEGER, hash TEXT, file_size INTEGER, mtime INTEGER);
             INSERT INTO file_hashes VALUES (2,'movie',200,1),(4,'movie',200,1),(6,'different',200,1);",
        ).unwrap();
        split_pair_groups(&conn, "'live_photo'").unwrap();
        retain_companion_group_keeper(&conn, "'live_photo'").unwrap();
        let mut stmt = conn
            .prepare("SELECT file_id FROM duplicate_group_items ORDER BY file_id")
            .unwrap();
        let files = stmt
            .query_map([], |row| row.get::<_, i64>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(files, [1, 3]);
    }

    #[test]
    fn exact_delete_requires_both_live_photo_components_to_match() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afiles(id INTEGER PRIMARY KEY, media_subtype TEXT,
                                  live_photo_video_id INTEGER, size INTEGER, modified_at INTEGER);
             INSERT INTO afiles VALUES
                (1,'live_photo',2,100,1),(2,NULL,NULL,200,1),
                (3,'live_photo',4,100,1),(4,NULL,NULL,200,1);
             CREATE TABLE duplicate_group_items(group_id INTEGER, file_id INTEGER, is_keep INTEGER);
             INSERT INTO duplicate_group_items VALUES (1,1,1),(1,3,0);
             CREATE TABLE file_hashes(file_id INTEGER, hash TEXT, file_size INTEGER, mtime INTEGER);
             INSERT INTO file_hashes VALUES
                (1,'still',100,1),(2,'video-a',200,1),(3,'still',100,1),(4,'video-b',200,1);",
        )
        .unwrap();
        assert!(!pair_has_exact_keep(&conn, 3, false, false).unwrap());
        assert!(!pair_has_exact_keep(&conn, 3, false, true).unwrap());
        conn.execute("UPDATE file_hashes SET hash='video-a' WHERE file_id=4", [])
            .unwrap();
        assert!(pair_has_exact_keep(&conn, 3, false, false).unwrap());
    }

    #[test]
    fn exact_scan_keeps_pair_for_either_match_and_only_removes_identical_pairs() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afolders(id INTEGER PRIMARY KEY,path TEXT);
             INSERT INTO afolders VALUES (1,'/photos');
             CREATE TABLE afiles(id INTEGER PRIMARY KEY,folder_id INTEGER,name TEXT,file_type INTEGER,
                 size INTEGER,width INTEGER,height INTEGER,created_at INTEGER,taken_date INTEGER,
                 media_subtype TEXT,live_photo_video_id INTEGER,format_label TEXT,modified_at INTEGER);
             INSERT INTO afiles VALUES
                 (1,1,'a.raw',3,100,10,10,1,1,'raw_jpeg_pair',2,NULL,1),
                 (2,1,'a.jpg',1,20,10,10,1,1,NULL,NULL,'JPG',1),
                 (3,1,'b.raw',3,100,10,10,2,2,'raw_jpeg_pair',4,NULL,2),
                 (4,1,'b.jpg',1,20,10,10,2,2,NULL,NULL,'JPG',2),
                 (5,1,'c.raw',3,100,10,10,3,3,'raw_jpeg_pair',6,NULL,3),
                 (6,1,'c.jpg',1,20,10,10,3,3,NULL,NULL,'JPG',3),
                 (7,1,'loose.raw',3,100,10,10,0,0,NULL,NULL,NULL,0),
                 (8,1,'loose.jpg',1,20,10,10,0,0,NULL,NULL,'JPG',0),
                 (9,1,'d.raw',3,100,10,10,4,4,'raw_jpeg_pair',10,NULL,4),
                 (10,1,'d.jpg',1,20,10,10,4,4,NULL,NULL,'JPG',4),
                 (11,1,'d-copy.raw',3,100,10,10,5,5,'raw_jpeg_pair',12,NULL,5),
                 (12,1,'d-copy.jpg',1,20,10,10,5,5,NULL,NULL,'JPG',5),
                 (13,1,'other.raw',3,100,10,10,6,6,'raw_jpeg_pair',14,NULL,6),
                 (14,1,'other.jpg',1,20,10,10,6,6,NULL,NULL,'JPG',6);
             CREATE TABLE file_hashes(file_id INTEGER,hash TEXT,file_size INTEGER,mtime INTEGER);
             INSERT INTO file_hashes VALUES (1,'raw',100,1),(2,'jpeg-a',20,1),(3,'raw',100,2),
                 (4,'jpeg-b',20,2),(5,'raw',100,3),(6,'jpeg-a',20,3),(7,'raw',100,0),
                 (8,'jpeg-a',20,0),(9,'raw',100,4),(10,'jpeg-c',20,4),
                 (11,'raw',100,5),(12,'jpeg-c',20,5),(13,'other-raw',100,6),(14,'jpeg-a',20,6);
             CREATE TABLE duplicate_groups(id INTEGER PRIMARY KEY,hash TEXT,file_size INTEGER,
                 file_count INTEGER,total_size INTEGER,updated_at INTEGER,UNIQUE(hash,file_size));
             CREATE TABLE duplicate_group_items(group_id INTEGER,file_id INTEGER,is_keep INTEGER,
                 is_selected INTEGER,score REAL,PRIMARY KEY(group_id,file_id));",
        ).unwrap();

        let rules = KeepRules {
            folder_ids: vec![],
            prefer_format: PreferredFormat::Raw,
            preferred_date: PreferredDate::ModifiedEarliest,
            preferred_size: PreferredSize::LargestDimensions,
        };
        rebuild_duplicate_groups(&mut conn, None, Some(rules), true, false).unwrap();
        let mut stmt = conn.prepare("SELECT file_id, is_keep FROM duplicate_group_items ORDER BY file_id").unwrap();
        let results = stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
            .unwrap().collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(results, vec![(1,1),(2,1),(5,0),(7,0),(8,0),(9,1),(11,0)]);
        assert!(raw_pair_has_exact_keep(&conn, 5).unwrap());
        assert!(!raw_pair_has_exact_keep(&conn, 3).unwrap());
        let group = conn
            .query_row(
                "SELECT group_id FROM duplicate_group_items WHERE file_id=5",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(pair_keep_locked(&conn, group, true).unwrap());
        assert!(pair_can_replace_keep(&conn, group, 5, true).unwrap());
        let jpeg_group = conn
            .query_row(
                "SELECT group_id FROM duplicate_group_items WHERE file_id=2",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!pair_keep_locked(&conn, jpeg_group, true).unwrap());
        assert!(raw_pair_protected_delete_ids(&conn).unwrap().contains(&2));
        assert!(!pair_can_replace_keep(&conn, group, 7, true).unwrap());
        assert!(!pair_can_replace_keep(&conn, group, 11, true).unwrap());

        let files = [crate::t_cmds::BatchDeleteFile {
            file_id: 5,
            file_path: "/photos/c.raw".into(),
        }];
        let (enabled, components) = delete_preview(&conn, &files, true).unwrap();
        assert_eq!(enabled.raw_companion_count, 1);
        assert_eq!(enabled.bytes, 120);
        assert_eq!(components[&5], vec![(6, "/photos/c.jpg".into())]);
        let (disabled, components) = delete_preview(&conn, &files, false).unwrap();
        assert_eq!(disabled.raw_companion_count, 0);
        assert_eq!(disabled.bytes, 100);
        assert!(components.is_empty());
        assert_ne!(enabled.token, disabled.token);
    }

    #[test]
    fn exact_duplicates_prefer_an_existing_pair_before_folder_rank() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afolders(id INTEGER PRIMARY KEY,path TEXT);
            INSERT INTO afolders VALUES(1,'/archive'),(2,'/imports');
            CREATE TABLE afiles(id INTEGER PRIMARY KEY,folder_id INTEGER,name TEXT,file_type INTEGER,width INTEGER,height INTEGER,created_at INTEGER,taken_date INTEGER,media_subtype TEXT,live_photo_video_id INTEGER,format_label TEXT,modified_at INTEGER,size INTEGER);
            INSERT INTO afiles VALUES
                (1,1,'a.raw',3,100,100,10,1,NULL,NULL,NULL,10,100),
                (2,2,'a.raw',3,100,100,20,0,'raw_jpeg_pair',4,NULL,20,100),
                (3,2,'b.raw',3,100,100,5,1,'raw_jpeg_pair',99,NULL,5,100),
                (4,2,'a.jpg',1,100,100,20,0,NULL,NULL,NULL,20,100);
            CREATE TABLE file_hashes(file_id INTEGER,hash TEXT,file_size INTEGER,mtime INTEGER);
            INSERT INTO file_hashes VALUES(1,'raw',100,10),(2,'raw',100,20),(3,'raw',100,5);
            CREATE TABLE duplicate_groups(id INTEGER PRIMARY KEY,hash TEXT,file_size INTEGER,file_count INTEGER,total_size INTEGER,updated_at INTEGER);
            CREATE TABLE duplicate_group_items(group_id INTEGER,file_id INTEGER,is_keep INTEGER,is_selected INTEGER,score REAL);").unwrap();
        let winner = |conn: &Connection| {
            conn.query_row(
                "SELECT file_id FROM duplicate_group_items WHERE is_keep=1",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
        };
        rebuild_duplicate_groups(&mut conn, None, None, true, false).unwrap();
        assert_eq!(winner(&conn), 2);
        rebuild_duplicate_groups(&mut conn, Some(&[1, 2, 3]), None, true, false).unwrap();
        assert_eq!(winner(&conn), 2);

        let rules = |folder_ids| KeepRules {
            folder_ids,
            prefer_format: PreferredFormat::JpegHeic,
            preferred_date: PreferredDate::CreatedEarliest,
            preferred_size: PreferredSize::LargestDimensions,
        };
        conn.execute("UPDATE afolders SET path = '/renamed' WHERE id = 1", []).unwrap();
        rebuild_duplicate_groups(&mut conn, None, Some(rules(vec![999, 1])), true, false).unwrap();
        assert_eq!(winner(&conn), 2);
        apply_keep_rules_on(&conn, None, rules(vec![])).unwrap();
        assert_eq!(winner(&conn), 2);
    }

    #[test]
    fn folder_matching_has_boundaries_and_includes_descendants() {
        assert!(folder_contains_file("/photos", "/photos/trip/a.jpg"));
        assert!(!folder_contains_file("/photos", "/photos-old/a.jpg"));
        assert!(folder_contains_file("/", "/photos/a.jpg"));
        assert!(!folder_contains_file("", "/photos/a.jpg"));
    }

    #[test]
    fn apply_rules_is_scoped_and_preserves_keep_on_ties() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afolders(id INTEGER PRIMARY KEY,path TEXT);
            INSERT INTO afolders VALUES(1,'/archive'),(2,'/imports');
            CREATE TABLE afiles(id INTEGER PRIMARY KEY,folder_id INTEGER,name TEXT,file_type INTEGER,width INTEGER,height INTEGER,created_at INTEGER,media_subtype TEXT,live_photo_video_id INTEGER,format_label TEXT,modified_at INTEGER,size INTEGER);
            INSERT INTO afiles VALUES(1,1,'a.jpg',1,100,100,10,NULL,NULL,NULL,50,400),(2,2,'a.raw',3,200,200,20,NULL,NULL,'RAW',20,100),(3,2,'b.png',1,400,400,40,NULL,NULL,'PNG',40,100),(4,2,'b.heic',1,300,300,30,NULL,NULL,'HEIC',25,200);
            CREATE TABLE duplicate_groups(id INTEGER PRIMARY KEY);
            INSERT INTO duplicate_groups VALUES(1);
            CREATE TABLE duplicate_group_items(group_id INTEGER,file_id INTEGER,is_keep INTEGER);
            INSERT INTO duplicate_group_items VALUES(1,1,0),(1,2,1);
            CREATE TABLE similarity_scans(id INTEGER PRIMARY KEY,scope_key TEXT);
            INSERT INTO similarity_scans VALUES(1,'active'),(2,'other');
            CREATE TABLE similarity_groups(id INTEGER PRIMARY KEY,scan_id INTEGER,representative_file_id INTEGER);
            INSERT INTO similarity_groups VALUES(1,1,1),(2,2,1);
            CREATE TABLE similarity_group_items(group_id INTEGER,file_id INTEGER,is_keep INTEGER);
            INSERT INTO similarity_group_items VALUES(1,1,1),(1,2,0),(1,3,0),(1,4,0),(2,1,1),(2,2,0);").unwrap();
        let rule = |folder_ids: Vec<i64>, format, preferred_date| KeepRules {
            folder_ids,
            prefer_format: format,
            preferred_date,
            preferred_size: PreferredSize::LargestDimensions,
        };
        assert_eq!(
            apply_keep_rules_on(
                &conn,
                None,
                rule(
                    vec![],
                    PreferredFormat::Raw,
                    PreferredDate::ModifiedEarliest
                )
            )
            .unwrap(),
            0
        );
        assert_eq!(
            apply_keep_rules_on(
                &conn,
                None,
                rule(
                    vec![1],
                    PreferredFormat::JpegHeic,
                    PreferredDate::ModifiedEarliest
                )
            )
            .unwrap(),
            1
        );
        assert_eq!(
            apply_keep_rules_on(
                &conn,
                Some("active"),
                rule(
                    vec![],
                    PreferredFormat::Raw,
                    PreferredDate::ModifiedEarliest
                )
            )
            .unwrap(),
            1
        );
        let winner = |conn: &Connection, group| {
            conn.query_row(
                "SELECT file_id FROM similarity_group_items WHERE group_id=?1 AND is_keep=1",
                [group],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
        };
        assert_eq!(winner(&conn, 1), 2);
        assert_eq!(winner(&conn, 2), 1);
        apply_keep_rules_on(
            &conn,
            Some("active"),
            rule(
                vec![],
                PreferredFormat::JpegHeic,
                PreferredDate::ModifiedEarliest,
            ),
        )
        .unwrap();
        assert_eq!(winner(&conn, 1), 4);
        let dates_only = KeepRules {
            preferred_size: PreferredSize::Ignore,
            ..rule(
                vec![],
                PreferredFormat::Ignore,
                PreferredDate::ModifiedEarliest,
            )
        };
        apply_keep_rules_on(&conn, Some("active"), dates_only).unwrap();
        assert_eq!(winner(&conn, 1), 2);

        for (preferred_size, expected) in [
            (PreferredSize::SmallestDimensions, 1),
            (PreferredSize::LargestFileSize, 1),
            (PreferredSize::SmallestFileSize, 4),
        ] {
            let rules = KeepRules {
                preferred_size,
                ..rule(
                    vec![],
                    PreferredFormat::JpegHeic,
                    PreferredDate::ModifiedEarliest,
                )
            };
            apply_keep_rules_on(&conn, Some("active"), rules).unwrap();
            assert_eq!(winner(&conn, 1), expected);
        }
        conn.execute("UPDATE afiles SET width=100, height=100 WHERE id=4", [])
            .unwrap();
        apply_keep_rules_on(
            &conn,
            Some("active"),
            rule(
                vec![],
                PreferredFormat::JpegHeic,
                PreferredDate::CreatedEarliest,
            ),
        )
        .unwrap();
        assert_eq!(winner(&conn, 1), 1);
        apply_keep_rules_on(
            &conn,
            Some("active"),
            rule(
                vec![],
                PreferredFormat::JpegHeic,
                PreferredDate::CreatedLatest,
            ),
        )
        .unwrap();
        assert_eq!(winner(&conn, 1), 4);
        for (preferred_date, expected) in [
            (PreferredDate::ModifiedLatest, 1),
            (PreferredDate::ModifiedEarliest, 4),
        ] {
            apply_keep_rules_on(
                &conn,
                Some("active"),
                rule(vec![], PreferredFormat::JpegHeic, preferred_date),
            )
            .unwrap();
            assert_eq!(winner(&conn, 1), expected);
        }
        conn.execute("UPDATE afiles SET modified_at=NULL WHERE id=4", [])
            .unwrap();
        apply_keep_rules_on(
            &conn,
            Some("active"),
            rule(
                vec![],
                PreferredFormat::JpegHeic,
                PreferredDate::ModifiedLatest,
            ),
        )
        .unwrap();
        // A missing timestamp ranks last: the tied file that still has one wins.
        assert_eq!(winner(&conn, 1), 1);
    }

    #[test]
    fn missing_timestamps_rank_last_in_date_fallback() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afolders(id INTEGER PRIMARY KEY, path TEXT);
            INSERT INTO afolders VALUES(1,'/photos');
            CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT, file_type INTEGER, width INTEGER, height INTEGER, created_at INTEGER, media_subtype TEXT, live_photo_video_id INTEGER, format_label TEXT, modified_at INTEGER, size INTEGER);
            INSERT INTO afiles VALUES
                (1,1,'a.jpg',1,100,100,10,NULL,NULL,'JPG',NULL,100),
                (2,1,'b.jpg',1,100,100,10,NULL,NULL,'JPG',50,100);
            CREATE TABLE duplicate_groups(id INTEGER PRIMARY KEY);
            INSERT INTO duplicate_groups VALUES(1);
            CREATE TABLE duplicate_group_items(group_id INTEGER, file_id INTEGER, is_keep INTEGER);
            INSERT INTO duplicate_group_items VALUES(1,1,1),(1,2,0);").unwrap();
        let rules = || KeepRules {
            folder_ids: vec![],
            prefer_format: PreferredFormat::Ignore,
            preferred_date: PreferredDate::ModifiedEarliest,
            preferred_size: PreferredSize::Ignore,
        };
        let winner = |conn: &Connection| {
            conn.query_row(
                "SELECT file_id FROM duplicate_group_items WHERE is_keep=1",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
        };
        apply_keep_rules_on(&conn, None, rules()).unwrap();
        assert_eq!(winner(&conn), 2);
        conn.execute("UPDATE afiles SET modified_at=NULL", [])
            .unwrap();
        apply_keep_rules_on(&conn, None, rules()).unwrap();
        assert_eq!(winner(&conn), 2);
    }

    #[test]
    fn raw_first_prefers_raw_pair_over_jpeg_in_similar_groups() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afolders(id INTEGER PRIMARY KEY, path TEXT);
            INSERT INTO afolders VALUES(1,'/photos');
            CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT, file_type INTEGER, width INTEGER, height INTEGER, created_at INTEGER, media_subtype TEXT, live_photo_video_id INTEGER, format_label TEXT, modified_at INTEGER, size INTEGER);
            INSERT INTO afiles VALUES
                (1,1,'shot.jpg',1,200,200,10,NULL,NULL,'JPG',5,200),
                (2,1,'shot.raw',3,200,200,10,'raw_jpeg_pair',3,NULL,20,300),
                (3,1,'shot.heic',1,200,200,10,NULL,NULL,'HEIC',30,200);
            CREATE TABLE similarity_scans(id INTEGER PRIMARY KEY, scope_key TEXT);
            INSERT INTO similarity_scans VALUES(1,'active');
            CREATE TABLE similarity_groups(id INTEGER PRIMARY KEY, scan_id INTEGER, representative_file_id INTEGER);
            INSERT INTO similarity_groups VALUES(1,1,1);
            CREATE TABLE similarity_group_items(group_id INTEGER, file_id INTEGER, is_keep INTEGER);
            INSERT INTO similarity_group_items VALUES(1,1,1),(1,2,0),(1,3,0);").unwrap();
        apply_keep_rules_on(
            &conn,
            Some("active"),
            KeepRules {
                folder_ids: vec![],
                prefer_format: PreferredFormat::Raw,
                preferred_date: PreferredDate::ModifiedEarliest,
                preferred_size: PreferredSize::Ignore,
            },
        )
        .unwrap();
        let winner: i64 = conn
            .query_row(
                "SELECT file_id FROM similarity_group_items WHERE group_id=1 AND is_keep=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(winner, 2);
        let representative: i64 = conn
            .query_row(
                "SELECT representative_file_id FROM similarity_groups WHERE id=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(representative, 2);
    }

    #[test]
    fn exact_duplicates_ignore_format_and_size_preferences() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afolders(id INTEGER PRIMARY KEY, path TEXT);
            INSERT INTO afolders VALUES(1,'/photos');
            CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT, file_type INTEGER, width INTEGER, height INTEGER, created_at INTEGER, media_subtype TEXT, live_photo_video_id INTEGER, format_label TEXT, modified_at INTEGER, size INTEGER);
            INSERT INTO afiles VALUES
                (1,1,'a.jpg',1,100,100,10,NULL,NULL,'JPG',10,100),
                (2,1,'a.raw',3,300,300,10,NULL,NULL,NULL,30,200);
            CREATE TABLE duplicate_groups(id INTEGER PRIMARY KEY);
            INSERT INTO duplicate_groups VALUES(1);
            CREATE TABLE duplicate_group_items(group_id INTEGER, file_id INTEGER, is_keep INTEGER);
            INSERT INTO duplicate_group_items VALUES(1,2,1),(1,1,0);").unwrap();
        apply_keep_rules_on(
            &conn,
            None,
            KeepRules {
                folder_ids: vec![],
                prefer_format: PreferredFormat::Raw,
                preferred_date: PreferredDate::ModifiedEarliest,
                preferred_size: PreferredSize::LargestDimensions,
            },
        )
        .unwrap();
        let winner: i64 = conn
            .query_row(
                "SELECT file_id FROM duplicate_group_items WHERE is_keep=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        // Format and size are ignored for exact duplicates; the date decides.
        assert_eq!(winner, 1);
    }

    #[test]
    fn preferred_folder_order_outranks_date() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afolders(id INTEGER PRIMARY KEY, path TEXT);
            INSERT INTO afolders VALUES(1,'/first'),(2,'/second');
            CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT, file_type INTEGER, width INTEGER, height INTEGER, created_at INTEGER, media_subtype TEXT, live_photo_video_id INTEGER, format_label TEXT, modified_at INTEGER, size INTEGER);
            INSERT INTO afiles VALUES
                (1,2,'a.jpg',1,100,100,10,NULL,NULL,'JPG',10,100),
                (2,1,'b.jpg',1,100,100,10,NULL,NULL,'JPG',30,100);
            CREATE TABLE duplicate_groups(id INTEGER PRIMARY KEY);
            INSERT INTO duplicate_groups VALUES(1);
            CREATE TABLE duplicate_group_items(group_id INTEGER, file_id INTEGER, is_keep INTEGER);
            INSERT INTO duplicate_group_items VALUES(1,1,0),(1,2,0);").unwrap();
        let rules = |folder_ids| KeepRules {
            folder_ids,
            prefer_format: PreferredFormat::Ignore,
            preferred_date: PreferredDate::ModifiedEarliest,
            preferred_size: PreferredSize::Ignore,
        };
        let winner = |conn: &Connection| {
            conn.query_row(
                "SELECT file_id FROM duplicate_group_items WHERE is_keep=1",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
        };
        apply_keep_rules_on(&conn, None, rules(vec![1, 2])).unwrap();
        assert_eq!(winner(&conn), 2);
        apply_keep_rules_on(&conn, None, rules(vec![2, 1])).unwrap();
        assert_eq!(winner(&conn), 1);
    }

    #[derive(Deserialize)]
    struct SampleSuite {
        samples: std::path::PathBuf,
        cases: Vec<SampleCase>,
    }

    #[derive(Deserialize)]
    struct SampleCase {
        name: String,
        folders: Vec<(i64, String)>,
        files: Vec<SampleFile>,
        rules: KeepRules,
        group_raw_pairs: bool,
        similar: bool,
        expected_keep: Vec<i64>,
        expected_remove: Vec<i64>,
        expected_components: Vec<(i64, i64)>,
    }

    #[derive(Deserialize)]
    struct SampleFile {
        id: i64,
        folder: i64,
        sample: String,
        created: i64,
        modified: i64,
        subtype: Option<String>,
        companion: Option<i64>,
    }

    #[test]
    #[ignore = "run with the external dedup sample suite"]
    fn external_sample_keep_rules() {
        let manifest = std::env::var_os("LAP_DEDUP_SAMPLE_SUITE")
            .expect("set LAP_DEDUP_SAMPLE_SUITE to the fixture manifest");
        let suite: SampleSuite = serde_json::from_slice(&std::fs::read(manifest).unwrap()).unwrap();
        assert!(!suite.cases.is_empty());
        let mut catalog = HashMap::new();

        for case in suite.cases {
            let mut conn = Connection::open_in_memory().unwrap();
            conn.execute_batch(
                "CREATE TABLE afolders(id INTEGER PRIMARY KEY,path TEXT);
                 CREATE TABLE afiles(id INTEGER PRIMARY KEY,folder_id INTEGER,name TEXT,file_type INTEGER,
                     size INTEGER,width INTEGER,height INTEGER,created_at INTEGER,taken_date INTEGER,
                     media_subtype TEXT,live_photo_video_id INTEGER,format_label TEXT,modified_at INTEGER,
                     UNIQUE(folder_id,name));
                 CREATE TABLE file_hashes(file_id INTEGER PRIMARY KEY,hash TEXT,file_size INTEGER,mtime INTEGER);
                 CREATE TABLE duplicate_groups(id INTEGER PRIMARY KEY,hash TEXT,file_size INTEGER,
                     file_count INTEGER,total_size INTEGER,updated_at INTEGER,UNIQUE(hash,file_size));
                 CREATE TABLE duplicate_group_items(group_id INTEGER,file_id INTEGER,is_keep INTEGER,
                     is_selected INTEGER,score REAL,PRIMARY KEY(group_id,file_id));
                 CREATE TABLE similarity_scans(id INTEGER PRIMARY KEY,scope_key TEXT);
                 INSERT INTO similarity_scans VALUES(1,'samples');
                 CREATE TABLE similarity_groups(id INTEGER PRIMARY KEY,scan_id INTEGER,representative_file_id INTEGER);
                 INSERT INTO similarity_groups VALUES(1,1,1);
                 CREATE TABLE similarity_group_items(group_id INTEGER,file_id INTEGER,is_keep INTEGER);",
            ).unwrap();

            let folders: HashMap<_, _> = case.folders.into_iter().collect();
            for (id, path) in &folders {
                conn.execute("INSERT INTO afolders VALUES(?1,?2)", params![id, path])
                    .unwrap();
            }

            let companion_owners: HashMap<_, _> = case
                .files
                .iter()
                .filter_map(|file| file.companion.map(|id| (id, file.id)))
                .collect();
            let mut file_sizes = HashMap::new();
            for file in case.files {
                let owner = companion_owners.get(&file.id).copied().unwrap_or(file.id);
                let name = format!("{owner}-{}", file.sample);
                let (kind, label, size, (width, height), hash) =
                    &*catalog.entry(file.sample.clone()).or_insert_with(|| {
                        let path = suite.samples.join(&file.sample);
                        let path = path.to_str().unwrap();
                        let kind = crate::t_utils::get_file_type(path)
                            .unwrap_or_else(|| panic!("{}: unsupported sample {path}", case.name));
                        let label = crate::t_utils::detect_file_format_label(path, kind);
                        let dimensions = match kind {
                            2 => Ok((0, 0)),
                            3 => crate::t_image::get_raw_dimensions(path),
                            _ => crate::t_image::get_image_dimensions(path),
                        }
                        .unwrap_or_else(|error| {
                            panic!("{}: dimensions for {path}: {error}", case.name)
                        });
                        (
                            kind,
                            label,
                            std::fs::metadata(path).unwrap().len() as i64,
                            dimensions,
                            compute_blake3_hash(path).unwrap(),
                        )
                    });
                conn.execute(
                    "INSERT INTO afiles VALUES(?1,?2,?3,?4,?5,?6,?7,?8,0,?9,?10,?11,?12)",
                    params![
                        file.id,
                        file.folder,
                        name,
                        kind,
                        size,
                        width,
                        height,
                        file.created,
                        file.subtype,
                        file.companion,
                        label,
                        file.modified
                    ],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO file_hashes VALUES(?1,?2,?3,?4)",
                    params![file.id, hash, size, file.modified],
                )
                .unwrap();
                file_sizes.insert(file.id, *size);
                if case.similar {
                    conn.execute(
                        "INSERT INTO similarity_group_items VALUES(1,?1,?2)",
                        params![file.id, file.id == 1],
                    )
                    .unwrap();
                }
            }

            let items = if case.similar {
                apply_keep_rules_on(&conn, Some("samples"), case.rules).unwrap();
                "similarity_group_items"
            } else {
                let mut stmt = conn
                    .prepare(
                        "SELECT id FROM afiles WHERE id NOT IN (
                    SELECT live_photo_video_id FROM afiles WHERE media_subtype = 'live_photo'
                        AND live_photo_video_id IS NOT NULL
                )",
                    )
                    .unwrap();
                let scope = stmt
                    .query_map([], |row| row.get(0))
                    .unwrap()
                    .collect::<Result<Vec<i64>, _>>()
                    .unwrap();
                drop(stmt);
                rebuild_duplicate_groups(
                    &mut conn,
                    Some(&scope),
                    Some(case.rules),
                    case.group_raw_pairs,
                    false,
                )
                .unwrap();
                "duplicate_group_items"
            };
            let mut stmt = conn
                .prepare(&format!(
                "SELECT i.file_id, i.is_keep, f.path || '/' || a.name FROM {items} i
                 JOIN afiles a ON a.id=i.file_id JOIN afolders f ON f.id=a.folder_id ORDER BY i.file_id"
            ))
                .unwrap();
            let mut kept = Vec::new();
            let mut removed = Vec::new();
            for row in stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, bool>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .unwrap()
            {
                let (file_id, is_keep, file_path) = row.unwrap();
                if is_keep {
                    kept.push(file_id);
                } else {
                    removed.push(crate::t_cmds::BatchDeleteFile { file_id, file_path });
                }
            }
            assert_eq!(kept, case.expected_keep, "{}: KEEP", case.name);
            assert_eq!(
                removed.iter().map(|file| file.file_id).collect::<Vec<_>>(),
                case.expected_remove,
                "{}: DUP",
                case.name
            );
            if !case.similar && case.group_raw_pairs {
                let protected = raw_pair_protected_delete_ids(&conn).unwrap();
                for file in &removed {
                    assert!(
                        !protected.contains(&file.file_id),
                        "{}: protected DUP",
                        case.name
                    );
                    assert!(
                        raw_pair_has_exact_keep(&conn, file.file_id).unwrap(),
                        "{}: DUP would fail exact-pair deletion check",
                        case.name
                    );
                }
            }
            let (preview, components) =
                delete_preview(&conn, &removed, case.group_raw_pairs).unwrap();
            let mut component_ids = components
                .iter()
                .flat_map(|(&primary, members)| members.iter().map(move |(id, _)| (primary, *id)))
                .collect::<Vec<_>>();
            component_ids.sort_unstable();
            assert_eq!(
                preview.file_count,
                removed.len() + component_ids.len(),
                "{}",
                case.name
            );
            assert_eq!(
                preview.preview_file_ids,
                removed
                    .iter()
                    .take(5)
                    .map(|file| file.file_id)
                    .collect::<Vec<_>>(),
                "{}",
                case.name
            );
            assert_eq!(
                preview.item_count,
                removed.len(),
                "{}: preview count",
                case.name
            );
            assert_eq!(
                component_ids, case.expected_components,
                "{}: preview companions",
                case.name
            );
            let expected_bytes: i64 = case
                .expected_remove
                .iter()
                .map(|id| file_sizes[id])
                .chain(
                    case.expected_components
                        .iter()
                        .map(|(_, id)| file_sizes[id]),
                )
                .sum();
            assert_eq!(
                preview.bytes, expected_bytes,
                "{}: preview bytes",
                case.name
            );
            if case.similar {
                let representative = conn
                    .query_row(
                        "SELECT representative_file_id FROM similarity_groups",
                        [],
                        |row| row.get::<_, i64>(0),
                    )
                    .unwrap();
                assert_eq!(kept, [representative], "{}: representative", case.name);
            }
            println!("PASS {}", case.name);
        }
    }

    fn build_minimal_jpeg(extra_segments: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&[0xFF, 0xD8]); // SOI
        out.extend_from_slice(extra_segments);
        // Minimal DQT segment (length = 4, 2 payload bytes)
        out.extend_from_slice(&[0xFF, 0xDB, 0x00, 0x04, 0x00, 0x10]);
        // Minimal SOF0 segment
        out.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x04, 0x08, 0x01]);
        // SOS + entropy-coded scan bytes + EOI
        out.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x04, 0x01, 0x00, 0xAA, 0xBB, 0xCC, 0xFF, 0xD9]);
        out
    }

    fn build_exif_app1(orientation: u16) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(b"Exif\0\0");
        payload.extend_from_slice(b"II"); // little-endian
        payload.extend_from_slice(&42u16.to_le_bytes());
        payload.extend_from_slice(&8u32.to_le_bytes()); // IFD0 offset
        payload.extend_from_slice(&1u16.to_le_bytes()); // 1 entry
        payload.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation tag
        payload.extend_from_slice(&3u16.to_le_bytes()); // SHORT
        payload.extend_from_slice(&1u32.to_le_bytes()); // count = 1
        payload.extend_from_slice(&orientation.to_le_bytes());
        payload.extend_from_slice(&0u16.to_le_bytes());
        let len = (payload.len() + 2) as u16;
        let mut seg = vec![0xFF, 0xE1, (len >> 8) as u8, (len & 0xFF) as u8];
        seg.extend_from_slice(&payload);
        seg
    }

    #[test]
    fn jpeg_content_hash_ignores_exif_xmp_and_preserves_orientation_and_icc() {
        let dir = std::env::temp_dir().join(format!("lap_jpeg_hash_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let p_plain = dir.join("plain.jpg");
        let p_meta = dir.join("with_meta.jpg");
        let p_rot = dir.join("rotated.jpg");
        let p_icc = dir.join("with_icc.jpg");
        let p_non = dir.join("not_jpeg.jpg");

        // 1. Plain JPEG (no EXIF -> default orientation 1)
        std::fs::write(&p_plain, build_minimal_jpeg(&[])).unwrap();

        // 2. Same JPEG with EXIF (orientation 1) + XMP + COM
        let mut meta_segs = build_exif_app1(1);
        let xmp = b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta>gps</x:xmpmeta>";
        let xmp_len = (xmp.len() + 2) as u16;
        meta_segs.extend_from_slice(&[0xFF, 0xE1, (xmp_len >> 8) as u8, (xmp_len & 0xFF) as u8]);
        meta_segs.extend_from_slice(xmp);
        meta_segs.extend_from_slice(&[0xFF, 0xFE, 0x00, 0x06, b't', b'e', b's', b't']);
        std::fs::write(&p_meta, build_minimal_jpeg(&meta_segs)).unwrap();

        // 3. Same JPEG with EXIF orientation 6 (rotated)
        std::fs::write(&p_rot, build_minimal_jpeg(&build_exif_app1(6))).unwrap();

        // 4. Same JPEG with APP2 ICC_PROFILE
        let icc = b"ICC_PROFILE\0\x01\x01P3DATA";
        let icc_len = (icc.len() + 2) as u16;
        let mut icc_seg = vec![0xFF, 0xE2, (icc_len >> 8) as u8, (icc_len & 0xFF) as u8];
        icc_seg.extend_from_slice(icc);
        std::fs::write(&p_icc, build_minimal_jpeg(&icc_seg)).unwrap();

        // 5. Non-JPEG bytes
        std::fs::write(&p_non, b"not a jpeg").unwrap();

        let (full_plain, content_plain) = compute_jpeg_hashes(p_plain.to_str().unwrap()).unwrap();
        let (full_meta, content_meta) = compute_jpeg_hashes(p_meta.to_str().unwrap()).unwrap();
        let (_, content_rot) = compute_jpeg_hashes(p_rot.to_str().unwrap()).unwrap();
        let (_, content_icc) = compute_jpeg_hashes(p_icc.to_str().unwrap()).unwrap();
        let (full_non, content_non) = compute_jpeg_hashes(p_non.to_str().unwrap()).unwrap();

        assert_ne!(full_plain, full_meta);
        assert!(content_plain.is_some());
        assert_eq!(content_plain, content_meta);
        assert_ne!(content_plain, content_rot);
        assert_ne!(content_plain, content_icc);
        assert!(!full_non.is_empty());
        assert!(content_non.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ignore_jpeg_metadata_groups_different_sizes_and_respects_largest_file_size_keep_rule() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afolders(id INTEGER PRIMARY KEY, path TEXT);
             INSERT INTO afolders VALUES (1, '/photos');
             CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT, file_type INTEGER, width INTEGER, height INTEGER, created_at INTEGER, taken_date INTEGER, media_subtype TEXT, live_photo_video_id INTEGER, format_label TEXT, modified_at INTEGER, size INTEGER);
             INSERT INTO afiles VALUES
                 (1, 1, 'Scan_085 2.jpg', 1, 1726, 1158, 100, 0, NULL, NULL, 'JPEG', 100, 249654),
                 (2, 1, 'Scan_085.jpg',   1, 1726, 1158, 200, 900000, NULL, NULL, 'JPEG', 200, 253114);
             CREATE TABLE file_hashes(file_id INTEGER PRIMARY KEY, hash TEXT, content_hash TEXT, file_size INTEGER, mtime INTEGER, computed_at INTEGER);
             INSERT INTO file_hashes VALUES
                 (1, 'full-a', 'jpeg-content-same', 249654, 100, 1),
                 (2, 'full-b', 'jpeg-content-same', 253114, 200, 1);
             CREATE TABLE duplicate_groups(id INTEGER PRIMARY KEY, hash TEXT, file_size INTEGER, file_count INTEGER, total_size INTEGER, reviewed INTEGER DEFAULT 0, updated_at INTEGER);
             CREATE TABLE duplicate_group_items(group_id INTEGER, file_id INTEGER, is_keep INTEGER, is_selected INTEGER, score REAL);",
        )
        .unwrap();

        let rules = || KeepRules {
            folder_ids: vec![],
            prefer_format: PreferredFormat::Ignore,
            preferred_date: PreferredDate::ModifiedEarliest,
            preferred_size: PreferredSize::LargestFileSize,
        };

        // Disabled: different sizes & full hashes -> no duplicate group
        rebuild_duplicate_groups(&mut conn, None, Some(rules()), false, false).unwrap();
        let count_off: i64 = conn
            .query_row("SELECT COUNT(*) FROM duplicate_groups", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count_off, 0);

        // Enabled: grouped by content_hash, and LargestFileSize keeps file 2 (253114 bytes)
        rebuild_duplicate_groups(&mut conn, None, Some(rules()), false, true).unwrap();
        let count_on: i64 = conn
            .query_row("SELECT COUNT(*) FROM duplicate_groups", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count_on, 1);
        let kept_id: i64 = conn
            .query_row(
                "SELECT file_id FROM duplicate_group_items WHERE is_keep = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept_id, 2);
    }

    #[test]
    fn stale_jpeg_content_hash_is_ignored_after_file_replacement() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afolders(id INTEGER PRIMARY KEY, path TEXT);
             INSERT INTO afolders VALUES (1, '/photos');
             CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT, file_type INTEGER, width INTEGER, height INTEGER, created_at INTEGER, taken_date INTEGER, media_subtype TEXT, live_photo_video_id INTEGER, format_label TEXT, modified_at INTEGER, size INTEGER);
             INSERT INTO afiles VALUES
                 (1, 1, 'a.jpg', 1, 1600, 1200, 100, 100, NULL, NULL, 'JPEG', 100, 200000),
                 (2, 1, 'b.jpg', 1, 1600, 1200, 200, 200, NULL, NULL, 'JPEG', 200, 205000);
             CREATE TABLE file_hashes(file_id INTEGER PRIMARY KEY, hash TEXT, content_hash TEXT, file_size INTEGER, mtime INTEGER, computed_at INTEGER);
             INSERT INTO file_hashes VALUES
                 (1, 'full-a', 'jpeg-content-same', 200000, 100, 1),
                 (2, 'full-b', 'jpeg-content-same', 205000, 200, 1);
             CREATE TABLE duplicate_groups(id INTEGER PRIMARY KEY, hash TEXT, file_size INTEGER, file_count INTEGER, total_size INTEGER, reviewed INTEGER DEFAULT 0, updated_at INTEGER);
             CREATE TABLE duplicate_group_items(group_id INTEGER, file_id INTEGER, is_keep INTEGER, is_selected INTEGER, score REAL);",
        )
        .unwrap();

        // Initially grouped as duplicates by JPEG content hash
        rebuild_duplicate_groups(&mut conn, None, None, false, true).unwrap();
        let initial_groups: i64 = conn
            .query_row("SELECT COUNT(*) FROM duplicate_groups", [], |r| r.get(0))
            .unwrap();
        assert_eq!(initial_groups, 1);

        // Replace file 2 with a unique photo (new dimensions, size, mtime) and refresh catalog
        // without re-hashing it (it is no longer a candidate in an unscoped rescan).
        conn.execute(
            "UPDATE afiles SET width = 4000, height = 3000, size = 999999, modified_at = 300 WHERE id = 2",
            [],
        )
        .unwrap();

        // Unscoped rebuild must ignore the stale file_hashes row for file 2
        rebuild_duplicate_groups(&mut conn, None, None, false, true).unwrap();
        let groups_after: i64 = conn
            .query_row("SELECT COUNT(*) FROM duplicate_groups", [], |r| r.get(0))
            .unwrap();
        let items_after: i64 = conn
            .query_row("SELECT COUNT(*) FROM duplicate_group_items", [], |r| r.get(0))
            .unwrap();
        assert_eq!(groups_after, 0);
        assert_eq!(items_after, 0);
    }

    #[test]
    fn flush_hash_writes_persists_partial_batch_and_supports_cache_reuse() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE file_hashes(file_id INTEGER PRIMARY KEY, hash TEXT, content_hash TEXT, file_size INTEGER, mtime INTEGER, computed_at INTEGER);",
        )
        .unwrap();

        let mut writes = vec![
            HashWrite::Upsert {
                file_id: 1,
                hash: "full-1".to_string(),
                content_hash: Some("content-1".to_string()),
                file_size: 1234,
                mtime: 500,
                computed_at: 1000,
            },
            HashWrite::Upsert {
                file_id: 2,
                hash: "full-2".to_string(),
                content_hash: None,
                file_size: 5678,
                mtime: 600,
                computed_at: 1000,
            },
        ];
        flush_hash_writes(&mut conn, &mut writes).unwrap();
        assert!(writes.is_empty());

        let mut file1 = AFile::default();
        file1.id = Some(1);
        file1.name = "a.jpg".to_string();
        file1.size = 1234;
        file1.modified_at = Some(500);
        assert!(!check_if_needs_hash(&conn, &file1, true).unwrap());

        // Subsequent delete removes stale cache entry
        writes.push(HashWrite::Delete(1));
        flush_hash_writes(&mut conn, &mut writes).unwrap();
        assert!(check_if_needs_hash(&conn, &file1, true).unwrap());
    }

    #[test]
    fn equal_length_jpeg_metadata_difference_sets_has_different_metadata() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afolders(id INTEGER PRIMARY KEY, path TEXT);
             INSERT INTO afolders VALUES (1, '/photos');
             CREATE TABLE afiles(id INTEGER PRIMARY KEY, folder_id INTEGER, name TEXT, file_type INTEGER, width INTEGER, height INTEGER, created_at INTEGER, taken_date INTEGER, media_subtype TEXT, live_photo_video_id INTEGER, format_label TEXT, modified_at INTEGER, size INTEGER);
             INSERT INTO afiles VALUES
                 (1, 1, 'same_len_1.jpg', 1, 1600, 1200, 100, 100, NULL, NULL, 'JPEG', 100, 250000),
                 (2, 1, 'same_len_2.jpg', 1, 1600, 1200, 200, 200, NULL, NULL, 'JPEG', 200, 250000),
                 (3, 1, 'byte_eq_1.jpg',  1, 1600, 1200, 100, 100, NULL, NULL, 'JPEG', 100, 300000),
                 (4, 1, 'byte_eq_2.jpg',  1, 1600, 1200, 200, 200, NULL, NULL, 'JPEG', 200, 300000);
             CREATE TABLE file_hashes(file_id INTEGER PRIMARY KEY, hash TEXT, content_hash TEXT, file_size INTEGER, mtime INTEGER, computed_at INTEGER);
            -- The live-photo companion exclusion names this index explicitly; production creates it in t_sqlite.rs.
            CREATE INDEX idx_afiles_live_photo_video_id ON afiles(live_photo_video_id);
             INSERT INTO file_hashes VALUES
                 (1, 'full-hash-1', 'content-same-len', 250000, 100, 1),
                 (2, 'full-hash-2', 'content-same-len', 250000, 200, 1),
                 (3, 'full-hash-eq', 'content-byte-eq', 300000, 100, 1),
                 (4, 'full-hash-eq', 'content-byte-eq', 300000, 200, 1);
             CREATE TABLE duplicate_groups(id INTEGER PRIMARY KEY, hash TEXT, file_size INTEGER, file_count INTEGER, total_size INTEGER, reviewed INTEGER DEFAULT 0, updated_at INTEGER);
             CREATE TABLE duplicate_group_items(group_id INTEGER, file_id INTEGER, is_keep INTEGER, is_selected INTEGER, score REAL);",
        )
        .unwrap();

        rebuild_duplicate_groups(&mut conn, None, None, false, true).unwrap();
        let groups = list_groups_with_conn(&conn, 1, 0, "size_desc", "all", false).unwrap();
        assert_eq!(groups.len(), 2);

        let same_len_group = groups
            .iter()
            .find(|g| g.hash == "jpeg:content-same-len")
            .expect("same-length metadata diff group");
        assert!(same_len_group.has_different_metadata);

        let byte_eq_group = groups
            .iter()
            .find(|g| g.hash == "jpeg:content-byte-eq")
            .expect("byte-identical group");
        assert!(!byte_eq_group.has_different_metadata);
    }
}

#[cfg(test)]
mod group_item_file_batch_tests {
    use super::*;

    fn item(file_id: i64) -> DedupGroupItem {
        DedupGroupItem {
            group_id: 7,
            file_id,
            is_keep: 0,
            is_selected: 0,
            score: 0.0,
            can_set_keep: true,
            can_delete: false,
            is_live_photo_companion: false,
            raw_pair_primary_id: None,
            file: None,
        }
    }

    fn file(id: i64) -> AFile {
        AFile {
            id: Some(id),
            name: format!("file-{id}.jpg"),
            ..Default::default()
        }
    }

    #[test]
    fn group_items_load_files_once_and_skip_only_missing_ids() {
        let conn = Connection::open_in_memory().unwrap();
        let items = vec![item(11), item(22), item(33)];
        let protected_ids = HashSet::new();
        let mut calls = 0;

        let result =
            populate_group_item_files(&conn, items, 7, false, false, &protected_ids, |ids| {
                calls += 1;
                assert_eq!(ids, [11, 22, 33]);
                Ok(vec![file(33), file(11)])
            })
            .unwrap();

        assert_eq!(calls, 1, "file metadata must be fetched in one batch");
        assert_eq!(
            result.iter().map(|item| item.file_id).collect::<Vec<_>>(),
            [11, 22, 33]
        );
        assert_eq!(result[0].file.as_ref().and_then(|file| file.id), Some(11));
        assert!(
            result[1].file.is_none(),
            "a missing catalog row only skips its own file"
        );
        assert_eq!(result[2].file.as_ref().and_then(|file| file.id), Some(33));
        assert_eq!(
            result
                .iter()
                .map(|item| item.can_delete)
                .collect::<Vec<_>>(),
            [true, false, true]
        );
    }

    #[test]
    fn group_items_keep_default_state_when_batch_lookup_fails() {
        let conn = Connection::open_in_memory().unwrap();
        let items = vec![item(11), item(22)];
        let protected_ids = HashSet::new();

        let result =
            populate_group_item_files(&conn, items, 7, false, false, &protected_ids, |_| {
                Err("database unavailable".into())
            })
            .unwrap();

        assert!(result.iter().all(|item| item.file.is_none()));
        assert!(result.iter().all(|item| !item.can_delete));
        assert!(result.iter().all(|item| item.can_set_keep));
    }
}
