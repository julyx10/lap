//! XMP sidecar import, non-destructive writeback, and local-edit protection.
//!
//! Handles discovery and namespace-aware, non-destructive parsing of `.xmp` sidecar
//! files (compatible with darktable, Adobe Lightroom / Camera Raw, RapidRAW,
//! Capture One, digiKam, etc.).
//!
//! ## Field Mappings
//!
//! | Lap Field | Canonical Namespace URI | XMP Property / Element | Mapping Rules |
//! | :--- | :--- | :--- | :--- |
//! | `afiles.is_favorite` | `https://github.com/julyx10/lap/ns/1.0/` | `lap:Favorite` | Boolean; missing remains `None`; independent of rating, picks and labels. Lap-specific interoperability. |
//! | `afiles.rating` | `http://ns.adobe.com/xap/1.0/` | `xmp:Rating` (`xap:Rating`) | Import: `0..=5` → `Some(0..=5)`; `""` → `Some(0)`; `-1` → `Some(0)` (and sets reject flag if unflagged); missing → `None`. Export: unrated Reject (`rating == 0 && culling_flag == 2`) writes `-1` (darktable/XMP spec); starred Reject retains its star rating; unflagging writes back `0`. |
//! | `afiles.culling_flag` | `http://ns.adobe.com/xmp/1.0/DynamicMedia/`<br>`http://darktable.sf.net/`<br>`http://ns.adobe.com/xap/1.0/` | `xmpDM:pick` / `xmpDM:good`<br>`darktable:rejected`<br>`xmp:Rating="-1"` / `xmp:Label` | `xmpDM:pick="1"` or `xmp:Label="Pick"\|"Select"` → `Some(1)` (Pick)<br>`xmpDM:pick="-1"` or `darktable:rejected="1"` or `xmp:Rating="-1"` or `xmp:Label="Reject"\|"Rejected"` → `Some(2)` (Reject)<br>`xmpDM:pick="0"` or `darktable:rejected="0"` → `Some(0)` (Unflagged)<br>missing → `None`. Export omits `xmpDM:pick="0"` when unflagged and no prior culling property existed. |
//! | `atags` / `afile_tags` | See `schema` | Registered keyword formats | Shared import, path normalization and explicit write capabilities |
//! | `afiles.comments` | `http://purl.org/dc/elements/1.1/`<br>`http://ns.adobe.com/exif/1.0/`<br>`http://ns.adobe.com/photoshop/1.0/` | `dc:description` (`rdf:Alt`)<br>`photoshop:Caption`<br>`exif:UserComment` (`rdf:Alt`) | Priority: `dc:description` (`xml:lang="x-default"` preferred) → `photoshop:Caption` → `exif:UserComment`; empty element/attr → `Some("")`; missing → `None` |

//! Keyword source rules live in `schema`; XML and catalog operations stay here.
//! digiKam PickLabel: 0/2 -> Unflagged, 1 -> Reject, 3 -> Pick. Explicit
//! xmpDM/darktable flags take precedence; text labels/negative ratings are fallback.
//! Existing PickLabel fields follow manual culling export; pending (2) is retained
//! while Lap remains unflagged. No digiKam field is created when it was absent.

use super::schema::{self, CatalogField};
use super::merge::apply_with_state;
#[cfg(test)]
use super::merge::apply_xmp_metadata_to_db;
use quick_xml::{events::Event, name::ResolveResult, reader::NsReader};
use rusqlite::{Connection, OptionalExtension};
#[cfg(test)]
use rusqlite::params;
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use crate::metadata::keywords as keywords;
#[cfg(test)]
use super::schema::{NS_LR, NS_DIGIKAM, NS_ACDSEE};

pub use super::schema::{NS_XMP, NS_XMP_DM, NS_DARKTABLE, NS_DC, NS_RDF, NS_EXIF, NS_PHOTOSHOP};
#[cfg(test)]
pub use super::schema::NS_LAP;

#[path = "writeback.rs"]
pub(crate) mod writeback;

static XMP_IMPORT_ENABLED: AtomicBool = AtomicBool::new(true);
#[cfg(test)]
thread_local! {
    static TEST_PERSON_GROUP_XMP_MAPPING: std::cell::Cell<i8> = const { std::cell::Cell::new(0) };
}

pub fn is_xmp_import_enabled() -> bool {
    XMP_IMPORT_ENABLED.load(Ordering::Relaxed)
}

pub fn set_xmp_import_enabled(enabled: bool) {
    XMP_IMPORT_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn is_person_group_xmp_mapping_enabled() -> bool {
    #[cfg(test)]
    match TEST_PERSON_GROUP_XMP_MAPPING.with(|value| value.get()) {
        2 => return true,
        1 => return false,
        _ => {}
    }
    crate::t_config::load_app_config()
        .map(|config| config.xmp_person_group_mapping)
        .unwrap_or(false)
}

#[cfg(test)]
pub(crate) fn set_test_person_group_xmp_mapping(enabled: Option<bool>) {
    TEST_PERSON_GROUP_XMP_MAPPING.with(|value| {
        value.set(match enabled {
            Some(true) => 2,
            Some(false) => 1,
            None => 0,
        })
    });
}

pub use super::model::{XmpMetadata, XmpFaceRegion, XmpImportMode};


const MAX_XMP_BYTES: usize = 16 * 1024 * 1024;
const MAX_XML_DEPTH: usize = 64;
const MAX_XML_NODES: usize = 100_000;
const MAX_XML_EXPANDED_BYTES: usize = 32 * 1024 * 1024;

static SIDECAR_REVISION: AtomicU64 = AtomicU64::new(0);
type SidecarIndex = (i64, PathBuf, u64, HashMap<String, PathBuf>);

/// Filesystem lifecycle mutations invalidate every thread/session lazily.
/// Update a current, small scan index in-place so batch imports avoid rescanning
/// the whole destination directory for each newly copied sidecar.
pub(crate) fn sidecars_changed(paths: &[PathBuf]) {
    if paths.is_empty() { return; }
    let previous = SIDECAR_REVISION.fetch_add(1, Ordering::AcqRel);
    INDEX.with(|index| {
        let mut index = index.borrow_mut();
        if paths.len() > 64 { *index = None; return; }
        let Some((_, folder, revision, names)) = index.as_mut() else { return; };
        if *revision != previous { return; }
        let canonical_folder = folder.canonicalize().unwrap_or_else(|_| folder.clone());
        let changed: Vec<_> = paths.iter().filter(|path| {
            path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("xmp"))
                && path.parent().is_some_and(|parent| parent.canonicalize().unwrap_or_else(|_| parent.to_path_buf()) == canonical_folder)
        }).collect();
        for base in changed.iter().filter_map(|path| path.file_stem().and_then(|name| name.to_str())) {
            let chosen = changed.iter().copied().filter(|path| path.file_stem().and_then(|name| name.to_str()) == Some(base))
                .cloned().chain(names.get(base).cloned()).filter(|path| path.is_file()).min();
            if let Some(path) = chosen { names.insert(base.to_owned(), path); }
            else {
                names.remove(base);
                // A differently cased extension may remain outside the cached winner.
                // Leave the revision stale so the next lookup rebuilds the directory.
                return;
            }
        }
        *revision = previous.wrapping_add(1);
    });
}
thread_local! {
    static SCAN: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
    static INDEX: std::cell::RefCell<Option<SidecarIndex>> = const { std::cell::RefCell::new(None) };
}
pub struct SidecarScan(Option<i64>);
impl Drop for SidecarScan {
    fn drop(&mut self) {
        SCAN.with(|scan| scan.set(self.0));
    }
}
/// Reuse an index only within this scan's timestamp, never across scan generations.
pub fn sidecar_scan(generation: i64) -> SidecarScan {
    SidecarScan(SCAN.with(|scan| scan.replace(Some(generation))))
}

type SharedRefreshIndex = std::sync::Arc<Mutex<ExportIndex>>;
struct RefreshSession {
    library: String,
    index: SharedRefreshIndex,
    touched: std::time::Instant,
}
static REFRESH_SESSIONS: std::sync::LazyLock<Mutex<HashMap<u64, RefreshSession>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
static REFRESH_SERIAL: AtomicU64 = AtomicU64::new(1);
thread_local! {
    static REFRESH_INDEX: std::cell::RefCell<Option<SharedRefreshIndex>> = const { std::cell::RefCell::new(None) };
}
pub struct RefreshIndexScope(Option<SharedRefreshIndex>);
impl Drop for RefreshIndexScope {
    fn drop(&mut self) {
        REFRESH_INDEX.with(|index| *index.borrow_mut() = self.0.take());
    }
}
pub fn begin_refresh_batch(library: String) -> Result<u64, String> {
    let mut sessions = REFRESH_SESSIONS.lock().map_err(|e| e.to_string())?;
    // Reclaim abandoned windows; normal completion/cancellation explicitly ends.
    sessions.retain(|_, session| session.touched.elapsed().as_secs() < 3600);
    if sessions.len() >= 16 {
        return Err("Too many metadata refresh batches".into());
    }
    let id = REFRESH_SERIAL.fetch_add(1, Ordering::Relaxed);
    sessions.insert(
        id,
        RefreshSession {
            library,
            index: std::sync::Arc::new(Mutex::new(ExportIndex::default())),
            touched: std::time::Instant::now(),
        },
    );
    Ok(id)
}
pub fn end_refresh_batch(id: u64) {
    if let Ok(mut sessions) = REFRESH_SESSIONS.lock() {
        sessions.remove(&id);
    }
}
pub fn refresh_index_scope(id: Option<u64>, library: &str) -> Result<RefreshIndexScope, String> {
    let index = if let Some(id) = id {
        let mut sessions = REFRESH_SESSIONS.lock().map_err(|e| e.to_string())?;
        let session = sessions
            .get_mut(&id)
            .ok_or("Metadata refresh batch expired")?;
        if session.library != library {
            return Err("Library changed".into());
        }
        session.touched = std::time::Instant::now();
        Some(session.index.clone())
    } else {
        None
    };
    Ok(RefreshIndexScope(
        REFRESH_INDEX.with(|previous| previous.replace(index)),
    ))
}

/// The photo name is case-sensitive; only the sidecar extension is folded.
/// Duplicate extension spellings are resolved deterministically.
pub fn find_xmp_sidecar(image_path: &Path) -> Option<PathBuf> {
    let parent = image_path.parent().unwrap_or(Path::new("."));
    let file_name = image_path.file_name()?.to_str()?;
    let stem = image_path.file_stem()?.to_str()?;
    if let Some(index) = REFRESH_INDEX.with(|index| index.borrow().clone()) {
        let mut cache = index.lock().ok()?;
        let directory = cache.directory(parent).ok()?;
        return directory
            .sidecars
            .get(file_name)
            .or_else(|| directory.sidecars.get(stem))
            .cloned();
    }
    find_scanned_sidecar(parent, file_name, stem, SIDECAR_REVISION.load(Ordering::Acquire))
}

#[cfg(test)]
thread_local! {
    static SCAN_DIRECTORY_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn find_scanned_sidecar(parent: &Path, file_name: &str, stem: &str, revision: u64) -> Option<PathBuf> {
    INDEX.with(|cache| {
        let generation = SCAN.with(|scan| scan.get());
        let mut cache = cache.borrow_mut();
        if generation.is_none()
            || cache
                .as_ref()
                .is_none_or(|(scan, dir, old_revision, _)| Some(*scan) != generation || dir != parent || *old_revision != revision)
        {
            let mut names = HashMap::<String, PathBuf>::new();
            #[cfg(test)]
            SCAN_DIRECTORY_READS.with(|reads| reads.set(reads.get() + 1));
            for entry in fs::read_dir(parent).ok()?.flatten() {
                let path = entry.path();
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("xmp"))
                    && path.is_file()
                {
                    let name = path.file_stem()?.to_str()?.to_string();
                    let chosen = names.entry(name).or_insert_with(|| path.clone());
                    if path < *chosen {
                        *chosen = path;
                    }
                }
            }
            *cache = Some((generation.unwrap_or(0), parent.to_path_buf(), revision, names));
        }
        let names = &cache.as_ref()?.3;
        names.get(file_name).or_else(|| names.get(stem)).cloned()
    })
}

/// Reads and parses an XMP sidecar file, skipping cloud-only (unhydrated) placeholders.
#[cfg(test)]
pub fn read_xmp_file(path: &Path) -> Result<XmpMetadata, String> {
    parse_xmp_str(&read_xmp_content(path)?)
}

fn read_xmp_content(path: &Path) -> Result<String, String> {
    if let Ok(meta) = fs::metadata(path) {
        if crate::t_utils::is_cloud_only(&meta) {
            return Err(format!(
                "Skipping cloud-only XMP sidecar '{}'",
                path.display()
            ));
        }
    }
    use std::io::Read;
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut content = Vec::new();
    file.take(MAX_XMP_BYTES as u64 + 1)
        .read_to_end(&mut content)
        .map_err(|e| e.to_string())?;
    if content.len() > MAX_XMP_BYTES {
        return Err("XMP exceeds 16 MiB size limit".into());
    }
    let content = crate::metadata::embedded::decode_xmp_text(&content)
        .ok_or("Invalid or oversized XMP text encoding")?;
    Ok(content)
}

/// Parse the complete XML document before exposing any metadata to the importer.
pub fn parse_xmp_str(content: &str) -> Result<XmpMetadata, String> {
    parse_xmp_with_source_text(content).map(|(meta, _, _, _, _, _)| meta)
}

pub(super) type Gps = (f64, f64, Option<f64>);
const GPS_FINGERPRINT_MARKER: &str = "sidecar-gps:";
const DATE_FINGERPRINT_MARKER: &str = "sidecar-date:";

static TABLE_COLUMNS_CACHE: std::sync::LazyLock<Mutex<std::collections::HashSet<(String, String, String)>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashSet::new()));

pub(crate) fn table_has_columns(conn: &Connection, table: &str, columns: &[&str]) -> Result<bool, String> {
    let db_path = conn.path().filter(|path| !path.is_empty()).map(str::to_owned);
    if let Some(ref path) = db_path {
        if let Ok(cache) = TABLE_COLUMNS_CACHE.lock() {
            if columns.iter().all(|column| {
                cache.contains(&(path.clone(), table.to_owned(), (*column).to_owned()))
            }) {
                return Ok(true);
            }
        }
    }
    let mut stmt = conn
        .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
        .map_err(|e| e.to_string())?;
    let present: std::collections::HashSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    if let Some(path) = db_path {
        if let Ok(mut cache) = TABLE_COLUMNS_CACHE.lock() {
            for column in &present {
                cache.insert((path.clone(), table.to_owned(), column.clone()));
            }
        }
    }
    Ok(columns.iter().all(|column| present.contains(*column)))
}

fn capture_overrides(fingerprint: &str) -> (bool, bool) {
    fingerprint.split_once(':')
        .filter(|(version, _)| version.starts_with("embedded-"))
        .map_or((false, false), |(_, value)| {
            let rest = value.strip_prefix(GPS_FINGERPRINT_MARKER);
            (rest.is_some(), rest.unwrap_or(value).starts_with(DATE_FINGERPRINT_MARKER))
        })
}

fn parse_xmp_with_source_text(content: &str) -> Result<(XmpMetadata, super::model::SourceText, Option<Gps>, Option<i64>, bool, Vec<XmpFaceRegion>), String> {
    let root = parse_xml(content)?;
    let mut properties = Vec::new();
    collect_properties(&root, &mut properties);
    let (meta, rating_rejected) = metadata_from_properties_with_raw(&properties);
    Ok((meta, source_text_from_properties(&properties),
        gps_from_properties(&properties), capture_timestamp_from_properties(&properties), rating_rejected,
        face_regions_from_properties(&properties)))
}

fn xml_attribute(node: &XmlNode, uri: &str, name: &str) -> Option<String> {
    node.attributes
        .iter()
        .find(|attribute| attribute.uri == uri && attribute.name == name)
        .map(|attribute| attribute.text.trim().to_string())
}

fn xml_property(node: &XmlNode, uri: &str, name: &str) -> Option<String> {
    xml_attribute(node, uri, name).or_else(|| {
        node.children
            .iter()
            .find(|child| child.uri == uri && child.name == name)
            .map(XmlNode::value)
    })
}

fn xml_descendant<'a>(node: &'a XmlNode, uri: &str, name: &str) -> Option<&'a XmlNode> {
    for child in &node.children {
        if child.uri == uri && child.name == name {
            return Some(child);
        }
        if let Some(found) = xml_descendant(child, uri, name) {
            return Some(found);
        }
    }
    None
}

fn xml_local_property(node: &XmlNode, name: &str) -> Option<String> {
    if let Some(attribute) = node.attributes.iter().find(|attribute| attribute.name == name) {
        let value = attribute.text.trim();
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    if node.name == name {
        let value = node.value();
        if !value.trim().is_empty() {
            return Some(value.trim().to_string());
        }
    }
    node.children
        .iter()
        .find_map(|child| xml_local_property(child, name))
}

fn collect_descendants<'a>(node: &'a XmlNode, name: &str, out: &mut Vec<&'a XmlNode>) {
    for child in &node.children {
        if child.name == name {
            out.push(child);
        }
        collect_descendants(child, name, out);
    }
}

fn collect_list_texts(node: &XmlNode, out: &mut Vec<String>) {
    if node.uri == NS_RDF && node.name == "li" {
        let value = node.value();
        if !value.trim().is_empty() {
            out.push(value.trim().to_string());
        }
    }
    for child in &node.children {
        collect_list_texts(child, out);
    }
}

fn rounded_face_value(value: f64) -> Option<f64> {
    value
        .is_finite()
        .then(|| (value * 1_000_000.0).round() / 1_000_000.0)
}

fn parse_mwg_face_regions(properties: &[&XmlNode]) -> Vec<XmpFaceRegion> {
    let mut regions = Vec::new();
    for node in properties {
        if node.uri != schema::NS_MWG_RS || node.name != "Regions" {
            continue;
        }
        let (applied_width, applied_height) = xml_descendant(
            node,
            schema::NS_MWG_RS,
            "AppliedToDimensions",
        )
        .and_then(|dimensions| {
            let width = xml_property(dimensions, schema::NS_ST_DIM, "w")
                .or_else(|| xml_local_property(dimensions, "w"))
                .and_then(|value| value.parse::<f64>().ok())
                .and_then(rounded_face_value);
            let height = xml_property(dimensions, schema::NS_ST_DIM, "h")
                .or_else(|| xml_local_property(dimensions, "h"))
                .and_then(|value| value.parse::<f64>().ok())
                .and_then(rounded_face_value);
            width.zip(height)
        })
        .map_or((None, None), |(width, height)| (Some(width), Some(height)));

        let Some(region_list) = xml_descendant(node, schema::NS_MWG_RS, "RegionList") else {
            continue;
        };
        let Some(items) = xml_descendant(region_list, NS_RDF, "Bag")
            .or_else(|| xml_descendant(region_list, NS_RDF, "Seq"))
        else {
            continue;
        };

        for item in items.children.iter().filter(|child| child.uri == NS_RDF && child.name == "li") {
            let region_node = xml_descendant(item, NS_RDF, "Description").unwrap_or(item);
            let region_type = xml_property(region_node, schema::NS_MWG_RS, "Type")
                .or_else(|| xml_local_property(region_node, "Type"))
                .unwrap_or_default();
            if !region_type.trim().eq_ignore_ascii_case("Face") {
                continue;
            }
            let name = xml_property(region_node, schema::NS_MWG_RS, "Name")
                .or_else(|| xml_local_property(region_node, "Name"))
                .unwrap_or_default();
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            let Some(area) = xml_descendant(region_node, schema::NS_MWG_RS, "Area") else {
                continue;
            };
            let number = |key: &str| -> Option<f64> {
                xml_property(area, schema::NS_ST_AREA, key)
                    .or_else(|| xml_local_property(area, key))
                    .and_then(|value| value.parse::<f64>().ok())
                    .and_then(rounded_face_value)
            };
            let (Some(x), Some(y), Some(width), Some(height)) = (
                number("x"),
                number("y"),
                number("w"),
                number("h"),
            ) else {
                continue;
            };
            if width <= 0.0 || height <= 0.0 {
                continue;
            }
            regions.push(XmpFaceRegion {
                name: name.to_string(),
                x,
                y,
                width,
                height,
                applied_width,
                applied_height,
            });
        }
    }
    regions
}

fn digikam_people_names(properties: &[&XmlNode]) -> Vec<String> {
    let mut raw_paths = Vec::new();
    for node in properties {
        if node.uri == schema::NS_DIGIKAM && node.name == "TagsList" {
            collect_list_texts(node, &mut raw_paths);
        }
    }
    let mut names = Vec::new();
    for path in raw_paths {
        let normalized = path.replace('|', "/");
        let segments: Vec<&str> = normalized
            .split('/')
            .map(str::trim)
            .filter(|segment| !segment.is_empty())
            .collect();
        if segments.len() < 2 {
            continue;
        }
        let root = segments[0].to_lowercase();
        let people_root = root.contains("person")
            || matches!(
                root.as_str(),
                "people" | "mensen" | "lidé" | "lide" | "osoby" | "ludzie"
                    | "люди" | "người" | "nguoi" | "人物" | "人" | "인물"
                    | "kişiler" | "kisiler" | "أشخاص"
            );
        if !people_root {
            continue;
        }
        let name = segments[1].trim();
        if !name.is_empty() && !names.iter().any(|existing| existing == name) {
            names.push(name.to_string());
        }
    }
    names
}

fn parse_microsoft_face_regions(properties: &[&XmlNode]) -> Vec<XmpFaceRegion> {
    let mut regions = Vec::new();
    for node in properties {
        if node.name != "RegionInfo"
            || !(node.uri == schema::NS_MICROSOFT_PHOTO_1_2
                || node.uri.starts_with("http://ns.microsoft.com/photo/1.0/")
                || node.uri.starts_with("http://ns.microsoft.com/photo/1.1/"))
        {
            continue;
        }
        let mut items = Vec::new();
        collect_descendants(node, "li", &mut items);
        for item in items {
            let Some(rectangle) = xml_local_property(item, "Rectangle") else {
                continue;
            };
            let values: Vec<f64> = rectangle
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|part| !part.is_empty())
                .filter_map(|part| part.parse::<f64>().ok())
                .collect();
            if values.len() != 4 {
                continue;
            }
            let (left, top, width, height) = (values[0], values[1], values[2], values[3]);
            if width <= 0.0 || height <= 0.0 {
                continue;
            }
            let name = xml_local_property(item, "PersonDisplayName").unwrap_or_default();
            let center_x = rounded_face_value(left + width / 2.0);
            let center_y = rounded_face_value(top + height / 2.0);
            let width = rounded_face_value(width);
            let height = rounded_face_value(height);
            let (Some(center_x), Some(center_y), Some(width), Some(height)) =
                (center_x, center_y, width, height)
            else {
                continue;
            };
            regions.push(XmpFaceRegion {
                name: name.trim().to_string(),
                x: center_x,
                y: center_y,
                width,
                height,
                applied_width: None,
                applied_height: None,
            });
        }
    }
    regions
}

fn face_regions_from_properties(properties: &[&XmlNode]) -> Vec<XmpFaceRegion> {
    let mwg_regions = parse_mwg_face_regions(properties);
    if !mwg_regions.is_empty() {
        return mwg_regions;
    }
    // Microsoft Photo 1.2 RegionInfo is a read-only legacy fallback. DigiKam
    // may keep the person names in TagsList while older sidecars store only
    // unnamed rectangles, so pair those in document order.
    let mut regions = parse_microsoft_face_regions(properties);
    if regions.iter().any(|region| region.name.is_empty()) {
        let names = digikam_people_names(properties);
        let mut next_name = 0usize;
        for region in &mut regions {
            if region.name.is_empty() && next_name < names.len() {
                region.name = names[next_name].clone();
                next_name += 1;
            }
        }
    }
    regions.retain(|region| !region.name.trim().is_empty());
    regions
}

fn parse_bbox_json(bbox: &str) -> Option<(f64, f64, f64, f64)> {
    let value: serde_json::Value = serde_json::from_str(bbox).ok()?;
    let x = value.get("x")?.as_f64()?;
    let y = value.get("y")?.as_f64()?;
    let width = value.get("width")?.as_f64()?;
    let height = value.get("height")?.as_f64()?;
    (width > 0.0 && height > 0.0).then_some((x, y, width, height))
}

fn bbox_iou(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)) -> f64 {
    let left = a.0.max(b.0);
    let top = a.1.max(b.1);
    let right = (a.0 + a.2).min(b.0 + b.2);
    let bottom = (a.1 + a.3).min(b.1 + b.3);
    let intersection = (right - left).max(0.0) * (bottom - top).max(0.0);
    if intersection <= 0.0 {
        return 0.0;
    }
    let union = a.2 * a.3 + b.2 * b.3 - intersection;
    if union <= 0.0 { 0.0 } else { intersection / union }
}

/// Convert an MWG-RS normalized center area into Lap top-left pixel space.
pub(crate) fn mwg_area_to_pixels(
    center_x: f64,
    center_y: f64,
    width: f64,
    height: f64,
    image_width: f64,
    image_height: f64,
) -> (f64, f64, f64, f64) {
    (
        (center_x - width / 2.0) * image_width,
        (center_y - height / 2.0) * image_height,
        width * image_width,
        height * image_height,
    )
}

/// Convert Lap top-left pixel space into an MWG-RS normalized center area.
pub(crate) fn pixels_to_mwg_area(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    image_width: f64,
    image_height: f64,
) -> (f64, f64, f64, f64) {
    (
        (x + width / 2.0) / image_width,
        (y + height / 2.0) / image_height,
        width / image_width,
        height / image_height,
    )
}

fn face_file_dimensions(conn: &Connection, file_id: i64) -> Result<Option<(f64, f64)>, String> {
    if !table_has_columns(conn, "afiles", &["width", "height"])? {
        return Ok(None);
    }
    // afiles.width/height already store display dimensions: scanning swaps
    // them for EXIF-rotated formats where the decoder does not. Do not swap a
    // second time here.
    let row = conn
        .query_row(
            "SELECT width,height FROM afiles WHERE id=?1",
            [file_id],
            |row| Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<i64>>(1)?)),
        )
    .optional()
    .map_err(|e| e.to_string())?;
    let Some((width, height)) = row else {
        return Ok(None);
    };
    let (Some(width), Some(height)) = (width, height) else {
        return Ok(None);
    };
    if width <= 0 || height <= 0 {
        return Ok(None);
    }
    Ok(Some((width as f64, height as f64)))
}

fn face_import_tables_available(conn: &Connection) -> Result<bool, String> {
    Ok(table_has_columns(
        conn,
        "faces",
        &["file_id", "bbox", "embedding", "person_id", "assignment_source", "is_ignored"],
    )? && table_has_columns(conn, "persons", &["name", "is_named"])?)
}

fn face_person_id(conn: &Connection, name: &str) -> Result<i64, String> {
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
    if let Some(id) = existing {
        conn.execute("UPDATE persons SET is_named=1 WHERE id=?1", [id])
            .map_err(|e| e.to_string())?;
        return Ok(id);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_secs() as i64)
        .unwrap_or(0);
    conn.execute(
        "INSERT INTO persons (name, created_at, is_named) VALUES (?1, ?2, 1)",
        rusqlite::params![name, now],
    )
    .map_err(|e| e.to_string())?;
    Ok(conn.last_insert_rowid())
}

/// Import named MWG-RS / Microsoft Photo face regions. Existing detected faces
/// with IoU > 0.5 are reused; otherwise a geometry-only (embedding NULL) face
/// is inserted. All imported assignments are locked as `assignment_source = 2`.
pub(crate) fn import_xmp_face_regions(
    conn: &Connection,
    file_id: i64,
    regions: &[XmpFaceRegion],
) -> Result<bool, String> {
    if regions.is_empty() || !face_import_tables_available(conn)? {
        return Ok(false);
    }
    let db_dimensions = face_file_dimensions(conn, file_id)?;
    let has_faces_column = table_has_columns(conn, "afiles", &["has_faces"])?;
    conn.execute_batch("SAVEPOINT lap_xmp_face_import")
        .map_err(|e| e.to_string())?;
    let result = (|| -> Result<bool, String> {
        struct ExistingFace {
            id: i64,
            bbox: (f64, f64, f64, f64),
            person_id: Option<i64>,
            assignment_source: i64,
            used: bool,
        }
        let mut existing = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT id,bbox,person_id,assignment_source FROM faces
                     WHERE file_id=?1 ORDER BY id",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([file_id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (id, bbox, person_id, assignment_source) = row.map_err(|e| e.to_string())?;
                if let Some(bbox) = bbox.as_deref().and_then(parse_bbox_json) {
                    existing.push(ExistingFace {
                        id,
                        bbox,
                        person_id,
                        assignment_source: assignment_source.unwrap_or(0),
                        used: false,
                    });
                }
            }
        }

        let mut changed = false;
        for region in regions {
            let name = region.name.trim();
            if name.is_empty() {
                continue;
            }
            let dimensions = match (region.applied_width, region.applied_height) {
                (Some(width), Some(height)) if width > 0.0 && height > 0.0 => Some((width, height)),
                _ => db_dimensions,
            };
            let Some((image_width, image_height)) = dimensions else {
                continue;
            };
            let (x, y, width, height) = mwg_area_to_pixels(
                region.x,
                region.y,
                region.width,
                region.height,
                image_width,
                image_height,
            );
            let pixel_box = (
                x.clamp(0.0, image_width),
                y.clamp(0.0, image_height),
                width.min(image_width),
                height.min(image_height),
            );
            if !pixel_box.0.is_finite()
                || !pixel_box.1.is_finite()
                || pixel_box.2 <= 0.0
                || pixel_box.3 <= 0.0
            {
                continue;
            }
            let person_id = face_person_id(conn, name)?;
            let best = existing
                .iter()
                .enumerate()
                .filter(|(_, face)| !face.used)
                .map(|(index, face)| (index, bbox_iou(face.bbox, pixel_box)))
                .filter(|(_, iou)| *iou > 0.5)
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(index, _)| index);

            if let Some(index) = best {
                let face = &mut existing[index];
                face.used = true;
                if face.person_id != Some(person_id) || face.assignment_source != 2 {
                    conn.execute(
                        "UPDATE faces SET person_id=?1, assignment_source=2 WHERE id=?2",
                        rusqlite::params![person_id, face.id],
                    )
                    .map_err(|e| e.to_string())?;
                    face.person_id = Some(person_id);
                    face.assignment_source = 2;
                    changed = true;
                }
            } else {
                let bbox = serde_json::json!({
                    "x": pixel_box.0,
                    "y": pixel_box.1,
                    "width": pixel_box.2,
                    "height": pixel_box.3,
                    "confidence": 1.0,
                })
                .to_string();
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|value| value.as_secs() as i64)
                    .unwrap_or(0);
                conn.execute(
                    "INSERT INTO faces
                        (file_id, bbox, embedding, person_id, created_at,
                         assignment_source, is_ignored, embedding_version, quality_score)
                     VALUES (?1, ?2, NULL, ?3, ?4, 2, 0, 1, 0.0)",
                    rusqlite::params![file_id, bbox, person_id, now],
                )
                .map_err(|e| e.to_string())?;
                if has_faces_column {
                    // A previously scanned "no faces" file gets another pass so
                    // the detector can fill this placeholder's embedding.
                    conn.execute(
                        "UPDATE afiles SET has_faces=0 WHERE id=?1 AND has_faces=2",
                        [file_id],
                    )
                    .map_err(|e| e.to_string())?;
                }
                changed = true;
                existing.push(ExistingFace {
                    id: conn.last_insert_rowid(),
                    bbox: pixel_box,
                    person_id: Some(person_id),
                    assignment_source: 2,
                    used: true,
                });
            }
        }
        Ok(changed)
    })();
    match result {
        Ok(changed) => {
            conn.execute_batch("RELEASE lap_xmp_face_import")
                .map_err(|e| e.to_string())?;
            Ok(changed)
        }
        Err(error) => {
            let _ = conn.execute_batch(
                "ROLLBACK TO lap_xmp_face_import; RELEASE lap_xmp_face_import",
            );
            Err(error)
        }
    }
}

