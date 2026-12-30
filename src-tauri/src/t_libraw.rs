use crate::t_raw_display::RawDisplayOptions;

use exif;
use fast_image_resize as fir;
use image::{DynamicImage, ImageBuffer, Luma, Rgb, Rgba};
use std::ffi::{CStr, CString};
use std::io::Cursor;
use std::os::raw::{c_char, c_int, c_void};
use std::path::Path;

const LIBRAW_THUMBNAIL_JPEG: i32 = 1;

const LIBRAW_IMAGE_JPEG: i32 = 1;
const LIBRAW_IMAGE_BITMAP: i32 = 2;

#[repr(C)]
struct LapLibRawImage {
    data: *mut u8,
    owner: *mut c_void,
    len: u32,
    format: c_int,
    width: u16,
    height: u16,
    colors: u16,
    bits: u16,
    flip: c_int,
}

#[repr(C)]
struct LapLibRawMeta {
    make: [c_char; 128],
    model: [c_char; 128],
    software: [c_char; 128],
    artist: [c_char; 64],
    desc: [c_char; 512],
    timestamp: i64,
    iso_speed: f32,
    shutter: f32,
    aperture: f32,
    focal_len: f32,
    flash_used: f32,
    lens_make: [c_char; 128],
    lens_model: [c_char; 128],
    min_focal: f32,
    max_focal: f32,
    max_ap_min_focal: f32,
    max_ap_max_focal: f32,
}

#[repr(C)]
struct LapLibRawThumbInfo {
    is_jpeg: c_int,
    width: u16,
    height: u16,
    len: u32,
    flip: c_int,
}

#[link(name = "lap_libraw_shim", kind = "static")]
unsafe extern "C" {
    fn lap_libraw_open_file(utf8_path: *const c_char, err: *mut c_int) -> *mut c_void;
    fn lap_libraw_close(raw: *mut c_void);
    fn lap_libraw_strerror(code: c_int) -> *const c_char;
    fn lap_libraw_get_dimensions(
        raw: *mut c_void,
        width: *mut u32,
        height: *mut u32,
        flip: *mut c_int,
    ) -> c_int;
    fn lap_libraw_get_meta(raw: *mut c_void, out: *mut LapLibRawMeta) -> c_int;
    fn lap_libraw_get_thumbnail_count(raw: *mut c_void) -> c_int;
    fn lap_libraw_get_thumbnail_info(
        raw: *mut c_void,
        index: c_int,
        out: *mut LapLibRawThumbInfo,
    ) -> c_int;
    fn lap_libraw_extract_thumbnail(
        raw: *mut c_void,
        index: c_int,
        out: *mut LapLibRawImage,
    ) -> c_int;
    fn lap_libraw_render_preview(
        raw: *mut c_void,
        half_size: c_int,
        strict_data_error: c_int,
        auto_bright: c_int,
        out: *mut LapLibRawImage,
    ) -> c_int;
    fn lap_libraw_free_image(img: *mut LapLibRawImage);
}

#[derive(Clone, Debug)]
struct RawImageBlob {
    format: i32,
    width: u32,
    height: u32,
    colors: u16,
    bits: u16,
    flip: i32,
    data: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
struct RawThumbDescriptor {
    index: i32,
    is_jpeg: bool,
    width: u32,
    height: u32,
    len: u32,
}

struct RawHandle {
    raw: *mut c_void,
}

impl Drop for RawHandle {
    fn drop(&mut self) {
        unsafe { lap_libraw_close(self.raw) };
    }
}

fn file_extension(file_path: &str) -> Option<String> {
    Path::new(file_path)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
}

fn encode_as_jpeg(img: DynamicImage) -> Result<Vec<u8>, String> {
    let encoded = match img {
        DynamicImage::ImageRgb8(ref rgb) => crate::t_jpeg::encode_rgb8(rgb, 85),
        other => crate::t_jpeg::encode_rgb8(&other.into_rgb8(), 85),
    };
    encoded.map_err(|e| format!("Failed to encode image as JPEG: {}", e))
}

fn orient_image(img: DynamicImage, orientation: i32) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

fn decode_bitmap_image(
    width: u32,
    height: u32,
    colors: u16,
    bits: u16,
    data: Vec<u8>,
) -> Result<DynamicImage, String> {
    match (colors, bits) {
        (1, 8) => {
            let image = ImageBuffer::<Luma<u8>, _>::from_raw(width, height, data)
                .ok_or("Failed to create grayscale image buffer")?;
            Ok(DynamicImage::ImageLuma8(image))
        }
        (3, 8) => {
            let image = ImageBuffer::<Rgb<u8>, _>::from_raw(width, height, data)
                .ok_or("Failed to create RGB image buffer")?;
            Ok(DynamicImage::ImageRgb8(image))
        }
        (4, 8) => {
            let image = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, data)
                .ok_or("Failed to create RGBA image buffer")?;
            Ok(DynamicImage::ImageRgba8(image))
        }
        (1, 16) => {
            let data = data
                .chunks_exact(2)
                .map(|chunk| chunk[1])
                .collect::<Vec<u8>>();
            let image = ImageBuffer::<Luma<u8>, _>::from_raw(width, height, data)
                .ok_or("Failed to create 16-bit grayscale image buffer")?;
            Ok(DynamicImage::ImageLuma8(image))
        }
        (3, 16) => {
            let data = data
                .chunks_exact(2)
                .map(|chunk| chunk[1])
                .collect::<Vec<u8>>();
            let image = ImageBuffer::<Rgb<u8>, _>::from_raw(width, height, data)
                .ok_or("Failed to create 16-bit RGB image buffer")?;
            Ok(DynamicImage::ImageRgb8(image))
        }
        (4, 16) => {
            let data = data
                .chunks_exact(2)
                .map(|chunk| chunk[1])
                .collect::<Vec<u8>>();
            let image = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, data)
                .ok_or("Failed to create 16-bit RGBA image buffer")?;
            Ok(DynamicImage::ImageRgba8(image))
        }
        _ => Err(format!(
            "Unsupported bitmap payload: colors={}, bits={}",
            colors, bits
        )),
    }
}

fn decode_processed_image(image: RawImageBlob) -> Result<DynamicImage, String> {
    match image.format {
        LIBRAW_IMAGE_JPEG => image::load_from_memory(&image.data)
            .map_err(|e| format!("Failed to decode processed RAW JPEG preview: {}", e)),
        LIBRAW_IMAGE_BITMAP => decode_bitmap_image(
            image.width,
            image.height,
            image.colors,
            image.bits,
            image.data,
        ),
        _ => Err(format!(
            "Unsupported processed RAW image format: {}",
            image.format
        )),
    }
}

fn libraw_error(code: i32, context: &str) -> String {
    let message = unsafe {
        let ptr = lap_libraw_strerror(code);
        if ptr.is_null() {
            None
        } else {
            CStr::from_ptr(ptr).to_str().ok().map(str::to_string)
        }
    }
    .unwrap_or_else(|| format!("LibRaw error {}", code));

    format!("{}: {}", context, message)
}

