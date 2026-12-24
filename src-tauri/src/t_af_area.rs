//! Read-only, on-demand MakerNote AF areas. Unknown status is never failure.
use exiftool_rs::{ExifTool, Options, Tag};
use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};

#[derive(Clone, Debug, Serialize)]
pub struct AfArea {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    // None is a selected area without a confirmed result, never a failure.
    pub focused: Option<bool>,
}

#[tauri::command]
pub async fn get_af_areas(file_path: String) -> Result<Vec<AfArea>, String> {
    tauri::async_runtime::spawn_blocking(move || read(&file_path))
        .await
        .map_err(|e| e.to_string())
}

const CACHE_CAPACITY: usize = 32;
type CachedAreas = Arc<OnceLock<Result<Vec<AfArea>, ()>>>;
#[derive(Clone, PartialEq, Eq)]
struct CacheKey {
    path: String,
    modified: SystemTime,
    size: u64,
}
#[derive(Default)]
struct AreaCache(VecDeque<(CacheKey, CachedAreas)>);
impl AreaCache {
    fn entry(&mut self, key: CacheKey) -> CachedAreas {
        let entry = self
            .0
            .iter()
            .position(|(cached, _)| cached == &key)
            .and_then(|i| self.0.remove(i))
            .unwrap_or_else(|| (key.clone(), Arc::new(OnceLock::new())));
        // A new file version replaces its older cached result.
        self.0.retain(|(cached, _)| cached.path != key.path);
        let cell = entry.1.clone();
        self.0.push_front(entry);
        self.0.truncate(CACHE_CAPACITY);
        cell
    }
}
static CACHE: OnceLock<Mutex<AreaCache>> = OnceLock::new();
thread_local! {
    static READER: ExifTool = ExifTool::with_options(Options {
        duplicates: true,
        requested_tags: vec![
            "Make".into(), "Model".into(), "Orientation".into(),
            "File:ImageWidth".into(), "File:ImageHeight".into(),
            "SubIFD:ImageWidth".into(), "SubIFD:ImageHeight".into(),
            "MakerNotes:*".into(),
        ],
        ..Default::default()
    });
}

fn read(path: &str) -> Vec<AfArea> {
    let Ok(info) = std::fs::metadata(path) else {
        return vec![];
    };
    if !info.is_file() || crate::t_utils::is_cloud_only(&info) {
        return vec![];
    }
    let Ok(modified) = info.modified() else {
        return read_uncached(path).unwrap_or_default();
    };
    let key = CacheKey {
        path: path.into(),
        modified,
        size: info.len(),
    };
    let cache = CACHE.get_or_init(|| Mutex::new(AreaCache::default()));
    let cell = cache.lock().unwrap_or_else(|e| e.into_inner()).entry(key);
    // Only callers for the same version of the same file wait for one another.
    // No global cache lock is held while accessing a local disk or NAS.
    let result = cell.get_or_init(|| read_uncached(path));
    if result.is_err() {
        cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .0
            .retain(|(_, entry)| !Arc::ptr_eq(entry, &cell));
    }
    result.clone().unwrap_or_default()
}

fn read_uncached(path: &str) -> Result<Vec<AfArea>, ()> {
    if std::path::Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("orf"))
    {
        if let Some(areas) = std::fs::File::open(path)
            .ok()
            .and_then(olympus_raw_areas)
            .filter(|areas| !areas.is_empty())
        {
            return Ok(areas);
        }
    }
    let tags = READER
        .with(|reader| reader.extract_info(path))
        .map_err(|_| ())?;
    let regions = from_tags(&tags);
    if !regions.is_empty() || !needs_nikon_fallback(&tags) {
        return Ok(regions);
    }
    // Fall back only when the metadata reader did not expose Nikon AF areas.
    let exif = crate::t_image::read_exif_permissive(path)
        .filter(|e| {
            e.get_field(exif::Tag::MakerNote, exif::In::PRIMARY)
                .is_some()
        })
        .or_else(|| {
            // RAW MakerNotes may exceed the importer's 128 KiB prefix. Read a
            // bounded metadata prefix, never the entire RAW pixel payload.
            use std::io::Read;
            let file = std::fs::File::open(path).ok()?;
            let mut bytes = Vec::new();
            file.take(16 * 1024 * 1024).read_to_end(&mut bytes).ok()?;
            crate::t_image::read_exif_from_bytes_permissive(&bytes)
        });
    let Some(exif) = exif else {
        return Ok(vec![]);
    };
    let Some(field) = exif.get_field(exif::Tag::MakerNote, exif::In::PRIMARY) else {
        return Ok(vec![]);
    };
    let exif::Value::Undefined(data, _) = &field.value else {
        return Ok(vec![]);
    };
    let orientation = exif
        .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        .unwrap_or(1) as u8;
    Ok(nikon_maker_note(data, orientation).into_iter().collect())
}

fn needs_nikon_fallback(tags: &[Tag]) -> bool {
    let nikon = tags.iter().any(|tag| {
        (tag.name == "Make" && tag.print_value.to_ascii_uppercase().starts_with("NIKON"))
            || tag.group.family1.starts_with("Nikon")
    });
    nikon
        && !tags.iter().any(|tag| {
            (tag.name == "AFInfo2Version"
                && !matches!(tag.print_value.as_str(), "0100" | "0400" | "0401" | "0402"))
                || (tag.name == "AFCoordinatesAvailable" && tag.print_value == "No")
        })
}

// Nikon type-3 MakerNotes contain their own TIFF header at byte 10. All offsets
// are relative to that header; never scan arbitrary image bytes for signatures.
fn nikon_maker_note(data: &[u8], orientation: u8) -> Option<AfArea> {
    if !data.starts_with(b"Nikon\0\x02") {
        return None;
    }
    let tiff = data.get(10..)?;
    let le = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |d: &[u8], p: usize| -> Option<u16> {
        let a = d.get(p..p.checked_add(2)?)?.try_into().ok()?;
        Some(if le {
            u16::from_le_bytes(a)
        } else {
            u16::from_be_bytes(a)
        })
    };
    let u32_at = |p: usize| -> Option<u32> {
        let a = tiff.get(p..p.checked_add(4)?)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        })
    };
    if u16_at(tiff, 2)? != 42 {
        return None;
    }
    let ifd = u32_at(4)? as usize;
    let count = u16_at(tiff, ifd)? as usize;
    for i in 0..count.min(4096) {
        let p = ifd.checked_add(2 + i * 12)?;
        if u16_at(tiff, p)? != 0xb7 {
            continue;
        }
        if u16_at(tiff, p + 2)? != 7 {
            return None;
        }
        let len = u32_at(p + 4)? as usize;
        let offset = u32_at(p + 8)? as usize;
        let af = tiff.get(offset..offset.checked_add(len)?)?;
        // The legacy Live View block only carries geometry for contrast AF.
        let (start, focused) = match af.get(..4)? {
            b"0100" if af.get(4) == Some(&1) => (0x10, af.get(0x1c)),
            b"0400" | b"0401" | b"0402" if af.get(7) == Some(&1) => (0x3e, af.get(0x4a)),
            _ => return None,
        };
        let num = |p| u16_at(af, p).map(f64::from);
        let (w, h, x, y, rw, rh) = (
            num(start)?,
            num(start + 2)?,
            num(start + 4)?,
            num(start + 6)?,
            num(start + 8)?,
            num(start + 10)?,
        );
        let focused = match focused {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ if start == 0x10 => None,
            _ => return None,
        };
        if w == 0.0 || h == 0.0 {
            return None;
        }
        return region(
            (x - rw / 2.0) / w,
            (y - rh / 2.0) / h,
            rw / w,
            rh / h,
            focused,
            orientation,
        );
    }
    None
}