fn capture_timestamp_from_properties(properties: &[&XmlNode]) -> Option<i64> {
    for (uri, name) in [(schema::NS_EXIF, "DateTimeOriginal"), (schema::NS_PHOTOSHOP, "DateCreated")] {
        if let Some(timestamp) = properties.iter().filter(|node| node.uri == uri && node.name == name)
            .find_map(|node| {
                let value = node.value();
                let value = value.trim();
                crate::t_utils::meta_date_to_timestamp(value).or_else(|| {
                    let local = chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f")
                        .or_else(|_| chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M"))
                        .ok()?;
                    let resolved = match local.and_local_timezone(chrono::Local) {
                        chrono::LocalResult::Single(dt) => dt,
                        chrono::LocalResult::Ambiguous(first, _) => first,
                        chrono::LocalResult::None => {
                            // Non-existent DST spring-forward wall clock: advance by 1 hour.
                            (local + chrono::Duration::hours(1))
                                .and_local_timezone(chrono::Local)
                                .earliest()?
                        }
                    };
                    Some(resolved.timestamp())
                })
            })
        {
            return Some(timestamp);
        }
    }
    None
}

pub(crate) fn read_sidecar_capture_timestamp(path: &Path) -> Option<i64> {
    let root = parse_xml(&read_xmp_content(path).ok()?).ok()?;
    let mut properties = Vec::new();
    collect_properties(&root, &mut properties);
    capture_timestamp_from_properties(&properties)
}

fn gps_from_properties(properties: &[&XmlNode]) -> Option<Gps> {
    let value = |name| properties.iter()
        .find(|node| node.uri == schema::NS_EXIF && node.name == name)
        .map(|node| node.value());
    let lat = xmp_coordinate(&value("GPSLatitude")?, 'N', 'S', 90.0)?;
    let lon = xmp_coordinate(&value("GPSLongitude")?, 'E', 'W', 180.0)?;
    let altitude = value("GPSAltitude").and_then(|text| {
        let text = text.trim();
        let altitude = match text.split_once('/') {
            Some((num, den)) => num.trim().parse::<f64>().ok()? / den.trim().parse::<f64>().ok()?,
            None => text.parse().ok()?,
        };
        let below_sea_level = value("GPSAltitudeRef").is_some_and(|reference| reference.trim() == "1");
        altitude.is_finite().then_some(if below_sea_level { -altitude.abs() } else { altitude })
    });
    Some((lat, lon, altitude))
}

fn xmp_coordinate(text: &str, positive: char, negative: char, limit: f64) -> Option<f64> {
    let text = text.trim();
    let (text, sign) = if let Some(value) = text.strip_suffix(positive) {
        (value, Some(1.0))
    } else if let Some(value) = text.strip_suffix(negative) {
        (value, Some(-1.0))
    } else {
        (text, None)
    };
    let mut parts = text.split(',');
    let degrees = parts.next()?.trim().parse::<f64>().ok()?;
    let minutes = parts.next().unwrap_or("0").trim().parse::<f64>().ok()?;
    let seconds = parts.next().unwrap_or("0").trim().parse::<f64>().ok()?;
    if parts.next().is_some()
        || !(0.0..60.0).contains(&minutes)
        || !(0.0..60.0).contains(&seconds)
        || (sign.is_some() && degrees < 0.0)
        || (sign.is_none() && text.contains(','))
    {
        return None;
    }
    let value = degrees.abs() + minutes / 60.0 + seconds / 3600.0;
    (value.is_finite() && value <= limit).then_some(value * sign.unwrap_or(degrees.signum()))
}

fn source_text_from_properties(properties: &[&XmlNode]) -> super::model::SourceText {
    let property_for = |key| {
        let property = schema::DETAIL_FIELDS.iter().find(|f| f.key == key).and_then(|f| f.xmp)?;
        properties.iter().copied().find(|n| n.uri == property.uri && n.name == property.name)
    };
    let bounded = |value: String| value.chars().filter(|c| *c != '\0').take(32768).collect();
    let scalar = |key| property_for(key).map(|node| bounded(node.value()));
    let descriptive = |key| property_for(key).map(|node| {
        bounded(source_property_values(node).into_iter()
            .filter(|value| !value.trim().is_empty()).collect::<Vec<_>>().join("\n"))
    });
    super::model::SourceText {
        title: scalar("title"),
        headline: scalar("headline"),
        creator: descriptive("creator"),
        copyright: scalar("copyright"),
        software: descriptive("software"),
        sublocation: scalar("sublocation"),
        city: scalar("city"),
        state: scalar("state"),
        country: scalar("country"),
        country_code: scalar("countryCode"),
    }
}

fn metadata_from_properties(properties: &[&XmlNode]) -> XmpMetadata {
    metadata_from_properties_with_raw(properties).0
}

fn metadata_from_properties_with_raw(properties: &[&XmlNode]) -> (XmpMetadata, bool) {
    let value = |uri: &str, name: &str| {
        properties
            .iter()
            .find(|node| node.uri == uri && node.name == name)
            .map(|n| n.value())
    };
    let mut meta = XmpMetadata::default();
    meta.favorite = value(schema::FAVORITE.uri, schema::FAVORITE.name)
        .as_deref()
        .and_then(parse_favorite);
    let mut rejected = false;
    if let Some(v) = value(schema::RATING.uri, schema::RATING.name) {
        let trimmed = v.trim();
        if trimmed.is_empty() {
            meta.rating = Some(0);
        } else if let Ok(f) = trimmed.parse::<f64>()
            && f.is_finite()
            && (-1.0..=5.0).contains(&f)
        {
            let n = f.round() as i32;
            meta.rating = Some(n.max(0));
            rejected = n == -1;
        }
    }
    let pick = value(schema::PICK.uri, schema::PICK.name);
    let good = value(schema::GOOD.uri, schema::GOOD.name);
    let rejected_value = value(schema::REJECTED.uri, schema::REJECTED.name);
    let digikam_pick = value(schema::DIGIKAM_PICK.uri, schema::DIGIKAM_PICK.name);
    let label = value(schema::LABEL.uri, schema::LABEL.name);
    // Explicit app flags outrank text labels and legacy negative ratings.
    let digikam_flag = digikam_pick.as_deref().and_then(|v| match v.trim() {
        "0" | "2" => Some(0), // Pending validation has no equivalent in Lap.
        "1" => Some(2),
        "3" => Some(1),
        _ => None,
    });
    let explicit_flag = culling_from_values(
        pick.as_deref(),
        good.as_deref(),
        rejected_value.as_deref(),
        None,
        None,
    )
    .or(digikam_flag);
    let has_darktable_metadata = properties
        .iter()
        .any(|node| node.uri == schema::NS_DARKTABLE && node.name != "rejected");
    // An explicit unflagged pick="0" or stale Pick must not shadow an external xmp:Rating="-1" reject
    // (e.g., darktable rejecting a photo previously exported with pick="0" or pick="1").
    // Conversely, Lap never exports Rating="0" with xmpDM:pick="-1", so Rating="0" on a darktable
    // sidecar with stale xmpDM:pick="-1"/xmpDM:good="False" means darktable un-rejected the photo.
    meta.culling_flag = match (explicit_flag, rejected) {
        (_, true) => Some(2),
        (Some(2), false)
            if has_darktable_metadata
                && meta.rating == Some(0)
                && rejected_value.is_none()
                && digikam_flag.is_none() =>
        {
            Some(0)
        }
        (Some(flag), _) => Some(flag),
        (None, false) => culling_from_values(None, None, None, label.as_deref(), meta.rating),
    };
    keywords::import_properties(properties, &mut meta);
    meta.description = schema::DESCRIPTION.iter().find_map(|property| value(property.uri, property.name));
    (meta, rejected)
}

/// Standard and referenced extended packets form one logical metadata record.
#[cfg(test)]
pub(crate) fn metadata_from_packets(packets: &[String]) -> XmpMetadata {
    metadata_and_source_text_from_packets(packets, None).0
}

pub(crate) fn metadata_and_source_text_from_packets(packets: &[String], standard_description: Option<String>) -> (XmpMetadata, super::model::SourceText) {
    let roots: Vec<_> = packets
        .iter()
        .filter_map(|packet| parse_xml(packet).ok())
        .collect();
    let mut properties = Vec::new();
    // Extended packets override standard scalar properties; tags remain a union.
    for root in roots.iter().rev() {
        collect_properties(root, &mut properties);
    }
    let mut meta = metadata_from_properties(&properties);
    // Embedded IPTC/EXIF descriptions outrank legacy XMP comment aliases.
    // An explicitly empty dc:description still clears lower-priority values.
    meta.description = properties.iter()
        .find(|node| schema::DESCRIPTION[0].matches(&node.uri, &node.name))
        .map(|node| node.value())
        .or(standard_description)
        .or(meta.description);
    (meta, source_text_from_properties(&properties))
}

#[cfg(test)]
pub(crate) fn flags_from_packets(packets: &[String]) -> (Option<i32>, Option<bool>) {
    let meta = metadata_from_packets(packets);
    (meta.culling_flag, meta.favorite)
}

fn parse_favorite(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
fn culling_from_packets(packets: &[String]) -> Option<i32> {
    flags_from_packets(packets).0
}

#[cfg(test)]
mod digikam_pick_tests {
    use super::*;
    #[test]
    fn import_pick_labels_and_adobe_precedence() {
        for (properties, expected) in [
            ("k:PickLabel=\"3\"", 1),
            ("k:PickLabel=\"1\"", 2),
            ("k:PickLabel=\"2\"", 0),
            ("k:PickLabel=\"1\" dm:pick=\"1\"", 1),
            ("k:PickLabel=\"3\" dm:pick=\"0\"", 0),
        ] {
            let xml = format!("<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:k=\"{}\" xmlns:dm=\"{}\" {properties}/></rdf:RDF>", schema::NS_DIGIKAM, schema::PICK.uri);
            assert_eq!(parse_xmp_str(&xml).unwrap().culling_flag, Some(expected), "{properties}");
        }
    }

    #[test]
    fn existing_pick_fields_follow_export_and_pending_is_preserved() {
        for source in 0..=3 {
            for attribute in [true, false] {
                let property = if attribute { format!("k:PickLabel=\"{source}\"") } else { String::new() };
                let child = if attribute { String::new() } else { format!("<k:PickLabel>{source}</k:PickLabel>") };
                let xml = format!("<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:k=\"{}\" {property}>{child}</rdf:Description></rdf:RDF>", schema::NS_DIGIKAM);
                for flag in 0..=2 {
                    let output = merge_with_culling(&xml, 0, flag, &[], "", 2).unwrap();
                    assert_eq!(parse_xmp_str(&output).unwrap().culling_flag, Some(flag));
                    let expected = match flag { 1 => 3, 2 => 1, _ if source == 2 => 2, _ => 0 };
                    assert!(output.contains(&format!(">{expected}</digiKam:PickLabel>")));
                    assert!(merge_with_culling(&xml, 4, flag, &[], "", 1).unwrap().contains("PickLabel"));
                }
            }
        }
        let xml = format!("<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description/></rdf:RDF>");
        assert!(!merge_with_culling(&xml, 0, 1, &[], "", 2).unwrap().contains("PickLabel"));
    }
}

/// Shared precedence for sidecar and embedded XMP. Explicit unflagged wins
/// over legacy reject markers. Good=false means Reject, never Unflagged.
pub(crate) fn culling_from_values(
    pick: Option<&str>,
    good: Option<&str>,
    rejected: Option<&str>,
    label: Option<&str>,
    rating: Option<i32>,
) -> Option<i32> {
    pick.and_then(|v| match v.trim() {
        "1" => Some(1),
        "-1" => Some(2),
        "0" | "" => Some(0),
        _ => None,
    })
    .or_else(|| {
        good.and_then(|v| match v.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => Some(1),
            "false" | "0" => Some(2),
            _ => None,
        })
    })
    .or_else(|| {
        rejected.and_then(|v| match v.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => Some(2),
            "false" | "0" | "" => Some(0),
            _ => None,
        })
    })
    .or_else(|| {
        label.and_then(|v| match v.trim().to_ascii_lowercase().as_str() {
            "pick" | "select" => Some(1),
            "reject" | "rejected" => Some(2),
            _ => None,
        })
    })
    .or(if rating == Some(-1) { Some(2) } else { None })
}

// ---------------------------------------------------------------------------
// Database Synchronization Operations
// ---------------------------------------------------------------------------

#[cfg(test)]
fn import_xmp_for_file_with_conn(
    file_id: i64,
    file_path: &str,
    conn: &Connection,
    mode: XmpImportMode,
) -> Result<bool, String> {
    import_with_system(file_id, file_path, conn, mode, None, None, None)
}

pub(crate) fn import_source_version(
    file_path: &str,
    media_info: Option<&fs::Metadata>,
    sidecar_path: Option<&Path>,
    sidecar_info: Option<&fs::Metadata>,
    system_fingerprint: &str,
) -> String {
    format!(
        "{}:{:?}:{}:{:?}:{:?}:{}",
        file_path,
        media_info.and_then(|info| info.modified().ok()),
        media_info.map(|info| info.len()).unwrap_or(0),
        sidecar_path,
        sidecar_info.map(|info| (info.modified().ok(), info.len())),
        system_fingerprint
    )
}

pub(crate) fn import_source_matches(
    previous: Option<&str>,
    file_path: &str,
    media_info: Option<&fs::Metadata>,
    sidecar_path: Option<&Path>,
    sidecar_info: Option<&fs::Metadata>,
    system_fingerprint: &str,
) -> bool {
    let Some(previous) = previous else {
        return false;
    };
    let (had_sidecar_gps, had_sidecar_date) = capture_overrides(previous);
    let expected = import_source_version(
        file_path,
        media_info,
        sidecar_path,
        sidecar_info,
        system_fingerprint,
    );
    previous
        .strip_prefix(schema::IMPORT_PREFIX)
        .and_then(|value| value.strip_prefix(if had_sidecar_gps { GPS_FINGERPRINT_MARKER } else { "" }))
        .and_then(|value| value.strip_prefix(if had_sidecar_date { DATE_FINGERPRINT_MARKER } else { "" }))
        == Some(expected.as_str())
}

pub(crate) fn import_with_system(
    file_id: i64,
    file_path: &str,
    conn: &Connection,
    mode: XmpImportMode,
    system: Option<super::system::SystemMetadata>,
    extracted_software: Option<Option<&str>>, // Some(None) means extraction found no value.
    fresh_capture: Option<&crate::t_sqlite::AFile>,
) -> Result<bool, String> {
    let result = import_sources(file_id, file_path, conn, mode, system, extracted_software, fresh_capture, None);
    if result.is_err() { super::import_count::record(conn, file_id); }
    result
}

pub(crate) fn import_initial_scan(
    file_id: i64,
    file_path: &str,
    conn: &Connection,
    extracted_software: Option<Option<&str>>,
    embedded_description: Option<&str>,
) -> Result<bool, String> {
    let result = import_sources(file_id, file_path, conn, XmpImportMode::InitialScan,
        None, extracted_software, None, embedded_description);
    if result.is_err() { super::import_count::record(conn, file_id); }
    result
}

fn extract_native_capture(
    file_path: &str,
    file_type: Option<i64>,
    embedded_gps: crate::t_sqlite::FileGps,
    embedded_date: Option<&str>,
    video: Option<&crate::t_video::VideoMetadata>,
    restore_gps: bool,
    restore_date: bool,
) -> super::model::SourceCapture {
    let mut capture = super::model::SourceCapture::default();
    if restore_gps {
        let native = if let Some(video) = video {
            (video.gps_latitude, video.gps_longitude, video.gps_altitude)
        } else {
            crate::t_sqlite::AFile::extract_gps_data(&crate::t_image::read_exif_permissive(file_path))
        };
        let (lat, lon) = if native.0.is_none() && native.1.is_none() {
            (embedded_gps.0, embedded_gps.1)
        } else {
            (native.0, native.1)
        };
        capture.gps = Some((lat, lon, native.2.or(embedded_gps.2)));
    }
    if restore_date {
        capture.date = if let Some(video) = video {
            let value = video.e_date_time.as_deref().or(embedded_date);
            let taken = value
                .and_then(crate::t_utils::meta_date_to_timestamp)
                .or_else(|| {
                    crate::t_utils::systemtime_to_timestamp(
                        fs::metadata(file_path).ok().and_then(|info| info.modified().ok()),
                    )
                });
            Some((value.map(str::to_owned), taken))
        } else {
            file_type.and_then(|file_type| {
                crate::t_sqlite::AFile::native_capture_date(file_path, file_type, None).ok()
            })
        };
    }
    capture
}

pub(crate) fn try_read_native_capture(
    file_path: &str,
    restore_gps: bool,
    restore_date: bool,
) -> Result<super::model::SourceCapture, String> {
    if !restore_gps && !restore_date {
        return Ok(super::model::SourceCapture::default());
    }
    let info = fs::metadata(file_path)
        .map_err(|e| format!("Failed to read original file: {e}"))?;
    if !info.is_file() || crate::t_utils::is_cloud_only(&info) {
        return Err("Original file is not available locally".into());
    }
    let file_type = crate::t_utils::get_file_type(file_path);
    let embedded = super::embedded::try_read(Path::new(file_path))
        .map_err(|e| format!("Failed to read embedded metadata: {e}"))?;
    let video = if file_type == Some(2) {
        Some(
            crate::t_video::get_video_metadata(file_path)
                .map_err(|e| format!("Failed to probe video metadata: {e}"))?,
        )
    } else {
        None
    };
    let mut capture = extract_native_capture(
        file_path,
        file_type,
        (embedded.latitude, embedded.longitude, embedded.altitude),
        embedded.date.as_deref(),
        video.as_ref(),
        restore_gps,
        false,
    );
    if restore_date {
        capture.date = if let Some(video) = video.as_ref() {
            let value = video.e_date_time.as_deref().or(embedded.date.as_deref());
            let taken = value
                .and_then(crate::t_utils::meta_date_to_timestamp)
                .or_else(|| {
                    crate::t_utils::systemtime_to_timestamp(
                        fs::metadata(file_path).ok().and_then(|info| info.modified().ok()),
                    )
                });
            Some((value.map(str::to_owned), taken))
        } else if let Some(file_type) = file_type {
            Some(
                crate::t_sqlite::AFile::native_capture_date(file_path, file_type, None)
                    .map_err(|e| format!("Failed to read native capture date: {e}"))?,
            )
        } else {
            None
        };
    }
    Ok(capture)
}

fn import_sources(
    file_id: i64,
    file_path: &str,
    conn: &Connection,
    mode: XmpImportMode,
    system: Option<super::system::SystemMetadata>,
    extracted_software: Option<Option<&str>>,
    fresh_capture: Option<&crate::t_sqlite::AFile>,
    embedded_description: Option<&str>,
) -> Result<bool, String> {
    let sidecar_path = find_xmp_sidecar(Path::new(file_path));
    // Manual import changes catalog values, not the automatic source snapshot.
    if mode == XmpImportMode::ManualOverwrite {
        let Some(path) = sidecar_path else {
            return Ok(false);
        };
        let xml = read_xmp_content(&path)?;
        let parsed = parse_xmp_with_source_text(&xml)?;
        let (meta, _text, gps, date, _rating_rejected, face_regions) = &parsed;
        let date_capture = date.and_then(|taken| {
            let local = chrono::DateTime::from_timestamp(taken, 0)?.with_timezone(&chrono::Local);
            Some((Some(local.format("%Y:%m:%d %H:%M:%S").to_string()), Some(taken)))
        });
        let capture = super::model::SourceCapture {
            gps: gps.map(|(lat, lon, alt)| (Some(lat), Some(lon), alt)),
            date: date_capture,
        };
        let changed = super::merge::apply_with_source_text(
            file_id,
            meta,
            conn,
            mode,
            None,
            None,
            Some(capture),
            |_| "xmp_sidecar",
        )?;
        let faces_changed = import_xmp_face_regions(conn, file_id, face_regions)?;
        writeback::record_import(conn, file_id, Some(&path), Some(parsed), true)?;
        return Ok(changed || faces_changed);
    }
    // The media fingerprint also backfills embedded metadata on existing files
    // once, without repeating deep parsing on every unchanged folder scan.
    // v5 backfills Windows comments and includes system attribute changes.
    let media_info = fs::metadata(file_path).ok();
    if media_info.is_none() && sidecar_path.is_none() {
        return Ok(false);
    }
    let sidecar_info = sidecar_path
        .as_ref()
        .map(fs::metadata)
        .transpose()
        .map_err(|e| e.to_string())?;
    let snapshot = if media_info
        .as_ref()
        .is_some_and(|info| !crate::t_utils::is_cloud_only(info))
    {
        system.unwrap_or_else(|| super::system::read_system(Path::new(file_path)))
    } else {
        super::system::SystemMetadata {
            metadata: XmpMetadata::default(),
            fingerprint: String::new(),
        }
    };
    let local_media = media_info.as_ref().is_some_and(|info| !crate::t_utils::is_cloud_only(info));
    let source_version = format!(
        "{}:{:?}:{}:{:?}:{:?}:{}",
        file_path,
        media_info.as_ref().and_then(|info| info.modified().ok()),
        media_info.map(|info| info.len()).unwrap_or(0),
        sidecar_path,
        sidecar_info.map(|info| (info.modified().ok(), info.len())),
        snapshot.fingerprint
    );
    let previous: Option<String> = conn.query_row(
        "SELECT fingerprint FROM axmp_imports WHERE file_id = ?1",
        [file_id],
        |row| row.get(0),
    ).optional().map_err(|error| error.to_string())?.flatten();
    let mut imported_packet = None;
    let (had_sidecar_gps, had_sidecar_date) = previous.as_deref().map(capture_overrides).unwrap_or_default();
    if mode != XmpImportMode::RefreshNonDestructive
        && previous.as_deref().and_then(|value| value.strip_prefix(schema::IMPORT_PREFIX))
            .and_then(|value| value.strip_prefix(if had_sidecar_gps { GPS_FINGERPRINT_MARKER } else { "" }))
            .and_then(|value| value.strip_prefix(if had_sidecar_date { DATE_FINGERPRINT_MARKER } else { "" }))
            == Some(source_version.as_str())
    {
        return Ok(false);
    }
    let embedded = local_media
        .then(|| super::embedded::try_read(Path::new(file_path)))
        .transpose();
    let embedded_failed = embedded.is_err();
    let embedded = embedded.ok().flatten().unwrap_or_default();
    let embedded_gps = (embedded.latitude, embedded.longitude, embedded.altitude);
    let mut source = super::model::SourceText {
        title: embedded.title,
        headline: embedded.headline,
        creator: embedded.artist,
        copyright: embedded.copyright,
        software: embedded.software,
        sublocation: embedded.sublocation,
        city: embedded.city,
        state: embedded.state,
        country: embedded.country,
        country_code: embedded.country_code,
    };
    let mut meta = embedded.organization;
    if let Some(description) = embedded_description.filter(|value| !value.trim().is_empty()) {
        meta.description = Some(description.to_owned());
    }
    let embedded_tags = meta.tags.clone().unwrap_or_default();
    super::merge::merge_system(&mut meta, snapshot.metadata);
    let mut sidecar_gps = None;
    let mut sidecar_date = None;
    let mut sidecar_face_regions = Vec::new();
    let mut tag_source = "embedded_metadata";
    if let Some(path) = sidecar_path.as_ref() {
        let xml = read_xmp_content(path)?;
        let parsed = parse_xmp_with_source_text(&xml)?;
        let (sidecar, text, gps, date, _rating_rejected, face_regions) = parsed.clone();
        imported_packet = Some(parsed);
        sidecar_face_regions = face_regions;
        sidecar_gps = gps;
        sidecar_date = date;
        source.title = text.title.or(source.title);
        source.headline = text.headline.or(source.headline);
        source.creator = text.creator.or(source.creator);
        source.copyright = text.copyright.or(source.copyright);
        source.software = text.software.or(source.software);
        source.sublocation = text.sublocation.or(source.sublocation);
        source.city = text.city.or(source.city);
        source.state = text.state.or(source.state);
        source.country = text.country.or(source.country);
        source.country_code = text.country_code.or(source.country_code);
        if sidecar.tags.is_some() {
            tag_source = "xmp_sidecar";
        }
        super::merge::merge_sidecar(&mut meta, sidecar);
    }
    // Explicit refresh provides freshly extracted values. On a sidecar-only
    // rescan, read the native values again only when removing an override.
    let restore_gps = had_sidecar_gps && sidecar_gps.is_none() && fresh_capture.is_none();
    let restore_date = had_sidecar_date && sidecar_date.is_none() && fresh_capture.is_none();
    let file_type = crate::t_utils::get_file_type(file_path);
    let is_video = file_type == Some(2);
    let probe = (local_media && is_video && extracted_software.is_none()
        && (source.software.is_none() || restore_gps || restore_date))
        .then(|| crate::t_video::get_video_metadata(file_path));
    let probe_failed = probe.as_ref().is_some_and(Result::is_err);
    let video = probe.as_ref().and_then(|result| result.as_ref().ok());
    if local_media && source.software.is_none() && is_video {
        // FFprobe exposes native video tags (such as encoder) that the XMP reader does not map.
        source.software = match extracted_software {
            Some(value) => value.map(str::to_owned),
            None => video.and_then(|metadata| metadata.e_software.clone()),
        };
    }
    let mut gps = sidecar_gps.map(|(lat, lon, alt)| (Some(lat), Some(lon), alt));
    // Store the local display form, while keeping the exact instant in taken_date.
    let mut date = sidecar_date.and_then(|taken| {
        let local = chrono::DateTime::from_timestamp(taken, 0)?.with_timezone(&chrono::Local);
        Some((Some(local.format("%Y:%m:%d %H:%M:%S").to_string()), Some(taken)))
    });
    if local_media && !embedded_failed && !probe_failed && (restore_gps || restore_date) {
        let native = extract_native_capture(
            file_path,
            file_type,
            embedded_gps,
            embedded.date.as_deref(),
            video,
            restore_gps,
            restore_date,
        );
        if restore_gps {
            gps = native.gps;
        }
        if restore_date {
            date = native.date;
        }
    }
    if let Some(fresh) = fresh_capture {
        let dirty: i32 = conn
            .query_row("SELECT dirty FROM axmp_imports WHERE file_id=?1", [file_id], |r| r.get(0))
            .unwrap_or(0);
        let cleared_capture: (bool, bool) = if dirty & (schema::GPS_BIT | schema::CAPTURE_DATE_BIT) != 0 {
            conn.query_row(
                "SELECT gps_latitude IS NULL, e_date_time IS NULL FROM afiles WHERE id=?1",
                [file_id],
                |r| Ok((r.get::<_, bool>(0)? && (dirty & schema::GPS_BIT) != 0, r.get::<_, bool>(1)? && (dirty & schema::CAPTURE_DATE_BIT) != 0)),
            ).unwrap_or((false, false))
        } else {
            (false, false)
        };
        if !cleared_capture.0 {
            gps = gps.or(Some((fresh.gps_latitude, fresh.gps_longitude, fresh.gps_altitude)));
        }
        if !cleared_capture.1 {
            date = date.or_else(|| Some((fresh.e_date_time.clone(), fresh.taken_date)));
        }
    }
    let preserve_source = !local_media || embedded_failed;
    if preserve_source || probe_failed {
        let mut previous = conn.query_row(
            "SELECT e_title,e_headline,e_artist,e_copyright,e_software FROM afiles WHERE id=?1",
            [file_id],
            |row| Ok(super::model::SourceText {
                title: row.get(0)?, headline: row.get(1)?, creator: row.get(2)?,
                copyright: row.get(3)?, software: row.get(4)?,
                ..Default::default()
            }),
        ).map_err(|e| e.to_string())?;
        if table_has_columns(conn, "afiles", &schema::IPTC_LOCATION_COLUMNS)? {
            let (sublocation, city, state, country, country_code) = conn.query_row(
                "SELECT e_sublocation,e_city,e_state,e_country,e_country_code FROM afiles WHERE id=?1",
                [file_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            ).map_err(|e| e.to_string())?;
            previous.sublocation = sublocation;
            previous.city = city;
            previous.state = state;
            previous.country = country;
            previous.country_code = country_code;
        }
        if preserve_source {
            source.title = source.title.or(previous.title);
            source.headline = source.headline.or(previous.headline);
            source.creator = source.creator.or(previous.creator);
            source.copyright = source.copyright.or(previous.copyright);
            source.sublocation = source.sublocation.or(previous.sublocation);
            source.city = source.city.or(previous.city);
            source.state = source.state.or(previous.state);
            source.country = source.country.or(previous.country);
            source.country_code = source.country_code.or(previous.country_code);
        }
        source.software = source.software.or(previous.software);
    }
    if source.software.as_ref().is_some_and(|value| value.trim().is_empty()) {
        source.software = None;
    }
    // Fast path: initial-scan files with no sidecar and no embedded/system organization
    // metadata (rating/favorite/culling/tags/description) need no separate XMP write
    // transaction; source text fields were already written by AFile::insert.
    let meta_empty = meta.favorite.is_none()
        && meta.rating.is_none()
        && meta.culling_flag.is_none()
        && meta.tags.is_none()
        && meta.hierarchical_tags.is_none()
        && meta.description.is_none();
    if mode == XmpImportMode::InitialScan
        && sidecar_path.is_none()
        && previous.is_none()
        && !embedded_failed
        && !probe_failed
        && !restore_gps
        && !restore_date
        && gps.is_none()
        && date.is_none()
        && sidecar_face_regions.is_empty()
        && meta_empty
    {
        return Ok(false);
    }
    // Leave the fingerprint invalid so the next scan can retry a partial read.
    let retry_gps = restore_gps && gps.is_none();
    let retry_date = restore_date && date.is_none();
    let gps_marker = if sidecar_gps.is_some() || retry_gps { GPS_FINGERPRINT_MARKER } else { "" };
    let date_marker = if sidecar_date.is_some() || retry_date { DATE_FINGERPRINT_MARKER } else { "" };
    let fingerprint = if embedded_failed || probe_failed || retry_gps || retry_date {
        if gps_marker.is_empty() && date_marker.is_empty() { String::new() } else {
            format!("{}{gps_marker}{date_marker}retry", schema::IMPORT_PREFIX)
        }
    } else {
        format!("{}{gps_marker}{date_marker}{source_version}", schema::IMPORT_PREFIX)
    };
    let capture = super::model::SourceCapture { gps, date };
    let changed = super::merge::apply_with_source_text(file_id, &meta, conn, mode, Some(&fingerprint), Some(&source), Some(capture), |tag| {
        if tag_source == "embedded_metadata" && !embedded_tags.iter().any(|value| value.trim().eq_ignore_ascii_case(tag.trim()))
            && !meta.hierarchical_tags.as_ref().is_some_and(|paths| paths.iter().any(|path| path == tag))
        {
            "system_metadata"
        } else {
            tag_source
        }
    })?;
    let faces_changed = import_xmp_face_regions(conn, file_id, &sidecar_face_regions)?;
    writeback::record_import(
        conn,
        file_id,
        sidecar_path.as_deref(),
        imported_packet,
        mode == XmpImportMode::InitialScan,
    )?;
    Ok(changed || faces_changed)
}

/// Scanner-derived descriptions preserve local edits and explicit clears.
pub fn import_scanned_description(
    file_id: i64,
    description: String,
    conn: &Connection,
) -> Result<bool, String> {
    apply_with_state(
        file_id,
        &XmpMetadata {
            description: Some(description),
            ..Default::default()
        },
        conn,
        XmpImportMode::RescanNonDestructive,
        None,
    )
}

/// Installs durable import state and observes local edits, including clears.
/// Import writes restore the prior dirty mask within the same transaction.
pub fn initialize(conn: &Connection) -> Result<(), String> {
    crate::t_tags::initialize(conn)?;
    crate::t_image_edits::initialize(conn)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS axmp_imports (
        file_id INTEGER PRIMARY KEY REFERENCES afiles(id) ON DELETE CASCADE,
        fingerprint TEXT, dirty INTEGER NOT NULL DEFAULT 0
    );",
    )
    .map_err(|e| e.to_string())?;
    for field in schema::CATALOG_FIELDS {
        let Some(column) = field.column() else { continue };
        let bit = field.mask();
        conn.execute_batch(&format!(
            "CREATE TRIGGER IF NOT EXISTS axmp_local_{column}
        AFTER UPDATE OF {column} ON afiles WHEN NEW.{column} IS NOT OLD.{column}
        BEGIN INSERT INTO axmp_imports(file_id, dirty) VALUES(NEW.id, {bit})
        ON CONFLICT(file_id) DO UPDATE SET dirty = dirty | {bit}; END;"
        ))
        .map_err(|e| e.to_string())?;
    }
    let tag_bit = CatalogField::Tags.mask();
    for (operation, row) in [("INSERT", "NEW"), ("DELETE", "OLD")] {
        conn.execute_batch(&format!("CREATE TRIGGER IF NOT EXISTS axmp_local_tags_{operation}
        AFTER {operation} ON afile_tags BEGIN
        INSERT INTO axmp_imports(file_id, dirty) SELECT {row}.file_id, {tag_bit} WHERE EXISTS(SELECT 1 FROM afiles WHERE id = {row}.file_id)
        ON CONFLICT(file_id) DO UPDATE SET dirty = dirty | {tag_bit}; END;" )).map_err(|e| e.to_string())?;
    }
    conn.execute_batch(&format!(
        "CREATE TRIGGER IF NOT EXISTS axmp_local_tag_name AFTER UPDATE OF name,parent_id ON atags
        WHEN NEW.name IS NOT OLD.name OR NEW.parent_id IS NOT OLD.parent_id BEGIN
        INSERT INTO axmp_imports(file_id,dirty) SELECT DISTINCT file_id,{tag_bit} FROM afile_tags
        WHERE tag_id IN (WITH RECURSIVE tree(id) AS (SELECT NEW.id UNION ALL SELECT t.id FROM atags t JOIN tree ON t.parent_id=tree.id) SELECT id FROM tree)
        ON CONFLICT(file_id) DO UPDATE SET dirty=dirty|{tag_bit}; END;",
    ))
    .map_err(|e| e.to_string())?;
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_atags_name_nocase ON atags(name COLLATE NOCASE)",
    )
    .map_err(|e| e.to_string())?;
    remove_legacy_auto_writeback(conn)?;
    writeback::initialize(conn)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Namespace-Aware XML Parsing Helpers
// ---------------------------------------------------------------------------

#[derive(Default)]
pub(crate) struct XmlNode {
    pub(crate) uri: String,
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) lang: Option<String>,
    pub(crate) attributes: Vec<XmlNode>,
    pub(crate) children: Vec<XmlNode>,
}
impl XmlNode {
    pub(crate) fn value(&self) -> String {
        if let Some(alt) = self
            .children
            .iter()
            .find(|n| n.uri == NS_RDF && n.name == "Alt")
        {
            let items = || {
                alt.children
                    .iter()
                    .filter(|n| n.uri == NS_RDF && n.name == "li")
            };
            return items()
                .find(|n| n.lang.as_deref().is_some_and(|l| l.eq_ignore_ascii_case("x-default")))
                .or_else(|| items().next())
                .map(|n| n.text.trim().to_string())
                .unwrap_or_default();
        }
        self.text.trim().to_string()
    }
}
fn collect_properties<'a>(node: &'a XmlNode, out: &mut Vec<&'a XmlNode>) {
    // Retain support for a standalone RDF Description document.
    if node.name.is_empty() && node.children.len() == 1 {
        let root = &node.children[0];
        if root.uri == NS_RDF && root.name == "Description" {
            if !root.attributes.iter().any(|a| a.uri == NS_RDF && a.name == "nodeID") {
                out.extend(root.attributes.iter());
                out.extend(root.children.iter());
            }
            return;
        }
    }
    if node.uri == NS_RDF && node.name == "RDF" {
        let top_descriptions: Vec<_> = node
            .children
            .iter()
            .filter(|d| {
                d.uri == NS_RDF
                    && d.name == "Description"
                    && !d.attributes.iter().any(|a| a.uri == NS_RDF && a.name == "nodeID")
            })
            .collect();
        let about_of = |d: &'a XmlNode| -> &'a str {
            d.attributes
                .iter()
                .find(|a| a.uri == NS_RDF && a.name == "about")
                .map(|a| a.text.as_str())
                .unwrap_or("")
        };
        let has_empty = top_descriptions.iter().any(|d| about_of(d).is_empty());
        let unique_about = if has_empty {
            Some("")
        } else {
            let mut abouts = top_descriptions.iter().map(|d| about_of(d));
            abouts.next().filter(|first| abouts.all(|other| other == *first))
        };
        if let Some(target_about) = unique_about {
            for description in top_descriptions {
                if about_of(description) != target_about {
                    continue;
                }
                out.extend(description.attributes.iter());
                out.extend(description.children.iter());
            }
        }
        return;
    }
    for child in &node.children {
        collect_properties(child, out);
    }
}
fn resolved_name(result: quick_xml::name::ResolveResult<'_>) -> Result<String, String> {
    match result {
        quick_xml::name::ResolveResult::Bound(ns) => {
            String::from_utf8(ns.as_ref().to_vec()).map_err(|e| e.to_string())
        }
        quick_xml::name::ResolveResult::Unbound => Ok(String::new()),
        quick_xml::name::ResolveResult::Unknown(prefix) => {
            Err(format!("Unbound XML prefix: {:?}", prefix))
        }
    }
}
/// Character and entity references (`&amp;`, `&#233;`) arrive as their own
/// events, separate from the surrounding text.
pub(crate) fn reference_text(reference: &quick_xml::events::BytesRef<'_>) -> Result<String, String> {
    let name = reference.decode().map_err(|e| e.to_string())?;
    quick_xml::escape::unescape(&format!("&{name};"))
        .map(|text| text.into_owned())
        .map_err(|e| e.to_string())
}

