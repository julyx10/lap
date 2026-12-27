use std::fs::File;
use std::io::BufReader;

use image::DynamicImage;

use crate::t_image::resize_dynamic_image_to_jpeg;

fn open_reader(file_path: &str) -> Result<BufReader<File>, String> {
    let file = File::open(file_path).map_err(|e| format!("Failed to open HEIF file: {e}"))?;
    Ok(BufReader::new(file))
}

fn rgba8_to_dynamic(img: heifer::Image<u8>) -> Result<DynamicImage, String> {
    let (width, height) = (img.width, img.height);
    if width == 0 || height == 0 {
        return Err("heifer returned empty dimensions".to_string());
    }
    let rgb = img.into_rgb8();
    let rgb_img = image::RgbImage::from_raw(width, height, rgb)
        .ok_or_else(|| "Failed to build RGB image from heifer buffer".to_string())?;
    Ok(DynamicImage::ImageRgb8(rgb_img))
}

pub fn get_heif_dimensions(file_path: &str) -> Result<(u32, u32), String> {
    let reader = open_reader(file_path)?;
    let info = heifer::read_info_reader(reader)
        .map_err(|e| format!("heifer read_info_reader failed: {e}"))?;
    if info.width == 0 || info.height == 0 {
        return Err("heifer returned empty dimensions".to_string());
    }
    Ok((info.width, info.height))
}

fn decode_thumbnail_rgb(file_path: &str) -> Result<Option<DynamicImage>, String> {
    let reader = open_reader(file_path)?;
    let Some(img) = heifer::decode_thumbnail_reader_srgb_rgba8(reader, &heifer::Options::new())
        .map_err(|e| format!("heifer thumbnail decode failed: {e}"))?
    else {
        return Ok(None);
    };
    rgba8_to_dynamic(img).map(Some)
}

fn decode_primary_rgb(file_path: &str) -> Result<DynamicImage, String> {
    let reader = open_reader(file_path)?;
    let img = heifer::decode_reader_srgb_rgba8(reader, &heifer::Options::new())
        .map_err(|e| format!("heifer decode failed: {e}"))?;
    rgba8_to_dynamic(img)
}