impl RawHandle {
    fn open(file_path: &str) -> Result<Self, String> {
        let c_path = CString::new(file_path)
            .map_err(|_| format!("Invalid RAW path containing NUL byte: {}", file_path))?;
        let mut err = 0;
        let raw = unsafe { lap_libraw_open_file(c_path.as_ptr(), &mut err) };
        if raw.is_null() {
            return Err(libraw_error(err, "Failed to open RAW file with LibRaw"));
        }

        Ok(Self { raw })
    }

    fn dimensions(&self) -> Result<(u32, u32), String> {
        let mut width = 0;
        let mut height = 0;
        let mut flip = 0;
        let ret =
            unsafe { lap_libraw_get_dimensions(self.raw, &mut width, &mut height, &mut flip) };
        if ret != 0 {
            return Err(libraw_error(ret, "Failed to resolve RAW dimensions"));
        }
        if width == 0 || height == 0 {
            return Err("LibRaw resolved empty RAW dimensions".to_string());
        }
        Ok((width, height))
    }

    fn dimensions_with_flip(&self) -> Result<(u32, u32, i32), String> {
        let mut width = 0;
        let mut height = 0;
        let mut flip = 0;
        let ret =
            unsafe { lap_libraw_get_dimensions(self.raw, &mut width, &mut height, &mut flip) };
        if ret != 0 {
            return Err(libraw_error(ret, "Failed to resolve RAW dimensions"));
        }
        if width == 0 || height == 0 {
            return Err("LibRaw resolved empty RAW dimensions".to_string());
        }
        Ok((width, height, flip))
    }

    fn meta(&self) -> Result<RawMeta, String> {
        let mut out = LapLibRawMeta {
            make: [0; 128],
            model: [0; 128],
            software: [0; 128],
            artist: [0; 64],
            desc: [0; 512],
            timestamp: 0,
            iso_speed: 0.0,
            shutter: 0.0,
            aperture: 0.0,
            focal_len: 0.0,
            flash_used: 0.0,
            lens_make: [0; 128],
            lens_model: [0; 128],
            min_focal: 0.0,
            max_focal: 0.0,
            max_ap_min_focal: 0.0,
            max_ap_max_focal: 0.0,
        };
        let ret = unsafe { lap_libraw_get_meta(self.raw, &mut out) };
        if ret != 0 {
            return Err(libraw_error(ret, "Failed to extract RAW metadata"));
        }

        Ok(RawMeta {
            make: c_char_array_to_string(&out.make),
            model: c_char_array_to_string(&out.model),
            software: c_char_array_to_string(&out.software),
            artist: c_char_array_to_string(&out.artist),
            description: c_char_array_to_string(&out.desc),
            timestamp: (out.timestamp > 0).then_some(out.timestamp),
            iso_speed: (out.iso_speed > 0.0).then(|| out.iso_speed.to_string()),
            shutter: (out.shutter > 0.0).then(|| format_shutter_speed(out.shutter)),
            aperture: (out.aperture > 0.0).then(|| format!("f/{}", out.aperture)),
            focal_len: (out.focal_len > 0.0).then(|| format!("{} mm", out.focal_len)),
            flash_used: (out.flash_used != 0.0).then(|| {
                if out.flash_used > 0.0 {
                    "Fired".to_string()
                } else {
                    "Not fired".to_string()
                }
            }),
            lens_make: c_char_array_to_string(&out.lens_make),
            lens_model: c_char_array_to_string(&out.lens_model),
        })
    }

    fn thumbnail_count(&self) -> i32 {
        unsafe { lap_libraw_get_thumbnail_count(self.raw) }
    }

    fn thumbnail_descriptors(&self) -> Vec<RawThumbDescriptor> {
        let count = self.thumbnail_count();
        let mut list = Vec::with_capacity(count.max(0) as usize);
        for index in 0..count {
            let mut info = LapLibRawThumbInfo {
                is_jpeg: 0,
                width: 0,
                height: 0,
                len: 0,
                flip: 0,
            };
            if unsafe { lap_libraw_get_thumbnail_info(self.raw, index, &mut info) } == 0 {
                list.push(RawThumbDescriptor {
                    index,
                    is_jpeg: info.is_jpeg != 0,
                    width: info.width as u32,
                    height: info.height as u32,
                    len: info.len,
                });
            }
        }
        list
    }

    fn extract_thumbnail(&mut self, index: Option<i32>) -> Result<RawImageBlob, String> {
        let mut out = LapLibRawImage {
            data: std::ptr::null_mut(),
            owner: std::ptr::null_mut(),
            len: 0,
            format: 0,
            width: 0,
            height: 0,
            colors: 0,
            bits: 0,
            flip: 0,
        };

        let ret = unsafe { lap_libraw_extract_thumbnail(self.raw, index.unwrap_or(-1), &mut out) };
        if ret != 0 {
            unsafe { lap_libraw_free_image(&mut out) };
            return Err(libraw_error(ret, "Failed to extract embedded RAW preview"));
        }

        let data = if out.data.is_null() || out.len == 0 {
            unsafe { lap_libraw_free_image(&mut out) };
            Vec::new()
        } else {
            let data = unsafe { std::slice::from_raw_parts(out.data, out.len as usize).to_vec() };
            unsafe { lap_libraw_free_image(&mut out) };
            data
        };

        Ok(RawImageBlob {
            format: out.format,
            width: out.width as u32,
            height: out.height as u32,
            colors: out.colors,
            bits: out.bits,
            flip: out.flip,
            data,
        })
    }

    #[cfg(test)]
    fn extract_thumbnails(&mut self) -> Vec<RawImageBlob> {
        let count = self.thumbnail_count();
        let mut thumbs = Vec::new();

        if count > 0 {
            for index in 0..count {
                if let Ok(thumb) = self.extract_thumbnail(Some(index)) {
                    thumbs.push(thumb);
                }
            }
        }

        if thumbs.is_empty() {
            if let Ok(thumb) = self.extract_thumbnail(None) {
                thumbs.push(thumb);
            }
        }

        thumbs
    }

    fn render_preview(&mut self, options: RawDisplayOptions, half_size: bool) -> Result<RawImageBlob, String> {
        let mut out = LapLibRawImage {
            data: std::ptr::null_mut(),
            owner: std::ptr::null_mut(),
            len: 0,
            format: 0,
            width: 0,
            height: 0,
            colors: 0,
            bits: 0,
            flip: 0,
        };

        let ret = unsafe { lap_libraw_render_preview(self.raw, half_size as c_int, 0, options.auto_bright as c_int, &mut out) };
        if ret != 0 {
            unsafe { lap_libraw_free_image(&mut out) };
            return Err(libraw_error(ret, "Failed to process RAW preview"));
        }

        let data = if out.data.is_null() || out.len == 0 {
            unsafe { lap_libraw_free_image(&mut out) };
            Vec::new()
        } else {
            let data = unsafe { std::slice::from_raw_parts(out.data, out.len as usize).to_vec() };
            unsafe { lap_libraw_free_image(&mut out) };
            data
        };

        Ok(RawImageBlob {
            format: out.format,
            width: out.width as u32,
            height: out.height as u32,
            colors: out.colors,
            bits: out.bits,
            flip: out.flip,
            data,
        })
    }
}