fn from_tags(tags: &[Tag]) -> Vec<AfArea> {
    let orientation = tags
        .iter()
        .find(|tag| tag.name == "Orientation" && tag.group.family1 == "IFD0")
        .and_then(|tag| tag.raw_value.as_u64())
        .filter(|value| (1..=8).contains(value))
        .unwrap_or(1) as u8;
    // GR IV uses Pentax AFInfoK3III: each area is seven unsigned words:
    // frame width/height, center X/Y, area width/height, and status flags.
    if tags.iter().any(|tag| {
        tag.name == "Model"
            && tag.group.family1 == "IFD0"
            && tag.print_value.trim().eq_ignore_ascii_case("RICOH GR IV")
    }) {
        let Some(exiftool_rs::Value::String(raw)) = tags
            .iter()
            .find(|tag| {
                tag.name == "AFAreas"
                    && tag.group.family0 == "MakerNotes"
                    && tag.group.family1 == "Pentax"
            })
            .map(|tag| &tag.raw_value)
        else {
            return vec![];
        };
        let Ok(values) = raw
            .split_whitespace()
            .map(str::parse::<u16>)
            .collect::<Result<Vec<_>, _>>()
        else {
            return vec![];
        };
        if values.len() % 7 != 0 {
            return vec![];
        }
        return values
            .chunks_exact(7)
            .take(4096)
            .filter_map(|area| {
                let flags = area[6];
                // Bit 2 confirms focus; bit 3 identifies an area inside the selection.
                // An unconfirmed selection is not proof of focus failure.
                if area[0] == 0 || area[1] == 0 || flags & 0x0c == 0 {
                    return None;
                }
                let [w, h, x, y, rw, rh] = std::array::from_fn(|i| f64::from(area[i]));
                region(
                    (x - rw / 2.0) / w,
                    (y - rh / 2.0) / h,
                    rw / w,
                    rh / h,
                    (flags & 4 != 0).then_some(true),
                    orientation,
                )
            })
            .collect();
    }
    let vendor_areas = vendor_areas(tags, orientation);
    if !vendor_areas.is_empty() {
        return vendor_areas;
    }

    // Only use camera metadata, not user-supplied XMP regions or preview tags.
    let text = |name: &str| {
        tags.iter()
            .find(|t| t.name == name && t.group.family0 == "MakerNotes")
            .map(|t| t.print_value.clone())
    };
    let numbers = |name: &str| -> Vec<f64> {
        text(name)
            .unwrap_or_default()
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter_map(|v| v.parse::<f64>().ok())
            .collect()
    };
    let scalar = |name: &str| numbers(name).first().copied();
    let canon = tags.iter().any(|tag| {
        (tag.name == "Make"
            && tag.group.family1 == "IFD0"
            && tag.print_value.trim().eq_ignore_ascii_case("Canon"))
            || (tag.group.family0 == "MakerNotes" && tag.group.family1.starts_with("Canon"))
    });
    // The original EOS 5D records AFImage dimensions in a different reference
    // frame. Use Canon's image dimensions for this model only, not later 5Ds.
    let original_5d = canon
        && tags.iter().any(|tag| {
            tag.name == "Model"
                && tag.group.family1 == "IFD0"
                && tag.print_value.trim().eq_ignore_ascii_case("Canon EOS 5D")
        });
    let (width_tag, height_tag) = if original_5d {
        ("CanonImageWidth", "CanonImageHeight")
    } else {
        ("AFImageWidth", "AFImageHeight")
    };
    let Some(w) = scalar(width_tag).filter(|n| *n > 0.0) else {
        return vec![];
    };
    let Some(h) = scalar(height_tag).filter(|n| *n > 0.0) else {
        return vec![];
    };
    let mut regions = vec![];
    // Nikon contrast/hybrid AF: absolute sensor coordinates with explicit result.
    let legacy_nikon_contrast = tags.iter().any(|tag| {
        tag.group.family0 == "MakerNotes"
            && tag.group.family1 == "Nikon"
            && tag.name == "AFDetectionMethod"
            && tag.print_value == "Contrast Detect"
    }) && text("AFInfo2Version").as_deref() == Some("0100");
    let available = text("AFCoordinatesAvailable");
    if available.as_deref() == Some("Yes") || (available.is_none() && legacy_nikon_contrast) {
        let status = text("FocusResult").and_then(|s| match s.as_str() {
            "Focus" | "In Focus" => Some(true),
            "Out of Focus" | "Not in Focus" => Some(false),
            _ => None,
        });
        if let (Some(x), Some(y), Some(rw), Some(rh)) = (
            scalar("AFAreaXPosition"),
            scalar("AFAreaYPosition"),
            scalar("AFAreaWidth"),
            scalar("AFAreaHeight"),
        ) {
            if let Some(r) = region(
                (x - rw / 2.0) / w,
                (y - rh / 2.0) / h,
                rw / w,
                rh / h,
                status,
                orientation,
            ) {
                regions.push(r);
            }
        }
    }
    // Canon centers are relative to the sensor center. Compact cameras have
    // downward-positive Y coordinates, while EOS cameras use upward-positive Y.
    let y_direction =
        if canon && text("CameraType").is_some_and(|value| value.eq_ignore_ascii_case("Compact")) {
            1.0
        } else {
            -1.0
        };
    let xs = numbers("AFAreaXPositions");
    let ys = numbers("AFAreaYPositions");
    let widths = numbers("AFAreaWidths");
    let heights = numbers("AFAreaHeights");
    let indices = |name: &str| -> Option<Vec<usize>> {
        let value = text(name)?;
        if value == "(none)" || value == "None" {
            return Some(vec![]);
        }
        value
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().ok())
            .collect()
    };
    let focused = indices("AFPointsInFocus").unwrap_or_default();
    let selected = indices("AFPointsSelected").unwrap_or_default();
    for (i, (&x, &y)) in xs.iter().zip(&ys).enumerate().take(4096) {
        if !focused.contains(&i) && !selected.contains(&i) {
            continue;
        }
        let rw = widths.get(i).copied().or_else(|| scalar("AFAreaWidth"));
        let rh = heights.get(i).copied().or_else(|| scalar("AFAreaHeight"));
        if let (Some(rw), Some(rh)) = (rw, rh) {
            if let Some(r) = region(
                0.5 + (x - rw / 2.0) / w,
                0.5 + (y * y_direction - rh / 2.0) / h,
                rw / w,
                rh / h,
                focused.contains(&i).then_some(true),
                orientation,
            ) {
                regions.push(r);
            }
        }
    }
    regions
}

fn maker_tag<'a>(tags: &'a [Tag], maker: &str, name: &str) -> Option<&'a Tag> {
    tags.iter().find(|tag| {
        tag.group.family0 == "MakerNotes" && tag.group.family1 == maker && tag.name == name
    })
}

fn maker_values<T: std::str::FromStr>(tags: &[Tag], maker: &str, name: &str) -> Option<Vec<T>> {
    maker_tag(tags, maker, name)?
        .raw_value
        .to_display_string()
        .split_whitespace()
        .map(|value| value.parse().ok())
        .collect()
}

fn maker_tuple<const N: usize>(tags: &[Tag], maker: &str, name: &str) -> Option<[f64; N]> {
    maker_values(tags, maker, name)?.try_into().ok()
}

fn olympus_area(value: u32, orientation: u8) -> Option<AfArea> {
    let [left, top, right, bottom] = value.to_be_bytes().map(f64::from);
    region(
        left / 255.0,
        top / 255.0,
        (right - left) / 255.0,
        (bottom - top) / 255.0,
        None,
        orientation,
    )
}

