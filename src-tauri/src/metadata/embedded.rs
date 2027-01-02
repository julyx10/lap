//! Read-only embedded metadata. Existing EXIF/LibRaw values remain authoritative.
//! Keep the backend boundary here so unsupported formats never prevent import.
use super::schema::{self, CaptureField};
use crate::metadata::keywords::push_keyword;
use exiftool_rs::{ExifTool, Options, Tag, Value};
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct Metadata {
    pub title: Option<String>,
    pub headline: Option<String>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub artist: Option<String>,
    pub copyright: Option<String>,
    pub description: Option<String>,
    pub software: Option<String>,
    pub icc_profile: Option<String>,
    pub color_space: Option<String>,
    pub bit_depth: Option<u16>,
    pub lens_make: Option<String>,
    pub lens_model: Option<String>,
    pub date: Option<String>,
    pub digitized_date: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub altitude: Option<f64>,
    pub sublocation: Option<String>,
    pub city: Option<String>,
    pub state: Option<String>,
    pub country: Option<String>,
    pub country_code: Option<String>,
    pub organization: crate::metadata::xmp::XmpMetadata,
}

// A single entry per scanning thread avoids parsing twice (file info + DB import).
// Cache only mapped values, not the potentially large full tag collection.
thread_local! {
    static LAST: std::cell::RefCell<Option<(String, Metadata)>> = const { std::cell::RefCell::new(None) };
    // Each worker initializes the interpreter once and releases it on exit.
    static READER: ExifTool = ExifTool::with_options(read_options());
}

pub fn read(path: &Path) -> Metadata {
    try_read(path).unwrap_or_default()
}

pub(crate) fn try_read(path: &Path) -> std::io::Result<Metadata> {
    try_read_with_header(path, None, None, None)
}

pub(crate) fn try_read_with_header(
    path: &Path,
    metadata: Option<&std::fs::Metadata>,
    header: Option<&[u8]>,
    open_file: Option<&std::fs::File>,
) -> std::io::Result<Metadata> {
    let owned_info;
    let info = match metadata {
        Some(info) => info,
        None => {
            owned_info = std::fs::metadata(path)?;
            &owned_info
        }
    };
    if !info.is_file() {
        return Err(std::io::Error::other("Metadata source is not a regular file"));
    }
    if crate::t_utils::is_cloud_only(info) {
        return Ok(Metadata::default());
    }
    let file_len = info.len();
    let key = format!(
        "{}:{:?}:{}",
        path.display(),
        info.modified().ok(),
        file_len
    );
    LAST.with(|cache| {
        if let Some((previous, values)) = cache.borrow().as_ref() {
            if previous == &key {
                return Ok(values.clone());
            }
        }
        // Resolve URI-aware XMP flags separately: backend tags do not expose
        // namespace URIs for unregistered schemas.
        let values = read_uncached_with_header(path, file_len, header, open_file)?;
        *cache.borrow_mut() = Some((key, values.clone()));
        Ok(values)
    })
}

/// Fast JPEG marker walker: returns true if an APP13 (0xFFED, legacy binary IPTC/Photoshop)
/// segment appears before SOS (0xFFDA). Runs in microseconds with zero allocations.
fn jpeg_has_app13(bytes: &[u8]) -> bool {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return false;
    }
    let mut pos = 2usize;
    while pos + 1 < bytes.len() {
        if bytes[pos] != 0xFF {
            return false;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            return false;
        }
        let marker = bytes[pos];
        pos += 1;
        if marker == 0xDA || marker == 0xD9 {
            // SOS or EOI: metadata segments precede image data.
            return false;
        }
        if marker == 0xED {
            return true;
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        if pos + 2 > bytes.len() {
            return false;
        }
        let len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if len < 2 || pos + len > bytes.len() {
            return false;
        }
        pos += len;
    }
    false
}

/// Inspects a pre-read JPEG prefix and returns `Some((has_app13, end_offset))`
/// iff all pre-scan metadata segments fit completely within `bytes` (reaching
/// SOS `0xFFDA` or EOI `0xFFD9` without any truncated segment). `end_offset` is
/// the exclusive byte offset immediately past the SOS/EOI marker. Returns
/// `None` if `bytes` is not a JPEG or its metadata extends past `bytes`.
pub(crate) fn jpeg_header_status(bytes: &[u8]) -> Option<(bool, usize)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut pos = 2usize;
    let mut has_app13 = false;
    while pos + 1 < bytes.len() {
        if bytes[pos] != 0xFF {
            return None;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            return None;
        }
        let marker = bytes[pos];
        pos += 1;
        if marker == 0x00 {
            return None;
        }
        if marker == 0xDA || marker == 0xD9 {
            return Some((has_app13, pos));
        }
        if marker == 0xED {
            has_app13 = true;
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        if pos + 2 > bytes.len() {
            return None;
        }
        let len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if len < 2 || pos + len > bytes.len() {
            return None;
        }
        pos += len;
    }
    None
}

#[cfg(test)]
fn read_uncached(path: &Path) -> std::io::Result<Metadata> {
    let file_len = std::fs::metadata(path)?.len();
    read_uncached_with_header(path, file_len, None, None)
}

// The path API avoids the full-file copy performed by the backend's bytes API.
// Map separately for bounded, namespace-aware XMP extraction.
fn read_uncached_with_header(
    path: &Path,
    file_len: u64,
    header: Option<&[u8]>,
    open_file: Option<&std::fs::File>,
) -> std::io::Result<Metadata> {
    use std::io::Read;
    if file_len == 0 {
        return Ok(Metadata::default());
    }

    // Fast paths when the caller already read a prefix of the file: avoid
    // reopening the file and avoid mapping multi-megabyte files over SMB/disk
    // whenever all container-designated metadata fits inside `header`.
    if let Some(hdr) = header {
        let header_is_whole_file = hdr.len() as u64 == file_len;
        if let Some((has_app13, end_offset)) = jpeg_header_status(hdr) {
            if !has_app13 {
                return Ok(from_jpeg_fast(&hdr[..end_offset]));
            }
            // All pre-scan metadata segments (EXIF, XMP, ICC, APP13/IPTC, SOF)
            // sit before SOS (`0xFFDA`). Feed them directly to `exiftool-rs`
            // from RAM with an EOI terminator instead of reopening and reading
            // the full multi-megabyte JPEG over disk/SMB.
            let mut jpeg_head = Vec::with_capacity(end_offset + 2);
            jpeg_head.extend_from_slice(&hdr[..end_offset]);
            if !jpeg_head.ends_with(&[0xFF, 0xD9]) {
                jpeg_head.extend_from_slice(&[0xFF, 0xD9]);
            }
            let tags = READER
                .with(|reader| reader.extract_info_from_bytes(&jpeg_head, path))
                .map_err(std::io::Error::other)?;
            return Ok(from_embedded(&hdr[..end_offset], &tags));
        }
        if hdr.starts_with(&[0xFF, 0xD8]) && header_is_whole_file {
            if !jpeg_has_app13(hdr) {
                return Ok(from_jpeg_fast(hdr));
            }
            let tags = READER
                .with(|reader| reader.extract_info(path))
                .map_err(std::io::Error::other)?;
            return Ok(from_embedded(hdr, &tags));
        }
        if hdr.starts_with(b"8BPS") || hdr.get(4..8) == Some(b"ftyp") {
            let tags = READER
                .with(|reader| reader.extract_info(path))
                .map_err(std::io::Error::other)?;
            return Ok(from_embedded(hdr, &tags));
        }
        if xmp_packets::tiff_ifd0_xmp_contained_in_header(hdr) || header_is_whole_file {
            let tags = READER
                .with(|reader| reader.extract_info(path))
                .map_err(std::io::Error::other)?;
            return Ok(from_embedded(hdr, &tags));
        }
    }

    let owned_file;
    let file_ref: &std::fs::File = match open_file {
        Some(f) => f,
        None => {
            owned_file = std::fs::File::open(path)?;
            &owned_file
        }
    };
    let mut magic_buf = [0u8; 12];
    let magic: &[u8] = if let Some(hdr) = header {
        &hdr[..hdr.len().min(12)]
    } else if open_file.is_some() {
        let n = std::fs::File::open(path)?.read(&mut magic_buf)?;
        &magic_buf[..n]
    } else {
        let n = (&*file_ref).read(&mut magic_buf)?;
        &magic_buf[..n]
    };

    // Pure-Rust fast path for standard JPEGs without legacy APP13 (binary IPTC):
    // EXIF is parsed by kamadak-exif, and XMP/SOF/ICC markers are parsed directly
    // without invoking the exiftool-rs interpreter. Bound the slice to SOS so
    // EXIF fallback scans never traverse multi-MB compressed image payloads.
    if magic.starts_with(&[0xFF, 0xD8]) {
        let map_or_buf = unsafe { memmap2::Mmap::map(file_ref) };
        match map_or_buf {
            Ok(bytes) => {
                if let Some((has_app13, end_offset)) = jpeg_header_status(&bytes) {
                    if !has_app13 {
                        return Ok(from_jpeg_fast(&bytes[..end_offset]));
                    }
                } else if !jpeg_has_app13(&bytes) {
                    return Ok(from_jpeg_fast(&bytes));
                }
                let tags = READER
                    .with(|reader| reader.extract_info(path))
                    .map_err(std::io::Error::other)?;
                return Ok(from_embedded(&bytes, &tags));
            }
            Err(_) => {
                let bytes = std::fs::read(path)?;
                if let Some((has_app13, end_offset)) = jpeg_header_status(&bytes) {
                    if !has_app13 {
                        return Ok(from_jpeg_fast(&bytes[..end_offset]));
                    }
                } else if !jpeg_has_app13(&bytes) {
                    return Ok(from_jpeg_fast(&bytes));
                }
                let tags = READER
                    .with(|reader| reader.extract_info(path))
                    .map_err(std::io::Error::other)?;
                return Ok(from_embedded(&bytes, &tags));
            }
        }
    }
    let tags = READER.with(|reader| reader.extract_info(path))
        .map_err(std::io::Error::other)?;
    // ISO BMFF (MP4/MOV/HEIC/AVIF/CR3) and PSD XMP packets are already returned
    // by exiftool-rs via the "XMP" tag; avoid mapping the full file.
    if magic.starts_with(b"8BPS") || magic.get(4..8) == Some(b"ftyp") {
        return Ok(from_embedded(magic, &tags));
    }
    // SAFETY: this is a read-only mapping, used synchronously and dropped before
    // returning. The source must not be truncated by another process while parsing.
    match unsafe { memmap2::Mmap::map(file_ref) } {
        Ok(bytes) => Ok(from_embedded(&bytes, &tags)),
        Err(_) => std::fs::read(path).map(|bytes| from_embedded(&bytes, &tags)),
    }
}

#[cfg(test)]
fn from_bytes(bytes: &[u8], path: &Path) -> Metadata {
    let Ok(tags) = ExifTool::with_options(read_options()).extract_info_from_bytes(bytes, path)
    else {
        return Metadata::default();
    };
    from_embedded(bytes, &tags)
}

fn read_options() -> Options {
    Options {
        duplicates: true,
        // Request the raw packet as well as parsed fields. In 1.0 the old PSD
        // resource / HEIF item reader helpers are no longer public.
        requested_tags: vec!["*".into(), "XMP".into()],
        ..Default::default()
    }
}

fn from_embedded(bytes: &[u8], tags: &[Tag]) -> Metadata {
    // Empty/unknown XMP properties may produce no backend tags at all.
    // The bounded container walker reads metadata blocks, never pixel payloads.
    let packets = embedded_packets(bytes, tags);
    let mut metadata = map_tags(tags, packets.is_empty());
    if !packets.is_empty() {
        // One bounded packet extraction and URI-aware parse for every schema.
        let pkt = crate::metadata::xmp::metadata_and_source_text_from_packets(
            &packets,
            embedded_description(tags, schema::EMBEDDED_DESCRIPTION),
        );
        let xmp = pkt.xmp;
        let source = pkt.source;
        metadata.title = source.title.or(metadata.title);
        metadata.headline = source.headline.or(metadata.headline);
        metadata.artist = source.creator.or(metadata.artist);
        metadata.copyright = source.copyright.or(metadata.copyright);
        metadata.software = source.software.or(metadata.software);
        metadata.sublocation = source.sublocation.or(metadata.sublocation);
        metadata.city = source.city.or(metadata.city);
        metadata.state = source.state.or(metadata.state);
        metadata.country = source.country.or(metadata.country);
        metadata.country_code = source.country_code.or(metadata.country_code);
        if let Some((lat, lon, _)) = pkt.gps {
            metadata.latitude = Some(lat);
            metadata.longitude = Some(lon);
        }
        if let Some(d) = pkt.date.filter(|d| crate::t_utils::meta_date_to_timestamp(d).is_some()) {
            metadata.date = Some(d);
        }
        metadata.organization.rating = xmp.rating.or(metadata.organization.rating);
        metadata.organization.culling_flag =
            xmp.culling_flag.or(metadata.organization.culling_flag);
        metadata.organization.favorite = xmp.favorite;
        if xmp.description.is_some() {
            metadata.organization.description = xmp.description;
        }
        if let Some(values) = xmp.tags {
            let tags = metadata.organization.tags.get_or_insert_with(Vec::new);
            for value in values {
                push_keyword(&value, tags);
            }
        }
        if let Some(values) = xmp.hierarchical_tags {
            let paths = metadata
                .organization
                .hierarchical_tags
                .get_or_insert_with(Vec::new);
            for value in values {
                push_keyword(&value, paths);
            }
        }
    }

    metadata
}

fn exif_ascii_text(field: &exif::Field) -> Option<String> {
    if let exif::Value::Ascii(ref vecs) = field.value {
        let mut parts: Vec<String> = Vec::new();
        for raw in vecs {
            let trimmed = raw.split(|&b| b == 0).next().unwrap_or(raw);
            let s = String::from_utf8_lossy(trimmed);
            let s = s.trim();
            if !s.is_empty() {
                parts.push(s.to_owned());
            }
        }
        if !parts.is_empty() {
            return Some(if parts.len() == 1 {
                parts.remove(0)
            } else {
                parts.join(", ")
            });
        }
    }
    None
}

fn exif_user_comment_text(field: &exif::Field, little_endian: bool) -> Option<String> {
    let raw = match &field.value {
        exif::Value::Undefined(bytes, _) | exif::Value::Byte(bytes) => bytes.as_slice(),
        exif::Value::Ascii(_) => return exif_ascii_text(field),
        _ => return None,
    };
    let decode_c_text = |payload: &[u8]| -> Option<String> {
        let before_nul = payload.split(|&b| b == 0).next().unwrap_or(payload);
        let s = String::from_utf8_lossy(before_nul);
        let trimmed = s.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    };
    let text = if raw.len() >= 8 && raw.starts_with(b"ASCII\0\0\0") {
        decode_c_text(&raw[8..])
    } else if raw.len() >= 8 && raw.starts_with(b"UNICODE\0") {
        let payload = &raw[8..];
        let (payload, is_le) = if payload.starts_with(&[0xFE, 0xFF]) {
            (&payload[2..], false)
        } else if payload.starts_with(&[0xFF, 0xFE]) {
            (&payload[2..], true)
        } else {
            (payload, little_endian)
        };
        decode_utf16_bytes(payload, is_le).map(|s| s.trim().to_owned())
    } else if raw.len() >= 8 && raw[..8].iter().all(|&b| b == 0) {
        decode_c_text(&raw[8..])
    } else {
        decode_c_text(raw)
    }?;
    (!text.is_empty() && !text.contains('\0')).then_some(text)
}

fn decode_utf16_bytes(bytes: &[u8], little_endian: bool) -> Option<String> {
    if bytes.len() % 2 != 0 {
        return None;
    }
    let utf16: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|b| {
            if little_endian {
                u16::from_le_bytes([b[0], b[1]])
            } else {
                u16::from_be_bytes([b[0], b[1]])
            }
        })
        .take_while(|c| *c != 0)
        .collect();
    String::from_utf16(&utf16).ok()
}