/// Metadata extracted from a RAW file via LibRaw.
#[derive(Clone)]
pub struct RawMeta {
    pub make: Option<String>,
    pub model: Option<String>,
    pub software: Option<String>,
    pub artist: Option<String>,
    pub description: Option<String>,
    pub timestamp: Option<i64>,
    pub iso_speed: Option<String>,
    pub shutter: Option<String>,
    pub aperture: Option<String>,
    pub focal_len: Option<String>,
    pub flash_used: Option<String>,
    pub lens_make: Option<String>,
    pub lens_model: Option<String>,
}

fn c_char_array_to_string(bytes: &[c_char]) -> Option<String> {
    let ptr = bytes.as_ptr();
    if ptr.is_null() || bytes.first().copied().unwrap_or_default() == 0 {
        return None;
    }

    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .ok()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn format_shutter_speed(shutter: f32) -> String {
    if shutter >= 1.0 {
        format!("{} s", shutter)
    } else {
        format!("1/{} s", 1.0 / shutter)
    }
}

fn render_processed_preview(file_path: &str, max_edge: u32, options: RawDisplayOptions, half_size: bool) -> Result<Vec<u8>, String> {
    let mut raw = RawHandle::open(file_path)?;
    let rendered = raw.render_preview(options, half_size)?;
    let image = decode_processed_image(rendered)?;
    if max_edge > 0 && image.width().max(image.height()) > max_edge {
        if let DynamicImage::ImageRgb8(rgb) = image {
            let (src_w, src_h) = rgb.dimensions();
            let scale = (max_edge as f64) / (src_w.max(src_h) as f64);
            let dst_w = ((src_w as f64) * scale).round().max(1.0) as u32;
            let dst_h = ((src_h as f64) * scale).round().max(1.0) as u32;
            if let Ok(src_img) = fir::images::Image::from_vec_u8(
                src_w,
                src_h,
                rgb.into_raw(),
                fir::PixelType::U8x3,
            ) {
                let mut dst_img = fir::images::Image::new(dst_w, dst_h, fir::PixelType::U8x3);
                let filter = if half_size {
                    fir::FilterType::Bilinear
                } else {
                    fir::FilterType::Lanczos3
                };
                let opts = fir::ResizeOptions::new()
                    .resize_alg(fir::ResizeAlg::Convolution(filter));
                if fir::Resizer::new().resize(&src_img, &mut dst_img, &opts).is_ok() {
                    if let Some(resized) =
                        image::RgbImage::from_raw(dst_w, dst_h, dst_img.into_vec())
                    {
                        return crate::t_jpeg::encode_rgb8(&resized, 85)
                            .map_err(|e| format!("Failed to encode image as JPEG: {}", e));
                    }
                }
            }
            return Err("Failed to resize processed RAW preview".to_string());
        }
        let filter = if half_size {
            image::imageops::FilterType::Triangle
        } else {
            image::imageops::FilterType::Lanczos3
        };
        return encode_as_jpeg(image.resize(max_edge, max_edge, filter));
    }
    encode_as_jpeg(image)
}

pub fn get_raw_dimensions(file_path: &str) -> Result<(u32, u32), String> {
    RawHandle::open(file_path)?.dimensions()
}

pub fn get_raw_dimensions_with_flip(file_path: &str) -> Result<(u32, u32, i32), String> {
    RawHandle::open(file_path)?.dimensions_with_flip()
}

/// Small owned metadata snapshot; never retains a LibRaw decoder or pixel buffer.
#[derive(Clone)]
pub struct RawInfo {
    pub dimensions: Option<(u32, u32)>,
    pub meta: RawMeta,
}

pub fn get_raw_info(file_path: &str) -> Result<RawInfo, String> {
    let raw = RawHandle::open(file_path)?;
    Ok(RawInfo { dimensions: raw.dimensions().ok(), meta: raw.meta()? })
}

pub fn get_raw_meta(file_path: &str) -> Result<RawMeta, String> {
    RawHandle::open(file_path)?.meta()
}

/// Read the EXIF Orientation tag from in-memory JPEG bytes.
fn jpeg_exif_orientation(data: &[u8]) -> Option<i32> {
    let mut cursor = Cursor::new(data);
    let exif = exif::Reader::new().read_from_container(&mut cursor).ok()?;
    exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|field| field.value.get_uint(0))
        .map(|v| v as i32)
        .filter(|orientation| (1..=8).contains(orientation))
}

/// Convert LibRaw's RAW-pixel orientation into an EXIF orientation value.
/// RAW and embedded thumbnails have separate flip values; prefer the latter
/// for embedded pixels when no JPEG EXIF orientation is available.
fn raw_flip_to_exif_orientation(flip: i32) -> Option<i32> {
    match flip {
        0 | 360 => Some(1),
        3 | 180 => Some(3),
        5 | 270 => Some(8), // 90° counter-clockwise
        6 | 90 => Some(6),  // 90° clockwise
        _ => None,
    }
}

// Embedded pixels may already be oriented independently of the RAW data.
fn embedded_jpeg_orientation(
    jpeg_orientation: Option<i32>, thumbnail_flip: i32,
    jpeg_size: (u32, u32), raw_size: (u32, u32, i32),
) -> i32 {
    if let Some(orientation) = jpeg_orientation { return orientation; }
    let raw_orientation = raw_flip_to_exif_orientation(raw_size.2).unwrap_or(1);
    let orientation = raw_flip_to_exif_orientation(thumbnail_flip).unwrap_or(raw_orientation);
    // TIFF thumbnail flips can be default zero or stale after the JPEG was
    // rotated. Resolve quarter-turn conflicts against LibRaw's oriented size,
    // allowing small crop/border differences without decoding RAW pixels.
    if matches!(raw_orientation, 6 | 8) && jpeg_size.0 > 0 && jpeg_size.1 > 0
        && raw_size.0 > 0 && raw_size.1 > 0 {
        let target_ratio = raw_size.0 as f64 / raw_size.1 as f64;
        let matches_size = |orientation| {
            let ratio = if matches!(orientation, 5..=8) {
                jpeg_size.1 as f64 / jpeg_size.0 as f64
            } else { jpeg_size.0 as f64 / jpeg_size.1 as f64 };
            (ratio / target_ratio - 1.0).abs() <= 0.10
        };
        if !matches_size(orientation) {
            if matches_size(raw_orientation) { return raw_orientation; }
            if matches_size(1) { return 1; }
        }
    }
    orientation
}

pub(crate) fn embedded_preview_is_large_enough(width: u32, height: u32, raw_width: u32, raw_height: u32) -> bool {
    width.max(height) >= raw_width.max(raw_height).min(1024)
        && width.min(height) >= raw_width.min(raw_height).min(512)
}