fn olympus_raw_areas(file: std::fs::File) -> Option<Vec<AfArea>> {
    use std::cell::RefCell;
    use std::io::{BufReader, Read, Seek, SeekFrom};

    let reader = RefCell::new((BufReader::new(file), None::<i64>));
    let read_at = |offset: usize, bytes: &mut [u8]| {
        let offset = i64::try_from(offset).ok()?;
        let mut state = reader.borrow_mut();
        let (reader, position) = &mut *state;
        if let Some(previous) = position.take() {
            reader.seek_relative(offset - previous).ok()?;
        } else {
            reader.seek(SeekFrom::Start(offset as u64)).ok()?;
        }
        reader.read_exact(bytes).ok()?;
        *position = offset.checked_add(bytes.len() as i64);
        Some(())
    };
    let mut header = [0; 4];
    read_at(0, &mut header)?;
    let le = match &header {
        b"IIRO" | b"IIRS" => true,
        b"MMOR" | b"MM\0S" => false,
        _ => return None,
    };
    let u16_at = |offset: usize, le: bool| {
        let mut bytes = [0; 2];
        read_at(offset, &mut bytes)?;
        Some(if le {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    };
    let u32_at = |offset: usize, le: bool| {
        let mut bytes = [0; 4];
        read_at(offset, &mut bytes)?;
        Some(if le {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        })
    };
    let entry = |ifd: usize, tag: u16, le: bool| {
        let count = usize::from(u16_at(ifd, le)?).min(4096);
        (0..count).find_map(|i| {
            let offset = ifd.checked_add(2 + 12 * i)?;
            (u16_at(offset, le)? == tag).then_some(offset)
        })
    };
    let ifd = u32_at(4, le)? as usize;
    let orientation = entry(ifd, 0x112, le)
        .and_then(|p| u16_at(p + 8, le))
        .filter(|n| (1..=8).contains(n))
        .unwrap_or(1) as u8;
    let exif = u32_at(entry(ifd, 0x8769, le)? + 8, le)? as usize;
    let maker = u32_at(entry(exif, 0x927c, le)? + 8, le)? as usize;
    let mut maker_header = [0; 10];
    read_at(maker, &mut maker_header)?;
    let (maker_ifd, base, le) = match &maker_header {
        b"OLYMPUS\0II" => (maker + 12, maker, true),
        b"OLYMPUS\0MM" => (maker + 12, maker, false),
        header if header.starts_with(b"OLYMP\0") => (maker + 8, 0, le),
        _ => return None,
    };
    let settings = base.checked_add(u32_at(entry(maker_ifd, 0x2020, le)? + 8, le)? as usize)?;
    let Some(areas) = entry(settings, 0x0304, le) else {
        return Some(vec![]);
    };
    if u16_at(areas + 2, le)? != 4 {
        return None;
    }
    let count = (u32_at(areas + 4, le)? as usize).min(64);
    let start = if count <= 1 {
        areas + 8
    } else {
        base.checked_add(u32_at(areas + 8, le)? as usize)?
    };
    (0..count)
        .map(|i| u32_at(start.checked_add(i * 4)?, le))
        .collect::<Option<Vec<_>>>()
        .map(|values| {
            values
                .into_iter()
                .filter_map(|value| olympus_area(value, orientation))
                .collect()
        })
}


// Nikon AFInfo2 point layouts are a compact 11-column, 5-row grid for the
// 51-point models and a 39-point subset. The grid spacing below comes from the
// measured D600 39-point layout and is used as an approximate fallback when a
// file records only point names, not the coordinates of the selected area.
const NIKON_AF_X: [f64; 11] = [
    0.301197, 0.340758, 0.380485, 0.420379, 0.460106, 0.5,
    0.539727, 0.579455, 0.619016, 0.658743, 0.698637,
];
const NIKON_AF_Y: [f64; 5] = [0.374253, 0.424552, 0.499751, 0.574701, 0.625];
const NIKON_AF_POINT_WIDTH: f64 = 164.0 / 6016.0;
const NIKON_AF_POINT_HEIGHT: f64 = 164.0 / 4016.0;
// Nikon 1 (AFInfo2 0200) uses a denser 15-column, 9-row grid covering the
// frame; its 73 phase-detect points are a subset of that grid.
const NIKON1_AF_POINT_WIDTH: f64 = 164.0 / 239.0 / 15.0;
const NIKON1_AF_POINT_HEIGHT: f64 = 164.0 / 252.0 / 9.0;

// Nikon's 11-point autofocus layout: a central 3x3 group with two outer
// points. Positions are normalized from the viewfinder diagram.
const NIKON_AF11_X: [f64; 5] = [
    91.0 / 448.0, 142.0 / 448.0, 223.5 / 448.0, 305.0 / 448.0, 355.0 / 448.0,
];
const NIKON_AF11_Y: [f64; 5] = [
    82.5 / 297.0, 104.0 / 297.0, 147.5 / 297.0, 184.0 / 297.0, 212.5 / 297.0,
];
const NIKON_AF11_POINT_WIDTH: f64 = 14.0 / 448.0;
const NIKON_AF11_POINT_HEIGHT: f64 = 14.0 / 297.0;
const NIKON_AF11_NAMES: [&str; 11] = [
    "CENTER",
    "TOP",
    "BOTTOM",
    "MID-LEFT",
    "MID-RIGHT",
    "UPPER-LEFT",
    "UPPER-RIGHT",
    "LOWER-LEFT",
    "LOWER-RIGHT",
    "FAR LEFT",
    "FAR RIGHT",
];

#[derive(Clone, Copy)]
enum NikonPointGrid {
    Grid51,
    Grid39,
    Grid11,
    Nikon1,
    Nikon1New,
}

fn nikon_tag<'a>(tags: &'a [Tag], name: &str) -> Option<&'a Tag> {
    tags.iter().find(|tag| tag.name == name && tag.group.family0 == "MakerNotes")
}

fn nikon_point_name(value: &str, preserve_spaces: bool) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value == "(none)" || value.eq_ignore_ascii_case("none") {
        return None;
    }
    let name = if preserve_spaces {
        value.split(" (").next()?.trim()
    } else {
        value.split_whitespace().next()?.trim()
    };
    (!name.is_empty()).then(|| name.to_ascii_uppercase())
}

fn nikon11_position(name: &str) -> Option<(f64, f64)> {
    let (x, y) = match name.trim().to_ascii_uppercase().as_str() {
        "FAR LEFT" => (0, 2),
        "MID-LEFT" => (1, 2),
        "UPPER-LEFT" => (1, 1),
        "LOWER-LEFT" => (1, 3),
        "TOP" => (2, 0),
        "CENTER" => (2, 2),
        "BOTTOM" => (2, 4),
        "MID-RIGHT" => (3, 2),
        "UPPER-RIGHT" => (3, 1),
        "LOWER-RIGHT" => (3, 3),
        "FAR RIGHT" => (4, 2),
        _ => return None,
    };
    Some((NIKON_AF11_X[x], NIKON_AF11_Y[y]))
}

fn parse_nikon_point(name: &str) -> Option<(usize, usize)> {
    let bytes = name.as_bytes();
    let row = match bytes.first()?.to_ascii_uppercase() {
        b'A' => 0,
        b'B' => 1,
        b'C' => 2,
        b'D' => 3,
        b'E' => 4,
        b'F' => 5,
        b'G' => 6,
        b'H' => 7,
        b'I' => 8,
        b'J' => 9,
        _ => return None,
    };
    let column = name[1..].parse::<usize>().ok()?;
    Some((row, column))
}

fn nikon_point_areas(tags: &[Tag], orientation: u8) -> Vec<AfArea> {
    let nikon = tags.iter().any(|tag| {
        (tag.name == "Make" && tag.print_value.to_ascii_uppercase().starts_with("NIKON"))
            || tag.group.family1.starts_with("Nikon")
    });
    if !nikon {
        return vec![];
    }
    // An explicit AF rectangle is always more accurate than a point grid.
    // Zero placeholders are how some Nikon files say they have no rectangle.
    let positive = |name: &str| {
        nikon_tag(tags, name)
            .and_then(|tag| tag.print_value.trim().parse::<f64>().ok())
            .is_some_and(|value| value > 0.0)
    };
    let has_geometry = nikon_tag(tags, "AFCoordinatesAvailable")
        .is_some_and(|tag| tag.print_value == "Yes")
        || [
            "AFImageWidth",
            "AFImageHeight",
            "AFAreaXPosition",
            "AFAreaYPosition",
            "AFAreaWidth",
            "AFAreaHeight",
        ]
        .iter()
        .all(|name| positive(name));
    if has_geometry {
        return vec![];
    }
    let version = nikon_tag(tags, "AFInfo2Version")
        .map(|tag| tag.print_value.trim())
        .unwrap_or_default();
    // Older cameras write the selected point in the legacy AFInfo tag instead
    // of AFInfo2. Their point names follow the same 11-point naming scheme.
    let legacy = version.is_empty() && nikon_tag(tags, "AFPoint").is_some();
    let grid = if let Some(schema_tag) = nikon_tag(tags, "FocusPointSchema") {
        let schema = schema_tag.raw_value.as_u64().map(|value| value as u8).or_else(|| {
            match schema_tag.print_value.trim() {
                "51-point" => Some(1),
                "11-point" => Some(2),
                "39-point" => Some(3),
                _ => None,
            }
        });
        match schema {
            Some(1) => NikonPointGrid::Grid51,
            Some(2) => NikonPointGrid::Grid11,
            Some(3) => NikonPointGrid::Grid39,
            _ => return vec![],
        }
    } else if matches!(version, "0200" | "0201") {
        let phase = nikon_tag(tags, "PhaseDetectAF");
        let phase_points = phase.and_then(|tag| tag.raw_value.as_u64()).or_else(|| {
            phase.and_then(|tag| match tag.print_value.trim() {
                "On (73-point)" => Some(4),
                "On (5)" => Some(5),
                "On (105-point)" => Some(6),
                _ => None,
            })
        });
        match phase_points {
            Some(4) => NikonPointGrid::Nikon1,
            Some(5) => NikonPointGrid::Nikon1New,
            _ => return vec![],
        }
    } else if legacy {
        NikonPointGrid::Grid11
    } else {
        return vec![];
    };

    let preserve_spaces = matches!(grid, NikonPointGrid::Grid11);
    let mut names = Vec::new();
    if legacy {
        if let Some(primary) = nikon_tag(tags, "AFPoint")
            .and_then(|tag| nikon_point_name(&tag.print_value, preserve_spaces))
        {
            names.push(primary);
        }
    } else {
        if let Some(used) = nikon_tag(tags, "AFPointsUsed") {
            let used = used.print_value.trim();
            if matches!(grid, NikonPointGrid::Grid11)
                && used.eq_ignore_ascii_case("All 11 Points")
            {
                names.extend(NIKON_AF11_NAMES.iter().map(|name| (*name).to_owned()));
            } else if used != "(none)" && !used.eq_ignore_ascii_case("none") {
                names.extend(used.split(',').filter_map(|name| nikon_point_name(name, preserve_spaces)));
            }
        }
        if let Some(primary) = nikon_tag(tags, "PrimaryAFPoint")
            .and_then(|tag| nikon_point_name(&tag.print_value, preserve_spaces))
        {
            if !names.contains(&primary) {
                names.insert(0, primary);
            }
        }
    }

    names
        .into_iter()
        .filter_map(|name| {
            let (x, y, width, height) = match grid {
                NikonPointGrid::Grid11 => {
                    let (x, y) = nikon11_position(&name)?;
                    (x, y, NIKON_AF11_POINT_WIDTH, NIKON_AF11_POINT_HEIGHT)
                }
                NikonPointGrid::Nikon1 => {
                    let (row, column) = parse_nikon_point(&name)?;
                    if row >= 9 || !(1..=15).contains(&column) {
                        return None;
                    }
                    (
                        (column as f64 - 0.5) / 15.0,
                        (row as f64 + 0.5) / 9.0,
                        NIKON1_AF_POINT_WIDTH,
                        NIKON1_AF_POINT_HEIGHT,
                    )
                }
                NikonPointGrid::Nikon1New => {
                    let (row, column) = parse_nikon_point(&name)?;
                    if !(1..=9).contains(&row) || !(1..=15).contains(&column) {
                        return None;
                    }
                    (
                        (column as f64 - 0.5) / 15.0,
                        (row as f64 + 0.5) / 11.0,
                        NIKON1_AF_POINT_WIDTH,
                        NIKON1_AF_POINT_HEIGHT,
                    )
                }
                NikonPointGrid::Grid51 | NikonPointGrid::Grid39 => {
                    let (row, column) = parse_nikon_point(&name)?;
                    if row >= 5 {
                        return None;
                    }
                    let physical_column = if row == 0 || row == 4 {
                        match grid {
                            NikonPointGrid::Grid51 if (1..=9).contains(&column) => column + 1,
                            NikonPointGrid::Grid39 if (1..=3).contains(&column) => column + 4,
                            _ => return None,
                        }
                    } else {
                        column
                    };
                    if !(1..=11).contains(&physical_column) {
                        return None;
                    }
                    (
                        NIKON_AF_X[physical_column - 1],
                        NIKON_AF_Y[row],
                        NIKON_AF_POINT_WIDTH,
                        NIKON_AF_POINT_HEIGHT,
                    )
                }
            };
            region(
                x - width / 2.0,
                y - height / 2.0,
                width,
                height,
                None,
                orientation,
            )
        })
        .collect()
}