fn exif_windows_utf16_text(field: &exif::Field) -> Option<String> {
    match &field.value {
        exif::Value::Byte(bytes) | exif::Value::Undefined(bytes, _) => {
            decode_utf16_bytes(bytes, true)
        }
        exif::Value::Ascii(_) => exif_ascii_text(field),
        _ => None,
    }
}

/// Extracts JPEG SOF sample precision (`bit_depth`) and ICC profile description
/// (`desc` tag from APP2 `ICC_PROFILE\0` chunks, supporting both ICC v2 `desc`
/// and ICC v4 `mluc`) directly from JPEG markers without invoking `exiftool-rs`.
fn jpeg_bit_depth_and_icc_profile(bytes: &[u8]) -> (Option<u16>, Option<String>) {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return (None, None);
    }
    let mut pos = 2usize;
    let mut bit_depth: Option<u16> = None;
    let mut icc_chunks: Vec<(u8, &[u8])> = Vec::new();
    let mut icc_total: u8 = 0;

    while pos + 1 < bytes.len() {
        if bytes[pos] != 0xFF {
            break;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let marker = bytes[pos];
        pos += 1;
        if marker == 0x00 || marker == 0xDA || marker == 0xD9 {
            break;
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        if pos + 2 > bytes.len() {
            break;
        }
        let len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if len < 2 || pos + len > bytes.len() {
            break;
        }
        let payload = &bytes[pos + 2..pos + len];
        // SOF0..SOF3, SOF5..SOF7, SOF9..SOF11, SOF13..SOF15
        if bit_depth.is_none()
            && matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            )
            && !payload.is_empty()
        {
            let depth = u16::from(payload[0]);
            if (1..=64).contains(&depth) {
                bit_depth = Some(depth);
            }
        } else if marker == 0xE2 && payload.len() > 14 && payload.starts_with(b"ICC_PROFILE\0") {
            let seq = payload[12];
            let total = payload[13];
            if seq >= 1
                && total >= 1
                && seq <= total
                && (icc_total == 0 || icc_total == total)
                && !icc_chunks.iter().any(|(existing_seq, _)| *existing_seq == seq)
                && icc_chunks.len() < 255
            {
                icc_total = total;
                icc_chunks.push((seq, &payload[14..]));
            }
        }
        pos += len;
    }

    let icc_profile = if !icc_chunks.is_empty() && icc_chunks.len() == usize::from(icc_total) {
        icc_chunks.sort_by_key(|(seq, _)| *seq);
        let contiguous = icc_chunks
            .iter()
            .enumerate()
            .all(|(idx, (seq, _))| usize::from(*seq) == idx + 1);
        let assembled_len: usize = icc_chunks.iter().map(|(_, c)| c.len()).sum();
        if contiguous && assembled_len >= 132 && assembled_len <= 16 * 1024 * 1024 {
            let mut icc = Vec::with_capacity(assembled_len);
            for (_, chunk) in icc_chunks {
                icc.extend_from_slice(chunk);
            }
            parse_icc_profile_description(&icc)
        } else {
            None
        }
    } else {
        None
    };

    (bit_depth, icc_profile)
}

fn parse_icc_profile_description(icc: &[u8]) -> Option<String> {
    if icc.len() < 132 {
        return None;
    }
    let tag_count = u32::from_be_bytes(icc[128..132].try_into().ok()?) as usize;
    let table_end = 132usize.checked_add(tag_count.min(256).checked_mul(12)?)?;
    if table_end > icc.len() {
        return None;
    }
    for i in 0..tag_count.min(256) {
        let entry = 132 + i * 12;
        if &icc[entry..entry + 4] != b"desc" {
            continue;
        }
        let offset = u32::from_be_bytes(icc[entry + 4..entry + 8].try_into().ok()?) as usize;
        let size = u32::from_be_bytes(icc[entry + 8..entry + 12].try_into().ok()?) as usize;
        let end = offset.checked_add(size)?;
        if end > icc.len() || size < 12 {
            return None;
        }
        let tag = &icc[offset..end];
        if tag.starts_with(b"desc") {
            let ascii_len = u32::from_be_bytes(tag[8..12].try_into().ok()?) as usize;
            let text_end = 12usize.checked_add(ascii_len)?.min(tag.len());
            let raw_text = &tag[12..text_end];
            let trimmed_bytes = raw_text
                .split(|&b| b == 0)
                .next()
                .unwrap_or(raw_text);
            let s = String::from_utf8_lossy(trimmed_bytes);
            let trimmed = s.trim();
            return (!trimmed.is_empty()).then(|| trimmed.to_owned());
        }
        if tag.starts_with(b"mluc") && tag.len() >= 28 {
            let rec_count = u32::from_be_bytes(tag[8..12].try_into().ok()?) as usize;
            let rec_size = u32::from_be_bytes(tag[12..16].try_into().ok()?) as usize;
            if rec_count == 0 || rec_size < 12 {
                return None;
            }
            let mut en_fallback: Option<String> = None;
            let mut first_valid: Option<String> = None;
            for rec_idx in 0..rec_count.min(256) {
                let rec_off = match 16usize
                    .checked_add(rec_idx.checked_mul(rec_size)?)
                {
                    Some(o) if o.checked_add(12).is_some_and(|e| e <= tag.len()) => o,
                    _ => break,
                };
                let lang_country = &tag[rec_off..rec_off + 4];
                let str_len =
                    u32::from_be_bytes(tag[rec_off + 4..rec_off + 8].try_into().ok()?) as usize;
                let str_off =
                    u32::from_be_bytes(tag[rec_off + 8..rec_off + 12].try_into().ok()?) as usize;
                let Some(str_end) = str_off.checked_add(str_len) else {
                    continue;
                };
                if str_end > tag.len() || str_len % 2 != 0 {
                    continue;
                }
                let utf16: Vec<u16> = tag[str_off..str_end]
                    .chunks_exact(2)
                    .map(|b| u16::from_be_bytes([b[0], b[1]]))
                    .take_while(|c| *c != 0)
                    .collect();
                let Ok(s) = String::from_utf16(&utf16) else {
                    continue;
                };
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if lang_country == b"enUS" {
                    return Some(trimmed.to_owned());
                }
                if en_fallback.is_none() && &lang_country[..2] == b"en" {
                    en_fallback = Some(trimmed.to_owned());
                }
                if first_valid.is_none() {
                    first_valid = Some(trimmed.to_owned());
                }
            }
            return en_fallback.or(first_valid);
        }
    }
    None
}

/// Pure-Rust fast path for standard JPEGs without legacy APP13 (IPTC) segments.
/// Reads EXIF via `kamadak-exif` and XMP packets directly without invoking `exiftool-rs`.
fn from_jpeg_fast(bytes: &[u8]) -> Metadata {
    let mut metadata = Metadata::default();
    let mut exif_image_description: Option<String> = None;
    let mut exif_rating_rejected = false;

    if let Some(exif_data) = crate::t_image::read_exif_from_bytes_permissive(bytes) {
        let primary_ascii = |tag: exif::Tag| {
            exif_data
                .get_field(tag, exif::In::PRIMARY)
                .or_else(|| exif_data.fields().find(|f| f.tag == tag))
                .and_then(exif_ascii_text)
        };

        metadata.make = primary_ascii(exif::Tag::Make);
        metadata.model = primary_ascii(exif::Tag::Model);
        metadata.lens_make = primary_ascii(exif::Tag::LensMake);
        metadata.lens_model = primary_ascii(exif::Tag::LensModel);
        metadata.artist = primary_ascii(exif::Tag::Artist);
        metadata.copyright = primary_ascii(exif::Tag::Copyright);
        metadata.software = primary_ascii(exif::Tag::Software);
        metadata.date = primary_ascii(exif::Tag::DateTimeOriginal);
        metadata.digitized_date = primary_ascii(exif::Tag::DateTimeDigitized);
        exif_image_description = primary_ascii(exif::Tag::ImageDescription);
        metadata.description = exif_image_description.clone();

        let exif_little_endian = exif_data.little_endian();
        let exif_user_comment = exif_data
            .get_field(exif::Tag::UserComment, exif::In::PRIMARY)
            .or_else(|| exif_data.fields().find(|f| f.tag == exif::Tag::UserComment))
            .and_then(|f| exif_user_comment_text(f, exif_little_endian));

        metadata.organization.description = exif_image_description
            .clone()
            .or(exif_user_comment);

        // EXIF Rating (tag 0x4746 / 18246)
        const EXIF_TAG_RATING: exif::Tag = exif::Tag(exif::Context::Tiff, 0x4746);
        if let Some(rating_field) = exif_data
            .get_field(EXIF_TAG_RATING, exif::In::PRIMARY)
            .or_else(|| exif_data.fields().find(|f| f.tag == EXIF_TAG_RATING))
        {
            let raw_rating: Option<i32> = match &rating_field.value {
                exif::Value::Short(v) => v.first().map(|&n| n as i16 as i32),
                exif::Value::SShort(v) => v.first().map(|&n| n as i32),
                exif::Value::Long(v) => v.first().map(|&n| n as i32),
                exif::Value::SLong(v) => v.first().copied(),
                _ => None,
            };
            if let Some(val) = raw_rating.filter(|v| (-1..=5).contains(v)) {
                metadata.organization.rating = Some(val.max(0));
                if val == -1 {
                    exif_rating_rejected = true;
                }
            }
        }

        // Windows Explorer UTF-16LE EXIF tags: XPKeywords (40094) and XPComment (40092)
        const EXIF_TAG_XP_COMMENT: exif::Tag = exif::Tag(exif::Context::Tiff, 40092);
        const EXIF_TAG_XP_KEYWORDS: exif::Tag = exif::Tag(exif::Context::Tiff, 40094);
        if let Some(xp_kw) = exif_data
            .fields()
            .find(|f| f.tag == EXIF_TAG_XP_KEYWORDS)
            .and_then(exif_windows_utf16_text)
        {
            let tags = metadata.organization.tags.get_or_insert_with(Vec::new);
            for kw in xp_kw.split(';') {
                push_keyword(kw, tags);
            }
        }
        if metadata
            .organization
            .description
            .as_deref()
            .is_none_or(|v| v.trim().is_empty())
        {
            if let Some(xp_comment) = exif_data
                .fields()
                .find(|f| f.tag == EXIF_TAG_XP_COMMENT)
                .and_then(exif_windows_utf16_text)
                .filter(|v| !v.trim().is_empty())
            {
                metadata.organization.description = Some(xp_comment);
            }
        }

        // EXIF ColorSpace
        if let Some(cs_field) = exif_data
            .get_field(exif::Tag::ColorSpace, exif::In::PRIMARY)
            .or_else(|| exif_data.fields().find(|f| f.tag == exif::Tag::ColorSpace))
        {
            metadata.color_space = match cs_field.value.get_uint(0) {
                Some(1) => Some("sRGB".to_owned()),
                Some(2) => Some("Adobe RGB".to_owned()),
                Some(0xFFFF) => Some("Uncalibrated".to_owned()),
                _ => None,
            };
        }

        // EXIF GPS coordinates (require a valid bounded lat/lon pair)
        let (lat, lon, _) = crate::t_sqlite::AFile::extract_gps_data(&Some(exif_data));
        if let (Some(lat), Some(lon)) = (lat, lon) {
            if lat.is_finite() && lon.is_finite() && lat.abs() <= 90.0 && lon.abs() <= 180.0 {
                metadata.latitude = Some(lat);
                metadata.longitude = Some(lon);
            }
        }
    }

    let (bit_depth, icc_profile) = jpeg_bit_depth_and_icc_profile(bytes);
    metadata.bit_depth = bit_depth;
    metadata.icc_profile = icc_profile;

    let mut xmp_overrode_rating = false;
    let packets = embedded_packets(bytes, &[]);
    if !packets.is_empty() {
        let pkt = crate::metadata::xmp::metadata_and_source_text_from_packets(
            &packets,
            exif_image_description,
        );
        let xmp = pkt.xmp;
        let source = pkt.source;
        xmp_overrode_rating = xmp.rating.is_some();
        metadata.title = source.title.or(metadata.title);
        metadata.headline = source.headline.or(metadata.headline);
        metadata.artist = source.creator.or(metadata.artist);
        metadata.copyright = source.copyright.or(metadata.copyright);
        metadata.software = source.software.or(metadata.software);
        metadata.description = pkt.dc_description.or(metadata.description);
        metadata.sublocation = source.sublocation.or(metadata.sublocation);
        metadata.city = source.city.or(metadata.city);
        metadata.state = source.state.or(metadata.state);
        metadata.country = source.country.or(metadata.country);
        metadata.country_code = source.country_code.or(metadata.country_code);
        if let Some((lat, lon, _)) = pkt.gps {
            metadata.latitude = Some(lat);
            metadata.longitude = Some(lon);
        }
        if let Some(d) = pkt.date.filter(|d| crate::t_utils::meta_date_to_timestamp(d).is_some()) {
            metadata.date = Some(d);
        }
        metadata.organization.rating = xmp.rating.or(metadata.organization.rating);
        metadata.organization.culling_flag =
            xmp.culling_flag.or(metadata.organization.culling_flag);
        metadata.organization.favorite = xmp.favorite;
        if xmp.description.is_some() {
            metadata.organization.description = xmp.description;
        }
        if let Some(values) = xmp.tags {
            let tags = metadata.organization.tags.get_or_insert_with(Vec::new);
            for value in values {
                push_keyword(&value, tags);
            }
        }
        if let Some(values) = xmp.hierarchical_tags {
            let paths = metadata
                .organization
                .hierarchical_tags
                .get_or_insert_with(Vec::new);
            for value in values {
                push_keyword(&value, paths);
            }
        }
    }

    if exif_rating_rejected
        && !xmp_overrode_rating
        && metadata.organization.culling_flag.is_none()
    {
        metadata.organization.culling_flag = Some(2);
    }

    metadata
}

pub(crate) fn decode_xmp_text(bytes: &[u8]) -> Option<String> {
    xmp_packets::decode(bytes)
}

/// Resolve flags from their XML namespace URI, never from a user-chosen prefix.
/// Only inspect container-designated metadata. PNG iTXt may compress its packet;
/// other supported containers are handled by the bounded packet extractor.
fn embedded_packets(bytes: &[u8], tags: &[Tag]) -> Vec<String> {
    const LIMIT: usize = 16 * 1024 * 1024;
    let packets = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut packets = Vec::new();
        let mut pos = 8usize;
        while pos.checked_add(12).is_some_and(|end| end <= bytes.len()) {
            let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
            let Some(end) = pos
                .checked_add(12)
                .and_then(|p| p.checked_add(len))
                .filter(|end| *end <= bytes.len())
            else {
                break;
            };
            if &bytes[pos + 4..pos + 8] == b"iTXt" && packets.len() < 32 {
                if let Some(packet) = png_xmp_packet(&bytes[pos + 8..pos + 8 + len], LIMIT) {
                    packets.push(packet);
                }
            }
            if &bytes[pos + 4..pos + 8] == b"IEND" {
                break;
            }
            pos = end;
        }
        packets
    } else {
        xmp_packets::extract(bytes)
    };
    let mut packets: Vec<_> = packets
        .into_iter()
        .filter_map(|p| xmp_packets::decode(&p))
        .collect();
    // These containers formerly used the backend's resource/item helpers.
    // Keep its raw XMP packet (including unknown namespace URIs), not a
    // reconstruction from flattened tags. Never search arbitrary file bytes.
    if bytes.starts_with(b"8BPS") || bytes.get(4..8) == Some(b"ftyp") {
        for tag in tags.iter().filter(|tag| {
            tag.name == "XMP" && tag.group.family1 == "XMP" && tag.group.family3 == "Main"
        }) {
            let raw = match &tag.raw_value {
                Value::Binary(value) | Value::Undefined(value) => value.as_slice(),
                Value::String(value) => value.as_bytes(),
                _ => continue,
            };
            if let Some(packet) = xmp_packets::decode(raw) {
                if !packets.contains(&packet) && packets.len() < 32 {
                    packets.insert(0, packet);
                }
            }
        }
    }
    packets
}

