//! Durable, per-library automatic XMP writes. Imports suppress enqueueing inside
//! their transaction; local edits and their queue revisions commit together.
use super::*;
use rusqlite::params;
use std::collections::HashSet;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tauri::Emitter;

const NOW_MS: &str = "CAST(unixepoch('subsec') * 1000 AS INTEGER)";
const DEBOUNCE_MS: i64 = 500;
const MAX_WAIT_MS: i64 = 10_000;
static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
static WAKE_THREAD: OnceLock<std::thread::Thread> = OnceLock::new();
static CHANGED_DATABASES: Mutex<Option<HashSet<String>>> = Mutex::new(None);

#[derive(Default)]
pub(crate) struct QueueNotification {
    pending: AtomicBool,
    committed: AtomicBool,
}

/// Hooks only record changes. Notification happens when the pooled connection
/// is returned, after SQLite has actually finished committing the transaction.
#[cfg(test)]
pub(crate) fn observe_queue(conn: &Connection) -> Arc<QueueNotification> {
    observe_queue_with_callback(conn, |_| {})
}

pub(crate) fn observe_queue_with_callback<F>(
    conn: &Connection,
    mut on_other_table: F,
) -> Arc<QueueNotification>
where
    F: FnMut(&str) + Send + 'static,
{
    let changes = Arc::new(QueueNotification::default());
    let updated = changes.clone();
    conn.update_hook(Some(
        move |_: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
            if table == "axmp_write_queue" {
                updated.pending.store(true, Ordering::Relaxed);
            } else {
                on_other_table(table);
            }
        },
    ));
    let committed = changes.clone();
    conn.commit_hook(Some(move || {
        if committed.pending.swap(false, Ordering::Relaxed) {
            committed.committed.store(true, Ordering::Relaxed);
        }
        false
    }));
    let rolled_back = changes.clone();
    conn.rollback_hook(Some(move || {
        rolled_back.pending.store(false, Ordering::Relaxed);
    }));
    changes
}

impl QueueNotification {
    pub(crate) fn returned(&self, path: &str) {
        if self.committed.swap(false, Ordering::Relaxed) {
            database_changed(path);
        }
    }
}

fn notify_status(path: &str) {
    if let (Some(app), Some(library)) = (
        APP.get(),
        Path::new(path).file_stem().and_then(|s| s.to_str()),
    ) {
        let _ = app.emit(
            "xmp-writeback-changed",
            serde_json::json!({ "libraryId":library }),
        );
    }
}

pub(crate) fn database_changed(path: &str) {
    if let Ok(mut changed) = CHANGED_DATABASES.lock() {
        changed
            .get_or_insert_with(HashSet::new)
            .insert(path.to_owned());
    }
    if let Some(thread) = WAKE_THREAD.get() {
        thread.unpark();
    }
    notify_status(path);
}

