//! Non-destructive image versions. XMP is authoritative; SQLite indexes the active recipe.
use crate::{metadata::xmp, t_image, t_sqlite};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path, sync::{Arc, LazyLock, atomic::{AtomicBool, Ordering}}};

const SCHEMA_VERSION: u32 = 1;
const RENDER_VERSION: u32 = 1;
const PREVIEW_SIZE: u32 = 4096;
const CACHE_LIMIT: u64 = 512 * 1024 * 1024;
static RENDER_PERMITS: LazyLock<tokio::sync::Semaphore> =
    LazyLock::new(|| tokio::sync::Semaphore::new(2));
static CACHE_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
static RENDER_LOCKS: LazyLock<[tokio::sync::Mutex<()>; 64]> =
    LazyLock::new(|| std::array::from_fn(|_| tokio::sync::Mutex::new(())));

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    size: u64,
    hash: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Version {
    id: String,
    number: u64,
    created_at: String,
    render_version: u32,
    #[serde(default)]
    output_size: Option<[u32; 2]>,
    pub(crate) adjustments: t_image::EditParams,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct EditState {
    schema_version: u32,
    active_version_id: Option<String>,
    next_version_number: u64,
    source: Option<Source>,
    versions: Vec<Version>,
}

impl Default for EditState {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION, active_version_id: None,
            next_version_number: 1, source: None, versions: Vec::new(),
        }
    }
}

impl EditState {
    fn parse(text: Option<&str>) -> Result<Self, String> {
        let Some(text) = text else { return Ok(Self::default()); };
        let state: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let mut ids = std::collections::HashSet::new();
        let mut numbers = std::collections::HashSet::new();
        if state.schema_version != SCHEMA_VERSION
            || state.versions.iter().any(|v| {
                v.render_version != RENDER_VERSION || uuid::Uuid::parse_str(&v.id).is_err()
                    || !ids.insert(&v.id) || !numbers.insert(v.number)
                    || v.number == 0 || v.number >= state.next_version_number
                    || validate(&v.adjustments).is_err()
            })
            || state.active_version_id.is_some() && state.active().is_none()
            || !state.versions.is_empty() && state.source.is_none()
        {
            return Err("Invalid or unsupported image edit history".into());
        }
        Ok(state)
    }