#[cfg(test)]
fn embedded_flags(bytes: &[u8]) -> (Option<i32>, Option<bool>) {
    crate::metadata::xmp::flags_from_packets(&embedded_packets(bytes, &[]))
}

#[cfg(test)]
fn embedded_culling(bytes: &[u8]) -> Option<i32> {
    embedded_flags(bytes).0
}

use super::packets as xmp_packets;

fn png_xmp_packet(chunk: &[u8], limit: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let keyword_end = chunk.iter().position(|b| *b == 0)?;
    if &chunk[..keyword_end] != b"XML:com.adobe.xmp" {
        return None;
    }
    let compressed = *chunk.get(keyword_end + 1)?;
    if *chunk.get(keyword_end + 2)? != 0 {
        return None;
    }
    let mut pos = keyword_end + 3;
    for _ in 0..2 {
        pos += chunk.get(pos..)?.iter().position(|b| *b == 0)? + 1;
    }
    let data = chunk.get(pos..)?;
    let packet = match compressed {
        0 if data.len() <= limit => data.to_vec(),
        1 => {
            let mut packet = Vec::new();
            flate2::read::ZlibDecoder::new(data)
                .take(limit as u64 + 1)
                .read_to_end(&mut packet)
                .ok()?;
            if packet.len() > limit {
                return None;
            }
            packet
        }
        _ => return None,
    };
    Some(packet)
}

fn text(tag: &Tag) -> Option<String> {
    match &tag.raw_value {
        Value::String(value) if !value.trim().is_empty() && !value.contains('\0') => {
            Some(value.trim().to_owned())
        }
        _ => None,
    }
}

fn source_rank(tag: &Tag) -> u8 {
    schema::SOURCE_PRIORITY.iter().position(|source| *source == tag.group.family0)
        .unwrap_or(schema::SOURCE_PRIORITY.len()) as u8
}

fn embedded_description(tags: &[Tag], names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| tags.iter()
        .filter(|tag| tag.name == *name)
        .filter_map(|tag| text(tag).map(|value| (source_rank(tag), value)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, value)| value))
}

fn resolved_lens_id(tags: &[Tag]) -> Option<String> {
    tags.iter().filter(|tag| tag.name == schema::LENS_ID.1 && tag.group.family0 == schema::LENS_ID.0)
        .find_map(|tag| {
            // Nikon's raw LensID is a byte signature; only use a resolved name.
            let name = tag.print_value.trim();
            let lower = name.to_ascii_lowercase();
            (!name.is_empty() && !name.contains('\0') && !lower.starts_with("unknown")
                && !matches!(lower.as_str(), "n/a" | "none")
                && name != tag.raw_value.to_display_string().trim()).then(|| name.to_owned())
        })
}

#[cfg(test)]
fn from_tags(tags: &[Tag]) -> Metadata {
    map_tags(tags, true)
}

fn map_tags(tags: &[Tag], fallback_xmp_keywords: bool) -> Metadata {
    let string = |name: &str| {
        tags.iter()
            .filter(|t| t.name == name)
            .filter_map(|t| text(t).map(|value| (source_rank(t), value)))
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, value)| value)
    };
    // Only accept complete coordinate pairs from the same metadata directory.
    let mut gps = None;
    for lat in tags.iter().filter(|t| t.name == CaptureField::GPSLatitude.backend_name()) {
        let Some(lon) = tags
            .iter()
            .find(|t| t.name == CaptureField::GPSLongitude.backend_name() && t.group.family1 == lat.group.family1)
        else {
            continue;
        };
        let reference = |name: &str| {
            tags.iter()
                .find(|t| t.name == name && t.group.family1 == lat.group.family1)
                .and_then(text)
        };
        if let (Some(a), Some(b)) = (
            coordinate(&lat.raw_value, reference(CaptureField::GPSLatitudeRef.backend_name()).as_deref(), 90.0),
            coordinate(
                &lon.raw_value,
                reference(CaptureField::GPSLongitudeRef.backend_name()).as_deref(),
                180.0,
            ),
        ) {
            gps = Some((a, b));
            break;
        }
    }
    let mut organization = crate::metadata::xmp::XmpMetadata::default();
    // Ignore synthetic MakerNote zero ratings: absence must not become a clear.
    let rating = tags
        .iter()
        .filter(|t| t.name == schema::RATING.name)
        .filter_map(|tag| {
            let value = tag.raw_value.to_display_string().parse::<i32>().ok()?;
            let trusted = matches!(tag.group.family0.as_str(), "XMP" | "EXIF")
                || (tag.group.family0 == "MakerNotes" && value > 0);
            (trusted && (-1..=5).contains(&value)).then_some((source_rank(tag), value))
        })
        .min_by_key(|(rank, _)| *rank);
    if let Some((_, value)) = rating {
        organization.rating = Some(value.max(0));
    }
    // URI-aware pick/good/rejected/label values are supplied by from_bytes.
    // A legacy negative rating remains meaningful without an explicit flag.
    organization.culling_flag = (rating.map(|(_, value)| value) == Some(-1)).then_some(2);
    if fallback_xmp_keywords {
        crate::metadata::keywords::import_backend(tags, &mut organization);
    }
    let mut keywords = organization.tags.take().unwrap_or_default();
    for tag in tags.iter().filter(|t| t.group.family0 == schema::IPTC_KEYWORDS.0 && t.name == schema::IPTC_KEYWORDS.1) {
        collect_strings(&tag.raw_value, &mut keywords);
    }
    if !keywords.is_empty() {
        organization.tags = Some(keywords);
    }
    organization.description = embedded_description(tags, schema::EMBEDDED_DESCRIPTION)
        .or_else(|| embedded_description(tags, schema::LEGACY_DESCRIPTION));
    crate::metadata::system::import_windows_fields(tags, &mut organization);
    let source = detail_values_for(tags, true);
    let detail = |key: &str| source.get(key).map(|d| d.values.join("; "));
    Metadata {
        title: detail("title"),
        headline: detail("headline"),
        artist: detail("creator"),
        copyright: detail("copyright"),
        description: detail("description"),
        software: detail("software"),
        icc_profile: detail("iccProfile"),
        color_space: detail("colorSpace"),
        bit_depth: bit_depth_from_tags(tags),
        make: string(CaptureField::Make.backend_name()),
        model: string(CaptureField::Model.backend_name()),
        lens_make: string(CaptureField::LensMake.backend_name()),
        lens_model: string(CaptureField::LensModel.backend_name()).or_else(|| resolved_lens_id(tags)),
        date: string(CaptureField::DateTimeOriginal.backend_name()),
        // EXIF CreateDate is DateTimeDigitized, not the filesystem or a video creation date.
        digitized_date: tags.iter()
            .filter(|tag| tag.group.family0 == "EXIF" && tag.name == CaptureField::DateTimeDigitized.backend_name())
            .find_map(text),
        latitude: gps.map(|(a, _)| a),
        longitude: gps.map(|(_, b)| b),
        // Altitude reference differs between EXIF and composite output; leave it
        // to the established reader until source-aware conversion is verified.
        altitude: None,
        sublocation: detail("sublocation"),
        city: detail("city"),
        state: detail("state"),
        country: detail("country"),
        country_code: detail("countryCode"),
        organization,
    }
}

// Conflicting main/preview depths are not a reliable per-channel value.
// QuickTime BitDepth describes the sample entry, not bits per color channel.
fn bit_depth_from_tags(tags: &[Tag]) -> Option<u16> {
    let mut depth = None;
    for tag in tags.iter().filter(|tag| {
        schema::BIT_DEPTH_NAMES.contains(&tag.name.as_str())
            && schema::BIT_DEPTH_GROUPS.contains(&tag.group.family0.as_str())
    }) {
        let raw = tag.raw_value.to_display_string();
        for token in raw
            .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
            .filter(|v| !v.is_empty())
        {
            let value: u16 = token.parse().ok()?;
            if !(1..=64).contains(&value) || depth.is_some_and(|old| old != value) {
                return None;
            }
            depth = Some(value);
        }
    }
    depth
}

fn collect_strings(value: &Value, words: &mut Vec<String>) {
    match value {
        Value::String(word) => push_keyword(word, words),
        Value::List(values) => {
            for value in values {
                collect_strings(value, words);
            }
        }
        _ => {}
    }
}