pub(crate) fn parse_xml(content: &str) -> Result<XmlNode, String> {
    use quick_xml::{events::Event, reader::NsReader};
    if content.len() > MAX_XMP_BYTES {
        return Err("XMP exceeds 16 MiB size limit".into());
    }
    let mut reader = NsReader::from_str(content);
    let mut nodes = 0usize;
    let mut expanded = 0usize;
    let mut stack = vec![XmlNode::default()];
    loop {
        let event = reader.read_event().map_err(|e| e.to_string())?;
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                if stack.len() > MAX_XML_DEPTH {
                    return Err("XMP nesting depth limit exceeded".into());
                }
                nodes += 1;
                if nodes > MAX_XML_NODES {
                    return Err("XMP node limit exceeded".into());
                }
                let (ns, local) = reader.resolver().resolve_element(e.name());
                let mut node = XmlNode {
                    uri: resolved_name(ns)?,
                    name: String::from_utf8_lossy(local.as_ref()).into_owned(),
                    ..Default::default()
                };
                expanded += node.uri.len() + node.name.len();
                if expanded > MAX_XML_EXPANDED_BYTES {
                    return Err("XMP expanded text limit exceeded".into());
                }
                for attr in e.attributes() {
                    let attr = attr.map_err(|e| e.to_string())?;
                    nodes += 1;
                    if nodes > MAX_XML_NODES {
                        return Err("XMP node limit exceeded".into());
                    }
                    if attr.key.as_ref() == b"xmlns" || attr.key.as_ref().starts_with(b"xmlns:") {
                        continue;
                    }
                    let (ns, local) = reader.resolver().resolve_attribute(attr.key);
                    let uri = resolved_name(ns)?;
                    let name = String::from_utf8_lossy(local.as_ref()).into_owned();
                    let text = attr
                        .decode_and_unescape_value(reader.decoder())
                        .map_err(|e| e.to_string())?
                        .into_owned();
                    expanded += uri.len() + name.len() + text.len();
                    if expanded > MAX_XML_EXPANDED_BYTES {
                        return Err("XMP expanded text limit exceeded".into());
                    }
                    if uri == "http://www.w3.org/XML/1998/namespace" && name == "lang" {
                        node.lang = Some(text.clone());
                    }
                    node.attributes.push(XmlNode {
                        uri,
                        name,
                        text,
                        ..Default::default()
                    });
                }
                if matches!(event, Event::Empty(_)) {
                    stack.last_mut().unwrap().children.push(node);
                } else {
                    stack.push(node);
                }
            }
            Event::End(_) => {
                if stack.len() <= 1 {
                    return Err("Unexpected XML closing tag".into());
                }
                let node = stack.pop().unwrap();
                stack.last_mut().unwrap().children.push(node);
            }
            Event::Text(_) | Event::GeneralRef(_) => {
                let text = match &event {
                    Event::Text(e) => e.decode().map_err(|e| e.to_string())?.into_owned(),
                    Event::GeneralRef(e) => reference_text(e)?,
                    _ => unreachable!(),
                };
                if stack.len() == 1 && !text.trim().is_empty() {
                    return Err("Text outside XML root".into());
                }
                expanded += text.len();
                if expanded > MAX_XML_EXPANDED_BYTES {
                    return Err("XMP expanded text limit exceeded".into());
                }
                stack.last_mut().unwrap().text.push_str(&text);
            }
            Event::CData(e) => {
                let text = e.decode().map_err(|e| e.to_string())?;
                expanded += text.len();
                if expanded > MAX_XML_EXPANDED_BYTES {
                    return Err("XMP expanded text limit exceeded".into());
                }
                stack.last_mut().unwrap().text.push_str(&text);
            }
            Event::DocType(_) => return Err("DTD is not supported in XMP".into()),
            Event::Eof => break,
            _ => {}
        }
    }
    if stack.len() != 1 || stack[0].children.len() != 1 {
        return Err("Incomplete XML document or multiple roots".into());
    }
    Ok(stack.pop().unwrap())
}

// ---------------------------------------------------------------------------
// Non-destructive sidecar writeback (no media writer or EXIF backend)
// ---------------------------------------------------------------------------

static SERIAL: AtomicU64 = AtomicU64::new(0);
static WRITE_LOCK: Mutex<()> = Mutex::new(());
const ALL: i32 = CatalogField::Rating.mask() | CatalogField::Culling.mask()
    | CatalogField::Description.mask() | CatalogField::Tags.mask()
    | CatalogField::Favorite.mask() | schema::FACE_REGION_BIT;

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchResult {
    pub saved_ids: Vec<i64>,
    pub failures: Vec<Failure>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub file_id: i64,
    pub error: String,
}

/// Remove the experimental automatic-export schema on existing libraries.
/// Local-edit protection in axmp_imports is retained for automatic import.
fn remove_legacy_auto_writeback(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "DROP TRIGGER IF EXISTS axmp_write_rating;
        DROP TRIGGER IF EXISTS axmp_write_culling_flag;
        DROP TRIGGER IF EXISTS axmp_write_comments;
        DROP TRIGGER IF EXISTS axmp_write_tags_INSERT;
        DROP TRIGGER IF EXISTS axmp_write_tags_DELETE;
        DROP TRIGGER IF EXISTS axmp_write_tag_name;
        DROP TABLE IF EXISTS axmp_writes;
        DROP TABLE IF EXISTS axmp_write_control;",
    )
    .map_err(|e| e.to_string())
}

fn namespace(result: ResolveResult<'_>) -> Result<String, String> {
    match result {
        ResolveResult::Bound(n) => Ok(String::from_utf8_lossy(n.as_ref()).into()),
        ResolveResult::Unbound => Ok(String::new()),
        ResolveResult::Unknown(_) => Err("Unbound XML namespace".into()),
    }
}
#[derive(Default)]
struct Node {
    uri: String,
    name: String,
    start: usize,
    open_end: usize,
    close: usize,
    end: usize,
    parent: Option<usize>,
    lang: Option<String>,
    about: Option<String>,
    has_node_id: bool,
}
fn escape(s: &str) -> String {
    let sanitized: std::borrow::Cow<'_, str> = if s.bytes().any(|b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r')) {
        std::borrow::Cow::Owned(
            s.chars()
                .filter(|&c| c >= '\u{20}' || matches!(c, '\t' | '\n' | '\r'))
                .collect(),
        )
    } else {
        std::borrow::Cow::Borrowed(s)
    };
    quick_xml::escape::escape(sanitized.as_ref()).into_owned()
}

/// Patch owned properties while preserving unrelated elements and language variants.
fn culling_property(uri: &str, name: &[u8], value: &str) -> bool {
    let name = String::from_utf8_lossy(name);
    (schema::PICK.matches(uri, &name) || schema::GOOD.matches(uri, &name))
        || (schema::REJECTED.matches(uri, &name))
        || schema::DIGIKAM_PICK.matches(uri, &name)
        || (schema::LABEL.matches(uri, &name)
            && matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "pick" | "select" | "reject" | "rejected"
            ))
}

fn property_text(xml: &str, node: &Node) -> Result<String, String> {
    // Text/CDATA scalar properties only. Other managed properties do not need
    // this value, and their nested XML must not be interpreted as a flag.
    if !schema::LABEL.matches(&node.uri, &node.name) && !schema::DIGIKAM_PICK.matches(&node.uri, &node.name) {
        return Ok(String::new());
    }
    let mut reader = quick_xml::Reader::from_str(&xml[node.start..node.end]);
    let mut text = String::new();
    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Text(e) => text.push_str(&e.decode().map_err(|e| e.to_string())?),
            Event::GeneralRef(e) => text.push_str(&reference_text(&e)?),
            Event::CData(e) => text.push_str(&e.decode().map_err(|e| e.to_string())?),
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(text)
}

#[cfg(test)]
fn merge_with_culling(
    xml: &str,
    rating: i32,
    culling: i32,
    tags: &[String],
    description: &str,
    mask: i32,
) -> Result<String, String> {
    merge_with_favorite(xml, rating, culling, false, tags, description, mask & !16)
}

#[cfg(test)]
fn merge_with_favorite(
    xml: &str,
    rating: i32,
    culling: i32,
    favorite: bool,
    tags: &[String],
    description: &str,
    mask: i32,
) -> Result<String, String> {
    merge_with_paths(xml,rating,culling,favorite,tags,None,description,mask,&[],false)
}

fn format_xmp_date(timestamp: i64) -> Option<String> {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|dt| dt.with_timezone(&chrono::Local).to_rfc3339_opts(chrono::SecondsFormat::Secs, false))
}

fn format_xmp_coordinate(value: f64, positive: char, negative: char) -> String {
    let dir = if value < 0.0 { negative } else { positive };
    let abs = value.abs();
    let mut degrees = abs.floor() as u64;
    let mut minutes_micro = ((abs - degrees as f64) * 60.0 * 1_000_000.0).round() as u64;
    if minutes_micro >= 60_000_000 {
        degrees += 1;
        minutes_micro = 0;
    }
    format!("{degrees},{}.{:06}{dir}", minutes_micro / 1_000_000, minutes_micro % 1_000_000)
}

fn capture_date_property(uri: &str, name: &str) -> bool {
    (uri == NS_EXIF && name == "DateTimeOriginal") || (uri == NS_PHOTOSHOP && name == "DateCreated")
}

fn gps_property(uri: &str, name: &str) -> bool {
    uri == NS_EXIF && matches!(name, "GPSLatitude" | "GPSLongitude" | "GPSAltitude" | "GPSAltitudeRef")
}

#[cfg(test)]
fn merge_with_paths(
    xml: &str, rating: i32, culling: i32, favorite: bool,
    tags: &[String], paths: Option<&[String]>, description: &str, mask: i32,
    text: &[(schema::XmpProperty, &str)], explicit_unflagged: bool,
) -> Result<String,String> {
    merge_with_capture(xml, rating, culling, favorite, tags, paths, description, mask, text, explicit_unflagged, None, None)
}

fn merge_with_capture(
    xml: &str, rating: i32, culling: i32, favorite: bool,
    tags: &[String], paths: Option<&[String]>, description: &str, mask: i32,
    text: &[(schema::XmpProperty, &str)], explicit_unflagged: bool,
    capture_date: Option<i64>, capture_gps: Option<Gps>,
) -> Result<String,String> {
    parse_xmp_str(xml)?; // reuse bounded, DTD-free validation
    // Rating and culling are one export unit: Rating=-1 represents an unrated
    // reject, while starred rejects retain their independent Lap rating.
    let mask = if mask & 3 != 0 { mask | 3 } else { mask };
    let mut reader = NsReader::from_str(xml);
    let mut nodes: Vec<Node> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut patches: Vec<(usize, usize, String)> = Vec::new();
    let mut tag_writer = keywords::TagWriter::default();
    let mut had_culling = explicit_unflagged;
    let mut had_darktable_rejected = false;
    let mut had_photoshop_date_created = false;
    let mut digikam_pick = None;
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|e| e.to_string())?;
        let end = reader.buffer_position() as usize;
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let (ns, local) = reader.resolver().resolve_element(e.name());
                let mut node = Node {
                    uri: namespace(ns)?,
                    name: String::from_utf8_lossy(local.as_ref()).into(),
                    start,
                    open_end: end,
                    close: start,
                    end,
                    parent: stack.last().copied(),
                    ..Default::default()
                };
                let mut filtered = e.to_owned();
                filtered.clear_attributes();
                let mut changed = false;
                let mut retained_property = false;
                for a in e.attributes() {
                    let a = a.map_err(|e| e.to_string())?;
                    let (ns, local) = reader.resolver().resolve_attribute(a.key);
                    let uri = namespace(ns)?;
                    let name = String::from_utf8_lossy(local.as_ref());
                    if uri == NS_RDF && name == "about" {
                        node.about = Some(
                            a.decode_and_unescape_value(reader.decoder())
                                .map_err(|e| e.to_string())?
                                .into_owned(),
                        );
                    }
                    if uri == NS_RDF && name == "nodeID" {
                        node.has_node_id = true;
                    }
                    if uri == "http://www.w3.org/XML/1998/namespace" && name == "lang" {
                        node.lang = Some(
                            a.decode_and_unescape_value(reader.decoder())
                                .map_err(|e| e.to_string())?
                                .into_owned(),
                        );
                    }
                }
                // Strip managed shorthand attributes, only on the photo's Description.
                if node.uri == NS_RDF
                    && node.name == "Description"
                    && node
                        .parent
                        .is_some_and(|i| nodes[i].uri == NS_RDF && nodes[i].name == "RDF")
                    && !node.has_node_id
                {
                    filtered.clear_attributes();
                    for a in e.attributes() {
                        let a = a.map_err(|e| e.to_string())?;
                        let (ns, local) = reader.resolver().resolve_attribute(a.key);
                        let uri = namespace(ns)?;
                        let local_name = String::from_utf8_lossy(local.as_ref());
                        let is_culling = mask & CatalogField::Culling.mask() != 0
                            && culling_property(
                                &uri,
                                local.as_ref(),
                                &a.decode_and_unescape_value(reader.decoder())
                                    .map_err(|e| e.to_string())?,
                            );
                        let is_date = mask & schema::CAPTURE_DATE_BIT != 0
                            && capture_date_property(&uri, local_name.as_ref());
                        let is_gps = mask & schema::GPS_BIT != 0
                            && gps_property(&uri, local_name.as_ref());
                        let own = (schema::FAVORITE.matches(&uri, local_name.as_ref())
                            && mask & CatalogField::Favorite.mask() != 0)
                            || (schema::RATING.matches(&uri, local_name.as_ref()) && mask & CatalogField::Rating.mask() != 0)
                            || (keywords::writable_property(&uri, local.as_ref()) && mask & CatalogField::Tags.mask() != 0)
                            || (schema::DESCRIPTION[0].matches(&uri, local_name.as_ref()) && mask & CatalogField::Description.mask() != 0)
                            || is_culling
                            || is_date
                            || is_gps;
                        let own = own || text.iter().any(|(property, _)|
                            property.matches(&uri, local_name.as_ref()));
                        if own {
                            tag_writer.observe(&uri, local_name.as_ref());
                            had_culling |= is_culling;
                            had_darktable_rejected |=
                                schema::REJECTED.matches(&uri, local_name.as_ref());
                            had_photoshop_date_created |=
                                uri == NS_PHOTOSHOP && local_name.as_ref() == "DateCreated";
                            if schema::DIGIKAM_PICK.matches(&uri, local_name.as_ref()) {
                                digikam_pick = Some(a.decode_and_unescape_value(reader.decoder()).map_err(|e| e.to_string())?.trim() == "2");
                            }
                            changed = true;
                        } else {
                            // Attribute already contains validated, escaped source bytes.
                            // Preserve those bytes, including namespace declarations.
                            retained_property |= !(a.key.as_ref() == b"xmlns"
                                || a.key.as_ref().starts_with(b"xmlns:")
                                || (uri == NS_RDF && local.as_ref() == b"about"));
                            filtered.push_attribute(a);
                        }
                    }
                    if changed {
                        let mut writer = quick_xml::Writer::new(Vec::new());
                        writer
                            .write_event(if matches!(event, Event::Empty(_)) {
                                Event::Empty(filtered)
                            } else {
                                Event::Start(filtered)
                            })
                            .map_err(|e| e.to_string())?;
                        patches.push((
                            start,
                            end,
                            if matches!(event, Event::Empty(_)) && !retained_property {
                                String::new()
                            } else {
                                String::from_utf8(writer.into_inner()).map_err(|e| e.to_string())?
                            },
                        ));
                    }
                }
                nodes.push(node);
                let index = nodes.len() - 1;
                if matches!(event, Event::Start(_)) {
                    stack.push(index);
                }
            }
            Event::End(_) => {
                let index = stack.pop().ok_or("Unexpected closing tag")?;
                nodes[index].close = start;
                nodes[index].end = end;
            }
            Event::PI(ref e) if e.target() == b"xpacket" => {
                let content = std::str::from_utf8(e.content()).map_err(|e| e.to_string())?;
                let pseudo = format!("<packet {content}/>");
                let mut pi_reader = quick_xml::Reader::from_str(&pseudo);
                if let Event::Empty(packet) = pi_reader.read_event().map_err(|e| e.to_string())? {
                    for attr in packet.attributes() {
                        let attr = attr.map_err(|e| e.to_string())?;
                        if attr.key.as_ref() == b"end" && attr.value.as_ref() == b"r" {
                            return Err("XMP packet is marked read-only".into());
                        }
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let rdf: Vec<_> = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.uri == NS_RDF && n.name == "RDF")
        .collect();
    if rdf.len() != 1 {
        return Err("Expected one RDF metadata container".into());
    }
    let (rdf_id, rdf) = rdf[0];
    let top_descriptions: Vec<_> = nodes
        .iter()
        .filter(|n| n.parent == Some(rdf_id) && n.uri == NS_RDF && n.name == "Description")
        .collect();
    if top_descriptions.iter().any(|n| n.has_node_id) {
        return Err(
            "Named RDF subjects require manual resolution; original sidecar retained".into(),
        );
    }
    let mut distinct_abouts = top_descriptions
        .iter()
        .map(|n| n.about.as_deref().unwrap_or(""))
        .collect::<Vec<_>>();
    distinct_abouts.sort_unstable();
    distinct_abouts.dedup();
    if distinct_abouts.len() > 1 {
        return Err(
            "Multiple RDF subjects require manual resolution; original sidecar retained".into(),
        );
    }
    let primary_about = distinct_abouts.first().copied().unwrap_or("");
    let mut found_text = std::collections::HashSet::new();
    for (id, n) in nodes.iter().enumerate() {
        let Some(parent) = n.parent else { continue };
        let p = &nodes[parent];
        if p.uri != NS_RDF
            || p.name != "Description"
            || p.parent != Some(rdf_id)
            || p.has_node_id
        {
            continue;
        }
        let is_culling = mask & CatalogField::Culling.mask() != 0
            && culling_property(&n.uri, n.name.as_bytes(), &property_text(xml, n)?);
        let is_date = mask & schema::CAPTURE_DATE_BIT != 0 && capture_date_property(&n.uri, &n.name);
        let is_gps = mask & schema::GPS_BIT != 0 && gps_property(&n.uri, &n.name);
        if (mask & CatalogField::Favorite.mask() != 0 && schema::FAVORITE.matches(&n.uri, &n.name))
            || (mask & CatalogField::Rating.mask() != 0 && schema::RATING.matches(&n.uri, &n.name))
            || (mask & CatalogField::Tags.mask() != 0 && keywords::writable_property(&n.uri, n.name.as_bytes()))
            || (mask & CatalogField::Description.mask() != 0
                && schema::DESCRIPTION[1..].iter().any(|p| p.matches(&n.uri, &n.name)))
            || is_culling
            || is_date
            || is_gps
        {
            had_culling |= is_culling;
            had_darktable_rejected |= schema::REJECTED.matches(&n.uri, &n.name);
            had_photoshop_date_created |= n.uri == NS_PHOTOSHOP && n.name == "DateCreated";
            if schema::DIGIKAM_PICK.matches(&n.uri, &n.name) {
                digikam_pick = Some(property_text(xml, n)?.trim() == "2");
            }
            tag_writer.observe(&n.uri, &n.name);
            patches.push((n.start, n.end, String::new()));
        }
        let description_field = (mask & CatalogField::Description.mask() != 0)
            .then_some((schema::DESCRIPTION[0], description));
        if let Some((property, value)) = description_field.into_iter().chain(text.iter().copied())
            .find(|(property, _)| property.matches(&n.uri, &n.name))
        {
            if !found_text.insert(property.name) {
                return Err("Multiple editable XMP properties require manual resolution".into());
            }
            if !is_language_alternative(property) {
                patches.push((n.start, n.end, editable_text_xml(property, value)));
                continue;
            }
            let alts: Vec<_> = nodes
                .iter()
                .enumerate()
                .filter(|(_, a)| a.parent == Some(id) && a.uri == NS_RDF && a.name == "Alt")
                .collect();
            if alts.len() == 1 && alts[0].1.open_end == alts[0].1.end {
                // A self-closing Alt is a valid empty language container.
                let alt = alts[0].1;
                patches.push((
                    alt.start,
                    alt.end,
                    format!(
                        "<rdf:Alt xmlns:rdf=\"{NS_RDF}\"><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt>",
                        escape(value)
                    ),
                ));
            } else if alts.len() == 1 {
                let (alt_id, alt) = alts[0];
                for li in nodes.iter().filter(|li| {
                    li.parent == Some(alt_id)
                        && li.uri == NS_RDF
                        && li.name == "li"
                        && li.lang.as_deref().is_some_and(|l| l.eq_ignore_ascii_case("x-default"))
                }) {
                    patches.push((li.start, li.end, String::new()));
                }
                // ISO 16684-1 §8.2.2.4 requires xml:lang="x-default" as the first item in rdf:Alt.
                patches.push((
                    alt.open_end,
                    alt.open_end,
                    format!(
                        "<rdf:li xmlns:rdf=\"{NS_RDF}\" xml:lang=\"x-default\">{}</rdf:li>",
                        escape(value)
                    ),
                ));
            } else if nodes.iter().any(|c| c.parent == Some(id)) {
                return Err("Unsupported editable XMP structure; original sidecar retained".into());
            } else {
                patches.push((n.start, n.end, editable_text_xml(property, value)));
            }
        }
    }
    let mut properties = String::new();
    if mask & CatalogField::Favorite.mask() != 0 {
        let property = schema::FAVORITE;
        let name = property.qualified_name();
        properties += &format!("<{name} xmlns:{}=\"{}\">{}</{name}>",
            property.prefix, property.uri, if favorite { "True" } else { "False" });
    }
    if mask & CatalogField::Rating.mask() != 0 {
        // darktable reads Reject from Rating=-1; preserve any existing star rating.
        let rating = rating.clamp(0, 5);
        let exported_rating = if rating == 0 && culling == 2 { -1 } else { rating };
        properties += &schema::RATING.text_xml(&exported_rating.to_string());
    }
    if mask & CatalogField::Culling.mask() != 0 {
        if culling != 0 || had_culling {
            let pick = match culling {
                1 => 1,
                2 => -1,
                _ => 0,
            };
            properties += &schema::PICK.text_xml(&pick.to_string());
        }
        if culling == 1 || culling == 2 {
            properties += &schema::GOOD.text_xml(if culling == 1 { "True" } else { "False" });
        }
        if had_darktable_rejected {
            properties += &schema::REJECTED.text_xml(if culling == 2 { "1" } else { "0" });
        }
        if let Some(pending) = digikam_pick {
            let value = match culling { 1 => 3, 2 => 1, _ if pending => 2, _ => 0 };
            properties += &format!("<digiKam:PickLabel xmlns:digiKam=\"{}\">{value}</digiKam:PickLabel>", schema::NS_DIGIKAM);
        }
    }
    if mask & CatalogField::Tags.mask() != 0 {
        properties += &tag_writer.render(tags, paths);
    }
    if mask & CatalogField::Description.mask() != 0 && !found_text.contains("description") {
        properties += &editable_text_xml(schema::DESCRIPTION[0], description);
    }
    for &(property, value) in text {
        if !found_text.contains(property.name) {
            properties += &editable_text_xml(property, value);
        }
    }
    let mut need_exif_ns = false;
    let mut need_photoshop_ns = false;
    if mask & schema::CAPTURE_DATE_BIT != 0
        && let Some(ts) = capture_date
        && let Some(iso) = format_xmp_date(ts)
    {
        need_exif_ns = true;
        properties += &format!("<exif:DateTimeOriginal>{}</exif:DateTimeOriginal>", escape(&iso));
        if had_photoshop_date_created {
            need_photoshop_ns = true;
            properties += &format!("<photoshop:DateCreated>{}</photoshop:DateCreated>", escape(&iso));
        }
    }
    if mask & schema::GPS_BIT != 0
        && let Some((lat, lon, alt)) = capture_gps
    {
        need_exif_ns = true;
        properties += &format!(
            "<exif:GPSLatitude>{}</exif:GPSLatitude><exif:GPSLongitude>{}</exif:GPSLongitude>",
            format_xmp_coordinate(lat, 'N', 'S'),
            format_xmp_coordinate(lon, 'E', 'W'),
        );
        if let Some(altitude) = alt.filter(|v| v.is_finite()) {
            let scaled = (altitude.abs() * 100.0).round() as u64;
            let alt_ref = if altitude < 0.0 { "1" } else { "0" };
            properties += &format!(
                "<exif:GPSAltitude>{scaled}/100</exif:GPSAltitude><exif:GPSAltitudeRef>{alt_ref}</exif:GPSAltitudeRef>"
            );
        }
    }
    let extra_ns = format!(
        "{}{}",
        if need_exif_ns { format!(" xmlns:exif=\"{NS_EXIF}\"") } else { String::new() },
        if need_photoshop_ns { format!(" xmlns:photoshop=\"{NS_PHOTOSHOP}\"") } else { String::new() },
    );
    let about_attr = escape(primary_about);
    let addition = format!(
        "<rdf:Description xmlns:rdf=\"{NS_RDF}\" xmlns:xmp=\"{NS_XMP}\" xmlns:dc=\"{NS_DC}\" xmlns:xmpDM=\"{NS_XMP_DM}\" xmlns:darktable=\"{NS_DARKTABLE}\"{extra_ns} rdf:about=\"{about_attr}\">{properties}</rdf:Description>"
    );
    if rdf.open_end == rdf.end {
        // empty RDF element
        let opening = xml[rdf.start..rdf.end]
            .trim_end_matches('>')
            .trim_end_matches('/');
        let qname = xml[rdf.start + 1..rdf.end]
            .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .next()
            .ok_or("Invalid RDF name")?;
        patches.push((
            rdf.start,
            rdf.end,
            format!("{opening}>{addition}</{qname}>"),
        ));
    } else {
        patches.push((rdf.close, rdf.close, addition));
    }
    patches.sort_by_key(|p| (p.0, p.1));
    let mut out = String::new();
    let mut cursor = 0;
    for (start, end, value) in patches {
        if start < cursor {
            return Err("Overlapping XMP properties".into());
        }
        out += &xml[cursor..start];
        out += &value;
        cursor = end;
    }
    out += &xml[cursor..];
    parse_xmp_str(&out)?;
    Ok(out)
}
fn is_language_alternative(property: schema::XmpProperty) -> bool {
    property.uri == NS_DC && matches!(property.name, "description" | "title" | "rights")
}

fn editable_text_xml(property: schema::XmpProperty, value: &str) -> String {
    let name = property.qualified_name();
    let body = if is_language_alternative(property) {
        format!("<rdf:Alt xmlns:rdf=\"{NS_RDF}\"><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt>", escape(value))
    } else if property.matches(NS_DC, "creator") {
        let entries: String = value.lines().map(str::trim).filter(|name| !name.is_empty())
            .map(|name| format!("<rdf:li>{}</rdf:li>", escape(name))).collect();
        format!("<rdf:Seq xmlns:rdf=\"{NS_RDF}\">{entries}</rdf:Seq>")
    } else {
        escape(value)
    };
    format!("<{name} xmlns:{}=\"{}\">{body}</{name}>", property.prefix, property.uri)
}

fn bounded_read(path: &Path) -> Result<Vec<u8>, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.file_type().is_symlink() || crate::t_utils::is_cloud_only(&meta) {
        return Err("Sidecar is not an available regular local file".into());
    }
    if meta.permissions().readonly() {
        return Err("Sidecar is read-only".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("XMP exceeds 16 MiB".into());
    }
    Ok(bytes)
}

#[derive(Default)]
struct ExportDirectory {
    sidecars: HashMap<String, PathBuf>,
    media_stems: HashMap<String, usize>,
}

impl ExportDirectory {
    fn insert_sidecar(&mut self, path: &Path) {
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            return;
        };
        let chosen = self
            .sidecars
            .entry(name.to_owned())
            .or_insert_with(|| path.to_path_buf());
        if path < chosen.as_path() {
            *chosen = path.to_path_buf();
        }
    }

    fn read(parent: &Path) -> Result<Self, String> {
        let mut index = Self::default();
        for entry in fs::read_dir(parent).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("xmp"))
            {
                if path.is_file() {
                    index.insert_sidecar(&path);
                }
            } else if path.to_str().is_some_and(|s| crate::t_utils::get_file_type(s).is_some()) {
                if let Some(stem) = path.file_stem() {
                    *index.media_stems.entry(stem.to_string_lossy().to_ascii_lowercase()).or_default() += 1;
                }
            }
        }
        Ok(index)
    }
}

/// Scoped to one export batch; directories may be interleaved.
#[derive(Default)]
struct ExportIndex(HashMap<PathBuf, Result<ExportDirectory, String>>, u64);
impl ExportIndex {
    fn directory(&mut self, parent: &Path) -> Result<&mut ExportDirectory, String> {
        let revision = SIDECAR_REVISION.load(Ordering::Acquire);
        if self.1 != revision { self.0.clear(); self.1 = revision; }
        self.0
            .entry(parent.to_path_buf())
            .or_insert_with(|| ExportDirectory::read(parent))
            .as_mut()
            .map_err(|e| e.clone())
    }
    fn published(&mut self, path: &Path) {
        if let Some(Ok(directory)) = path.parent().and_then(|p| self.0.get_mut(p)) {
            directory.insert_sidecar(path);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct ExportDestination {
    target: PathBuf,
    /// When forking from a shared stem-only sidecar, seed the new file-specific
    /// sidecar from it so third-party properties are preserved without mutating
    /// the shared sidecar.
    seed: Option<PathBuf>,
}

static XMP_SIDECAR_USE_BASENAME: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) fn set_xmp_sidecar_use_basename(use_basename: bool) {
    XMP_SIDECAR_USE_BASENAME.store(use_basename, Ordering::Relaxed);
}

pub(crate) fn is_xmp_sidecar_use_basename() -> bool {
    XMP_SIDECAR_USE_BASENAME.load(Ordering::Relaxed)
}

fn destination(media: &Path, cache: &mut ExportIndex) -> Result<ExportDestination, String> {
    let parent = media.parent().ok_or("Missing parent folder")?;
    let file = media
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid media filename")?;
    let stem = media
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("Invalid media filename")?;
    let directory = cache.directory(parent)?;
    let canonical = parent.join(format!("{file}.xmp"));
    let shared_stem = directory
        .media_stems
        .get(&stem.to_ascii_lowercase())
        .copied()
        .unwrap_or(0)
        > 1;
    if let Some(existing) = directory.sidecars.get(file) {
        return Ok(ExportDestination {
            target: existing.clone(),
            seed: None,
        });
    }
    let Some(existing) = directory.sidecars.get(stem) else {
        let target = if is_xmp_sidecar_use_basename() && !shared_stem {
            parent.join(format!("{stem}.xmp"))
        } else {
            canonical
        };
        return Ok(ExportDestination {
            target,
            seed: None,
        });
    };
    // Cache the RAW/JPEG shared-stem check together with sidecar discovery.
    if shared_stem {
        return Ok(ExportDestination {
            target: canonical,
            seed: Some(existing.clone()),
        });
    }
    Ok(ExportDestination {
        target: existing.clone(),
        seed: None,
    })
}

/// Preserve the original BOM encoding, including any XML encoding declaration.
fn encode_xmp_text<'a>(text: &'a str, original: Option<&[u8]>) -> std::borrow::Cow<'a, [u8]> {
    let original = original.unwrap_or_default();
    if original.starts_with(&[0xff, 0xfe, 0, 0]) || original.starts_with(&[0, 0, 0xfe, 0xff]) {
        let little = original[0] == 0xff;
        let mut bytes = original[..4].to_vec();
        for character in text.chars() {
            let value = character as u32;
            bytes.extend(if little {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            });
        }
        bytes.into()
    } else if original.starts_with(&[0xff, 0xfe]) || original.starts_with(&[0xfe, 0xff]) {
        let little = original[0] == 0xff;
        let mut bytes = original[..2].to_vec();
        for value in text.encode_utf16() {
            bytes.extend(if little {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            });
        }
        bytes.into()
    } else {
        if !original.starts_with(&[0xef, 0xbb, 0xbf]) {
            return std::borrow::Cow::Borrowed(text.as_bytes());
        }
        let mut bytes = original[..3].to_vec();
        bytes.extend_from_slice(text.as_bytes());
        bytes.into()
    }
}

const EDIT_SETTINGS: schema::XmpProperty = schema::XmpProperty {
    uri: schema::NS_LAP,
    prefix: "lap",
    name: "EditSettings",
};

fn edit_settings(xml: &str) -> Result<Option<String>, String> {
    if !xml.contains("EditSettings") { return Ok(None); }
    let root = parse_xml(xml)?;
    let mut properties = Vec::new();
    collect_properties(&root, &mut properties);
    let mut edits = properties.into_iter().filter(|p| EDIT_SETTINGS.matches(&p.uri, &p.name));
    let value = edits.next().map(XmlNode::value);
    if edits.next().is_some() {
        return Err("Duplicate Lap edit settings".into());
    }
    Ok(value.filter(|value| !value.is_empty()))
}

pub(crate) fn read_edit_sidecar(path: &Path) -> Result<Option<String>, String> {
    edit_settings(&read_xmp_content(path)?)
}

pub(crate) fn read_edit_settings(media: &Path) -> Result<Option<String>, String> {
    match find_xmp_sidecar(media) {
        Some(path) => read_edit_sidecar(&path),
        None => {
            // Distinguish an unavailable folder from a confirmed missing sidecar.
            if !media.parent().is_some_and(Path::is_dir) {
                return Err("Original folder is unavailable".into());
            }
            Ok(None)
        }
    }
}

pub(crate) fn shared_edit_sidecar(media: &Path) -> Result<bool, String> {
    Ok(destination(media, &mut ExportIndex::default())?.seed.is_some())
}