    fn active(&self) -> Option<&Version> {
        let id = self.active_version_id.as_ref()?;
        self.versions.iter().find(|version| &version.id == id)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorState {
    state: EditState,
    revision: String,
    source_revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    warning: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum VersionAction {
    Save { params: t_image::EditParams, #[serde(default)] base_version_id: Option<String> },
    Restore { id: Option<String> },
    Delete { id: String },
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct ActiveEdit {
    version: Version,
    source: Source,
    verified_revision: String,
}

fn revision(text: Option<&str>) -> String {
    blake3::hash(text.unwrap_or_default().as_bytes()).to_hex().to_string()
}

fn source_revision_from_metadata(metadata: &fs::Metadata) -> Result<String, String> {
    let modified = metadata
        .modified()
        .map_err(|e| format!("Failed to read file modified time for cache: {e}"))?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("Invalid file modified time for cache: {e}"))?
        .as_millis();
    Ok(format!("{}:{modified}", metadata.len()))
}

fn source_revision(path: &str) -> Result<String, String> {
    let (size, modified) = t_image::get_file_signature(path)?;
    Ok(format!("{size}:{modified}"))
}

fn hash_source(path: &str) -> Result<Source, String> {
    crate::t_utils::require_local_content(Path::new(path)).map_err(|e| e.to_string())?;
    let before = source_revision(path)?;
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = blake3::Hasher::new();
    let size = io::copy(&mut file, &mut hash).map_err(|e| e.to_string())?;
    if source_revision(path)? != before {
        return Err("Original image changed while reading".into());
    }
    Ok(Source { size, hash: hash.finalize().to_hex().to_string() })
}

fn verify_source(path: &str, state: &EditState) -> Result<String, String> {
    let verified = source_revision(path)?;
    if let Some(expected) = &state.source {
        let actual = hash_source(path)?;
        if actual.size != expected.size || actual.hash != expected.hash {
            return Err("Original image has changed since it was edited".into());
        }
    }
    Ok(verified)
}

pub(crate) fn belongs_to_source(text: &str, path: &Path) -> Result<bool, String> {
    let Ok(state) = EditState::parse(Some(text)) else { return Ok(true); };
    let Some(source) = state.source else { return Ok(true); };
    let actual = hash_source(path.to_str().ok_or("Invalid media path")?)?;
    Ok(actual.size == source.size && actual.hash == source.hash)
}

fn validate(p: &t_image::EditParams) -> Result<(), String> {
    let resize_pixels = u64::from(p.resize.width.unwrap_or(0)) * u64::from(p.resize.height.unwrap_or(0));
    if p.input_width.is_some() != p.input_height.is_some()
        || p.input_width == Some(0) || p.input_height == Some(0)
        || !matches!(p.rotate, 0 | 90 | 180 | 270 | -90 | -180 | -270)
        || !p.crop_angle.is_finite() || p.crop_angle.abs() > 180.0
        || p.crop.x.checked_add(p.crop.width).is_none()
        || p.crop.y.checked_add(p.crop.height).is_none()
        || resize_pixels > 250_000_000
        || p.resize.width.is_some() != p.resize.height.is_some()
        || p.resize.width == Some(0) || p.resize.height == Some(0)
        || p.brightness.is_some_and(|v| !(-100..=100).contains(&v))
        || p.contrast.is_some_and(|v| !(-100.0..=100.0).contains(&v))
        || p.blur.is_some_and(|v| !(0.0..=100.0).contains(&v))
        || p.saturation.is_some_and(|v| !(0.0..=4.0).contains(&v))
        || p.hue_rotate.is_some_and(|v| !(-360..=360).contains(&v))
        || p.filter.as_deref().is_some_and(|v| !matches!(v, "grayscale" | "sepia" | "invert"))
    {
        return Err("Invalid image edit parameters".into());
    }
    Ok(())
}

fn output_size(p: &t_image::EditParams) -> Option<[u32; 2]> {
    if let (Some(width), Some(height)) = (p.resize.width, p.resize.height) {
        return Some([width, height]);
    }
    if p.crop.width > 0 && p.crop.height > 0 {
        return Some([p.crop.width, p.crop.height]);
    }
    let (mut width, mut height) = (p.input_width?, p.input_height?);
    if p.rotate % 180 != 0 { std::mem::swap(&mut width, &mut height); }
    if p.crop_angle != 0.0 {
        let (sin, cos) = p.crop_angle.to_radians().sin_cos();
        let (w, h) = (width as f32, height as f32);
        width = (w * cos.abs() + h * sin.abs()).ceil() as u32;
        height = (h * cos.abs() + w * sin.abs()).ceil() as u32;
    }
    Some([width, height])
}

fn is_identity(p: &t_image::EditParams) -> bool {
    !p.flip_horizontal && !p.flip_vertical && p.rotate == 0 && p.crop_angle == 0.0
        && p.crop.width == 0 && p.crop.height == 0 && p.resize.width.is_none()
        && p.filter.is_none() && p.brightness.unwrap_or(0) == 0
        && p.contrast.unwrap_or(0.0) == 0.0 && p.blur.unwrap_or(0.0) == 0.0
        && p.hue_rotate.unwrap_or(0) == 0 && p.saturation.unwrap_or(1.0) == 1.0
}

pub(crate) fn initialize(conn: &Connection) -> Result<(), String> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS aimage_edits (
        file_id INTEGER PRIMARY KEY REFERENCES afiles(id) ON DELETE CASCADE,
        active TEXT,
        version_count INTEGER NOT NULL,
        fingerprint TEXT NOT NULL,
        sidecar_stamp TEXT NOT NULL
    )").map_err(|e| e.to_string())
}

fn format_sidecar_stamp(path: &Path, metadata: &fs::Metadata) -> Result<String, String> {
    Ok(format!("{path:?}:{}:{:?}", metadata.len(), metadata.modified().map_err(|e| e.to_string())?))
}

fn sidecar_stamp(path: &Path) -> Result<String, String> {
    let metadata = fs::metadata(path).map_err(|e| e.to_string())?;
    format_sidecar_stamp(path, &metadata)
}

pub(crate) fn sidecar_is_unchanged(
    file_type: i64,
    media_meta: &fs::Metadata,
    sidecar: Option<&Path>,
    sidecar_meta: Option<&fs::Metadata>,
    existing_active: Option<&str>,
    existing_stamp: Option<&str>,
) -> bool {
    if !matches!(file_type, 1 | 3) {
        return true;
    }
    let stamp = match (sidecar, sidecar_meta) {
        (Some(path), Some(meta)) => match format_sidecar_stamp(path, meta) {
            Ok(stamp) => Some(stamp),
            Err(_) => return false,
        },
        (None, _) => None,
        (Some(_), None) => return false,
    };
    if sidecar.is_none() && existing_stamp.is_none() {
        return true;
    }
    if stamp.as_deref() != existing_stamp {
        return false;
    }
    let Some(active_json) = existing_active else {
        return true;
    };
    let Ok(active) = serde_json::from_str::<ActiveEdit>(active_json) else {
        return false;
    };
    source_revision_from_metadata(media_meta).ok().as_deref()
        == Some(active.verified_revision.as_str())
}

fn index_state(conn: &Connection, file_id: i64, state: &EditState, verified: String, fingerprint: &str, stamp: Option<&str>) -> Result<(), String> {
    let Some(stamp) = stamp else {
        conn.execute("DELETE FROM aimage_edits WHERE file_id=?1", [file_id])
            .map_err(|e| e.to_string())?;
        return Ok(());
    };
    let active = state.active().zip(state.source.as_ref())
        .map(|(version, source)| serde_json::to_string(&ActiveEdit {
            version: version.clone(), source: source.clone(), verified_revision: verified,
        }))
        .transpose().map_err(|e| e.to_string())?;
    conn.execute("INSERT INTO aimage_edits(file_id,active,version_count,fingerprint,sidecar_stamp)
        VALUES(?1,?2,?3,?4,?5) ON CONFLICT(file_id) DO UPDATE SET
        active=excluded.active,version_count=excluded.version_count,fingerprint=excluded.fingerprint,sidecar_stamp=excluded.sidecar_stamp",
        params![file_id, active, state.versions.len(), fingerprint, stamp])
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn active(file_id: i64) -> Result<Option<ActiveEdit>, String> {
    let conn = t_sqlite::open_conn()?;
    let data: Option<String> = conn.query_row(
        "SELECT active FROM aimage_edits WHERE file_id=?1", [file_id], |row| row.get(0)
    ).optional().map_err(|e| e.to_string())?.flatten();
    data.map(|json| serde_json::from_str(&json).map_err(|e| e.to_string())).transpose()
}

pub(crate) fn active_by_path(path: &str) -> Result<Option<ActiveEdit>, String> {
    let Some(parent) = Path::new(path).parent().and_then(Path::to_str) else { return Ok(None); };
    let Some(folder) = t_sqlite::AFolder::fetch(parent)? else { return Ok(None); };
    let Some(id) = folder.id else { return Ok(None); };
    let Some(file) = t_sqlite::AFile::fetch(id, path)? else { return Ok(None); };
    if file.edit_version_id.is_none() { return Ok(None); }
    active(file.id.unwrap_or_default())
}

/// Incremental scan/refresh only. Ordinary thumbnail requests never read sidecars.
pub(crate) fn refresh(file_id: i64, path: &str, conn: &Connection) -> Result<bool, String> {
    if !matches!(crate::t_utils::get_file_type(path), Some(1 | 3)) { return Ok(false); }
    let sidecar = xmp::find_xmp_sidecar(Path::new(path));
    let stamp = sidecar.as_deref().map(sidecar_stamp).transpose()?;
    let existing: Option<(String, Option<String>, String)> = conn.query_row(
        "SELECT fingerprint,active,sidecar_stamp FROM aimage_edits WHERE file_id=?1", [file_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    ).optional().map_err(|e| e.to_string())?;
    if sidecar.is_none() && existing.is_none() { return Ok(false); }
    if let Some((_, active, previous_stamp)) = &existing {
        if stamp.as_ref() == Some(previous_stamp) {
            if let Some(active) = active {
                let active: ActiveEdit = serde_json::from_str(active).map_err(|e| e.to_string())?;
                if source_revision(path)? == active.verified_revision { return Ok(false); }
            } else {
                return Ok(false);
            }
        }
    }
    let text = if let Some(path) = sidecar.as_deref() {
        xmp::read_edit_sidecar(path)?
    } else {
        // Only remove an existing index after confirming the folder is readable.
        fs::read_dir(Path::new(path).parent().ok_or("Missing image folder")?)
            .map_err(|e| e.to_string())?.try_for_each(|entry| entry.map(|_| ())).map_err(|e| e.to_string())?;
        None
    };
    let mut state = EditState::parse(text.as_deref())?;
    let mut matched = text.is_some();
    if let Some(text) = text.as_deref() {
        if xmp::shared_edit_sidecar(Path::new(path))? && !belongs_to_source(text, Path::new(path))? {
            state = EditState::default();
            matched = false;
        }
    }
    let fingerprint = revision(if matched { text.as_deref() } else { None });
    let verified = if state.active().is_some() { verify_source(path, &state)? } else { String::new() };
    index_state(conn, file_id, &state, verified, &fingerprint, stamp.as_deref())?;
    Ok(existing.as_ref().is_some_and(|(before, _, _)| before != &fingerprint) || matched)
}

fn editor_state(file_id: i64) -> Result<(String, EditState, Option<String>, String), String> {
    let file = t_sqlite::AFile::get_file_info(file_id)?.ok_or("Image not found")?;
    if !matches!(file.file_type, Some(1 | 3)) { return Err("This media type cannot be edited".into()); }
    let path = file.file_path.ok_or("Image path not found")?;
    let text = xmp::read_edit_settings(Path::new(&path))?;
    let mut state = EditState::parse(text.as_deref())?;
    if let Some(text) = text.as_deref() {
        if xmp::shared_edit_sidecar(Path::new(&path))? && !belongs_to_source(text, Path::new(&path))? {
            state = EditState::default();
        }
    }
    let source = source_revision(&path)?;
    Ok((path, state, text, source))
}

#[tauri::command]
pub async fn load_image_versions(library_id: String, file_id: i64) -> Result<EditorState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::t_cmds::with_current_library(&library_id, || {
            let (path, state, text, source_revision) = editor_state(file_id)?;
            let verified = if state.active().is_some() { verify_source(&path, &state)? } else { String::new() };
            let revision = revision(text.as_deref());
            let stamp = xmp::find_xmp_sidecar(Path::new(&path)).as_deref().map(sidecar_stamp).transpose()?;
            index_state(&*t_sqlite::open_conn()?, file_id, &state, verified, &revision, stamp.as_deref())?;
            Ok(EditorState { state, revision, source_revision, warning: None })
        })
    }).await.map_err(|e| e.to_string())?
}

struct ChangeOutcome {
    changed: bool,
    reset_rotation: bool,
}

fn apply_change(state: &mut EditState, path: &str, change: VersionAction) -> Result<ChangeOutcome, String> {
    let mut reset_rotation = false;
    match change {
        VersionAction::Save { mut params, base_version_id } => {
            if params.source_file_path != path { return Err("Image source changed".into()); }
            validate(&params)?;
            params.source_file_path.clear();
            params.dest_file_path.clear();
            params.output_format.clear();
            params.quality = None;
            if state.active().is_some_and(|v| v.adjustments == params) {
                return Ok(ChangeOutcome { changed: false, reset_rotation: false });
            }
            if is_identity(&params) {
                let changed = state.active_version_id.take().is_some();
                return Ok(ChangeOutcome { changed, reset_rotation: false });
            }
            if let Some(base) = base_version_id.as_deref() {
                if let Some(version) = state.versions.iter().find(|v| v.id == base && v.adjustments == params) {
                    state.active_version_id = Some(version.id.clone());
                    return Ok(ChangeOutcome { changed: true, reset_rotation: false });
                }
            }
            if state.source.is_none() { state.source = Some(hash_source(path)?); }
            let id = uuid::Uuid::new_v4().to_string();
            let number = state.next_version_number;
            state.next_version_number = number.checked_add(1).ok_or("No more version numbers")?;
            state.versions.push(Version {
                id: id.clone(), number, created_at: chrono::Utc::now().to_rfc3339(),
                render_version: RENDER_VERSION, output_size: output_size(&params), adjustments: params,
            });
            state.active_version_id = Some(id);
            reset_rotation = true;
        }
        VersionAction::Restore { id } => {
            if id.as_ref().is_some_and(|id| !state.versions.iter().any(|v| &v.id == id)) {
                return Err("Image version not found".into());
            }
            state.active_version_id = id;
        }
        VersionAction::Delete { id } => {
            if !state.versions.iter().any(|v| v.id == id) { return Err("Image version not found".into()); }
            state.versions.retain(|v| v.id != id);
            if state.active_version_id.as_deref() == Some(&id) { state.active_version_id = None; }
            if state.versions.is_empty() { state.source = None; }
        }
    }
    Ok(ChangeOutcome { changed: true, reset_rotation })
}

#[tauri::command]
pub async fn change_image_version(
    library_id: String, file_id: i64, expected_revision: String,
    expected_source_revision: String, change: VersionAction, thumbnail_size: u32,
) -> Result<EditorState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::t_cmds::with_current_library(&library_id, || {
            let (path, mut state, text, source_revision) = editor_state(file_id)?;
            if expected_revision != revision(text.as_deref()) || expected_source_revision != source_revision {
                return Err("Image or edit versions changed. Reopen the editor and retry.".into());
            }
            let verified = verify_source(&path, &state)?;
            let previous_active = state.active_version_id.clone();
            let outcome = apply_change(&mut state, &path, change)?;
            if !outcome.changed {
                return Ok(EditorState { state, revision: expected_revision, source_revision, warning: None });
            }
            if self::source_revision(&path)? != source_revision {
                return Err("Original changed while saving edits".into());
            }
            let settings = serde_json::to_string(&state).map_err(|e| e.to_string())?;
            xmp::write_edit_settings(Path::new(&path), text.as_deref(), &settings)?;
            let revision = revision(Some(&settings));
            let index_result = (|| {
                let stamp = xmp::find_xmp_sidecar(Path::new(&path)).as_deref().map(sidecar_stamp).transpose()?
                    .ok_or("Saved XMP could not be located")?;
                let conn = t_sqlite::open_conn()?;
                let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
                index_state(&tx, file_id, &state, verified.clone(), &revision, Some(&stamp))?;
                if outcome.reset_rotation {
                    tx.execute("UPDATE afiles SET rotate=0 WHERE id=?1", [file_id]).map_err(|e| e.to_string())?;
                }
                tx.commit().map_err(|e| e.to_string())
            })();
            let warning = index_result.err().map(|error| format!("Edits saved to XMP, but refreshing the catalog failed: {error}"));
            if warning.is_none() && previous_active != state.active_version_id {
                if let Some((version, source)) = state.active().zip(state.source.as_ref()) {
                    let edit = ActiveEdit { version: version.clone(), source: source.clone(), verified_revision: verified };
                    let album = t_sqlite::AFile::get_file_info(file_id).ok().flatten().and_then(|f| f.album_id);
                    let library = library_id.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(error) = edit.bytes(&library, &path, None, None, false, false, None).await {
                            eprintln!("Edited preview generation failed: {error}");
                        }
                        if let Err(error) = edit.bytes(&library, &path, Some(thumbnail_size.clamp(64, 2048)), album, false, false, None).await {
                            eprintln!("Edited thumbnail generation failed: {error}");
                        }
                    });
                }
            }
            Ok(EditorState { state, revision, source_revision, warning })
        })
    }).await.map_err(|e| e.to_string())?
}