pub(super) fn windows_text(value: &Value) -> Option<String> {
    let bytes = match value {
        Value::Binary(v) | Value::Undefined(v) => v.clone(),
        Value::List(v) => v
            .iter()
            .map(|v| match v {
                Value::U8(b) => Some(*b),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?,
        Value::String(v) => return Some(v.trim_end_matches('\0').to_owned()),
        _ => return None,
    };
    if bytes.len() % 2 != 0 {
        return None;
    }
    let utf16: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .take_while(|c| *c != 0)
        .collect();
    String::from_utf16(&utf16).ok()
}

fn coordinate(value: &Value, reference: Option<&str>, limit: f64) -> Option<f64> {
    let number = |v: &Value| v.to_display_string().parse::<f64>().ok();
    let mut value = match value {
        Value::List(parts) if parts.len() == 3 => {
            number(&parts[0])? + number(&parts[1])? / 60.0 + number(&parts[2])? / 3600.0
        }
        _ => number(value)?,
    };
    if reference.is_some_and(|r| matches!(r, "S" | "W" | "South" | "West")) {
        value = -value.abs();
    }
    (value.is_finite() && value.abs() <= limit).then_some(value)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn description_prefers_standard_fields_then_legacy_aliases() {
        let tag = |name: &str, group: &str, value: &str| Tag {
            id: exiftool_rs::TagId::Numeric(0), name: name.into(), description: String::new(),
            group: exiftool_rs::TagGroup { family0: group.into(), family1: group.into(),
                family2: "Other".into(), family3: "Main".into() },
            raw_value: Value::String(value.into()), print_value: value.into(), priority: 1,
        };
        let mut tags = vec![tag("UserComment", "EXIF", "comment")];
        for (name, group, expected) in [
            ("Caption", "XMP", "legacy caption"),
            ("ImageDescription", "EXIF", "EXIF description"),
            ("Caption-Abstract", "IPTC", "IPTC description"),
            ("Description", "XMP", "XMP description"),
        ] {
            tags.push(tag(name, group, expected));
            assert_eq!(from_tags(&tags).organization.description.as_deref(), Some(expected));
        }
        // URI-aware embedded XMP must not let a legacy alias override IPTC/EXIF.
        tags.retain(|tag| tag.group.family0 != "XMP");
        for (body, expected) in [
            ("<e:UserComment>XMP comment</e:UserComment>", "IPTC description"),
            ("<p:Caption>XMP caption</p:Caption>", "IPTC description"),
            ("<d:description>XMP description</d:description>", "XMP description"),
            ("<d:description/>", ""),
        ] {
            let xml = format!("<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description xmlns:d=\"http://purl.org/dc/elements/1.1/\" xmlns:p=\"http://ns.adobe.com/photoshop/1.0/\" xmlns:e=\"http://ns.adobe.com/exif/1.0/\">{body}</rdf:Description></rdf:RDF>");
            let jpeg = jpeg_with_xmp_packet(xml.as_bytes());
            assert_eq!(from_embedded(&jpeg, &tags).organization.description.as_deref(), Some(expected));
            let sidecar = crate::metadata::xmp::parse_xmp_str(&xml).unwrap();
            let mut embedded = from_tags(&tags).organization;
            crate::metadata::merge::merge_sidecar(&mut embedded, sidecar);
            let expected = if body.contains("UserComment") { "XMP comment" }
                else if body.contains("p:Caption") { "XMP caption" } else { expected };
            assert_eq!(embedded.description.as_deref(), Some(expected));
        }
        // Empty higher-priority IPTC must not suppress a valid EXIF description.
        tags.retain(|tag| tag.name != "Caption-Abstract");
        for empty in ["", "   "] {
            tags.push(tag("Caption-Abstract", "IPTC", empty));
            let xml = "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description xmlns:e=\"http://ns.adobe.com/exif/1.0/\"><e:UserComment>XMP comment</e:UserComment></rdf:Description></rdf:RDF>";
            let jpeg = jpeg_with_xmp_packet(xml.as_bytes());
            assert_eq!(from_embedded(&jpeg, &tags).organization.description.as_deref(), Some("EXIF description"));
        }
        let xml = "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description xmlns:p=\"http://ns.adobe.com/photoshop/1.0/\" xmlns:e=\"http://ns.adobe.com/exif/1.0/\"><e:UserComment>comment</e:UserComment><p:Caption>caption</p:Caption></rdf:Description></rdf:RDF>";
        let jpeg = jpeg_with_xmp_packet(xml.as_bytes());
        assert_eq!(from_embedded(&jpeg, &[]).organization.description.as_deref(), Some("caption"));
    }

    #[test]
    fn iptc_title_and_headline_are_separate_and_xmp_takes_precedence() {
        let tag = |name: &str, group: &str, value: &str| Tag {
            id: exiftool_rs::TagId::Numeric(0), name: name.into(), description: String::new(),
            group: exiftool_rs::TagGroup { family0: group.into(), family1: group.into(),
                family2: "Other".into(), family3: "Main".into() },
            raw_value: Value::String(value.into()), print_value: value.into(), priority: 1,
        };
        let mut tags = vec![tag("ObjectName", "IPTC", "IPTC title"), tag("Headline", "IPTC", "IPTC headline")];
        let meta = from_tags(&tags);
        assert_eq!(meta.title.as_deref(), Some("IPTC title"));
        assert_eq!(meta.headline.as_deref(), Some("IPTC headline"));
        tags.push(tag("Title", "XMP", "XMP title"));
        tags.push(tag("Headline", "XMP", "XMP headline"));
        let meta = from_tags(&tags);
        assert_eq!(meta.title.as_deref(), Some("XMP title"));
        assert_eq!(meta.headline.as_deref(), Some("XMP headline"));
    }

    #[test]
    fn iptc_core_location_fields_extract_from_iptc_and_prefer_xmp() {
        let tag = |name: &str, group: &str, value: &str| Tag {
            id: exiftool_rs::TagId::Numeric(0), name: name.into(), description: String::new(),
            group: exiftool_rs::TagGroup { family0: group.into(), family1: group.into(),
                family2: "Location".into(), family3: "Main".into() },
            raw_value: Value::String(value.into()), print_value: value.into(), priority: 1,
        };
        let mut tags = vec![
            tag("Sub-location", "IPTC", "Gion"),
            tag("City", "IPTC", "Kyoto"),
            tag("Province-State", "IPTC", "Kyoto Prefecture"),
            tag("Country-PrimaryLocationName", "IPTC", "Japan"),
            tag("Country-PrimaryLocationCode", "IPTC", "JP"),
        ];
        let meta = from_tags(&tags);
        assert_eq!(meta.sublocation.as_deref(), Some("Gion"));
        assert_eq!(meta.city.as_deref(), Some("Kyoto"));
        assert_eq!(meta.state.as_deref(), Some("Kyoto Prefecture"));
        assert_eq!(meta.country.as_deref(), Some("Japan"));
        assert_eq!(meta.country_code.as_deref(), Some("JP"));

        tags.push(tag("Location", "XMP", "Arashiyama"));
        tags.push(tag("City", "XMP", "Kyoto City"));
        tags.push(tag("State", "XMP", "Kyoto-fu"));
        tags.push(tag("Country", "XMP", "Nippon"));
        tags.push(tag("CountryCode", "XMP", "JPN"));
        let meta = from_tags(&tags);
        assert_eq!(meta.sublocation.as_deref(), Some("Arashiyama"));
        assert_eq!(meta.city.as_deref(), Some("Kyoto City"));
        assert_eq!(meta.state.as_deref(), Some("Kyoto-fu"));
        assert_eq!(meta.country.as_deref(), Some("Nippon"));
        assert_eq!(meta.country_code.as_deref(), Some("JPN"));
    }

    #[test]
    fn resolved_lens_id_fills_missing_model_without_overriding_existing_model() {
        let tag = |name: &str, group: &str, raw_value, print: &str| Tag {
            id: exiftool_rs::TagId::Numeric(0), name: name.into(), description: String::new(),
            group: exiftool_rs::TagGroup { family0: group.into(), family1: group.into(),
                family2: "Camera".into(), family3: "Main".into() },
            raw_value, print_value: print.into(), priority: 1,
        };
        for (id, name) in [("01 58 50 50 14 14 02 00", "AF Nikkor 50mm f/1.8"),
            ("91 54 44 44 0C 0C 4B 06", "Sigma 35mm F1.4 DG HSM")] {
            let lens_id = tag("LensID", "Composite", Value::String(id.into()), name);
            assert_eq!(from_tags(&[lens_id.clone()]).lens_model.as_deref(), Some(name));
            let model = tag("LensModel", "EXIF", Value::String("Existing lens".into()), "Existing lens");
            assert_eq!(from_tags(&[lens_id, model]).lens_model.as_deref(), Some("Existing lens"));
        }
        for printed in ["", "01 58 50 50 14 14 02 00", "Unknown (01 58)", "n/a", "None", "bad\0name"] {
            let lens_id = tag("LensID", "Composite", Value::String("01 58 50 50 14 14 02 00".into()), printed);
            assert!(from_tags(&[lens_id]).lens_model.is_none());
        }
        let numeric = tag("LensID", "Composite", Value::U16(145), "145");
        assert!(from_tags(&[numeric]).lens_model.is_none());
        let untrusted = tag("LensID", "MakerNotes", Value::U16(145), "Sigma 35mm F1.4 DG HSM");
        assert!(from_tags(&[untrusted]).lens_model.is_none());
    }

    #[test]
    fn keywords_preserve_commas_and_ignore_numeric_garbage() {
        let mut words = Vec::new();
        collect_strings(
            &Value::List(vec![
                Value::String("Paris, France".into()),
                Value::String("darktable|internal".into()),
                Value::U8(0),
            ]),
            &mut words,
        );
        assert_eq!(words, ["Paris, France"]);
        assert_eq!(
            windows_text(&Value::Binary(vec![0; 10])).as_deref(),
            Some("")
        );
    }
    #[test]
    fn coordinates_are_validated_and_signed() {
        assert_eq!(coordinate(&Value::F64(181.0), None, 180.0), None);
        assert_eq!(coordinate(&Value::F64(f64::NAN), None, 90.0), None);
        assert_eq!(
            coordinate(
                &Value::List(vec![Value::U8(30), Value::U8(30), Value::U8(0)]),
                Some("S"),
                90.0
            ),
            Some(-30.5)
        );
    }

    #[test]
    fn digikam_and_lightroom_paths_merge_without_splitting_flat_keywords() {
        for lightroom in ["", "<lr:hierarchicalSubject><rdf:Bag><rdf:li>Places|France|Paris</rdf:li></rdf:Bag></lr:hierarchicalSubject>"] {
            let xml = format!(r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:lr="http://ns.adobe.com/lightroom/1.0/" xmlns:digiKam="http://www.digikam.org/ns/1.0/">
                <dc:subject><rdf:Bag><rdf:li>Paris</rdf:li><rdf:li>literal/slash</rdf:li></rdf:Bag></dc:subject>
                <digiKam:TagsList><rdf:Seq><rdf:li>Places/France/Paris</rdf:li></rdf:Seq></digiKam:TagsList>{lightroom}
                </rdf:Description></rdf:RDF>"#);
            let bytes = jpeg_with_xmp_packet(xml.as_bytes());
            let meta = from_bytes(&bytes, Path::new("paths.jpg")).organization;
            let parsed = crate::metadata::xmp::parse_xmp_str(&xml).unwrap();
            for metadata in [meta, parsed] {
                assert_eq!(metadata.hierarchical_tags, Some(vec!["Places|France|Paris".into()]));
                let tags = metadata.tags.unwrap();
                assert_eq!(tags.len(), 3);
                assert!(tags.contains(&"literal/slash".to_string()));
                assert!(!tags.contains(&"Places/France/Paris".to_string()));
            }
        }
    }

    #[test]
    fn acdsee_categories_import_assigned_paths_from_embedded_and_sidecar_xmp() {
        let categories = r#"<Categories><Category Assigned="0">Places<Category Assigned="1">Paris &amp; France</Category><Category Assigned="0">Unused</Category></Category><Category Assigned="1">People<Category Assigned="1">Paris</Category></Category></Categories>"#;
        let escaped = quick_xml::escape::escape(categories);
        for property in [format!("a:categories=\"{escaped}\""), String::new()] {
            let body = if property.is_empty() {
                format!("<a:categories><![CDATA[{categories}]]></a:categories>")
            } else {
                String::new()
            };
            let xml = format!(
                r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:a="http://ns.acdsee.com/iptc/1.0/" {property}>{body}</rdf:Description></rdf:RDF>"#
            );
            let bytes = jpeg_with_xmp_packet(xml.as_bytes());
            let meta = from_bytes(&bytes, Path::new("acdsee.jpg")).organization;
            let parsed = crate::metadata::xmp::parse_xmp_str(&xml).unwrap();
            for metadata in [meta, parsed] {
                assert_eq!(
                    metadata.hierarchical_tags,
                    Some(vec![
                        "Places|Paris & France".into(),
                        "People".into(),
                        "People|Paris".into()
                    ])
                );
                assert_eq!(metadata.tags, metadata.hierarchical_tags);
            }
        }
        assert!(crate::metadata::keywords::acdsee_category_paths("<Categories><Category>").is_err());
        assert!(crate::metadata::keywords::acdsee_category_paths("<!DOCTYPE Categories><Categories/>").is_err());
    }

    pub(crate) fn jpeg_with_xmp() -> Vec<u8> {
        let xmp = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmp:Rating="4"><dc:subject><rdf:Bag><rdf:li>Paris, France</rdf:li><rdf:li>Travel</rdf:li></rdf:Bag></dc:subject><dc:description><rdf:Alt><rdf:li xml:lang="x-default">Embedded caption</rdf:li></rdf:Alt></dc:description></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        jpeg_with_xmp_packet(xmp)
    }

    pub(crate) fn jpeg_with_xmp_packet(xmp: &[u8]) -> Vec<u8> {
        let mut payload = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
        payload.extend(xmp);
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend(((payload.len() + 2) as u16).to_be_bytes());
        jpeg.extend(payload);
        jpeg.extend([0xff, 0xd9]);
        jpeg
    }

    #[test]
    fn reads_embedded_xmp_without_splitting_keyword_commas() {
        let tags = ExifTool::new()
            .extract_info_from_bytes(&jpeg_with_xmp(), Path::new("synthetic.jpg"))
            .unwrap();
        let metadata = from_tags(&tags);
        assert_eq!(metadata.organization.rating, Some(4));
        assert_eq!(
            metadata.organization.tags,
            Some(vec!["Paris, France".into(), "Travel".into()])
        );
        assert_eq!(
            metadata.organization.description.as_deref(),
            Some("Embedded caption")
        );
    }

    #[test]
    fn unsupported_format_is_nonfatal() {
        let path = std::env::temp_dir().join(format!("lap-unsupported-{}.bin", std::process::id()));
        std::fs::write(&path, b"not a supported media container").unwrap();
        assert_eq!(
            read(&path).organization,
            crate::metadata::xmp::XmpMetadata::default()
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn reads_orf_camera_make() {
        // Regression for upstream #24: ORF uses 0x4f52 instead of TIFF's 42.
        let data = [
            b'I', b'I', 0x52, 0x4f, 8, 0, 0, 0, 1, 0, 0x0f, 1, 2, 0, 4, 0, 0, 0, b'O', b'M', 0, 0,
            0, 0, 0, 0,
        ];
        let tags = ExifTool::new()
            .extract_info_from_bytes(&data, Path::new("synthetic.orf"))
            .unwrap();
        assert_eq!(from_tags(&tags).make.as_deref(), Some("OM"));
    }

    #[test]
    fn reads_iptc_keywords_and_caption() {
        let mut iim = Vec::new();
        for (dataset, value) in [
            (25u8, "Paris, France"),
            (25, "Travel"),
            (120, "IPTC caption"),
        ] {
            iim.extend([0x1c, 2, dataset]);
            iim.extend((value.len() as u16).to_be_bytes());
            iim.extend(value.as_bytes());
        }
        let mut payload = b"Photoshop 3.0\0".to_vec();
        payload.extend(b"8BIM\x04\x04\0\0");
        payload.extend((iim.len() as u32).to_be_bytes());
        payload.extend(&iim);
        if iim.len() % 2 != 0 {
            payload.push(0);
        }
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xed];
        jpeg.extend(((payload.len() + 2) as u16).to_be_bytes());
        jpeg.extend(payload);
        jpeg.extend([0xff, 0xd9]);
        let tags = ExifTool::new()
            .extract_info_from_bytes(&jpeg, Path::new("iptc.jpg"))
            .unwrap();
        let meta = from_tags(&tags).organization;
        assert_eq!(
            meta.tags,
            Some(vec!["Paris, France".into(), "Travel".into()])
        );
        assert_eq!(meta.description.as_deref(), Some("IPTC caption"));
    }

    #[test]
    fn decodes_utf16_windows_text() {
        let bytes = "旅行;Paris\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(
            windows_text(&Value::Binary(bytes)).as_deref(),
            Some("旅行;Paris")
        );
        assert_eq!(windows_text(&Value::Binary(vec![0])), None);
    }

    #[test]
    fn maker_note_zero_does_not_clear_a_rating() {
        let tags = ExifTool::new()
            .extract_info_from_bytes(&jpeg_with_xmp(), Path::new("rating.jpg"))
            .unwrap();
        let mut rating = tags.into_iter().find(|t| t.name == "Rating").unwrap();
        rating.group.family0 = "MakerNotes".into();
        rating.raw_value = Value::U8(0);
        assert_eq!(from_tags(&[rating.clone()]).organization.rating, None);
        rating.raw_value = Value::U8(3);
        assert_eq!(from_tags(&[rating.clone()]).organization.rating, Some(3));
        rating.raw_value = Value::U8(6);
        assert_eq!(from_tags(&[rating]).organization.rating, None);
    }

    #[test]
    fn embedded_culling_matches_sidecar_for_all_supported_states() {
        for (properties, expected) in [
            ("<xmpDM:pick>1</xmpDM:pick>", Some(1)),
            ("<xmpDM:pick>-1</xmpDM:pick>", Some(2)),
            (
                "<xmpDM:pick>0</xmpDM:pick><xmpDM:good>False</xmpDM:good><xmp:Rating>-1</xmp:Rating>",
                Some(2),
            ),
            ("<xmpDM:good>True</xmpDM:good>", Some(1)),
            ("<xmpDM:good>False</xmpDM:good>", Some(2)),
            ("<darktable:rejected>1</darktable:rejected>", Some(2)),
            ("<darktable:rejected>0</darktable:rejected>", Some(0)),
            ("<xmp:Label>Pick</xmp:Label>", Some(1)),
            ("<xmp:Label>Rejected</xmp:Label>", Some(2)),
            ("<xmp:Rating>-1</xmp:Rating>", Some(2)),
            ("<xmp:Label>Red</xmp:Label>", None),
            ("<fake:pick>1</fake:pick>", None),
        ] {
            let xml = format!(
                "<rdf:RDF xmlns:rdf=\"{}\"><rdf:Description xmlns:xmpDM=\"{}\" xmlns:xmp=\"{}\" xmlns:darktable=\"{}\" xmlns:fake=\"urn:not-a-culling-schema\">{properties}</rdf:Description></rdf:RDF>",
                crate::metadata::xmp::NS_RDF,
                crate::metadata::xmp::NS_XMP_DM,
                crate::metadata::xmp::NS_XMP,
                crate::metadata::xmp::NS_DARKTABLE
            );
            let tags = ExifTool::with_options(Options {
                duplicates: true,
                ..Default::default()
            })
            .extract_info_from_bytes(
                &jpeg_with_xmp_packet(xml.as_bytes()),
                Path::new("flags.jpg"),
            )
            .unwrap();
            assert_eq!(
                from_bytes(
                    &jpeg_with_xmp_packet(xml.as_bytes()),
                    Path::new("flags.jpg")
                )
                .organization
                .culling_flag,
                expected,
                "{properties}; tags={tags:?}"
            );
            assert_eq!(
                crate::metadata::xmp::parse_xmp_str(&xml).unwrap().culling_flag,
                expected,
                "{properties}"
            );
        }
    }
    #[test]
    fn embedded_culling_resolves_uris_and_rejects_spoofed_prefixes() {
        for (declarations, properties, expected) in [
            (
                format!("xmlns:dm=\"{}\"", crate::metadata::xmp::NS_XMP_DM),
                "dm:pick=\"1\"",
                Some(1),
            ),
            (
                format!("xmlns:dm=\"{}\"", crate::metadata::xmp::NS_XMP_DM),
                "dm:good=\"False\"",
                Some(2),
            ),
            (
                format!("xmlns:dt=\"{}\"", crate::metadata::xmp::NS_DARKTABLE),
                "dt:rejected=\"1\"",
                Some(2),
            ),
            (
                format!("xmlns:r=\"{}\"", crate::metadata::xmp::NS_XMP),
                "r:Label=\"Pick\"",
                Some(1),
            ),
            (
                "xmlns:xmpDM=\"urn:unrelated\"".into(),
                "xmpDM:pick=\"1\"",
                None,
            ),
            (
                "xmlns:darktable=\"urn:unrelated\"".into(),
                "darktable:rejected=\"1\"",
                None,
            ),
        ] {
            let xml = format!(
                "<meta:xmpmeta xmlns:meta=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{}\"><rdf:Description {declarations} {properties}/></rdf:RDF></meta:xmpmeta>",
                crate::metadata::xmp::NS_RDF
            );
            let bytes = jpeg_with_xmp_packet(xml.as_bytes());
            let meta = from_bytes(&bytes, Path::new("flags.jpg"));
            assert_eq!(meta.organization.culling_flag, expected, "{xml}");
        }
    }

    #[test]
    fn compressed_png_culling_uses_namespace_uri() {
        use std::io::Write;
        let xml = format!(
            "<rdf:RDF xmlns:rdf=\"{}\"><rdf:Description xmlns:dm=\"{}\" dm:pick=\"-1\"/></rdf:RDF>",
            crate::metadata::xmp::NS_RDF,
            crate::metadata::xmp::NS_XMP_DM
        );
        for compressed in [false, true] {
            let mut packet = b"XML:com.adobe.xmp\0".to_vec();
            packet.extend([u8::from(compressed), 0, 0, 0]);
            if compressed {
                let mut encoder =
                    flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(xml.as_bytes()).unwrap();
                packet.extend(encoder.finish().unwrap());
            } else {
                packet.extend(xml.as_bytes());
            }
            let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
            bytes.extend((packet.len() as u32).to_be_bytes());
            bytes.extend(b"iTXt");
            bytes.extend(packet);
            bytes.extend([0; 4]);
            assert_eq!(embedded_culling(&bytes), Some(2));
            assert_eq!(
                from_bytes(&bytes, Path::new("flags.png"))
                    .organization
                    .culling_flag,
                Some(2)
            );
        }
        let oversized = vec![b'x'; 65];
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&oversized).unwrap();
        let mut chunk = b"XML:com.adobe.xmp\0\x01\0\0\0".to_vec();
        chunk.extend(encoder.finish().unwrap());
        assert!(png_xmp_packet(&chunk, 64).is_none());
    }
}

#[cfg(test)]
mod jpeg_comment_tests {
    use super::*;
    #[test]
    fn jpeg_comment_is_not_an_xmp_metadata_source() {
        let packet = |flag| {
            format!(
                "<rdf:RDF xmlns:rdf=\"{}\"><rdf:Description xmlns:dm=\"{}\" dm:pick=\"{flag}\"/></rdf:RDF>",
                crate::metadata::xmp::NS_RDF,
                crate::metadata::xmp::NS_XMP_DM
            )
        };
        let comment = packet(-1);
        let real = tests::jpeg_with_xmp_packet(packet(1).as_bytes());
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xfe];
        jpeg.extend(((comment.len() + 2) as u16).to_be_bytes());
        jpeg.extend(comment.as_bytes());
        jpeg.extend(&real[2..]);
        let tags = ExifTool::with_options(Options {
            duplicates: true,
            ..Default::default()
        })
        .extract_info_from_bytes(&jpeg, Path::new("comment.jpg"))
        .unwrap();
        assert!(
            tags.iter()
                .any(|t| t.name == "Pick" && t.raw_value.to_display_string() == "1")
        );
        assert!(
            !tags
                .iter()
                .any(|t| t.name == "Pick" && t.raw_value.to_display_string() == "-1")
        );
        assert_eq!(
            from_bytes(&jpeg, Path::new("comment.jpg"))
                .organization
                .culling_flag,
            Some(1)
        );
    }
}

#[cfg(test)]
mod utf16_xmp_tests {
    use super::*;
    #[test]
    fn utf16_embedded_pick_is_not_lost() {
        let xml = format!(
            "<rdf:RDF xmlns:rdf=\"{}\"><rdf:Description xmlns:xmpDM=\"{}\" xmpDM:pick=\"1\"/></rdf:RDF>",
            crate::metadata::xmp::NS_RDF,
            crate::metadata::xmp::NS_XMP_DM
        );
        let mut packet = vec![0xff, 0xfe];
        for unit in xml.encode_utf16() {
            packet.extend(unit.to_le_bytes());
        }
        let jpeg = tests::jpeg_with_xmp_packet(&packet);
        // Unknown XMP fields need not be exposed by the backend; Lap resolves
        // their namespace URIs from the original packet.
        assert_eq!(
            from_bytes(&jpeg, Path::new("utf16.jpg"))
                .organization
                .culling_flag,
            Some(1)
        );
    }
}

#[cfg(test)]
mod extended_xmp_precedence_tests {
    use super::*;
    #[test]
    fn extended_pick_takes_precedence_over_standard_good() {
        let guid = "0123456789ABCDEF0123456789ABCDEF";
        let packet = |props: &str| {
            format!(
                "<rdf:RDF xmlns:rdf=\"{}\"><rdf:Description xmlns:dm=\"{}\" xmlns:n=\"http://ns.adobe.com/xmp/note/\" {props}/></rdf:RDF>",
                crate::metadata::xmp::NS_RDF,
                crate::metadata::xmp::NS_XMP_DM
            )
        };
        let main = packet(&format!("dm:good=\"False\" n:HasExtendedXMP=\"{guid}\""));
        let extended = packet("dm:pick=\"1\"");
        let mut jpeg = tests::jpeg_with_xmp_packet(main.as_bytes());
        jpeg.truncate(jpeg.len() - 2);
        let mut data = b"http://ns.adobe.com/xmp/extension/\0".to_vec();
        data.extend(guid.as_bytes());
        data.extend((extended.len() as u32).to_be_bytes());
        data.extend(0u32.to_be_bytes());
        data.extend(extended.as_bytes());
        jpeg.extend([0xff, 0xe1]);
        jpeg.extend(((data.len() + 2) as u16).to_be_bytes());
        jpeg.extend(data);
        jpeg.extend([0xff, 0xd9]);
        assert_eq!(
            from_bytes(&jpeg, Path::new("extended.jpg"))
                .organization
                .culling_flag,
            Some(1)
        );
    }
}

#[cfg(test)]
mod mov_xmp_tests {
    use super::*;
    #[test]
    fn mov_without_ftyp_keeps_embedded_pick() {
        let xml = format!(
            "<rdf:RDF xmlns:rdf=\"{}\"><rdf:Description xmlns:dm=\"{}\" dm:pick=\"1\"/></rdf:RDF>",
            crate::metadata::xmp::NS_RDF,
            crate::metadata::xmp::NS_XMP_DM
        );
        let atom = |kind: &[u8], data: &[u8]| {
            let mut v = ((data.len() + 8) as u32).to_be_bytes().to_vec();
            v.extend(kind);
            v.extend(data);
            v
        };
        let bytes = atom(b"moov", &atom(b"udta", &atom(b"XMP_", xml.as_bytes())));
        let tags = ExifTool::with_options(Options {
            duplicates: true,
            ..Default::default()
        })
        .extract_info_from_bytes(&bytes, Path::new("flags.mov"))
        .unwrap();
        assert!(
            tags.iter()
                .any(|t| t.name == "Pick" && t.raw_value.to_display_string() == "1"),
            "{tags:?}"
        );
        assert_eq!(
            from_bytes(&bytes, Path::new("flags.mov"))
                .organization
                .culling_flag,
            Some(1)
        );
    }
}

#[cfg(test)]
mod mapped_read_tests {
    use super::*;
    #[test]
    fn mapped_read_matches_bytes_and_handles_empty_and_missing_files() {
        let path = std::env::temp_dir().join(format!(
            "lap-mapped-{}-{}.jpg",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let bytes = tests::jpeg_with_xmp();
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(read_uncached(&path).unwrap().organization.rating, Some(4));
        std::fs::write(&path, []).unwrap();
        assert_eq!(read_uncached(&path).unwrap().organization.rating, None);
        std::fs::remove_file(&path).unwrap();
        assert!(read_uncached(&path).is_err());
    }

    #[test]
    fn jpeg_header_status_distinguishes_plain_app13_and_truncated_headers() {
        // Plain JPEG: SOI + APP1 (len 4) + SOS (`FF DA`) + trailing scan bytes.
        let plain = [0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xDA, 0x11, 0x22];
        assert_eq!(jpeg_header_status(&plain), Some((false, 10)));

        // JPEG with APP13 (`FF ED`) before SOS.
        let with_app13 = [
            0xFF, 0xD8, 0xFF, 0xED, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xDA, 0x11, 0x22,
        ];
        assert_eq!(jpeg_header_status(&with_app13), Some((true, 10)));

        // Truncated before SOS: must return None so caller falls back to full file.
        assert_eq!(jpeg_header_status(&plain[..8]), None);
        assert_eq!(jpeg_header_status(&with_app13[..6]), None);

        // Non-JPEG returns None.
        assert_eq!(jpeg_header_status(b"II\x2a\x00\x08\x00\x00\x00"), None);
    }

    #[test]
    fn jpeg_fast_path_extracts_sof_bit_depth_and_icc_v2_v4_profiles() {
        // Helper: wrap an ICC payload in APP2 + SOF0 (8-bit) + EOI.
        let build_jpeg = |icc: &[u8]| {
            let mut jpg = vec![0xFF, 0xD8];
            let mut app2 = b"ICC_PROFILE\0".to_vec();
            app2.push(1);
            app2.push(1);
            app2.extend_from_slice(icc);
            jpg.extend_from_slice(&[0xFF, 0xE2]);
            jpg.extend_from_slice(&((app2.len() + 2) as u16).to_be_bytes());
            jpg.extend_from_slice(&app2);
            // SOF0: precision = 8
            jpg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 8, 0, 1, 0, 1, 1, 1, 0x11, 0]);
            jpg.extend_from_slice(&[0xFF, 0xD9]);
            jpg
        };

        // ICC v2 `desc` tag ("sRGB IEC61966-2.1")
        let mut icc_v2 = vec![0u8; 144];
        icc_v2[128..132].copy_from_slice(&1u32.to_be_bytes());
        icc_v2[132..136].copy_from_slice(b"desc");
        icc_v2[136..140].copy_from_slice(&144u32.to_be_bytes());
        let label = b"sRGB IEC61966-2.1\0";
        let mut desc_tag = Vec::new();
        desc_tag.extend_from_slice(b"desc\0\0\0\0");
        desc_tag.extend_from_slice(&(label.len() as u32).to_be_bytes());
        desc_tag.extend_from_slice(label);
        icc_v2[140..144].copy_from_slice(&(desc_tag.len() as u32).to_be_bytes());
        icc_v2.extend_from_slice(&desc_tag);
        let meta_v2 = from_jpeg_fast(&build_jpeg(&icc_v2));
        assert_eq!(meta_v2.bit_depth, Some(8));
        assert_eq!(meta_v2.icc_profile.as_deref(), Some("sRGB IEC61966-2.1"));

        // ICC v4 `mluc` tag ("Display P3")
        let mut icc_v4 = vec![0u8; 144];
        icc_v4[128..132].copy_from_slice(&1u32.to_be_bytes());
        icc_v4[132..136].copy_from_slice(b"desc");
        icc_v4[136..140].copy_from_slice(&144u32.to_be_bytes());
        let p3_utf16: Vec<u8> = "Display P3"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        let mut mluc_tag = Vec::new();
        mluc_tag.extend_from_slice(b"mluc\0\0\0\0");
        mluc_tag.extend_from_slice(&1u32.to_be_bytes());
        mluc_tag.extend_from_slice(&12u32.to_be_bytes());
        mluc_tag.extend_from_slice(b"enUS");
        mluc_tag.extend_from_slice(&(p3_utf16.len() as u32).to_be_bytes());
        mluc_tag.extend_from_slice(&28u32.to_be_bytes());
        mluc_tag.extend_from_slice(&p3_utf16);
        icc_v4[140..144].copy_from_slice(&(mluc_tag.len() as u32).to_be_bytes());
        icc_v4.extend_from_slice(&mluc_tag);
        let meta_v4 = from_jpeg_fast(&build_jpeg(&icc_v4));
        assert_eq!(meta_v4.bit_depth, Some(8));
        assert_eq!(meta_v4.icc_profile.as_deref(), Some("Display P3"));

        // Multi-locale ICC v4 `mluc` (non-English record 0, `enUS` record 1) prefers `enUS`.
        let mut icc_ml = vec![0u8; 144];
        icc_ml[128..132].copy_from_slice(&1u32.to_be_bytes());
        icc_ml[132..136].copy_from_slice(b"desc");
        icc_ml[136..140].copy_from_slice(&144u32.to_be_bytes());
        let fr_utf16: Vec<u8> = "Affichage P3"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        let mut ml_tag = Vec::new();
        ml_tag.extend_from_slice(b"mluc\0\0\0\0");
        ml_tag.extend_from_slice(&2u32.to_be_bytes());
        ml_tag.extend_from_slice(&12u32.to_be_bytes());
        // Record 0: frFR at offset 40
        ml_tag.extend_from_slice(b"frFR");
        ml_tag.extend_from_slice(&(fr_utf16.len() as u32).to_be_bytes());
        ml_tag.extend_from_slice(&40u32.to_be_bytes());
        // Record 1: enUS after frFR
        let en_off = 40u32 + fr_utf16.len() as u32;
        ml_tag.extend_from_slice(b"enUS");
        ml_tag.extend_from_slice(&(p3_utf16.len() as u32).to_be_bytes());
        ml_tag.extend_from_slice(&en_off.to_be_bytes());
        ml_tag.extend_from_slice(&fr_utf16);
        ml_tag.extend_from_slice(&p3_utf16);
        icc_ml[140..144].copy_from_slice(&(ml_tag.len() as u32).to_be_bytes());
        icc_ml.extend_from_slice(&ml_tag);
        let meta_ml = from_jpeg_fast(&build_jpeg(&icc_ml));
        assert_eq!(meta_ml.icc_profile.as_deref(), Some("Display P3"));

        // Naive ISO-8601 XMP DateTimeOriginal without timezone is preserved on JPEG fast path.
        let xmp = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description xmlns:exif=\"http://ns.adobe.com/exif/1.0/\" exif:DateTimeOriginal=\"2024-06-15T14:30:00\"/></rdf:RDF></x:xmpmeta>";
        let mut xmp_jpg = vec![0xFF, 0xD8];
        let mut app1 = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
        app1.extend_from_slice(xmp.as_bytes());
        xmp_jpg.extend_from_slice(&[0xFF, 0xE1]);
        xmp_jpg.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        xmp_jpg.extend_from_slice(&app1);
        xmp_jpg.extend_from_slice(&[0xFF, 0xD9]);
        let meta_xmp = from_jpeg_fast(&xmp_jpg);
        assert_eq!(meta_xmp.date.as_deref(), Some("2024-06-15T14:30:00"));
        assert!(crate::t_utils::meta_date_to_timestamp("2024-06-15T14:30:00").is_some());
    }
}

#[cfg(test)]
mod jpeg2000_xmp_tests {
    use super::*;
    #[test]
    fn jp2_retains_culling() {
        let xml = format!(
            "<rdf:RDF xmlns:rdf=\"{}\"><rdf:Description xmlns:dm=\"{}\" dm:pick=\"1\"/></rdf:RDF>",
            crate::metadata::xmp::NS_RDF,
            crate::metadata::xmp::NS_XMP_DM
        );
        let atom = |kind: &[u8], data: &[u8]| {
            let mut v = ((data.len() + 8) as u32).to_be_bytes().to_vec();
            v.extend(kind);
            v.extend(data);
            v
        };
        let mut bytes = atom(b"jP  ", b"\x0d\x0a\x87\x0a");
        bytes.extend(atom(b"ftyp", b"jp2 \0\0\0\0jp2 "));
        let mut payload = vec![
            0xbe, 0x7a, 0xcf, 0xcb, 0x97, 0xa9, 0x42, 0xe8, 0x9c, 0x71, 0x99, 0x94, 0x91, 0xe3,
            0xaf, 0xac,
        ];
        payload.extend(xml.as_bytes());
        bytes.extend(atom(b"uuid", &payload));
        let tags = ExifTool::with_options(Options {
            duplicates: true,
            ..Default::default()
        })
        .extract_info_from_bytes(&bytes, Path::new("flags.jp2"))
        .unwrap();
        assert!(
            tags.iter()
                .any(|t| t.name == "Pick" && t.raw_value.to_display_string() == "1"),
            "{tags:?}"
        );
        assert_eq!(
            from_bytes(&bytes, Path::new("flags.jp2"))
                .organization
                .culling_flag,
            Some(1)
        );
    }
}

#[cfg(test)]
mod favorite_tests {
    use super::*;
    #[test]
    fn embedded_favorite_is_read_by_uri_in_jpeg_png_and_utf16() {
        use std::io::Write;
        for favorite in [true, false] {
            let xml = format!(
                "<rdf:RDF xmlns:rdf=\"{}\"><rdf:Description xmlns:custom=\"{}\" custom:Favorite=\"{}\"/></rdf:RDF>",
                crate::metadata::xmp::NS_RDF,
                crate::metadata::xmp::NS_LAP,
                if favorite { "True" } else { "False" }
            );
            let jpeg = tests::jpeg_with_xmp_packet(xml.as_bytes());
            assert_eq!(
                from_bytes(&jpeg, Path::new("favorite.jpg"))
                    .organization
                    .favorite,
                Some(favorite)
            );
            let mut utf16 = vec![0xff, 0xfe];
            for word in xml.encode_utf16() {
                utf16.extend(word.to_le_bytes());
            }
            assert_eq!(
                from_bytes(
                    &tests::jpeg_with_xmp_packet(&utf16),
                    Path::new("favorite.jpg")
                )
                .organization
                .favorite,
                Some(favorite)
            );
            let mut encoder =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(xml.as_bytes()).unwrap();
            let mut chunk = b"XML:com.adobe.xmp\0\x01\0\0\0".to_vec();
            chunk.extend(encoder.finish().unwrap());
            let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
            png.extend((chunk.len() as u32).to_be_bytes());
            png.extend(b"iTXt");
            png.extend(chunk);
            png.extend([0; 4]);
            assert_eq!(
                from_bytes(&png, Path::new("favorite.png"))
                    .organization
                    .favorite,
                Some(favorite)
            );
        }
    }
}

#[cfg(test)]
mod camera_settings_tests {
    use super::*;

    fn make_tag(family0: &str, family1: &str, name: &str, print_value: &str) -> Tag {
        Tag {
            id: exiftool_rs::TagId::Numeric(0),
            name: name.into(),
            description: String::new(),
            group: exiftool_rs::TagGroup {
                family0: family0.into(),
                family1: family1.into(),
                family2: "Camera".into(),
                family3: "Main".into(),
            },
            raw_value: Value::String(print_value.into()),
            print_value: print_value.into(),
            priority: 0,
        }
    }

    fn make_list_tag(
        family0: &str,
        family1: &str,
        name: &str,
        raw: Vec<Value>,
        print_value: &str,
    ) -> Tag {
        Tag {
            id: exiftool_rs::TagId::Numeric(0),
            name: name.into(),
            description: String::new(),
            group: exiftool_rs::TagGroup {
                family0: family0.into(),
                family1: family1.into(),
                family2: "Camera".into(),
                family3: "Main".into(),
            },
            raw_value: Value::List(raw),
            print_value: print_value.into(),
            priority: 0,
        }
    }

    #[test]
    fn camera_settings_matches_fujifilm_makernotes_and_ignores_other_groups() {
        let tags = vec![
            make_tag("MakerNotes", "FujiFilm", "FilmMode", "Classic Chrome"),
            make_tag("MakerNotes", "FujiFilm", "HighlightTone", "-0.5"),
            make_tag("MakerNotes", "FujiFilm", "ShadowTone", "+1 (medium hard)"),
            make_tag("MakerNotes", "FujiFilm", "ColorChromeEffect", "Weak"),
            make_tag("MakerNotes", "FujiFilm", "ColorChromeFXBlue", "Strong"),
            make_tag("MakerNotes", "FujiFilm", "Clarity", "0"),
            make_list_tag(
                "MakerNotes",
                "FujiFilm",
                "WhiteBalanceFineTune",
                vec![Value::I32(20), Value::I32(-40)],
                "Red +20, Blue -40",
            ),
            // Wrong family0 or unsupported family1 must be ignored by CameraSettings fields
            make_tag("EXIF", "ExifIFD", "Sharpness", "Hard"),
            make_tag("MakerNotes", "Unknown", "Saturation", "High"),
            make_tag("XMP", "XMP-xmp", "FocusMode", "AF-C"),
        ];

        let details = detail_values(&tags);
        assert_eq!(details["filmSimulation"].values, vec!["Classic Chrome"]);
        assert_eq!(details["filmSimulation"].source, "MakerNotes:FilmMode");
        assert_eq!(details["highlightTone"].values, vec!["-0.5"]);
        assert_eq!(details["shadowTone"].values, vec!["+1 (medium hard)"]);
        assert_eq!(details["colorChromeEffect"].values, vec!["Weak"]);
        assert_eq!(details["colorChromeFxBlue"].values, vec!["Strong"]);
        assert_eq!(details["clarity"].values, vec!["0"]);
        assert_eq!(details["whiteBalanceShift"].values, vec!["Red +20, Blue -40"]);
        // Ignored because group did not match (MakerNotes, FujiFilm)
        assert!(!details.contains_key("sharpness"));
        assert!(!details.contains_key("saturation"));
        assert!(!details.contains_key("focusMode"));
        // Absent fields are omitted
        assert!(!details.contains_key("dynamicRange"));
        assert!(!details.contains_key("grainEffect"));
        assert!(!details.contains_key("driveMode"));
    }

    #[test]
    fn monochrome_simulations_override_film_mode_without_becoming_color_values() {
        for (code, name) in [
            (0x300, "None (B&W)"),
            (0x301, "B&W Red Filter"),
            (0x302, "B&W Yellow Filter"),
            (0x303, "B&W Green Filter"),
            (0x310, "B&W Sepia"),
            (0x500, "Acros"),
            (0x501, "Acros Red Filter"),
            (0x502, "Acros Yellow Filter"),
            (0x503, "Acros Green Filter"),
        ] {
            let mut saturation = make_tag("MakerNotes", "FujiFilm", "Saturation", name);
            saturation.raw_value = Value::U16(code);
            for film_mode in [None, Some("F0/Standard (Provia)")] {
                let mut tags = vec![saturation.clone()];
                if let Some(mode) = film_mode {
                    tags.push(make_tag("MakerNotes", "FujiFilm", "FilmMode", mode));
                }
                let details = detail_values(&tags);
                assert_eq!(details["filmSimulation"].values, vec![name]);
                assert_eq!(details["filmSimulation"].source, "MakerNotes:Saturation");
                assert!(!details.contains_key("saturation"));
                assert!(!detail_values_for(&tags, true).contains_key("filmSimulation"));
            }
        }
    }

    #[test]
    fn color_and_unknown_saturation_values_do_not_override_film_mode() {
        for code in [0, 0x100, 0x304, 0x504, 0x8000] {
            let mut saturation = make_tag("MakerNotes", "FujiFilm", "Saturation", "Color value");
            saturation.raw_value = Value::U16(code);
            let tags = vec![
                make_tag("MakerNotes", "FujiFilm", "FilmMode", "Classic Chrome"),
                saturation,
            ];
            let details = detail_values(&tags);
            assert_eq!(details["filmSimulation"].values, vec!["Classic Chrome"]);
            assert_eq!(details["saturation"].values, vec!["Color value"]);
        }
        for (family0, family1) in [("EXIF", "ExifIFD"), ("MakerNotes", "Unknown")] {
            let mut saturation = make_tag(family0, family1, "Saturation", "Acros");
            saturation.raw_value = Value::U16(0x500);
            let details = detail_values(&[
                make_tag("MakerNotes", "FujiFilm", "FilmMode", "Classic Chrome"),
                saturation,
            ]);
            assert_eq!(details["filmSimulation"].values, vec!["Classic Chrome"]);
            assert!(!details.contains_key("saturation"));
        }
        let mut sony_sat = make_tag("MakerNotes", "Sony", "Saturation", "Acros");
        sony_sat.raw_value = Value::U16(0x500);
        let sony_details = detail_values(&[
            make_tag("MakerNotes", "FujiFilm", "FilmMode", "Classic Chrome"),
            sony_sat,
        ]);
        assert_eq!(sony_details["filmSimulation"].values, vec!["Classic Chrome"]);
    }

    #[test]
    fn canon_makernotes_extract_brand_and_shared_fields_ignoring_track4() {
        let tags = vec![
            make_tag("MakerNotes", "Track4", "PictureStyle", "Track4Duplicate"),
            make_tag("MakerNotes", "Canon", "PictureStyle", "Landscape"),
            make_tag("MakerNotes", "Canon", "AutoLightingOptimizer", "Standard"),
            make_tag("MakerNotes", "Canon", "HighlightTonePriority", "Off"),
            make_tag("MakerNotes", "Canon", "ContinuousDrive", "Continuous, Low"),
            make_tag("MakerNotes", "Canon", "FocusMode", "AI Servo AF (Live View)"),
            make_tag("MakerNotes", "Canon", "HighISONoiseReduction", "Strong"),
            make_tag("MakerNotes", "Canon", "Contrast", "Normal"),
            make_tag("MakerNotes", "Canon", "Saturation", "Normal"),
            make_tag("MakerNotes", "Canon", "Sharpness", "5"),
            make_tag("MakerNotes", "Canon", "ImageStabilization", "On (2)"),
            make_tag("MakerNotes", "Canon", "WBShiftAB", "+2"),
            make_tag("MakerNotes", "Canon", "WBShiftGM", "-1"),
        ];
        let details = detail_values(&tags);
        assert_eq!(details["pictureStyle"].values, vec!["Landscape"]);
        assert_eq!(details["autoLightingOptimizer"].values, vec!["Standard"]);
        assert_eq!(details["highlightTonePriority"].values, vec!["Off"]);
        assert_eq!(details["driveMode"].values, vec!["Continuous, Low"]);
        assert_eq!(details["focusMode"].values, vec!["AI Servo AF (Live View)"]);
        assert_eq!(details["noiseReduction"].values, vec!["Strong"]);
        assert_eq!(details["contrast"].values, vec!["Normal"]);
        assert_eq!(details["saturation"].values, vec!["Normal"]);
        assert_eq!(details["sharpness"].values, vec!["5"]);
        assert_eq!(details["imageStabilization"].values, vec!["On (2)"]);
        assert_eq!(details["whiteBalanceShift"].values, vec!["AB +2, GM -1"]);
        assert!(!details.contains_key("shutterCount"));
    }

    #[test]
    fn canon_custom_settings_are_fallbacks_without_accepting_track4() {
        for (name, key) in [
            ("AutoLightingOptimizer", "autoLightingOptimizer"),
            ("HighlightTonePriority", "highlightTonePriority"),
            ("HighISONoiseReduction", "noiseReduction"),
        ] {
            let mut tags = vec![
                make_tag("MakerNotes", "Track4", name, "Duplicate"),
                make_tag("EXIF", "CanonCustom", name, "Wrong family"),
            ];
            assert!(!detail_values(&tags).contains_key(key));
            tags.push(make_tag("MakerNotes", "CanonCustom", name, "Off"));
            let details = detail_values(&tags);
            assert_eq!(details[key].values, vec!["Off"]);
            assert_eq!(details[key].source, format!("MakerNotes:{name}"));
            assert!(!detail_values_for(&tags, true).contains_key(key));

            // Canon takes precedence even if CanonCustom occurs first in the file.
            tags.push(make_tag("MakerNotes", "Canon", name, "On"));
            assert_eq!(detail_values(&tags)[key].values, vec!["On"]);
        }
    }

    #[test]
    fn nikon_makernotes_filter_na_placeholders_and_keep_shutter_count_distinct() {
        let tags = vec![
            make_tag("MakerNotes", "Nikon", "PictureControlName", "Auto"),
            make_tag("MakerNotes", "Nikon", "ActiveD-Lighting", "Off"),
            make_tag("MakerNotes", "Nikon", "Sharpness", "n/a"),
            make_tag("MakerNotes", "Nikon", "Clarity", "n/a"),
            make_tag("MakerNotes", "Nikon", "Contrast", "n/a"),
            make_tag("MakerNotes", "Nikon", "Saturation", "n/a"),
            make_tag("MakerNotes", "Nikon", "HighISONoiseReduction", "Low"),
            make_tag("MakerNotes", "Nikon", "NoiseReduction", "Off"),
            make_tag("MakerNotes", "Nikon", "FocusMode", "AF-C"),
            make_tag("MakerNotes", "Nikon", "ReleaseMode", "Single Frame"),
            make_tag("MakerNotes", "Nikon", "ShootingMode", "Single-Frame, Self-timer"),
            make_tag("MakerNotes", "Nikon", "VibrationReduction", "Off"),
            make_tag("MakerNotes", "Nikon", "WhiteBalanceFineTune", "0 0"),
            make_tag("MakerNotes", "Nikon", "ImageCount", "22017"),
            make_tag("MakerNotes", "Nikon", "ShutterCount", "28902"),
        ];
        let details = detail_values(&tags);
        assert_eq!(details["pictureControl"].values, vec!["Auto"]);
        assert_eq!(details["activeDLighting"].values, vec!["Off"]);
        assert!(!details.contains_key("sharpness"));
        assert!(!details.contains_key("clarity"));
        assert!(!details.contains_key("contrast"));
        assert!(!details.contains_key("saturation"));
        assert_eq!(details["noiseReduction"].values, vec!["Low"]);
        assert_eq!(details["driveMode"].values, vec!["Single Frame"]);
        assert_eq!(details["imageStabilization"].values, vec!["Off"]);
        assert_eq!(details["whiteBalanceShift"].values, vec!["0 0"]);
        assert_eq!(details["shutterCount"].values, vec!["28902"]);
    }

    #[test]
    fn sony_makernotes_extract_settings_and_ignore_sr2_lookup_ifds() {
        let tags = vec![
            make_tag("MakerNotes", "SR2DataIFD1", "ColorMode", "Vivid"),
            make_tag("MakerNotes", "Sony", "CreativeStyle", "Standard"),
            make_tag("MakerNotes", "Sony", "PictureProfile", "Gamma Still - Standard/Neutral (PP2)"),
            make_tag("MakerNotes", "Sony", "PictureEffect", "Off"),
            make_tag("MakerNotes", "Sony", "DynamicRangeOptimizer", "Off"),
            make_tag("MakerNotes", "Sony", "Contrast", "0"),
            make_tag("MakerNotes", "Sony", "Saturation", "0"),
            make_tag("MakerNotes", "Sony", "Sharpness", "0"),
            make_tag("MakerNotes", "Sony", "HighISONoiseReduction", "Normal"),
            make_tag("MakerNotes", "Sony", "WBShiftAB_GM", "0 0"),
            make_tag("MakerNotes", "Sony", "FocusMode", "AF-S"),
            make_tag("MakerNotes", "Sony", "ReleaseMode", "Normal"),
            make_tag("MakerNotes", "Sony", "ImageStabilization", "Off"),
            make_tag("MakerNotes", "Sony", "ShutterCount", "10"),
        ];
        let details = detail_values(&tags);
        assert_eq!(details["creativeStyle"].values, vec!["Standard"]);
        assert_eq!(
            details["pictureProfile"].values,
            vec!["Gamma Still - Standard/Neutral (PP2)"]
        );
        assert_eq!(details["pictureEffect"].values, vec!["Off"]);
        assert_eq!(details["dynamicRangeOptimizer"].values, vec!["Off"]);
        assert_eq!(details["whiteBalanceShift"].values, vec!["0 0"]);
        assert_eq!(details["driveMode"].values, vec!["Normal"]);
        assert_eq!(details["shutterCount"].values, vec!["10"]);
    }

    #[test]
    fn panasonic_and_leica_makernotes_extract_settings_and_wb_shift() {
        let pana_tags = vec![
            make_tag("MakerNotes", "Panasonic", "PhotoStyle", "Vivid"),
            make_tag("MakerNotes", "Panasonic", "IntelligentD-Range", "Standard"),
            make_tag("MakerNotes", "Panasonic", "Contrast", "Normal"),
            make_tag("MakerNotes", "Panasonic", "Saturation", "Normal"),
            make_tag("MakerNotes", "Panasonic", "Sharpness", "Normal"),
            make_tag("MakerNotes", "Panasonic", "NoiseReduction", "Standard"),
            make_tag("MakerNotes", "Panasonic", "FocusMode", "Auto"),
            make_tag("MakerNotes", "Panasonic", "ImageStabilization", "Dual2 IS"),
            make_tag("MakerNotes", "Panasonic", "WBShiftAB", "1"),
            make_tag("MakerNotes", "Panasonic", "WBShiftGM", "-2"),
        ];
        let pana = detail_values(&pana_tags);
        assert_eq!(pana["photoStyle"].values, vec!["Vivid"]);
        assert_eq!(pana["intelligentDRange"].values, vec!["Standard"]);
        assert_eq!(pana["imageStabilization"].values, vec!["Dual2 IS"]);
        assert_eq!(pana["whiteBalanceShift"].values, vec!["AB 1, GM -2"]);

        let leica_tags = vec![
            make_tag("MakerNotes", "Leica", "Contrast", "Normal"),
            make_tag("MakerNotes", "Leica", "Saturation", "High"),
        ];
        let leica = detail_values(&leica_tags);
        assert_eq!(leica["contrast"].values, vec!["Normal"]);
        assert_eq!(leica["saturation"].values, vec!["High"]);
        assert!(!leica.contains_key("photoStyle"));
    }

    #[test]
    fn olympus_and_om_system_makernotes_extract_settings_and_trim_art_filter() {
        let tags = vec![
            make_tag("MakerNotes", "Olympus", "PictureMode", "Natural; 2"),
            make_tag("MakerNotes", "Olympus", "ArtFilter", "Off; 0; 0; 0"),
            make_tag("MakerNotes", "Olympus", "Gradation", "Normal; User-Selected"),
            make_tag("MakerNotes", "Olympus", "ContrastSetting", "-3 (min -5, max 5)"),
            make_tag("MakerNotes", "Olympus", "CustomSaturation", "-2 (min -5, max 5)"),
            make_tag("MakerNotes", "Olympus", "SharpnessSetting", "-1 (min -5, max 5)"),
            make_tag("MakerNotes", "Olympus", "NoiseFilter", "Low"),
            make_tag("MakerNotes", "Olympus", "NoiseReduction", "(none)"),
            make_tag("MakerNotes", "Olympus", "FilmGrainEffect", "Off"),
            make_tag("MakerNotes", "Olympus", "WhiteBalanceFineTune", "0 0"),
            make_tag("MakerNotes", "Olympus", "FocusMode", "Single AF; S-AF, Imager AF"),
            make_tag("MakerNotes", "Olympus", "DriveMode", "HighRes Shot"),
            make_tag("MakerNotes", "Olympus", "ImageStabilization", "On, S-IS Auto"),
        ];
        let details = detail_values(&tags);
        assert_eq!(details["pictureMode"].values, vec!["Natural; 2"]);
        assert_eq!(details["artFilter"].values, vec!["Off"]);
        assert_eq!(details["gradation"].values, vec!["Normal; User-Selected"]);
        assert_eq!(details["contrast"].values, vec!["-3 (min -5, max 5)"]);
        assert_eq!(details["saturation"].values, vec!["-2 (min -5, max 5)"]);
        assert_eq!(details["sharpness"].values, vec!["-1 (min -5, max 5)"]);
        assert_eq!(details["noiseReduction"].values, vec!["Low"]);
        assert_eq!(details["grainEffect"].values, vec!["Off"]);
        assert_eq!(details["whiteBalanceShift"].values, vec!["0 0"]);
        assert_eq!(details["driveMode"].values, vec!["HighRes Shot"]);
        assert_eq!(details["imageStabilization"].values, vec!["On, S-IS Auto"]);
    }

    #[test]
    fn pentax_and_ricoh_makernotes_extract_settings_wb_shift_and_shutter_count() {
        let pentax_tags = vec![
            make_tag("MakerNotes", "Pentax", "ImageTone", "Monotone"),
            make_tag("MakerNotes", "Pentax", "DynamicRangeExpansion", "On; Auto; 0; 0"),
            make_tag("MakerNotes", "Pentax", "ShadowCorrection", "Auto"),
            make_tag("MakerNotes", "Pentax", "Contrast", "+1 (medium high)"),
            make_tag("MakerNotes", "Pentax", "Saturation", "0 (normal)"),
            make_tag("MakerNotes", "Pentax", "Sharpness", "+1 (medium hard)"),
            make_tag("MakerNotes", "Pentax", "HighISONoiseReduction", "Auto; Inactive"),
            make_tag("MakerNotes", "Pentax", "ClarityControl", "Off"),
            make_tag("MakerNotes", "Pentax", "WBShiftAB", "0"),
            make_tag("MakerNotes", "Pentax", "WBShiftGM", "0"),
            make_tag("MakerNotes", "Pentax", "FocusMode", "AF-C (Focus-priority)"),
            make_tag(
                "MakerNotes",
                "Pentax",
                "DriveMode",
                "Single-frame; No Timer; Shutter Button; Single Exposure",
            ),
            make_tag("MakerNotes", "Pentax", "ShakeReduction", "On (AA simulation off)"),
            make_tag("MakerNotes", "Pentax", "ShutterCount", "1057"),
        ];
        let details = detail_values(&pentax_tags);
        assert_eq!(details["imageTone"].values, vec!["Monotone"]);
        assert_eq!(details["dynamicRangeExpansion"].values, vec!["On; Auto"]);
        assert_eq!(details["shadowCorrection"].values, vec!["Auto"]);
        assert_eq!(details["contrast"].values, vec!["+1 (medium high)"]);
        assert_eq!(details["noiseReduction"].values, vec!["Auto; Inactive"]);
        assert_eq!(details["clarity"].values, vec!["Off"]);
        assert_eq!(details["whiteBalanceShift"].values, vec!["AB 0, GM 0"]);
        assert_eq!(details["imageStabilization"].values, vec!["On (AA simulation off)"]);
        assert_eq!(details["shutterCount"].values, vec!["1057"]);

        let legacy_ricoh = detail_values(&[
            make_tag("MakerNotes", "Ricoh", "NoiseReduction", "Off"),
            make_tag("MakerNotes", "Ricoh", "Saturation", "Unknown (48)"),
        ]);
        assert_eq!(legacy_ricoh["noiseReduction"].values, vec!["Off"]);
        assert!(!legacy_ricoh.contains_key("saturation"));
    }

    #[test]
    fn olympus_picture_mode_values_take_priority_over_legacy_settings() {
        let tags = vec![
            make_tag(
                "MakerNotes",
                "Olympus",
                "ContrastSetting",
                "0 (min -5, max 5)",
            ),
            make_tag(
                "MakerNotes",
                "Olympus",
                "PictureModeContrast",
                "2 (min -2, max 2)",
            ),
            make_tag(
                "MakerNotes",
                "Olympus",
                "CustomSaturation",
                "0 (min -5, max 5)",
            ),
            make_tag(
                "MakerNotes",
                "Olympus",
                "PictureModeSaturation",
                "1 (min -2, max 2)",
            ),
            make_tag(
                "MakerNotes",
                "Olympus",
                "SharpnessSetting",
                "0 (min -5, max 5)",
            ),
            make_tag(
                "MakerNotes",
                "Olympus",
                "PictureModeSharpness",
                "-1 (min -2, max 2)",
            ),
        ];
        let details = detail_values(&tags);
        assert_eq!(details["contrast"].values, vec!["2 (min -2, max 2)"]);
        assert_eq!(details["saturation"].values, vec!["1 (min -2, max 2)"]);
        assert_eq!(details["sharpness"].values, vec!["-1 (min -2, max 2)"]);
    }

    #[test]
    fn olympus_legacy_settings_remain_fallbacks_for_missing_or_empty_picture_mode_values() {
        for (key, picture_mode_tag, legacy_tag) in [
            ("contrast", "PictureModeContrast", "ContrastSetting"),
            ("saturation", "PictureModeSaturation", "CustomSaturation"),
            ("sharpness", "PictureModeSharpness", "SharpnessSetting"),
        ] {
            for picture_mode_value in [None, Some(""), Some("N/A")] {
                let mut tags = vec![make_tag(
                    "MakerNotes",
                    "Olympus",
                    legacy_tag,
                    "0 (min -5, max 5)",
                )];
                if let Some(value) = picture_mode_value {
                    tags.push(make_tag("MakerNotes", "Olympus", picture_mode_tag, value));
                }
                let details = detail_values(&tags);
                assert_eq!(details[key].values, vec!["0 (min -5, max 5)"]);
                assert_eq!(details[key].source, format!("MakerNotes:{legacy_tag}"));
            }
        }
    }

    #[test]
    fn makernotes_never_shadow_standard_exif_capture_fields() {
        let tags = vec![
            make_tag("EXIF", "ExifIFD", "WhiteBalance", "Auto"),
            make_tag("EXIF", "ExifIFD", "ExposureProgram", "Aperture-priority AE"),
            make_tag("MakerNotes", "FujiFilm", "WhiteBalance", "Daylight Fluorescent"),
            make_tag("MakerNotes", "FujiFilm", "Flash", "Off"),
            make_tag("MakerNotes", "FujiFilm", "Sharpness", "+2 (hard)"),
        ];

        let details = detail_values(&tags);
        assert_eq!(details["whiteBalance"].values, vec!["Auto"]);
        assert_eq!(details["whiteBalance"].source, "EXIF:WhiteBalance");
        assert_eq!(details["exposureProgram"].values, vec!["Aperture-priority AE"]);
        // MakerNotes:Flash must NOT populate Capture's standard EXIF flash field
        assert!(!details.contains_key("flash"));
        // MakerNotes:Sharpness populates CameraSettings sharpness
        assert_eq!(details["sharpness"].values, vec!["+2 (hard)"]);
        assert_eq!(details["sharpness"].source, "MakerNotes:Sharpness");
    }

    #[test]
    fn camera_settings_handles_missing_and_partial_combined_fields() {
        // 1. Auto + AutoDynamicRange (e.g. X-H2)
        let auto_tags = vec![
            make_tag("MakerNotes", "FujiFilm", "DynamicRangeSetting", "Auto"),
            make_tag("MakerNotes", "FujiFilm", "AutoDynamicRange", "100%"),
            make_tag("MakerNotes", "FujiFilm", "GrainEffectRoughness", "Weak"),
            make_tag("MakerNotes", "FujiFilm", "GrainEffectSize", "Small"),
        ];
        let auto_details = detail_values(&auto_tags);
        assert_eq!(auto_details["dynamicRange"].values, vec!["Auto (DR100)"]);
        assert_eq!(auto_details["grainEffect"].values, vec!["Weak / Small"]);

        // 2. Manual + DevelopmentDynamicRange (e.g. X-Pro1 / X-Pro2) + Grain Off without Size
        let manual_tags = vec![
            make_tag("MakerNotes", "FujiFilm", "DynamicRangeSetting", "Manual"),
            make_tag("MakerNotes", "FujiFilm", "DevelopmentDynamicRange", "200"),
            make_tag("MakerNotes", "FujiFilm", "GrainEffectRoughness", "Off"),
        ];
        let manual_details = detail_values(&manual_tags);
        assert_eq!(manual_details["dynamicRange"].values, vec!["DR200"]);
        assert_eq!(manual_details["grainEffect"].values, vec!["Off"]);

        // 3. Partial tags: Auto without AutoDynamicRange/DevelopmentDynamicRange never guesses DR100
        let partial_tags = vec![
            make_tag("MakerNotes", "FujiFilm", "DynamicRangeSetting", "Auto"),
            make_tag("MakerNotes", "FujiFilm", "GrainEffectRoughness", "Strong"),
        ];
        let partial_details = detail_values(&partial_tags);
        assert_eq!(partial_details["dynamicRange"].values, vec!["Auto"]);
        assert_eq!(partial_details["grainEffect"].values, vec!["Strong"]);

        // 4. Empty tags produce no CameraSettings entries
        assert!(detail_values(&[]).is_empty());
    }

    #[test]
    fn fujifilm_drange_priority_modes_override_standard_fallback() {
        // DRP Auto (chose Weak) — exiftool-rs emits DRangePriorityFixed="Weak"
        let drp_auto = detail_values(&[
            make_tag("MakerNotes", "FujiFilm", "DynamicRange", "Standard"),
            make_tag("MakerNotes", "FujiFilm", "DRangePriority", "Auto"),
            make_tag("MakerNotes", "FujiFilm", "DRangePriorityFixed", "Weak"),
        ]);
        assert_eq!(
            drp_auto["dynamicRange"].values,
            vec!["D-Range Priority Auto (Weak)"]
        );
        assert_eq!(drp_auto["dynamicRange"].source, "MakerNotes:DRangePriority");

        // DRP Fixed Strong — exiftool-rs emits DRangePriorityAuto="Strong"
        let drp_strong = detail_values(&[
            make_tag("MakerNotes", "FujiFilm", "DynamicRange", "Standard"),
            make_tag("MakerNotes", "FujiFilm", "DRangePriority", "Fixed"),
            make_tag("MakerNotes", "FujiFilm", "DRangePriorityAuto", "Strong"),
        ]);
        assert_eq!(
            drp_strong["dynamicRange"].values,
            vec!["D-Range Priority Strong"]
        );

        // DRP Fixed Weak
        let drp_weak = detail_values(&[
            make_tag("MakerNotes", "FujiFilm", "DynamicRange", "Standard"),
            make_tag("MakerNotes", "FujiFilm", "DRangePriority", "Fixed"),
            make_tag("MakerNotes", "FujiFilm", "DRangePriorityAuto", "Weak"),
        ]);
        assert_eq!(
            drp_weak["dynamicRange"].values,
            vec!["D-Range Priority Weak"]
        );

        // DRP Auto without strength tag
        let drp_auto_only = detail_values(&[
            make_tag("MakerNotes", "FujiFilm", "DynamicRange", "Standard"),
            make_tag("MakerNotes", "FujiFilm", "DRangePriority", "Auto"),
        ]);
        assert_eq!(
            drp_auto_only["dynamicRange"].values,
            vec!["D-Range Priority Auto"]
        );
    }

    #[test]
    fn camera_settings_excluded_from_stored_scan_and_disjoint_from_capture() {
        let tags = vec![
            make_tag("EXIF", "ExifIFD", "WhiteBalance", "Auto"),
            make_tag("MakerNotes", "FujiFilm", "FilmMode", "Provia/Standard"),
            make_tag("MakerNotes", "FujiFilm", "DynamicRangeSetting", "Manual"),
            make_tag("MakerNotes", "FujiFilm", "DevelopmentDynamicRange", "400"),
        ];

        // Scan path (stored_only = true) must never emit CameraSettings fields
        let stored = detail_values_for(&tags, true);
        assert!(!stored.contains_key("filmSimulation"));
        assert!(!stored.contains_key("dynamicRange"));

        // Section filtering keeps Capture and CameraSettings strictly disjoint
        let mut capture = detail_values(&tags);
        capture.retain(|key, _| {
            schema::DETAIL_FIELDS
                .iter()
                .any(|f| f.key == key && f.section == Some(schema::DetailSection::Capture))
        });
        assert!(capture.contains_key("whiteBalance"));
        assert!(!capture.contains_key("filmSimulation"));
        assert!(!capture.contains_key("dynamicRange"));

        let mut camera = detail_values(&tags);
        camera.retain(|key, _| {
            schema::DETAIL_FIELDS
                .iter()
                .any(|f| f.key == key && f.section == Some(schema::DetailSection::CameraSettings))
        });
        assert!(camera.contains_key("filmSimulation"));
        assert!(camera.contains_key("dynamicRange"));
        assert!(!camera.contains_key("whiteBalance"));
    }
}

/// Read-only detail values, deliberately excluded from catalog rows and search indexes.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailValue {
    pub values: Vec<String>,
    pub source: String,
}
pub type Details = std::collections::BTreeMap<String, DetailValue>;