pub(crate) fn get_embedded_raw_preview_image(file_path: &str) -> Result<Option<Vec<u8>>, String> {
    let mut raw = RawHandle::open(file_path)?;
    let (raw_width, raw_height, raw_flip) = raw.dimensions_with_flip()?;

    // Rank embedded JPEGs using header descriptors first so smaller secondary
    // thumbnails (160x120 / 570x375) are not unpacked when a larger preview exists.
    // Canon CR3 full-size embedded JPEGs often report 0x0 in LibRaw's thumb_list;
    // unpack only 0x0 entries up front to resolve their actual JPEG header dimensions.
    let descriptors = raw.thumbnail_descriptors();
    let mut unpacked_zero_dim: std::collections::HashMap<i32, RawImageBlob> =
        std::collections::HashMap::new();
    let mut jpeg_candidates: Vec<(i32, u32, u32, u64)> = Vec::new();

    for desc in descriptors.into_iter().filter(|d| d.is_jpeg && d.len > 0) {
        if desc.width == 0 || desc.height == 0 {
            if let Ok(mut blob) = raw.extract_thumbnail(Some(desc.index)) {
                if blob.format == LIBRAW_THUMBNAIL_JPEG && !blob.data.is_empty() {
                    if let Ok(dim) = imagesize::blob_size(&blob.data) {
                        blob.width = dim.width as u32;
                        blob.height = dim.height as u32;
                    }
                    let (w, h, len) = (blob.width, blob.height, blob.data.len() as u64);
                    unpacked_zero_dim.insert(desc.index, blob);
                    jpeg_candidates.push((desc.index, w, h, len));
                }
            }
        } else {
            jpeg_candidates.push((desc.index, desc.width, desc.height, desc.len as u64));
        }
    }

    jpeg_candidates.sort_by_key(|&(_, w, h, len)| {
        std::cmp::Reverse((w as u64 * h as u64, len))
    });

    let try_blob = |thumb: RawImageBlob| -> Result<Option<Vec<u8>>, String> {
        if thumb.format != LIBRAW_THUMBNAIL_JPEG || thumb.data.is_empty() {
            return Ok(None);
        }
        let jpeg_orient = jpeg_exif_orientation(&thumb.data);
        if let Ok(dim) = imagesize::blob_size(&thumb.data) {
            let (w, h) = (dim.width as u32, dim.height as u32);
            if !embedded_preview_is_large_enough(w, h, raw_width, raw_height) {
                return Ok(None);
            }
            let orient = embedded_jpeg_orientation(
                jpeg_orient,
                thumb.flip,
                (w, h),
                (raw_width, raw_height, raw_flip),
            );
            if orient == 1 && matches!(jpeg_orient, None | Some(1)) {
                return Ok(Some(thumb.data));
            }
            if let Ok(transformed) = crate::t_jpeg::transform_lossless(&thumb.data, orient) {
                return Ok(Some(transformed));
            }
        }
        if let Ok(image) = image::load_from_memory(&thumb.data) {
            let orient = embedded_jpeg_orientation(
                jpeg_orient,
                thumb.flip,
                (image.width(), image.height()),
                (raw_width, raw_height, raw_flip),
            );
            if !embedded_preview_is_large_enough(image.width(), image.height(), raw_width, raw_height) {
                return Ok(None);
            }
            let image = orient_image(image, orient);
            return crate::t_jpeg::encode_rgb8(&image.to_rgb8(), 95)
                .map_err(|e| format!("Failed to encode image as JPEG: {}", e))
                .map(Some);
        }
        Ok(None)
    };

    if !jpeg_candidates.is_empty() {
        for (idx, w, h, _) in jpeg_candidates {
            if w > 0 && h > 0 && !embedded_preview_is_large_enough(w, h, raw_width, raw_height) {
                continue;
            }
            let blob = match unpacked_zero_dim.remove(&idx) {
                Some(blob) => blob,
                None => match raw.extract_thumbnail(Some(idx)) {
                    Ok(blob) => blob,
                    Err(_) => continue,
                },
            };
            if let Some(bytes) = try_blob(blob)? {
                return Ok(Some(bytes));
            }
        }
        return Ok(None);
    }

    // Legacy fallback when thumbs_list had no explicit JPEG entries.
    if let Ok(blob) = raw.extract_thumbnail(None) {
        return try_blob(blob);
    }
    Ok(None)
}

pub fn get_raw_preview_image(
    file_path: &str,
    options: RawDisplayOptions,
) -> Result<Option<Vec<u8>>, String> {
    get_raw_preview_with_source(file_path, options).map(|(data, _, _)| Some(data))
}

pub fn get_raw_preview_with_source(
    file_path: &str,
    options: RawDisplayOptions,
) -> Result<(Vec<u8>, &'static str, bool), String> {
    resolve_raw_preview(file_path, options, 4096, false)
}

pub fn get_raw_preview_with_size(file_path: &str, options: RawDisplayOptions, full_size: bool) -> Result<(Vec<u8>, &'static str, bool), String> {
    resolve_raw_preview(file_path, options, if full_size { 0 } else { 4096 }, !full_size)
}

fn resolve_raw_preview(file_path: &str, options: RawDisplayOptions, max_edge: u32, half_size: bool) -> Result<(Vec<u8>, &'static str, bool), String> {
    if options.embedded() {
        if let Ok(Some(preview)) = get_embedded_raw_preview_image(file_path) {
            return Ok((preview, "embedded", false));
        }
    }
    let preview = render_processed_preview(file_path, max_edge, options, half_size)?;
    Ok((preview, if options.auto_bright { "brightened" } else { "rendered" }, options.embedded()))
}

fn processed_raw_thumbnail_from_handle(
    raw: &mut RawHandle,
    file_path: &str,
    thumbnail_size: u32,
    options: RawDisplayOptions,
) -> Result<Option<Vec<u8>>, String> {
    let mut out = LapLibRawImage {
        data: std::ptr::null_mut(),
        owner: std::ptr::null_mut(),
        len: 0,
        format: 0,
        width: 0,
        height: 0,
        colors: 0,
        bits: 0,
        flip: 0,
    };

    let ret = unsafe {
        lap_libraw_render_preview(raw.raw, 1, 1, options.auto_bright as c_int, &mut out)
    };
    if ret == 0 && !out.data.is_null() && out.len > 0 {
        let data = unsafe { std::slice::from_raw_parts(out.data, out.len as usize).to_vec() };
        unsafe { lap_libraw_free_image(&mut out) };

        let blob = RawImageBlob {
            format: out.format,
            width: out.width as u32,
            height: out.height as u32,
            colors: out.colors,
            bits: out.bits,
            flip: out.flip,
            data,
        };

        if let Ok(image) = decode_processed_image(blob) {
            return crate::t_image::resize_dynamic_image_to_jpeg(image, 1, thumbnail_size).map(Some);
        } else {
            eprintln!("LibRaw decode_processed_image failed for {}", file_path);
        }
    } else {
        unsafe { lap_libraw_free_image(&mut out) };
        eprintln!("LibRaw dcraw_process failed for {} (likely HE/HE* NEF)", file_path);
    }

    Ok(None)
}