impl ActiveEdit {
    pub(crate) fn raw_source(&self) -> &'static str {
        match self.version.adjustments.raw_display_options {
            Some(options) if options.embedded() => "embedded",
            Some(options) if options.auto_bright => "brightened",
            Some(_) => "rendered",
            None => "image",
        }
    }

    pub(crate) async fn render(&self, path: &str) -> Result<image::DynamicImage, String> {
        self.render_size(path, None).await
    }

    async fn render_size(&self, path: &str, size: Option<u32>) -> Result<image::DynamicImage, String> {
        let mut params = self.version.adjustments.clone();
        params.source_file_path = path.to_owned();
        let edit = self.clone();
        tauri::async_runtime::spawn_blocking(move || {
            edit.check_source(&params.source_file_path)?;
            tauri::async_runtime::block_on(t_image::get_edited_image_for_size(&params, size))
        }).await.map_err(|e| e.to_string())?
    }

    fn check_source(&self, path: &str) -> Result<String, String> {
        let current = source_revision(path)?;
        if current != self.verified_revision {
            let now = hash_source(path)?;
            if now.size != self.source.size || now.hash != self.source.hash {
                return Err("Original image has changed since it was edited".into());
            }
        }
        Ok(current)
    }

    pub(crate) async fn bytes(
        &self, library: &str, path: &str, size: Option<u32>, album_id: Option<i64>,
        full_size: bool, cached_only: bool, request: Option<Arc<AtomicBool>>,
    ) -> Result<Vec<u8>, String> {
        // Full-resolution requests are transient; rendered previews share the custom cache root.
        let size = size.unwrap_or(PREVIEW_SIZE);
        let target = (!full_size).then_some(size);
        let identity = serde_json::to_string(&self.version).map_err(|e| e.to_string())?;
        let check_active = || {
            if request.as_ref().is_some_and(|request| !request.load(Ordering::Relaxed)) {
                Err("Edited preview superseded".to_string())
            } else { Ok(()) }
        };
        check_active()?;
        let cache_key = |target_size: u32| {
            let hash = blake3::hash(format!("edit-v{RENDER_VERSION}:{}:{identity}:{target_size}", self.source.hash).as_bytes());
            format!("{}_{}", self.version.id, hash.to_hex())
        };
        let library = library.to_owned();
        let key_string = cache_key(size);
        let cache_lookup = |edit: ActiveEdit, path: String, library: String, key: String| {
            tauri::async_runtime::spawn_blocking(move || {
                let source = edit.check_source(&path)?;
                let _access = crate::t_cache_storage::access()?;
                let bytes = if full_size { None } else { fs::read(cache_path(&library, album_id, &key)?).ok() };
                Ok::<_, String>((source, bytes))
            })
        };
        let (current, cached) = cache_lookup(self.clone(), path.to_owned(), library.clone(), key_string.clone())
            .await.map_err(|e| e.to_string())??;
        if let Some(bytes) = cached { check_active()?; return Ok(bytes); }
        if cached_only { return Err("Edited preview not cached".into()); }
        let version_key = blake3::hash(identity.as_bytes());
        let _key = RENDER_LOCKS[version_key.as_bytes()[0] as usize % RENDER_LOCKS.len()].lock().await;
        check_active()?;
        let (_, cached) = cache_lookup(self.clone(), path.to_owned(), library.clone(), key_string.clone())
            .await.map_err(|e| e.to_string())??;
        if let Some(bytes) = cached { check_active()?; return Ok(bytes); }
        let _permit = RENDER_PERMITS.acquire().await.map_err(|e| e.to_string())?;
        check_active()?;
        let preview = if album_id.is_some() && !full_size && size < PREVIEW_SIZE {
            let preview_key = cache_key(PREVIEW_SIZE);
            let library = library.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _access = crate::t_cache_storage::access().ok()?;
                let bytes = fs::read(cache_path(&library, None, &preview_key).ok()?).ok()?;
                image::load_from_memory(&bytes).ok()
            }).await.ok().flatten()
        } else { None };
        let image = match preview {
            Some(image) => image,
            None => self.render_size(path, target).await?,
        };
        check_active()?;
        let bytes = tauri::async_runtime::spawn_blocking(move || {
            let image = if full_size || image.width().max(image.height()) <= size { image } else { image.thumbnail(size, size) };
            let has_alpha = image.as_rgba8().map(|rgba| rgba.pixels().any(|p| p[3] != 255))
                .unwrap_or_else(|| image.color().has_alpha());
            if !has_alpha {
                return crate::t_jpeg::encode_rgb8(&image.to_rgb8(), 85);
            }
            let mut output = io::Cursor::new(Vec::new());
            image.write_to(&mut output, image::ImageFormat::Png).map_err(|e| e.to_string())?;
            Ok::<_, String>(output.into_inner())
        }).await.map_err(|e| e.to_string())??;
        check_active()?;
        let path = path.to_owned();
        tauri::async_runtime::spawn_blocking(move || {
            if source_revision(&path)? != current { return Err("Original image changed while rendering".into()); }
            if full_size { return Ok(bytes); }
            let _access = crate::t_cache_storage::access()?;
            let _write = CACHE_WRITE.lock().map_err(|e| e.to_string())?;
            if let Ok(cache) = cache_path(&library, album_id, &key_string) {
                if let Some(dir) = cache.parent() {
                    if fs::create_dir_all(dir).is_ok() {
                        let temp = cache.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
                        if fs::write(&temp, &bytes).is_ok() { let _ = fs::rename(&temp, &cache); }
                        let _ = fs::remove_file(temp);
                        if album_id.is_none() { prune(dir); }
                    }
                }
            }
            Ok(bytes)
        }).await.map_err(|e| e.to_string())?
    }
}

