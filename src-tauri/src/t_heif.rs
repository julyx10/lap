use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_void};
use std::ptr;
use std::slice;

use image::DynamicImage;

use crate::t_image::resize_dynamic_image_to_jpeg;

// Minimal libheif FFI for decoding the primary image to RGB.
// We keep this narrow to avoid pulling bindgen into the build.

#[repr(C)]
#[derive(Clone, Copy)]
struct HeifError {
    code: c_int,
    subcode: c_int,
    message: *const c_char,
}

#[repr(C)]
struct HeifContext(c_void);
#[repr(C)]
struct HeifImageHandle(c_void);
#[repr(C)]
struct HeifImage(c_void);

// libheif v1.21.x enums from heif_image.h
// heif_colorspace_RGB
const HEIF_COLORSPACE_RGB: c_int = 1;
// heif_chroma_interleaved_RGB
const HEIF_CHROMA_INTERLEAVED_RGB: c_int = 10;
// heif_chroma_interleaved_RGBA
const HEIF_CHROMA_INTERLEAVED_RGBA: c_int = 11;
// heif_channel_interleaved
const HEIF_CHANNEL_INTERLEAVED: c_int = 10;

unsafe extern "C" {
    fn heif_init(params: *const c_void) -> HeifError;
    fn heif_context_alloc() -> *mut HeifContext;
    fn heif_context_free(ctx: *mut HeifContext);
    fn heif_context_read_from_file(
        ctx: *mut HeifContext,
        filename: *const c_char,
        options: *const c_void,
    ) -> HeifError;
    fn heif_context_get_primary_image_handle(
        ctx: *mut HeifContext,
        handle: *mut *mut HeifImageHandle,
    ) -> HeifError;
    fn heif_image_handle_release(handle: *mut HeifImageHandle);
    fn heif_image_handle_get_width(handle: *const HeifImageHandle) -> c_int;
    fn heif_image_handle_get_height(handle: *const HeifImageHandle) -> c_int;
    fn heif_image_handle_has_alpha_channel(handle: *const HeifImageHandle) -> c_int;
    fn heif_image_handle_get_raw_color_profile_size(handle: *const HeifImageHandle) -> usize;
    fn heif_image_handle_get_raw_color_profile(
        handle: *const HeifImageHandle,
        out_data: *mut c_void,
    ) -> HeifError;

    fn heif_decode_image(
        handle: *const HeifImageHandle,
        out_img: *mut *mut HeifImage,
        colorspace: c_int,
        chroma: c_int,
        options: *const c_void,
    ) -> HeifError;
    fn heif_image_release(img: *mut HeifImage);

    fn heif_image_get_width(img: *const HeifImage, channel: c_int) -> c_int;
    fn heif_image_get_height(img: *const HeifImage, channel: c_int) -> c_int;
    fn heif_image_get_plane_readonly(
        img: *const HeifImage,
        channel: c_int,
        out_stride: *mut c_int,
    ) -> *const u8;
}

// heif_init() loads the codec plugins of a shared libheif (e.g. the HEVC
// decoder). Call it once before the first context is allocated.
fn ensure_heif_init() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| unsafe {
        let err = heif_init(ptr::null());
        if err.code != 0 {
            eprintln!("heif_init failed: {}", fmt_heif_error(err));
        }
    });
}

fn fmt_heif_error(err: HeifError) -> String {
    if err.code == 0 {
        return "ok".to_string();
    }
    unsafe {
        let msg: String = if err.message.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(err.message)
                .to_string_lossy()
                .into_owned()
        };
        format!(
            "libheif error code={} subcode={} msg={}",
            err.code, err.subcode, msg
        )
    }
}