fn dimensions_for_group(tags: &[Tag], group: &str) -> Option<(f64, f64)> {
    let value = |name: &str| {
        tags.iter()
            .find(|tag| tag.group.family1 == group && tag.name == name)
            .and_then(|tag| {
                tag.raw_value
                    .as_u64()
                    .or_else(|| tag.print_value.trim().parse::<u64>().ok())
            })
            .map(|value| value as f64)
    };
    let (w, h) = (value("ImageWidth")?, value("ImageHeight")?);
    (w > 0.0 && h > 0.0).then_some((w, h))
}

fn vendor_areas(tags: &[Tag], orientation: u8) -> Vec<AfArea> {
    if let Some([x, y]) = maker_tuple(tags, "Panasonic", "AFPointPosition") {
        if let Some([w, h]) = maker_tuple(tags, "Panasonic", "AFAreaSize") {
            return region(x - w / 2.0, y - h / 2.0, w, h, None, orientation)
                .into_iter()
                .collect();
        }
        return focus_point(x, y, orientation).into_iter().collect();
    }

    // Minolta spot focus records the selected point in full-image pixels.
    if maker_tag(tags, "Minolta", "FocusMode").and_then(|tag| tag.raw_value.as_u64()) == Some(0)
        && maker_tag(tags, "Minolta", "FocusArea").and_then(|tag| tag.raw_value.as_u64()) == Some(1)
    {
        let spot = |name| maker_values::<f64>(tags, "Minolta", name).and_then(|values| values.first().copied());
        if let (Some(x), Some(y), Some((w, h))) = (
            spot("SpotFocusPointX"),
            spot("SpotFocusPointY"),
            dimensions_for_group(tags, "MinoltaRaw"),
        ) {
            if let Some(area) = focus_point(x / w, y / h, orientation) {
                return vec![area];
            }
        }
    }

    // Olympus packs left, top, right and bottom into four 0–255 coordinates.
    if let Some(packed) = maker_values::<u32>(tags, "Olympus", "AFAreas") {
        let areas: Vec<_> = packed
            .into_iter()
            .take(64)
            .filter_map(|value| olympus_area(value, orientation))
            .collect();
        if !areas.is_empty() {
            return areas;
        }
    }

    let pentax_mode = maker_tag(tags, "Pentax", "FocusMode").and_then(|tag| tag.raw_value.as_u64());
    if let Some([left, top, w, h]) =
        maker_tuple(tags, "Pentax", "ContrastDetectAFArea").filter(|_| {
            matches!(
                pentax_mode,
                Some(0x10 | 0x11 | 0x12 | 0x20 | 0x21 | 0x110 | 0x111 | 0x112 | 0x120)
            )
        })
    {
        if let Some(area) = region(
            left / 720.0,
            top / 480.0,
            w / 720.0,
            h / 480.0,
            None,
            orientation,
        ) {
            return vec![area];
        }
    }
    if !matches!(pentax_mode, Some(0x03)) {
        if let Some(in_focus) = maker_tag(tags, "Pentax", "AFPointsInFocus") {
            let center = in_focus.print_value.split(',').any(|part| {
                part.trim()
                    .split(" (")
                    .next()
                    .is_some_and(|name| name.eq_ignore_ascii_case("Center"))
            });
            if center {
                return vec![oriented_area(0.5, 0.5, 0.0, 0.0, Some(true), orientation)];
            }
        }
    }

    if let Some([w, h, x, y]) = maker_tuple(tags, "Sony", "FocusLocation") {
        if let Some([rw, rh, valid]) = maker_tuple(tags, "Sony", "FocusFrameSize") {
            if valid != 0.0 {
                return region(
                    (x - rw / 2.0) / w,
                    (y - rh / 2.0) / h,
                    rw / w,
                    rh / h,
                    None,
                    orientation,
                )
                .into_iter()
                .collect();
            }
        }
        // Sony substitutes the image center when no focus location is available.
        if x != w / 2.0 || y != h / 2.0 {
            return focus_point(x / w, y / h, orientation).into_iter().collect();
        }
    }

    if let Some([x, y]) = maker_tuple(tags, "FujiFilm", "FocusPixel") {
        let dimension = |name| {
            tags.iter()
                .find(|tag| tag.group.family1 == "File" && tag.name == name)
                .and_then(|tag| tag.raw_value.as_u64())
        };
        if let (Some(w), Some(h)) = (dimension("ImageWidth"), dimension("ImageHeight")) {
            return focus_point(x / w as f64, y / h as f64, orientation)
                .into_iter()
                .collect();
        }
    }
    if maker_tag(tags, "Ricoh", "FocusMode").and_then(|tag| tag.raw_value.as_u64()) != Some(1) {
        let position = |name: &str| {
            maker_values::<f64>(tags, "Ricoh", name).and_then(|values| values.first().copied())
        };
        let full = match (
            position("AFAreaXPosition"),
            position("AFAreaYPosition"),
            dimensions_for_group(tags, "SubIFD"),
        ) {
            (Some(x), Some(y), Some((w, h))) => Some((x / w, y / h)),
            _ => None,
        };
        let reduced = match (
            position("AFAreaXPosition1"),
            position("AFAreaYPosition1"),
        ) {
            (Some(x), Some(y)) => Some((x / 1280.0, y / 864.0)),
            _ => None,
        };
        if let Some((x, y)) = full.or(reduced) {
            if let Some(area) = focus_point(x, y, orientation) {
                return vec![area];
            }
        }
    }
    if !tags.iter().any(|tag| tag.name == "AFImageWidth" || tag.name == "AFAreaXPositions") {
        let point_center = |tag: Option<&Tag>| {
            tag.is_some_and(|tag| {
                tag.print_value
                    .split(',')
                    .any(|name| name.trim().eq_ignore_ascii_case("Center"))
            })
        };
        let in_focus = maker_tag(tags, "Canon", "AFPointsInFocus");
        let selected = maker_tag(tags, "Canon", "AFPoint");
        let manual = maker_tag(tags, "Canon", "FocusMode")
            .is_some_and(|tag| tag.print_value.to_ascii_lowercase().contains("manual"));
        if !manual && (point_center(in_focus) || point_center(selected)) {
            return vec![oriented_area(0.5, 0.5, 0.0, 0.0, point_center(in_focus).then_some(true), orientation)];
        }
    }
    let sony_focus = tags.iter().find(|tag| {
        tag.name == "FocusMode" && matches!(tag.group.family1.as_str(), "Sony" | "Minolta")
    });
    let sony_manual = sony_focus.is_some_and(|tag| {
        let value = tag.print_value.to_ascii_lowercase();
        value.contains("manual") || value == "mf"
    });
    let sony_center = |maker: &str, name: &str| {
        maker_tag(tags, maker, name).is_some_and(|tag| {
            tag.print_value
                .split(',')
                .any(|value| value.to_ascii_lowercase().contains("center"))
        })
    };
    if !sony_manual
        && [
            ("Sony", "AFPoint"),
            ("Sony", "AFPointSelected"),
            ("Minolta", "AFPoint"),
            ("Minolta", "AFPointSelected"),
        ]
        .iter()
        .any(|(maker, name)| sony_center(maker, name))
    {
        let in_focus = sony_center("Sony", "AFPointsInFocus")
            || sony_center("Minolta", "AFPointsInFocus");
        return vec![oriented_area(0.5, 0.5, 0.0, 0.0, in_focus.then_some(true), orientation)];
    }
    if let Some(af_point) = maker_tag(tags, "Sigma", "AFPoint") {
        let manual = maker_tag(tags, "Sigma", "AFMode")
            .is_some_and(|tag| tag.print_value.trim().eq_ignore_ascii_case("MF"));
        let center = af_point
            .print_value
            .split(',')
            .any(|name| name.trim().eq_ignore_ascii_case("Center"));
        if center && !manual {
            return vec![oriented_area(0.5, 0.5, 0.0, 0.0, None, orientation)];
        }
    }
    let nikon_points = nikon_point_areas(tags, orientation);
    if !nikon_points.is_empty() {
        return nikon_points;
    }
    vec![]
}