fn cache_path(library: &str, album_id: Option<i64>, key: &str) -> Result<std::path::PathBuf, String> {
    let library_root = crate::t_cache_storage::root()?.join(library);
    let dir = match album_id {
        Some(id) => library_root.join(id.to_string()).join("edit-thumbnails"),
        None => library_root.join("edit-previews"),
    };
    Ok(dir.join(key))
}

fn prune(dir: &Path) {
    let mut entries: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().is_some() { return None; }
            let metadata = entry.metadata().ok()?;
            Some((path, metadata.len(), metadata.modified().ok()?))
        }).collect();
    let mut total: u64 = entries.iter().map(|entry| entry.1).sum();
    entries.sort_by_key(|entry| entry.2);
    for (path, size, _) in entries {
        if total <= CACHE_LIMIT { break; }
        if fs::remove_file(path).is_ok() { total = total.saturating_sub(size); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestFolder(std::path::PathBuf);
    impl TestFolder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("lap-image-edits-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn image(&self, name: &str) -> String {
            let path = self.0.join(name);
            image::RgbImage::from_fn(80, 60, |x, y| image::Rgb([x as u8, y as u8, 40]))
                .save(&path).unwrap();
            path.to_str().unwrap().to_owned()
        }
    }
    impl Drop for TestFolder {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    fn recipe(path: &str, brightness: i32) -> t_image::EditParams {
        serde_json::from_value(serde_json::json!({
            "sourceFilePath": path, "inputWidth": 80, "inputHeight": 60, "orientation": 1,
            "flipHorizontal": false, "flipVertical": false, "rotate": 0, "cropAngle": 0,
            "crop": {"x": 10, "y": 10, "width": 40, "height": 30},
            "resize": {"width": null, "height": null}, "brightness": brightness
        })).unwrap()
    }

    fn save(state: &mut EditState, path: &str, brightness: i32) -> ChangeOutcome {
        apply_change(state, path, VersionAction::Save {
            params: recipe(path, brightness), base_version_id: None,
        }).unwrap()
    }

    #[test]
    fn saves_restores_and_deletes_versions_without_touching_original() {
        let folder = TestFolder::new();
        let media = folder.image("photo.png");
        let before = fs::read(&media).unwrap();
        let modified = fs::metadata(&media).unwrap().modified().unwrap();
        let sidecar = folder.0.join("photo.png.xmp");
        fs::write(&sidecar, r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:custom="urn:custom"><xmp:Rating>4</xmp:Rating><custom:Keep>third party</custom:Keep></rdf:Description></rdf:RDF></x:xmpmeta>"#).unwrap();
        let mut state = EditState::default();
        assert!(save(&mut state, &media, 10).changed);
        let v1 = state.active_version_id.clone().unwrap();
        assert!(!save(&mut state, &media, 10).changed);
        let first = serde_json::to_string(&state).unwrap();
        xmp::write_edit_settings(Path::new(&media), None, &first).unwrap();
        assert!(save(&mut state, &media, 20).changed);
        let v2 = state.active_version_id.clone().unwrap();
        let second = serde_json::to_string(&state).unwrap();
        xmp::write_edit_settings(Path::new(&media), Some(&first), &second).unwrap();
        assert!(xmp::write_edit_settings(Path::new(&media), Some(&first), &first).is_err());

        let mut restored = EditState::parse(xmp::read_edit_settings(Path::new(&media)).unwrap().as_deref()).unwrap();
        apply_change(&mut restored, &media, VersionAction::Restore { id: None }).unwrap();
        assert!(restored.active().is_none());
        assert_eq!(restored.versions.len(), 2);
        apply_change(&mut restored, &media, VersionAction::Restore { id: Some(v1.clone()) }).unwrap();
        assert_eq!(restored.active().unwrap().adjustments.brightness, Some(10));
        assert!(save(&mut restored, &media, 30).changed);
        assert_eq!(restored.active().unwrap().number, 3);
        apply_change(&mut restored, &media, VersionAction::Delete { id: v2 }).unwrap();
        let final_state = serde_json::to_string(&restored).unwrap();
        xmp::write_edit_settings(Path::new(&media), Some(&second), &final_state).unwrap();
        assert_eq!(fs::read(&media).unwrap(), before);
        assert_eq!(fs::metadata(&media).unwrap().modified().unwrap(), modified);
        assert_eq!(xmp::read_xmp_file(&sidecar).unwrap().rating, Some(4));
        assert!(fs::read_to_string(sidecar).unwrap().contains("<custom:Keep>third party</custom:Keep>"));
        assert!(!final_state.contains(&media));
        assert_eq!(restored.versions[0].id, v1);
    }

    #[test]
    fn shared_xmp_is_forked_for_actual_media_and_index_can_be_rebuilt() {
        let folder = TestFolder::new();
        let jpeg = folder.image("pair.jpg");
        let raw = folder.0.join("pair.nef");
        fs::write(&raw, b"raw fixture").unwrap();
        let shared = folder.0.join("pair.xmp");
        let xml = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/"><xmp:Rating>3</xmp:Rating></rdf:Description></rdf:RDF>"#;
        fs::write(&shared, xml).unwrap();
        let mut state = EditState::default();
        save(&mut state, &jpeg, 10);
        let text = serde_json::to_string(&state).unwrap();
        xmp::write_edit_settings(Path::new(&jpeg), None, &text).unwrap();
        assert_eq!(fs::read_to_string(&shared).unwrap(), xml);
        assert_eq!(xmp::read_edit_settings(&raw).unwrap(), None);
        assert_eq!(xmp::read_xmp_file(&folder.0.join("pair.jpg.xmp")).unwrap().rating, Some(3));

        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afiles(id INTEGER PRIMARY KEY); INSERT INTO afiles VALUES(1),(2);").unwrap();
        initialize(&conn).unwrap();
        assert!(refresh(1, &jpeg, &conn).unwrap());
        assert!(!refresh(1, &jpeg, &conn).unwrap());
        assert!(!refresh(2, raw.to_str().unwrap(), &conn).unwrap());
        let active: String = conn.query_row("SELECT active FROM aimage_edits WHERE file_id=1", [], |row| row.get(0)).unwrap();
        assert_eq!(serde_json::from_str::<ActiveEdit>(&active).unwrap().version.id, state.active().unwrap().id);

        // If a stem sidecar already holds edits for one file, refreshing a new companion ignores them.
        let other = folder.image("pair2.jpg");
        let other_raw = folder.0.join("pair2.nef");
        fs::write(&other_raw, b"other raw").unwrap();
        let mut other_state = EditState::default();
        save(&mut other_state, &other, 15);
        let shared2 = folder.0.join("pair2.xmp");
        fs::write(&shared2, format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:lap="http://ns.lap.app/1.0/"><lap:EditSettings>{}</lap:EditSettings></rdf:Description></rdf:RDF></x:xmpmeta>"#,
            serde_json::to_string(&other_state).unwrap()
        )).unwrap();
        conn.execute("INSERT INTO afiles VALUES(3)", []).unwrap();
        assert!(!refresh(3, other_raw.to_str().unwrap(), &conn).unwrap());
    }

    #[test]
    fn render_targets_use_the_saved_crop_and_validate_source_dimensions() {
        let folder = TestFolder::new();
        let path = folder.image("crop.png");
        let params = recipe(&path, 10);
        let (full, small) = tauri::async_runtime::block_on(async {
            let full = t_image::get_edited_image(&params).await.unwrap();
            let small = t_image::get_edited_image_for_size(&params, Some(20)).await.unwrap();
            (full, small)
        });
        assert_eq!((full.width(), full.height()), (40, 30));
        assert_eq!((small.width(), small.height()), (20, 15));
        let mut state = EditState::default();
        save(&mut state, &path, 10);
        fs::write(&path, b"new original").unwrap();
        assert!(verify_source(&path, &state).is_err());
    }
}