pub fn get_heif_dimensions(file_path: &str) -> Result<(u32, u32), String> {
    let c_path = CString::new(file_path).map_err(|_| "Invalid file path".to_string())?;
    unsafe {
        ensure_heif_init();
        let ctx = heif_context_alloc();
        if ctx.is_null() {
            return Err("Failed to allocate heif context".to_string());
        }
        struct CtxGuard(*mut HeifContext);
        impl Drop for CtxGuard {
            fn drop(&mut self) {
                unsafe { heif_context_free(self.0) }
            }
        }
        let _ctx_guard = CtxGuard(ctx);

        let err = heif_context_read_from_file(ctx, c_path.as_ptr(), ptr::null());
        if err.code != 0 {
            return Err(fmt_heif_error(err));
        }

        let mut handle: *mut HeifImageHandle = ptr::null_mut();
        let err = heif_context_get_primary_image_handle(ctx, &mut handle);
        if err.code != 0 || handle.is_null() {
            return Err(fmt_heif_error(err));
        }
        struct HandleGuard(*mut HeifImageHandle);
        impl Drop for HandleGuard {
            fn drop(&mut self) {
                unsafe { heif_image_handle_release(self.0) }
            }
        }
        let _handle_guard = HandleGuard(handle);

        let width = heif_image_handle_get_width(handle).max(0) as u32;
        let height = heif_image_handle_get_height(handle).max(0) as u32;
        if width == 0 || height == 0 {
            return Err("libheif returned empty dimensions".to_string());
        }
        Ok((width, height))
    }
}

/// Extract the embedded raw ICC color profile from a HEIF image handle, if present.
unsafe fn read_handle_icc_profile(handle: *const HeifImageHandle) -> Option<Vec<u8>> {
    let size = unsafe { heif_image_handle_get_raw_color_profile_size(handle) };
    if size == 0 || size > 16 * 1024 * 1024 {
        return None;
    }
    let mut buf = vec![0u8; size];
    let err = unsafe {
        heif_image_handle_get_raw_color_profile(handle, buf.as_mut_ptr() as *mut c_void)
    };
    if err.code != 0 {
        return None;
    }
    Some(buf)
}

/// Insert an ICC profile into a JPEG byte stream as standard APP2 (`ICC_PROFILE\0`) segment(s)
/// immediately after the SOI (`FF D8`) marker.
pub(crate) fn embed_icc_profile_in_jpeg(jpeg: Vec<u8>, icc: &[u8]) -> Vec<u8> {
    if icc.is_empty() || jpeg.len() < 2 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return jpeg;
    }
    // Each APP2 segment has a 2-byte length + 12-byte "ICC_PROFILE\0" + 2-byte seq/count = 16 bytes overhead.
    // Max segment payload is 65535 - 16 = 65519 bytes, max 255 chunks.
    const MAX_CHUNK: usize = 65519;
    let total_chunks = icc.len().div_ceil(MAX_CHUNK);
    if total_chunks == 0 || total_chunks > 255 {
        return jpeg;
    }

    let mut out = Vec::with_capacity(jpeg.len() + icc.len() + total_chunks * 18);
    out.extend_from_slice(&jpeg[..2]);
    for (idx, chunk) in icc.chunks(MAX_CHUNK).enumerate() {
        let seg_len = (2 + 12 + 2 + chunk.len()) as u16;
        out.extend_from_slice(&[0xFF, 0xE2]);
        out.extend_from_slice(&seg_len.to_be_bytes());
        out.extend_from_slice(b"ICC_PROFILE\0");
        out.push((idx + 1) as u8);
        out.push(total_chunks as u8);
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&jpeg[2..]);
    out
}