#[derive(Default)]
struct DetailCacheEntry {
    embedded: Option<Details>,
    refresh_key: Option<String>,
    sidecar: Option<(String, Option<String>, Details)>,
}
type SharedDetails = std::sync::Arc<std::sync::Mutex<DetailCacheEntry>>;
fn detail_cache() -> &'static std::sync::Mutex<std::collections::VecDeque<(String, SharedDetails)>>
{
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::VecDeque<(String, SharedDetails)>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}
fn detail_bytes(details: &Details) -> usize {
    details
        .values()
        .map(|value| value.values.iter().map(String::len).sum::<usize>())
        .sum()
}
fn trim_detail_cache() {
    if let Ok(mut cache) = detail_cache().lock() {
        let mut bytes = cache
            .iter()
            .filter_map(|(_, entry)| entry.try_lock().ok())
            .map(|entry| {
                entry.embedded.as_ref().map(detail_bytes).unwrap_or(0)
                    + entry
                        .sidecar
                        .as_ref()
                        .map(|(_, _, data)| detail_bytes(data))
                        .unwrap_or(0)
            })
            .sum::<usize>();
        let mut index = 0;
        while index < cache.len() && (cache.len() > 16 || bytes > 4 * 1024 * 1024) {
            // Never evict an extraction that another request is using or waiting for.
            if std::sync::Arc::strong_count(&cache[index].1) == 1 {
                let (_, entry) = cache.remove(index).unwrap();
                if let Ok(entry) = entry.lock() {
                    bytes = bytes.saturating_sub(
                        entry.embedded.as_ref().map(detail_bytes).unwrap_or(0)
                            + entry
                                .sidecar
                                .as_ref()
                                .map(|(_, _, data)| detail_bytes(data))
                                .unwrap_or(0),
                    );
                }
            } else {
                index += 1;
            }
        }
    }
}
fn bound_details(details: &mut Details) {
    for value in details.values_mut() {
        value.values = value
            .values
            .iter()
            .take(64)
            .map(|v| v.chars().take(32768).collect())
            .collect();
    }
}
fn extract_detail_values(path: &Path, info: &std::fs::Metadata) -> Result<Details, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    // SAFETY: read-only mapping, scoped to this synchronous extraction, as in read_uncached.
    let mapping = unsafe { memmap2::Mmap::map(&file) };
    let fallback;
    let bytes: &[u8] = match &mapping {
        Ok(mapped) => mapped,
        Err(_) => {
            fallback = std::fs::read(path).map_err(|e| e.to_string())?;
            &fallback
        }
    };
    // Extract once and keep only our small mapped values in the detail cache.
    let tags = READER.with(|reader| reader.extract_info(path))
        .map_err(|e| e.to_string())?;
    let mut details = detail_values(&tags);
    for packet in embedded_packets(bytes, &tags) {
        if let Ok(mut source) = crate::metadata::xmp::source_details(&packet) {
            for value in source.values_mut() {
                value.source = value.source.replace("Sidecar XMP", "Embedded XMP");
            }
            details.extend(source);
        }
    }
    let after = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if after.len() != info.len() || after.modified().ok() != info.modified().ok() {
        return Err("Original changed while reading metadata".into());
    }
    bound_details(&mut details);
    Ok(details)
}
pub fn read_details(
    path: &Path,
    force: bool,
    section: &str,
    refresh_key: Option<&str>,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<Details, String> {
    let section = schema::DetailSection::parse(section).ok_or("Unknown metadata section")?;
    let info = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if crate::t_utils::is_cloud_only(&info) {
        return Err("Original is not available locally".into());
    }
    let key = format!(
        "{}:{:?}:{}",
        path.display(),
        info.modified().ok(),
        info.len()
    );
    let shared = {
        let mut cache = detail_cache().lock().map_err(|e| e.to_string())?;
        if let Some(index) = cache.iter().position(|(k, _)| k == &key) {
            let entry = cache.remove(index).unwrap();
            let shared = entry.1.clone();
            cache.push_back(entry);
            shared
        } else {
            let shared = std::sync::Arc::new(std::sync::Mutex::new(DetailCacheEntry::default()));
            cache.push_back((key, shared.clone()));
            shared
        }
    };
    // A per-file lock coalesces simultaneous section requests, including refreshes.
    let result = (|| {
        let mut entry = shared.lock().map_err(|e| e.to_string())?;
        if cancelled.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            return Err("Metadata request cancelled".into());
        }
        if entry.embedded.is_none()
            || (force && (refresh_key.is_none() || entry.refresh_key.as_deref() != refresh_key))
        {
            entry.embedded = Some(extract_detail_values(path, &info)?);
            entry.refresh_key = refresh_key.map(str::to_owned);
            entry.sidecar = None;
        }
        let mut details = entry.embedded.as_ref().unwrap().clone();
        // Folded source sections never cause sidecar discovery or reading.
        if section == schema::DetailSection::Source {
            if let Some(path) = crate::metadata::xmp::find_xmp_sidecar(path) {
                let sidecar_info = std::fs::metadata(&path).map_err(|e| e.to_string())?;
                if !crate::t_utils::is_cloud_only(&sidecar_info) {
                    let key = format!(
                        "{}:{:?}:{}",
                        path.display(),
                        sidecar_info.modified().ok(),
                        sidecar_info.len()
                    );
                    let cached = entry.sidecar.as_ref().is_some_and(|(old, epoch, _)| {
                        old == &key
                            && (!force
                                || (refresh_key.is_some() && epoch.as_deref() == refresh_key))
                    });
                    if !cached {
                        use std::io::Read;
                        let mut xml = String::new();
                        std::fs::File::open(&path)
                            .map_err(|e| e.to_string())?
                            .take(16 * 1024 * 1024 + 1)
                            .read_to_string(&mut xml)
                            .map_err(|e| e.to_string())?;
                        if xml.len() > 16 * 1024 * 1024 {
                            return Err("XMP exceeds 16 MiB size limit".into());
                        }
                        let mut source = crate::metadata::xmp::source_details(&xml)?;
                        bound_details(&mut source);
                        entry.sidecar = Some((key, refresh_key.map(str::to_owned), source));
                    }
                    details.extend(entry.sidecar.as_ref().unwrap().2.clone());
                }
            }
        }
        details.retain(|key, _| schema::DETAIL_FIELDS.iter().any(|field|
            field.key == key && field.section == Some(section)
        ));
        Ok(details)
    })();
    drop(shared);
    trim_detail_cache();
    result
}

