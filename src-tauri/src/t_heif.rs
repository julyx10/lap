use std::fs;

use image::DynamicImage;

use crate::t_image::resize_dynamic_image_to_jpeg;

pub fn get_heif_dimensions(file_path: &str) -> Result<(u32, u32), String> {
    let bytes = fs::read(file_path).map_err(|e| format!("Failed to read HEIF file: {e}"))?;
    let info = heifer::read_info(&bytes).map_err(|e| format!("heifer read_info failed: {e}"))?;
    if info.width == 0 || info.height == 0 {
        return Err("heifer returned empty dimensions".to_string());
    }
    Ok((info.width, info.height))
}

fn decode_primary_rgb(file_path: &str) -> Result<DynamicImage, String> {
    let bytes = fs::read(file_path).map_err(|e| format!("Failed to read HEIF file: {e}"))?;
    let img = heifer::decode_srgb_rgba8(&bytes, &heifer::Options::new())
        .map_err(|e| format!("heifer decode failed: {e}"))?;
    let (width, height) = (img.width, img.height);
    if width == 0 || height == 0 {
        return Err("heifer returned empty dimensions".to_string());
    }
    let rgb = img.into_rgb8();
    let rgb_img = image::RgbImage::from_raw(width, height, rgb)
        .ok_or_else(|| "Failed to build RGB image from heifer buffer".to_string())?;
    Ok(DynamicImage::ImageRgb8(rgb_img))
}

pub fn get_heif_thumbnail(
    file_path: &str,
    _orientation: i32,
    thumbnail_size: u32,
) -> Result<Option<Vec<u8>>, String> {
    match decode_primary_rgb(file_path) {
        Ok(dyn_img) => {
            // heifer already applies HEIF geometric transformations (irot/imir/clap) and converts to sRGB.
            resize_dynamic_image_to_jpeg(dyn_img, 1, thumbnail_size).map(Some)
        }
        Err(_) => heif_fallback(file_path, thumbnail_size),
    }
}

pub fn get_heif_preview(
    file_path: &str,
    _orientation: i32,
    max_size: u32,
) -> Result<Option<Vec<u8>>, String> {
    match decode_primary_rgb(file_path) {
        Ok(dyn_img) => {
            // Preview path: keep it JPEG encoded at up to max_size (same as thumbnail sizing semantics).
            // heifer already applies HEIF geometric transformations (irot/imir/clap) and converts to sRGB.
            resize_dynamic_image_to_jpeg(dyn_img, 1, max_size).map(Some)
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
}