pub(super) fn initialize(conn: &Connection) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let conn = &*tx;
    conn.execute_batch("CREATE TABLE IF NOT EXISTS axmp_sync_control (
        id INTEGER PRIMARY KEY CHECK(id=1), enabled INTEGER NOT NULL DEFAULT 0,
        paused INTEGER NOT NULL DEFAULT 0, clock_ms INTEGER NOT NULL DEFAULT 1);
        INSERT OR IGNORE INTO axmp_sync_control(id) VALUES(1);
        CREATE TABLE IF NOT EXISTS axmp_sync (
        file_id INTEGER PRIMARY KEY REFERENCES afiles(id) ON DELETE CASCADE,
        snapshot TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS axmp_write_queue (
        file_id INTEGER PRIMARY KEY REFERENCES afiles(id) ON DELETE CASCADE,
        revision INTEGER NOT NULL DEFAULT 1, mask INTEGER NOT NULL,
        first_at INTEGER NOT NULL, changed_at INTEGER NOT NULL,
        retry_at INTEGER NOT NULL DEFAULT 0, error TEXT, conflict INTEGER NOT NULL DEFAULT 0);
        CREATE INDEX IF NOT EXISTS idx_axmp_write_due ON axmp_write_queue(conflict,retry_at,changed_at);")
        .map_err(|e| e.to_string())?;
    let has_clock: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('axmp_sync_control') WHERE name='clock_ms')", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if !has_clock {
        conn.execute_batch(
            "ALTER TABLE axmp_sync_control ADD COLUMN clock_ms INTEGER NOT NULL DEFAULT 0;",
        )
        .map_err(|e| e.to_string())?;
    }
    conn.execute_batch(
        "UPDATE axmp_write_queue SET
        first_at=CASE WHEN first_at<1000000000000 THEN first_at*1000 ELSE first_at END,
        changed_at=CASE WHEN changed_at<1000000000000 THEN changed_at*1000 ELSE changed_at END,
        retry_at=CASE WHEN retry_at<1000000000000 THEN retry_at*1000 ELSE retry_at END
        WHERE (SELECT clock_ms=0 FROM axmp_sync_control WHERE id=1);
        UPDATE axmp_sync_control SET clock_ms=1 WHERE id=1 AND clock_ms=0;",
    )
    .map_err(|e| e.to_string())?;
    for (column, bit) in schema::CATALOG_FIELDS
        .iter()
        .filter_map(|f| f.column().map(|c| (c, f.mask())))
        .chain(
            schema::EDITABLE_XMP_TEXT
                .iter()
                .map(|(column, _, bit)| (*column, *bit)),
        )
    {
        if !super::table_has_columns(conn, "afiles", &[column])? {
            continue;
        }
        conn.execute_batch(&format!(
            "DROP TRIGGER IF EXISTS axmp_sync_{column}; CREATE TRIGGER axmp_sync_{column}
            AFTER UPDATE OF {column} ON afiles WHEN NEW.{column} IS NOT OLD.{column}
            BEGIN {} END;",
            enqueue_sql("SELECT NEW.id AS id FROM afiles WHERE id=NEW.id", bit)
        ))
        .map_err(|e| e.to_string())?;
    }
    for (op, row) in [("INSERT", "NEW"), ("DELETE", "OLD")] {
        conn.execute_batch(&format!(
            "DROP TRIGGER IF EXISTS axmp_sync_tags_{op}; CREATE TRIGGER axmp_sync_tags_{op}
            AFTER {op} ON afile_tags BEGIN {} END;",
            enqueue_sql(
                &format!("SELECT {row}.file_id AS id FROM afiles WHERE id={row}.file_id"),
                8
            )
        ))
        .map_err(|e| e.to_string())?;
    }
    if super::table_has_columns(conn, "afiles", &["e_date_time", "taken_date"])? {
        conn.execute_batch(&format!(
            "DROP TRIGGER IF EXISTS axmp_sync_capture_date; CREATE TRIGGER axmp_sync_capture_date
            AFTER UPDATE OF e_date_time,taken_date ON afiles
            WHEN NEW.e_date_time IS NOT OLD.e_date_time OR NEW.taken_date IS NOT OLD.taken_date
            BEGIN {} END;",
            enqueue_sql("SELECT NEW.id AS id FROM afiles WHERE id=NEW.id", schema::CAPTURE_DATE_BIT),
        ))
        .map_err(|e| e.to_string())?;
    }
    if super::table_has_columns(conn, "afiles", &["gps_latitude", "gps_longitude", "gps_altitude"])? {
        conn.execute_batch(&format!(
            "DROP TRIGGER IF EXISTS axmp_sync_gps; CREATE TRIGGER axmp_sync_gps
            AFTER UPDATE OF gps_latitude,gps_longitude,gps_altitude ON afiles
            WHEN NEW.gps_latitude IS NOT OLD.gps_latitude
              OR NEW.gps_longitude IS NOT OLD.gps_longitude
              OR NEW.gps_altitude IS NOT OLD.gps_altitude
            BEGIN {} END;",
            enqueue_sql("SELECT NEW.id AS id FROM afiles WHERE id=NEW.id", schema::GPS_BIT),
        ))
        .map_err(|e| e.to_string())?;
    }
    conn.execute_batch(&format!("DROP TRIGGER IF EXISTS axmp_sync_tag_name; CREATE TRIGGER axmp_sync_tag_name
        AFTER UPDATE OF name,parent_id ON atags
        WHEN NEW.name IS NOT OLD.name OR NEW.parent_id IS NOT OLD.parent_id BEGIN {} END;",
        enqueue_sql("SELECT id FROM afiles WHERE id IN (
            SELECT file_id FROM afile_tags WHERE tag_id IN (WITH RECURSIVE tree(id) AS
            (SELECT NEW.id UNION ALL SELECT t.id FROM atags t JOIN tree ON t.parent_id=tree.id) SELECT id FROM tree))", 8)))
        .map_err(|e| e.to_string())?;
    #[cfg(not(test))]
    conn.execute(
        "UPDATE axmp_sync_control SET enabled=?1",
        [crate::t_config::load_app_config()?.auto_write_xmp],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

fn enqueue_sql(selection: &str, mask: i32) -> String {
    format!(
        "INSERT INTO axmp_write_queue(file_id,mask,first_at,changed_at)
        SELECT id,{mask},{NOW_MS},{NOW_MS} FROM ({selection}) WHERE 1
        AND (SELECT enabled=1 AND paused=0 FROM axmp_sync_control WHERE id=1)
        ON CONFLICT(file_id) DO UPDATE SET revision=revision+1, mask=mask|excluded.mask,
        changed_at=excluded.changed_at;"
    )
}

/// Enqueue explicit local edits (such as People changes) as one durable batch.
/// The existing Auto Save XMP gate and pause state are preserved.
pub(crate) fn enqueue_files(
    conn: &Connection,
    file_ids: &[i64],
    mask: i32,
) -> Result<(), String> {
    let mut ids: Vec<i64> = file_ids.iter().copied().filter(|id| *id > 0).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() || mask == 0 {
        return Ok(());
    }
    let selection = serde_json::to_string(&ids).map_err(|e| e.to_string())?;
    conn.execute(
        &enqueue_sql("SELECT value AS id FROM json_each(?1)", mask),
        [selection],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn round_coord(value: f64, scale: f64) -> f64 {
    (value * scale).round() / scale
}

pub(super) type ParsedPacket = (
    super::super::model::XmpMetadata,
    super::super::model::SourceText,
    Option<super::Gps>,
    Option<i64>,
    bool,
    Vec<super::super::model::XmpFaceRegion>,
);

fn snapshot(path: Option<&Path>, xml: Option<&str>) -> Result<String, String> {
    let parsed = xml.map(parse_xmp_with_source_text).transpose()?;
    Ok(snapshot_parsed(path, parsed))
}

fn snapshot_parsed(
    path: Option<&Path>,
    parsed: Option<ParsedPacket>,
) -> String {
    let fields = if let Some((mut meta, text, gps, date, rating_rejected, mut face_regions)) = parsed {
        // Keyword order has no semantic significance.
        for tags in [&mut meta.tags, &mut meta.hierarchical_tags]
            .into_iter()
            .flatten()
        {
            tags.sort();
            tags.dedup();
        }
        face_regions.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| a.x.total_cmp(&b.x))
                .then_with(|| a.y.total_cmp(&b.y))
                .then_with(|| a.width.total_cmp(&b.width))
                .then_with(|| a.height.total_cmp(&b.height))
                .then_with(|| a.applied_width.unwrap_or(0.0).total_cmp(&b.applied_width.unwrap_or(0.0)))
                .then_with(|| a.applied_height.unwrap_or(0.0).total_cmp(&b.applied_height.unwrap_or(0.0)))
        });
        face_regions.dedup();
        let normalized_gps = gps.map(|(lat, lon, alt)| (
            round_coord(lat, 1_000_000.0),
            round_coord(lon, 1_000_000.0),
            alt.map(|v| round_coord(v, 100.0)),
        ));
        serde_json::json!({"1":meta.rating,"2":meta.culling_flag,"4":meta.description,
            "8":[meta.tags,meta.hierarchical_tags],"16":meta.favorite,
            "32":text.title,"64":text.headline,"128":text.creator,"256":text.copyright,
            "512":date,"1024":normalized_gps,
            "2048":text.sublocation,"4096":text.city,"8192":text.state,
            "16384":text.country,"32768":text.country_code,
            "65536":face_regions,
            "ratingRejected":rating_rejected})
    } else {
        serde_json::Value::Null
    };
    serde_json::json!({"path":path,"fields":fields}).to_string()
}

pub(super) fn record_import(
    conn: &Connection,
    id: i64,
    path: Option<&Path>,
    parsed: Option<ParsedPacket>,
    overwrite_baseline: bool,
) -> Result<(), String> {
    // Leave the default, disabled import path free of XML parsing and baseline
    // storage overhead, and never advance over an unresolved local edit/conflict.
    let (enabled, queued, existing): (bool, bool, Option<String>) = conn
        .query_row(
            "SELECT enabled,
                    EXISTS(SELECT 1 FROM axmp_write_queue WHERE file_id=?1),
                    (SELECT snapshot FROM axmp_sync WHERE file_id=?1)
             FROM axmp_sync_control WHERE id=1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|e| e.to_string())?;
    if (!enabled && existing.is_none()) || queued {
        return Ok(());
    }
    let incoming = snapshot_parsed(path, parsed);
    if existing.as_deref() == Some(incoming.as_str()) {
        return Ok(());
    }
    let next_snapshot = match existing.as_deref() {
        Some(prev) if !overwrite_baseline => {
            let Some(merged) = merge_import_baseline(conn, id, prev, &incoming)? else {
                return Ok(());
            };
            merged
        }
        _ => incoming,
    };
    conn.execute(
        "INSERT INTO axmp_sync(file_id,snapshot) VALUES(?1,?2)
        ON CONFLICT(file_id) DO UPDATE SET snapshot=excluded.snapshot",
        params![id, next_snapshot],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// During non-destructive rescan/refresh, only advance an existing sync baseline
/// for fields whose external value was actually adopted by (or already matches)
/// Lap's catalog. Skipping an external change keeps the prior baseline so a
/// subsequent write still detects the conflict instead of silently overwriting.
fn merge_import_baseline(
    conn: &Connection,
    id: i64,
    existing_snapshot: &str,
    incoming_snapshot: &str,
) -> Result<Option<String>, String> {
    let mut old: serde_json::Value =
        serde_json::from_str(existing_snapshot).map_err(|e| e.to_string())?;
    let new: serde_json::Value =
        serde_json::from_str(incoming_snapshot).map_err(|e| e.to_string())?;
    if old["path"].is_null() != new["path"].is_null() {
        return Ok(None);
    }
    let (Some(old_fields), Some(new_fields)) = (
        old.get("fields").and_then(serde_json::Value::as_object),
        new.get("fields").and_then(serde_json::Value::as_object),
    ) else {
        return Ok(None);
    };

    let differs = |k: &str| old_fields.get(k) != new_fields.get(k);
    let mut adopted = Vec::new();
    let mut adopt = |k: &str| adopted.push(k.to_owned());

    if ["1", "2", "4", "16", "ratingRejected"].iter().any(|k| differs(k)) {
        let (db_rating, db_culling, db_comments, db_favorite): (i32, i32, Option<String>, bool) = conn
            .query_row(
                "SELECT COALESCE(rating,0), COALESCE(culling_flag,0), comments, COALESCE(is_favorite,0)
                 FROM afiles WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .map_err(|e| e.to_string())?;
        let rating_ok = new_fields.get("1").and_then(|v| v.as_i64())
            .map_or(db_rating == 0, |v| (v as i32).clamp(0, 5) == db_rating);
        let culling_ok = new_fields.get("2").and_then(|v| v.as_i64())
            .map_or(db_culling == 0, |v| (v as i32).clamp(0, 2) == db_culling);
        if rating_ok && differs("1") { adopt("1"); }
        if culling_ok && differs("2") { adopt("2"); }
        if rating_ok && culling_ok && differs("ratingRejected") { adopt("ratingRejected"); }
        if differs("4")
            && new_fields.get("4").and_then(|v| v.as_str()).unwrap_or("").trim()
                == db_comments.as_deref().unwrap_or("").trim()
        {
            adopt("4");
        }
        if differs("16")
            && new_fields.get("16").and_then(|v| v.as_bool()).unwrap_or(false) == db_favorite
        {
            adopt("16");
        }
    }

    for (column, _, bit) in schema::EDITABLE_XMP_TEXT {
        let key = bit.to_string();
        if !differs(&key) || !super::table_has_columns(conn, "afiles", &[column])? {
            continue;
        }
        let db_val: Option<String> = conn
            .query_row(&format!("SELECT {column} FROM afiles WHERE id=?1"), [id], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if db_val.as_deref().unwrap_or("") == new_fields.get(&key).and_then(|v| v.as_str()).unwrap_or("") {
            adopt(&key);
        }
    }

    if differs("512") && super::table_has_columns(conn, "afiles", &["taken_date"])? {
        let has_display_col = super::table_has_columns(conn, "afiles", &["e_date_time"])?;
        let db_date: Option<i64> = if has_display_col {
            conn.query_row(
                "SELECT CASE WHEN e_date_time IS NOT NULL THEN taken_date ELSE NULL END FROM afiles WHERE id=?1",
                [id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?
        } else {
            conn.query_row("SELECT taken_date FROM afiles WHERE id=?1", [id], |r| r.get(0))
                .map_err(|e| e.to_string())?
        };
        if new_fields.get("512").and_then(|v| v.as_i64()) == db_date {
            adopt("512");
        }
    }

    if differs("1024")
        && super::table_has_columns(conn, "afiles", &["gps_latitude", "gps_longitude", "gps_altitude"])?
    {
        let (lat, lon, alt): (Option<f64>, Option<f64>, Option<f64>) = conn
            .query_row(
                "SELECT gps_latitude, gps_longitude, gps_altitude FROM afiles WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| e.to_string())?;
        let db_gps = serde_json::json!(lat.zip(lon).map(|(la, lo)| (
            round_coord(la, 1_000_000.0),
            round_coord(lo, 1_000_000.0),
            alt.map(|v| round_coord(v, 100.0)),
        )));
        if new_fields.get("1024") == Some(&db_gps) {
            adopt("1024");
        }
    }

    if differs("8") {
        let (mut db_tags, mut db_paths) = crate::t_tags::keywords_for_file(conn, id)?;
        db_tags.sort();
        db_tags.dedup();
        db_paths.sort();
        db_paths.dedup();
        let incoming_flat = new_fields.get("8").and_then(|v| v.get(0));
        let incoming_hier = new_fields.get("8").and_then(|v| v.get(1));
        let flat_ok = incoming_flat == Some(&serde_json::json!(db_tags))
            || (db_tags.is_empty() && incoming_flat == Some(&serde_json::Value::Null));
        let hier_ok = incoming_hier.is_none_or(|v| v.is_null() || v == &serde_json::json!(db_paths));
        if flat_ok && hier_ok {
            adopt("8");
        }
    }

    if differs("65536") {
        // The face importer adopts MWG-RS regions during the same import;
        // keep the baseline aligned so a later local face edit can proceed.
        adopt("65536");
    }

    if adopted.is_empty() {
        return Ok(None);
    }
    let Some(old_fields) = old.get_mut("fields").and_then(serde_json::Value::as_object_mut) else {
        return Ok(None);
    };
    for key in adopted {
        if let Some(val) = new_fields.get(&key) {
            old_fields.insert(key, val.clone());
        }
    }
    Ok(Some(old.to_string()))
}

const CONFLICT: &str = "XMP conflict: metadata changed outside Lap. Read the external metadata or explicitly overwrite it.";

pub(super) fn check_external(
    conn: &Connection,
    id: i64,
    path: &Path,
    bytes: Option<&[u8]>,
    mask: i32,
    desired_xml: &str,
) -> Result<(), String> {
    let xml = bytes
        .map(|bytes| super::super::embedded::decode_xmp_text(bytes).ok_or("Invalid XMP encoding"))
        .transpose()?;
    let baseline: Option<String> = conn
        .query_row(
            "SELECT snapshot FROM axmp_sync WHERE file_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let current = snapshot(bytes.map(|_| path), xml.as_deref())?;
    let new: serde_json::Value = serde_json::from_str(&current).map_err(|e| e.to_string())?;
    let desired: serde_json::Value =
        serde_json::from_str(&snapshot(Some(path), Some(desired_xml))?)
            .map_err(|e| e.to_string())?;
    // Disk publication and SQLite acknowledgement cannot be one transaction.
    // A replay after a crash is safe when every queued field already matches.
    let rating_rejected_matches = mask & 3 == 0
        || new["fields"]["ratingRejected"] == desired["fields"]["ratingRejected"];
    let matches_desired = rating_rejected_matches
        && (0..17)
            .map(|n| 1 << n)
            .filter(|bit| mask & bit != 0)
            .all(|bit| {
                let key = bit.to_string();
                new["fields"][&key] == desired["fields"][&key]
            });
    if matches_desired {
        return Ok(());
    }
    let matches_imported_version = |legacy_only: bool| -> Result<bool, String> {
        let imported: Option<String> = conn
            .query_row(
                "SELECT fingerprint FROM axmp_imports WHERE file_id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();
        let meta = fs::metadata(path).map_err(|e| e.to_string())?;
        let version = format!(
            "{:?}:{:?}",
            Some(path.to_path_buf()),
            Some((meta.modified().ok(), meta.len()))
        );
        Ok(imported.is_some_and(|value| {
            (!legacy_only || value.starts_with("embedded-v11:")) && value.contains(&version)
        }))
    };
    if let Some(baseline) = baseline {
        let old: serde_json::Value = serde_json::from_str(&baseline).map_err(|e| e.to_string())?;
        if old["path"].is_null() != new["path"].is_null() {
            return Err(CONFLICT.into());
        }
        if mask & 3 != 0
            && old["fields"].get("ratingRejected").is_some()
            && old["fields"]["ratingRejected"] != new["fields"]["ratingRejected"]
            && (new["fields"]["ratingRejected"] != desired["fields"]["ratingRejected"]
                || (desired["fields"]["ratingRejected"] == false && desired["fields"]["2"] == 2))
        {
            return Err(CONFLICT.into());
        }
        for bit in (0..17).map(|n| 1 << n).filter(|bit| mask & bit != 0) {
            let key = bit.to_string();
            if new["fields"][&key] == desired["fields"][&key] {
                continue;
            }
            if bit >= 2048 && old["fields"].get(&key).is_none() {
                if bytes.is_some() && !matches_imported_version(true)? {
                    return Err(CONFLICT.into());
                }
            } else if old["fields"][&key] != new["fields"][&key] {
                return Err(CONFLICT.into());
            }
        }
    } else if bytes.is_some() {
        // Older catalogs have an import fingerprint but no semantic baseline.
        // Trust it only if the sidecar is still the exact version last imported.
        if !matches_imported_version(false)? {
            return Err(CONFLICT.into());
        }
    }
    Ok(())
}

pub(super) fn record_saved(
    conn: &Connection,
    id: i64,
    path: &Path,
    xml: &str,
    revision: Option<i64>,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO axmp_sync(file_id,snapshot) VALUES(?1,?2)
        ON CONFLICT(file_id) DO UPDATE SET snapshot=excluded.snapshot",
        params![id, snapshot(Some(path), Some(xml))?],
    )
    .map_err(|e| e.to_string())?;
    if let Some(revision) = revision {
        conn.execute(
            "DELETE FROM axmp_write_queue WHERE file_id=?1 AND revision=?2",
            params![id, revision],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    pub enabled: bool,
    pub library_id: String,
    pub pending: i64,
    pub failed: i64,
    pub failures: Vec<WritebackFailure>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WritebackFailure {
    pub file_id: i64,
    pub error: String,
    pub conflict: bool,
}

pub(crate) fn status() -> Result<Status, String> {
    let _guard = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK
        .read()
        .map_err(|e| e.to_string())?;
    let conn = crate::t_sqlite::open_conn()?;
    let (pending, failed) = conn
        .query_row(
            "SELECT COUNT(*),COALESCE(SUM(error IS NOT NULL),0) FROM axmp_write_queue",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT q.file_id,a.name || ': ' || q.error,q.conflict FROM axmp_write_queue q
        JOIN afiles a ON a.id=q.file_id WHERE q.error IS NOT NULL ORDER BY q.first_at LIMIT 50",
        )
        .map_err(|e| e.to_string())?;
    let failures = stmt
        .query_map([], |r| {
            Ok(WritebackFailure {
                file_id: r.get(0)?,
                error: r.get(1)?,
                conflict: r.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(Status {
        enabled: crate::t_config::load_app_config()?.auto_write_xmp,
        library_id: crate::t_config::current_library_id()?,
        pending,
        failed,
        failures,
    })
}

static SETTING_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn set_enabled(enabled: bool) -> Result<(), String> {
    // Serialize with library deletion/restore/switch and active writes.
    let _guard = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK
        .read()
        .map_err(|e| e.to_string())?;
    let _setting = SETTING_LOCK.lock().map_err(|e| e.to_string())?;
    let previous = crate::t_config::load_app_config()?.auto_write_xmp;
    let conn = crate::t_sqlite::open_conn()?;
    apply_setting(&conn, enabled, previous, |value| {
        crate::t_config::update_app_config(|config| {
            config.auto_write_xmp = value;
            Ok(())
        })
    })?;
    // Inactive catalogs adopt the global preference on the next worker visit.
    if let Some(path) = conn.path() { database_changed(path); }
    Ok(())
}

// Persist only after the active catalog accepts the setting; compensate if COMMIT fails.
fn apply_setting(conn: &Connection, enabled: bool, previous: bool,
    mut persist: impl FnMut(bool) -> Result<(), String>) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    tx.execute("UPDATE axmp_sync_control SET enabled=?1", [enabled]).map_err(|e| e.to_string())?;
    persist(enabled)?;
    if let Err(error) = tx.commit() {
        persist(previous).map_err(|restore| format!("{error}; restoring preference failed: {restore}"))?;
        return Err(error.to_string());
    }
    Ok(())
}

/// Complete queued edits before copying metadata or removing its catalog owner.
/// This runs before acquiring a file mutation lease, so writers cannot deadlock
/// against a transfer waiting for its own pending metadata.
pub(crate) fn flush_path(source: &Path, grouped: bool) -> Result<(), String> {
    let _library_guard = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK
        .read()
        .map_err(|e| e.to_string())?;
    let conn = crate::t_sqlite::open_conn()?;
    let directory = source.is_dir();
    let folder = if directory {
        source
    } else {
        source.parent().ok_or("Missing parent folder")?
    };
    let folder_raw = folder.to_string_lossy();
    let folder_trimmed = folder_raw.trim_end_matches(std::path::MAIN_SEPARATOR);
    let folder_key = if folder_trimmed.is_empty() {
        folder_raw.as_ref()
    } else {
        folder_trimmed
    };
    let prefix = format!("{folder_trimmed}{}", std::path::MAIN_SEPARATOR);
    let jobs = || -> Result<Vec<_>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT q.file_id,q.revision,q.mask,f.path,a.name FROM axmp_write_queue q
        JOIN afiles a ON a.id=q.file_id JOIN afolders f ON f.id=a.folder_id
        WHERE f.path=?1 OR (?2 AND substr(f.path,1,length(?3))=?3)",
        )
        .map_err(|e| e.to_string())?;
    let candidates = stmt
        .query_map(params![folder_key, directory, prefix], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i32>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    drop(stmt);
    let same_stem = |a: Option<&std::ffi::OsStr>, b: Option<&std::ffi::OsStr>| -> bool {
        match (a, b) {
            (Some(a), Some(b)) => {
                if cfg!(any(windows, target_os = "macos")) {
                    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
                } else {
                    a == b
                }
            }
            _ => false,
        }
    };
    let jobs: Vec<_> = candidates
        .into_iter()
        .filter(|(_, _, _, folder, name)| {
            let path = Path::new(folder).join(name);
            directory
                || path == source
                || (grouped
                    && path.parent() == source.parent()
                    && same_stem(path.file_stem(), source.file_stem()))
        })
        .collect();
        Ok(jobs)
    };
    if jobs()?.is_empty() { return Ok(()); }
    let _write = WRITE_LOCK.lock().map_err(|e| e.to_string())?;
    let _activity = super::super::files::SidecarLease::write()?;
    let jobs = jobs()?;
    if jobs.is_empty() {
        return Ok(());
    }
    let mut cache = ExportIndex::default();
    for (id, revision, mask, _, _) in jobs {
        write_one(&conn, id, &mut cache, Some((revision, mask)))?;
        let pending: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM axmp_write_queue WHERE file_id=?1)", [id], |r| r.get(0)).map_err(|e| e.to_string())?;
        if pending { return Err("Metadata changed during transfer; please retry".into()); }
    }
    Ok(())
}

/// Explicit resolution operates in the named library; stale UI cannot affect a
/// different library with overlapping file IDs.
pub(crate) fn resolve(library_id: &str, id: i64, action: &str) -> Result<(), String> {
    let _guard = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK
        .read()
        .map_err(|e| e.to_string())?;
    if crate::t_config::current_library_id()? != library_id {
        return Err("Library changed".into());
    }
    let conn = crate::t_sqlite::open_conn()?;
    if action == "retry" {
        conn.execute(
            "UPDATE axmp_write_queue SET error=NULL,conflict=0,retry_at=0 WHERE file_id=?1",
            [id],
        )
        .map_err(|e| e.to_string())?;
        return Ok(());
    }
    let _write = WRITE_LOCK.lock().map_err(|e| e.to_string())?;
    let _activity = super::super::files::SidecarLease::write()?;
    if action == "overwrite" {
        return write_one(&conn, id, &mut ExportIndex::default(), None);
    }
    if action != "read" {
        return Err("Invalid XMP resolution".into());
    }
    // Hold a write transaction throughout import + queue dismissal. An edit
    // committed afterwards creates a fresh queue entry rather than being lost.
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let path: String = tx.query_row("SELECT f.path || ?2 || a.name FROM afiles a JOIN afolders f ON f.id=a.folder_id WHERE a.id=?1",
        params![id, std::path::MAIN_SEPARATOR.to_string()], |r| r.get(0)).map_err(|e| e.to_string())?;
    apply_sidecar_read(&tx, id, Path::new(&path))?;
    tx.commit().map_err(|e| e.to_string())
}

pub(crate) fn read_batch(conn: &Connection, ids: &[i64]) -> BatchResult {
    let mut result = BatchResult::default();
    let Ok(_guard) = WRITE_LOCK.lock() else {
        result.failures.push(Failure {
            file_id: 0,
            error: "XMP reader unavailable".into(),
        });
        return result;
    };
    let Ok(_activity) = super::super::files::SidecarLease::write() else {
        result.failures.push(Failure {
            file_id: 0,
            error: "XMP reader unavailable".into(),
        });
        return result;
    };
    for &id in ids {
        let step = (|| -> Result<bool, String> {
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            let path: String = tx
                .query_row(
                    "SELECT f.path || ?2 || a.name FROM afiles a JOIN afolders f ON f.id=a.folder_id WHERE a.id=?1",
                    params![id, std::path::MAIN_SEPARATOR.to_string()],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            let media_path = Path::new(&path);
            if find_xmp_sidecar(media_path).is_none() {
                return Ok(false);
            }
            apply_sidecar_read(&tx, id, media_path)?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(true)
        })();
        match step {
            Ok(true) => result.saved_ids.push(id),
            Ok(false) => {}
            Err(error) => result.failures.push(failure(conn, id, error)),
        }
    }
    if !result.saved_ids.is_empty() {
        if let Some(path) = conn.path() {
            notify_status(path);
        }
    }
    result
}

fn apply_sidecar_read(tx: &Connection, id: i64, media_path: &Path) -> Result<(), String> {
    let sidecar = find_xmp_sidecar(media_path).ok_or("XMP sidecar not found")?;
    let xml = read_xmp_content(&sidecar)?;
    let (meta, text, gps, date, _, face_regions) = parse_xmp_with_source_text(&xml)?;
    let dirty: i32 = tx
        .query_row("SELECT dirty FROM axmp_imports WHERE file_id=?1", [id], |r| r.get(0))
        .unwrap_or(0);
    let baseline: Option<String> = tx
        .query_row("SELECT snapshot FROM axmp_sync WHERE file_id=?1", [id], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    let baseline_fields = baseline
        .as_deref()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .map(|value| value["fields"].clone());
    let had_baseline_date = baseline_fields
        .as_ref()
        .is_some_and(|fields| !fields["512"].is_null());
    let had_baseline_gps = baseline_fields
        .as_ref()
        .is_some_and(|fields| !fields["1024"].is_null());
    let revert_date = date.is_none() && (dirty & schema::CAPTURE_DATE_BIT != 0 || had_baseline_date);
    let revert_gps = gps.is_none() && (dirty & schema::GPS_BIT != 0 || had_baseline_gps);
    let fallback = if revert_date || revert_gps {
        Some(super::try_read_native_capture(
            &media_path.to_string_lossy(),
            revert_gps,
            revert_date,
        )?)
    } else {
        None
    };
    // apply_with_source_text owns a transaction, so use a savepoint-compatible
    // catalog merge through its existing helper below.
    super::super::merge::replace_from_sidecar_with_capture(tx, id, &meta, &text, gps, date, fallback)?;
    super::import_xmp_face_regions(tx, id, &face_regions)?;
    tx.execute("DELETE FROM axmp_write_queue WHERE file_id=?1", [id])
        .map_err(|e| e.to_string())?;
    record_saved(tx, id, &sidecar, &xml, None)?;
    Ok(())
}

fn visit_libraries(
    mut visit: impl FnMut(&str, &Connection) -> Result<(), String>,
    mut should_open: impl FnMut(&str) -> bool,
) {
    let Ok(config) = crate::t_config::load_app_config() else {
        return;
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    for library in &config.libraries {
        if Instant::now() >= deadline {
            break;
        }
        let Ok(_lease) = crate::t_storage::DbConnectionLease::acquire() else {
            return;
        };
        let result = (|| -> Result<(), String> {
            let path = crate::t_storage::get_library_db_path_from_config(&config, &library.id)?;
            // Never recreate deleted libraries, or migrate unopened catalogs here.
            if !Path::new(&path).is_file() {
                return Ok(());
            }
            if !should_open(&path) {
                return Ok(());
            }
            let conn =
                Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
                    .map_err(|e| e.to_string())?;
            conn.busy_timeout(Duration::from_secs(1))
                .map_err(|e| e.to_string())?;
            conn.pragma_update(None, "foreign_keys", true)
                .map_err(|e| e.to_string())?;
            let exists: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='axmp_sync_control')",
                    [],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            if exists {
                // Every initialized library must use the same clock before
                // background retries can update it, including inactive libraries.
                let milliseconds = conn
                    .query_row(
                        "SELECT clock_ms=1 FROM axmp_sync_control WHERE id=1",
                        [],
                        |r| r.get::<_, bool>(0),
                    )
                    .unwrap_or(false);
                if !milliseconds {
                    initialize(&conn)?;
                }
                visit(&path, &conn)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            eprintln!("XMP writeback ({}): {error}", library.id);
        }
    }
}

fn drain(conn: &Connection, flush: bool, deadline: Instant, cache: &mut ExportIndex) -> Result<(), String> {
    let _write = match WRITE_LOCK.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::WouldBlock) => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    let Some(_activity) = super::super::files::SidecarLease::try_write()? else {
        return Ok(());
    };
    drain_locked(conn, flush, deadline, cache)
}

#[cfg(test)]
fn drain_blocking(conn: &Connection, flush: bool, deadline: Instant, cache: &mut ExportIndex) -> Result<(), String> {
    let budget = deadline.saturating_duration_since(Instant::now());
    let _write = WRITE_LOCK.lock().map_err(|e| e.to_string())?;
    let _activity = super::super::files::SidecarLease::write()?;
    drain_locked(conn, flush, Instant::now() + budget, cache)
}

fn drain_locked(conn: &Connection, flush: bool, deadline: Instant, cache: &mut ExportIndex) -> Result<(), String> {
    let mut changed = false;
    loop {
        let mut stmt = conn.prepare(&format!("SELECT file_id,revision,mask FROM axmp_write_queue
            WHERE error IS NULL AND conflict=0 AND retry_at<={NOW_MS} AND (?1 OR changed_at<={NOW_MS}-{DEBOUNCE_MS} OR first_at<={NOW_MS}-{MAX_WAIT_MS})
            ORDER BY first_at LIMIT 16")).map_err(|e| e.to_string())?;
        let jobs = stmt
            .query_map([flush], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i32>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        drop(stmt);
        if jobs.is_empty() {
            break;
        }
        let batch_len = jobs.len();
        for (id, revision, mask) in jobs {
            if Instant::now() >= deadline {
                if changed {
                    if let Some(path) = conn.path() {
                        notify_status(path);
                    }
                }
                return Ok(());
            }
            changed = true;
            if let Err(error) = write_one(conn, id, cache, Some((revision, mask))) {
                let conflict = error.starts_with("XMP conflict:");
                conn.execute(
                    &format!(
                        "UPDATE axmp_write_queue SET error=?3,conflict=?4,retry_at=0
                WHERE file_id=?1 AND revision=?2"
                    ),
                    params![id, revision, error, conflict],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        if !flush || batch_len < 16 || Instant::now() >= deadline {
            break;
        }
    }
    if changed {
        if let Some(path) = conn.path() {
            notify_status(path);
        }
    }
    Ok(())
}

static STOP: AtomicBool = AtomicBool::new(false);
static WORKER: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

pub(crate) fn start(app: tauri::AppHandle) {
    let _ = APP.set(app);
    let mut worker = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if worker.is_some() {
        return;
    }
    let handle = std::thread::spawn(|| {
        // Commit notifications wake this thread; filesystem checks are a recovery fallback.
        let observations = std::cell::RefCell::new(HashMap::<String, (String, Instant)>::new());
        while !STOP.load(Ordering::Acquire) {
            let changed = CHANGED_DATABASES
                .lock()
                .ok()
                .and_then(|mut paths| paths.take())
                .unwrap_or_default();
            for path in changed {
                observations.borrow_mut().remove(&path);
            }
            let mut wait = Duration::from_secs(1);
            if let Ok(_guard) = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK.try_read() {
                let mut active_paths = HashSet::new();
                visit_libraries(
                    |path, conn| {
                        {
                            let _setting = SETTING_LOCK.lock().map_err(|e| e.to_string())?;
                            let enabled = crate::t_config::load_app_config()?.auto_write_xmp;
                            conn.execute(
                                "UPDATE axmp_sync_control SET enabled=?1 WHERE enabled!=?1",
                                [enabled],
                            ).map_err(|e| e.to_string())?;
                        }
                        drain(conn, false, Instant::now() + Duration::from_secs(1), &mut ExportIndex::default())?;
                        let due: Option<i64> = conn
                            .query_row(
                                &format!("SELECT MIN(MAX(retry_at,MIN(changed_at+{DEBOUNCE_MS},first_at+{MAX_WAIT_MS})))
                        FROM axmp_write_queue WHERE error IS NULL AND conflict=0"),
                                [],
                                |r| r.get(0),
                            )
                            .map_err(|e| e.to_string())?;
                        let now = chrono::Utc::now().timestamp_millis();
                        let delay = due.map_or(30_000, |due| (due - now).clamp(50, 30_000)) as u64;
                        observations.borrow_mut().insert(
                            path.to_owned(),
                            (
                                database_version(path),
                                Instant::now() + Duration::from_millis(delay),
                            ),
                        );
                        Ok(())
                    },
                    |path| {
                        active_paths.insert(path.to_owned());
                        let version = database_version(path);
                        let mut seen = observations.borrow_mut();
                        let changed = seen.get(path).is_none_or(|(previous, due)| {
                            Instant::now() >= *due || *previous != version
                        });
                        if changed {
                            seen.insert(
                                path.to_owned(),
                                (version, Instant::now() + Duration::from_secs(60)),
                            );
                        }
                        changed
                    },
                );
                // Removed or relocated libraries must not leave an expired
                // deadline that keeps waking an otherwise idle worker.
                observations
                    .borrow_mut()
                    .retain(|path, _| active_paths.contains(path));
                wait = observations
                    .borrow()
                    .values()
                    .map(|(_, due)| due.saturating_duration_since(Instant::now()))
                    .min()
                    .unwrap_or(Duration::from_secs(30))
                    .clamp(Duration::from_millis(50), Duration::from_secs(30));
            }
            std::thread::park_timeout(wait);
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        if let Ok(_guard) = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK.try_read() {
            visit_libraries(
                |_, conn| drain(conn, true, deadline, &mut ExportIndex::default()),
                |_| Instant::now() < deadline,
            );
        }
    });
    let _ = WAKE_THREAD.set(handle.thread().clone());
    *worker = Some(handle);
}

fn database_version(path: &str) -> String {
    let stamp = |path: &str| {
        fs::metadata(path)
            .ok()
            .map(|m| (m.len(), m.modified().ok()))
    };
    format!("{:?}:{:?}", stamp(path), stamp(&format!("{path}-wal")))
}

pub(crate) fn shutdown() {
    STOP.store(true, Ordering::Release);
    if let Some(worker) = WORKER.lock().unwrap_or_else(|e| e.into_inner()).take() {
        worker.thread().unpark();
        let deadline = Instant::now() + Duration::from_secs(4);
        while !worker.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if worker.is_finished() {
            let _ = worker.join();
        }
        // A stalled removable/network filesystem must not prevent quitting.
        // Unacknowledged jobs are durable and will be replayed on next launch.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Library {
        dir: PathBuf,
        conn: Connection,
    }
    impl Drop for Library {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
    impl Library {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("lap-auto-xmp-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("photo.jpg"), b"original").unwrap();
            let conn = Connection::open(dir.join("library.db")).unwrap();
            conn.execute_batch("PRAGMA foreign_keys=ON;
                CREATE TABLE afolders(id INTEGER PRIMARY KEY,path TEXT);
                CREATE TABLE afiles(id INTEGER PRIMARY KEY,folder_id INTEGER,name TEXT,
                rating INTEGER DEFAULT 0,culling_flag INTEGER DEFAULT 0,is_favorite INTEGER DEFAULT 0,
                comments TEXT,e_title TEXT,e_headline TEXT,e_artist TEXT,e_copyright TEXT,e_software TEXT,has_tags INTEGER DEFAULT 0);
                CREATE TABLE atags(id INTEGER PRIMARY KEY,name TEXT,source TEXT,parent_id INTEGER REFERENCES atags(id) ON DELETE CASCADE);
                CREATE TABLE afile_tags(file_id INTEGER REFERENCES afiles(id) ON DELETE CASCADE,
                tag_id INTEGER REFERENCES atags(id) ON DELETE CASCADE,UNIQUE(file_id,tag_id));
                INSERT INTO afiles(id,folder_id,name) VALUES(1,1,'photo.jpg');").unwrap();
            conn.execute("INSERT INTO afolders VALUES(1,?1)", [dir.to_str().unwrap()])
                .unwrap();
            super::super::initialize(&conn).unwrap();
            Self { dir, conn }
        }
        fn enable(&self) {
            self.conn
                .execute("UPDATE axmp_sync_control SET enabled=1", [])
                .unwrap();
        }
        fn pending(&self) -> i64 {
            self.conn
                .query_row("SELECT COUNT(*) FROM axmp_write_queue", [], |r| r.get(0))
                .unwrap()
        }
        fn sidecar(&self) -> PathBuf {
            self.dir.join("photo.jpg.xmp")
        }
        fn seed(&self) {
            self.enable();
            let xml = packet(1, "original caption");
            fs::write(self.sidecar(), &xml).unwrap();
            record_import(&self.conn, 1, Some(&self.sidecar()), Some(parse_xmp_with_source_text(&xml).unwrap()), true).unwrap();
        }
        fn drain(&self) {
            drain_blocking(&self.conn, true, Instant::now() + Duration::from_secs(5), &mut ExportIndex::default()).unwrap();
        }
    }
    fn packet(rating: i32, description: &str) -> String {
        format!(
            r#"<rdf:RDF xmlns:rdf="{NS_RDF}"><rdf:Description xmlns:xmp="{NS_XMP}" xmlns:dc="{NS_DC}" xmlns:other="urn:foreign" xmp:Rating="{rating}" other:Edit="keep"><dc:description>{description}</dc:description></rdf:Description></rdf:RDF>"#
        )
    }

    #[test]
    fn refresh_that_skips_external_rating_preserves_conflict_baseline() {
        // Issue #669: non-destructive refresh skips an external rating change
        // when Lap already has a non-zero rating; the sync baseline must NOT
        // advance to the skipped value, so a later Lap edit still flags a conflict.
        let lib = Library::new();
        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=4 WHERE id=1", []).unwrap();
        lib.drain();
        assert_eq!(read_xmp_file(&lib.sidecar()).unwrap().rating, Some(4));

        // External app (e.g., darktable) changes rating from 4 to 2.
        let external = packet(2, "original caption");
        fs::write(lib.sidecar(), &external).unwrap();

        // Non-destructive refresh keeps Lap's rating=4.
        super::super::import_xmp_for_file_with_conn(
            1,
            lib.dir.join("photo.jpg").to_str().unwrap(),
            &lib.conn,
            super::super::XmpImportMode::RefreshNonDestructive,
        )
        .unwrap();
        let db_rating: i32 = lib
            .conn
            .query_row("SELECT rating FROM afiles WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(db_rating, 4);

        // Next edit in Lap (4 -> 5) must detect conflict instead of silently
        // overwriting darktable's rating=2.
        lib.conn.execute("UPDATE afiles SET rating=5 WHERE id=1", []).unwrap();
        lib.drain();
        assert_eq!(lib.pending(), 1);
        let conflict: bool = lib
            .conn
            .query_row("SELECT conflict FROM axmp_write_queue WHERE file_id=1", [], |r| r.get(0))
            .unwrap();
        assert!(conflict, "expected XMP conflict after skipped external rating change");
        assert_eq!(read_xmp_file(&lib.sidecar()).unwrap().rating, Some(2));
    }

    #[test]
    fn refresh_that_adopts_external_rating_advances_baseline_without_false_conflict() {
        // Companion check for #669: when Lap has rating=0 and non-destructive
        // refresh adopts an external rating=3, the baseline advances so a later
        // Lap edit (3 -> 4) writes cleanly without a false conflict.
        let lib = Library::new();
        lib.enable();
        let initial = packet(0, "original caption");
        fs::write(lib.sidecar(), &initial).unwrap();
        record_import(
            &lib.conn,
            1,
            Some(&lib.sidecar()),
            Some(parse_xmp_with_source_text(&initial).unwrap()),
            true,
        )
        .unwrap();

        // External app sets rating=3 while Lap still has rating=0.
        fs::write(lib.sidecar(), packet(3, "original caption")).unwrap();
        super::super::import_xmp_for_file_with_conn(
            1,
            lib.dir.join("photo.jpg").to_str().unwrap(),
            &lib.conn,
            super::super::XmpImportMode::RefreshNonDestructive,
        )
        .unwrap();
        let db_rating: i32 = lib
            .conn
            .query_row("SELECT rating FROM afiles WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(db_rating, 3);

        // Next edit in Lap (3 -> 4) should write back cleanly with no conflict.
        lib.conn.execute("UPDATE afiles SET rating=4 WHERE id=1", []).unwrap();
        lib.drain();
        assert_eq!(lib.pending(), 0);
        assert_eq!(read_xmp_file(&lib.sidecar()).unwrap().rating, Some(4));
    }

    #[test]
    fn read_batch_overwrites_catalog_and_skips_missing_sidecars() {
        let lib = Library::new();
        lib.conn
            .execute(
                "INSERT INTO afiles(id,folder_id,name,rating,comments) VALUES(2,1,'missing.jpg',3,'keep')",
                [],
            )
            .unwrap();
        lib.conn
            .execute(
                "INSERT INTO afiles(id,folder_id,name,rating,comments) VALUES(3,1,'broken.jpg',1,'keep-broken')",
                [],
            )
            .unwrap();
        lib.conn
            .execute(
                "UPDATE afiles SET rating=2, comments='old local' WHERE id=1",
                [],
            )
            .unwrap();
        fs::write(lib.sidecar(), packet(5, "external caption")).unwrap();
        fs::write(lib.dir.join("broken.jpg.xmp"), "<broken").unwrap();

        let result = read_batch(&lib.conn, &[1, 2, 3]);
        assert_eq!(result.saved_ids, vec![1]);
        assert_eq!(result.failures.len(), 1);
        assert_eq!(result.failures[0].file_id, 3);
        let (rating, comments): (i32, String) = lib
            .conn
            .query_row("SELECT rating, comments FROM afiles WHERE id=1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(rating, 5);
        assert_eq!(comments, "external caption");
        let (rating2, comments2): (i32, String) = lib
            .conn
            .query_row("SELECT rating, comments FROM afiles WHERE id=2", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(rating2, 3);
        assert_eq!(comments2, "keep");
    }

    #[test]
    fn pending_metadata_is_replayed_after_reopening_the_catalog_and_uses_current_path() {
        let lib = Library::new();
        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=4 WHERE id=1", []).unwrap();
        assert_eq!(lib.pending(), 1);
        assert!(!lib.sidecar().exists());

        let relocated = lib.dir.join("relocated");
        fs::create_dir(&relocated).unwrap();
        fs::rename(lib.dir.join("photo.jpg"), relocated.join("renamed.jpg")).unwrap();
        lib.conn.execute("UPDATE afolders SET path=?1 WHERE id=1", [relocated.to_str().unwrap()]).unwrap();
        lib.conn.execute("UPDATE afiles SET name='renamed.jpg' WHERE id=1", []).unwrap();

        let conn = Connection::open(lib.dir.join("library.db")).unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        drain_blocking(&conn, true, Instant::now() + Duration::from_secs(5), &mut ExportIndex::default()).unwrap();
        assert_eq!(read_xmp_file(&relocated.join("renamed.jpg.xmp")).unwrap().rating, Some(4));
        assert_eq!(lib.pending(), 0);
        assert!(!lib.sidecar().exists());
        assert_eq!(fs::read(relocated.join("renamed.jpg")).unwrap(), b"original");
    }

    #[test]
    fn manual_and_automatic_save_of_raw_primary_preserve_companion_xmp() {
        let lib = Library::new();
        fs::rename(lib.dir.join("photo.jpg"), lib.dir.join("photo.raf")).unwrap();
        fs::write(lib.dir.join("photo.jpg"), b"companion").unwrap();
        let jpeg_xmp = packet(2, "companion caption");
        fs::write(lib.sidecar(), &jpeg_xmp).unwrap();
        lib.conn.execute("UPDATE afiles SET name='photo.raf' WHERE id=1", []).unwrap();
        lib.conn.execute("INSERT INTO afiles(id,folder_id,name,rating) VALUES(2,1,'photo.jpg',2)", []).unwrap();
        lib.conn.execute("UPDATE axmp_sync_control SET enabled=0", []).unwrap();

        lib.conn.execute("UPDATE afiles SET rating=4 WHERE id=1", []).unwrap();
        let saved = super::super::save_batch(&lib.conn, &[1]);
        assert_eq!(saved.saved_ids, vec![1]);
        let raw_xmp = lib.dir.join("photo.raf.xmp");
        assert_eq!(read_xmp_file(&raw_xmp).unwrap().rating, Some(4));
        assert_eq!(fs::read_to_string(lib.sidecar()).unwrap(), jpeg_xmp);

        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=5 WHERE id=1", []).unwrap();
        lib.drain();
        assert_eq!(read_xmp_file(&raw_xmp).unwrap().rating, Some(5));
        assert_eq!(fs::read_to_string(lib.sidecar()).unwrap(), jpeg_xmp);
        assert_eq!(lib.pending(), 0);
    }

    #[test]
    fn unrated_reject_exports_darktable_rating_and_clears_it_on_unflag() {
        let lib = Library::new();
        lib.enable();
        for (rating, flag, exported_rating) in [(0, 2, -1), (0, 0, 0), (0, 1, 0), (0, 2, -1), (4, 2, 4), (0, 2, -1)] {
            lib.conn.execute("UPDATE afiles SET rating=?1,culling_flag=?2 WHERE id=1", [rating, flag]).unwrap();
            lib.drain();
            assert_eq!(lib.pending(), 0);
            let xml = fs::read_to_string(lib.sidecar()).unwrap();
            assert!(xml.contains(&format!(">{exported_rating}</xmp:Rating>")));
            let meta = parse_xmp_with_source_text(&xml).unwrap().0;
            assert_eq!(meta.rating, Some(rating));
            assert_eq!(meta.culling_flag, Some(flag));
        }
    }

    #[test]
    fn culling_edit_preserves_external_rating_as_conflict() {
        let lib = Library::new();
        lib.conn.execute("UPDATE afiles SET rating=1", []).unwrap();
        lib.seed();
        lib.conn.execute("UPDATE afiles SET culling_flag=2", []).unwrap();
        let external = packet(4, "original caption");
        fs::write(lib.sidecar(), &external).unwrap();
        lib.drain();
        assert_eq!(fs::read_to_string(lib.sidecar()).unwrap(), external);
        let conflict: bool = lib.conn.query_row("SELECT conflict FROM axmp_write_queue WHERE file_id=1", [], |r| r.get(0)).unwrap();
        assert!(conflict);
    }

    #[test]
    fn darktable_sidecar_import_unflag_and_star_writeback_without_false_conflict() {
        for (next_rating, next_flag, expected_rating, expect_pick) in [
            (0, 0, 0, false),
            (4, 2, 4, true),
        ] {
            let lib = Library::new();
            let dt = packet(-1, "darktable note");
            fs::write(lib.sidecar(), &dt).unwrap();
            lib.conn.execute("UPDATE afiles SET rating=0,culling_flag=2 WHERE id=1", []).unwrap();
            lib.enable();
            let (meta, text, gps, date, rating_rejected, face_regions) = parse_xmp_with_source_text(&dt).unwrap();
            assert_eq!(meta.rating, Some(0));
            assert_eq!(meta.culling_flag, Some(2));
            assert!(rating_rejected);
            record_import(&lib.conn, 1, Some(&lib.sidecar()), Some((meta, text, gps, date, rating_rejected, face_regions)), true).unwrap();
            lib.conn.execute("UPDATE afiles SET rating=?1,culling_flag=?2 WHERE id=1", [next_rating, next_flag]).unwrap();
            lib.drain();
            assert_eq!(lib.pending(), 0);
            let xml = fs::read_to_string(lib.sidecar()).unwrap();
            assert!(xml.contains(&format!(">{expected_rating}</xmp:Rating>")));
            assert_eq!(xml.contains("xmpDM:pick"), expect_pick);
        }
    }

    #[test]
    fn external_darktable_rating_reject_toggle_is_detected_as_conflict() {
        // Case 1: Lap exported unrated Reject (Rating=-1 + pick=-1), darktable un-rejects (Rating=0 only).
        let lib = Library::new();
        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=0,culling_flag=2 WHERE id=1", []).unwrap();
        lib.drain();
        assert_eq!(lib.pending(), 0);
        let original = fs::read_to_string(lib.sidecar()).unwrap();
        let dt_unrejected = original.replace(">-1</xmp:Rating>", ">0</xmp:Rating>");
        assert_ne!(dt_unrejected, original);
        fs::write(lib.sidecar(), &dt_unrejected).unwrap();
        lib.conn.execute("UPDATE afiles SET rating=4 WHERE id=1", []).unwrap();
        lib.drain();
        assert_eq!(fs::read_to_string(lib.sidecar()).unwrap(), dt_unrejected);
        let conflict: bool = lib.conn.query_row("SELECT conflict FROM axmp_write_queue WHERE file_id=1", [], |r| r.get(0)).unwrap();
        assert!(conflict);

        // Case 2: Lap exported unflagged with pick=0 (Rating=0 + pick=0), darktable rejects (Rating=-1 only).
        let lib = Library::new();
        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=0,culling_flag=1 WHERE id=1", []).unwrap();
        lib.drain();
        lib.conn.execute("UPDATE afiles SET rating=0,culling_flag=0 WHERE id=1", []).unwrap();
        lib.drain();
        assert_eq!(lib.pending(), 0);
        let cleared = fs::read_to_string(lib.sidecar()).unwrap();
        assert!(cleared.contains(">0</xmpDM:pick>"));
        let dt_rejected = cleared.replace(">0</xmp:Rating>", ">-1</xmp:Rating>");
        assert_ne!(dt_rejected, cleared);
        fs::write(lib.sidecar(), &dt_rejected).unwrap();
        lib.conn.execute("UPDATE afiles SET rating=4 WHERE id=1", []).unwrap();
        lib.drain();
        assert_eq!(fs::read_to_string(lib.sidecar()).unwrap(), dt_rejected);
        let conflict: bool = lib.conn.query_row("SELECT conflict FROM axmp_write_queue WHERE file_id=1", [], |r| r.get(0)).unwrap();
        assert!(conflict);

        // Case 3: Both Lap (Reject + description edit) and darktable (Rating=-1) agree on Reject;
        // description was not externally modified, so writeback must succeed without false conflict.
        let lib = Library::new();
        let initial = packet(0, "original caption");
        fs::write(lib.sidecar(), &initial).unwrap();
        lib.enable();
        let (meta, text, gps, date, rating_rejected, face_regions) = parse_xmp_with_source_text(&initial).unwrap();
        record_import(&lib.conn, 1, Some(&lib.sidecar()), Some((meta, text, gps, date, rating_rejected, face_regions)), true).unwrap();
        fs::write(lib.sidecar(), packet(-1, "original caption")).unwrap();
        lib.conn
            .execute(
                "UPDATE afiles SET culling_flag=2,comments='updated caption' WHERE id=1",
                [],
            )
            .unwrap();
        lib.drain();
        assert_eq!(lib.pending(), 0);
        let saved = fs::read_to_string(lib.sidecar()).unwrap();
        assert!(saved.contains(">-1</xmp:Rating>"));
        assert!(saved.contains("updated caption"));
    }

    #[test]
    fn preference_failures_restore_catalog_and_persisted_setting() {
        let lib = Library::new();
        let persisted = std::cell::Cell::new(false);
        lib.conn.execute_batch("CREATE TRIGGER reject_setting BEFORE UPDATE OF enabled ON axmp_sync_control BEGIN SELECT RAISE(ABORT,'rejected'); END;").unwrap();
        assert!(apply_setting(&lib.conn, true, false, |value| { persisted.set(value); Ok(()) }).is_err());
        assert!(!persisted.get());
        lib.conn.execute_batch("DROP TRIGGER reject_setting;").unwrap();
        assert!(apply_setting(&lib.conn, true, false, |_| Err("Cannot save config".into())).is_err());
        let enabled: bool = lib.conn.query_row("SELECT enabled FROM axmp_sync_control", [], |r| r.get(0)).unwrap();
        assert!(!enabled);
        lib.conn.execute_batch("CREATE TABLE setting_fk(parent INTEGER REFERENCES afolders(id) DEFERRABLE INITIALLY DEFERRED);
            CREATE TRIGGER fail_setting_commit AFTER UPDATE OF enabled ON axmp_sync_control BEGIN INSERT INTO setting_fk VALUES(-1); END;").unwrap();
        assert!(apply_setting(&lib.conn, true, false, |value| { persisted.set(value); Ok(()) }).is_err());
        assert!(!persisted.get());
        let enabled: bool = lib.conn.query_row("SELECT enabled FROM axmp_sync_control", [], |r| r.get(0)).unwrap();
        assert!(!enabled);
    }

    #[test]
    fn export_batches_use_scoped_directory_indexes() {
        let lib = Library::new();
        lib.enable();
        let mut cache = ExportIndex::default();
        for rating in [1, 2] {
            lib.conn.execute("UPDATE afiles SET rating=?1", [rating]).unwrap();
            drain_blocking(&lib.conn, true, Instant::now() + Duration::from_secs(5), &mut cache).unwrap();
            assert_eq!(lib.pending(), 0);
            assert_eq!(cache.0.len(), 1);
        }
        let sibling = lib.dir.join("external.jpg.xmp");
        fs::write(&sibling, packet(3, "external")).unwrap();
        assert!(ExportIndex::default().directory(&lib.dir).unwrap().sidecars.values().any(|path| path == &sibling));
    }

    #[test]
    fn opt_in_does_not_export_history_and_disabling_drains_existing_jobs() {
        let lib = Library::new();
        lib.conn.execute("UPDATE afiles SET rating=1", []).unwrap();
        assert_eq!(lib.pending(), 0);
        lib.enable();
        assert_eq!(lib.pending(), 0);
        lib.conn.execute("UPDATE afiles SET rating=4", []).unwrap();
        lib.conn
            .execute("UPDATE axmp_sync_control SET enabled=0", [])
            .unwrap();
        lib.drain();
        assert_eq!(read_xmp_file(&lib.sidecar()).unwrap().rating, Some(4));
        assert_eq!(lib.pending(), 0);
        lib.conn.execute("UPDATE afiles SET rating=5", []).unwrap();
        assert_eq!(lib.pending(), 0);
    }

    #[test]
    fn revisions_coalesce_and_stale_snapshots_cannot_dismiss_new_edits() {
        let lib = Library::new();
        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=1", []).unwrap();
        lib.conn
            .execute("UPDATE afiles SET rating=5,comments='new'", [])
            .unwrap();
        let (revision, mask): (i64, i32) = lib
            .conn
            .query_row("SELECT revision,mask FROM axmp_write_queue", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((revision, mask), (3, 5));
        write_one(&lib.conn, 1, &mut ExportIndex::default(), Some((1, 1))).unwrap();
        assert!(!lib.sidecar().exists());
        record_saved(&lib.conn, 1, &lib.sidecar(), &packet(1, "old"), Some(1)).unwrap();
        assert_eq!(lib.pending(), 1);
        // No sidecar has actually been published in this acknowledgement test.
        lib.conn.execute("DELETE FROM axmp_sync", []).unwrap();
        lib.drain();
        let meta = read_xmp_file(&lib.sidecar()).unwrap();
        assert_eq!(meta.rating, Some(5));
        assert_eq!(meta.description.as_deref(), Some("new"));
        assert_eq!(lib.pending(), 0);
    }

    #[test]
    fn importing_metadata_and_source_text_never_enqueues_writes() {
        let lib = Library::new();
        lib.enable();
        let meta = XmpMetadata {
            rating: Some(4),
            tags: Some(vec!["Imported".into()]),
            ..Default::default()
        };
        super::super::super::merge::apply_with_source_text(
            1,
            &meta,
            &lib.conn,
            XmpImportMode::InitialScan,
            None,
            Some(&super::super::super::model::SourceText {
                title: Some("Imported title".into()),
                ..Default::default()
            }),
            None,
            |_| "xmp_sidecar",
        )
        .unwrap();
        assert_eq!(lib.pending(), 0);
        lib.conn
            .execute("UPDATE afiles SET e_title='Edited title'", [])
            .unwrap();
        let mask: i32 = lib
            .conn
            .query_row("SELECT mask FROM axmp_write_queue", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mask, 32);
        lib.drain();
        assert!(
            fs::read_to_string(lib.sidecar())
                .unwrap()
                .contains("Edited title")
        );
    }

    #[test]
    fn parent_tag_rename_and_deletion_enqueue_descendant_assignments() {
        let lib = Library::new();
        lib.conn
            .execute_batch(
                "INSERT INTO atags(id,name) VALUES(1,'Parent');
            INSERT INTO atags(id,name,parent_id) VALUES(2,'Child',1);
            INSERT INTO afile_tags VALUES(1,2);",
            )
            .unwrap();
        lib.enable();
        lib.conn
            .execute("UPDATE atags SET name='Renamed' WHERE id=1", [])
            .unwrap();
        assert_eq!(lib.pending(), 1);
        lib.drain();
        assert!(
            read_xmp_file(&lib.sidecar())
                .unwrap()
                .hierarchical_tags
                .unwrap()
                .iter()
                .any(|tag| tag.contains("Renamed"))
        );
        lib.conn
            .execute("DELETE FROM atags WHERE id=1", [])
            .unwrap();
        assert_eq!(lib.pending(), 1);
        lib.drain();
        assert!(
            read_xmp_file(&lib.sidecar())
                .unwrap()
                .tags
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn unrelated_external_fields_survive_partial_automatic_write() {
        let lib = Library::new();
        lib.seed();
        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=5", []).unwrap();
        fs::write(lib.sidecar(), packet(1, "external caption")).unwrap();
        lib.drain();
        let xml = fs::read_to_string(lib.sidecar()).unwrap();
        let meta = parse_xmp_str(&xml).unwrap();
        assert_eq!(meta.rating, Some(5));
        assert_eq!(meta.description.as_deref(), Some("external caption"));
        assert!(xml.contains("other:Edit=\"keep\""));
        assert_eq!(lib.pending(), 0);
    }

    #[test]
    fn same_field_external_conflict_survives_retry_and_new_local_edits() {
        let lib = Library::new();
        lib.seed();
        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=5", []).unwrap();
        let external = packet(3, "original caption");
        fs::write(lib.sidecar(), &external).unwrap();
        lib.drain();
        assert_eq!(lib.pending(), 1);
        let blocked: bool = lib
            .conn
            .query_row("SELECT conflict FROM axmp_write_queue", [], |r| r.get(0))
            .unwrap();
        assert!(blocked);
        lib.conn.execute("UPDATE afiles SET rating=4", []).unwrap();
        lib.drain();
        assert_eq!(fs::read_to_string(lib.sidecar()).unwrap(), external);
        // Explicit manual saving is an overwrite decision and dismisses the job.
        assert!(save_batch(&lib.conn, &[1]).failures.is_empty());
        assert_eq!(read_xmp_file(&lib.sidecar()).unwrap().rating, Some(4));
        assert_eq!(lib.pending(), 0);
    }

    #[test]
    fn failed_write_is_durable_and_retries_after_media_returns() {
        let lib = Library::new();
        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=3", []).unwrap();
        fs::remove_file(lib.dir.join("photo.jpg")).unwrap();
        lib.drain();
        assert_eq!(lib.pending(), 1);
        let reopened = Connection::open(lib.dir.join("library.db")).unwrap();
        let error: Option<String> = reopened
            .query_row("SELECT error FROM axmp_write_queue", [], |r| r.get(0))
            .unwrap();
        assert!(error.is_some());
        fs::write(lib.dir.join("photo.jpg"), b"returned").unwrap();
        reopened
            .execute("UPDATE axmp_write_queue SET error=NULL,retry_at=0", [])
            .unwrap();
        lib.drain();
        assert_eq!(lib.pending(), 0);
    }

    #[test]
    fn debounce_has_a_maximum_wait_and_deleting_file_cancels_job() {
        let lib = Library::new();
        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=3", []).unwrap();
        drain_blocking(&lib.conn, false, Instant::now() + Duration::from_secs(2), &mut ExportIndex::default()).unwrap();
        assert_eq!(lib.pending(), 1);
        lib.conn
            .execute("UPDATE axmp_write_queue SET first_at=CAST(unixepoch('subsec')*1000 AS INTEGER)-11000", [])
            .unwrap();
        drain_blocking(&lib.conn, false, Instant::now() + Duration::from_secs(2), &mut ExportIndex::default()).unwrap();
        assert_eq!(lib.pending(), 0);
        lib.conn.execute("UPDATE afiles SET rating=4", []).unwrap();
        lib.conn
            .execute("DELETE FROM afiles WHERE id=1", [])
            .unwrap();
        assert_eq!(lib.pending(), 0);
    }

    #[test]
    fn automatic_write_uses_a_half_second_millisecond_deadline() {
        let lib = Library::new();
        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=4", []).unwrap();
        lib.conn
            .execute(
                &format!("UPDATE axmp_write_queue SET changed_at={NOW_MS}+1000"),
                [],
            )
            .unwrap();
        drain_blocking(&lib.conn, false, Instant::now() + Duration::from_secs(2), &mut ExportIndex::default()).unwrap();
        assert_eq!(lib.pending(), 1);
        lib.conn
            .execute(
                &format!("UPDATE axmp_write_queue SET changed_at={NOW_MS}-750"),
                [],
            )
            .unwrap();
        drain_blocking(&lib.conn, false, Instant::now() + Duration::from_secs(2), &mut ExportIndex::default()).unwrap();
        assert_eq!(lib.pending(), 0);
        assert_eq!(read_xmp_file(&lib.sidecar()).unwrap().rating, Some(4));
    }

    #[test]
    fn old_queue_seconds_are_migrated_once_and_triggers_use_milliseconds() {
        let lib = Library::new();
        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=2", []).unwrap();
        lib.conn.execute_batch("ALTER TABLE axmp_sync_control DROP COLUMN clock_ms;
            UPDATE axmp_write_queue SET first_at=1700000000,changed_at=1700000001,retry_at=1700000061;").unwrap();
        initialize(&lib.conn).unwrap();
        let times = || {
            lib.conn
                .query_row(
                    "SELECT first_at,changed_at,retry_at FROM axmp_write_queue",
                    [],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, i64>(2)?,
                        ))
                    },
                )
                .unwrap()
        };
        assert_eq!(times(), (1700000000000, 1700000001000, 1700000061000));
        initialize(&lib.conn).unwrap();
        assert_eq!(times(), (1700000000000, 1700000001000, 1700000061000));
        lib.conn.execute("UPDATE afiles SET rating=3", []).unwrap();
        assert!(times().1 > 1_700_000_000_000);
    }

    #[test]
    fn queue_notifications_follow_commits_and_ignore_imports_and_rollbacks() {
        let lib = Library::new();
        lib.enable();
        let notification = observe_queue(&lib.conn);
        {
            let tx = lib.conn.unchecked_transaction().unwrap();
            tx.execute("UPDATE afiles SET rating=1", []).unwrap();
            assert!(!notification.committed.load(Ordering::Relaxed));
            tx.rollback().unwrap();
        }
        assert!(!notification.committed.load(Ordering::Relaxed));
        super::super::super::merge::apply_with_state(
            1,
            &XmpMetadata {
                rating: Some(2),
                ..Default::default()
            },
            &lib.conn,
            XmpImportMode::InitialScan,
            None,
        )
        .unwrap();
        assert!(!notification.committed.load(Ordering::Relaxed));
        lib.conn.execute("UPDATE afiles SET rating=3", []).unwrap();
        assert!(notification.committed.load(Ordering::Relaxed));
        // A later rollback must not hide an earlier successful transaction.
        let tx = lib.conn.unchecked_transaction().unwrap();
        tx.execute("UPDATE afiles SET rating=4", []).unwrap();
        tx.rollback().unwrap();
        assert!(notification.committed.load(Ordering::Relaxed));
    }

    #[test]
    fn replay_after_publication_before_acknowledgement_is_idempotent() {
        let lib = Library::new();
        lib.seed();
        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=4", []).unwrap();
        // Simulate a crash after publishing the packet, before updating SQLite.
        fs::write(lib.sidecar(), packet(4, "original caption")).unwrap();
        lib.drain();
        assert_eq!(lib.pending(), 0);
        assert_eq!(read_xmp_file(&lib.sidecar()).unwrap().rating, Some(4));
    }

    #[test]
    fn pending_write_waits_for_file_operations_and_follows_renames() {
        let lib = Library::new();
        lib.seed();
        lib.conn.execute("UPDATE afiles SET rating=4", []).unwrap();
        let operation = super::super::super::files::SidecarLease::mutation().unwrap();
        drain(&lib.conn, true, Instant::now() + Duration::from_secs(5), &mut ExportIndex::default()).unwrap();
        assert_eq!(lib.pending(), 1);
        fs::rename(lib.dir.join("photo.jpg"), lib.dir.join("renamed.jpg")).unwrap();
        fs::rename(lib.sidecar(), lib.dir.join("renamed.jpg.xmp")).unwrap();
        lib.conn
            .execute("UPDATE afiles SET name='renamed.jpg'", [])
            .unwrap();
        drop(operation);
        lib.drain();
        assert_eq!(lib.pending(), 0);
        assert!(!lib.sidecar().exists());
        assert_eq!(
            read_xmp_file(&lib.dir.join("renamed.jpg.xmp"))
                .unwrap()
                .rating,
            Some(4)
        );
    }

    #[test]
    fn transfers_flush_only_their_queued_files_and_folders() {
        struct Restore(Option<String>);
        impl Drop for Restore {
            fn drop(&mut self) {
                crate::t_sqlite::TEST_DB_PATH.with(|path| path.replace(self.0.take()));
            }
        }
        let lib = Library::new();
        lib.seed();
        lib.conn
            .execute(
                "INSERT INTO afiles(id,folder_id,name) VALUES(2,1,'other.jpg')",
                [],
            )
            .unwrap();
        fs::write(lib.dir.join("other.jpg"), b"other").unwrap();
        lib.conn.execute("UPDATE afiles SET rating=4", []).unwrap();
        let _restore = Restore(crate::t_sqlite::TEST_DB_PATH.with(|path| {
            path.replace(Some(
                lib.dir.join("library.db").to_string_lossy().into_owned(),
            ))
        }));
        flush_path(&lib.dir.join("photo.jpg"), false).unwrap();
        assert_eq!(lib.pending(), 1);
        assert_eq!(read_xmp_file(&lib.sidecar()).unwrap().rating, Some(4));
        assert!(!lib.dir.join("other.jpg.xmp").exists());
        flush_path(&lib.dir, false).unwrap();
        assert_eq!(lib.pending(), 0);
        assert_eq!(
            read_xmp_file(&lib.dir.join("other.jpg.xmp"))
                .unwrap()
                .rating,
            Some(4)
        );
    }

    #[test]
    fn explicit_read_replaces_owned_fields_without_requeueing() {
        let lib = Library::new();
        lib.seed();
        lib.enable();
        lib.conn
            .execute(
                "UPDATE afiles SET rating=5,e_title='Local title',comments='local'",
                [],
            )
            .unwrap();
        let tx = lib.conn.unchecked_transaction().unwrap();
        super::super::super::merge::replace_from_sidecar(
            &tx,
            1,
            &XmpMetadata {
                rating: Some(2),
                ..Default::default()
            },
            &super::super::super::model::SourceText::default(),
        )
        .unwrap();
        tx.execute("DELETE FROM axmp_write_queue WHERE file_id=1", [])
            .unwrap();
        tx.commit().unwrap();
        let row: (i32, Option<String>, String) = lib
            .conn
            .query_row("SELECT rating,e_title,comments FROM afiles", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(row, (2, Some(String::new()), String::new()));
        assert_eq!(lib.pending(), 0);
        lib.conn.execute("UPDATE afiles SET rating=3", []).unwrap();
        assert_eq!(lib.pending(), 1);
    }

    #[test]
    fn capture_date_and_gps_automatic_writeback_and_conflict_detection() {
        let lib = Library::new();
        lib.conn
            .execute_batch(
                "ALTER TABLE afiles ADD COLUMN e_date_time TEXT;
                 ALTER TABLE afiles ADD COLUMN taken_date INTEGER;
                 ALTER TABLE afiles ADD COLUMN gps_latitude REAL;
                 ALTER TABLE afiles ADD COLUMN gps_longitude REAL;
                 ALTER TABLE afiles ADD COLUMN gps_altitude REAL;",
            )
            .unwrap();
        initialize(&lib.conn).unwrap();
        lib.seed();
        lib.enable();

        lib.conn
            .execute(
                "UPDATE afiles SET e_date_time='2024-06-15 12:34:56', taken_date=1718454896, gps_latitude=35.6762, gps_longitude=139.6503, gps_altitude=40.5 WHERE id=1",
                [],
            )
            .unwrap();
        assert_eq!(lib.pending(), 1);
        lib.drain();
        assert_eq!(lib.pending(), 0);

        let exported_xml = fs::read_to_string(lib.sidecar()).unwrap();
        let (_, _, exported_gps, exported_date, _, _) =
            super::parse_xmp_with_source_text(&exported_xml).unwrap();
        assert_eq!(exported_date, Some(1718454896));
        assert!((exported_gps.as_ref().unwrap().0 - 35.6762).abs() < 1e-4);

        // External sidecar changes on capture date and GPS block automatic overwrite as a conflict.
        let external = format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{}\"><rdf:Description xmlns:xmp=\"{}\" xmlns:exif=\"{}\" xmp:Rating=\"0\" exif:DateTimeOriginal=\"2022-01-01T00:00:00Z\" exif:GPSLatitude=\"10,0.0000N\" exif:GPSLongitude=\"20,0.0000E\"/></rdf:RDF></x:xmpmeta>",
            super::super::NS_RDF,
            super::super::NS_XMP,
            super::super::NS_EXIF
        );
        fs::write(lib.sidecar(), &external).unwrap();
        lib.conn
            .execute(
                "UPDATE afiles SET taken_date=1700000000, gps_latitude=48.8566, gps_longitude=2.3522 WHERE id=1",
                [],
            )
            .unwrap();
        lib.drain();
        assert_eq!(lib.pending(), 1);
        let conflict: bool = lib
            .conn
            .query_row("SELECT conflict FROM axmp_write_queue WHERE file_id=1", [], |r| r.get(0))
            .unwrap();
        assert!(conflict);
        assert_eq!(fs::read_to_string(lib.sidecar()).unwrap(), external);

        // Manual overwrite clears conflict and writes the new capture date & GPS.
        assert!(save_batch(&lib.conn, &[1]).failures.is_empty());
        assert_eq!(lib.pending(), 0);
        let overwritten_xml = fs::read_to_string(lib.sidecar()).unwrap();
        let (_, _, overwritten_gps, overwritten_date, _, _) =
            super::parse_xmp_with_source_text(&overwritten_xml).unwrap();
        assert_eq!(overwritten_date, Some(1700000000));
        assert!((overwritten_gps.as_ref().unwrap().0 - 48.8566).abs() < 1e-4);
    }

    #[test]
    fn explicit_read_reverts_or_preserves_capture_fields_when_sidecar_omits_them() {
        let lib = Library::new();
        lib.conn
            .execute_batch(
                "ALTER TABLE afiles ADD COLUMN created_at INTEGER;
                 ALTER TABLE afiles ADD COLUMN modified_at INTEGER;
                 ALTER TABLE afiles ADD COLUMN e_date_time TEXT;
                 ALTER TABLE afiles ADD COLUMN taken_date INTEGER;
                 ALTER TABLE afiles ADD COLUMN gps_latitude REAL;
                 ALTER TABLE afiles ADD COLUMN gps_longitude REAL;
                 ALTER TABLE afiles ADD COLUMN gps_altitude REAL;
                 ALTER TABLE afiles ADD COLUMN geo_name TEXT;
                 ALTER TABLE afiles ADD COLUMN geo_admin1 TEXT;
                 ALTER TABLE afiles ADD COLUMN geo_admin2 TEXT;
                 ALTER TABLE afiles ADD COLUMN geo_cc TEXT;",
            )
            .unwrap();
        initialize(&lib.conn).unwrap();
        lib.conn
            .execute(
                "UPDATE afiles SET created_at=1700000000, modified_at=1700000000,
                 e_date_time='2024:06:15 12:34:56', taken_date=1718454896,
                 gps_latitude=35.6762, gps_longitude=139.6503, gps_altitude=40.5,
                 geo_name='Tokyo', geo_cc='JP' WHERE id=1",
                [],
            )
            .unwrap();
        lib.seed();
        let path = lib.dir.join("photo.jpg").to_string_lossy().into_owned();

        // Case 1: No local capture edit (`dirty & (512|1024) == 0`) and no baseline override:
        // reading a sidecar without date/GPS must preserve existing DB EXIF capture data.
        let external_rating_only = packet(4, "external");
        fs::write(lib.sidecar(), &external_rating_only).unwrap();
        let tx = lib.conn.unchecked_transaction().unwrap();
        apply_sidecar_read(&tx, 1, Path::new(&path)).unwrap();
        tx.commit().unwrap();
        let preserved: (Option<String>, Option<i64>, Option<f64>) = lib
            .conn
            .query_row(
                "SELECT e_date_time, taken_date, gps_latitude FROM afiles WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(preserved, (Some("2024:06:15 12:34:56".into()), Some(1718454896), Some(35.6762)));

        // Case 2: Local dirty capture edits when sidecar omits date/GPS:
        // reading external metadata reverts capture fields to native (none on dummy file) and clears dirty bits.
        lib.conn
            .execute(
                "UPDATE axmp_imports SET dirty = dirty | ?1 WHERE file_id=1",
                [schema::CAPTURE_DATE_BIT | schema::GPS_BIT],
            )
            .unwrap();
        let tx = lib.conn.unchecked_transaction().unwrap();
        apply_sidecar_read(&tx, 1, Path::new(&path)).unwrap();
        tx.commit().unwrap();
        let reverted: (Option<String>, Option<f64>, Option<String>, i32) = lib
            .conn
            .query_row(
                "SELECT a.e_date_time, a.gps_latitude, a.geo_name, x.dirty
                 FROM afiles a JOIN axmp_imports x ON x.file_id=a.id WHERE a.id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(reverted.0, None);
        assert_eq!(reverted.1, None);
        assert_eq!(reverted.2, None);
        assert_eq!(reverted.3 & (schema::CAPTURE_DATE_BIT | schema::GPS_BIT), 0);

        // Case 3: Baseline previously recorded sidecar date/GPS, then external sidecar deleted them:
        // reading external metadata reverts capture fields even when dirty bits are clear.
        let sidecar_with_capture = format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{}\" xmlns:xmp=\"{}\" xmlns:exif=\"{}\"><rdf:Description xmp:Rating=\"1\" exif:DateTimeOriginal=\"2024-06-15T12:34:56Z\" exif:GPSLatitude=\"35,40.5720N\" exif:GPSLongitude=\"139,39.0180E\"/></rdf:RDF></x:xmpmeta>",
            super::super::NS_RDF,
            super::super::NS_XMP,
            super::super::NS_EXIF
        );
        fs::write(lib.sidecar(), &sidecar_with_capture).unwrap();
        let tx = lib.conn.unchecked_transaction().unwrap();
        apply_sidecar_read(&tx, 1, Path::new(&path)).unwrap();
        tx.commit().unwrap();
        let dirty_with_capture: i32 = lib
            .conn
            .query_row("SELECT dirty FROM axmp_imports WHERE file_id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            dirty_with_capture & (schema::CAPTURE_DATE_BIT | schema::GPS_BIT),
            schema::CAPTURE_DATE_BIT | schema::GPS_BIT
        );
        lib.conn
            .execute(
                "UPDATE axmp_imports SET dirty = dirty & ~?1 WHERE file_id=1",
                [schema::CAPTURE_DATE_BIT | schema::GPS_BIT],
            )
            .unwrap();
        fs::write(lib.sidecar(), &external_rating_only).unwrap();
        let tx = lib.conn.unchecked_transaction().unwrap();
        apply_sidecar_read(&tx, 1, Path::new(&path)).unwrap();
        tx.commit().unwrap();
        let reverted_from_baseline: (Option<String>, Option<f64>, i32) = lib
            .conn
            .query_row(
                "SELECT a.e_date_time, a.gps_latitude, x.dirty
                 FROM afiles a JOIN axmp_imports x ON x.file_id=a.id WHERE a.id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(reverted_from_baseline, (None, None, dirty_with_capture & !(schema::CAPTURE_DATE_BIT | schema::GPS_BIT)));
    }

    #[test]
    fn persistent_capture_dirty_bits_do_not_widen_auto_writeback_on_existing_sidecar() {
        let lib = Library::new();
        lib.conn
            .execute_batch(
                "ALTER TABLE afiles ADD COLUMN e_date_time TEXT;
                 ALTER TABLE afiles ADD COLUMN taken_date INTEGER;
                 ALTER TABLE afiles ADD COLUMN gps_latitude REAL;
                 ALTER TABLE afiles ADD COLUMN gps_longitude REAL;
                 ALTER TABLE afiles ADD COLUMN gps_altitude REAL;",
            )
            .unwrap();
        initialize(&lib.conn).unwrap();
        lib.seed();
        lib.enable();

        // Simulate a local GPS edit + persistent dirty bit (set by capture metadata commands).
        lib.conn
            .execute(
                "UPDATE afiles SET rating=4, gps_latitude=35.6762, gps_longitude=139.6503 WHERE id=1",
                [],
            )
            .unwrap();
        lib.conn
            .execute(
                "INSERT INTO axmp_imports(file_id, fingerprint, dirty) VALUES(1, 'init', ?1)
                 ON CONFLICT(file_id) DO UPDATE SET dirty = dirty | ?1",
                [schema::GPS_BIT],
            )
            .unwrap();
        lib.drain();
        assert_eq!(lib.pending(), 0);
        let (_, _, parsed_gps, _, _, _) =
            super::super::parse_xmp_with_source_text(&fs::read_to_string(lib.sidecar()).unwrap())
                .unwrap();
        assert!((parsed_gps.expect("initial gps").0 - 35.6762).abs() < 1e-4);

        // External tool edits GPS in the sidecar; Lap keeps persistent GPS dirty bit.
        let external_sidecar = format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{}\" xmlns:xmp=\"{}\" xmlns:dc=\"{}\" xmlns:exif=\"{}\"><rdf:Description xmp:Rating=\"4\" exif:GPSLatitude=\"48,51.4000N\" exif:GPSLongitude=\"2,21.1300E\"><dc:description>original caption</dc:description></rdf:Description></rdf:RDF></x:xmpmeta>",
            super::super::NS_RDF,
            super::super::NS_XMP,
            super::super::NS_DC,
            super::super::NS_EXIF
        );
        fs::write(lib.sidecar(), external_sidecar).unwrap();

        // Now user only changes rating/description in Lap: queued mask must exclude GPS,
        // so auto-writeback neither conflicts on nor overwrites the external GPS.
        lib.conn
            .execute("UPDATE afiles SET rating=5, comments='keep external gps' WHERE id=1", [])
            .unwrap();
        lib.drain();
        let queue_err: Option<(Option<String>, bool)> = lib
            .conn
            .query_row("SELECT error, conflict FROM axmp_write_queue WHERE file_id=1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()
            .unwrap();
        assert_eq!(queue_err, None, "unexpected queue failure/conflict");
        assert_eq!(lib.pending(), 0);

        let updated_xml = fs::read_to_string(lib.sidecar()).unwrap();
        let (meta, _, after_gps, _, _, _) = super::super::parse_xmp_with_source_text(&updated_xml).unwrap();
        assert_eq!(meta.rating, Some(5));
        assert_eq!(meta.description.as_deref(), Some("keep external gps"));
        let gps = after_gps.expect("external gps preserved");
        assert!((gps.0 - 48.856666).abs() < 1e-3);
        assert!((gps.1 - 2.352166).abs() < 1e-3);

        // Persistent GPS dirty bit remains intact for import protection and manual save.
        let dirty: i32 = lib
            .conn
            .query_row("SELECT dirty FROM axmp_imports WHERE file_id=1", [], |r| r.get(0))
            .unwrap();
        assert_ne!(dirty & schema::GPS_BIT, 0);

        assert!(save_batch(&lib.conn, &[1]).failures.is_empty());
        let manual_xml = fs::read_to_string(lib.sidecar()).unwrap();
        let (_, _, manual_gps, _, _, _) = super::super::parse_xmp_with_source_text(&manual_xml).unwrap();
        let manual_gps = manual_gps.expect("manual save exports dirty local gps");
        assert!((manual_gps.0 - 35.6762).abs() < 1e-4);
        assert!((manual_gps.1 - 139.6503).abs() < 1e-4);
    }

    #[test]
    fn reading_external_xmp_preserves_missing_iptc_fields_and_applies_explicit_clears() {
        let lib = Library::new();
        for column in super::schema::IPTC_LOCATION_COLUMNS {
            lib.conn.execute(&format!("ALTER TABLE afiles ADD COLUMN {column} TEXT"), []).unwrap();
        }
        lib.conn.execute_batch(
            "UPDATE afiles SET e_city='Paris', e_state='Local state', e_country='France' WHERE id=1;
             INSERT INTO axmp_imports(file_id, dirty) VALUES(1, 8192);",
        ).unwrap();
        initialize(&lib.conn).unwrap();
        lib.enable();
        lib.conn.execute("UPDATE afiles SET rating=2 WHERE id=1", []).unwrap();
        assert_eq!(lib.pending(), 1);

        let xml = format!(
            r#"<rdf:RDF xmlns:rdf="{NS_RDF}"><rdf:Description xmlns:xmp="{NS_XMP}" xmlns:photoshop="{}" xmp:Rating="4" photoshop:Country=""/></rdf:RDF>"#,
            super::super::NS_PHOTOSHOP,
        );
        fs::write(lib.sidecar(), xml).unwrap();
        let tx = lib.conn.unchecked_transaction().unwrap();
        apply_sidecar_read(&tx, 1, &lib.dir.join("photo.jpg")).unwrap();
        tx.commit().unwrap();

        let values: (i64, String, String, String, i32) = lib.conn.query_row(
            "SELECT rating, e_city, e_state, e_country, dirty
             FROM afiles JOIN axmp_imports ON file_id=id WHERE id=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        ).unwrap();
        assert_eq!((values.0, values.1.as_str(), values.2.as_str(), values.3.as_str()),
            (4, "Paris", "Local state", ""));
        assert_eq!(values.4 & (2048 | 4096 | 8192 | 16384 | 32768), 8192 | 16384);
        assert_eq!(lib.pending(), 0);
    }

    #[test]
    fn iptc_location_external_edit_triggers_conflict_and_preserves_disk_value() {
        let lib = Library::new();
        lib.conn
            .execute_batch(
                "ALTER TABLE afiles ADD COLUMN e_sublocation TEXT;
                 ALTER TABLE afiles ADD COLUMN e_city TEXT;
                 ALTER TABLE afiles ADD COLUMN e_state TEXT;
                 ALTER TABLE afiles ADD COLUMN e_country TEXT;
                 ALTER TABLE afiles ADD COLUMN e_country_code TEXT;",
            )
            .unwrap();
        initialize(&lib.conn).unwrap();
        lib.enable();

        let sidecar_with_city = |city: &str| {
            format!(
                "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{}\" xmlns:xmp=\"{}\" xmlns:dc=\"{}\" xmlns:photoshop=\"{}\"><rdf:Description xmp:Rating=\"4\" photoshop:City=\"{city}\"><dc:description>original caption</dc:description></rdf:Description></rdf:RDF></x:xmpmeta>",
                super::super::NS_RDF,
                super::super::NS_XMP,
                super::super::NS_DC,
                super::super::NS_PHOTOSHOP
            )
        };
        fs::write(lib.sidecar(), sidecar_with_city("Paris")).unwrap();
        super::super::import_xmp_for_file_with_conn(
            1,
            lib.dir.join("photo.jpg").to_str().unwrap(),
            &lib.conn,
            super::super::XmpImportMode::InitialScan,
        )
        .unwrap();
        assert_eq!(lib.pending(), 0);

        // Simulate a pre-v28 baseline that never recorded the City field.
        lib.conn.execute_batch(
            "UPDATE axmp_sync SET snapshot=json_remove(snapshot, '$.fields.4096') WHERE file_id=1;
             UPDATE axmp_imports SET fingerprint=REPLACE(fingerprint, 'embedded-v12:', 'embedded-v11:') WHERE file_id=1;",
        ).unwrap();
        lib.conn
            .execute("UPDATE afiles SET e_city='Bordeaux' WHERE id=1", [])
            .unwrap();
        lib.drain();
        assert_eq!(lib.pending(), 0);
        let (_, disk_text, _, _, _, _) =
            super::super::parse_xmp_with_source_text(&fs::read_to_string(lib.sidecar()).unwrap())
                .unwrap();
        assert_eq!(disk_text.city.as_deref(), Some("Bordeaux"));

        // Local edit queues only e_city (bit 4096).
        lib.conn
            .execute("UPDATE afiles SET e_city='Lyon' WHERE id=1", [])
            .unwrap();
        assert_eq!(lib.pending(), 1);

        // Before the queue flushes, an external tool edits City on disk to Nice.
        fs::write(lib.sidecar(), sidecar_with_city("Nice")).unwrap();
        lib.drain();

        let conflict: bool = lib
            .conn
            .query_row(
                "SELECT conflict FROM axmp_write_queue WHERE file_id=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(conflict, "expected writeback conflict when external tool edited queued e_city");

        // Disk value must remain Nice (not overwritten with Lyon).
        let (_, disk_text, _, _, _, _) =
            super::super::parse_xmp_with_source_text(&fs::read_to_string(lib.sidecar()).unwrap())
                .unwrap();
        assert_eq!(disk_text.city.as_deref(), Some("Nice"));
    }

    #[test]
    fn face_region_mask_writes_named_faces_through_the_durable_queue() {
        let lib = Library::new();
        lib.conn
            .execute_batch(
                "ALTER TABLE afiles ADD COLUMN width INTEGER;
                 ALTER TABLE afiles ADD COLUMN height INTEGER;
                 ALTER TABLE afiles ADD COLUMN e_orientation INTEGER;
                 UPDATE afiles SET width=4000,height=3000,e_orientation=1 WHERE id=1;
                 CREATE TABLE persons (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     name TEXT, created_at INTEGER DEFAULT 0,
                     is_named INTEGER DEFAULT 0, is_hidden INTEGER DEFAULT 0,
                     is_pinned INTEGER DEFAULT 0, cover_face_id INTEGER,
                     thumbnail BLOB, centroid BLOB, centroid_count INTEGER DEFAULT 0,
                     updated_at INTEGER DEFAULT 0
                 );
                 CREATE TABLE faces (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     file_id INTEGER NOT NULL, bbox TEXT NOT NULL, embedding BLOB,
                     person_id INTEGER, created_at INTEGER DEFAULT 0,
                     assignment_source INTEGER DEFAULT 0, is_ignored INTEGER DEFAULT 0,
                     embedding_version INTEGER DEFAULT 1, quality_score REAL DEFAULT 0
                 );",
            )
            .unwrap();
        lib.enable();
        fs::write(lib.sidecar(), packet(1, "original caption")).unwrap();
        record_import(
            &lib.conn,
            1,
            Some(&lib.sidecar()),
            Some(
                parse_xmp_with_source_text(&fs::read_to_string(lib.sidecar()).unwrap()).unwrap(),
            ),
            true,
        )
        .unwrap();
        lib.conn
            .execute(
                "INSERT INTO persons (name, created_at, is_named) VALUES ('Alice', 0, 1)",
                [],
            )
            .unwrap();
        let person_id = lib.conn.last_insert_rowid();
        lib.conn
            .execute(
                "INSERT INTO faces
                    (file_id, bbox, embedding, person_id, created_at,
                     assignment_source, is_ignored, embedding_version, quality_score)
                 VALUES (1, ?1, NULL, ?2, 0, 2, 0, 1, 0)",
                params![
                    r#"{"x":100,"y":200,"width":300,"height":400,"confidence":0.9}"#,
                    person_id
                ],
            )
            .unwrap();

        super::enqueue_files(&lib.conn, &[1], schema::FACE_REGION_BIT).unwrap();
        let (queued_mask, revision): (i32, i64) = lib
            .conn
            .query_row(
                "SELECT mask,revision FROM axmp_write_queue WHERE file_id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(revision, 1);
        assert_ne!(queued_mask & schema::FACE_REGION_BIT, 0);

        lib.drain();
        let written = fs::read_to_string(lib.sidecar()).unwrap();
        let (_, _, _, _, _, regions) =
            super::super::parse_xmp_with_source_text(&written).unwrap();
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].name, "Alice");
        assert_eq!(regions[0].applied_width, Some(4000.0));
        assert_eq!(regions[0].applied_height, Some(3000.0));
        assert!(written.contains("original caption"));
        assert!(written.contains("xmp:Rating=\"1\""));
        assert_eq!(lib.pending(), 0);

        // A later external face edit is not silently overwritten by a local
        // rename; the durable queue reports a conflict instead.
        let external = written.replace(">Alice<", ">Mallory<");
        fs::write(lib.sidecar(), &external).unwrap();
        lib.conn
            .execute("UPDATE persons SET name='Bob' WHERE id=?1", [person_id])
            .unwrap();
        super::enqueue_files(&lib.conn, &[1], schema::FACE_REGION_BIT).unwrap();
        lib.drain();
        let (conflict, pending): (bool, i64) = lib
            .conn
            .query_row(
                "SELECT conflict,
                        (SELECT COUNT(*) FROM axmp_write_queue WHERE file_id=1)
                 FROM axmp_write_queue WHERE file_id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(conflict, "external face-region edits must not be overwritten");
        assert_eq!(pending, 1, "the conflicted write remains retryable");
        let disk = fs::read_to_string(lib.sidecar()).unwrap();
        assert!(disk.contains(">Mallory<"));
        assert!(!disk.contains(">Bob<"));
    }
}