fn detail_values(tags: &[Tag]) -> Details {
    detail_values_for(tags, false)
}

fn is_placeholder_maker_value(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("n/a")
        || trimmed.eq_ignore_ascii_case("(none)")
}

fn find_maker_tag_entry<'a>(
    tags: &'a [Tag],
    family0: &str,
    family1: &str,
    name: &str,
) -> Option<&'a Tag> {
    tags.iter().find(|tag| {
        tag.group.family0 == family0
            && tag.group.family1 == family1
            && tag.name == name
            && !matches!(tag.raw_value, Value::Binary(_) | Value::Undefined(_))
            && !is_placeholder_maker_value(&tag.print_value)
            && !tag.print_value.contains('\0')
    })
}

fn detail_values_for(tags: &[Tag], stored_only: bool) -> Details {
    let mut result = Details::new();
    for field in schema::DETAIL_FIELDS {
        let key = field.key;
        if (!stored_only && field.section.is_none()) || (stored_only && !field.stored) {
            continue;
        }
        if let Some(sources) = field.maker_sources {
            if let Some(tag) = sources
                .iter()
                .find_map(|(f0, f1, name)| find_maker_tag_entry(tags, f0, f1, name))
            {
                let value: String = tag.print_value.trim().chars().take(32768).collect();
                if !value.is_empty() {
                    result.insert(
                        key.into(),
                        DetailValue {
                            values: vec![value],
                            source: format!("{}:{}", tag.group.family0, tag.name),
                        },
                    );
                }
            }
            continue;
        }
        let names = field.backend_names;
        if names.is_empty() {
            continue;
        }
        let descriptive = field.descriptive;
        let candidate = tags
            .iter()
            .filter(|tag| names.contains(&tag.name.as_str()))
            .filter(|tag| {
                if descriptive {
                    schema::SOURCE_PRIORITY.contains(&tag.group.family0.as_str())
                } else {
                    schema::TECHNICAL_GROUPS.contains(&tag.group.family0.as_str())
                }
            })
            .filter(|tag| !matches!(tag.raw_value, Value::Binary(_) | Value::Undefined(_)))
            .min_by_key(|tag| {
                if descriptive {
                    source_rank(tag)
                } else {
                    if tag.group.family0 == "XMP" { 1 } else { 0 }
                }
            });
        if let Some(tag) = candidate {
            let values = match &tag.raw_value {
                Value::List(items) => items.iter().map(|v| v.to_display_string()).collect(),
                _ => vec![tag.print_value.clone()],
            };
            let values: Vec<_> = values
                .into_iter()
                .filter(|v| !v.trim().is_empty() && !v.contains('\0'))
                .map(|v| v.chars().take(32768).collect())
                .take(64)
                .collect();
            if !values.is_empty() {
                result.insert(
                    key.into(),
                    DetailValue {
                        values,
                        source: format!("{}:{}", tag.group.family0, tag.name),
                    },
                );
            }
        }
    }
    if !stored_only {
        apply_camera_settings_formatters(tags, &mut result);
    }
    result
}