fn decode_embedded_jpeg_blob_to_thumbnail(
    thumb: &RawImageBlob,
    raw_size: (u32, u32, i32),
    thumbnail_size: u32,
) -> Option<Vec<u8>> {
    if thumb.format != LIBRAW_THUMBNAIL_JPEG || thumb.data.is_empty() {
        return None;
    }
    let jpeg_orient = jpeg_exif_orientation(&thumb.data);
    let orig_dims = imagesize::blob_size(&thumb.data)
        .ok()
        .map(|d| (d.width as u32, d.height as u32));

    // Fast path: libjpeg-turbo in-memory decode with 1/2, 1/4, or 1/8 DCT scaling + SIMD resize.
    if let Ok((pixels, w, h)) =
        crate::t_jpeg::decode_memory_rgb8_scaled(&thumb.data, thumbnail_size, thumbnail_size)
    {
        if let Some(rgb) = image::RgbImage::from_raw(w, h, pixels) {
            let orient = embedded_jpeg_orientation(
                jpeg_orient,
                thumb.flip,
                orig_dims.unwrap_or((w, h)),
                raw_size,
            );
            if let Ok(encoded) = crate::t_image::resize_dynamic_image_to_jpeg(
                DynamicImage::ImageRgb8(rgb),
                orient,
                thumbnail_size,
            ) {
                return Some(encoded);
            }
        }
    }

    // Fallback for unusual JPEG color spaces (e.g. CMYK).
    let image = image::load_from_memory(&thumb.data).ok()?;
    let orient = embedded_jpeg_orientation(
        jpeg_orient,
        thumb.flip,
        orig_dims.unwrap_or((image.width(), image.height())),
        raw_size,
    );
    crate::t_image::resize_dynamic_image_to_jpeg(image, orient, thumbnail_size).ok()
}

fn embedded_jpeg_thumbnail_from_handle(
    raw: &mut RawHandle,
    thumbnail_size: u32,
) -> Result<Option<Vec<u8>>, String> {
    let raw_size = raw.dimensions_with_flip().unwrap_or((0, 0, -1));
    let descriptors = raw.thumbnail_descriptors();
    let mut unpacked_zero_dim: std::collections::HashMap<i32, RawImageBlob> =
        std::collections::HashMap::new();
    let mut candidates: Vec<(i32, u32, u64)> = Vec::new();

    for desc in descriptors.into_iter().filter(|d| d.is_jpeg && d.len > 0) {
        if desc.width == 0 || desc.height == 0 {
            if let Ok(mut blob) = raw.extract_thumbnail(Some(desc.index)) {
                if blob.format == LIBRAW_THUMBNAIL_JPEG && !blob.data.is_empty() {
                    if let Ok(dim) = imagesize::blob_size(&blob.data) {
                        blob.width = dim.width as u32;
                        blob.height = dim.height as u32;
                    }
                    let max_edge = blob.width.max(blob.height);
                    let len = blob.data.len() as u64;
                    unpacked_zero_dim.insert(desc.index, blob);
                    candidates.push((desc.index, max_edge, len));
                }
            }
        } else {
            candidates.push((desc.index, desc.width.max(desc.height), desc.len as u64));
        }
    }

    // Prefer the SMALLEST embedded JPEG whose long edge >= `thumbnail_size`
    // (e.g. Nikon NEF's 570x375 / 1620x1080 preview instead of its 45MP preview),
    // falling back to smaller embedded JPEGs ordered largest-first.
    let mut sufficient: Vec<_> = candidates
        .iter()
        .copied()
        .filter(|&(_, max_edge, _)| max_edge >= thumbnail_size)
        .collect();
    sufficient.sort_by_key(|&(_, max_edge, len)| (max_edge, len));

    let mut smaller: Vec<_> = candidates
        .iter()
        .copied()
        .filter(|&(_, max_edge, _)| max_edge < thumbnail_size)
        .collect();
    smaller.sort_by_key(|&(_, max_edge, len)| std::cmp::Reverse((max_edge, len)));

    if !sufficient.is_empty() || !smaller.is_empty() {
        for (idx, _, _) in sufficient.into_iter().chain(smaller) {
            let blob = match unpacked_zero_dim.remove(&idx) {
                Some(blob) => blob,
                None => match raw.extract_thumbnail(Some(idx)) {
                    Ok(blob) => blob,
                    Err(_) => continue,
                },
            };
            if let Some(encoded) =
                decode_embedded_jpeg_blob_to_thumbnail(&blob, raw_size, thumbnail_size)
            {
                return Ok(Some(encoded));
            }
        }
        return Ok(None);
    }

    if let Ok(blob) = raw.extract_thumbnail(None) {
        return Ok(decode_embedded_jpeg_blob_to_thumbnail(
            &blob,
            raw_size,
            thumbnail_size,
        ));
    }

    Ok(None)
}

pub fn get_raw_thumbnail(
    file_path: &str,
    thumbnail_size: u32,
    prefer_embedded_jpeg: RawDisplayOptions,
) -> Result<Option<Vec<u8>>, String> {
    if prefer_embedded_jpeg.embedded() {
        let mut raw = RawHandle::open(file_path)?;
        if let Ok(Some(thumbnail)) = embedded_jpeg_thumbnail_from_handle(&mut raw, thumbnail_size) {
            return Ok(Some(thumbnail));
        }
    }

    {
        let mut raw = RawHandle::open(file_path)?;
        if let Ok(Some(thumbnail)) = processed_raw_thumbnail_from_handle(
            &mut raw,
            file_path,
            thumbnail_size,
            prefer_embedded_jpeg,
        ) {
            return Ok(Some(thumbnail));
        }
    }

    if !prefer_embedded_jpeg.embedded() {
        let mut raw = RawHandle::open(file_path)?;
        return embedded_jpeg_thumbnail_from_handle(&mut raw, thumbnail_size);
    }

    Ok(None)
}

pub fn is_tiff_path(file_path: &str) -> bool {
    matches!(
        file_extension(file_path).as_deref(),
        Some("tif") | Some("tiff")
    )
}

#[cfg(test)]
pub(crate) fn inspect_raw_fixture_orientation(path: &str) {
    let Ok(mut raw) = RawHandle::open(path) else { return; };
    eprintln!("RAW dimensions {:?}", raw.dimensions_with_flip());
    for thumb in raw.extract_thumbnails() {
        let pixels = image::load_from_memory(&thumb.data).ok().map(|img| (img.width(), img.height()));
        eprintln!("  embedded format={} metadata={}x{} flip={} jpeg_exif={:?} pixels={pixels:?}",
            thumb.format, thumb.width, thumb.height, thumb.flip, jpeg_exif_orientation(&thumb.data));
    }
}

#[cfg(test)]
mod raw_display_render_tests {
    use super::*;
    use crate::t_raw_display::RawPreviewMode;

    #[test]
    fn embedded_thumbnail_orientation_resolves_default_and_stale_flips() {
        assert_eq!(embedded_jpeg_orientation(None, 0, (480, 640), (1924, 2576, 5)), 1); // E5700
        assert_eq!(embedded_jpeg_orientation(None, 0, (3008, 2000), (2014, 3039, 5)), 8); // D70
        assert_eq!(embedded_jpeg_orientation(None, 0, (4928, 3264), (3284, 4950, 6)), 6); // K5IIS
        assert_eq!(embedded_jpeg_orientation(None, 6, (332, 244), (5344, 4008, 6)), 1); // Leaf
        assert_eq!(embedded_jpeg_orientation(Some(6), 0, (480, 640), (1924, 2576, 5)), 6); // JPEG wins
        assert_eq!(embedded_jpeg_orientation(None, -1, (300, 200), (200, 300, 5)), 8);
        assert_eq!(embedded_jpeg_orientation(None, 3, (300, 200), (300, 200, 3)), 3);
        assert_eq!(embedded_jpeg_orientation(None, 0, (300, 200), (0, 0, -1)), 1);
        assert_eq!(embedded_jpeg_orientation(None, 0, (100, 100), (200, 300, 5)), 1); // ambiguous
    }