fn decode_primary_rgb(file_path: &str) -> Result<(Vec<u8>, u32, u32, u32, Option<Vec<u8>>), String> {
    let c_path = CString::new(file_path).map_err(|_| "Invalid file path".to_string())?;
    unsafe {
        ensure_heif_init();
        let ctx = heif_context_alloc();
        if ctx.is_null() {
            return Err("Failed to allocate heif context".to_string());
        }
        struct CtxGuard(*mut HeifContext);
        impl Drop for CtxGuard {
            fn drop(&mut self) {
                unsafe { heif_context_free(self.0) }
            }
        }
        let _ctx_guard = CtxGuard(ctx);

        let err = heif_context_read_from_file(ctx, c_path.as_ptr(), ptr::null());
        if err.code != 0 {
            return Err(fmt_heif_error(err));
        }

        let mut handle: *mut HeifImageHandle = ptr::null_mut();
        let err = heif_context_get_primary_image_handle(ctx, &mut handle);
        if err.code != 0 || handle.is_null() {
            return Err(fmt_heif_error(err));
        }
        struct HandleGuard(*mut HeifImageHandle);
        impl Drop for HandleGuard {
            fn drop(&mut self) {
                unsafe { heif_image_handle_release(self.0) }
            }
        }
        let _handle_guard = HandleGuard(handle);

        let icc_profile = read_handle_icc_profile(handle);
        let has_alpha = heif_image_handle_has_alpha_channel(handle) != 0;

        let mut img: *mut HeifImage = ptr::null_mut();
        let chroma = if has_alpha {
            HEIF_CHROMA_INTERLEAVED_RGBA
        } else {
            HEIF_CHROMA_INTERLEAVED_RGB
        };
        let err = heif_decode_image(handle, &mut img, HEIF_COLORSPACE_RGB, chroma, ptr::null());
        if err.code != 0 || img.is_null() {
            return Err(fmt_heif_error(err));
        }
        struct ImgGuard(*mut HeifImage);
        impl Drop for ImgGuard {
            fn drop(&mut self) {
                unsafe { heif_image_release(self.0) }
            }
        }
        let _img_guard = ImgGuard(img);

        let width = heif_image_get_width(img, HEIF_CHANNEL_INTERLEAVED).max(0) as u32;
        let height = heif_image_get_height(img, HEIF_CHANNEL_INTERLEAVED).max(0) as u32;
        if width == 0 || height == 0 {
            return Err("libheif returned empty dimensions".to_string());
        }

        let mut stride: c_int = 0;
        let ptr_plane = heif_image_get_plane_readonly(img, HEIF_CHANNEL_INTERLEAVED, &mut stride);
        if ptr_plane.is_null() || stride <= 0 {
            return Err("libheif returned empty plane".to_string());
        }

        let stride_usize = usize::try_from(stride)
            .map_err(|_| "libheif returned invalid stride".to_string())?;
        let width_usize = width as usize;
        let height_usize = height as usize;
        let row_rgb_bytes = width_usize
            .checked_mul(3)
            .ok_or_else(|| "libheif image dimensions overflow".to_string())?;
        let decoded_row_bytes = width_usize
            .checked_mul(if has_alpha { 4 } else { 3 })
            .ok_or_else(|| "libheif image dimensions overflow".to_string())?;
        if stride_usize < decoded_row_bytes {
            return Err("libheif returned invalid stride".to_string());
        }

        let src_len = stride_usize
            .checked_mul(height_usize)
            .ok_or_else(|| "libheif plane size overflow".to_string())?;
        let dst_len = row_rgb_bytes
            .checked_mul(height_usize)
            .ok_or_else(|| "libheif output size overflow".to_string())?;
        let src = slice::from_raw_parts(ptr_plane, src_len);
        let mut out = vec![0u8; dst_len];
        for y in 0..height_usize {
            let src_off = y * stride_usize;
            let dst_off = y * row_rgb_bytes;
            if has_alpha {
                let src_row = &src[src_off..src_off + decoded_row_bytes];
                let dst_row = &mut out[dst_off..dst_off + row_rgb_bytes];
                for (i, pixel) in src_row.chunks_exact(4).enumerate() {
                    dst_row[i * 3..i * 3 + 3].copy_from_slice(&pixel[0..3]);
                }
            } else {
                out[dst_off..dst_off + row_rgb_bytes]
                    .copy_from_slice(&src[src_off..src_off + row_rgb_bytes]);
            }
        }

        let out_stride = u32::try_from(row_rgb_bytes)
            .map_err(|_| "libheif output stride overflow".to_string())?;
        Ok((out, width, height, out_stride, icc_profile))
    }
}

pub fn get_heif_thumbnail(
    file_path: &str,
    _orientation: i32,
    thumbnail_size: u32,
) -> Result<Option<Vec<u8>>, String> {
    match decode_primary_rgb(file_path) {
        Ok((rgb, width, height, _row_bytes, icc_profile)) => {
            // Build a DynamicImage to reuse existing orientation + alpha handling logic.
            // libheif decode gives us RGB, no alpha here.
            let img = image::RgbImage::from_raw(width, height, rgb)
                .ok_or_else(|| "Failed to build RGB image from libheif buffer".to_string())?;
            let dyn_img = DynamicImage::ImageRgb8(img);
            // libheif already applies HEIF geometric transformations (rotation/mirroring/crop).
            let jpeg = resize_dynamic_image_to_jpeg(dyn_img, 1, thumbnail_size)?;
            Ok(Some(match icc_profile {
                Some(icc) => embed_icc_profile_in_jpeg(jpeg, &icc),
                None => jpeg,
            }))
        }
        // libde265 fails to decode some iPhone HEVC variants (e.g. multi-tile grids, HDR);
        // fall back to platform decoder (`sips` on macOS), bundled FFmpeg sidecar, or standard image decode.
        Err(_) => heif_fallback(file_path, thumbnail_size),
    }
}