fn find_fuji_maker_tag_entry<'a>(tags: &'a [Tag], name: &str) -> Option<&'a Tag> {
    find_maker_tag_entry(tags, "MakerNotes", "FujiFilm", name)
}

fn find_fuji_maker_tag<'a>(tags: &'a [Tag], name: &str) -> Option<&'a str> {
    find_fuji_maker_tag_entry(tags, name).map(|tag| tag.print_value.trim())
}

fn normalize_fuji_dr_level(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('%').trim();
    if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
        format!("DR{}", trimmed)
    } else {
        raw.trim().to_string()
    }
}

fn format_fuji_dynamic_range(tags: &[Tag]) -> Option<DetailValue> {
    let setting = find_fuji_maker_tag(tags, "DynamicRangeSetting");
    let auto_dr = find_fuji_maker_tag(tags, "AutoDynamicRange");
    let dev_dr = find_fuji_maker_tag(tags, "DevelopmentDynamicRange");
    let drp = find_fuji_maker_tag(tags, "DRangePriority");
    // ExifTool/exiftool-rs swaps DRangePriorityAuto (0x1444) and DRangePriorityFixed (0x1445)
    // relative to exiv2, so accept whichever strength tag is present.
    let drp_level = find_fuji_maker_tag(tags, "DRangePriorityAuto")
        .or_else(|| find_fuji_maker_tag(tags, "DRangePriorityFixed"));
    let base_dr = find_fuji_maker_tag(tags, "DynamicRange");

    let (formatted, source) = if let Some(s) = setting {
        if s.eq_ignore_ascii_case("Auto") {
            if let Some(level) = auto_dr.or(dev_dr) {
                (
                    format!("Auto ({})", normalize_fuji_dr_level(level)),
                    "MakerNotes:DynamicRangeSetting",
                )
            } else {
                ("Auto".to_string(), "MakerNotes:DynamicRangeSetting")
            }
        } else if s.eq_ignore_ascii_case("Manual") {
            if let Some(level) = dev_dr {
                (
                    normalize_fuji_dr_level(level),
                    "MakerNotes:DevelopmentDynamicRange",
                )
            } else if let Some(base) = base_dr {
                (base.to_string(), "MakerNotes:DynamicRange")
            } else {
                ("Manual".to_string(), "MakerNotes:DynamicRangeSetting")
            }
        } else if let Some(level) = dev_dr.or(auto_dr) {
            (
                format!("{} ({})", s, normalize_fuji_dr_level(level)),
                "MakerNotes:DynamicRangeSetting",
            )
        } else {
            (s.to_string(), "MakerNotes:DynamicRangeSetting")
        }
    } else if let Some(level) = dev_dr {
        (
            normalize_fuji_dr_level(level),
            "MakerNotes:DevelopmentDynamicRange",
        )
    } else if let Some(level) = auto_dr {
        (
            normalize_fuji_dr_level(level),
            "MakerNotes:AutoDynamicRange",
        )
    } else if let Some(p) = drp {
        let label = if p.eq_ignore_ascii_case("Auto") {
            match drp_level {
                Some(level) => format!("D-Range Priority Auto ({})", level),
                None => "D-Range Priority Auto".to_string(),
            }
        } else if p.eq_ignore_ascii_case("Fixed") {
            match drp_level {
                Some(level) => format!("D-Range Priority {}", level),
                None => "D-Range Priority Fixed".to_string(),
            }
        } else {
            match drp_level {
                Some(level) => format!("D-Range Priority {} ({})", p, level),
                None => format!("D-Range Priority {}", p),
            }
        };
        (label, "MakerNotes:DRangePriority")
    } else if let Some(base) = base_dr {
        (base.to_string(), "MakerNotes:DynamicRange")
    } else {
        return None;
    };

    Some(DetailValue {
        values: vec![formatted],
        source: source.to_string(),
    })
}