    // Small uncompressed CFA DNG, generated in memory so the test does not
    // depend on downloaded camera samples or user photos.
    fn dark_dng() -> Vec<u8> {
        let short = |v: u16| v.to_le_bytes().to_vec();
        let long = |v: u32| v.to_le_bytes().to_vec();
        let rational = |v: i32| [v.to_le_bytes(), 1i32.to_le_bytes()].concat();
        let mut tags: Vec<(u16, u16, u32, Vec<u8>)> = vec![
            (256, 4, 1, long(128)), (257, 4, 1, long(128)),
            (258, 3, 1, short(16)), (259, 3, 1, short(1)),
            (262, 3, 1, short(32803)), (271, 2, 4, b"Lap\0".to_vec()),
            (272, 2, 5, b"Test\0".to_vec()), (273, 4, 1, long(0)),
            (274, 3, 1, short(1)), (277, 3, 1, short(1)),
            (278, 4, 1, long(128)), (279, 4, 1, long(128 * 128 * 2)),
            (284, 3, 1, short(1)), (33421, 3, 2, [short(2), short(2)].concat()),
            (33422, 1, 4, vec![0, 1, 1, 2]),
            (50706, 1, 4, vec![1, 4, 0, 0]), (50707, 1, 4, vec![1, 1, 0, 0]),
            (50708, 2, 9, b"Lap Test\0".to_vec()),
            (50714, 5, 1, rational(0)), (50717, 4, 1, long(4095)),
            (50721, 10, 9, [1,0,0,0,1,0,0,0,1].into_iter().flat_map(rational).collect()),
            (50728, 5, 3, [1,1,1].into_iter().flat_map(rational).collect()),
            (50778, 3, 1, short(21)),
        ];
        tags.sort_by_key(|tag| tag.0);
        let mut bytes = b"II\x2a\0\x08\0\0\0".to_vec();
        bytes.extend_from_slice(&(tags.len() as u16).to_le_bytes());
        let mut extras = Vec::new();
        let base = 8 + 2 + tags.len() * 12 + 4;
        let mut strip_offset_position = 0;
        for (tag, kind, count, data) in tags {
            bytes.extend_from_slice(&tag.to_le_bytes());
            bytes.extend_from_slice(&kind.to_le_bytes());
            bytes.extend_from_slice(&count.to_le_bytes());
            if tag == 273 { strip_offset_position = bytes.len(); }
            if data.len() <= 4 {
                bytes.extend_from_slice(&data);
                bytes.resize(bytes.len() + 4 - data.len(), 0);
            } else {
                bytes.extend_from_slice(&((base + extras.len()) as u32).to_le_bytes());
                extras.extend_from_slice(&data);
                if extras.len() % 2 != 0 { extras.push(0); }
            }
        }
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&extras);
        let offset = (bytes.len() as u32).to_le_bytes();
        bytes[strip_offset_position..strip_offset_position + 4].copy_from_slice(&offset);
        for i in 0..128 * 128 { bytes.extend_from_slice(&(32 + (i % 96) as u16).to_le_bytes()); }
        bytes
    }

    #[test]
    fn raw_display_brightness_and_missing_embedded_preview() {
        let path = std::env::temp_dir().join(format!("lap-raw-display-{}.dng", std::process::id()));
        std::fs::write(&path, dark_dng()).unwrap();
        let path_str = path.to_str().unwrap();
        let options = |mode| RawDisplayOptions { mode, prefer_pair: false, auto_bright: false };
        let render = |mode| get_raw_preview_image(path_str, options(mode)).unwrap().unwrap();
        let normal = render(RawPreviewMode::Rendered);
        let fit = get_raw_preview_with_size(path_str, options(RawPreviewMode::Rendered), false).unwrap().0;
        let full = get_raw_preview_with_size(path_str, options(RawPreviewMode::Rendered), true).unwrap().0;
        assert_eq!(image::load_from_memory(&fit).unwrap().width(), 64);
        assert_eq!(image::load_from_memory(&full).unwrap().width(), 128);
        let bright_options = RawDisplayOptions { auto_bright: true, ..options(RawPreviewMode::Rendered) };
        let bright = get_raw_preview_image(path_str, bright_options).unwrap().unwrap();
        let (fallback_bright, source, unavailable) = get_raw_preview_with_source(path_str, RawDisplayOptions { mode: RawPreviewMode::Embedded, ..bright_options }).unwrap();
        assert_eq!(fallback_bright, bright);
        assert_eq!(source, "brightened");
        assert!(unavailable);
        let embedded_fallback = render(RawPreviewMode::Embedded);
        let mean = |data: &[u8]| {
            let rgb = image::load_from_memory(data).unwrap().to_rgb8();
            rgb.as_raw().iter().map(|v| *v as f64).sum::<f64>() / rgb.as_raw().len() as f64
        };
        assert!(mean(&bright) > mean(&normal) + 20.0);
        assert_eq!(normal, embedded_fallback);
        for mode in [RawPreviewMode::Rendered, RawPreviewMode::Embedded] {
            assert!(get_raw_thumbnail(path_str, 64, options(mode)).unwrap().is_some());
        }
        std::fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
mod embedded_preview_size_tests {
    use super::embedded_preview_is_large_enough as usable;
    #[test]
    fn rejects_tiny_previews_but_accepts_reduced_and_rotated_images() {
        assert!(!usable(160, 120, 6000, 4000));
        assert!(usable(1536, 1024, 6000, 4000));
        assert!(usable(1024, 1536, 6000, 4000));
        assert!(usable(640, 480, 640, 480));
    }

    #[test]
    fn lossless_jpeg_transform_rotates_dimensions_without_reencode() {
        // 32x16 RGB JPEG (MCU-aligned)
        let img = image::RgbImage::from_fn(32, 16, |x, y| {
            image::Rgb([(x * 8) as u8, (y * 16) as u8, 128])
        });
        let jpeg = crate::t_jpeg::encode_rgb8(&img, 95).unwrap();
        let rot90 = crate::t_jpeg::transform_lossless(&jpeg, 6).unwrap();
        let dim = imagesize::blob_size(&rot90).unwrap();
        assert_eq!((dim.width, dim.height), (16, 32));
        let rot180 = crate::t_jpeg::transform_lossless(&jpeg, 3).unwrap();
        let dim180 = imagesize::blob_size(&rot180).unwrap();
        assert_eq!((dim180.width, dim180.height), (32, 16));

        if let Ok(dir) = std::env::var("LAP_TEST_CR3_DIR") {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("cr3")) {
                    let pstr = path.to_str().unwrap();
                    let start = std::time::Instant::now();
                    let preview = super::get_embedded_raw_preview_image(pstr).unwrap();
                    let elapsed = start.elapsed();
                    let mut raw = super::RawHandle::open(pstr).unwrap();
                    let (rw, rh, rflip) = raw.dimensions_with_flip().unwrap();
                    let thumbs = raw.extract_thumbnails();
                    let thumb_summary: Vec<String> = thumbs
                        .iter()
                        .map(|t| format!("{}x{}(fmt={},{:.0}KB)", t.width, t.height, t.format, t.data.len() as f64 / 1024.0))
                        .collect();
                    match preview {
                        Some(bytes) => {
                            let pdim = imagesize::blob_size(&bytes).unwrap();
                            let largest = thumbs.iter().max_by_key(|t| t.width as u64 * t.height as u64);
                            let exact_passthrough = largest.is_some_and(|l| bytes == l.data);
                            println!(
                                "[CR3] {} | raw={}x{} flip={} | thumbs={:?} | preview={}x{} ({:.2} MB) | passthrough={} | time={:.1}ms",
                                path.file_name().unwrap().to_string_lossy(),
                                rw, rh, rflip,
                                thumb_summary,
                                pdim.width, pdim.height,
                                bytes.len() as f64 / (1024.0 * 1024.0),
                                exact_passthrough,
                                elapsed.as_secs_f64() * 1000.0
                            );
                        }
                        None => {
                            println!(
                                "[CR3] {} | raw={}x{} flip={} | thumbs={:?} | preview=NONE | time={:.1}ms",
                                path.file_name().unwrap().to_string_lossy(),
                                rw, rh, rflip,
                                thumb_summary,
                                elapsed.as_secs_f64() * 1000.0
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn env_raw_scan_and_thumb_benchmark() {
        let Ok(dirs) = std::env::var("LAP_TEST_RAW_BENCH_DIRS") else { return; };
        let opts = crate::t_raw_display::RawDisplayOptions::default(); // Embedded mode
        for dir in dirs.split(';').filter(|s| !s.trim().is_empty()) {
            let mut nefs: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("nef"))
                })
                .take(12)
                .collect();
            nefs.sort();
            if nefs.is_empty() {
                continue;
            }
            // Inspect first file's embedded thumbnails & camera model
            {
                let first = nefs[0].to_str().unwrap();
                let t0 = std::time::Instant::now();
                let mut raw = super::RawHandle::open(first).unwrap();
                let open_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let meta = raw.meta().unwrap();
                let dims = raw.dimensions_with_flip().unwrap();
                let thumbs = raw.extract_thumbnails();
                let summary: Vec<String> = thumbs
                    .iter()
                    .map(|t| {
                        let actual = imagesize::blob_size(&t.data)
                            .map(|d| format!("{}x{}", d.width, d.height))
                            .unwrap_or_else(|_| "?".into());
                        format!(
                            "fmt={} meta={}x{} actual={} ({:.0}KB)",
                            t.format,
                            t.width,
                            t.height,
                            actual,
                            t.data.len() as f64 / 1024.0
                        )
                    })
                    .collect();
                println!(
                    "\n=== DIR: {dir} ({} files sampled) ===\n  Sample: {} ({:.2} MB) | {:?} {:?} | raw={dims:?} | open={open_ms:.1}ms\n  Thumbs: {summary:?}",
                    nefs.len(),
                    nefs[0].file_name().unwrap().to_string_lossy(),
                    std::fs::metadata(&nefs[0]).unwrap().len() as f64 / (1024.0 * 1024.0),
                    meta.make,
                    meta.model,
                );
            }

            // 1. Measure Phase 1 metadata extraction (`extract_new_file_for_scan`, parallel worker pool)
            let p1_workers = std::thread::available_parallelism()
                .map(|n| (n.get() / 2).clamp(2, 8))
                .unwrap_or(2)
                .min(nefs.len());
            let p1_next = std::sync::atomic::AtomicUsize::new(0);
            let t_meta = std::time::Instant::now();
            std::thread::scope(|s| {
                for _ in 0..p1_workers {
                    s.spawn(|| loop {
                        let i = p1_next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= nefs.len() {
                            break;
                        }
                        let _ = crate::t_sqlite::AFile::extract_new_file_for_scan(
                            1,
                            nefs[i].to_str().unwrap(),
                            3,
                            1000,
                        )
                        .unwrap();
                    });
                }
            });
            let meta_elapsed = t_meta.elapsed();

            // 2. Measure serial 1-at-a-time thumbnail generation (`get_raw_thumbnail`, 512px, Embedded)
            let t_serial = std::time::Instant::now();
            for p in &nefs {
                let bytes = super::get_raw_thumbnail(p.to_str().unwrap(), 512, opts)
                    .unwrap()
                    .expect("thumb");
                assert!(!bytes.is_empty());
            }
            let serial_elapsed = t_serial.elapsed();

            println!(
                "  Phase 1 metadata (parallel {p1_workers}-thread, {} files): {:?} ({:.1} ms/file wall-clock)\n  Phase 2 thumb 512px (serial 1-thread, {} files): {:?} ({:.1} ms/file)",
                nefs.len(),
                meta_elapsed,
                meta_elapsed.as_secs_f64() * 1000.0 / nefs.len() as f64,
                nefs.len(),
                serial_elapsed,
                serial_elapsed.as_secs_f64() * 1000.0 / nefs.len() as f64,
            );

            // 3. Measure parallel thumbnail generation matching new `normal_thumb` budget
            let workers = std::thread::available_parallelism()
                .map(|n| ((n.get() * 3) / 4).clamp(4, 12))
                .unwrap_or(4)
                .min(nefs.len());
            let next = std::sync::atomic::AtomicUsize::new(0);
            let t_par = std::time::Instant::now();
            std::thread::scope(|s| {
                for _ in 0..workers {
                    s.spawn(|| loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= nefs.len() {
                            break;
                        }
                        let bytes = super::get_raw_thumbnail(nefs[i].to_str().unwrap(), 512, opts)
                            .unwrap()
                            .expect("thumb");
                        assert!(!bytes.is_empty());
                    });
                }
            });
            let par_elapsed = t_par.elapsed();
            println!(
                "  Phase 2 thumb 512px [Embedded] (parallel {workers}-thread, {} files): {:?} ({:.1} ms/file wall-clock, {:.1} NEFs/sec)",
                nefs.len(),
                par_elapsed,
                par_elapsed.as_secs_f64() * 1000.0 / nefs.len() as f64,
                nefs.len() as f64 / par_elapsed.as_secs_f64().max(1e-9),
            );

            // 4. Measure RAW Decode (`RawPreviewMode::Rendered`) 512px thumbnails & Loupe previews
            let rendered_opts = crate::t_raw_display::RawDisplayOptions {
                mode: crate::t_raw_display::RawPreviewMode::Rendered,
                prefer_pair: false,
                auto_bright: false,
            };
            let serial_sample = &nefs[..nefs.len().min(4)];
            let t_r_serial = std::time::Instant::now();
            for p in serial_sample {
                let bytes = super::get_raw_thumbnail(p.to_str().unwrap(), 512, rendered_opts)
                    .unwrap()
                    .expect("rendered thumb");
                assert!(!bytes.is_empty());
            }
            let r_serial_elapsed = t_r_serial.elapsed();

            let heavy_workers = std::thread::available_parallelism()
                .map(|n| (n.get() / 2).clamp(2, 8))
                .unwrap_or(2)
                .min(nefs.len());
            let r_next = std::sync::atomic::AtomicUsize::new(0);
            let t_r_par = std::time::Instant::now();
            std::thread::scope(|s| {
                for _ in 0..heavy_workers {
                    s.spawn(|| loop {
                        let i = r_next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= nefs.len() {
                            break;
                        }
                        let bytes = super::get_raw_thumbnail(
                            nefs[i].to_str().unwrap(),
                            512,
                            rendered_opts,
                        )
                        .unwrap()
                        .expect("rendered thumb");
                        assert!(!bytes.is_empty());
                    });
                }
            });
            let r_par_elapsed = t_r_par.elapsed();

            let t_fit = std::time::Instant::now();
            let (fit_bytes, _, _) =
                super::get_raw_preview_with_size(nefs[0].to_str().unwrap(), rendered_opts, false)
                    .unwrap();
            let fit_ms = t_fit.elapsed().as_secs_f64() * 1000.0;
            let fit_dim = imagesize::blob_size(&fit_bytes).unwrap();

            let t_full = std::time::Instant::now();
            let (full_bytes, _, _) =
                super::get_raw_preview_with_size(nefs[0].to_str().unwrap(), rendered_opts, true)
                    .unwrap();
            let full_ms = t_full.elapsed().as_secs_f64() * 1000.0;
            let full_dim = imagesize::blob_size(&full_bytes).unwrap();

            println!(
                "  Phase 2 thumb 512px [Rendered] (serial 1-thread, {} files): {:?} ({:.1} ms/file)\n  Phase 2 thumb 512px [Rendered] (parallel {heavy_workers}-thread, {} files): {:?} ({:.1} ms/file wall-clock, {:.1} NEFs/sec)\n  Loupe Fit Preview [Rendered half-size] ({}x{}): {:.1} ms | Loupe 100% Full [Rendered AHD] ({}x{}): {:.1} ms",
                serial_sample.len(),
                r_serial_elapsed,
                r_serial_elapsed.as_secs_f64() * 1000.0 / serial_sample.len() as f64,
                nefs.len(),
                r_par_elapsed,
                r_par_elapsed.as_secs_f64() * 1000.0 / nefs.len() as f64,
                nefs.len() as f64 / r_par_elapsed.as_secs_f64().max(1e-9),
                fit_dim.width,
                fit_dim.height,
                fit_ms,
                full_dim.width,
                full_dim.height,
                full_ms,
            );
        }
    }

    #[test]
    fn memory_dct_scaled_jpeg_decode_downscales_large_embedded_preview() {
        let img = image::RgbImage::from_fn(2048, 1365, |x, y| {
            image::Rgb([(x & 0xff) as u8, (y & 0xff) as u8, 160])
        });
        let jpeg = crate::t_jpeg::encode_rgb8(&img, 90).unwrap();
        let (pixels, w, h) = crate::t_jpeg::decode_memory_rgb8_scaled(&jpeg, 512, 512).unwrap();
        // 2048 >= 512 * 2 * 2 is false, 2048 >= 512 * 1 * 2 is true -> 1/2 DCT scale (1024x683).
        assert!(w <= 1024 && w >= 512, "unexpected DCT scaled width {w}");
        assert!(h <= 683 && h >= 340, "unexpected DCT scaled height {h}");
        assert_eq!(pixels.len(), (w * h * 3) as usize);
    }

    #[test]
    fn streamed_libraw_handles_large_offset_and_unicode_filenames() {
        // Build a synthetic >700 KiB uncompressed CFA DNG (crossing both the 256 KiB prefix
        // and 64 KiB sliding window boundaries) under a Unicode filename.
        let width: u32 = 600;
        let height: u32 = 600;
        let short = |v: u16| v.to_le_bytes().to_vec();
        let long = |v: u32| v.to_le_bytes().to_vec();
        let rational = |v: i32| [v.to_le_bytes(), 1i32.to_le_bytes()].concat();
        let mut tags: Vec<(u16, u16, u32, Vec<u8>)> = vec![
            (256, 4, 1, long(width)),
            (257, 4, 1, long(height)),
            (258, 3, 1, short(16)),
            (259, 3, 1, short(1)),
            (262, 3, 1, short(32803)),
            (271, 2, 4, b"Lap\0".to_vec()),
            (272, 2, 7, b"Stream\0".to_vec()),
            (273, 4, 1, long(0)),
            (274, 3, 1, short(1)),
            (277, 3, 1, short(1)),
            (278, 4, 1, long(height)),
            (279, 4, 1, long(width * height * 2)),
            (284, 3, 1, short(1)),
            (33421, 3, 2, [short(2), short(2)].concat()),
            (33422, 1, 4, vec![0, 1, 1, 2]),
            (50706, 1, 4, vec![1, 4, 0, 0]),
            (50707, 1, 4, vec![1, 1, 0, 0]),
            (50708, 2, 11, b"Lap Stream\0".to_vec()),
            (50714, 5, 1, rational(0)),
            (50717, 4, 1, long(4095)),
            (
                50721,
                10,
                9,
                [1, 0, 0, 0, 1, 0, 0, 0, 1]
                    .into_iter()
                    .flat_map(rational)
                    .collect(),
            ),
            (50728, 5, 3, [1, 1, 1].into_iter().flat_map(rational).collect()),
            (50778, 3, 1, short(21)),
        ];
        tags.sort_by_key(|tag| tag.0);
        let mut bytes = b"II\x2a\0\x08\0\0\0".to_vec();
        bytes.extend_from_slice(&(tags.len() as u16).to_le_bytes());
        let mut extras = Vec::new();
        let base = 8 + 2 + tags.len() * 12 + 4;
        let mut strip_offset_position = 0;
        for (tag, kind, count, data) in tags {
            bytes.extend_from_slice(&tag.to_le_bytes());
            bytes.extend_from_slice(&kind.to_le_bytes());
            bytes.extend_from_slice(&count.to_le_bytes());
            if tag == 273 {
                strip_offset_position = bytes.len();
            }
            if data.len() <= 4 {
                bytes.extend_from_slice(&data);
                bytes.resize(bytes.len() + 4 - data.len(), 0);
            } else {
                bytes.extend_from_slice(&((base + extras.len()) as u32).to_le_bytes());
                extras.extend_from_slice(&data);
                if extras.len() % 2 != 0 {
                    extras.push(0);
                }
            }
        }
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&extras);
        let offset = (bytes.len() as u32).to_le_bytes();
        bytes[strip_offset_position..strip_offset_position + 4].copy_from_slice(&offset);
        for i in 0..(width * height) {
            bytes.extend_from_slice(&(128 + (i % 512) as u16).to_le_bytes());
        }
        assert!(bytes.len() > 700 * 1024);

        let path = std::env::temp_dir().join(format!(
            "lap-stream-写真-{}.dng",
            uuid::Uuid::new_v4()
        ));
        std::fs::write(&path, bytes).unwrap();
        let path_str = path.to_str().unwrap();

        let info = super::get_raw_info(path_str).unwrap();
        assert_eq!(info.dimensions, Some((width, height)));
        assert_eq!(info.meta.model.as_deref(), Some("Stream"));

        let thumb = super::get_raw_thumbnail(
            path_str,
            256,
            crate::t_raw_display::RawDisplayOptions::default(),
        )
        .unwrap()
        .unwrap();
        let dim = imagesize::blob_size(&thumb).unwrap();
        assert!(dim.width <= 256 && dim.height <= 256);

        let _ = std::fs::remove_file(path);
    }
}