pub(crate) fn write_edit_settings(
    media: &Path, expected: Option<&str>, settings: &str,
) -> Result<(), String> {
    let _lease = crate::metadata::files::SidecarLease::write()?;
    crate::t_utils::require_local_content(media).map_err(|e| e.to_string())?;
    let dest = destination(media, &mut ExportIndex::default())?;
    let before = match fs::symlink_metadata(&dest.target) {
        Ok(_) => Some(bounded_read(&dest.target)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    let seed = if before.is_none() {
        dest.seed.as_deref().map(bounded_read).transpose()?
    } else { None };
    let source = before.as_deref().or(seed.as_deref());
    let xml = match source {
        Some(bytes) => crate::metadata::embedded::decode_xmp_text(bytes)
            .ok_or("Invalid XMP encoding")?,
        None => format!("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{NS_RDF}\"></rdf:RDF></x:xmpmeta>"),
    };
    if edit_settings(&xml)?.as_deref() != expected {
        return Err("Edit versions changed externally. Reopen the editor and retry.".into());
    }
    let output = merge_with_capture(&xml, 0, 0, false, &[], None, "", 0,
        &[(EDIT_SETTINGS, settings)], false, None, None)?;
    if let (Some(path), Some(bytes)) = (dest.seed.as_deref(), seed.as_deref()) {
        if bounded_read(path)? != bytes {
            return Err("Shared sidecar changed externally. Retry.".into());
        }
    }
    write_packet(&dest.target, before.as_deref(), &encode_xmp_text(&output, source))?;
    sidecars_changed(std::slice::from_ref(&dest.target));
    Ok(())
}

#[derive(Default)]
struct FaceRegionXmlNode {
    uri: String,
    name: String,
    start: usize,
    open_end: usize,
    close: usize,
    end: usize,
    parent: Option<usize>,
    children: Vec<usize>,
    text: String,
    is_empty: bool,
    face_type_attr: bool,
    about: Option<String>,
}

fn scan_face_region_nodes(xml: &str) -> Result<Vec<FaceRegionXmlNode>, String> {
    let mut reader = NsReader::from_str(xml);
    let mut nodes: Vec<FaceRegionXmlNode> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|e| e.to_string())?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                let is_empty = matches!(event, Event::Empty(_));
                let (namespace, local) = reader.resolver().resolve_element(element.name());
                let uri = resolved_name(namespace)?;
                let mut node = FaceRegionXmlNode {
                    uri,
                    name: String::from_utf8_lossy(local.as_ref()).into_owned(),
                    start,
                    open_end: reader.buffer_position() as usize,
                    is_empty,
                    ..Default::default()
                };
                for attribute in element.attributes() {
                    let attribute = attribute.map_err(|e| e.to_string())?;
                    if attribute.key.as_ref() == b"xmlns"
                        || attribute.key.as_ref().starts_with(b"xmlns:")
                    {
                        continue;
                    }
                    let (namespace, local) = reader.resolver().resolve_attribute(attribute.key);
                    let attribute_uri = namespace_name(namespace)?;
                    let attribute_name = String::from_utf8_lossy(local.as_ref()).into_owned();
                    let value = attribute
                        .decode_and_unescape_value(reader.decoder())
                        .map_err(|e| e.to_string())?;
                    if attribute_uri == schema::NS_MWG_RS
                        && attribute_name == "Type"
                        && value.trim().eq_ignore_ascii_case("Face")
                    {
                        node.face_type_attr = true;
                    }
                    if attribute_uri == NS_RDF && attribute_name == "about" {
                        node.about = Some(value.into_owned());
                    }
                }
                let parent = stack.last().copied();
                let index = nodes.len();
                node.parent = parent;
                nodes.push(node);
                if let Some(parent) = parent {
                    nodes[parent].children.push(index);
                }
                if !is_empty {
                    stack.push(index);
                }
            }
            Event::End(_) => {
                let index = stack.pop().ok_or("Unexpected closing XMP tag")?;
                nodes[index].close = start;
                nodes[index].end = reader.buffer_position() as usize;
            }
            Event::Text(element) => {
                if let Some(&index) = stack.last() {
                    let text = element.decode().map_err(|e| e.to_string())?;
                    nodes[index].text.push_str(&text);
                }
            }
            Event::GeneralRef(element) => {
                if let Some(&index) = stack.last() {
                    nodes[index].text.push_str(&reference_text(&element)?);
                }
            }
            Event::CData(element) => {
                if let Some(&index) = stack.last() {
                    let text = element.decode().map_err(|e| e.to_string())?;
                    nodes[index].text.push_str(&text);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(nodes)
}

fn namespace_name(result: ResolveResult<'_>) -> Result<String, String> {
    match result {
        ResolveResult::Bound(namespace) => {
            Ok(String::from_utf8_lossy(namespace.as_ref()).into_owned())
        }
        ResolveResult::Unbound => Ok(String::new()),
        ResolveResult::Unknown(_) => Err("Unbound XML namespace".into()),
    }
}

fn find_region_node(
    nodes: &[FaceRegionXmlNode],
    root: usize,
    uri: &str,
    name: &str,
) -> Option<usize> {
    for &child in &nodes[root].children {
        if nodes[child].uri == uri && nodes[child].name == name {
            return Some(child);
        }
        if let Some(found) = find_region_node(nodes, child, uri, name) {
            return Some(found);
        }
    }
    None
}

fn region_subtree_is_face(nodes: &[FaceRegionXmlNode], index: usize) -> bool {
    if nodes[index].face_type_attr
        || (nodes[index].uri == schema::NS_MWG_RS
            && nodes[index].name == "Type"
            && nodes[index].text.trim().eq_ignore_ascii_case("Face"))
    {
        return true;
    }
    nodes[index]
        .children
        .iter()
        .any(|&child| region_subtree_is_face(nodes, child))
}

fn format_face_number(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let rendered = format!("{value:.6}");
    let trimmed = rendered.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" || trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

fn format_face_region_list_item(region: &XmpFaceRegion) -> String {
    format!(
        concat!(
            "<rdf:li rdf:parseType=\"Resource\" xmlns:rdf=\"{rdf}\" ",
            "xmlns:mwg-rs=\"{mwg}\" xmlns:stArea=\"{area}\">",
            "<mwg-rs:Name>{name}</mwg-rs:Name><mwg-rs:Type>Face</mwg-rs:Type>",
            "<mwg-rs:Area rdf:parseType=\"Resource\">",
            "<stArea:x>{x}</stArea:x><stArea:y>{y}</stArea:y>",
            "<stArea:w>{w}</stArea:w><stArea:h>{h}</stArea:h>",
            "<stArea:unit>normalized</stArea:unit></mwg-rs:Area></rdf:li>"
        ),
        rdf = NS_RDF,
        mwg = schema::NS_MWG_RS,
        area = schema::NS_ST_AREA,
        name = escape(&region.name),
        x = format_face_number(region.x),
        y = format_face_number(region.y),
        w = format_face_number(region.width),
        h = format_face_number(region.height),
    )
}

fn format_face_region_list(regions: &[XmpFaceRegion]) -> String {
    format!(
        "<mwg-rs:RegionList xmlns:mwg-rs=\"{}\" xmlns:rdf=\"{}\"><rdf:Bag>{}</rdf:Bag></mwg-rs:RegionList>",
        schema::NS_MWG_RS,
        NS_RDF,
        regions
            .iter()
            .map(format_face_region_list_item)
            .collect::<String>(),
    )
}

fn format_face_region_dimensions(dimensions: (f64, f64)) -> String {
    format!(
        concat!(
            "<mwg-rs:AppliedToDimensions rdf:parseType=\"Resource\" xmlns:rdf=\"{rdf}\" ",
            "xmlns:mwg-rs=\"{mwg}\" xmlns:stDim=\"{dim}\">",
            "<stDim:w>{w}</stDim:w><stDim:h>{h}</stDim:h>",
            "<stDim:unit>pixel</stDim:unit></mwg-rs:AppliedToDimensions>"
        ),
        rdf = NS_RDF,
        mwg = schema::NS_MWG_RS,
        dim = schema::NS_ST_DIM,
        w = format_face_number(dimensions.0),
        h = format_face_number(dimensions.1),
    )
}

fn format_face_regions_block(
    regions: &[XmpFaceRegion],
    dimensions: Option<(f64, f64)>,
) -> String {
    format!(
        concat!(
            "<mwg-rs:Regions rdf:parseType=\"Resource\" xmlns:rdf=\"{rdf}\" ",
            "xmlns:mwg-rs=\"{mwg}\" xmlns:stDim=\"{dim}\" xmlns:stArea=\"{area}\">",
            "{dimensions}{list}</mwg-rs:Regions>"
        ),
        rdf = NS_RDF,
        mwg = schema::NS_MWG_RS,
        dim = schema::NS_ST_DIM,
        area = schema::NS_ST_AREA,
        dimensions = dimensions
            .map(format_face_region_dimensions)
            .unwrap_or_default(),
        list = format_face_region_list(regions),
    )
}

fn primary_region_about(nodes: &[FaceRegionXmlNode], rdf_index: usize) -> String {
    nodes[rdf_index]
        .children
        .iter()
        .copied()
        .find(|&child| nodes[child].uri == NS_RDF && nodes[child].name == "Description")
        .and_then(|child| nodes[child].about.clone())
        .unwrap_or_default()
}

/// Replace named MWG-RS face regions while preserving every non-Face region
/// (Pet, Focus, BarCode, ...) byte-for-byte. Third-party fields stay intact.
fn merge_face_regions(
    xml: &str,
    regions: &[XmpFaceRegion],
    dimensions: Option<(f64, f64)>,
) -> Result<String, String> {
    let nodes = scan_face_region_nodes(xml)?;
    let regions_index = nodes
        .iter()
        .position(|node| node.uri == schema::NS_MWG_RS && node.name == "Regions");
    let mut patches: Vec<(usize, usize, String)> = Vec::new();

    if let Some(regions_index) = regions_index {
        let regions_node = &nodes[regions_index];
        let region_list_index = find_region_node(
            &nodes,
            regions_index,
            schema::NS_MWG_RS,
            "RegionList",
        );
        let bag_index = region_list_index.and_then(|region_list| {
            find_region_node(&nodes, region_list, NS_RDF, "Bag")
                .or_else(|| find_region_node(&nodes, region_list, NS_RDF, "Seq"))
        });
        let face_items: Vec<usize> = bag_index
            .map(|bag| {
                nodes[bag]
                    .children
                    .iter()
                    .copied()
                    .filter(|&child| {
                        nodes[child].uri == NS_RDF
                            && nodes[child].name == "li"
                            && region_subtree_is_face(&nodes, child)
                    })
                    .collect()
            })
            .unwrap_or_default();
        if regions.is_empty() && face_items.is_empty() {
            return Ok(xml.to_string());
        }
        if regions_node.is_empty {
            patches.push((
                regions_node.start,
                regions_node.end,
                format_face_regions_block(regions, dimensions),
            ));
        } else {
            if !regions.is_empty() {
                if let Some(dimensions) = dimensions {
                    if let Some(dimensions_index) = find_region_node(
                        &nodes,
                        regions_index,
                        schema::NS_MWG_RS,
                        "AppliedToDimensions",
                    ) {
                        patches.push((
                            nodes[dimensions_index].start,
                            nodes[dimensions_index].end,
                            format_face_region_dimensions(dimensions),
                        ));
                    } else {
                        patches.push((
                            regions_node.open_end,
                            regions_node.open_end,
                            format_face_region_dimensions(dimensions),
                        ));
                    }
                }
            }
            if let Some(region_list_index) = region_list_index {
                if let Some(bag_index) = bag_index {
                    if !regions.is_empty() {
                        if nodes[bag_index].is_empty {
                            patches.push((
                                nodes[bag_index].start,
                                nodes[bag_index].end,
                                format!(
                                    "<rdf:Bag xmlns:rdf=\"{}\">{}</rdf:Bag>",
                                    NS_RDF,
                                    regions
                                        .iter()
                                        .map(format_face_region_list_item)
                                        .collect::<String>()
                                ),
                            ));
                        } else {
                            patches.push((
                                nodes[bag_index].open_end,
                                nodes[bag_index].open_end,
                                regions
                                    .iter()
                                    .map(format_face_region_list_item)
                                    .collect::<String>(),
                            ));
                        }
                    }
                    for face_item in face_items {
                        patches.push((
                            nodes[face_item].start,
                            nodes[face_item].end,
                            String::new(),
                        ));
                    }
                } else if !regions.is_empty() {
                    patches.push((
                        nodes[region_list_index].start,
                        nodes[region_list_index].end,
                        format_face_region_list(regions),
                    ));
                }
            } else if !regions.is_empty() {
                patches.push((
                    regions_node.close,
                    regions_node.close,
                    format_face_region_list(regions),
                ));
            }
        }
    } else if !regions.is_empty() {
        let Some(rdf_index) = nodes
            .iter()
            .position(|node| node.uri == NS_RDF && node.name == "RDF")
        else {
            return Err("Expected one RDF metadata container".into());
        };
        let about = primary_region_about(&nodes, rdf_index);
        let description = format!(
            "<rdf:Description rdf:about=\"{}\" xmlns:rdf=\"{}\">{}</rdf:Description>",
            escape(&about),
            NS_RDF,
            format_face_regions_block(regions, dimensions),
        );
        if nodes[rdf_index].is_empty {
            patches.push((
                nodes[rdf_index].start,
                nodes[rdf_index].end,
                format!(
                    "<rdf:RDF xmlns:rdf=\"{}\">{}</rdf:RDF>",
                    NS_RDF, description
                ),
            ));
        } else {
            patches.push((
                nodes[rdf_index].close,
                nodes[rdf_index].close,
                description,
            ));
        }
    }

    if patches.is_empty() {
        return Ok(xml.to_string());
    }
    patches.sort_by_key(|patch| (patch.0, patch.1));
    let mut output = String::new();
    let mut cursor = 0usize;
    for (start, end, replacement) in patches {
        if start < cursor {
            return Err("Overlapping XMP face region mutations".into());
        }
        output.push_str(&xml[cursor..start]);
        output.push_str(&replacement);
        cursor = end;
    }
    output.push_str(&xml[cursor..]);
    parse_xmp_str(&output)?;
    Ok(output)
}

fn named_face_regions_for_write(
    conn: &Connection,
    file_id: i64,
) -> Result<(Vec<XmpFaceRegion>, Option<(f64, f64)>), String> {
    if !table_has_columns(
        conn,
        "faces",
        &["file_id", "bbox", "person_id", "is_ignored"],
    )? || !table_has_columns(conn, "persons", &["name", "is_named"])?
    {
        return Ok((Vec::new(), None));
    }
    let mut rows = Vec::new();
    {
        let mut statement = conn
            .prepare(
                "SELECT f.bbox, p.name FROM faces f
                 JOIN persons p ON p.id = f.person_id
                 WHERE f.file_id = ?1 AND f.is_ignored = 0 AND p.is_named = 1
                   AND p.name IS NOT NULL AND TRIM(p.name) <> ''
                 ORDER BY f.id",
            )
            .map_err(|e| e.to_string())?;
        let mapped = statement
            .query_map([file_id], |row| {
                Ok((row.get::<_, Option<String>>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for row in mapped {
            rows.push(row.map_err(|e| e.to_string())?);
        }
    }
    let dimensions = face_file_dimensions(conn, file_id)?;
    if rows.is_empty() {
        return Ok((Vec::new(), dimensions));
    }
    let Some((image_width, image_height)) = dimensions else {
        return Err("Cannot determine image dimensions for face regions".into());
    };
    let mut regions = Vec::new();
    for (bbox, name) in rows {
        let Some((x, y, width, height)) = bbox.as_deref().and_then(parse_bbox_json) else {
            continue;
        };
        let (center_x, center_y, normalized_width, normalized_height) =
            pixels_to_mwg_area(x, y, width, height, image_width, image_height);
        let (Some(center_x), Some(center_y), Some(normalized_width), Some(normalized_height)) = (
            rounded_face_value(center_x),
            rounded_face_value(center_y),
            rounded_face_value(normalized_width),
            rounded_face_value(normalized_height),
        ) else {
            continue;
        };
        regions.push(XmpFaceRegion {
            name,
            x: center_x,
            y: center_y,
            width: normalized_width,
            height: normalized_height,
            applied_width: Some(image_width),
            applied_height: Some(image_height),
        });
    }
    Ok((regions, Some((image_width, image_height))))
}

fn person_group_keyword_paths(
    conn: &Connection,
    file_id: i64,
) -> Result<Vec<String>, String> {
    if !table_has_columns(conn, "person_groups", &["name", "sort_order"])?
        || !table_has_columns(
            conn,
            "person_group_members",
            &["group_id", "person_id"],
        )?
    {
        return Ok(Vec::new());
    }
    let mut statement = conn
        .prepare(
            "SELECT DISTINCT g.name, p.name, g.sort_order, g.id, p.id
             FROM faces f
             JOIN persons p ON p.id = f.person_id
             JOIN person_group_members pgm ON pgm.person_id = p.id
             JOIN person_groups g ON g.id = pgm.group_id
             WHERE f.file_id = ?1 AND f.is_ignored = 0
               AND p.is_named = 1 AND p.name IS NOT NULL AND TRIM(p.name) <> ''
             ORDER BY g.sort_order, g.id, p.name COLLATE NOCASE, p.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([file_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?;
    let mut paths = Vec::new();
    for row in rows {
        let (group, person) = row.map_err(|e| e.to_string())?;
        let (group, person) = (group.trim(), person.trim());
        if group.is_empty() || person.is_empty() || group.contains('|') || person.contains('|') {
            continue;
        }
        let path = format!("People|{group}|{person}");
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    Ok(paths)
}

fn write_one(conn: &Connection, file_id: i64, cache: &mut ExportIndex, automatic: Option<(i64, i32)>) -> Result<(), String> {
    // Capture the queued revision and catalog values in the same snapshot.
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let queued = tx.query_row("SELECT revision, mask FROM axmp_write_queue WHERE file_id=?1", [file_id],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i32>(1)?))).optional().map_err(|e| e.to_string())?;
    if automatic.is_some() && automatic != queued { return Ok(()); }
    let (folder, name, rating, culling, description, favorite): (String, String, i32, i32, String, bool) = tx
        .query_row("SELECT f.path,a.name,COALESCE(a.rating,0),COALESCE(a.culling_flag,0),COALESCE(a.comments,''),COALESCE(a.is_favorite,0) FROM afiles a JOIN afolders f ON f.id=a.folder_id WHERE a.id=?1",
            [file_id], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))
        .map_err(|e|e.to_string())?;
    let (base_values, dirty) = tx.query_row(
        "SELECT a.e_title,a.e_headline,a.e_artist,a.e_copyright,COALESCE(x.dirty,0)
         FROM afiles a LEFT JOIN axmp_imports x ON x.file_id=a.id WHERE a.id=?1",
        [file_id], |row| Ok(([row.get::<_, Option<String>>(0)?, row.get(1)?, row.get(2)?, row.get(3)?], row.get::<_, i32>(4)?)),
    ).map_err(|e| e.to_string())?;
    let has_location_cols = table_has_columns(&tx, "afiles", &schema::IPTC_LOCATION_COLUMNS)?;
    let location_values: [Option<String>; 5] = if has_location_cols {
        tx.query_row(
            "SELECT e_sublocation,e_city,e_state,e_country,e_country_code FROM afiles WHERE id=?1",
            [file_id],
            |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?]),
        ).map_err(|e| e.to_string())?
    } else {
        Default::default()
    };
    let values = [
        base_values[0].clone(),
        base_values[1].clone(),
        base_values[2].clone(),
        base_values[3].clone(),
        location_values[0].clone(),
        location_values[1].clone(),
        location_values[2].clone(),
        location_values[3].clone(),
        location_values[4].clone(),
    ];
    let has_date_cols = table_has_columns(&tx, "afiles", &["e_date_time", "taken_date"])?;
    let has_gps_cols = table_has_columns(&tx, "afiles", &["gps_latitude", "gps_longitude", "gps_altitude"])?;
    let (e_date_time, taken_date): (Option<String>, Option<i64>) = if has_date_cols {
        tx.query_row("SELECT e_date_time,taken_date FROM afiles WHERE id=?1", [file_id],
            |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?
    } else {
        (None, None)
    };
    let (gps_latitude, gps_longitude, gps_altitude): (Option<f64>, Option<f64>, Option<f64>) = if has_gps_cols {
        tx.query_row("SELECT gps_latitude,gps_longitude,gps_altitude FROM afiles WHERE id=?1", [file_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| e.to_string())?
    } else {
        (None, None, None)
    };
    let (tags, mut paths) = crate::t_tags::keywords_for_file(&tx,file_id)?;
    tx.commit().map_err(|e| e.to_string())?;
    let mut components = Path::new(&name).components();
    if !matches!(components.next(), Some(std::path::Component::Normal(_)))
        || components.next().is_some()
    {
        return Err("Invalid catalog filename".into());
    }
    let media_path = Path::new(&folder).join(&name);
    let media = media_path.as_path();
    let meta = fs::metadata(media).map_err(|e| e.to_string())?;
    if !meta.is_file() || crate::t_utils::is_cloud_only(&meta) {
        return Err("Original media is unavailable locally".into());
    }
    let export_dest = destination(media, cache)?;
    let dest = export_dest.target;
    let before = match fs::symlink_metadata(&dest) {
        Ok(_) => Some(bounded_read(&dest)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    let seed_bytes = match (before.is_none(), export_dest.seed.as_deref()) {
        (true, Some(seed_path)) => match fs::symlink_metadata(seed_path) {
            Ok(_) => Some(bounded_read(seed_path)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        },
        _ => None,
    };
    let source_bytes = before.as_deref().or(seed_bytes.as_deref());
    let xml = match source_bytes {
        Some(b) => crate::metadata::embedded::decode_xmp_text(b)
            .ok_or("Invalid or oversized XMP text encoding")?,
        None => format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{NS_RDF}\"></rdf:RDF></x:xmpmeta>"
        ),
    };
    let mut mask = if before.is_none() {
        schema::EDITABLE_XMP_TEXT.iter().fold(ALL, |mask, (_, _, bit)| mask | bit)
    } else { automatic.map_or(ALL, |(_, mask)| mask) };
    // Persistent capture dirty bits protect local edits against non-destructive imports,
    // so automatic writeback on an existing sidecar must follow only the queued write mask.
    let include_dirty_capture = before.is_none() || automatic.is_none();
    let capture_requested = |mask: i32, bit: i32| {
        mask & bit != 0
            || (include_dirty_capture
                && (dirty & bit != 0 || queued.is_some_and(|(_, m)| m & bit != 0)))
    };
    if has_date_cols && capture_requested(mask, schema::CAPTURE_DATE_BIT) {
        mask |= schema::CAPTURE_DATE_BIT;
    } else {
        mask &= !schema::CAPTURE_DATE_BIT;
    }
    if has_gps_cols && capture_requested(mask, schema::GPS_BIT) {
        mask |= schema::GPS_BIT;
    } else {
        mask &= !schema::GPS_BIT;
    }
    // Rating and culling share the legacy rejected-rating representation.
    let mask = if mask & 3 != 0 { mask | 3 } else { mask };
    if mask & CatalogField::Tags.mask() != 0 && is_person_group_xmp_mapping_enabled() {
        for path in person_group_keyword_paths(conn, file_id)? {
            if !paths.iter().any(|existing| existing == &path) {
                paths.push(path);
            }
        }
    }
    let capture_date = e_date_time.as_deref().filter(|s| !s.trim().is_empty()).and(taken_date);
    let capture_gps = gps_latitude.zip(gps_longitude).map(|(lat, lon)| (lat, lon, gps_altitude));
    let mut text: Vec<_> = schema::EDITABLE_XMP_TEXT.iter().zip(&values)
        .filter(|((_, _, bit), _)| before.is_none() || automatic.map_or(dirty & bit != 0, |(_, mask)| mask & bit != 0))
        .filter_map(|((_, key, _), value)| {
            let property = schema::DETAIL_FIELDS.iter().find(|field| field.key == *key)?.xmp?;
            Some((property, value.as_deref()?))
        }).collect();
    if seed_bytes.is_some() {
        if let Some(settings) = edit_settings(&xml)? {
            if !crate::t_image_edits::belongs_to_source(&settings, media)? {
                text.push((EDIT_SETTINGS, ""));
            }
        }
    }
    // Preserve an explicit local unflag on a newly created sidecar so it overrides
    // any embedded XMP pick/reject flag on subsequent imports.
    let explicit_unflagged = before.is_none()
        && (dirty & CatalogField::Culling.mask() != 0
            || automatic.is_some_and(|(_, queued_mask)| queued_mask & CatalogField::Culling.mask() != 0));
    let face_regions_for_write = if mask & schema::FACE_REGION_BIT != 0 {
        Some(named_face_regions_for_write(conn, file_id)?)
    } else {
        None
    };
    let mut output = merge_with_capture(
        &xml,
        rating,
        culling,
        favorite,
        &tags,
        Some(&paths),
        &description,
        mask,
        &text,
        explicit_unflagged,
        capture_date,
        capture_gps,
    )?;
    if let Some((regions, dimensions)) = face_regions_for_write {
        output = merge_face_regions(&output, &regions, dimensions)?;
    }
    if automatic.is_some() {
        let external_path = if before.is_some() {
            dest.as_path()
        } else {
            export_dest.seed.as_deref().unwrap_or(dest.as_path())
        };
        writeback::check_external(conn, file_id, external_path, source_bytes, mask, &output)?;
    }
    write_packet(&dest, before.as_deref(), &encode_xmp_text(&output, source_bytes))?;
    sidecars_changed(std::slice::from_ref(&dest));
    // File operations are excluded by the writer's sidecar lease. Acknowledge
    // our publication without discarding the directory index for this batch.
    cache.1 = SIDECAR_REVISION.load(Ordering::Acquire);
    cache.published(&dest);
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    writeback::record_saved(&tx, file_id, &dest, &output, queued.map(|(revision, _)| revision))?;
    for ((column, _, bit), value) in schema::EDITABLE_XMP_TEXT.iter().zip(&values) {
        if dirty & bit == 0 || value.is_none() || (automatic.is_some() && mask & bit == 0) {
            continue;
        }
        // Keep IPTC location local-edit protection bits (2048..32768) persistent so
        // refreshing with XMP import disabled never overwrites local edits/clears back
        // to embedded file values, while unedited fields still refresh from the file.
        if schema::IPTC_LOCATION_COLUMNS.contains(column) {
            continue;
        }
        // A newer edit remains pending if it differs from the published snapshot.
        tx.execute(
            &format!("UPDATE axmp_imports SET dirty=dirty & ~?2 WHERE file_id=?1
                AND EXISTS(SELECT 1 FROM afiles WHERE id=?1 AND {column} IS ?3)"),
            rusqlite::params![file_id, bit, value],
        ).map_err(|e| e.to_string())?;
    }
    // Saving capture date or GPS must not clear their local-edit protection
    // bits (512 / 1024), so subsequent Refresh File Info / Rescan will not
    // overwrite catalog edits back to embedded EXIF when XMP import is off or
    // the sidecar omits cleared fields.
    tx.commit().map_err(|e| e.to_string())
}

fn write_packet(dest: &Path, before: Option<&[u8]>, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > MAX_XMP_BYTES { return Err("XMP exceeds 16 MiB".into()); }
    let temp = dest.with_file_name(format!(
        ".lap-xmp-{}-{}.tmp",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)
        .map_err(|e| e.to_string())?;
    let result: Result<(), String> = (|| {
        file.write_all(bytes)
            .map_err(|e| e.to_string())?;
        if before.is_some() {
            let perms = fs::metadata(dest)
                .map_err(|e| e.to_string())?
                .permissions();
            if let Err(err) = file.set_permissions(perms) {
                #[cfg(target_os = "macos")]
                let unsupported = err.kind() == std::io::ErrorKind::Unsupported
                    || matches!(err.raw_os_error(), Some(libc::ENOTSUP) | Some(libc::EOPNOTSUPP));
                #[cfg(all(unix, not(target_os = "macos")))]
                let unsupported = err.kind() == std::io::ErrorKind::Unsupported
                    || matches!(err.raw_os_error(), Some(libc::EOPNOTSUPP));
                #[cfg(not(unix))]
                let unsupported = err.kind() == std::io::ErrorKind::Unsupported;
                if !unsupported {
                    return Err(err.to_string());
                }
            }
        }
        file.sync_all().or_else(|err| {
            #[cfg(target_os = "macos")]
            if matches!(err.raw_os_error(), Some(libc::ENOTSUP) | Some(libc::EOPNOTSUPP)) {
                use std::os::fd::AsRawFd;

                // SMB and NFS may support fsync but not F_FULLFSYNC.
                loop {
                    if unsafe { libc::fsync(file.as_raw_fd()) } == 0 {
                        return Ok(());
                    }
                    let err = std::io::Error::last_os_error();
                    if err.kind() != std::io::ErrorKind::Interrupted {
                        return Err(err);
                    }
                }
            }
            Err(err)
        }).map_err(|e| e.to_string())?;
        drop(file);
        publish(&temp, dest, before)?;
        Ok(())
    })();
    let _ = fs::remove_file(&temp);
    result
}

/// Optimistic external-change check immediately before publishing the complete packet.
fn publish(temp: &Path, dest: &Path, before: Option<&[u8]>) -> Result<(), String> {
    if let Some(original) = before {
        if bounded_read(dest)? != original {
            return Err(
                "Sidecar changed externally during export; retry after reviewing it".into(),
            );
        }
        fs::rename(temp, dest).map_err(|e| e.to_string())?;
    } else {
        crate::t_batch_rename::rename_exclusive(temp, dest)?;
    }
    Ok(())
}

fn failure(conn: &Connection, file_id: i64, error: String) -> Failure {
    let name: String = conn
        .query_row("SELECT name FROM afiles WHERE id=?1", [file_id], |r| {
            r.get(0)
        })
        .unwrap_or_else(|_| format!("File #{file_id}"));
    Failure {
        file_id,
        error: format!("{name}: {error}"),
    }
}

pub fn save_batch(conn: &Connection, ids: &[i64]) -> BatchResult {
    let mut result = BatchResult::default();
    let Ok(_guard) = WRITE_LOCK.lock() else {
        result.failures.push(Failure {
            file_id: 0,
            error: "XMP writer unavailable".into(),
        });
        return result;
    };
    let Ok(_activity) = super::files::SidecarLease::write() else {
        result.failures.push(Failure { file_id: 0, error: "XMP writer unavailable".into() });
        return result;
    };
    let mut cache = ExportIndex::default();
    for &id in ids {
        match write_one(conn, id, &mut cache, None) {
            Ok(()) => result.saved_ids.push(id),
            Err(error) => result.failures.push(failure(conn, id, error)),
        }
    }
    result
}

#[cfg(test)]
mod import_tests {
    use super::*;
    #[derive(Debug, Default, Serialize)]
    #[serde(rename_all = "camelCase")]
    struct XmpBatchResult {
        pub imported_ids: Vec<i64>,
        pub skipped_ids: Vec<i64>,
        pub failures: Vec<XmpImportFailure>,
    }
    #[derive(Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    struct XmpImportFailure {
        pub file_id: i64,
        pub path: String,
        pub error: String,
    }
    fn import_batch(files: &[(i64, String)], conn: &Connection) -> XmpBatchResult {
        static GENERATION: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-1);
        let _scan = sidecar_scan(GENERATION.fetch_sub(1, Ordering::Relaxed));
        let mut result = XmpBatchResult::default();
        for (id, path) in files {
            match import_xmp_for_file_with_conn(*id, path, conn, XmpImportMode::ManualOverwrite) {
                Ok(true) => result.imported_ids.push(*id),
                Ok(false) => result.skipped_ids.push(*id),
                Err(error) => result.failures.push(XmpImportFailure {
                    file_id: *id,
                    path: path.clone(),
                    error,
                }),
            }
        }
        result
    }

    use std::time::{SystemTime, UNIX_EPOCH};

    fn create_temp_test_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lap_xmp_test_{}_{}", label, nanos));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn setup_in_memory_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        setup_import_db(&conn);
        conn
    }

    fn setup_import_db(conn: &Connection) {
        conn.execute_batch(
            "CREATE TABLE afiles (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                e_title TEXT, e_headline TEXT, e_artist TEXT, e_copyright TEXT, e_software TEXT,
                rating INTEGER NOT NULL DEFAULT 0,
                culling_flag INTEGER NOT NULL DEFAULT 0,
                is_favorite INTEGER DEFAULT 0,
                comments TEXT,
                has_tags INTEGER DEFAULT 0
            );
            CREATE TABLE atags (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                source TEXT,
                parent_id INTEGER REFERENCES atags(id) ON DELETE CASCADE
            );
            CREATE TABLE afile_tags (
                file_id INTEGER NOT NULL,
                tag_id INTEGER NOT NULL,
                UNIQUE(file_id, tag_id),
                FOREIGN KEY(tag_id) REFERENCES atags(id) ON DELETE CASCADE
            );",
        )
        .unwrap();
        initialize(conn).unwrap();
    }

    #[test]
    fn catalog_tag_delete_and_rename_control_automatic_xmp_import() {
        use crate::t_sqlite::{ATag, TEST_DB_PATH, open_conn};

        struct TestLibrary(PathBuf);
        impl Drop for TestLibrary {
            fn drop(&mut self) {
                TEST_DB_PATH.with(|path| path.replace(None));
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let library = TestLibrary(create_temp_test_dir("tag_delete_rename"));
        TEST_DB_PATH.with(|path| path.replace(Some(library.0.join("test.db").to_str().unwrap().into())));
        let conn = open_conn().unwrap();
        setup_import_db(&conn);
        conn.execute("INSERT INTO afiles(id,name) VALUES(1,'before.jpg'),(2,'after.jpg')", []).unwrap();

        let deleted = ATag::add("Places", None).unwrap();
        assert_eq!(ATag::delete(deleted.id).unwrap(), 1);
        let sidecar = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/">
                <dc:subject><rdf:Bag><rdf:li>Places</rdf:li></rdf:Bag></dc:subject>
            </rdf:Description></rdf:RDF>"#;
        let scan = |id, name: &str| {
            let path = library.0.join(name);
            fs::write(path.with_extension("xmp"), sidecar).unwrap();
            assert!(import_xmp_for_file_with_conn(
                id, path.to_str().unwrap(), &conn, XmpImportMode::RescanNonDestructive,
            ).unwrap());
        };
        scan(1, "before.jpg");
        assert!(ATag::get_tags_for_file(1).unwrap().is_empty());
        assert_eq!(crate::t_tags::find(&conn, "Places", None).unwrap(), None);

        let replacement = ATag::add("Other", None).unwrap();
        assert_eq!(ATag::rename(replacement.id, "Places").unwrap(), 1);
        scan(2, "after.jpg");
        let tags = ATag::get_tags_for_file(2).unwrap();
        assert_eq!(tags.iter().map(|tag| tag.id).collect::<Vec<_>>(), [replacement.id]);
    }

    #[test]
    fn embedded_import_sidecar_priority_and_local_clear() {
        let conn = setup_in_memory_db();
        file(&conn);
        let dir = create_temp_test_dir("embedded");
        let image = dir.join("photo.jpg");
        fs::write(&image, crate::metadata::embedded::tests::jpeg_with_xmp()).unwrap();
        let path = image.to_str().unwrap();
        import_xmp_for_file_with_conn(1, path, &conn, XmpImportMode::InitialScan).unwrap();
        let rating = || {
            conn.query_row("SELECT rating FROM afiles WHERE id=1", [], |r| {
                r.get::<_, i32>(0)
            })
            .unwrap()
        };
        assert_eq!(rating(), 4);
        let tags: i64 = conn
            .query_row("SELECT COUNT(*) FROM afile_tags WHERE file_id=1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(tags, 2);
        fs::write(dir.join("photo.jpg.xmp"), format!(r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" xmlns:rdf="{NS_RDF}" xmlns:xmp="{NS_XMP}"><rdf:RDF><rdf:Description xmp:Rating="5"/></rdf:RDF></x:xmpmeta>"#)).unwrap();
        import_xmp_for_file_with_conn(1, path, &conn, XmpImportMode::InitialScan).unwrap();
        assert_eq!(rating(), 5);
        // Local clears remain protected when a sidecar appears later.
        conn.execute("UPDATE afiles SET rating=0 WHERE id=1", [])
            .unwrap();
        fs::write(dir.join("photo.jpg.xmp"), format!(r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" xmlns:rdf="{NS_RDF}" xmlns:xmp="{NS_XMP}"><rdf:RDF><rdf:Description xmp:Rating="5"/></rdf:RDF></x:xmpmeta>"#)).unwrap();
        import_xmp_for_file_with_conn(1, path, &conn, XmpImportMode::RescanNonDestructive).unwrap();
        assert_eq!(rating(), 0);
        // Manual import is explicitly sidecar-only and may overwrite a clear.
        import_xmp_for_file_with_conn(1, path, &conn, XmpImportMode::ManualOverwrite).unwrap();
        assert_eq!(rating(), 5);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn test_sidecar_naming_conventions() {
        let dir = create_temp_test_dir("naming");
        let raw_path = dir.join("DSC0042.RAF");
        fs::write(&raw_path, b"dummy raw").unwrap();

        // 1. No sidecar initially
        assert_eq!(find_xmp_sidecar(&raw_path), None);

        // 2. <stem>.xmp convention (Lightroom / Camera Raw)
        let stem_xmp = dir.join("DSC0042.xmp");
        fs::write(&stem_xmp, b"<x:xmpmeta/>").unwrap();
        assert_eq!(find_xmp_sidecar(&raw_path), Some(stem_xmp.clone()));

        // 3. <filename>.<ext>.xmp convention (darktable) takes priority when both exist
        let ext_xmp = dir.join("DSC0042.RAF.xmp");
        fs::write(&ext_xmp, b"<x:xmpmeta/>").unwrap();
        assert_eq!(find_xmp_sidecar(&raw_path), Some(ext_xmp.clone()));

        // 4. Uppercase .XMP extension
        fs::remove_file(&stem_xmp).unwrap();
        fs::remove_file(&ext_xmp).unwrap();
        let upper_xmp = dir.join("DSC0042.XMP");
        fs::write(&upper_xmp, b"<x:xmpmeta/>").unwrap();
        assert!(find_xmp_sidecar(&raw_path).is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_hierarchical_tags_and_internal_filtering() {
        let xmp = r#"<?xml version="1.0" encoding="UTF-8"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="XMP Core 4.4.0-Exiv2">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
    xmp:Rating="4">
   <dc:subject>
    <rdf:Bag>
     <rdf:li>People</rdf:li>
     <rdf:li>Portrait &amp; Studio</rdf:li>
    </rdf:Bag>
   </dc:subject>
   <lr:hierarchicalSubject>
    <rdf:Bag>
     <rdf:li>People</rdf:li>
     <rdf:li>People|Edith</rdf:li>
     <rdf:li>darktable|format|raf</rdf:li>
     <rdf:li>darktable|exported</rdf:li>
    </rdf:Bag>
   </lr:hierarchicalSubject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

        let meta = parse_xmp_str(xmp).unwrap();
        assert_eq!(meta.rating, Some(4));
        assert_eq!(meta.culling_flag, None);
        assert_eq!(
            meta.tags,
            Some(vec![
                "People".to_string(),
                "Portrait & Studio".to_string(),
                "People|Edith".to_string(),
            ])
        );
    }

    #[test]
    fn test_missing_vs_explicitly_empty_values() {
        // Case A: All metadata properties omitted from XMP
        let missing_xmp = r#"<?xml version="1.0" encoding="UTF-8"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/">
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

        let missing_meta = parse_xmp_str(missing_xmp).unwrap();
        assert_eq!(missing_meta.rating, None);
        assert_eq!(missing_meta.culling_flag, None);
        assert_eq!(missing_meta.tags, None);
        assert_eq!(missing_meta.description, None);

        // Case B: Properties explicitly present but empty / zeroed
        let empty_xmp = r#"<?xml version="1.0" encoding="UTF-8"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:xmpDM="http://ns.adobe.com/xmp/1.0/DynamicMedia/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmp:Rating="0"
    xmpDM:pick="0">
   <dc:subject>
    <rdf:Bag/>
   </dc:subject>
   <dc:description>
    <rdf:Alt>
     <rdf:li xml:lang="x-default"></rdf:li>
    </rdf:Alt>
   </dc:description>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

        let empty_meta = parse_xmp_str(empty_xmp).unwrap();
        assert_eq!(empty_meta.rating, Some(0));
        assert_eq!(empty_meta.culling_flag, Some(0));
        assert_eq!(empty_meta.tags, Some(vec![]));
        assert_eq!(empty_meta.description, Some(String::new()));
    }

    #[test]
    fn test_namespace_prefix_resolution_and_culling_flags() {
        // Custom prefixes bound to canonical Adobe/Darktable URIs
        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:adobeXmp="http://ns.adobe.com/xap/1.0/"
    xmlns:dt="http://darktable.sf.net/"
    xmlns:dcore="http://purl.org/dc/elements/1.1/"
    adobeXmp:Rating="3">
   <dt:rejected>1</dt:rejected>
   <dcore:description>
    <rdf:Alt>
     <rdf:li xml:lang="fr">Version française</rdf:li>
     <rdf:li xml:lang="x-default">Default English caption</rdf:li>
    </rdf:Alt>
   </dcore:description>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

        let meta = parse_xmp_str(xmp).unwrap();
        assert_eq!(meta.rating, Some(3));
        assert_eq!(meta.culling_flag, Some(2)); // Rejected via dt:rejected
        assert_eq!(meta.description.as_deref(), Some("Default English caption"));
    }

    #[test]
    fn digikam_pending_rescan_preserves_local_culling() {
        let conn = setup_in_memory_db();
        conn.execute("INSERT INTO afiles(id,name) VALUES(1,'photo.jpg')", []).unwrap();
        let parse = |value| parse_xmp_str(&format!(
            "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:k=\"{}\" k:PickLabel=\"{value}\"/></rdf:RDF>",
            schema::NS_DIGIKAM,
        )).unwrap();
        apply_xmp_metadata_to_db(1, &parse(3), &conn, XmpImportMode::InitialScan).unwrap();
        conn.execute("UPDATE afiles SET culling_flag=2 WHERE id=1", []).unwrap();
        let pending = parse(2);
        assert_eq!(pending.culling_flag, Some(0));
        apply_xmp_metadata_to_db(1, &pending, &conn, XmpImportMode::RescanNonDestructive).unwrap();
        assert_eq!(conn.query_row("SELECT culling_flag FROM afiles WHERE id=1", [], |r| r.get::<_, i32>(0)).unwrap(), 2);
    }

    #[test]
    fn test_rescan_preserves_local_edits_in_lap() {
        let conn = setup_in_memory_db();
        conn.execute(
            "INSERT INTO afiles (id, name, rating, culling_flag, comments, has_tags) VALUES (1, 'DSC0001.RAF', 0, 0, NULL, 0)",
            [],
        )
        .unwrap();

        // 1. Initial scan imports metadata from XMP
        let initial_xmp = XmpMetadata {
            hierarchical_tags: None,
            favorite: None,
            rating: Some(2),
            culling_flag: Some(1), // Pick
            tags: Some(vec!["Landscape".to_string()]),
            description: Some("Initial XMP caption".to_string()),
        };
        apply_xmp_metadata_to_db(1, &initial_xmp, &conn, XmpImportMode::InitialScan).unwrap();

        let (rating, flag, comments): (i32, i32, Option<String>) = conn
            .query_row(
                "SELECT rating, culling_flag, comments FROM afiles WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(rating, 2);
        assert_eq!(flag, 1);
        assert_eq!(comments.as_deref(), Some("Initial XMP caption"));

        // 2. User edits metadata locally in Lap (changes rating to 5, flag to Reject (2), comment to "Local Lap edit", and adds "Favorite" tag)
        conn.execute(
            "UPDATE afiles SET rating = 5, culling_flag = 2, comments = 'Local Lap edit' WHERE id = 1",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO atags (id, name) VALUES (10, 'Favorite')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO afile_tags (file_id, tag_id) VALUES (1, 10)",
            [],
        )
        .unwrap();

        // 3. Background rescan runs on an updated sidecar (e.g. darktable saved exposure history with old Rating=2, Flag=1, and added "Mountains" tag)
        let rescan_xmp = XmpMetadata {
            hierarchical_tags: None,
            favorite: None,
            rating: Some(2),
            culling_flag: Some(1),
            tags: Some(vec!["Landscape".to_string(), "Mountains".to_string()]),
            description: Some("Initial XMP caption".to_string()),
        };
        apply_xmp_metadata_to_db(1, &rescan_xmp, &conn, XmpImportMode::RescanNonDestructive)
            .unwrap();

        // Verify local edits in Lap were NOT overwritten by the rescan
        let (rating_after, flag_after, comments_after): (i32, i32, Option<String>) = conn
            .query_row(
                "SELECT rating, culling_flag, comments FROM afiles WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(rating_after, 5);
        assert_eq!(flag_after, 2);
        assert_eq!(comments_after.as_deref(), Some("Local Lap edit"));

        // Local edits to the tag set prevent automatic additions, including restoring deleted tags.
        let mut stmt = conn
            .prepare(
                "SELECT t.name FROM atags t JOIN afile_tags ft ON t.id = ft.tag_id WHERE ft.file_id = 1 ORDER BY t.name",
            )
            .unwrap();
        let tag_names: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(
            tag_names,
            vec!["Favorite".to_string(), "Landscape".to_string(),]
        );

        // 5. Explicit manual "Import from XMP" overwrites present values from sidecar
        apply_xmp_metadata_to_db(1, &rescan_xmp, &conn, XmpImportMode::ManualOverwrite).unwrap();
        let (manual_rating, manual_flag, manual_comments): (i32, i32, Option<String>) = conn
            .query_row(
                "SELECT rating, culling_flag, comments FROM afiles WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(manual_rating, 2);
        assert_eq!(manual_flag, 1);
        assert_eq!(manual_comments.as_deref(), Some("Local Lap edit"));
    }
    fn xml(body: &str) -> String {
        format!(
            r#"<rdf:RDF xmlns:rdf="{NS_RDF}"><rdf:Description xmlns:xmp="{NS_XMP}" xmlns:dc="{NS_DC}">{body}</rdf:Description></rdf:RDF>"#
        )
    }
    #[test]
    fn parses_xml_text_and_ignores_comments() {
        let meta = parse_xmp_str(&xml(r#"<!-- xmp:Rating="5" --><xmp:Rating>2</xmp:Rating><dc:description><![CDATA[A < B]]> &amp; caf&#233;</dc:description>"#)).unwrap();
        assert_eq!(meta.rating, Some(2));
        assert_eq!(meta.description.as_deref(), Some("A < B & café"));
        let meta = parse_xmp_str(&format!(
            r#"<rdf:Description xmlns:rdf="{NS_RDF}" xmlns:xmp="{NS_XMP}" xmp:Rating = "5"/>"#
        ))
        .unwrap();
        assert_eq!(meta.rating, Some(5));
    }
    #[test]
    fn namespaces_are_scoped_and_language_is_exact() {
        let meta = parse_xmp_str(&xml(r#"<dc:description><rdf:Alt><rdf:li note="x-default" xml:lang="fr">French</rdf:li><rdf:li xml:lang="x-default">Default</rdf:li></rdf:Alt></dc:description><other xmlns:xmp="urn:other" xmp:Rating="5"/><xmp:Rating>3</xmp:Rating>"#)).unwrap();
        assert_eq!(meta.rating, Some(3));
        assert_eq!(meta.description.as_deref(), Some("Default"));
    }
    #[test]
    fn malformed_xml_is_an_error() {
        for input in [
            "",
            "<root>",
            "<root><a></root>",
            "<a/><b/>",
            "<root>&unknown;</root>",
        ] {
            assert!(parse_xmp_str(input).is_err(), "{input}");
        }
    }
    fn file(conn: &Connection) {
        conn.execute("INSERT INTO afiles(id,name) VALUES(1,'photo')", [])
            .unwrap();
    }
    #[test]
    fn rescan_protects_clears_and_removed_tags() {
        let conn = setup_in_memory_db();
        file(&conn);
        let meta = XmpMetadata {
            hierarchical_tags: None,
            favorite: None,
            rating: Some(4),
            culling_flag: Some(1),
            description: Some("caption".into()),
            tags: Some(vec!["tag".into()]),
        };
        apply_xmp_metadata_to_db(1, &meta, &conn, XmpImportMode::InitialScan).unwrap();
        conn.execute(
            "UPDATE afiles SET rating=0,culling_flag=0,comments=NULL WHERE id=1",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM afile_tags WHERE file_id=1", [])
            .unwrap();
        apply_xmp_metadata_to_db(1, &meta, &conn, XmpImportMode::RescanNonDestructive).unwrap();
        let state: (i32, i32, Option<String>) = conn
            .query_row(
                "SELECT rating,culling_flag,comments FROM afiles WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(state, (0, 0, None));
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM afile_tags", [], |r| r
                .get::<_, i32>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn manual_tags_replace_missing_preserves_and_empty_clears() {
        let conn = setup_in_memory_db();
        file(&conn);
        for name in ["old", "new"] {
            apply_xmp_metadata_to_db(
                1,
                &XmpMetadata {
                    tags: Some(vec![name.into()]),
                    ..Default::default()
                },
                &conn,
                XmpImportMode::ManualOverwrite,
            )
            .unwrap();
        }
        apply_xmp_metadata_to_db(
            1,
            &XmpMetadata::default(),
            &conn,
            XmpImportMode::ManualOverwrite,
        )
        .unwrap();
        let tags: String = conn
            .query_row(
                "SELECT group_concat(name) FROM atags JOIN afile_tags ON tag_id=atags.id",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tags, "new");
        apply_xmp_metadata_to_db(
            1,
            &XmpMetadata {
                tags: Some(vec![]),
                ..Default::default()
            },
            &conn,
            XmpImportMode::ManualOverwrite,
        )
        .unwrap();
        assert_eq!(
            conn.query_row("SELECT has_tags FROM afiles", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn failure_rolls_back_all_fields_and_dirty_tracking() {
        let conn = setup_in_memory_db();
        file(&conn);
        conn.execute_batch("CREATE TRIGGER fail_tag BEFORE INSERT ON atags BEGIN SELECT RAISE(ABORT,'test failure'); END;").unwrap();
        let meta = XmpMetadata {
            rating: Some(5),
            tags: Some(vec!["fail".into()]),
            ..Default::default()
        };
        assert!(apply_xmp_metadata_to_db(1, &meta, &conn, XmpImportMode::ManualOverwrite).is_err());
        assert_eq!(
            conn.query_row("SELECT rating FROM afiles", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM axmp_imports", [], |r| r
                .get::<_, i32>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn existing_sidecars_import_independently_of_photo_scan_time() {
        let conn = setup_in_memory_db();
        file(&conn);
        let dir = create_temp_test_dir("state");
        let image = dir.join("photo.RAF");
        let sidecar = dir.join("photo.RAF.xmp");
        fs::write(&sidecar, xml("<xmp:Rating>4</xmp:Rating>")).unwrap();
        let path = image.to_str().unwrap();
        assert!(
            import_xmp_for_file_with_conn(1, path, &conn, XmpImportMode::RescanNonDestructive)
                .unwrap()
        );
        assert!(
            !import_xmp_for_file_with_conn(1, path, &conn, XmpImportMode::RescanNonDestructive)
                .unwrap()
        );
        conn.execute("UPDATE afiles SET rating=0 WHERE id=1", [])
            .unwrap();
        fs::write(&sidecar, xml("<xmp:Rating>5</xmp:Rating><!-- changed -->")).unwrap();
        assert!(
            import_xmp_for_file_with_conn(1, path, &conn, XmpImportMode::RescanNonDestructive)
                .unwrap()
        );
        assert_eq!(
            conn.query_row("SELECT rating FROM afiles", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            0
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn mixed_case_full_name_takes_priority_and_negative_cache_invalidates() {
        let dir = create_temp_test_dir("cache");
        let image = dir.join("photo.RAF");
        assert!(find_xmp_sidecar(&image).is_none());
        let stem = dir.join("photo.xmp");
        fs::write(&stem, "").unwrap();
        assert_eq!(find_xmp_sidecar(&image), Some(stem));
        let full = dir.join("photo.RAF.Xmp");
        fs::write(&full, "").unwrap();
        assert_eq!(
            fs::canonicalize(find_xmp_sidecar(&image).unwrap()).unwrap(),
            fs::canonicalize(full).unwrap()
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn photo_case_is_preserved() {
        let dir = create_temp_test_dir("case");
        fs::write(dir.join("A.RAF.Xmp"), "").unwrap();
        assert!(find_xmp_sidecar(&dir.join("a.RAF")).is_none());
        assert!(find_xmp_sidecar(&dir.join("A.RAF")).is_some());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn scan_index_reuses_directory_until_generation_or_revision_changes() {
        let dir = create_temp_test_dir("cache-reuse");
        SCAN_DIRECTORY_READS.with(|reads| reads.set(0));
        {
            let _scan = sidecar_scan(101);
            // Supply a stable revision to isolate cache policy from concurrent publishers.
            assert!(find_scanned_sidecar(&dir, "photo.RAF", "photo", 7).is_none());
            assert!(find_scanned_sidecar(&dir, "other.RAF", "other", 7).is_none());
            SCAN_DIRECTORY_READS.with(|reads| assert_eq!(reads.get(), 1));
            assert!(find_scanned_sidecar(&dir, "photo.RAF", "photo", 8).is_none());
            SCAN_DIRECTORY_READS.with(|reads| assert_eq!(reads.get(), 2));
        }
        {
            let _scan = sidecar_scan(102);
            assert!(find_scanned_sidecar(&dir, "photo.RAF", "photo", 8).is_none());
            SCAN_DIRECTORY_READS.with(|reads| assert_eq!(reads.get(), 3));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn new_scan_rebuilds_index_without_directory_timestamp() {
        let dir = create_temp_test_dir("generation");
        let image = dir.join("photo.RAF");
        {
            let _scan = sidecar_scan(101);
            assert!(find_xmp_sidecar(&image).is_none());
            fs::write(dir.join("photo.Xmp"), "").unwrap();
        }
        {
            let _scan = sidecar_scan(102);
            assert!(find_xmp_sidecar(&image).is_some());
        }
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn rejects_resource_exhaustion() {
        let deep = format!(
            "{}{}",
            "<a>".repeat(MAX_XML_DEPTH + 1),
            "</a>".repeat(MAX_XML_DEPTH + 1)
        );
        assert!(parse_xmp_str(&deep).unwrap_err().contains("depth"));
        let wide = format!("<root>{}</root>", "<a/>".repeat(MAX_XML_NODES));
        assert!(parse_xmp_str(&wide).unwrap_err().contains("node"));
        assert!(
            parse_xmp_str(&" ".repeat(MAX_XMP_BYTES + 1))
                .unwrap_err()
                .contains("size")
        );
        let amplified = format!(
            "<root xmlns:n='{}'>{}</root>",
            "x".repeat(1024 * 1024),
            "<n:a/>".repeat(40)
        );
        assert!(parse_xmp_str(&amplified).unwrap_err().contains("expanded"));
        let dir = create_temp_test_dir("size");
        let path = dir.join("huge.xmp");
        fs::File::create(&path)
            .unwrap()
            .set_len(MAX_XMP_BYTES as u64 + 1)
            .unwrap();
        assert!(read_xmp_file(&path).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn batch_continues_after_failure_and_reports_each_result() {
        let conn = setup_in_memory_db();
        let dir = create_temp_test_dir("batch");
        let mut files = Vec::new();
        for id in 1..=4 {
            conn.execute(
                "INSERT INTO afiles(id,name) VALUES(?1,?2)",
                params![id, format!("p{id}")],
            )
            .unwrap();
            let path = dir.join(format!("p{id}.RAF"));
            if id != 4 {
                fs::write(
                    dir.join(format!("p{id}.xmp")),
                    if id == 2 {
                        "<broken>".into()
                    } else {
                        xml("<xmp:Rating>5</xmp:Rating>")
                    },
                )
                .unwrap();
            }
            files.push((id, path.to_string_lossy().into_owned()));
        }
        let result = import_batch(&files, &conn);
        assert_eq!(result.imported_ids, vec![1, 3]);
        assert_eq!(result.skipped_ids, vec![4]);
        assert_eq!(result.failures.len(), 1);
        assert_eq!(result.failures[0].file_id, 2);
        assert_eq!(
            conn.query_row("SELECT rating FROM afiles WHERE id=2", [], |r| r
                .get::<_, i32>(0))
                .unwrap(),
            0
        );
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod export_tests {
    use super::*;
    fn merge(
        xml: &str,
        rating: i32,
        tags: &[String],
        description: &str,
        mask: i32,
    ) -> Result<String, String> {
        merge_with_culling(xml, rating, 0, tags, description, mask)
    }
    fn packet(body: &str) -> String {
        format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:d=\"{NS_DC}\" xmlns:r=\"{NS_XMP}\" xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\" rdf:about=\"\">{body}</rdf:Description></rdf:RDF></x:xmpmeta>"
        )
    }

    #[test]
    fn sidecar_gps_overrides_native_location_and_restores_it_when_removed() {
        let (conn, dir, media) = fixture();
        conn.execute_batch(
            "ALTER TABLE afiles ADD COLUMN gps_latitude REAL;
             ALTER TABLE afiles ADD COLUMN gps_longitude REAL;
             ALTER TABLE afiles ADD COLUMN gps_altitude REAL;
             ALTER TABLE afiles ADD COLUMN geo_name TEXT;
             ALTER TABLE afiles ADD COLUMN geo_admin1 TEXT;
             ALTER TABLE afiles ADD COLUMN geo_admin2 TEXT;
             ALTER TABLE afiles ADD COLUMN geo_cc TEXT;",
        ).unwrap();
        let coordinate = |degrees| exif::Value::Rational(
            [degrees, 0, 0].into_iter().map(|num| exif::Rational { num, denom: 1 }).collect(),
        );
        let fields = [
            (exif::Tag::GPSLatitude, coordinate(48)),
            (exif::Tag::GPSLatitudeRef, exif::Value::Ascii(vec![b"N".to_vec()])),
            (exif::Tag::GPSLongitude, coordinate(2)),
            (exif::Tag::GPSLongitudeRef, exif::Value::Ascii(vec![b"E".to_vec()])),
            (exif::Tag::GPSAltitude, exif::Value::Rational(vec![exif::Rational { num: 120, denom: 1 }])),
            (exif::Tag::GPSAltitudeRef, exif::Value::Byte(vec![0])),
        ].map(|(tag, value)| exif::Field { tag, ifd_num: exif::In::PRIMARY, value });
        let mut writer = exif::experimental::Writer::new();
        for field in &fields {
            writer.push_field(field);
        }
        let mut tiff = std::io::Cursor::new(Vec::new());
        writer.write(&mut tiff, true).unwrap();
        let tiff = tiff.into_inner();
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend(((tiff.len() + 8) as u16).to_be_bytes());
        jpeg.extend(b"Exif\0\0");
        jpeg.extend(tiff);
        jpeg.extend([0xff, 0xd9]);
        fs::write(&media, jpeg).unwrap();

        let sidecar = media.with_extension("xmp");
        let write_gps = |lat, lon, altitude| {
            let ns = schema::NS_EXIF;
            let altitude_tags = if altitude {
                format!("<e:GPSAltitude xmlns:e=\"{ns}\">25/2</e:GPSAltitude>
                         <e:GPSAltitudeRef xmlns:e=\"{ns}\">1</e:GPSAltitudeRef>")
            } else {
                String::new()
            };
            fs::write(&sidecar, packet(&format!(
                "<e:GPSLatitude xmlns:e=\"{ns}\">{lat}</e:GPSLatitude>
                 <e:GPSLongitude xmlns:e=\"{ns}\">{lon}</e:GPSLongitude>{altitude_tags}",
            ))).unwrap();
        };
        let import = || import_xmp_for_file_with_conn(
            1, media.to_str().unwrap(), &conn, XmpImportMode::RescanNonDestructive,
        ).unwrap();
        let gps = || conn.query_row(
            "SELECT gps_latitude,gps_longitude,gps_altitude,geo_cc FROM afiles WHERE id=1",
            [],
            |row| Ok((row.get::<_, f64>(0)?, row.get::<_, f64>(1)?,
                      row.get::<_, Option<f64>>(2)?, row.get::<_, String>(3)?)),
        ).unwrap();

        write_gps("33,30S", "151,15,0E", true);
        assert!(import());
        assert_eq!(gps(), (-33.5, 151.25, Some(-12.5), "AU".into()));
        assert!(!import());

        write_gps("91,0N", "151,15,0E", true);
        assert!(import());
        assert_eq!(gps(), (48.0, 2.0, Some(120.0), "FR".into()));

        write_gps("37.75", "-122.5", false);
        assert!(import());
        assert_eq!(gps(), (37.75, -122.5, None, "US".into()));
        fs::remove_file(sidecar).unwrap();
        assert!(import());
        assert_eq!(gps(), (48.0, 2.0, Some(120.0), "FR".into()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sidecar_capture_date_overrides_and_restores_native_timestamp() {
        let (conn, dir, media) = fixture();
        conn.execute_batch(
            "ALTER TABLE afiles ADD COLUMN e_date_time TEXT;
             ALTER TABLE afiles ADD COLUMN taken_date INTEGER;
             ALTER TABLE afiles ADD COLUMN gps_latitude REAL;
             ALTER TABLE afiles ADD COLUMN gps_longitude REAL;
             ALTER TABLE afiles ADD COLUMN gps_altitude REAL;
             ALTER TABLE afiles ADD COLUMN geo_name TEXT;
             ALTER TABLE afiles ADD COLUMN geo_admin1 TEXT;
             ALTER TABLE afiles ADD COLUMN geo_admin2 TEXT;
             ALTER TABLE afiles ADD COLUMN geo_cc TEXT;",
        ).unwrap();
        image::RgbImage::new(8, 8).save(&media).unwrap();
        let path = media.to_str().unwrap();
        let native = crate::t_sqlite::AFile::native_capture_date(path, 1, None).unwrap();
        let sidecar = media.with_extension("xmp");
        let write_date = |original, created| {
            fs::write(&sidecar, packet(&format!(
                "<e:DateTimeOriginal xmlns:e=\"{exif}\">{original}</e:DateTimeOriginal>
                 <p:DateCreated xmlns:p=\"{photoshop}\">{created}</p:DateCreated>",
                exif = schema::NS_EXIF, photoshop = schema::NS_PHOTOSHOP,
            ))).unwrap();
        };
        let import = || import_xmp_for_file_with_conn(
            1, path, &conn, XmpImportMode::RescanNonDestructive,
        ).unwrap();
        let date = || conn.query_row("SELECT e_date_time,taken_date FROM afiles WHERE id=1", [], |row| {
            Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<i64>>(1)?))
        }).unwrap();

        let original = "2010-03-04T10:00:00+02:00";
        let created = "2015-06-07T10:00:00Z";
        write_date(original, created);
        assert!(import());
        assert_eq!(date().1, crate::t_utils::meta_date_to_timestamp(original));
        assert_eq!(date().1, read_sidecar_capture_timestamp(&sidecar));
        assert!(date().0.is_some());
        assert!(!import());

        let imported = date();
        let fresh = crate::t_sqlite::AFile {
            e_date_time: native.0.clone(),
            taken_date: native.1,
            ..Default::default()
        };
        let refresh = || import_with_system(
            1, path, &conn, XmpImportMode::RefreshNonDestructive, None, Some(None), Some(&fresh),
        );
        fs::write(&sidecar, "<broken>").unwrap();
        assert!(import_xmp_for_file_with_conn(1, path, &conn, XmpImportMode::RescanNonDestructive).is_err());
        assert_eq!(date(), imported);
        assert!(refresh().is_err());
        assert_eq!(date(), imported);

        write_date("invalid", created);
        assert!(import());
        assert_eq!(date().1, crate::t_utils::meta_date_to_timestamp(created));
        write_date("invalid", "");
        assert!(import());
        assert_eq!(date(), native);

        write_date("2017-03-04T10:00", "");
        assert!(import());
        assert_eq!(date().1, crate::t_utils::meta_date_to_timestamp("2017:03:04 10:00:00"));
        fs::remove_file(sidecar).unwrap();
        assert!(refresh().unwrap());
        assert_eq!(date(), native);
        fs::remove_dir_all(dir).unwrap();
    }
    fn fixture() -> (Connection, PathBuf, PathBuf) {
        let folder = std::env::temp_dir().join(format!(
            "lap-xmp-export-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&folder).unwrap();
        let media = folder.join("photo.jpg");
        fs::write(&media, b"unchanged-original").unwrap();
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE afolders(id INTEGER PRIMARY KEY,path TEXT); INSERT INTO afolders(id) VALUES(1);
            CREATE TABLE afiles(id INTEGER PRIMARY KEY,folder_id INTEGER DEFAULT 1,name TEXT DEFAULT 'photo.jpg',e_title TEXT,e_headline TEXT,e_artist TEXT,e_copyright TEXT,e_software TEXT,is_favorite INTEGER DEFAULT 0,rating INTEGER DEFAULT 0,culling_flag INTEGER DEFAULT 0,comments TEXT,has_tags INTEGER DEFAULT 0);
            CREATE TABLE atags(id INTEGER PRIMARY KEY,name TEXT,source TEXT,parent_id INTEGER REFERENCES atags(id) ON DELETE CASCADE);CREATE TABLE afile_tags(file_id INTEGER,tag_id INTEGER,UNIQUE(file_id,tag_id));
            INSERT INTO afiles(id,rating,comments) VALUES(1,4,'local caption'); INSERT INTO atags(id,name) VALUES(1,'旅行, travel & <test>');INSERT INTO afile_tags VALUES(1,1);").unwrap();
        conn.execute(
            "UPDATE afolders SET path=?1 WHERE id=1",
            [folder.to_str().unwrap()],
        )
        .unwrap();
        initialize(&conn).unwrap();
        (conn, folder, media)
    }
    #[test]
    fn initial_scan_prefers_sidecar_description_over_extracted_png_comment() {
        for (sidecar, expected) in [
            (Some("<d:description>Sidecar caption</d:description>"), Some("Sidecar caption")),
            (Some("<d:description/>"), None),
            (Some("<r:Rating>3</r:Rating>"), Some("PNG caption")),
            (None, Some("PNG caption")),
        ] {
            let (conn, dir, media) = fixture();
            conn.execute("UPDATE afiles SET comments=NULL WHERE id=1", []).unwrap();
            if let Some(body) = sidecar {
                fs::write(media.with_extension("xmp"), packet(body)).unwrap();
            }
            import_initial_scan(1, media.to_str().unwrap(), &conn, None, Some("PNG caption")).unwrap();
            let description: Option<String> = conn.query_row(
                "SELECT comments FROM afiles WHERE id=1", [], |row| row.get(0),
            ).unwrap();
            assert_eq!(description.as_deref(), expected);
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn iptc_core_location_fields_parse_writeback_and_clear() {
        let (conn, dir, media) = fixture();
        conn.execute_batch(
            "ALTER TABLE afiles ADD COLUMN e_sublocation TEXT;
             ALTER TABLE afiles ADD COLUMN e_city TEXT;
             ALTER TABLE afiles ADD COLUMN e_state TEXT;
             ALTER TABLE afiles ADD COLUMN e_country TEXT;
             ALTER TABLE afiles ADD COLUMN e_country_code TEXT;",
        ).unwrap();
        let sidecar = media.with_extension("xmp");
        let existing = format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{NS_RDF}\">\
             <rdf:Description xmlns:Iptc4xmpCore=\"{}\" xmlns:photoshop=\"{NS_PHOTOSHOP}\" xmlns:other=\"urn:keep\" other:Tag=\"keep\" photoshop:City=\"OldCity\" Iptc4xmpCore:CountryCode=\"US\">\
             <Iptc4xmpCore:Location>OldVenue</Iptc4xmpCore:Location>\
             </rdf:Description></rdf:RDF></x:xmpmeta>",
            schema::NS_IPTC_CORE,
        );
        fs::write(&sidecar, &existing).unwrap();

        let (_, parsed_text, _, _, _, _) = parse_xmp_with_source_text(&existing).unwrap();
        assert_eq!(parsed_text.sublocation.as_deref(), Some("OldVenue"));
        assert_eq!(parsed_text.city.as_deref(), Some("OldCity"));
        assert_eq!(parsed_text.country_code.as_deref(), Some("US"));

        conn.execute(
            "UPDATE afiles SET e_sublocation='Shibuya Crossing', e_city='Tokyo', e_state='Tokyo-to', e_country='Japan', e_country_code='JP' WHERE id=1",
            [],
        ).unwrap();
        let loc_dirty = 2048 | 4096 | 8192 | 16384 | 32768;
        conn.execute(
            "INSERT INTO axmp_imports(file_id, dirty) VALUES(1, ?1) ON CONFLICT(file_id) DO UPDATE SET dirty=dirty | excluded.dirty",
            [loc_dirty],
        ).unwrap();
        write_one(&conn, 1, &mut ExportIndex::default(), None).unwrap();
        let written = fs::read_to_string(&sidecar).unwrap();
        assert!(written.contains("other:Tag=\"keep\""), "{written}");
        let (_, roundtrip, _, _, _, _) = parse_xmp_with_source_text(&written).unwrap();
        assert_eq!(roundtrip.sublocation.as_deref(), Some("Shibuya Crossing"));
        assert_eq!(roundtrip.city.as_deref(), Some("Tokyo"));
        assert_eq!(roundtrip.state.as_deref(), Some("Tokyo-to"));
        assert_eq!(roundtrip.country.as_deref(), Some("Japan"));
        assert_eq!(roundtrip.country_code.as_deref(), Some("JP"));

        // Explicit clear writes empty property and keeps local-edit protection bit set.
        conn.execute("UPDATE afiles SET e_sublocation='' WHERE id=1", []).unwrap();
        conn.execute("UPDATE axmp_imports SET dirty=dirty | 2048 WHERE file_id=1", []).unwrap();
        write_one(&conn, 1, &mut ExportIndex::default(), None).unwrap();
        let written = fs::read_to_string(&sidecar).unwrap();
        let (_, cleared, _, _, _, _) = parse_xmp_with_source_text(&written).unwrap();
        assert_eq!(cleared.sublocation.as_deref(), Some(""));
        assert_eq!(cleared.city.as_deref(), Some("Tokyo"));
        let dirty: i32 = conn.query_row("SELECT dirty FROM axmp_imports WHERE file_id=1", [], |r| r.get(0)).unwrap();
        assert_ne!(dirty & 2048, 0, "IPTC location protection bit must persist after writeback");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn iptc_core_location_refresh_updates_unedited_fields_and_protects_local_edits() {
        let (conn, dir, media) = fixture();
        conn.execute_batch(
            "ALTER TABLE afiles ADD COLUMN e_sublocation TEXT;
             ALTER TABLE afiles ADD COLUMN e_city TEXT;
             ALTER TABLE afiles ADD COLUMN e_state TEXT;
             ALTER TABLE afiles ADD COLUMN e_country TEXT;
             ALTER TABLE afiles ADD COLUMN e_country_code TEXT;",
        ).unwrap();
        let sidecar = media.with_extension("xmp");
        let loc_packet = |city: Option<&str>, country: Option<&str>| {
            let mut body = String::new();
            if let Some(c) = city {
                body.push_str(&format!("<photoshop:City xmlns:photoshop=\"{NS_PHOTOSHOP}\">{c}</photoshop:City>"));
            }
            if let Some(c) = country {
                body.push_str(&format!("<photoshop:Country xmlns:photoshop=\"{NS_PHOTOSHOP}\">{c}</photoshop:Country>"));
            }
            packet(&body)
        };

        // Initial import sets City=Paris, Country=France.
        fs::write(&sidecar, loc_packet(Some("Paris"), Some("France"))).unwrap();
        import_xmp_for_file_with_conn(1, media.to_str().unwrap(), &conn, XmpImportMode::InitialScan).unwrap();
        let read_loc = || {
            conn.query_row("SELECT e_city, e_country FROM afiles WHERE id=1", [], |r| {
                Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?))
            }).unwrap()
        };
        assert_eq!(read_loc(), (Some("Paris".into()), Some("France".into())));

        // External edit Paris -> Lyon updates unedited e_city on refresh.
        fs::write(&sidecar, loc_packet(Some("Lyon"), Some("France"))).unwrap();
        import_xmp_for_file_with_conn(1, media.to_str().unwrap(), &conn, XmpImportMode::RefreshNonDestructive).unwrap();
        assert_eq!(read_loc(), (Some("Lyon".into()), Some("France".into())));

        // External deletion removes unedited e_city on refresh.
        fs::write(&sidecar, loc_packet(None, Some("France"))).unwrap();
        import_xmp_for_file_with_conn(1, media.to_str().unwrap(), &conn, XmpImportMode::RefreshNonDestructive).unwrap();
        assert_eq!(read_loc(), (None, Some("France".into())));

        // Local edit on e_city (bit 4096) is protected, while unedited e_country still refreshes.
        conn.execute("UPDATE afiles SET e_city='Marseille' WHERE id=1", []).unwrap();
        conn.execute("UPDATE axmp_imports SET dirty=dirty | 4096 WHERE file_id=1", []).unwrap();
        fs::write(&sidecar, loc_packet(Some("Nice"), Some("République française"))).unwrap();
        import_xmp_for_file_with_conn(1, media.to_str().unwrap(), &conn, XmpImportMode::RefreshNonDestructive).unwrap();
        assert_eq!(read_loc(), (Some("Marseille".into()), Some("République française".into())));

        // Missing/unreadable media preserves previous unedited values when sidecar omits them.
        fs::remove_file(&media).unwrap();
        fs::write(&sidecar, loc_packet(None, None)).unwrap();
        import_xmp_for_file_with_conn(1, media.to_str().unwrap(), &conn, XmpImportMode::RefreshNonDestructive).unwrap();
        assert_eq!(read_loc(), (Some("Marseille".into()), Some("République française".into())));

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn editable_text_writeback_preserves_languages_and_round_trips_clears() {
        let (conn, dir, media) = fixture();
        let sidecar = media.with_extension("xmp");
        fs::write(&sidecar, packet(concat!(
            "<d:title><rdf:Alt><rdf:li xml:lang=\"fr\">Titre</rdf:li></rdf:Alt></d:title>",
            "<d:rights>External rights</d:rights><r:CreatorTool>External app</r:CreatorTool>",
        ))).unwrap();
        conn.execute("UPDATE afiles SET e_title='A & B', e_headline='', e_artist='Alice' || char(10) || 'Bob', e_copyright='Catalog rights' WHERE id=1", []).unwrap();
        conn.execute("INSERT INTO axmp_imports(file_id,dirty) VALUES(1,224)", []).unwrap();
        write_one(&conn, 1, &mut ExportIndex::default(), None).unwrap();
        let xml = fs::read_to_string(&sidecar).unwrap();
        let (_, text, _, _, _, _) = parse_xmp_with_source_text(&xml).unwrap();
        assert_eq!(text.title.as_deref(), Some("A & B"));
        assert_eq!(text.headline.as_deref(), Some(""));
        assert_eq!(text.creator.as_deref(), Some("Alice\nBob"));
        assert_eq!(text.copyright.as_deref(), Some("External rights"));
        assert_eq!(text.software.as_deref(), Some("External app"));
        assert!(xml.contains(">Titre</rdf:li>"));
        fs::write(&sidecar, xml.replace("A &amp; B", "External title")).unwrap();
        conn.execute("UPDATE axmp_imports SET dirty=dirty | 256 WHERE file_id=1", []).unwrap();
        write_one(&conn, 1, &mut ExportIndex::default(), None).unwrap();
        let (_, text, _, _, _, _) = parse_xmp_with_source_text(&fs::read_to_string(&sidecar).unwrap()).unwrap();
        assert_eq!(text.title.as_deref(), Some("External title"));
        assert_eq!(text.copyright.as_deref(), Some("Catalog rights"));
        conn.execute("UPDATE afiles SET e_title=NULL,e_headline=NULL,e_artist=NULL,e_copyright=NULL WHERE id=1", []).unwrap();
        import_xmp_for_file_with_conn(1, media.to_str().unwrap(), &conn, XmpImportMode::InitialScan).unwrap();
        let headline: Option<String> = conn.query_row("SELECT e_headline FROM afiles WHERE id=1", [], |row| row.get(0)).unwrap();
        assert_eq!(headline.as_deref(), Some(""));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn titles_import_from_sidecar_then_preserve_existing_values_and_local_clears() {
        let (conn, dir, media) = fixture();
        let xml = packet("<d:title><rdf:Alt><rdf:li xml:lang=\"fr\">Titre</rdf:li><rdf:li xml:lang=\"x-default\">Embedded title</rdf:li></rdf:Alt></d:title><p:Headline xmlns:p=\"http://ns.adobe.com/photoshop/1.0/\">Embedded headline</p:Headline>");
        fs::write(&media, crate::metadata::embedded::tests::jpeg_with_xmp_packet(xml.as_bytes())).unwrap();
        let fields = || conn.query_row("SELECT e_title,e_headline,comments FROM afiles WHERE id=1", [],
            |r| Ok((r.get::<_,Option<String>>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,String>(2)?))).unwrap();
        let import = || import_xmp_for_file_with_conn(1, media.to_str().unwrap(), &conn, XmpImportMode::RefreshNonDestructive).unwrap();
        let sidecar = media.with_extension("xmp");
        fs::write(&sidecar, packet("<d:title>Sidecar title</d:title>")).unwrap();
        assert!(import());
        assert_eq!(fields(), (Some("Sidecar title".into()),Some("Embedded headline".into()),"local caption".into()));
        conn.execute("UPDATE afiles SET e_title='', comments='' WHERE id=1", []).unwrap();
        fs::write(&sidecar, packet("<d:title>External title</d:title><d:description>External description</d:description>")).unwrap();
        assert!(import());
        assert_eq!(fields(), (Some("".into()),Some("Embedded headline".into()),"".into()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn indexed_editable_fields_preserve_first_import_while_software_remains_refreshable() {
        let (conn, dir, media) = fixture();
        let embedded = packet(concat!(
            "<d:creator><rdf:Seq><rdf:li>Embedded creator</rdf:li></rdf:Seq></d:creator>",
            "<d:rights>Embedded copyright</d:rights>",
            "<r:CreatorTool>Embedded software</r:CreatorTool>",
        ));
        fs::write(&media, crate::metadata::embedded::tests::jpeg_with_xmp_packet(embedded.as_bytes())).unwrap();
        let sidecar = media.with_extension("xmp");
        let import = || {
            import_xmp_for_file_with_conn(1, media.to_str().unwrap(), &conn, XmpImportMode::RescanNonDestructive).unwrap()
        };
        let fields = || {
            conn.query_row(
                "SELECT e_artist,e_copyright,e_software FROM afiles WHERE id=1",
                [],
                |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<String>>(1)?, row.get::<_, Option<String>>(2)?)),
            ).unwrap()
        };
        assert!(import());
        let embedded_fields = fields();
        assert_eq!(embedded_fields, (Some("Embedded creator".into()), Some("Embedded copyright".into()), Some("Embedded software".into())));

        fs::write(&sidecar, packet(concat!(
            "<d:creator><rdf:Seq><rdf:li>Sidecar Alice</rdf:li><rdf:li>Sidecar Bob</rdf:li></rdf:Seq></d:creator>",
            "<r:CreatorTool>Sidecar software</r:CreatorTool>",
        ))).unwrap();
        assert!(import());
        assert_eq!(fields(), (Some("Embedded creator".into()), Some("Embedded copyright".into()), Some("Sidecar software".into())));
        assert!(!import());

        fs::write(&sidecar, packet("<d:creator/><d:rights>Sidecar copyright</d:rights>")).unwrap();
        assert!(import());
        assert_eq!(fields(), embedded_fields);

        fs::remove_file(sidecar).unwrap();
        assert!(import());
        assert_eq!(fields(), embedded_fields);
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn indexed_video_software_falls_back_to_native_encoder() {
        let (conn, dir, _) = fixture();
        let media = dir.join("video.mp4");
        let output = match std::process::Command::new("ffmpeg")
            .args([
                "-v", "error", "-f", "lavfi", "-i", "color=s=16x16",
                "-frames:v", "1", "-c:v", "mpeg4",
            ])
            .arg(&media)
            .output()
        {
            Ok(output) => output,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::remove_dir_all(dir).unwrap();
                return;
            }
            Err(error) => panic!("Could not run ffmpeg: {error}"),
        };
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let native = crate::t_video::get_video_metadata(media.to_str().unwrap())
            .unwrap()
            .e_software
            .unwrap();
        let import = || {
            import_xmp_for_file_with_conn(
                1, media.to_str().unwrap(), &conn, XmpImportMode::RescanNonDestructive,
            ).unwrap();
            conn.query_row("SELECT e_software FROM afiles WHERE id=1", [], |row| {
                row.get::<_, Option<String>>(0)
            }).unwrap()
        };
        assert_eq!(import().as_deref(), Some(native.as_str()));
        let sidecar = media.with_extension("xmp");
        fs::write(&sidecar, packet("<r:CreatorTool>Sidecar software</r:CreatorTool>")).unwrap();
        assert_eq!(import().as_deref(), Some("Sidecar software"));
        fs::write(&sidecar, packet("<r:CreatorTool/>")).unwrap();
        assert_eq!(import(), None);
        fs::remove_file(sidecar).unwrap();
        assert_eq!(import().as_deref(), Some(native.as_str()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn video_import_reuses_extracted_software_and_tolerates_probe_failure() {
        let (conn, dir, _) = fixture();
        let media = dir.join("unprobeable.mp4");
        fs::write(&media, b"").unwrap();
        fs::write(media.with_extension("xmp"), packet("<d:title>Sidecar title</d:title>")).unwrap();
        let import = |extracted_software| {
            import_with_system(
                1,
                media.to_str().unwrap(),
                &conn,
                XmpImportMode::RefreshNonDestructive,
                None,
                extracted_software,
                None,
            ).unwrap();
            conn.query_row("SELECT e_software,e_title FROM afiles WHERE id=1", [], |row| {
                Ok((row.get::<_, Option<String>>(0)?, row.get::<_, String>(1)?))
            }).unwrap()
        };
        let (software, title) = import(Some(Some("Already extracted")));
        assert_eq!(software.as_deref(), Some("Already extracted"));
        assert_eq!(title, "Sidecar title");
        assert_eq!(import(None), (Some("Already extracted".into()), "Sidecar title".into()));
        let fingerprint: String = conn.query_row(
            "SELECT fingerprint FROM axmp_imports WHERE file_id=1",
            [],
            |row| row.get(0),
        ).unwrap();
        assert!(fingerprint.is_empty());
        assert_eq!(import(Some(None)), (None, "Sidecar title".into()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn embedded_read_failure_preserves_source_fields() {
        let (conn, dir, media) = fixture();
        conn.execute(
            "UPDATE afiles SET e_artist='Previous creator', e_copyright='Previous copyright',
             e_software='Previous software' WHERE id=1",
            [],
        ).unwrap();
        fs::remove_file(&media).unwrap();
        fs::create_dir(&media).unwrap();
        fs::write(media.join("child"), b"").unwrap();
        assert!(super::super::embedded::try_read(&media).is_err());
        fs::write(media.with_extension("xmp"), packet("<d:creator>Sidecar creator</d:creator><d:rights/>")).unwrap();
        let import = || {
            import_xmp_for_file_with_conn(
                1, media.to_str().unwrap(), &conn, XmpImportMode::RescanNonDestructive,
            ).unwrap();
            conn.query_row("SELECT e_artist,e_copyright,e_software FROM afiles WHERE id=1", [], |row| {
                Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?))
            }).unwrap()
        };
        assert_eq!(import(), (Some("Previous creator".into()), Some("Previous copyright".into()), Some("Previous software".into())));
        fs::remove_dir_all(&media).unwrap();
        fs::write(&media, b"").unwrap();
        assert_eq!(import(), (Some("Previous creator".into()), Some("Previous copyright".into()), None));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn manual_import_preserves_the_automatic_source_fingerprint() {
        let (conn, dir, media) = fixture();
        fs::write(
            media.with_extension("xmp"),
            packet("<r:Rating>3</r:Rating>"),
        )
        .unwrap();
        import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::InitialScan,
        )
        .unwrap();
        let fingerprint = || {
            conn.query_row(
                "SELECT fingerprint FROM axmp_imports WHERE file_id=1",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
        };
        let automatic = fingerprint();
        import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::ManualOverwrite,
        )
        .unwrap();
        assert_eq!(fingerprint(), automatic);
        assert_eq!(
            conn.query_row("SELECT rating FROM afiles WHERE id=1", [], |row| row
                .get::<_, i32>(0))
                .unwrap(),
            3
        );
        assert!(
            !import_xmp_for_file_with_conn(
                1,
                media.to_str().unwrap(),
                &conn,
                XmpImportMode::RescanNonDestructive
            )
            .unwrap()
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refresh_import_reuses_the_provided_system_snapshot() {
        let (conn, dir, media) = fixture();
        conn.execute("UPDATE afiles SET comments=NULL WHERE id=1", [])
            .unwrap();
        conn.execute("UPDATE axmp_imports SET dirty=0 WHERE file_id=1", [])
            .unwrap();
        let snapshot = super::super::system::SystemMetadata {
            metadata: XmpMetadata {
                description: Some("Request snapshot".into()),
                ..Default::default()
            },
            fingerprint: "request-snapshot".into(),
        };
        import_with_system(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::RefreshNonDestructive,
            Some(snapshot),
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            conn.query_row("SELECT comments FROM afiles WHERE id=1", [], |row| row
                .get::<_, String>(
                0
            ))
            .unwrap(),
            "Request snapshot"
        );
        let fingerprint: String = conn
            .query_row(
                "SELECT fingerprint FROM axmp_imports WHERE file_id=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(fingerprint.ends_with(":request-snapshot"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dolphin_rating_attribute_imports_to_catalog_and_protects_local_clear() {
        let (conn, dir, media) = fixture();
        conn.execute("UPDATE afiles SET rating=0 WHERE id=1", [])
            .unwrap();
        conn.execute("UPDATE axmp_imports SET dirty=0 WHERE file_id=1", [])
            .unwrap();
        let original_mtime = fs::metadata(&media).unwrap().modified().unwrap();
        xattr::set_deref(&media, "user.baloo.rating", b"9").unwrap();
        let import = || {
            import_xmp_for_file_with_conn(
                1,
                media.to_str().unwrap(),
                &conn,
                XmpImportMode::RescanNonDestructive,
            )
            .unwrap()
        };
        let rating = || {
            conn.query_row("SELECT rating FROM afiles WHERE id=1", [], |row| {
                row.get::<_, i32>(0)
            })
            .unwrap()
        };
        assert!(import());
        assert_eq!(rating(), 5);
        assert!(!import());
        conn.execute("UPDATE afiles SET rating=0 WHERE id=1", [])
            .unwrap();
        xattr::set_deref(&media, "user.baloo.rating", b"4").unwrap();
        assert_eq!(
            fs::metadata(&media).unwrap().modified().unwrap(),
            original_mtime
        );
        assert!(import());
        assert_eq!(rating(), 0);
        // An untouched rating can import the changed source on explicit refresh.
        conn.execute("UPDATE axmp_imports SET dirty=0 WHERE file_id=1", [])
            .unwrap();
        import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::RefreshNonDestructive,
        )
        .unwrap();
        assert_eq!(rating(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn system_comments_import_on_attribute_changes_and_protect_local_edits() {
        let (conn, dir, media) = fixture();
        conn.execute("UPDATE afiles SET comments=NULL WHERE id=1", []).unwrap();
        conn.execute("UPDATE axmp_imports SET dirty=0 WHERE file_id=1", []).unwrap();
        let attribute = if cfg!(target_os = "macos") {
            "com.apple.metadata:kMDItemFinderComment"
        } else {
            "user.xdg.comment"
        };
        let set_comment = |text: &str| {
            let bytes = if cfg!(target_os = "macos") {
                let mut bytes = Vec::new();
                plist::Value::String(text.into()).to_writer_binary(&mut bytes).unwrap();
                bytes
            } else {
                text.as_bytes().to_vec()
            };
            xattr::set_deref(&media, attribute, &bytes).unwrap();
        };
        let import = |mode| import_xmp_for_file_with_conn(1, media.to_str().unwrap(), &conn, mode).unwrap();
        let comment = || conn.query_row("SELECT comments FROM afiles WHERE id=1", [], |row| row.get::<_, String>(0)).unwrap();
        set_comment("System comment");
        assert!(import(XmpImportMode::RescanNonDestructive));
        assert_eq!(comment(), "System comment");
        assert!(!import(XmpImportMode::RescanNonDestructive));
        conn.execute("UPDATE afiles SET comments='Local edit' WHERE id=1", []).unwrap();
        set_comment("Changed system comment");
        assert!(import(XmpImportMode::RescanNonDestructive));
        assert_eq!(comment(), "Local edit");
        fs::write(media.with_extension("xmp"), packet("<d:description>Sidecar comment</d:description>")).unwrap();
        assert!(import(XmpImportMode::ManualOverwrite));
        assert_eq!(comment(), "Local edit");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn merge_keeps_unknown_xml_hierarchy_and_other_languages() {
        let unknown = "<crs:Exposure2012>+0.50</crs:Exposure2012><!--keep--><lr:hierarchicalSubject xmlns:lr=\"http://ns.adobe.com/lightroom/1.0/\"><rdf:Bag><rdf:li>Places|Paris</rdf:li></rdf:Bag></lr:hierarchicalSubject>";
        let xml = packet(&format!(
            "<r:Rating>2</r:Rating><d:subject><rdf:Bag><rdf:li>old</rdf:li></rdf:Bag></d:subject><d:description><rdf:Alt><rdf:li xml:lang=\"fr\">Français &amp; texte</rdf:li><rdf:li xml:lang=\"x-default\">old</rdf:li></rdf:Alt></d:description>{unknown}"
        ));
        let out = merge(&xml, 5, &["A,B & <C>".into()], "新备注 & <test>", ALL).unwrap();
        assert!(out.contains("<crs:Exposure2012>+0.50</crs:Exposure2012><!--keep-->"));
        assert!(!out.contains("Places|Paris"));
        assert!(out.contains("<rdf:li xml:lang=\"fr\">Français &amp; texte</rdf:li>"));
        let parsed = parse_xmp_str(&out).unwrap();
        assert_eq!(parsed.rating, Some(5));
        assert_eq!(parsed.description.as_deref(), Some("新备注 & <test>"));
        assert!(parsed.tags.unwrap().contains(&"A,B & <C>".into()));
    }
    #[test]
    fn shorthand_and_explicit_clears() {
        let xml = format!(
            "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:d=\"{NS_DC}\" xmlns:r=\"{NS_XMP}\" r:Rating=\"5\" d:description=\"old\" d:subject=\"old\" custom=\"untouched\"/></rdf:RDF>"
        );
        let out = merge(&xml, 0, &[], "", ALL).unwrap();
        assert!(out.contains("custom=\"untouched\""));
        let m = parse_xmp_str(&out).unwrap();
        assert_eq!(m.rating, Some(0));
        assert_eq!(m.tags, Some(vec![]));
        assert_eq!(m.description, Some(String::new()));
    }
    #[test]
    fn empty_rdf_and_partial_update() {
        let out = merge(&format!("<rdf:RDF xmlns:rdf=\"{NS_RDF}\"/>"), 3, &[], "", 1).unwrap();
        assert_eq!(parse_xmp_str(&out).unwrap().rating, Some(3));
        let out = merge(
            &packet("<r:Rating>4</r:Rating><d:description>original</d:description>"),
            0,
            &["new".into()],
            "",
            8,
        )
        .unwrap();
        let m = parse_xmp_str(&out).unwrap();
        assert_eq!(m.rating, Some(4));
        assert_eq!(m.description.as_deref(), Some("original"));
        assert!(merge("<!DOCTYPE x><x/>", 0, &[], "", ALL).is_err());
        let uuid_doc = packet("<r:Rating>2</r:Rating>")
            .replace("rdf:about=\"\"", "rdf:about=\"uuid:1234\"");
        assert_eq!(parse_xmp_str(&uuid_doc).unwrap().rating, Some(2));
        let uuid_merged = merge(&uuid_doc, 3, &[], "", ALL).unwrap();
        assert_eq!(parse_xmp_str(&uuid_merged).unwrap().rating, Some(3));
        assert!(uuid_merged.contains("rdf:about=\"uuid:1234\""));
        let multi_subject = format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description rdf:about=\"urn:a\"/><rdf:Description rdf:about=\"urn:b\"/></rdf:RDF></x:xmpmeta>"
        );
        assert!(merge(&multi_subject, 3, &[], "", ALL).is_err());
    }
    #[test]
    fn manual_export_round_trip_preserves_original_and_reports_failures() {
        let (conn, folder, media) = fixture();
        let result = save_batch(&conn, &[999, 1]);
        assert_eq!(result.saved_ids, vec![1]);
        assert_eq!(result.failures.len(), 1);
        let sidecar = folder.join("photo.jpg.xmp");
        let m = read_xmp_file(&sidecar).unwrap();
        assert_eq!(m.rating, Some(4));
        assert_eq!(m.description.as_deref(), Some("local caption"));
        assert_eq!(m.tags.unwrap(), vec!["旅行, travel & <test>"]);
        assert_eq!(fs::read(&media).unwrap(), b"unchanged-original");
        fs::write(&sidecar, b"malformed XML").unwrap();
        assert_eq!(save_batch(&conn, &[1]).failures.len(), 1);
        assert_eq!(fs::read(&sidecar).unwrap(), b"malformed XML");
        assert!(
            !fs::read_dir(&folder).unwrap().any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp"))
        );
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn shared_stem_forks_file_specific_sidecar_and_preserves_shared() {
        let (conn, folder, _) = fixture();
        let shared_xml = packet("<custom:Note xmlns:custom=\"urn:test\">keep</custom:Note>");
        fs::write(folder.join("photo.xmp"), &shared_xml).unwrap();
        fs::write(folder.join("photo.raw"), b"raw").unwrap();
        assert_eq!(save_batch(&conn, &[1]).saved_ids, vec![1]);
        // Shared stem XMP must remain untouched, while photo.jpg.xmp forks from it.
        assert_eq!(fs::read_to_string(folder.join("photo.xmp")).unwrap(), shared_xml);
        let forked = fs::read_to_string(folder.join("photo.jpg.xmp")).unwrap();
        assert!(forked.contains("keep"));
        assert_eq!(read_xmp_file(&folder.join("photo.jpg.xmp")).unwrap().rating, Some(4));
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn local_edits_and_import_never_write_sidecars() {
        let (conn, folder, media) = fixture();
        conn.execute(
            "UPDATE afiles SET rating=0,culling_flag=2,comments='local edit' WHERE id=1",
            [],
        )
        .unwrap();
        conn.execute("UPDATE atags SET name='renamed' WHERE id=1", [])
            .unwrap();
        assert!(!folder.join("photo.jpg.xmp").exists());
        let external = packet("<r:Rating>2</r:Rating>");
        fs::write(folder.join("photo.jpg.xmp"), &external).unwrap();
        import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::RefreshNonDestructive,
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(folder.join("photo.jpg.xmp")).unwrap(),
            external
        );
        assert_eq!(save_batch(&conn, &[1]).saved_ids, vec![1]);
        let saved = read_xmp_file(&folder.join("photo.jpg.xmp")).unwrap();
        assert_eq!(saved.rating, Some(0));
        assert_eq!(saved.culling_flag, Some(2));
        assert_eq!(saved.description.as_deref(), Some("local edit"));
        assert_eq!(saved.tags, Some(vec!["renamed".into()]));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn failed_manual_export_can_be_retried() {
        let (conn, folder, _) = fixture();
        fs::write(folder.join("photo.jpg.xmp"), "broken").unwrap();
        assert_eq!(save_batch(&conn, &[1]).failures.len(), 1);
        assert_eq!(
            fs::read_to_string(folder.join("photo.jpg.xmp")).unwrap(),
            "broken"
        );
        fs::remove_file(folder.join("photo.jpg.xmp")).unwrap();
        assert_eq!(save_batch(&conn, &[1]).saved_ids, vec![1]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn forced_refresh_bypasses_fingerprint_but_protects_local_clear() {
        let (conn, folder, media) = fixture();
        conn.execute("UPDATE afiles SET rating=0 WHERE id=1", [])
            .unwrap();
        fs::write(
            folder.join("photo.jpg.xmp"),
            packet("<r:Rating>5</r:Rating>"),
        )
        .unwrap();
        import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::RescanNonDestructive,
        )
        .unwrap();
        conn.execute("UPDATE axmp_imports SET dirty=0 WHERE file_id=1", [])
            .unwrap(); // simulate an unedited empty field
        assert!(
            !import_xmp_for_file_with_conn(
                1,
                media.to_str().unwrap(),
                &conn,
                XmpImportMode::RescanNonDestructive
            )
            .unwrap()
        );
        assert!(
            import_xmp_for_file_with_conn(
                1,
                media.to_str().unwrap(),
                &conn,
                XmpImportMode::RefreshNonDestructive
            )
            .unwrap()
        );
        conn.execute("UPDATE afiles SET rating=0 WHERE id=1", [])
            .unwrap();
        import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::RefreshNonDestructive,
        )
        .unwrap();
        assert_eq!(
            conn.query_row("SELECT rating FROM afiles WHERE id=1", [], |r| r
                .get::<_, i32>(0))
                .unwrap(),
            0
        );
        conn.execute("DELETE FROM afile_tags WHERE file_id=1", [])
            .unwrap();
        conn.execute("UPDATE afiles SET comments=NULL WHERE id=1", [])
            .unwrap();
        fs::write(folder.join("photo.jpg.xmp"), packet("<d:subject><rdf:Bag><rdf:li>external</rdf:li></rdf:Bag></d:subject><d:description>external</d:description>")).unwrap();
        import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::RefreshNonDestructive,
        )
        .unwrap();
        assert_eq!(
            conn.query_row("SELECT count(*) FROM afile_tags WHERE file_id=1", [], |r| r
                .get::<_, i32>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            conn.query_row("SELECT comments FROM afiles WHERE id=1", [], |r| r
                .get::<_, Option<String>>(0))
                .unwrap(),
            None
        );
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn external_change_or_concurrent_creation_is_not_overwritten() {
        let (_conn, folder, _) = fixture();
        let dest = folder.join("test.xmp");
        let temp = folder.join("staged.tmp");
        fs::write(&dest, b"external change").unwrap();
        fs::write(&temp, b"new export").unwrap();
        assert!(publish(&temp, &dest, Some(b"old snapshot")).is_err());
        assert!(publish(&temp, &dest, None).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"external change");
        assert!(publish(&temp, &dest, Some(b"external change")).is_ok());
        assert_eq!(fs::read(&dest).unwrap(), b"new export");
        fs::remove_dir_all(folder).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn sidecar_symlink_is_rejected_without_touching_target() {
        let (conn, folder, _) = fixture();
        let target = folder.join("target.xml");
        fs::write(&target, packet("")).unwrap();
        std::os::unix::fs::symlink(&target, folder.join("photo.jpg.xmp")).unwrap();
        assert_eq!(save_batch(&conn, &[1]).failures.len(), 1);
        assert_eq!(fs::read_to_string(&target).unwrap(), packet(""));
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn legacy_auto_write_schema_is_removed_without_losing_local_values() {
        let (conn, folder, _) = fixture();
        conn.execute_batch("CREATE TABLE axmp_write_control(id INTEGER PRIMARY KEY,enabled INTEGER);INSERT INTO axmp_write_control VALUES(1,1);
            CREATE TABLE axmp_writes(file_id INTEGER PRIMARY KEY,mask INTEGER,revision INTEGER,error TEXT);INSERT INTO axmp_writes VALUES(1,15,1,NULL);
            CREATE TRIGGER axmp_write_rating AFTER UPDATE OF rating ON afiles BEGIN INSERT OR REPLACE INTO axmp_writes VALUES(NEW.id,1,1,NULL);END;").unwrap();
        initialize(&conn).unwrap();
        initialize(&conn).unwrap();
        let legacy:i64=conn.query_row("SELECT count(*) FROM sqlite_master WHERE name IN ('axmp_write_control','axmp_writes','axmp_write_rating')",[],|r|r.get(0)).unwrap();
        assert_eq!(legacy, 0);
        conn.execute("UPDATE afiles SET rating=5 WHERE id=1", [])
            .unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT dirty & 1 FROM axmp_imports WHERE file_id=1",
                [],
                |r| r.get::<_, i32>(0)
            )
            .unwrap(),
            1
        );
        assert!(!folder.join("photo.jpg.xmp").exists());
        assert_eq!(save_batch(&conn, &[1]).saved_ids, vec![1]);
        assert_eq!(
            read_xmp_file(&folder.join("photo.jpg.xmp")).unwrap().rating,
            Some(5)
        );
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn independent_exiftool_reads_exported_values() {
        if std::env::var("LAP_TEST_EXIFTOOL").as_deref() != Ok("1") {
            return;
        }
        let (conn, folder, _) = fixture();
        assert_eq!(save_batch(&conn, &[1]).saved_ids, vec![1]);
        let result = std::process::Command::new("exiftool")
            .args(["-s3", "-Rating", "-Subject", "-Description"])
            .arg(folder.join("photo.jpg.xmp"))
            .output()
            .expect("ExifTool required with LAP_TEST_EXIFTOOL=1");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            String::from_utf8(result.stdout)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            vec!["4", "旅行, travel & <test>", "local caption"]
        );
        for (rating, flag, exported_rating, pick) in [
            (4, 1, "4", "1"), (4, 2, "4", "-1"), (4, 0, "4", "0"),
            (0, 2, "-1", "-1"), (0, 0, "0", "0"),
        ] {
            conn.execute("UPDATE afiles SET rating=?1,culling_flag=?2 WHERE id=1", [rating, flag])
                .unwrap();
            assert_eq!(save_batch(&conn, &[1]).saved_ids, vec![1]);
            let actual = std::process::Command::new("exiftool")
                .args(["-s3", "-n", "-XMP-xmp:Rating", "-XMP-xmpDM:Pick"])
                .arg(folder.join("photo.jpg.xmp"))
                .output()
                .unwrap();
            assert!(actual.status.success());
            assert_eq!(
                String::from_utf8(actual.stdout)
                    .unwrap()
                    .lines()
                    .collect::<Vec<_>>(),
                vec![exported_rating, pick]
            );
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn culling_and_stars_round_trip_for_every_combination() {
        let legacy = format!(
            "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:m=\"{NS_XMP_DM}\" xmlns:r=\"{NS_XMP}\" xmlns:dt=\"{NS_DARKTABLE}\" r:Rating=\"-1\" r:Label=\"Reject\" m:pick=\"-1\" m:good=\"False\" dt:rejected=\"1\"><m:good>False</m:good><r:Label>Pick</r:Label></rdf:Description></rdf:RDF>"
        );
        for rating in 0..=5 {
            for flag in 0..=2 {
                let exported_rating = if rating == 0 && flag == 2 { -1 } else { rating };
                for mask in [ALL, CatalogField::Rating.mask(), CatalogField::Culling.mask()] {
                    let output = merge_with_culling(&legacy, rating, flag, &[], "", mask).unwrap();
                    assert!(output.contains(&format!(">{exported_rating}</xmp:Rating>")));
                }
                let output = merge_with_culling(&legacy, rating, flag, &[], "", ALL).unwrap();
                let parsed = parse_xmp_str(&output).unwrap();
                assert_eq!(parsed.rating, Some(rating));
                assert_eq!(parsed.culling_flag, Some(flag));
                assert!(!output.contains("<r:Label>Pick</r:Label>"));
                assert!(!output.contains("r:Label=\"Reject\""));
                let bytes = crate::metadata::embedded::tests::jpeg_with_xmp_packet(output.as_bytes());
                let path = std::env::temp_dir().join(format!(
                    "lap-culling-roundtrip-{}-{}.jpg",
                    std::process::id(),
                    SERIAL.fetch_add(1, Ordering::Relaxed)
                ));
                fs::write(&path, bytes).unwrap();
                let embedded = crate::metadata::embedded::read(&path).organization;
                assert_eq!(embedded.rating, Some(rating));
                assert_eq!(embedded.culling_flag, Some(flag));
                fs::remove_file(path).unwrap();
                if flag == 0 {
                    assert!(!output.contains("<xmpDM:good>"));
                }
            }
        }
        // A genuine color label is not a culling property.
        let output =
            merge_with_culling(&packet("<r:Label>Red</r:Label>"), 4, 1, &[], "", ALL).unwrap();
        assert!(output.contains("<r:Label>Red</r:Label>"));
    }

    #[test]
    fn unflagged_export_omits_pick_so_darktable_reject_imports_back() {
        let fresh = format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{NS_RDF}\"></rdf:RDF></x:xmpmeta>"
        );
        let unflagged = merge_with_culling(&fresh, 0, 0, &["Travel".into()], "", ALL).unwrap();
        assert!(unflagged.contains(">0</xmp:Rating>"));
        assert!(!unflagged.contains("xmpDM:pick"));
        // Simulating darktable marking the image Rejected only updates xmp:Rating to -1.
        let darktable_rejected = unflagged.replace(">0</xmp:Rating>", ">-1</xmp:Rating>");
        let parsed = parse_xmp_str(&darktable_rejected).unwrap();
        assert_eq!(parsed.rating, Some(0));
        assert_eq!(parsed.culling_flag, Some(2));
        // Once a culling flag was written, unflagging still writes xmpDM:pick=0 explicitly.
        let flagged = merge_with_culling(&unflagged, 0, 1, &["Travel".into()], "", ALL).unwrap();
        assert!(flagged.contains(">1</xmpDM:pick>"));
        let cleared = merge_with_culling(&flagged, 0, 0, &["Travel".into()], "", ALL).unwrap();
        assert!(cleared.contains(">0</xmpDM:pick>"));
        assert_eq!(parse_xmp_str(&cleared).unwrap().culling_flag, Some(0));
    }

    #[test]
    fn darktable_roundtrip_handles_dates_internal_tags_and_culling() {
        let dt_xml = format!(
            concat!(
                "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">",
                "<rdf:RDF xmlns:rdf=\"{NS_RDF}\">",
                "<rdf:Description rdf:about=\"\" xmlns:exif=\"{NS_EXIF}\" xmlns:xmp=\"{NS_XMP}\" ",
                "xmlns:lr=\"{NS_LR}\" xmlns:dc=\"{NS_DC}\" xmlns:darktable=\"{NS_DARKTABLE}\" ",
                "exif:DateTimeOriginal=\"2024:06:15 14:30:00.000\" xmp:Rating=\"0\" darktable:xmp_version=\"5\">",
                "<dc:subject><rdf:Bag><rdf:li>darktable</rdf:li></rdf:Bag></dc:subject>",
                "<lr:hierarchicalSubject><rdf:Bag><rdf:li>darktable|changed</rdf:li><rdf:li>darktable|style|film</rdf:li></rdf:Bag></lr:hierarchicalSubject>",
                "<darktable:history><rdf:Seq/></darktable:history>",
                "</rdf:Description></rdf:RDF></x:xmpmeta>"
            ),
            NS_RDF = NS_RDF,
            NS_EXIF = NS_EXIF,
            NS_XMP = NS_XMP,
            NS_LR = schema::NS_LR,
            NS_DC = NS_DC,
            NS_DARKTABLE = NS_DARKTABLE,
        );
        // 1. darktable 4.0+ fractional-second EXIF date parses, and internal-only tags stay None.
        let (parsed, _, _, date, _, _) = parse_xmp_with_source_text(&dt_xml).unwrap();
        assert!(date.is_some());
        assert_eq!(parsed.tags, None);

        // 2. Lap Pick -> darktable Reject (Rating="-1") overrides stale xmpDM:pick="1".
        let saved = merge_with_culling(&dt_xml, 0, 1, &["Travel".into()], "", ALL).unwrap();
        assert!(saved.contains("<darktable:history><rdf:Seq/></darktable:history>"));
        let dt_rejected = saved.replace(">0</xmp:Rating>", ">-1</xmp:Rating>");
        assert_eq!(parse_xmp_str(&dt_rejected).unwrap().culling_flag, Some(2));

        // 3. Lap Reject -> darktable un-reject (Rating="0") clears stale xmpDM:pick="-1".
        let lap_rejected = merge_with_culling(&dt_xml, 0, 2, &[], "", ALL).unwrap();
        let dt_unrejected = lap_rejected.replace(">-1</xmp:Rating>", ">0</xmp:Rating>");
        assert_eq!(parse_xmp_str(&dt_unrejected).unwrap().culling_flag, Some(0));

        // Starred reject (rating=3, culling=2) still stays rejected.
        let starred_rejected = merge_with_culling(&dt_xml, 3, 2, &[], "", ALL).unwrap();
        assert_eq!(parse_xmp_str(&starred_rejected).unwrap().rating, Some(3));
        assert_eq!(parse_xmp_str(&starred_rejected).unwrap().culling_flag, Some(2));
    }

    #[test]
    fn clearing_embedded_reject_writes_explicit_unflagged_pick_to_new_sidecar() {
        let (conn, folder, media) = fixture();
        let embedded_xml = format!(
            "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:xmpDM=\"{NS_XMP_DM}\" xmpDM:pick=\"-1\"/></rdf:RDF>"
        );
        fs::write(
            &media,
            crate::metadata::embedded::tests::jpeg_with_xmp_packet(embedded_xml.as_bytes()),
        )
        .unwrap();
        import_xmp_for_file_with_conn(1, media.to_str().unwrap(), &conn, XmpImportMode::InitialScan)
            .unwrap();
        assert_eq!(
            conn.query_row("SELECT culling_flag FROM afiles WHERE id=1", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            2
        );
        // User explicitly clears the embedded reject, then exports a brand-new sidecar.
        conn.execute("UPDATE afiles SET culling_flag=0 WHERE id=1", []).unwrap();
        assert_eq!(save_batch(&conn, &[1]).saved_ids, vec![1]);
        let sidecar = folder.join("photo.jpg.xmp");
        let xml = fs::read_to_string(&sidecar).unwrap();
        assert!(xml.contains(">0</xmpDM:pick>"));
        // Re-importing into a fresh catalog row must honor the sidecar's explicit unflag over embedded reject.
        conn.execute("DELETE FROM axmp_imports WHERE file_id=1", []).unwrap();
        import_xmp_for_file_with_conn(1, media.to_str().unwrap(), &conn, XmpImportMode::InitialScan)
            .unwrap();
        assert_eq!(
            conn.query_row("SELECT culling_flag FROM afiles WHERE id=1", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            0
        );
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn culling_manual_export_and_local_unflag_are_protected() {
        let (conn, folder, media) = fixture();
        for flag in [1, 2, 0] {
            conn.execute("UPDATE afiles SET culling_flag=?1 WHERE id=1", [flag])
                .unwrap();
            assert_eq!(save_batch(&conn, &[1]).saved_ids, vec![1]);
            let parsed = read_xmp_file(&folder.join("photo.jpg.xmp")).unwrap();
            assert_eq!(parsed.culling_flag, Some(flag));
            assert_eq!(parsed.rating, Some(4));
            // Even a rating-only edit must retain the current flag.
            conn.execute("UPDATE afiles SET rating=3 WHERE id=1", [])
                .unwrap();
            assert_eq!(save_batch(&conn, &[1]).saved_ids, vec![1]);
            assert_eq!(
                read_xmp_file(&folder.join("photo.jpg.xmp"))
                    .unwrap()
                    .culling_flag,
                Some(flag)
            );
            conn.execute("UPDATE afiles SET rating=4 WHERE id=1", [])
                .unwrap();
            save_batch(&conn, &[1]);
        }
        fs::write(
            folder.join("photo.jpg.xmp"),
            packet("<r:Rating>-1</r:Rating>"),
        )
        .unwrap();
        import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::RefreshNonDestructive,
        )
        .unwrap();
        assert_eq!(
            conn.query_row("SELECT culling_flag FROM afiles WHERE id=1", [], |r| r
                .get::<_, i32>(0))
                .unwrap(),
            0
        );

        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn empty_description_alt_can_be_updated() {
        for alt in ["<rdf:Alt/>", "<rdf:Alt />", "<rdf:Alt></rdf:Alt>"] {
            let xml = packet(&format!("<d:description>{alt}</d:description>"));
            let output = merge_with_culling(&xml, 4, 1, &[], "new caption", ALL).unwrap();
            let parsed = parse_xmp_str(&output).unwrap();
            assert_eq!(parsed.description.as_deref(), Some("new caption"));
            assert_eq!(parsed.rating, Some(4));
            assert_eq!(parsed.culling_flag, Some(1));
        }
    }

    #[test]
    fn previous_import_version_backfills_culling_once() {
        let (conn, folder, media) = fixture();
        let xml = format!(
            "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:dm=\"{NS_XMP_DM}\" dm:pick=\"1\"/></rdf:RDF>"
        );
        fs::write(
            &media,
            crate::metadata::embedded::tests::jpeg_with_xmp_packet(xml.as_bytes()),
        )
        .unwrap();
        let info = fs::metadata(&media).unwrap();
        let old = format!(
            "embedded-v1:{}:{:?}:{}:None:None",
            media.display(),
            info.modified().ok(),
            info.len()
        );
        conn.execute(
            "INSERT INTO axmp_imports(file_id,fingerprint,dirty) VALUES(1,?1,0)",
            [&old],
        )
        .unwrap();
        assert!(
            import_xmp_for_file_with_conn(
                1,
                media.to_str().unwrap(),
                &conn,
                XmpImportMode::RescanNonDestructive
            )
            .unwrap()
        );
        assert_eq!(
            conn.query_row("SELECT culling_flag FROM afiles WHERE id=1", [], |r| r
                .get::<_, i32>(0))
                .unwrap(),
            1
        );
        assert!(
            !import_xmp_for_file_with_conn(
                1,
                media.to_str().unwrap(),
                &conn,
                XmpImportMode::RescanNonDestructive
            )
            .unwrap()
        );
        // Even an old-version import must preserve an explicit local unflag.
        conn.execute("UPDATE afiles SET culling_flag=0 WHERE id=1", [])
            .unwrap();
        conn.execute(
            "UPDATE axmp_imports SET fingerprint=?1 WHERE file_id=1",
            [&old],
        )
        .unwrap();
        import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::RescanNonDestructive,
        )
        .unwrap();
        assert_eq!(
            conn.query_row("SELECT culling_flag FROM afiles WHERE id=1", [], |r| r
                .get::<_, i32>(0))
                .unwrap(),
            0
        );
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn new_sidecar_is_published_by_exclusive_rename() {
        let (_conn, folder, _) = fixture();
        let temp = folder.join("staged.tmp");
        let dest = folder.join("new.xmp");
        fs::write(&temp, b"complete packet").unwrap();
        publish(&temp, &dest, None).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"complete packet");
        assert!(
            !temp.exists(),
            "rename must move the file, not create a hard link"
        );
        fs::write(&temp, b"concurrent packet").unwrap();
        assert!(publish(&temp, &dest, None).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"complete packet");
        assert_eq!(fs::read(&temp).unwrap(), b"concurrent packet");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn sidecar_flag_precedence_and_namespace_aliases() {
        let (conn, folder, media) = fixture();
        let embedded = format!(
            "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:xmpDM=\"{NS_XMP_DM}\" xmpDM:pick=\"1\"/></rdf:RDF>"
        );
        fs::write(
            &media,
            crate::metadata::embedded::tests::jpeg_with_xmp_packet(embedded.as_bytes()),
        )
        .unwrap();
        let sidecar = format!(
            "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:alias=\"{NS_XMP_DM}\" alias:pick=\"-1\"/></rdf:RDF>"
        );
        fs::write(folder.join("photo.jpg.xmp"), sidecar).unwrap();
        import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::InitialScan,
        )
        .unwrap();
        assert_eq!(
            conn.query_row("SELECT culling_flag FROM afiles WHERE id=1", [], |r| r
                .get::<_, i32>(0))
                .unwrap(),
            2
        );

        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn cleared_tags_do_not_reappear_from_preserved_hierarchy() {
        let xml = format!(
            "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:lr=\"{NS_LR}\"><lr:hierarchicalSubject><rdf:Bag><rdf:li>Places|Paris</rdf:li></rdf:Bag></lr:hierarchicalSubject></rdf:Description></rdf:RDF>"
        );
        let output = merge_with_culling(&xml, 0, 0, &[], "", ALL).unwrap();
        assert_eq!(parse_xmp_str(&output).unwrap().tags, Some(vec![]));
    }
    #[test]
    fn existing_acdsee_attributes_and_elements_follow_replacements_and_clears() {
        let categories = escape(r#"<Categories><Category Assigned="0">Places<Category Assigned="1">Paris</Category></Category></Categories>"#);
        for description in [
            format!("<rdf:Description xmlns:a=\"{NS_ACDSEE}\" a:categories=\"{categories}\"/>"),
            format!("<rdf:Description xmlns:a=\"{NS_ACDSEE}\"><a:categories>{categories}</a:categories></rdf:Description>"),
        ] {
            let xml = format!("<rdf:RDF xmlns:rdf=\"{NS_RDF}\">{description}</rdf:RDF>");
            let cleared = merge_with_paths(&xml, 0, 0, false, &[], Some(&[]), "", 8, &[], false).unwrap();
            assert_eq!(parse_xmp_str(&cleared).unwrap().tags, Some(vec![]));
            let paths = vec!["Places|Rome".into()];
            let replaced = merge_with_paths(&xml, 0, 0, false, &["Rome".into()], Some(&paths), "", 8, &[], false).unwrap();
            assert_eq!(parse_xmp_str(&replaced).unwrap().hierarchical_tags, Some(paths));
            assert!(!replaced.contains("Paris"));
        }
    }
    #[test]
    fn packet_readonly_marker_is_not_caption_text() {
        let xml = format!(
            "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:dc=\"{NS_DC}\"><dc:description><![CDATA[end=\"r\"]]></dc:description></rdf:Description></rdf:RDF>"
        );
        assert!(merge_with_culling(&xml, 3, 0, &[], "", 1).is_ok());
        for ending in ["end='r'", "end = \"r\""] {
            assert!(
                merge_with_culling(&format!("{xml}<?xpacket {ending}?>"), 3, 0, &[], "", 1)
                    .is_err()
            );
        }
    }
    #[test]
    fn all_keyword_stores_follow_replacements_and_clears() {
        for shorthand in [true, false] {
            let properties = if shorthand {
                "l:hierarchicalSubject=\"old\" k:TagsList=\"old\""
            } else {
                ""
            };
            let body = if shorthand {
                ""
            } else {
                "<l:hierarchicalSubject><rdf:Bag><rdf:li>old</rdf:li></rdf:Bag></l:hierarchicalSubject><k:TagsList><rdf:Seq><rdf:li>old</rdf:li></rdf:Seq></k:TagsList>"
            };
            let xml = format!(
                "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:l=\"{NS_LR}\" xmlns:k=\"{NS_DIGIKAM}\" {properties}>{body}</rdf:Description></rdf:RDF>"
            );
            for tags in [vec!["new & tag".to_string()], vec![]] {
                let merged = merge_with_culling(&xml, 0, 0, &tags, "", 8).unwrap();
                assert!(!merged.contains("old"));
                assert_eq!(parse_xmp_str(&merged).unwrap().tags, Some(tags));
                assert!(merged.contains("lr:hierarchicalSubject"));
                assert!(merged.contains("digiKam:TagsList"));
            }
            let rating_only = merge_with_culling(&xml, 4, 0, &[], "", 1).unwrap();
            assert!(rating_only.contains("old"));
        }
    }
    #[test]
    fn unmanaged_shorthand_attributes_survive_repeated_exports() {
        let xml = format!(
            "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:xmp=\"{NS_XMP}\" xmlns:c=\"urn:custom?a=1&amp;b=2\" xmp:Rating=\"2\" c:value=\"A &amp; B &lt;C&gt; &quot;D&quot; &apos;E&apos; 照片\"/></rdf:RDF>"
        );
        let mut merged = xml;
        for _ in 0..3 {
            merged = merge_with_culling(&merged, 4, 0, &[], "", ALL).unwrap();
            let root = parse_xml(&merged).unwrap();
            let mut props = Vec::new();
            collect_properties(&root, &mut props);
            assert_eq!(
                props.iter().find(|n| n.name == "value").unwrap().value(),
                "A & B <C> \"D\" 'E' 照片"
            );
            assert!(!merged.contains("&amp;amp;"));
            assert!(merged.contains("xmlns:c=\"urn:custom?a=1&amp;b=2\""));
        }
    }
    #[test]
    fn darktable_compatibility_is_updated_only_when_present() {
        let base = format!("<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description/></rdf:RDF>");
        assert!(
            !merge_with_culling(&base, 0, 2, &[], "", ALL)
                .unwrap()
                .contains("<darktable:rejected>")
        );
        for property in ["d:rejected=\"1\"", ""] {
            let body = if property.is_empty() {
                "<d:rejected>1</d:rejected>"
            } else {
                ""
            };
            let xml = format!(
                "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:d=\"{NS_DARKTABLE}\" {property}>{body}</rdf:Description></rdf:RDF>"
            );
            let merged = merge_with_culling(&xml, 0, 0, &[], "", ALL).unwrap();
            assert!(merged.contains("<darktable:rejected>0</darktable:rejected>"));
            assert_eq!(parse_xmp_str(&merged).unwrap().culling_flag, Some(0));
        }
    }
    #[test]
    fn extended_values_override_same_standard_property() {
        let packet = |pick| {
            format!(
                "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:d=\"{NS_XMP_DM}\" d:pick=\"{pick}\"/></rdf:RDF>"
            )
        };
        assert_eq!(culling_from_packets(&[packet(-1), packet(1)]), Some(1));
        assert_eq!(culling_from_packets(&[packet(1), packet(0)]), Some(0));
    }
    #[test]
    fn empty_description_is_removed_but_custom_attributes_survive() {
        for (attr, expected) in [("", 1), ("c:x=\"keep\"", 2)] {
            let xml = format!(
                "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:xmp=\"{NS_XMP}\" xmlns:c=\"urn:custom\" xmp:Rating=\"2\" {attr}/></rdf:RDF>"
            );
            let merged = merge_with_culling(&xml, 4, 0, &[], "", ALL).unwrap();
            assert_eq!(merged.matches("<rdf:Description").count(), expected);
            if expected == 2 {
                assert!(merged.contains("c:x=\"keep\""));
            }
        }
    }

    #[test]
    fn export_index_updates_publications_and_checks_shared_stems() {
        let (_, dir, _) = fixture();
        fs::write(dir.join("pair.CR2"), b"raw").unwrap();
        fs::write(dir.join("pair.JPG"), b"jpeg").unwrap();
        fs::write(dir.join("pair.xmp"), packet("")).unwrap();
        let mut cache = ExportIndex::default();
        assert_eq!(
            destination(&dir.join("pair.CR2"), &mut cache).unwrap(),
            ExportDestination {
                target: dir.join("pair.CR2.xmp"),
                seed: Some(dir.join("pair.xmp")),
            }
        );
        let specific = dir.join("pair.CR2.XMP");
        fs::write(&specific, packet("")).unwrap();
        cache.published(&specific);
        assert_eq!(
            destination(&dir.join("pair.CR2"), &mut cache).unwrap(),
            ExportDestination {
                target: specific,
                seed: None,
            }
        );
        let media = dir.join("new.jpg");
        fs::write(&media, b"jpeg").unwrap();
        // Non-media sidecars (e.g. RawTherapee .pp3) must not count as shared media owners.
        fs::write(dir.join("new.pp3"), b"profile").unwrap();
        let new_sidecar = destination(&media, &mut cache).unwrap().target;
        fs::write(&new_sidecar, packet("")).unwrap();
        cache.published(&new_sidecar);
        assert_eq!(destination(&media, &mut cache).unwrap().target, new_sidecar);
        // A fresh batch must see filesystem changes made after the last batch.
        fs::remove_file(&new_sidecar).unwrap();
        let replacement = dir.join("new.xmp");
        fs::write(&replacement, packet("")).unwrap();
        assert_eq!(
            destination(&media, &mut ExportIndex::default()).unwrap(),
            ExportDestination {
                target: replacement,
                seed: None,
            }
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nested_resource_tags_are_not_photo_keywords() {
        let xml = format!(
            "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:dc=\"{NS_DC}\" xmlns:c=\"urn:custom\"><dc:subject><rdf:Bag><rdf:li>photo</rdf:li></rdf:Bag></dc:subject><c:resource><rdf:Description rdf:about=\"urn:other\"><dc:subject><rdf:Bag><rdf:li>resource</rdf:li></rdf:Bag></dc:subject></rdf:Description></c:resource></rdf:Description></rdf:RDF>"
        );
        let merged = merge_with_culling(&xml, 0, 0, &[], "", ALL).unwrap();
        assert!(merged.contains("<rdf:li>resource</rdf:li>"));
        assert_eq!(parse_xmp_str(&merged).unwrap().tags, Some(vec![]));
    }

    #[test]
    fn refresh_index_is_shared_across_requests_and_bound_to_library() {
        let (_, dir, media) = fixture();
        let id = begin_refresh_batch("test-library".into()).unwrap();
        {
            let _scope = refresh_index_scope(Some(id), "test-library").unwrap();
            assert!(find_xmp_sidecar(&media).is_none());
        }
        let sidecar = dir.join("new-sidecar.xmp");
        fs::write(&sidecar, packet("")).unwrap();
        // Inspect reuse after a different request enters on a fresh worker thread.
        std::thread::spawn(move || {
            let _scope = refresh_index_scope(Some(id), "test-library").unwrap();
            let index = REFRESH_INDEX.with(|v| v.borrow().clone().unwrap());
            assert_eq!(index.lock().unwrap().0.len(), 1);
        })
        .join()
        .unwrap();
        assert!(refresh_index_scope(Some(id), "other-library").is_err());
        end_refresh_batch(id);
        assert!(refresh_index_scope(Some(id), "test-library").is_err());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn hierarchical_catalog_export_roundtrips_without_flat_duplicates_or_group_names() {
        let (conn,dir,media)=fixture();
        conn.execute("DELETE FROM afile_tags",[]).unwrap();
        let xml=packet("<d:subject><rdf:Bag><rdf:li>Paris</rdf:li></rdf:Bag></d:subject><lr:hierarchicalSubject xmlns:lr=\"http://ns.adobe.com/lightroom/1.0/\"><rdf:Bag><rdf:li>Places|France|Paris</rdf:li><rdf:li>Clients|Paris</rdf:li></rdf:Bag></lr:hierarchicalSubject><digiKam:TagsList xmlns:digiKam=\"http://www.digikam.org/ns/1.0/\"><rdf:Seq><rdf:li>Places/France/Paris</rdf:li><rdf:li>Clients/Paris</rdf:li></rdf:Seq></digiKam:TagsList>");
        let meta=parse_xmp_str(&xml).unwrap();
        apply_xmp_metadata_to_db(1,&meta,&conn,XmpImportMode::InitialScan).unwrap();
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM afile_tags WHERE file_id=1",[],|r|r.get::<_,i64>(0)).unwrap(),2);
        assert_eq!(crate::t_tags::find(&conn,"Paris",None).unwrap(),None);
        fs::write(media.with_extension("xmp"), &xml).unwrap();
        let result=save_batch(&conn,&[1]);
        assert_eq!(result.saved_ids,vec![1]);
        assert!(result.failures.is_empty());
        let output=fs::read_to_string(find_xmp_sidecar(&media).unwrap()).unwrap();
        assert!(output.contains("<rdf:li>Places/France/Paris</rdf:li>"));
        assert!(output.contains("<rdf:li>Places|France|Paris</rdf:li>"));
        let reread=parse_xmp_str(&output).unwrap();
        assert_eq!(reread.hierarchical_tags,Some(vec!["Clients|Paris".into(),"Places|France|Paris".into()]));
        conn.execute("INSERT INTO afiles(id) VALUES(2)",[]).unwrap();
        apply_xmp_metadata_to_db(2,&reread,&conn,XmpImportMode::InitialScan).unwrap();
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM afile_tags WHERE file_id=2",[],|r|r.get::<_,i64>(0)).unwrap(),2);
        let country=crate::t_tags::find(&conn,"France",crate::t_tags::find(&conn,"Places",None).unwrap()).unwrap().unwrap();
        conn.execute("UPDATE atags SET name='French places' WHERE id=?1",[country]).unwrap();
        conn.execute("INSERT INTO afiles(id) VALUES(3)",[]).unwrap();
        apply_xmp_metadata_to_db(3,&meta,&conn,XmpImportMode::InitialScan).unwrap();
        let (_,paths)=crate::t_tags::keywords_for_file(&conn,3).unwrap();
        assert!(paths.contains(&"Places|French places|Paris".to_string()));
        assert!(crate::t_tags::find(&conn,"France",crate::t_tags::find(&conn,"Places",None).unwrap()).unwrap().is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn acdsee_only_tags_and_cross_source_paths_share_the_same_nodes() {
        let (conn, dir, _) = fixture();
        conn.execute("DELETE FROM afile_tags", []).unwrap();
        let categories = r#"<Categories><Category Assigned="0">Places<Category Assigned="1">Paris</Category><Category Assigned="0">Unused</Category></Category></Categories>"#;
        let property = format!(
            "<a:categories xmlns:a=\"{NS_ACDSEE}\">{}</a:categories>",
            escape(categories)
        );
        let meta = parse_xmp_str(&packet(&property)).unwrap();
        apply_xmp_metadata_to_db(1, &meta, &conn, XmpImportMode::InitialScan).unwrap();
        assert_eq!(
            crate::t_tags::keywords_for_file(&conn, 1).unwrap(),
            (vec!["Paris".into()], vec!["Places|Paris".into()])
        );
        assert!(crate::t_tags::find(&conn, "Unused", None)
            .unwrap()
            .is_none());
        let combined = packet(&format!("{property}<lr:hierarchicalSubject xmlns:lr=\"{NS_LR}\"><rdf:Bag><rdf:li>Places|Paris</rdf:li></rdf:Bag></lr:hierarchicalSubject><k:TagsList xmlns:k=\"{NS_DIGIKAM}\"><rdf:Seq><rdf:li>Places/Paris</rdf:li></rdf:Seq></k:TagsList>"));
        let combined = parse_xmp_str(&combined).unwrap();
        conn.execute("INSERT INTO afiles(id) VALUES(2)", [])
            .unwrap();
        for _ in 0..2 {
            apply_xmp_metadata_to_db(2, &combined, &conn, XmpImportMode::InitialScan).unwrap();
            assert_eq!(
                crate::t_tags::keywords_for_file(&conn, 2).unwrap(),
                crate::t_tags::keywords_for_file(&conn, 1).unwrap()
            );
            assert_eq!(
                conn.query_row("SELECT COUNT(*) FROM afile_tags WHERE file_id=2", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                1
            );
        }
        let broken = packet(&format!("<a:categories xmlns:a=\"{NS_ACDSEE}\">&lt;Categories&gt;</a:categories><d:subject><rdf:Bag><rdf:li>Keep</rdf:li></rdf:Bag></d:subject>"));
        let parsed = parse_xmp_str(&broken).unwrap();
        assert_eq!(parsed.tags, Some(vec!["Keep".into()]));
        assert!(parsed.hierarchical_tags.is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tag_lookup_uses_nocase_index() {
        let (conn, dir, _) = fixture();
        let plan: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN SELECT id FROM atags WHERE name=?1 COLLATE NOCASE",
                ["tag"],
                |r| r.get(3),
            )
            .unwrap();
        assert!(
            plan.contains("SEARCH") && plan.contains("idx_atags_name_nocase"),
            "{plan}"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn favorite_namespace_boolean_and_independence() {
        for (value, expected) in [
            ("True", Some(true)),
            ("false", Some(false)),
            ("1", Some(true)),
            ("0", Some(false)),
            ("", None),
            ("yes", None),
        ] {
            let xml = format!(
                "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:own=\"{NS_LAP}\" own:Favorite=\"{value}\"/></rdf:RDF>"
            );
            assert_eq!(parse_xmp_str(&xml).unwrap().favorite, expected);
            let element = format!(
                "<rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:own=\"{NS_LAP}\"><own:Favorite>{value}</own:Favorite></rdf:Description></rdf:RDF>"
            );
            assert_eq!(parse_xmp_str(&element).unwrap().favorite, expected);
        }
        let xml = packet(
            "<r:Rating>5</r:Rating><r:Label>Favorite</r:Label><d:subject><rdf:Bag><rdf:li>Favorite</rdf:li></rdf:Bag></d:subject><xmpDM:pick xmlns:xmpDM=\"http://ns.adobe.com/xmp/1.0/DynamicMedia/\">1</xmpDM:pick><lap:Favorite xmlns:lap=\"urn:spoof\">True</lap:Favorite>",
        );
        assert_eq!(parse_xmp_str(&xml).unwrap().favorite, None);
        let standard = packet(&format!(
            "<l:Favorite xmlns:l=\"{NS_LAP}\">True</l:Favorite>"
        ));
        let extended = packet(&format!(
            "<l:Favorite xmlns:l=\"{NS_LAP}\">False</l:Favorite>"
        ));
        assert_eq!(flags_from_packets(&[standard, extended]).1, Some(false));
    }

    #[test]
    fn favorite_export_roundtrip_and_local_unfavorite_protection() {
        let (conn, dir, media) = fixture();
        for favorite in [true, false, true] {
            conn.execute("UPDATE afiles SET is_favorite=?1 WHERE id=1", [favorite])
                .unwrap();
            assert_eq!(save_batch(&conn, &[1]).saved_ids, vec![1]);
            let meta = read_xmp_file(&dir.join("photo.jpg.xmp")).unwrap();
            assert_eq!(meta.favorite, Some(favorite));
            assert_eq!(meta.rating, Some(4));
            if std::env::var("LAP_TEST_EXIFTOOL").as_deref() == Ok("1") {
                let output = std::process::Command::new("exiftool")
                    .args(["-s3", "-Favorite"])
                    .arg(dir.join("photo.jpg.xmp"))
                    .output()
                    .expect("ExifTool required for independent verification");
                assert!(output.status.success());
                assert_eq!(
                    String::from_utf8(output.stdout).unwrap().trim(),
                    if favorite { "True" } else { "False" }
                );
            }
            // Saving does not clear the local-edit protection bit.
            let dirty: i32 = conn
                .query_row("SELECT dirty FROM axmp_imports WHERE file_id=1", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_ne!(dirty & 16, 0);
        }
        conn.execute("UPDATE afiles SET is_favorite=0 WHERE id=1", [])
            .unwrap();
        import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::RefreshNonDestructive,
        )
        .unwrap();
        assert!(
            !conn
                .query_row("SELECT is_favorite FROM afiles WHERE id=1", [], |r| r
                    .get::<_, bool>(0))
                .unwrap()
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tag_tree_upgrade_reimports_unchanged_sources_once_and_preserves_local_edits() {
        for dirty in [0, 8] {
            let (conn, dir, media) = fixture();
            let categories = escape(r#"<Categories><Category Assigned="1">Vendor</Category></Categories>"#);
            let xml = packet(&format!("<lr:hierarchicalSubject xmlns:lr=\"{NS_LR}\"><rdf:Bag><rdf:li>Places|Paris</rdf:li></rdf:Bag></lr:hierarchicalSubject><a:categories xmlns:a=\"{NS_ACDSEE}\">{categories}</a:categories>"));
            fs::write(media.with_extension("xmp"), &xml).unwrap();
            let import = || import_xmp_for_file_with_conn(
                1, media.to_str().unwrap(), &conn, XmpImportMode::RescanNonDestructive,
            ).unwrap();
            assert!(import());
            // Simulate the migrated catalog and unchanged v3 source fingerprint.
            conn.execute_batch("DELETE FROM afile_tags; DELETE FROM axmp_tag_paths; DELETE FROM atags;
                INSERT INTO atags(id,name) VALUES(1,'Places|Paris');
                INSERT INTO afile_tags VALUES(1,1);
                UPDATE afiles SET has_tags=1 WHERE id=1;
                ").unwrap();
            conn.execute("UPDATE axmp_imports SET fingerprint=REPLACE(fingerprint,?1,'embedded-v3:') WHERE file_id=1", [schema::IMPORT_PREFIX]).unwrap();
            conn.execute("UPDATE axmp_imports SET dirty=?1 WHERE file_id=1", [dirty]).unwrap();

            assert!(import());
            assert!(!import());
            let (flat, paths) = crate::t_tags::keywords_for_file(&conn, 1).unwrap();
            if dirty == 0 {
                assert_eq!(flat, vec!["Paris", "Vendor"]);
                assert_eq!(paths, vec!["Places|Paris", "Vendor"]);
                assert_eq!(save_batch(&conn, &[1]).saved_ids, vec![1]);
                let output = read_xmp_file(&media.with_extension("xmp")).unwrap();
                assert_eq!(output.hierarchical_tags, Some(paths));
            } else {
                assert_eq!(flat, vec!["Places|Paris"]);
                assert!(paths.is_empty());
                assert_eq!(fs::read_to_string(media.with_extension("xmp")).unwrap(), xml);
            }
            assert_eq!(conn.query_row("SELECT dirty FROM axmp_imports WHERE file_id=1", [], |r| r.get::<_, i32>(0)).unwrap(), dirty);
            assert_eq!(fs::read(&media).unwrap(), b"unchanged-original");
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn favorite_sidecar_false_overrides_embedded_true_and_upgrade_backfills() {
        let (conn, dir, media) = fixture();
        let xml = packet(&format!(
            "<custom:Favorite xmlns:custom=\"{NS_LAP}\">True</custom:Favorite>"
        ));
        fs::write(
            &media,
            crate::metadata::embedded::tests::jpeg_with_xmp_packet(xml.as_bytes()),
        )
        .unwrap();
        let sidecar = dir.join("photo.jpg.xmp");
        fs::write(
            &sidecar,
            packet(&format!(
                "<custom:Favorite xmlns:custom=\"{NS_LAP}\">False</custom:Favorite>"
            )),
        )
        .unwrap();
        import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::InitialScan,
        )
        .unwrap();
        assert!(
            !conn
                .query_row("SELECT is_favorite FROM afiles WHERE id=1", [], |r| r
                    .get::<_, bool>(0))
                .unwrap()
        );
        fs::remove_file(sidecar).unwrap();
        conn.execute("UPDATE axmp_imports SET fingerprint=REPLACE(fingerprint,?1,'embedded-v2:') WHERE file_id=1",[schema::IMPORT_PREFIX]).unwrap();
        assert!(
            import_xmp_for_file_with_conn(
                1,
                media.to_str().unwrap(),
                &conn,
                XmpImportMode::RescanNonDestructive
            )
            .unwrap()
        );
        assert!(
            conn.query_row("SELECT is_favorite FROM afiles WHERE id=1", [], |r| r
                .get::<_, bool>(0))
                .unwrap()
        );
        assert!(
            !import_xmp_for_file_with_conn(
                1,
                media.to_str().unwrap(),
                &conn,
                XmpImportMode::RescanNonDestructive
            )
            .unwrap()
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn favorite_replacement_preserves_unknown_properties_and_absence() {
        let original = packet(&format!(
            "<l:Favorite xmlns:l=\"{NS_LAP}\">True</l:Favorite><crs:Exposure2012>+1</crs:Exposure2012><r:Label>Red</r:Label>"
        ));
        let updated = merge_with_favorite(&original, 0, 0, false, &[], "", 16).unwrap();
        assert_eq!(parse_xmp_str(&updated).unwrap().favorite, Some(false));
        assert!(!updated.contains(">True</l:Favorite>"));
        assert!(updated.contains("<r:Label>Red</r:Label>"));
        assert!(updated.contains("<crs:Exposure2012>+1</crs:Exposure2012>"));
        assert_eq!(
            parse_xmp_str(&merge_with_favorite(&original, 3, 0, false, &[], "", 1).unwrap())
                .unwrap()
                .favorite,
            Some(true)
        );
    }

    #[test]
    fn capture_date_and_gps_export_clear_and_rescan_protection() {
        let folder = std::env::temp_dir().join(format!(
            "lap-xmp-capture-{}",
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&folder).unwrap();
        let media = folder.join("photo.jpg");
        fs::write(&media, b"unchanged-original").unwrap();
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE afolders(id INTEGER PRIMARY KEY,path TEXT);
             INSERT INTO afolders(id) VALUES(1);
             CREATE TABLE afiles(
                 id INTEGER PRIMARY KEY,
                 folder_id INTEGER DEFAULT 1,
                 name TEXT DEFAULT 'photo.jpg',
                 e_title TEXT,e_headline TEXT,e_artist TEXT,e_copyright TEXT,e_software TEXT,
                 is_favorite INTEGER DEFAULT 0,rating INTEGER DEFAULT 0,culling_flag INTEGER DEFAULT 0,
                 comments TEXT,has_tags INTEGER DEFAULT 0,
                 e_date_time TEXT,taken_date INTEGER,
                 gps_latitude REAL,gps_longitude REAL,gps_altitude REAL,
                 geo_name TEXT,geo_admin1 TEXT,geo_admin2 TEXT,geo_cc TEXT
             );
             CREATE TABLE atags(id INTEGER PRIMARY KEY,name TEXT,source TEXT,parent_id INTEGER REFERENCES atags(id) ON DELETE CASCADE);
             CREATE TABLE afile_tags(file_id INTEGER,tag_id INTEGER,UNIQUE(file_id,tag_id));
             INSERT INTO afiles(id,rating,e_date_time,taken_date,gps_latitude,gps_longitude,gps_altitude)
             VALUES(1,4,'2024-06-15 12:34:56',1718454896,35.6762,139.6503,40.5);",
        )
        .unwrap();
        conn.execute(
            "UPDATE afolders SET path=?1 WHERE id=1",
            [folder.to_str().unwrap()],
        )
        .unwrap();
        initialize(&conn).unwrap();
        conn.execute(
            "INSERT INTO axmp_imports(file_id, fingerprint, dirty) VALUES(1, 'init', ?1)
             ON CONFLICT(file_id) DO UPDATE SET dirty = dirty | ?1",
            [schema::CAPTURE_DATE_BIT | schema::GPS_BIT],
        )
        .unwrap();

        assert_eq!(save_batch(&conn, &[1]).saved_ids, vec![1]);
        let sidecar = folder.join("photo.jpg.xmp");
        let xml = fs::read_to_string(&sidecar).unwrap();
        assert!(xml.contains("DateTimeOriginal"));
        assert!(xml.contains("GPSLatitude"));
        assert!(xml.contains("GPSLongitude"));
        assert!(xml.contains("GPSAltitude"));
        let (_, _, parsed_gps, parsed_date, _, _) = parse_xmp_with_source_text(&xml).unwrap();
        assert_eq!(parsed_date, Some(1718454896));
        let gps = parsed_gps.expect("gps parsed back");
        assert!((gps.0 - 35.6762).abs() < 1e-4);
        assert!((gps.1 - 139.6503).abs() < 1e-4);
        assert!((gps.2.unwrap() - 40.5).abs() < 0.01);

        // Dirty bits protect local capture edits against external sidecar updates during rescan/refresh.
        let external = packet(&format!(
            "<r:Rating>4</r:Rating><e:DateTimeOriginal xmlns:e=\"{NS_EXIF}\">2020-01-02T03:04:05Z</e:DateTimeOriginal><e:GPSLatitude xmlns:e=\"{NS_EXIF}\">12,0.0000N</e:GPSLatitude><e:GPSLongitude xmlns:e=\"{NS_EXIF}\">13,0.0000E</e:GPSLongitude>"
        ));
        fs::write(&sidecar, &external).unwrap();
        conn.execute(
            "UPDATE axmp_imports SET dirty=?1 WHERE file_id=1",
            [schema::CAPTURE_DATE_BIT | schema::GPS_BIT],
        )
        .unwrap();
        for mode in [
            XmpImportMode::RescanNonDestructive,
            XmpImportMode::RefreshNonDestructive,
        ] {
            import_xmp_for_file_with_conn(1, media.to_str().unwrap(), &conn, mode).unwrap();
            let (taken, lat): (Option<i64>, Option<f64>) = conn
                .query_row(
                    "SELECT taken_date, gps_latitude FROM afiles WHERE id=1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(taken, Some(1718454896));
            assert!((lat.unwrap() - 35.6762).abs() < 1e-6);
        }

        // Clearing local capture date and GPS removes those tags from XMP on export.
        conn.execute(
            "UPDATE afiles SET e_date_time=NULL, taken_date=NULL, gps_latitude=NULL, gps_longitude=NULL, gps_altitude=NULL WHERE id=1",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE axmp_imports SET dirty = dirty | ?1 WHERE file_id=1",
            [schema::CAPTURE_DATE_BIT | schema::GPS_BIT],
        )
        .unwrap();
        assert_eq!(save_batch(&conn, &[1]).saved_ids, vec![1]);
        let cleared_xml = fs::read_to_string(&sidecar).unwrap();
        assert!(!cleared_xml.contains("DateTimeOriginal"));
        assert!(!cleared_xml.contains("DateCreated"));
        assert!(!cleared_xml.contains("GPSLatitude"));
        assert!(!cleared_xml.contains("GPSLongitude"));
        assert!(!cleared_xml.contains("GPSAltitude"));
        assert_eq!(read_xmp_file(&sidecar).unwrap().rating, Some(4));

        fs::remove_dir_all(folder).unwrap();
    }

    fn face_fixture() -> (Connection, PathBuf, PathBuf) {
        let (conn, folder, media) = fixture();
        conn.execute_batch(
            "ALTER TABLE afiles ADD COLUMN width INTEGER;
             ALTER TABLE afiles ADD COLUMN height INTEGER;
             ALTER TABLE afiles ADD COLUMN e_orientation INTEGER;
             ALTER TABLE afiles ADD COLUMN has_faces INTEGER;
             UPDATE afiles SET width=4000,height=3000,e_orientation=1 WHERE id=1;
             CREATE TABLE persons (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 name TEXT,
                 cover_face_id INTEGER,
                 thumbnail BLOB,
                 created_at INTEGER NOT NULL DEFAULT 0,
                 is_named INTEGER NOT NULL DEFAULT 0,
                 is_hidden INTEGER NOT NULL DEFAULT 0,
                 is_pinned INTEGER NOT NULL DEFAULT 0,
                 centroid BLOB,
                 centroid_count INTEGER NOT NULL DEFAULT 0,
                 updated_at INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE faces (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 file_id INTEGER NOT NULL,
                 bbox TEXT NOT NULL,
                 embedding BLOB,
                 person_id INTEGER,
                 created_at INTEGER NOT NULL DEFAULT 0,
                 assignment_source INTEGER NOT NULL DEFAULT 0,
                 is_ignored INTEGER NOT NULL DEFAULT 0,
                 embedding_version INTEGER NOT NULL DEFAULT 1,
                 quality_score REAL NOT NULL DEFAULT 0.0
             );
             CREATE TABLE face_rejections (
                 face_id INTEGER NOT NULL,
                 person_id INTEGER NOT NULL,
                 created_at INTEGER NOT NULL,
                 PRIMARY KEY(face_id, person_id)
             );",
        )
        .unwrap();
        (conn, folder, media)
    }

    fn test_person(conn: &Connection, name: Option<&str>, is_named: bool) -> i64 {
        conn.execute(
            "INSERT INTO persons (name, created_at, is_named) VALUES (?1, 0, ?2)",
            rusqlite::params![name, is_named as i64],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn test_face(
        conn: &Connection,
        bbox: &str,
        person_id: Option<i64>,
        embedding: Option<Vec<u8>>,
        is_ignored: bool,
    ) -> i64 {
        conn.execute(
            "INSERT INTO faces
                (file_id, bbox, embedding, person_id, created_at,
                 assignment_source, is_ignored, embedding_version, quality_score)
             VALUES (1, ?1, ?2, ?3, 0, 0, ?4, 1, 0.0)",
            rusqlite::params![bbox, embedding, person_id, is_ignored as i64],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-5,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn mwg_face_coordinates_roundtrip_between_normalized_and_pixels() {
        let (pixel_x, pixel_y, pixel_w, pixel_h) =
            mwg_area_to_pixels(0.25, 0.5, 0.1, 0.2, 6000.0, 4000.0);
        assert_close(pixel_x, 1200.0);
        assert_close(pixel_y, 1600.0);
        assert_close(pixel_w, 600.0);
        assert_close(pixel_h, 800.0);

        let (center_x, center_y, width, height) =
            pixels_to_mwg_area(pixel_x, pixel_y, pixel_w, pixel_h, 6000.0, 4000.0);
        assert_close(center_x, 0.25);
        assert_close(center_y, 0.5);
        assert_close(width, 0.1);
        assert_close(height, 0.2);
    }

    #[test]
    fn lightroom_style_mwg_face_sample_imports_named_faces() {
        let (conn, folder, media) = face_fixture();
        let xml = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="{rdf}">
            <rdf:Description rdf:about="" xmlns:mwg-rs="{mwg}" xmlns:stArea="{area}" xmlns:stDim="{dim}">
              <mwg-rs:Regions rdf:parseType="Resource">
                <mwg-rs:AppliedToDimensions rdf:parseType="Resource">
                  <stDim:w>6000</stDim:w><stDim:h>4000</stDim:h><stDim:unit>pixel</stDim:unit>
                </mwg-rs:AppliedToDimensions>
                <mwg-rs:RegionList><rdf:Bag>
                  <rdf:li rdf:parseType="Resource">
                    <mwg-rs:Name>Alice</mwg-rs:Name><mwg-rs:Type>Face</mwg-rs:Type>
                    <mwg-rs:Area rdf:parseType="Resource">
                      <stArea:x>0.25</stArea:x><stArea:y>0.5</stArea:y>
                      <stArea:w>0.1</stArea:w><stArea:h>0.2</stArea:h>
                      <stArea:unit>normalized</stArea:unit>
                    </mwg-rs:Area>
                  </rdf:li>
                  <rdf:li rdf:parseType="Resource">
                    <mwg-rs:Name>Bob</mwg-rs:Name><mwg-rs:Type>Face</mwg-rs:Type>
                    <mwg-rs:Area rdf:parseType="Resource">
                      <stArea:x>0.75</stArea:x><stArea:y>0.5</stArea:y>
                      <stArea:w>0.1</stArea:w><stArea:h>0.2</stArea:h>
                      <stArea:unit>normalized</stArea:unit>
                    </mwg-rs:Area>
                  </rdf:li>
                </rdf:Bag></mwg-rs:RegionList>
              </mwg-rs:Regions>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#,
            rdf = NS_RDF,
            mwg = schema::NS_MWG_RS,
            area = schema::NS_ST_AREA,
            dim = schema::NS_ST_DIM,
        );
        fs::write(media.with_extension("xmp"), xml).unwrap();
        assert!(import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::InitialScan,
        )
        .unwrap());

        let rows: Vec<(String, String, i64, i64, Option<i64>)> = conn
            .prepare(
                "SELECT f.bbox, p.name, f.embedding IS NULL, f.assignment_source, p.is_named
                 FROM faces f JOIN persons p ON p.id=f.person_id ORDER BY p.name",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows.len(), 2);
        let alice = &rows[0];
        let bob = &rows[1];
        assert_eq!(alice.1, "Alice");
        assert_eq!(bob.1, "Bob");
        for row in [alice, bob] {
            assert_eq!(row.2, 1, "XMP-created faces do not fake an embedding");
            assert_eq!(row.3, 2, "XMP assignments are protected");
            assert_eq!(row.4, Some(1));
        }
        let alice_bbox = parse_bbox_json(&alice.0).unwrap();
        assert_close(alice_bbox.0, 1200.0);
        assert_close(alice_bbox.1, 1600.0);
        assert_close(alice_bbox.2, 600.0);
        assert_close(alice_bbox.3, 800.0);
        let bob_bbox = parse_bbox_json(&bob.0).unwrap();
        assert_close(bob_bbox.0, 4200.0);

        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn digikam_mwg_sample_prefers_named_mwg_regions_over_legacy_copies() {
        let (conn, folder, media) = face_fixture();
        let xml = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="{rdf}">
            <rdf:Description rdf:about="" xmlns:mwg-rs="{mwg}" xmlns:stArea="{area}"
                xmlns:digiKam="{digikam}" xmlns:MP="{mp}"
                xmlns:MPRI="http://ns.microsoft.com/photo/1.2/t/RegionInfo#"
                xmlns:MPReg="http://ns.microsoft.com/photo/1.2/t/Region#">
              <mwg-rs:Regions rdf:parseType="Resource"><mwg-rs:RegionList><rdf:Bag>
                <rdf:li><rdf:Description mwg-rs:Name="NameXYZ" mwg-rs:Type="Face">
                  <mwg-rs:Area stArea:x="0.501736" stArea:y="0.520062"
                    stArea:w="0.183256" stArea:h="0.266461" stArea:unit="normalized" />
                </rdf:Description></rdf:li>
              </rdf:Bag></mwg-rs:RegionList></mwg-rs:Regions>
              <MP:RegionInfo rdf:parseType="Resource"><MPRI:Regions><rdf:Bag>
                <rdf:li MPReg:Rectangle="0.410108, 0.386831, 0.183256, 0.266461"
                    MPReg:PersonDisplayName="NameXYZ" />
              </rdf:Bag></MPRI:Regions></MP:RegionInfo>
              <digiKam:TagsList><rdf:Seq><rdf:li>Personen/NameXYZ</rdf:li></rdf:Seq></digiKam:TagsList>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#,
            rdf = NS_RDF,
            mwg = schema::NS_MWG_RS,
            area = schema::NS_ST_AREA,
            digikam = schema::NS_DIGIKAM,
            mp = schema::NS_MICROSOFT_PHOTO_1_2,
        );
        fs::write(media.with_extension("xmp"), xml).unwrap();
        assert!(import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::InitialScan,
        )
        .unwrap());
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM faces", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            1,
            "the Microsoft legacy copy must not create a duplicate"
        );
        let (name, bbox): (String, String) = conn
            .query_row(
                "SELECT p.name, f.bbox FROM faces f JOIN persons p ON p.id=f.person_id",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(name, "NameXYZ");
        let bbox = parse_bbox_json(&bbox).unwrap();
        let expected = mwg_area_to_pixels(
            0.501736,
            0.520062,
            0.183256,
            0.266461,
            4000.0,
            3000.0,
        );
        assert_close(bbox.0, expected.0);
        assert_close(bbox.1, expected.1);
        assert_close(bbox.2, expected.2);
        assert_close(bbox.3, expected.3);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn digikam_legacy_region_info_falls_back_to_tags_list_people_names() {
        let (conn, folder, media) = face_fixture();
        let xml = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="{rdf}">
            <rdf:Description rdf:about="" xmlns:digiKam="{digikam}" xmlns:MP="{mp}"
                xmlns:MPRI="http://ns.microsoft.com/photo/1.2/t/RegionInfo#"
                xmlns:MPReg="http://ns.microsoft.com/photo/1.2/t/Region#">
              <MP:RegionInfo rdf:parseType="Resource"><MPRI:Regions><rdf:Bag>
                <rdf:li MPReg:Rectangle="0.25, 0.25, 0.2, 0.2" />
              </rdf:Bag></MPRI:Regions></MP:RegionInfo>
              <digiKam:TagsList><rdf:Seq>
                <rdf:li>Reise/Urlaub</rdf:li><rdf:li>Personen/Anna</rdf:li>
              </rdf:Seq></digiKam:TagsList>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#,
            rdf = NS_RDF,
            digikam = schema::NS_DIGIKAM,
            mp = schema::NS_MICROSOFT_PHOTO_1_2,
        );
        fs::write(media.with_extension("xmp"), xml).unwrap();
        assert!(import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::InitialScan,
        )
        .unwrap());
        let (name, bbox): (String, String) = conn
            .query_row(
                "SELECT p.name, f.bbox FROM faces f JOIN persons p ON p.id=f.person_id",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(name, "Anna");
        let bbox = parse_bbox_json(&bbox).unwrap();
        assert_close(bbox.0, 1000.0);
        assert_close(bbox.1, 750.0);
        assert_close(bbox.2, 800.0);
        assert_close(bbox.3, 600.0);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn face_import_reuses_overlapping_detected_face_and_keeps_its_embedding() {
        let (conn, folder, media) = face_fixture();
        let near = serde_json::json!({
            "x": 1590.0, "y": 1190.0, "width": 810.0, "height": 610.0, "confidence": 0.9
        })
        .to_string();
        let far = serde_json::json!({
            "x": 10.0, "y": 10.0, "width": 100.0, "height": 100.0, "confidence": 0.8
        })
        .to_string();
        let near_id = test_face(&conn, &near, None, Some(vec![1, 2, 3]), false);
        let far_id = test_face(&conn, &far, None, Some(vec![4, 5, 6]), false);
        let xml = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="{rdf}">
            <rdf:Description rdf:about="" xmlns:mwg-rs="{mwg}" xmlns:stArea="{area}">
              <mwg-rs:Regions rdf:parseType="Resource"><mwg-rs:RegionList><rdf:Bag>
                <rdf:li rdf:parseType="Resource">
                  <mwg-rs:Name>Alice</mwg-rs:Name><mwg-rs:Type>Face</mwg-rs:Type>
                  <mwg-rs:Area rdf:parseType="Resource">
                    <stArea:x>0.5</stArea:x><stArea:y>0.5</stArea:y>
                    <stArea:w>0.2</stArea:w><stArea:h>0.2</stArea:h>
                  </mwg-rs:Area>
                </rdf:li>
              </rdf:Bag></mwg-rs:RegionList></mwg-rs:Regions>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#,
            rdf = NS_RDF,
            mwg = schema::NS_MWG_RS,
            area = schema::NS_ST_AREA,
        );
        fs::write(media.with_extension("xmp"), xml).unwrap();
        assert!(import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::InitialScan,
        )
        .unwrap());
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM faces", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            2,
            "one overlapping face is reused, the distant face is not stolen"
        );
        let (bbox, name, source, ignored, embedding): (
            String,
            Option<String>,
            i64,
            i64,
            Option<Vec<u8>>,
        ) = conn
            .query_row(
                "SELECT f.bbox, p.name, f.assignment_source, f.is_ignored, f.embedding
                 FROM faces f LEFT JOIN persons p ON p.id=f.person_id WHERE f.id=?1",
                [near_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(bbox, near, "reused faces keep the detector's box");
        assert_eq!(name.as_deref(), Some("Alice"));
        assert_eq!(source, 2);
        assert_eq!(ignored, 0);
        assert_eq!(embedding, Some(vec![1, 2, 3]));
        let far_person: Option<i64> = conn
            .query_row("SELECT person_id FROM faces WHERE id=?1", [far_id], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(far_person, None);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn later_face_scan_fills_embedding_on_the_imported_placeholder() {
        let (conn, folder, media) = face_fixture();
        conn.execute("UPDATE afiles SET has_faces=2 WHERE id=1", [])
            .unwrap();
        let xml = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="{rdf}">
            <rdf:Description rdf:about="" xmlns:mwg-rs="{mwg}" xmlns:stArea="{area}">
              <mwg-rs:Regions rdf:parseType="Resource"><mwg-rs:RegionList><rdf:Bag>
                <rdf:li rdf:parseType="Resource">
                  <mwg-rs:Name>Alice</mwg-rs:Name><mwg-rs:Type>Face</mwg-rs:Type>
                  <mwg-rs:Area rdf:parseType="Resource">
                    <stArea:x>0.5</stArea:x><stArea:y>0.5</stArea:y>
                    <stArea:w>0.2</stArea:w><stArea:h>0.2</stArea:h>
                  </mwg-rs:Area>
                </rdf:li>
              </rdf:Bag></mwg-rs:RegionList></mwg-rs:Regions>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#,
            rdf = NS_RDF,
            mwg = schema::NS_MWG_RS,
            area = schema::NS_ST_AREA,
        );
        fs::write(media.with_extension("xmp"), xml).unwrap();
        assert!(import_xmp_for_file_with_conn(
            1,
            media.to_str().unwrap(),
            &conn,
            XmpImportMode::InitialScan,
        )
        .unwrap());
        assert_eq!(
            conn.query_row("SELECT has_faces FROM afiles WHERE id=1", [], |row| {
                row.get::<_, Option<i64>>(0)
            })
            .unwrap(),
            Some(0),
            "a previously exhausted scan must run again to fill the placeholder"
        );
        let (face_id, _bbox): (i64, String) = conn
            .query_row("SELECT id,bbox FROM faces", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        let before: Option<Vec<u8>> = conn
            .query_row("SELECT embedding FROM faces WHERE id=?1", [face_id], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(before, None);

        let scan_bbox = serde_json::json!({
            "x": 1595.0, "y": 1195.0, "width": 805.0, "height": 605.0, "confidence": 0.98
        })
        .to_string();
        let reused =
            crate::t_sqlite::Face::add_with_conn(&conn, 1, &scan_bbox, &[0.5, 0.25]).unwrap();
        assert_eq!(reused, face_id, "the scan reuses the imported placeholder");
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM faces", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            1
        );
        let (after, source, name): (Option<Vec<u8>>, i64, String) = conn
            .query_row(
                "SELECT f.embedding, f.assignment_source, p.name
                 FROM faces f JOIN persons p ON p.id=f.person_id WHERE f.id=?1",
                [face_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(after.map(|bytes| bytes.len()), Some(8));
        assert_eq!(source, 2);
        assert_eq!(name, "Alice");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn face_writeback_replaces_faces_preserves_other_regions_and_filters_unusable_faces() {
        let (conn, folder, media) = face_fixture();
        let alice = test_person(&conn, Some("Alice"), true);
        let bob = test_person(&conn, Some("Bob"), true);
        let unnamed = test_person(&conn, None, false);
        test_face(
            &conn,
            r#"{"x":100,"y":200,"width":300,"height":400,"confidence":0.9}"#,
            Some(alice),
            None,
            false,
        );
        test_face(
            &conn,
            r#"{"x":900,"y":900,"width":200,"height":200,"confidence":0.9}"#,
            Some(bob),
            None,
            true,
        );
        test_face(
            &conn,
            r#"{"x":1500,"y":1500,"width":100,"height":100,"confidence":0.9}"#,
            Some(unnamed),
            None,
            false,
        );
        let old_face = r#"<rdf:li rdf:parseType="Resource"><mwg-rs:Name>Old</mwg-rs:Name><mwg-rs:Type>Face</mwg-rs:Type><mwg-rs:Area rdf:parseType="Resource"><stArea:x>0.5</stArea:x><stArea:y>0.5</stArea:y><stArea:w>0.1</stArea:w><stArea:h>0.1</stArea:h></mwg-rs:Area></rdf:li>"#;
        let pet = r#"<rdf:li rdf:parseType="Resource"><mwg-rs:Name>Rex</mwg-rs:Name><mwg-rs:Type>Pet</mwg-rs:Type><mwg-rs:Area rdf:parseType="Resource"><stArea:x>0.7</stArea:x><stArea:y>0.7</stArea:y><stArea:w>0.1</stArea:w><stArea:h>0.1</stArea:h></mwg-rs:Area><other:PetNote>preserve-pet</other:PetNote></rdf:li>"#;
        let opaque = r#"<rdf:li rdf:parseType="Resource"><other:Opaque>opaque-region</other:Opaque></rdf:li>"#;
        let xml = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="{rdf}">
            <rdf:Description rdf:about="" xmlns:mwg-rs="{mwg}" xmlns:stArea="{area}"
                xmlns:stDim="{dim}" xmlns:other="urn:foreign" other:Marker="keep-me">
              <mwg-rs:Regions rdf:parseType="Resource">
                <mwg-rs:AppliedToDimensions rdf:parseType="Resource">
                  <stDim:w>111</stDim:w><stDim:h>222</stDim:h><stDim:unit>pixel</stDim:unit>
                </mwg-rs:AppliedToDimensions>
                <mwg-rs:RegionList><rdf:Bag>{old_face}{pet}{opaque}</rdf:Bag></mwg-rs:RegionList>
              </mwg-rs:Regions>
              <other:TopLevel other:Marker="keep-me">keep-unknown</other:TopLevel>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#,
            rdf = NS_RDF,
            mwg = schema::NS_MWG_RS,
            area = schema::NS_ST_AREA,
            dim = schema::NS_ST_DIM,
            old_face = old_face,
            pet = pet,
            opaque = opaque,
        );
        let sidecar = media.with_extension("xmp");
        fs::write(&sidecar, xml).unwrap();

        write_one(&conn, 1, &mut ExportIndex::default(), None).unwrap();
        let written = fs::read_to_string(&sidecar).unwrap();
        assert!(written.contains("preserve-pet"));
        assert!(written.contains("opaque-region"));
        assert!(written.contains("keep-me"));
        assert!(written.contains("keep-unknown"));
        assert!(!written.contains(">Old<"));
        assert!(!written.contains("<mwg-rs:Name>Bob<"));
        assert!(!written.contains(">Unnamed<"));
        let (_, _, _, _, _, regions) = parse_xmp_with_source_text(&written).unwrap();
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].name, "Alice");
        let expected = pixels_to_mwg_area(100.0, 200.0, 300.0, 400.0, 4000.0, 3000.0);
        assert_close(regions[0].x, expected.0);
        assert_close(regions[0].y, expected.1);
        assert_close(regions[0].width, expected.2);
        assert_close(regions[0].height, expected.3);
        assert!(written.contains("<stDim:w>4000</stDim:w>"));
        assert!(written.contains("<stDim:h>3000</stDim:h>"));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn face_writeback_uses_display_dimensions_after_exif_orientation() {
        let (conn, folder, _media) = face_fixture();
        // The catalog stores dimensions after applying EXIF orientation.
        conn.execute(
            "UPDATE afiles SET width=3000,height=4000,e_orientation=6 WHERE id=1",
            [],
        )
            .unwrap();
        let alice = test_person(&conn, Some("Alice"), true);
        test_face(
            &conn,
            r#"{"x":100,"y":200,"width":300,"height":400,"confidence":0.9}"#,
            Some(alice),
            None,
            false,
        );
        write_one(&conn, 1, &mut ExportIndex::default(), None).unwrap();
        let written = fs::read_to_string(folder.join("photo.jpg.xmp")).unwrap();
        assert!(written.contains("<stDim:w>3000</stDim:w>"));
        assert!(written.contains("<stDim:h>4000</stDim:h>"));
        let (_, _, _, _, _, regions) = parse_xmp_with_source_text(&written).unwrap();
        let expected = pixels_to_mwg_area(100.0, 200.0, 300.0, 400.0, 3000.0, 4000.0);
        assert_close(regions[0].x, expected.0);
        assert_close(regions[0].y, expected.1);
        assert_close(regions[0].width, expected.2);
        assert_close(regions[0].height, expected.3);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn person_group_mapping_adds_people_hierarchy_without_removing_existing_keywords() {
        struct RestoreMapping;
        impl Drop for RestoreMapping {
            fn drop(&mut self) {
                set_test_person_group_xmp_mapping(None);
            }
        }
        let _restore = RestoreMapping;
        let (conn, folder, media) = face_fixture();
        let alice = test_person(&conn, Some("Alice"), true);
        test_face(
            &conn,
            r#"{"x":100,"y":200,"width":300,"height":400,"confidence":0.9}"#,
            Some(alice),
            None,
            false,
        );
        conn.execute_batch(
            "CREATE TABLE person_groups (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 name TEXT NOT NULL UNIQUE COLLATE NOCASE,
                 sort_order INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE person_group_members (
                 group_id INTEGER NOT NULL,
                 person_id INTEGER NOT NULL,
                 created_at INTEGER NOT NULL,
                 PRIMARY KEY (group_id, person_id)
             );
             INSERT INTO person_groups(id,name,sort_order,created_at) VALUES(1,'Family',0,0);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO person_group_members(group_id,person_id,created_at) VALUES(1,?1,0)",
            [alice],
        )
        .unwrap();

        let sidecar = media.with_extension("xmp");
        let initial = format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{NS_RDF}\"><rdf:Description xmlns:other=\"urn:keep\" other:Tag=\"keep\"></rdf:Description></rdf:RDF></x:xmpmeta>"
        );
        fs::write(&sidecar, initial).unwrap();

        set_test_person_group_xmp_mapping(Some(false));
        write_one(&conn, 1, &mut ExportIndex::default(), None).unwrap();
        let without_mapping = fs::read_to_string(&sidecar).unwrap();
        let (meta_without, _, _, _, _, _) = parse_xmp_with_source_text(&without_mapping).unwrap();
        assert!(!meta_without
            .hierarchical_tags
            .unwrap_or_default()
            .iter()
            .any(|path| path == "People|Family|Alice"));

        set_test_person_group_xmp_mapping(Some(true));
        write_one(&conn, 1, &mut ExportIndex::default(), None).unwrap();
        let written = fs::read_to_string(&sidecar).unwrap();
        let (meta_with, _, _, _, _, _) = parse_xmp_with_source_text(&written).unwrap();
        assert!(meta_with
            .hierarchical_tags
            .unwrap_or_default()
            .iter()
            .any(|path| path == "People|Family|Alice"));
        assert!(meta_with
            .tags
            .unwrap_or_default()
            .iter()
            .any(|tag| tag == "旅行, travel & <test>"));
        assert!(written.contains("other:Tag=\"keep\""));
        assert!(written.contains("People|Family|Alice"));

        set_test_person_group_xmp_mapping(Some(false));
        write_one(&conn, 1, &mut ExportIndex::default(), None).unwrap();
        let cleaned = fs::read_to_string(&sidecar).unwrap();
        let (meta_cleaned, _, _, _, _, _) = parse_xmp_with_source_text(&cleaned).unwrap();
        assert!(!meta_cleaned
            .hierarchical_tags
            .unwrap_or_default()
            .iter()
            .any(|path| path == "People|Family|Alice"));
        assert!(cleaned.contains("other:Tag=\"keep\""));
        fs::remove_dir_all(folder).unwrap();
    }
}

/// Source details are independent of organization import and preserve explicit empty properties.
pub(crate) fn source_details(content: &str) -> Result<crate::metadata::embedded::Details, String> {
    let root = parse_xml(content)?;
    let mut properties = Vec::new();
    collect_properties(&root, &mut properties);
    let mut details = crate::metadata::embedded::Details::new();
    for field in schema::DETAIL_FIELDS {
        let Some(property) = field.xmp else { continue };
        let (key, uri, name) = (field.key, property.uri, property.name);
        if let Some(node) = properties.iter().find(|n| n.uri == uri && n.name == name) {
            details.insert(
                key.into(),
                crate::metadata::embedded::DetailValue {
                    values: source_property_values(node),
                    source: format!("Sidecar XMP:{name}"),
                },
            );
        }
    }
    Ok(details)
}

fn source_property_values(node: &XmlNode) -> Vec<String> {
    let container = node
        .children
        .iter()
        .find(|n| n.uri == NS_RDF && matches!(n.name.as_str(), "Seq" | "Bag" | "Alt"));
    if let Some(container) = container {
        container
            .children
            .iter()
            .filter(|n| n.uri == NS_RDF && n.name == "li")
            .map(|n| match n.lang.as_deref() {
                Some(lang) if lang != "x-default" => format!("[{lang}] {}", n.text.trim()),
                _ => n.text.trim().to_owned(),
            })
            .collect()
    } else {
        vec![node
            .attributes
            .iter()
            .find(|a| a.uri == NS_RDF && a.name == "resource")
            .map(|a| a.text.clone())
            .unwrap_or_else(|| node.value())]
    }
}

#[cfg(test)]
mod reference_text_tests {
    use super::*;

    const RAW: &str = " Salt &amp; pepper &#233;&#x41; &lt;ok&gt; ";
    const TEXT: &str = " Salt & pepper éA <ok> ";

    #[test]
    fn xmp_tree_keeps_character_references() {
        let root = parse_xml(&format!("<a>{RAW}</a>")).unwrap();
        assert_eq!(root.children[0].text, TEXT);
    }

    #[test]
    fn scalar_property_keeps_character_references() {
        let xml = format!("<l>{RAW}</l>");
        let node = Node {
            uri: "http://ns.adobe.com/xap/1.0/".into(),
            name: "Label".into(),
            end: xml.len(),
            ..Default::default()
        };
        assert_eq!(property_text(&xml, &node).unwrap(), TEXT);
    }

    #[test]
    fn face_region_scan_keeps_character_references() {
        let nodes = scan_face_region_nodes(&format!("<a>{RAW}</a>")).unwrap();
        assert_eq!(nodes[0].text, TEXT);
    }

    #[test]
    fn unknown_entities_are_still_rejected() {
        assert!(parse_xml("<a>&unknown;</a>").is_err());
    }
}