pub fn get_heif_preview(
    file_path: &str,
    _orientation: i32,
    max_size: u32,
) -> Result<Option<Vec<u8>>, String> {
    match decode_primary_rgb(file_path) {
        Ok((rgb, width, height, _row_bytes, icc_profile)) => {
            let img = image::RgbImage::from_raw(width, height, rgb)
                .ok_or_else(|| "Failed to build RGB image from libheif buffer".to_string())?;
            // Preview path: keep it JPEG encoded at up to max_size (same as thumbnail sizing semantics).
            // libheif already applies HEIF geometric transformations (rotation/mirroring/crop).
            let jpeg = resize_dynamic_image_to_jpeg(DynamicImage::ImageRgb8(img), 1, max_size)?;
            Ok(Some(match icc_profile {
                Some(icc) => embed_icc_profile_in_jpeg(jpeg, &icc),
                None => jpeg,
            }))
        }
        Err(_) => heif_fallback(file_path, max_size),
    }
}

fn heif_fallback(file_path: &str, max_size: u32) -> Result<Option<Vec<u8>>, String> {
    // 1. On macOS, try the system ImageIO decoder (`sips`) first.
    #[cfg(target_os = "macos")]
    {
        if let Ok(Some(data)) = crate::t_image::get_thumbnail_with_sips(file_path, max_size) {
            return Ok(Some(data));
        }
    }

    // 2. Files with a .heic/.heif/.hif extension that are actually JPEG/PNG/etc.
    // (e.g. Lightroom Sync or mismatched iOS exports). Content sniffing is cheap, so it
    // runs before spawning FFmpeg. `image` does not apply EXIF orientation, so read it here.
    if let Ok(reader) = image::ImageReader::open(file_path) {
        if let Ok(reader_with_format) = reader.with_guessed_format() {
            if reader_with_format.format().is_some() {
                if let Ok(dyn_img) = reader_with_format.decode() {
                    let orientation = crate::t_image::get_image_orientation(file_path);
                    return resize_dynamic_image_to_jpeg(dyn_img, orientation, max_size).map(Some);
                }
            }
        }
    }

    // 3. On all platforms, fall back to the bundled FFmpeg sidecar,
    // which cleanly handles multi-tile HEVC, 10-bit HDR, and iPhone HEIC variants.
    // FFmpeg autorotates by default and exports HEIF irot/imir as a display matrix.
    if let Ok(Some(data)) =
        crate::t_video::get_video_thumbnail_sync(file_path, max_size, None, None)
    {
        return Ok(Some(data));
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_heif_fallback_nonexistent_file() {
        let res = heif_fallback("non_existent_file.heic", 256);
        assert!(res.is_ok());
        assert!(res.unwrap().is_none());
    }

    #[test]
    fn test_heif_fallback_mismatched_jpeg_extension() {
        let temp_dir = std::env::temp_dir();
        let test_path = temp_dir.join("lap_test_mismatched_image.heic");
        let img = image::RgbImage::new(10, 10);
        let dyn_img = DynamicImage::ImageRgb8(img);
        dyn_img
            .save_with_format(&test_path, image::ImageFormat::Jpeg)
            .unwrap();

        let res = heif_fallback(test_path.to_str().unwrap(), 256);
        let _ = std::fs::remove_file(&test_path);

        assert!(res.is_ok());
        let opt = res.unwrap();
        assert!(opt.is_some());
        assert!(!opt.unwrap().is_empty());
    }

    #[test]
    fn test_embed_icc_profile_in_jpeg() {
        let jpeg = vec![0xFF, 0xD8, 0xFF, 0xD9];
        let fake_icc = b"TEST_DISPLAY_P3_ICC";
        let out = embed_icc_profile_in_jpeg(jpeg, fake_icc);
        assert_eq!(&out[..4], &[0xFF, 0xD8, 0xFF, 0xE2]);
        assert_eq!(&out[6..18], b"ICC_PROFILE\0");
        assert_eq!(out[18], 1); // chunk 1
        assert_eq!(out[19], 1); // of 1
        assert_eq!(&out[20..20 + fake_icc.len()], fake_icc);
        assert_eq!(&out[out.len() - 2..], &[0xFF, 0xD9]);
    }
}