fn focus_point(x: f64, y: f64, orientation: u8) -> Option<AfArea> {
    if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) || (x == 0.0 && y == 0.0) {
        return None;
    }
    Some(oriented_area(x, y, 0.0, 0.0, None, orientation))
}

fn region(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    focused: Option<bool>,
    orientation: u8,
) -> Option<AfArea> {
    if ![x, y, w, h].iter().all(|n| n.is_finite())
        || w <= 0.0
        || h <= 0.0
        || x < 0.0
        || y < 0.0
        || x + w > 1.001
        || y + h > 1.001
    {
        return None;
    }
    Some(oriented_area(x, y, w, h, focused, orientation))
}

fn oriented_area(x: f64, y: f64, w: f64, h: f64, focused: Option<bool>, orientation: u8) -> AfArea {
    let (x, y, w, h) = match orientation {
        2 => (1.0 - x - w, y, w, h),
        3 => (1.0 - x - w, 1.0 - y - h, w, h),
        4 => (x, 1.0 - y - h, w, h),
        5 => (y, x, h, w),
        6 => (1.0 - y - h, x, h, w),
        7 => (1.0 - y - h, 1.0 - x - w, h, w),
        8 => (y, 1.0 - x - w, h, w),
        _ => (x, y, w, h),
    };
    AfArea {
        x,
        y,
        width: w,
        height: h,
        focused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_and_rotates() {
        assert!(region(f64::NAN, 0.0, 0.1, 0.1, Some(true), 1).is_none());
        assert!(region(0.9, 0.0, 0.2, 0.1, Some(true), 1).is_none());
        let r = region(0.1, 0.2, 0.3, 0.4, Some(false), 6).unwrap();
        assert!((r.x - 0.4).abs() < 1e-10 && (r.y - 0.1).abs() < 1e-10);
        assert_eq!(r.focused, Some(false));
    }
    #[test]
    fn absent_metadata_is_empty() {
        assert!(from_tags(&[]).is_empty());
    }
    #[test]
    fn pentax_area_requires_autofocus_mode() {
        let mut area = tag("ContrastDetectAFArea", "328 208 64 64");
        area.group.family1 = "Pentax".into();
        let mut mode = tag("FocusMode", "");
        mode.group.family1 = "Pentax".into();
        assert!(from_tags(std::slice::from_ref(&area)).is_empty());
        for (value, expected) in [
            (0x03, 0),
            (0x10, 1),
            (0x11, 1),
            (0x12, 1),
            (0x110, 1),
            (0x111, 1),
            (0x112, 1),
            (0x20, 1),
            (0x21, 1),
            (0x120, 1),
        ] {
            mode.raw_value = exiftool_rs::Value::U16(value);
            assert_eq!(from_tags(&[area.clone(), mode.clone()]).len(), expected);
        }
    }
    #[test]
    fn panasonic_normalized_area_is_rotated_without_inventing_focus_status() {
        let mut center = tag("AFPointPosition", "0.6650390625 0.1826171875");
        center.group.family1 = "Panasonic".into();
        let mut size = tag("AFAreaSize", "0.125 0.0830078125");
        size.group.family1 = "Panasonic".into();
        let mut orientation = tag("Orientation", "8");
        orientation.group.family1 = "IFD0".into();
        orientation.raw_value = exiftool_rs::Value::U16(8);
        let areas = from_tags(&[center, size, orientation]);
        let [area] = areas.as_slice() else {
            panic!("expected one Panasonic AF area");
        };
        assert_eq!((area.width, area.height), (0.0830078125, 0.125));
        assert_eq!((area.x, area.y), (0.14111328125, 0.2724609375));
        assert_eq!(area.focused, None);
    }
    fn tag(name: &str, value: &str) -> Tag {
        Tag {
            id: exiftool_rs::tag::TagId::Text(name.into()),
            name: name.into(),
            description: name.into(),
            group: exiftool_rs::tag::TagGroup {
                family0: "MakerNotes".into(),
                ..Default::default()
            },
            raw_value: exiftool_rs::Value::String(value.into()),
            print_value: value.into(),
            priority: 0,
        }
    }
    #[test]
    fn canon_only_marks_selected_or_confirmed_points() {
        let mut tags = vec![
            tag("AFImageWidth", "1000"),
            tag("AFImageHeight", "800"),
            tag("AFAreaXPositions", "-100 0 100"),
            tag("AFAreaYPositions", "0 100 0"),
            tag("AFAreaWidth", "50"),
            tag("AFAreaHeight", "40"),
            tag("AFPointsSelected", "0,1"),
            tag("AFPointsInFocus", "1"),
        ];
        let r = from_tags(&tags);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].focused, None);
        assert_eq!(r[1].focused, Some(true));
        assert!((r[1].y - 0.35).abs() < 1e-10);
        tags.pop(); // A selected point alone does not prove failure.
        let selected = from_tags(&tags);
        assert_eq!(selected.len(), 2);
        assert!(selected.iter().all(|area| area.focused.is_none()));
    }
    fn camera_tag(name: &str, value: &str) -> Tag {
        let mut tag = tag(name, value);
        tag.group.family0 = "EXIF".into();
        tag.group.family1 = "IFD0".into();
        tag
    }

    #[test]
    fn canon_compact_y_axis_differs_from_eos_without_affecting_other_makers() {
        let mut tags = vec![
            camera_tag("Make", "Canon"),
            tag("CameraType", "Compact"),
            tag("AFImageWidth", "4352"),
            tag("AFImageHeight", "2904"),
            tag("AFAreaXPositions", "163"),
            tag("AFAreaYPositions", "-489"),
            tag("AFAreaWidths", "783"),
            tag("AFAreaHeights", "590"),
            tag("AFPointsInFocus", "0"),
        ];
        let compact = from_tags(&tags);
        assert_eq!(compact.len(), 1);
        assert!((compact[0].y - (0.5 + (-489.0 - 295.0) / 2904.0)).abs() < 1e-10);
        assert_eq!(compact[0].focused, Some(true));
        tags[1].print_value = "EOS High-end".into();
        let eos = from_tags(&tags);
        assert!((eos[0].y - (0.5 + (489.0 - 295.0) / 2904.0)).abs() < 1e-10);
        tags[0].print_value = "Other camera".into();
        tags[1].print_value = "Compact".into();
        assert!((from_tags(&tags)[0].y - eos[0].y).abs() < 1e-10);
    }

    #[test]
    fn only_original_canon_5d_uses_canon_image_dimensions() {
        let mut tags = vec![
            camera_tag("Make", "Canon"),
            camera_tag("Model", "Canon EOS 5D"),
            tag("AFImageWidth", "4992"),
            tag("AFImageHeight", "3328"),
            tag("CanonImageWidth", "4368"),
            tag("CanonImageHeight", "2912"),
            tag("AFAreaXPositions", "0"),
            tag("AFAreaYPositions", "0"),
            tag("AFAreaWidth", "119"),
            tag("AFAreaHeight", "119"),
            tag("AFPointsInFocus", "0"),
        ];
        let original = from_tags(&tags);
        assert_eq!(original.len(), 1);
        assert!((original[0].width - 119.0 / 4368.0).abs() < 1e-10);
        assert!((original[0].height - 119.0 / 2912.0).abs() < 1e-10);
        for model in [
            "Canon EOS 5D Mark II",
            "Canon EOS 5D Mark III",
            "Canon EOS 5D Mark IV",
        ] {
            tags[1].print_value = model.into();
            assert!((from_tags(&tags)[0].width - 119.0 / 4992.0).abs() < 1e-10);
        }
        tags[1].print_value = "Canon EOS 5D".into();
        tags[4].print_value = "0".into();
        assert!(from_tags(&tags).is_empty()); // Missing reference size must not produce a guessed box.
    }

    fn gr_iv_tags(raw: &str) -> Vec<Tag> {
        let mut areas = tag("AFAreas", "248,168(in-focus)");
        areas.group.family1 = "Pentax".into();
        areas.raw_value = exiftool_rs::Value::String(raw.into());
        vec![camera_tag("Model", "RICOH GR IV"), areas]
    }

    #[test]
    fn gr_iv_uses_raw_coordinates_and_preserves_unknown_focus() {
        let tags = gr_iv_tags(
            "720 480 248 168 112 72 15 720 480 400 240 80 48 11 720 480 100 100 20 20 3",
        );
        let areas = from_tags(&tags);
        assert_eq!(areas.len(), 2);
        assert!((areas[0].x - 192.0 / 720.0).abs() < 1e-10);
        assert!((areas[0].y - 132.0 / 480.0).abs() < 1e-10);
        assert!((areas[0].width - 112.0 / 720.0).abs() < 1e-10);
        assert!((areas[0].height - 72.0 / 480.0).abs() < 1e-10);
        assert_eq!(areas[0].focused, Some(true));
        assert_eq!(areas[1].focused, None);
    }

    #[test]
    fn gr_iv_rejects_invalid_geometry_and_unrelated_metadata() {
        for raw in [
            "",
            "720 480 248",
            "720 480 bad 168 112 72 15",
            "0 480 248 168 112 72 15",
            "720 480 248 168 0 0 15",
            "720 480 700 168 112 72 15",
        ] {
            assert!(from_tags(&gr_iv_tags(raw)).is_empty(), "{raw}");
        }
        let mut tags = gr_iv_tags("720 480 248 168 112 72 15");
        tags[1].group.family1 = "Olympus".into();
        assert!(from_tags(&tags).is_empty());
        tags[1].group.family1 = "Pentax".into();
        tags[1].group.family0 = "XMP".into();
        assert!(from_tags(&tags).is_empty());
        tags[1].group.family0 = "MakerNotes".into();
        tags[0].print_value = "RICOH GR III".into();
        assert!(from_tags(&tags).is_empty());
    }

    #[test]
    fn gr_iv_applies_exif_orientation() {
        let mut tags = gr_iv_tags("720 480 248 168 112 72 15");
        let mut orientation = camera_tag("Orientation", "Rotate 90 CW");
        orientation.raw_value = exiftool_rs::Value::U32(6);
        tags.push(orientation);
        let area = from_tags(&tags).pop().unwrap();
        assert!((area.x - 276.0 / 480.0).abs() < 1e-10);
        assert!((area.y - 192.0 / 720.0).abs() < 1e-10);
        assert!((area.width - 72.0 / 480.0).abs() < 1e-10);
        assert!((area.height - 112.0 / 720.0).abs() < 1e-10);
    }

    fn nikon_note() -> Vec<u8> {
        let mut data = b"Nikon\0\x02\x10\0\0II\x2a\0\x08\0\0\0".to_vec();
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&0xb7u16.to_le_bytes());
        data.extend_from_slice(&7u16.to_le_bytes());
        data.extend_from_slice(&80u32.to_le_bytes());
        data.extend_from_slice(&26u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        let start = data.len();
        data.resize(start + 80, 0);
        data[start..start + 4].copy_from_slice(b"0402");
        data[start + 7] = 1;
        for (p, v) in [
            (0x3e, 1000u16),
            (0x40, 800),
            (0x42, 500),
            (0x44, 400),
            (0x46, 100),
            (0x48, 80),
        ] {
            data[start + p..start + p + 2].copy_from_slice(&v.to_le_bytes());
        }
        data
    }
    #[test]
    fn nikon_binary_status_and_missing_data() {
        let mut data = nikon_note();
        let start = data.len() - 80;
        assert_eq!(nikon_maker_note(&data, 1).unwrap().focused, Some(false));
        data[start + 0x4a] = 1;
        assert_eq!(nikon_maker_note(&data, 1).unwrap().focused, Some(true));
        data[start + 0x4a] = 2;
        assert!(nikon_maker_note(&data, 1).is_none());
        data[start + 7] = 0;
        assert!(nikon_maker_note(&data, 1).is_none());
        for len in 0..data.len() {
            assert!(nikon_maker_note(&data[..len], 1).is_none());
        }
    }
    #[test]
    fn fallback_skips_other_cameras_and_known_unsupported_nikon_data() {
        assert!(!needs_nikon_fallback(&[tag("Make", "Canon")]));
        let mut tags = vec![
            tag("Make", "NIKON CORPORATION"),
            tag("AFInfo2Version", "0200"),
        ];
        assert!(!needs_nikon_fallback(&tags));
        tags[1].print_value = "0100".into();
        assert!(needs_nikon_fallback(&tags));
        tags[1].print_value = "0401".into();
        assert!(needs_nikon_fallback(&tags));
        tags.push(tag("AFCoordinatesAvailable", "No"));
        assert!(!needs_nikon_fallback(&tags));
    }

    fn key(path: &str, version: u64) -> CacheKey {
        CacheKey {
            path: path.into(),
            modified: SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(version),
            size: 100,
        }
    }

    #[test]
    fn cache_reuses_empty_results_and_invalidates_versions() {
        let mut cache = AreaCache::default();
        let original = cache.entry(key("photo.nef", 1));
        original.set(Ok(vec![])).unwrap();
        assert!(Arc::ptr_eq(&original, &cache.entry(key("photo.nef", 1))));
        let changed = cache.entry(key("photo.nef", 2));
        assert!(!Arc::ptr_eq(&original, &changed));
        assert!(changed.get().is_none());
        let mut resized = key("photo.nef", 2);
        resized.size = 101;
        assert!(!Arc::ptr_eq(&changed, &cache.entry(resized)));
        assert_eq!(cache.0.len(), 1);
        for i in 0..CACHE_CAPACITY + 1 {
            cache.entry(key(&format!("{i}.nef"), 1));
        }
        assert_eq!(cache.0.len(), CACHE_CAPACITY);
    }

    #[test]
    fn concurrent_panes_parse_the_same_file_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let mut cache = AreaCache::default();
        let calls = AtomicUsize::new(0);
        let cell = cache.entry(key("photo.nef", 1));
        std::thread::scope(|scope| {
            for _ in 0..4 {
                let cell = cell.clone();
                let calls = &calls;
                scope.spawn(move || {
                    cell.get_or_init(|| {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Ok(vec![])
                    });
                });
            }
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn all_exif_orientations_keep_area_geometry_and_unknown_state() {
        let expected = [
            (0.1, 0.2, 0.3, 0.4),
            (0.6, 0.2, 0.3, 0.4),
            (0.6, 0.4, 0.3, 0.4),
            (0.1, 0.4, 0.3, 0.4),
            (0.2, 0.1, 0.4, 0.3),
            (0.4, 0.1, 0.4, 0.3),
            (0.4, 0.6, 0.4, 0.3),
            (0.2, 0.6, 0.4, 0.3),
        ];
        for (i, (x, y, w, h)) in expected.into_iter().enumerate() {
            let area = region(0.1, 0.2, 0.3, 0.4, None, (i + 1) as u8).unwrap();
            assert!((area.x - x).abs() < 1e-10);
            assert!((area.y - y).abs() < 1e-10);
            assert!((area.width - w).abs() < 1e-10);
            assert!((area.height - h).abs() < 1e-10);
            assert!(area.focused.is_none());
        }
    }

    #[test]
    fn nikon_coordinates_require_availability_and_do_not_invent_a_result() {
        let mut tags = vec![
            tag("AFImageWidth", "1000"),
            tag("AFImageHeight", "800"),
            tag("AFAreaXPosition", "500"),
            tag("AFAreaYPosition", "400"),
            tag("AFAreaWidth", "100"),
            tag("AFAreaHeight", "80"),
        ];
        assert!(from_tags(&tags).is_empty());
        tags.push(tag("AFCoordinatesAvailable", "Yes"));
        assert_eq!(from_tags(&tags).len(), 1);
        assert_eq!(from_tags(&tags)[0].focused, None);
        tags.push(tag("FocusResult", "Out of Focus"));
        assert_eq!(from_tags(&tags)[0].focused, Some(false));
        tags.last_mut().unwrap().print_value = "Focus".into();
        assert_eq!(from_tags(&tags)[0].focused, Some(true));
    }

    fn nikon_point_tags(primary: &str, used: &str, schema: &str) -> Vec<Tag> {
        vec![
            camera_tag("Make", "NIKON CORPORATION"),
            camera_tag("Model", "NIKON D3X"),
            tag("AFInfo2Version", "0100"),
            tag("AFDetectionMethod", "Phase Detect"),
            tag("FocusPointSchema", schema),
            tag("PrimaryAFPoint", primary),
            tag("AFPointsUsed", used),
        ]
    }

    fn nikon1_point_tags(primary: &str, used: &str) -> Vec<Tag> {
        vec![
            camera_tag("Make", "NIKON CORPORATION"),
            camera_tag("Model", "NIKON 1 V1"),
            tag("AFInfo2Version", "0200"),
            tag("PhaseDetectAF", "On (73-point)"),
            tag("PrimaryAFPoint", primary),
            tag("AFPointsUsed", used),
        ]
    }

    fn nikon11_point_tags(primary: &str, used: &str) -> Vec<Tag> {
        vec![
            camera_tag("Make", "NIKON CORPORATION"),
            camera_tag("Model", "NIKON D90"),
            tag("AFInfo2Version", "0100"),
            tag("AFDetectionMethod", "Phase Detect"),
            tag("FocusPointSchema", "11-point"),
            tag("PrimaryAFPoint", primary),
            tag("AFPointsUsed", used),
        ]
    }

    fn nikon1_new_point_tags(primary: &str, used: &str) -> Vec<Tag> {
        vec![
            camera_tag("Make", "NIKON CORPORATION"),
            camera_tag("Model", "NIKON 1 S2"),
            tag("AFInfo2Version", "0201"),
            tag("PhaseDetectAF", "On (5)"),
            tag("PrimaryAFPoint", primary),
            tag("AFPointsUsed", used),
        ]
    }

    #[test]
    fn legacy_nikon_af_point_uses_eleven_point_layout() {
        let tags = vec![
            camera_tag("Make", "NIKON CORPORATION"),
            camera_tag("Model", "NIKON D1X"),
            tag("AFPoint", "Mid-left"),
            tag("AFPointsInFocus", "Center"),
        ];
        let areas = from_tags(&tags);
        assert_eq!(areas.len(), 1);
        assert!((areas[0].x - (142.0 / 448.0 - 14.0 / 448.0 / 2.0)).abs() < 1e-9);
        assert!((areas[0].y - (147.5 / 297.0 - 14.0 / 297.0 / 2.0)).abs() < 1e-9);
    }

    #[test]
    fn nikon11_all_points_expands_to_the_full_layout() {
        let areas = from_tags(&nikon11_point_tags("(none)", "All 11 Points"));
        assert_eq!(areas.len(), 11);
        assert!(areas.iter().any(|area| (area.x + area.width / 2.0 - 223.5 / 448.0).abs() < 1e-9));
        assert!(areas.iter().any(|area| (area.x + area.width / 2.0 - 91.0 / 448.0).abs() < 1e-9));
    }

    #[test]
    fn nikon11_point_layout_uses_named_positions() {
        let areas = from_tags(&nikon11_point_tags(
            "Center",
            "Center, Mid-left, Upper-left, Lower-left, Far Left, Mid-right, Upper-right, Lower-right",
        ));
        assert_eq!(areas.len(), 8);
        let point = |name: &str| {
            areas.iter().find(|area| {
                let cx = area.x + area.width / 2.0;
                let cy = area.y + area.height / 2.0;
                match name {
                    "Center" => (cx - 223.5 / 448.0).abs() < 1e-9 && (cy - 147.5 / 297.0).abs() < 1e-9,
                    "Far Left" => (cx - 91.0 / 448.0).abs() < 1e-9 && (cy - 147.5 / 297.0).abs() < 1e-9,
                    "Upper-left" => (cx - 142.0 / 448.0).abs() < 1e-9 && (cy - 104.0 / 297.0).abs() < 1e-9,
                    _ => false,
                }
            })
        };
        assert!(point("Center").is_some());
        assert!(point("Far Left").is_some());
        assert!(point("Upper-left").is_some());
    }

    #[test]
    fn nikon1_new_phase_detect_points_use_eleven_row_grid() {
        let areas = from_tags(&nikon1_new_point_tags("F5", "F5"));
        assert_eq!(areas.len(), 1);
        assert!((areas[0].x - (4.5 / 15.0 - 164.0 / 239.0 / 15.0 / 2.0)).abs() < 1e-9);
        assert!((areas[0].y - (5.5 / 11.0 - 164.0 / 252.0 / 9.0 / 2.0)).abs() < 1e-9);
    }

    #[test]
    fn nikon1_phase_detect_points_use_the_15x9_grid() {
        let tags = nikon1_point_tags("E8 (Center)", "E7,E8");
        let areas = from_tags(&tags);
        assert_eq!(areas.len(), 2);
        assert!((areas[0].x - (6.5 / 15.0 - 164.0 / 239.0 / 15.0 / 2.0)).abs() < 1e-9);
        assert!((areas[0].y - (0.5 - 164.0 / 252.0 / 9.0 / 2.0)).abs() < 1e-9);
        assert!((areas[1].x - (0.5 - 164.0 / 239.0 / 15.0 / 2.0)).abs() < 1e-9);
    }

    #[test]
    fn nikon_point_only_51_uses_grid_and_orientation() {
        let mut tags = nikon_point_tags("A8", "(none)", "51-point");
        let areas = from_tags(&tags);
        assert_eq!(areas.len(), 1);
        assert!((areas[0].x - (0.619016 - 164.0 / 6016.0 / 2.0)).abs() < 1e-9);
        assert!((areas[0].y - (0.374253 - 164.0 / 4016.0 / 2.0)).abs() < 1e-9);
        assert!((areas[0].width - 164.0 / 6016.0).abs() < 1e-9);
        assert!((areas[0].height - 164.0 / 4016.0).abs() < 1e-9);
        assert_eq!(areas[0].focused, None);

        let mut orientation = camera_tag("Orientation", "Rotate 270 CW");
        orientation.raw_value = exiftool_rs::Value::U32(8);
        tags.push(orientation);
        let rotated = from_tags(&tags);
        assert_eq!(rotated.len(), 1);
        assert!((rotated[0].x - (0.374253 - 164.0 / 4016.0 / 2.0)).abs() < 1e-9);
        assert!((rotated[0].y - (1.0 - 0.619016 - 164.0 / 6016.0 / 2.0)).abs() < 1e-9);
        assert!((rotated[0].width - 164.0 / 4016.0).abs() < 1e-9);
        assert!((rotated[0].height - 164.0 / 6016.0).abs() < 1e-9);
    }

    #[test]
    fn nikon_point_only_uses_used_points_and_39_point_grid() {
        let used = from_tags(&nikon_point_tags("E2", "E2,E5", "51-point"));
        assert_eq!(used.len(), 2);
        assert!((used[0].x - (0.380485 - 164.0 / 6016.0 / 2.0)).abs() < 1e-9);
        assert!((used[1].x - (0.5 - 164.0 / 6016.0 / 2.0)).abs() < 1e-9);

        let thirty_nine = from_tags(&nikon_point_tags("A1 (Center)", "(none)", "39-point"));
        assert_eq!(thirty_nine.len(), 1);
        assert!((thirty_nine[0].x - (0.460106 - 164.0 / 6016.0 / 2.0)).abs() < 1e-9);
    }

    #[test]
    fn nikon_point_fallback_treats_zero_rectangles_as_absent() {
        let mut tags = nikon_point_tags("A8", "(none)", "51-point");
        for (name, value) in [
            ("AFCoordinatesAvailable", "No"),
            ("AFImageWidth", "0"),
            ("AFImageHeight", "0"),
            ("AFAreaXPosition", "0"),
            ("AFAreaYPosition", "0"),
            ("AFAreaWidth", "0"),
            ("AFAreaHeight", "0"),
        ] {
            tags.push(tag(name, value));
        }
        let areas = from_tags(&tags);
        assert_eq!(areas.len(), 1);
        assert!((areas[0].width - 164.0 / 6016.0).abs() < 1e-9);
    }

    #[test]
    fn nikon_point_fallback_keeps_explicit_geometry_authoritative() {
        let mut tags = nikon_point_tags("A8", "(none)", "51-point");
        for (name, value) in [
            ("AFCoordinatesAvailable", "Yes"),
            ("AFImageWidth", "1000"),
            ("AFImageHeight", "800"),
            ("AFAreaXPosition", "500"),
            ("AFAreaYPosition", "400"),
            ("AFAreaWidth", "100"),
            ("AFAreaHeight", "80"),
        ] {
            tags.push(tag(name, value));
        }
        let areas = from_tags(&tags);
        assert_eq!(areas.len(), 1);
        assert!((areas[0].width - 0.1).abs() < 1e-9);
        assert!((areas[0].height - 0.1).abs() < 1e-9);
    }

    #[test]
    fn minolta_spot_focus_uses_full_image_coordinates() {
        let mut focus_mode = tag("FocusMode", "");
        focus_mode.group.family1 = "Minolta".into();
        focus_mode.raw_value = exiftool_rs::Value::U16(0);
        let mut focus_area = tag("FocusArea", "");
        focus_area.group.family1 = "Minolta".into();
        focus_area.raw_value = exiftool_rs::Value::U16(1);
        let mut x = tag("SpotFocusPointX", "1760");
        x.group.family1 = "Minolta".into();
        let mut y = tag("SpotFocusPointY", "1520");
        y.group.family1 = "Minolta".into();
        let mut width = tag("ImageWidth", "2560");
        width.group.family1 = "MinoltaRaw".into();
        let mut height = tag("ImageHeight", "1920");
        height.group.family1 = "MinoltaRaw".into();
        let areas = from_tags(&[focus_mode, focus_area, x, y, width, height]);
        assert_eq!(areas.len(), 1);
        assert!((areas[0].x - 1760.0 / 2560.0).abs() < 1e-9);
        assert!((areas[0].y - 1520.0 / 1920.0).abs() < 1e-9);
    }

    #[test]
    fn ricoh_manual_af_area_prefers_full_image_position() {
        let mut x = tag("AFAreaXPosition", "1969");
        x.group.family1 = "Ricoh".into();
        let mut y = tag("AFAreaYPosition", "1311");
        y.group.family1 = "Ricoh".into();
        let mut width = tag("ImageWidth", "4960");
        width.group.family1 = "SubIFD".into();
        let mut height = tag("ImageHeight", "3280");
        height.group.family1 = "SubIFD".into();
        let areas = from_tags(&[x, y, width, height]);
        assert_eq!(areas.len(), 1);
        assert!((areas[0].x - 1969.0 / 4960.0).abs() < 1e-9);
        assert!((areas[0].y - 1311.0 / 3280.0).abs() < 1e-9);
    }

    #[test]
    fn pentax_center_focus_uses_a_center_point() {
        let mut in_focus = tag("AFPointsInFocus", "Center (horizontal)");
        in_focus.group.family1 = "Pentax".into();
        let mut mode = tag("FocusMode", "");
        mode.group.family1 = "Pentax".into();
        mode.raw_value = exiftool_rs::Value::U16(0x10);
        let areas = from_tags(&[in_focus, mode]);
        assert_eq!(areas.len(), 1);
        assert_eq!((areas[0].x, areas[0].y), (0.5, 0.5));
        assert_eq!(areas[0].focused, Some(true));
    }

    #[test]
    fn sony_center_focus_uses_a_center_point() {
        let mut selected = tag("AFPointSelected", "Auto");
        selected.group.family1 = "Sony".into();
        let mut point = tag("AFPoint", "Center (vertical)");
        point.group.family1 = "Sony".into();
        let mut mode = tag("FocusMode", "AF-S");
        mode.group.family1 = "Sony".into();
        let areas = from_tags(&[selected, point, mode]);
        assert_eq!(areas.len(), 1);
        assert_eq!((areas[0].x, areas[0].y), (0.5, 0.5));
    }

    #[test]
    fn legacy_canon_center_focus_uses_a_center_point() {
        let mut selected = tag("AFPoint", "Center");
        selected.group.family1 = "Canon".into();
        let mut in_focus = tag("AFPointsInFocus", "Center");
        in_focus.group.family1 = "Canon".into();
        let mut mode = tag("FocusMode", "One-shot AF");
        mode.group.family1 = "Canon".into();
        let areas = from_tags(&[selected, in_focus, mode]);
        assert_eq!(areas.len(), 1);
        assert_eq!((areas[0].x, areas[0].y), (0.5, 0.5));
        assert_eq!(areas[0].focused, Some(true));
    }

    #[test]
    fn sigma_center_focus_uses_a_center_point() {
        let mut point = tag("AFPoint", "Center,Center");
        point.group.family1 = "Sigma".into();
        let mut mode = tag("AFMode", "AF-S");
        mode.group.family1 = "Sigma".into();
        let areas = from_tags(&[point, mode]);
        assert_eq!(areas.len(), 1);
        assert_eq!((areas[0].x, areas[0].y), (0.5, 0.5));
    }

    fn nikon_tiff() -> Vec<u8> {
        let mut note = nikon_note();
        let start = note.len() - 80;
        note[start + 0x4a] = 1;
        let mut data = b"II\x2a\0\x08\0\0\0".to_vec();
        data.extend_from_slice(&3u16.to_le_bytes());
        for (tag, kind, count, value) in [
            (0x10fu16, 2u16, 6u32, 50u32),
            (0x112, 3, 1, 6),
            (0x8769, 4, 1, 56),
        ] {
            data.extend_from_slice(&tag.to_le_bytes());
            data.extend_from_slice(&kind.to_le_bytes());
            data.extend_from_slice(&count.to_le_bytes());
            data.extend_from_slice(&value.to_le_bytes());
        }
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(b"NIKON\0");
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&0x927cu16.to_le_bytes());
        data.extend_from_slice(&7u16.to_le_bytes());
        data.extend_from_slice(&(note.len() as u32).to_le_bytes());
        data.extend_from_slice(&74u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&note);
        data
    }

    #[test]
    fn reads_nikon_jpeg_and_raw_with_current_metadata_backend() {
        let tiff = nikon_tiff();
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
        jpeg.extend_from_slice(b"Exif\0\0");
        jpeg.extend_from_slice(&tiff);
        jpeg.extend_from_slice(&[0xff, 0xd9]);
        for (suffix, bytes) in [("JPG", &jpeg), ("NEF", &tiff)] {
            let path =
                std::env::temp_dir().join(format!("lap-af-{}.{suffix}", uuid::Uuid::new_v4()));
            std::fs::write(&path, bytes).unwrap();
            let regions = read(path.to_str().unwrap());
            std::fs::remove_file(path).unwrap();
            assert_eq!(regions.len(), 1, "{suffix}");
            assert_eq!(regions[0].focused, Some(true));
            assert!((regions[0].x - 0.45).abs() < 1e-10);
        }
    }

    #[test]
    fn sample_directory_stress() {
        let Ok(dir) = std::env::var("LAP_AF_AREA_SAMPLE_DIR") else {
            return;
        };
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if !path.is_file() {
                continue;
            }
            eprintln!("AF Area stress: {}", path.display());
            let start = std::time::Instant::now();
            let areas = read(&path.to_string_lossy());
            eprintln!(
                "  {} areas, {:?}, {:?}",
                areas.len(),
                start.elapsed(),
                areas
            );
        }
    }
    #[test]
    fn sample_nikon() {
        let Ok(dir) = std::env::var("LAP_AF_AREA_SAMPLE_DIR") else {
            return;
        };
        for name in ["DSC_0028.JPG", "DSC_0028.NEF"] {
            let regions = read(&std::path::Path::new(&dir).join(name).to_string_lossy());
            assert_eq!(regions.len(), 1, "{name}");
            assert_eq!(regions[0].focused, Some(true), "{name}");
            assert!((regions[0].x - (4461.0 - 170.0) / 6048.0).abs() < 1e-6);
        }
    }
}