pub fn get_heif_thumbnail(
    file_path: &str,
    _orientation: i32,
    thumbnail_size: u32,
) -> Result<Option<Vec<u8>>, String> {
    // Embedded thumbnails are often small (320x240 on iPhones): use one only if it needs no upscaling.
    if let Ok(Some(dyn_img)) = decode_thumbnail_rgb(file_path) {
        if dyn_img.width().max(dyn_img.height()) >= thumbnail_size {
            return resize_dynamic_image_to_jpeg(dyn_img, 1, thumbnail_size).map(Some);
        }
    }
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

    // Minimal 8x16 HEIC with `irot` angle=1 (90 deg CCW -> 16x8 display dimensions).
    const ROTATED_HEIC: &[u8] = &[
        0x00, 0x00, 0x00, 0x24, 0x66, 0x74, 0x79, 0x70, 0x68, 0x65, 0x69, 0x63, 0x00, 0x00, 0x00,
        0x00, 0x6d, 0x69, 0x66, 0x31, 0x4d, 0x69, 0x50, 0x72, 0x6d, 0x69, 0x61, 0x66, 0x4d, 0x69,
        0x48, 0x42, 0x68, 0x65, 0x69, 0x63, 0x00, 0x00, 0x01, 0x86, 0x6d, 0x65, 0x74, 0x61, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x21, 0x68, 0x64, 0x6c, 0x72, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x70, 0x69, 0x63, 0x74, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x24, 0x64, 0x69, 0x6e, 0x66, 0x00,
        0x00, 0x00, 0x1c, 0x64, 0x72, 0x65, 0x66, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
        0x00, 0x00, 0x00, 0x0c, 0x75, 0x72, 0x6c, 0x20, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
        0x0e, 0x70, 0x69, 0x74, 0x6d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x23,
        0x69, 0x69, 0x6e, 0x66, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x15, 0x69,
        0x6e, 0x66, 0x65, 0x02, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x68, 0x76, 0x63, 0x31,
        0x00, 0x00, 0x00, 0x00, 0xe6, 0x69, 0x70, 0x72, 0x70, 0x00, 0x00, 0x00, 0xc5, 0x69, 0x70,
        0x63, 0x6f, 0x00, 0x00, 0x00, 0x13, 0x63, 0x6f, 0x6c, 0x72, 0x6e, 0x63, 0x6c, 0x78, 0x00,
        0x02, 0x00, 0x02, 0x00, 0x06, 0x80, 0x00, 0x00, 0x00, 0x0c, 0x63, 0x6c, 0x6c, 0x69, 0x00,
        0xcb, 0x00, 0x40, 0x00, 0x00, 0x00, 0x14, 0x69, 0x73, 0x70, 0x65, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x09, 0x69, 0x72, 0x6f,
        0x74, 0x01, 0x00, 0x00, 0x00, 0x10, 0x70, 0x69, 0x78, 0x69, 0x00, 0x00, 0x00, 0x00, 0x03,
        0x08, 0x08, 0x08, 0x00, 0x00, 0x00, 0x71, 0x68, 0x76, 0x63, 0x43, 0x01, 0x03, 0x70, 0x00,
        0x00, 0x00, 0xb0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1e, 0xf0, 0x00, 0xfc, 0xfd, 0xf8, 0xf8,
        0x00, 0x00, 0x0b, 0x03, 0xa0, 0x00, 0x01, 0x00, 0x17, 0x40, 0x01, 0x0c, 0x01, 0xff, 0xff,
        0x03, 0x70, 0x00, 0x00, 0x03, 0x00, 0xb0, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x1e,
        0x70, 0x24, 0xa1, 0x00, 0x01, 0x00, 0x23, 0x42, 0x01, 0x01, 0x03, 0x70, 0x00, 0x00, 0x03,
        0x00, 0xb0, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x1e, 0xa0, 0x14, 0x20, 0x41, 0xc0,
        0x9b, 0x0c, 0xe2, 0x1e, 0xe4, 0x59, 0x54, 0xdc, 0x08, 0x08, 0x18, 0x02, 0xa2, 0x00, 0x01,
        0x00, 0x09, 0x44, 0x01, 0xc0, 0x61, 0x72, 0xc8, 0x40, 0x53, 0x24, 0x00, 0x00, 0x00, 0x19,
        0x69, 0x70, 0x6d, 0x61, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x06,
        0x81, 0x02, 0x03, 0x05, 0x86, 0x84, 0x00, 0x00, 0x00, 0x1e, 0x69, 0x6c, 0x6f, 0x63, 0x00,
        0x00, 0x00, 0x00, 0x44, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
        0x01, 0xba, 0x00, 0x00, 0x00, 0x55, 0x00, 0x00, 0x00, 0x01, 0x6d, 0x64, 0x61, 0x74, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x65, 0x00, 0x00, 0x00, 0x51, 0x28, 0x01, 0xaf, 0xa3,
        0x6b, 0x1a, 0x61, 0x53, 0xaa, 0x31, 0x46, 0x40, 0xc8, 0xb6, 0xce, 0x50, 0x94, 0xb9, 0xe3,
        0x5b, 0xe4, 0x7b, 0x8b, 0x2a, 0xd5, 0x51, 0x81, 0x66, 0x85, 0x7b, 0x5c, 0xfe, 0x34, 0x6a,
        0x78, 0x5b, 0x06, 0x27, 0x41, 0xfe, 0xbd, 0x54, 0xd9, 0x3a, 0x6a, 0xdf, 0x37, 0xe9, 0xfd,
        0xf1, 0x34, 0x03, 0xff, 0x68, 0x04, 0x25, 0x76, 0x42, 0x76, 0x15, 0x62, 0xa4, 0x4b, 0xff,
        0xac, 0xf2, 0xdf, 0xd4, 0x56, 0xbe, 0xf9, 0x35, 0x68, 0x0c, 0xd0, 0x23, 0x7c, 0xcc, 0xe7,
        0x8b, 0x62,
    ];

    #[test]
    fn test_heifer_dimensions_and_rotated_decode() {
        let test_path = std::env::temp_dir().join("lap_test_rotated_heifer.heic");
        std::fs::write(&test_path, ROTATED_HEIC).unwrap();
        let path_str = test_path.to_str().unwrap();

        let dims = get_heif_dimensions(path_str).expect("get_heif_dimensions");
        assert_eq!(dims, (16, 8));

        let decoded = decode_primary_rgb(path_str).expect("decode_primary_rgb");
        assert_eq!((decoded.width(), decoded.height()), (16, 8));

        let thumb = get_heif_thumbnail(path_str, 1, 256)
            .expect("get_heif_thumbnail")
            .expect("thumbnail bytes");
        assert!(!thumb.is_empty());

        let preview = get_heif_preview(path_str, 1, 256)
            .expect("get_heif_preview")
            .expect("preview bytes");
        assert!(!preview.is_empty());

        let _ = std::fs::remove_file(&test_path);
    }

    // 64x48 HEIC with a 32x24 embedded thumbnail.
    const HEIC_WITH_THUMBNAIL: &str = "\
        AAAAHGZ0eXBoZWljAAAAAG1pZjFoZWljbWlhZgAAAmNtZXRhAAAAAAAAACFoZGxyAAAAAAAAAABwaWN0AAAAAAAA\
        AAAAAAAAAAAAADRpbG9jAAAAAERAAAIAAQAAAAAChwABAAAAAAAAABkAAgAAAAACoAABAAAAAAAAACcAAAA4aWlu\
        ZgAAAAAAAgAAABVpbmZlAgAAAAABAABodmMxAAAAABVpbmZlAgAAAAACAABodmMxAAAAAA5waXRtAAAAAAABAAAB\
        omlwcnAAAAF6aXBjbwAAAHZodmNDAQNwAAAAkAAAAAAAHvAA/P34+AAADwNgAAEAGEABDAH//wNwAAADAJAAAAMA\
        AAMAHroCQGEAAQAqQgEBA3AAAAMAkAAAAwAAAwAeoCCBBZbq5Ka5uAhoMCAAAAMDIAAAAwAhYgABAAZEAcFzwIkA\
        AAATY29scm5jbHgAAQANAAaAAAAAFGlzcGUAAAAAAAAAQAAAAEAAAAAoY2xhcAAAAEAAAAABAAAAMAAAAAEAAAAA\
        AAAAAv////AAAAACAAAAEHBpeGkAAAAAAwgICAAAAHVodmNDAQNwAAAAkAAAAAAAHvAA/P34+AAADwNgAAEAGEAB\
        DAH//wNwAAADAJAAAAMAAAMAHroCQGEAAQApQgEBA3AAAAMAkAAAAwAAAwAeoCCBBZbqrprm4CGgwIAAAAyAAAAD\
        AIRiAAEABkQBwXPBiQAAAChjbGFwAAAAIAAAAAEAAAAYAAAAAf///+AAAAAC////2AAAAAIAAAAgaXBtYQAAAAAA\
        AAACAAEFgQIDBYQAAgWGAgMFhwAAABppcmVmAAAAAAAAAA50aG1iAAIAAQABAAAASG1kYXQAAAAVKAGvGYDvSaW+\
        z8QR4OG/u61pj5uAAAAAIygBrxkhNRLvXaW9h6I3vt+3W3ymSqaXBNeImQsDgYCNkZ04\
        ";

    #[test]
    fn test_small_embedded_thumbnail_is_not_used_for_larger_sizes() {
        use base64::{engine::general_purpose::STANDARD, Engine as _};

        let test_path = std::env::temp_dir().join("lap_test_embedded_thumbnail.heic");
        std::fs::write(&test_path, STANDARD.decode(HEIC_WITH_THUMBNAIL).unwrap()).unwrap();
        let path_str = test_path.to_str().unwrap();
        let embedded = decode_thumbnail_rgb(path_str)
            .unwrap()
            .expect("embedded thumbnail");
        assert_eq!((embedded.width(), embedded.height()), (32, 24));

        for (size, expected) in [(32, (32, 24)), (64, (64, 48))] {
            let jpeg = get_heif_thumbnail(path_str, 1, size)
                .unwrap()
                .expect("thumbnail bytes");
            let img = image::load_from_memory(&jpeg).unwrap();
            assert_eq!((img.width(), img.height()), expected, "size {size}");
        }

        let _ = std::fs::remove_file(&test_path);
    }
}