fn format_fuji_grain_effect(tags: &[Tag]) -> Option<DetailValue> {
    let roughness = find_fuji_maker_tag(tags, "GrainEffectRoughness");
    let size = find_fuji_maker_tag(tags, "GrainEffectSize");

    let (formatted, source) = match (roughness, size) {
        (Some(r), _) if r.eq_ignore_ascii_case("Off") => {
            ("Off".to_string(), "MakerNotes:GrainEffectRoughness")
        }
        (Some(r), Some(s)) if !s.eq_ignore_ascii_case("Off") => (
            format!("{} / {}", r, s),
            "MakerNotes:GrainEffectRoughness",
        ),
        (Some(r), _) => (r.to_string(), "MakerNotes:GrainEffectRoughness"),
        (None, Some(s)) => (s.to_string(), "MakerNotes:GrainEffectSize"),
        (None, None) => return None,
    };

    Some(DetailValue {
        values: vec![formatted],
        source: source.to_string(),
    })
}

fn format_ab_gm_wb_shift(tags: &[Tag], family1: &str) -> Option<DetailValue> {
    let ab = find_maker_tag_entry(tags, "MakerNotes", family1, "WBShiftAB")
        .map(|t| t.print_value.trim());
    let gm = find_maker_tag_entry(tags, "MakerNotes", family1, "WBShiftGM")
        .map(|t| t.print_value.trim());

    let (formatted, source) = match (ab, gm) {
        (Some(a), Some(g)) => (format!("AB {}, GM {}", a, g), "MakerNotes:WBShiftAB"),
        (Some(a), None) => (format!("AB {}", a), "MakerNotes:WBShiftAB"),
        (None, Some(g)) => (format!("GM {}", g), "MakerNotes:WBShiftGM"),
        (None, None) => return None,
    };

    Some(DetailValue {
        values: vec![formatted],
        source: source.to_string(),
    })
}

fn trim_trailing_zero_segments(value: &str) -> String {
    let mut parts: Vec<&str> = value.split(';').map(str::trim).filter(|s| !s.is_empty()).collect();
    while parts.len() > 1 && parts.last() == Some(&"0") {
        parts.pop();
    }
    parts.join("; ")
}

fn apply_camera_settings_formatters(tags: &[Tag], result: &mut Details) {
    // Fujifilm stores monochrome simulations in Saturation, not FilmMode.
    if let Some(tag) = find_fuji_maker_tag_entry(tags, "Saturation") {
        if matches!(
            tag.raw_value.as_u64(),
            Some(0x300..=0x303 | 0x310 | 0x500..=0x503)
        ) {
            if let Some(simulation) = result.remove("saturation") {
                result.insert("filmSimulation".into(), simulation);
            }
        }
    }
    if let Some(dr) = format_fuji_dynamic_range(tags) {
        result.insert("dynamicRange".into(), dr);
    }
    if let Some(grain) = format_fuji_grain_effect(tags) {
        result.insert("grainEffect".into(), grain);
    }
    if !result.contains_key("whiteBalanceShift") {
        if let Some(wb) = format_ab_gm_wb_shift(tags, "Canon")
            .or_else(|| format_ab_gm_wb_shift(tags, "Panasonic"))
            .or_else(|| format_ab_gm_wb_shift(tags, "Pentax"))
        {
            result.insert("whiteBalanceShift".into(), wb);
        }
    }
    for key in ["artFilter", "dynamicRangeExpansion"] {
        if let Some(detail) = result.get_mut(key) {
            for value in &mut detail.values {
                *value = trim_trailing_zero_segments(value);
            }
        }
    }
}

// Cancellation also covers tokens cancelled before their extraction command arrives.
type DetailRequestFlag = std::sync::Arc<std::sync::atomic::AtomicBool>;
type DetailRequestMap = std::collections::HashMap<String, (DetailRequestFlag, std::time::Instant)>;
fn detail_requests() -> &'static std::sync::Mutex<DetailRequestMap> {
    static REQUESTS: std::sync::OnceLock<std::sync::Mutex<DetailRequestMap>> =
        std::sync::OnceLock::new();
    REQUESTS.get_or_init(Default::default)
}
fn prune_detail_requests(requests: &mut DetailRequestMap) {
    requests.retain(|_, (flag, time)| {
        time.elapsed().as_secs() < 300 || std::sync::Arc::strong_count(flag) > 1
    });
}
pub fn begin_detail_request(id: &str) -> Result<DetailRequestFlag, String> {
    if id.is_empty() || id.len() > 128 {
        return Err("Invalid metadata request token".into());
    }
    let mut requests = detail_requests().lock().map_err(|e| e.to_string())?;
    prune_detail_requests(&mut requests);
    if requests.len() >= 1024 && !requests.contains_key(id) {
        return Err("Too many metadata requests".into());
    }
    Ok(requests
        .entry(id.into())
        .or_insert_with(|| (Default::default(), std::time::Instant::now()))
        .0
        .clone())
}
pub fn cancel_detail_requests(ids: &[String]) -> Result<(), String> {
    if ids.len() > 32 {
        return Err("Too many metadata cancellation tokens".into());
    }
    for id in ids {
        begin_detail_request(id)?.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}
pub struct DetailRequestGuard(pub String);
impl Drop for DetailRequestGuard {
    fn drop(&mut self) {
        if let Ok(mut requests) = detail_requests().lock() {
            requests.remove(&self.0);
        }
    }
}
