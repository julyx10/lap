/**
 * Face Recognition module
 * Handles face detection (RetinaFace / SCRFD-10G) and embedding (MobileFaceNet) using ONNX Runtime.
 */
use crate::{t_cluster, t_common, t_sqlite};
use fast_image_resize as fir;
use image::DynamicImage;
use ndarray::Array4;
use ort::{
    inputs,
    session::{builder::GraphOptimizationLevel, Session},
    value::Value,
};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, LazyLock, Mutex,
};
use tauri::{AppHandle, Emitter, Manager};

const FACE_DET_FIXED_SIZE: u32 = 640;
const FACE_EMBED_SIZE: u32 = 112;
const FACE_EMBED_FLOATS: usize = 3 * (FACE_EMBED_SIZE as usize) * (FACE_EMBED_SIZE as usize);
const FACE_EMBED_DIM: usize = 512;
const FACE_EMBED_BATCH_SIZE: usize = 32;
const FACE_INDEX_CHUNK_SIZE: usize = 64;

/// Precomputed normalization LUT: `(pixel - 127.5) / 128.0`.
static FACE_NORM_LUT: LazyLock<[f32; 256]> = LazyLock::new(|| {
    let mut lut = [0.0f32; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        *slot = (i as f32 - 127.5) / 128.0;
    }
    lut
});

/// Cached SCRFD anchor tables keyed by `target_size` so anchors are computed once per size.
static ANCHOR_CACHE: LazyLock<Mutex<HashMap<u32, Arc<[Vec<Anchor>; 3]>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

thread_local! {
    static FACE_RESIZER: RefCell<fir::Resizer> = RefCell::new(fir::Resizer::new());
}

// cancellation token for face indexing
#[derive(Clone)]
pub struct FaceIndexCancellation(pub Arc<Mutex<bool>>);

// detailed status for face indexing
#[derive(Clone)]
pub struct FaceIndexingStatus(pub Arc<Mutex<bool>>);

// face indexing progress
#[derive(Clone, serde::Serialize)]
pub struct FaceIndexProgress {
    pub current: usize,
    pub total: usize,
    pub faces_found: usize,
    pub phase: String,
}

#[derive(Clone)]
pub struct FaceIndexProgressState(pub Arc<Mutex<FaceIndexProgress>>);

// face stats
#[derive(Clone, serde::Serialize)]
pub struct FaceStats {
    pub total: usize,
    pub processed: usize,
    pub unprocessed: usize,
    pub faces: usize,
}

/// Detected face bounding box and landmarks
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaceBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub confidence: f32,
    pub landmarks: Option<Vec<(f32, f32)>>, // 5 facial landmarks
}

/// Face with embedding
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaceData {
    pub bbox: FaceBox,
    pub embedding: Vec<f32>,
    pub blur_score: f32,
}

#[derive(Clone, Copy)]
struct Anchor {
    cx: f32,
    cy: f32,
}

/// Decoded + SIMD-preprocessed image ready for SCRFD detection and face cropping.
struct PreparedDetectionInput {
    rgb: Vec<u8>,
    orig_w: u32,
    orig_h: u32,
    new_w: u32,
    new_h: u32,
    target_size: u32,
    tensor: Array4<f32>,
}

enum PreparedItemOutcome {
    /// Ready for detection + embedding.
    Ready {
        file_id: i64,
        orig_width: i64,
        orig_height: i64,
        used_thumb: bool,
        input: PreparedDetectionInput,
    },
    /// File missing in accessible album or unreadable on disk -> mark `has_faces = 2`.
    MarkSkipped { file_id: i64 },
    /// Album offline, cloud-only without valid cached thumb, or transient error -> leave unprocessed.
    LeaveUnprocessed,
}

fn face_cpu_intra_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(4, 8))
        .unwrap_or(4)
}

fn face_prep_worker_count(item_count: usize) -> usize {
    std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(2, 8))
        .unwrap_or(2)
        .min(item_count.max(1))
}

fn resize_rgb8_simd(
    src_rgb: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Result<Vec<u8>, String> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return Err("Invalid image dimensions for resize".to_string());
    }
    let expected = (src_w as usize) * (src_h as usize) * 3;
    if src_rgb.len() < expected {
        return Err("Source RGB buffer smaller than dimensions".to_string());
    }
    if src_w == dst_w && src_h == dst_h {
        return Ok(src_rgb[..expected].to_vec());
    }

    let src_image = fir::images::ImageRef::new(src_w, src_h, &src_rgb[..expected], fir::PixelType::U8x3)
        .map_err(|e| format!("Failed to wrap source RGB image: {e}"))?;
    let mut dst_image = fir::images::Image::new(dst_w, dst_h, fir::PixelType::U8x3);
    let options =
        fir::ResizeOptions::new().resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Bilinear));
    FACE_RESIZER.with(|resizer| {
        resizer
            .borrow_mut()
            .resize(&src_image, &mut dst_image, Some(&options))
            .map_err(|e| format!("SIMD RGB resize failed: {e}"))
    })?;
    Ok(dst_image.into_vec())
}

fn rgb8_to_chw_letterbox(
    rgb: &[u8],
    w: u32,
    h: u32,
    target_size: u32,
) -> Result<Array4<f32>, String> {
    let tw = target_size as usize;
    let area = tw * tw;
    let mut flat = vec![0.0f32; 3 * area];
    let lut = &*FACE_NORM_LUT;
    let src_w = w as usize;
    let src_h = h as usize;
    let (r_plane, rest) = flat.split_at_mut(area);
    let (g_plane, b_plane) = rest.split_at_mut(area);

    for y in 0..src_h {
        let src_row = &rgb[y * src_w * 3..(y + 1) * src_w * 3];
        let dst_off = y * tw;
        let r_row = &mut r_plane[dst_off..dst_off + src_w];
        let g_row = &mut g_plane[dst_off..dst_off + src_w];
        let b_row = &mut b_plane[dst_off..dst_off + src_w];
        for (x, px) in src_row.chunks_exact(3).enumerate() {
            r_row[x] = lut[px[0] as usize];
            g_row[x] = lut[px[1] as usize];
            b_row[x] = lut[px[2] as usize];
        }
    }

    Array4::from_shape_vec((1, 3, tw, tw), flat).map_err(|e| e.to_string())
}

fn prepare_detection_input_from_rgb8(
    rgb: Vec<u8>,
    orig_w: u32,
    orig_h: u32,
    fixed_640: bool,
) -> Result<Option<PreparedDetectionInput>, String> {
    if orig_w == 0 || orig_h == 0 {
        return Ok(None);
    }
    let original_width = orig_w as f32;
    let original_height = orig_h as f32;
    let max_dim = original_width.max(original_height);
    if max_dim <= 0.0 || !max_dim.is_finite() {
        return Ok(None);
    }

    let target_size = if fixed_640 {
        FACE_DET_FIXED_SIZE
    } else if max_dim < FACE_DET_FIXED_SIZE as f32 {
        (((max_dim as u32).saturating_add(31)) / 32).max(1) * 32
    } else {
        FACE_DET_FIXED_SIZE
    };

    let scale = (target_size as f32) / max_dim;
    let new_w = ((original_width * scale).round() as u32).clamp(1, target_size);
    let new_h = ((original_height * scale).round() as u32).clamp(1, target_size);

    let tensor = if new_w == orig_w && new_h == orig_h {
        rgb8_to_chw_letterbox(&rgb, orig_w, orig_h, target_size)?
    } else {
        let resized = resize_rgb8_simd(&rgb, orig_w, orig_h, new_w, new_h)?;
        rgb8_to_chw_letterbox(&resized, new_w, new_h, target_size)?
    };

    Ok(Some(PreparedDetectionInput {
        rgb,
        orig_w,
        orig_h,
        new_w,
        new_h,
        target_size,
        tensor,
    }))
}

fn decode_bytes_to_rgb8(image_bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    // Fast path: libjpeg-turbo SIMD decode for JPEG thumbnails (most common case).
    if image_bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        if let Ok((rgb, w, h)) =
            crate::t_jpeg::decode_memory_rgb8_scaled(image_bytes, FACE_DET_FIXED_SIZE, FACE_DET_FIXED_SIZE)
        {
            return Ok((rgb, w, h));
        }
    }
    let img = image::load_from_memory(image_bytes)
        .map_err(|e| format!("Failed to load image from memory: {}", e))?;
    let rgb = match img {
        DynamicImage::ImageRgb8(rgb) => rgb,
        other => other.into_rgb8(),
    };
    let (w, h) = rgb.dimensions();
    Ok((rgb.into_raw(), w, h))
}

fn decode_path_to_rgb8(file_path: &str) -> Result<(Vec<u8>, u32, u32), String> {
    let orientation = crate::t_image::get_image_orientation(file_path);
    // Fast path: libjpeg-turbo DCT downscaling (up to 1/8) for full-res JPEGs.
    if crate::t_image::is_jpeg_path(file_path) {
        if let Ok((rgb, w, h)) =
            crate::t_jpeg::decode_rgb8_scaled(file_path, FACE_DET_FIXED_SIZE, FACE_DET_FIXED_SIZE)
        {
            if (2..=8).contains(&orientation) {
                if let Some(buf) = image::RgbImage::from_raw(w, h, rgb) {
                    let oriented = crate::t_image::apply_orientation(
                        DynamicImage::ImageRgb8(buf),
                        orientation,
                    )
                    .into_rgb8();
                    let (ow, oh) = oriented.dimensions();
                    return Ok((oriented.into_raw(), ow, oh));
                }
            } else {
                return Ok((rgb, w, h));
            }
        }
    }
    let img = image::open(file_path).map_err(|e| format!("Failed to open image: {}", e))?;
    let img = if (2..=8).contains(&orientation) {
        crate::t_image::apply_orientation(img, orientation)
    } else {
        img
    };
    let rgb = match img {
        DynamicImage::ImageRgb8(rgb) => rgb,
        other => other.into_rgb8(),
    };
    let (w, h) = rgb.dimensions();
    Ok((rgb.into_raw(), w, h))
}

fn get_or_build_anchors(target_size: u32) -> Arc<[Vec<Anchor>; 3]> {
    let mut cache = ANCHOR_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cached) = cache.get(&target_size) {
        return Arc::clone(cached);
    }
    let strides = [8u32, 16, 32];
    let min_sizes = [[16u32, 32], [64, 128], [256, 512]];
    let build = |idx: usize| {
        let stride = strides[idx];
        let fw = target_size / stride;
        let fh = target_size / stride;
        let mut anchors = Vec::with_capacity((fw * fh * min_sizes[idx].len() as u32) as usize);
        for y in 0..fh {
            let cy = (y as f32) * stride as f32;
            for x in 0..fw {
                let cx = (x as f32) * stride as f32;
                for &_min_size in &min_sizes[idx] {
                    anchors.push(Anchor { cx, cy });
                }
            }
        }
        anchors
    };
    let entry = Arc::new([build(0), build(1), build(2)]);
    cache.insert(target_size, Arc::clone(&entry));
    entry
}

/// Computes Variance of Laplacian directly from interleaved RGB8 pixels without
/// allocating an intermediate cropped `DynamicImage` or `GrayImage`.
fn calculate_blur_score_rgb8(rgb: &[u8], img_w: u32, img_h: u32, bbox: &FaceBox) -> f32 {
    if img_w == 0 || img_h == 0 || !bbox.x.is_finite() || !bbox.y.is_finite() {
        return 0.0;
    }
    let x0 = bbox.x.max(0.0) as u32;
    let y0 = bbox.y.max(0.0) as u32;
    let w = bbox.width.min((img_w as f32) - bbox.x).max(0.0) as u32;
    let h = bbox.height.min((img_h as f32) - bbox.y).max(0.0) as u32;
    let max_x = x0.saturating_add(w).min(img_w);
    let max_y = y0.saturating_add(h).min(img_h);
    let crop_w = max_x.saturating_sub(x0) as usize;
    let crop_h = max_y.saturating_sub(y0) as usize;

    if crop_w < 3 || crop_h < 3 {
        return 0.0;
    }

    let stride = (img_w as usize) * 3;
    let luma_at = |gx: usize, gy: usize| -> i16 {
        let off = gy * stride + gx * 3;
        // Standard ITU-R BT.601 integer luminance matching `image::DynamicImage::to_luma8`.
        ((77u32 * rgb[off] as u32 + 150u32 * rgb[off + 1] as u32 + 29u32 * rgb[off + 2] as u32
            + 128)
            >> 8) as i16
    };

    let mut count = 0usize;
    let mut m2 = 0.0f64;
    let mut mean = 0.0f64;
    let x0 = x0 as usize;
    let y0 = y0 as usize;

    for cy in 1..crop_h - 1 {
        let gy = y0 + cy;
        for cx in 1..crop_w - 1 {
            let gx = x0 + cx;
            let p = luma_at(gx, gy);
            let top = luma_at(gx, gy - 1);
            let bottom = luma_at(gx, gy + 1);
            let left = luma_at(gx - 1, gy);
            let right = luma_at(gx + 1, gy);
            let val = (top + bottom + left + right - 4 * p) as f64;
            count += 1;
            let delta = val - mean;
            mean += delta / count as f64;
            let delta2 = val - mean;
            m2 += delta * delta2;
        }
    }

    if count < 2 {
        return 0.0;
    }
    (m2 / (count as f64)) as f32
}

/// Extracts a 20%-padded face crop from `rgb`, SIMD-resizes to 112x112, and writes
/// normalized CHW floats directly into `out_chw` (length `FACE_EMBED_FLOATS`).
fn crop_face_to_chw_112(
    rgb: &[u8],
    img_w: u32,
    img_h: u32,
    bbox: &FaceBox,
    out_chw: &mut [f32],
) -> Result<(), String> {
    let padding = 0.2;
    if img_w == 0
        || img_h == 0
        || !bbox.x.is_finite()
        || !bbox.y.is_finite()
        || !bbox.width.is_finite()
        || !bbox.height.is_finite()
        || bbox.width <= 0.0
        || bbox.height <= 0.0
    {
        return Err("Invalid face bounding box".to_string());
    }
    let x = ((bbox.x - bbox.width * padding).max(0.0) as u32).min(img_w.saturating_sub(1));
    let y = ((bbox.y - bbox.height * padding).max(0.0) as u32).min(img_h.saturating_sub(1));
    let w = (bbox.width * (1.0 + 2.0 * padding)).max(1.0) as u32;
    let h = (bbox.height * (1.0 + 2.0 * padding)).max(1.0) as u32;

    let max_x = x.saturating_add(w).min(img_w);
    let max_y = y.saturating_add(h).min(img_h);
    let crop_w = max_x.saturating_sub(x);
    let crop_h = max_y.saturating_sub(y);
    if crop_w == 0 || crop_h == 0 {
        return Err("Empty face crop".to_string());
    }

    let src_stride = (img_w as usize) * 3;
    let crop_row_bytes = (crop_w as usize) * 3;
    let mut crop_rgb = Vec::with_capacity(crop_row_bytes * (crop_h as usize));
    for row in y..max_y {
        let off = (row as usize) * src_stride + (x as usize) * 3;
        crop_rgb.extend_from_slice(&rgb[off..off + crop_row_bytes]);
    }

    let resized = resize_rgb8_simd(&crop_rgb, crop_w, crop_h, FACE_EMBED_SIZE, FACE_EMBED_SIZE)?;
    let lut = &*FACE_NORM_LUT;
    let area = (FACE_EMBED_SIZE as usize) * (FACE_EMBED_SIZE as usize);
    let (r_plane, rest) = out_chw[..FACE_EMBED_FLOATS].split_at_mut(area);
    let (g_plane, b_plane) = rest.split_at_mut(area);
    for (idx, px) in resized.chunks_exact(3).enumerate() {
        r_plane[idx] = lut[px[0] as usize];
        g_plane[idx] = lut[px[1] as usize];
        b_plane[idx] = lut[px[2] as usize];
    }
    Ok(())
}

pub struct FaceEngine {
    detection_model: Option<Session>, // RetinaFace / SCRFD-10G
    embedding_model: Option<Session>, // MobileFaceNet
    detection_fixed_640: bool,
    embedding_supports_batch: bool,
}

impl FaceEngine {
    pub fn new() -> Self {
        Self {
            detection_model: None,
            embedding_model: None,
            detection_fixed_640: false,
            embedding_supports_batch: false,
        }
    }

    pub fn load_models(&mut self, app: &AppHandle) -> Result<(), String> {
        if self.is_loaded() {
            return Ok(());
        }

        // Resolve paths
        let resource_dir = app
            .path()
            .resolve("models", tauri::path::BaseDirectory::Resource)
            .map_err(|e| format!("Failed to resolve resource path: {}", e))?;

        let detection_model_path = resource_dir.join(t_common::DETECTION_MODEL);
        let embedding_model_path = resource_dir.join(t_common::EMBEDDING_MODEL);
        self.load_models_from_paths(&detection_model_path, &embedding_model_path)
    }

    pub(crate) fn load_models_from_paths(
        &mut self,
        detection_model_path: &std::path::Path,
        embedding_model_path: &std::path::Path,
    ) -> Result<(), String> {
        if self.detection_model.is_some() && self.embedding_model.is_some() {
            return Ok(());
        }
        if !detection_model_path.exists() {
            return Err(format!(
                "Detection model not found at {:?}",
                detection_model_path
            ));
        }
        if !embedding_model_path.exists() {
            return Err(format!(
                "Embedding model not found at {:?}",
                embedding_model_path
            ));
        }

        // Load both sessions before committing either to `self`, so a partial
        // load failure never leaves `detection_model` set without `embedding_model`.
        let (det_session, det_fixed_640) = Self::load_detection_session(detection_model_path)?;

        // Load Embedding Model (MobileFaceNet — fixed 112x112 spatial input).
        // On Windows DirectML, `w600k_mbf.onnx` binds a static batch=1 Conv_0 kernel
        // (~1,500+ faces/s at batch=1), so skip the batch=2 probe to avoid noisy DML logs.
        let (mut emb_session, emb_used_hw) =
            Self::load_session(embedding_model_path, "face embedding", true)?;
        let supports_batch = if cfg!(target_os = "windows") && emb_used_hw {
            false
        } else {
            Self::probe_embedding_batch(&mut emb_session)
        };
        println!(
            "AI face embedding batching: {}",
            if supports_batch { "enabled (up to 32)" } else { "batch=1" }
        );
        self.detection_model = Some(det_session);
        self.detection_fixed_640 = det_fixed_640;
        self.embedding_model = Some(emb_session);
        self.embedding_supports_batch = supports_batch;

        Ok(())
    }

    fn load_detection_session(path: &std::path::Path) -> Result<(Session, bool), String> {
        #[cfg(target_os = "windows")]
        {
            if let Ok(mut hw_session) = Self::try_load_hw_session(path, "face detection") {
                if Self::probe_detection_fixed_640(&mut hw_session) {
                    println!("AI face detection verified on DirectML (fixed 640x640)");
                    return Ok((hw_session, true));
                }
                eprintln!(
                    "DirectML face detection probe failed; falling back to CPU execution"
                );
            }
        }
        let (cpu_session, _) = Self::load_session(path, "face detection", false)?;
        Ok((cpu_session, false))
    }

    #[cfg(target_os = "windows")]
    fn probe_detection_fixed_640(session: &mut Session) -> bool {
        let size = FACE_DET_FIXED_SIZE as usize;
        let Ok(arr) = Array4::from_shape_vec((1, 3, size, size), vec![0.0f32; 3 * size * size])
        else {
            return false;
        };
        let Ok(val) = Value::from_array(arr) else {
            return false;
        };
        let Ok(outputs) = session.run(inputs!["input.1" => val]) else {
            return false;
        };
        if outputs.len() < 6 {
            return false;
        }
        let expected = [12800usize, 3200, 800];
        for (i, &exp) in expected.iter().enumerate() {
            let Ok((_, scores)) = outputs[i].try_extract_tensor::<f32>() else {
                return false;
            };
            let Ok((_, boxes)) = outputs[i + 3].try_extract_tensor::<f32>() else {
                return false;
            };
            if scores.len() < exp || boxes.len() < exp * 4 {
                return false;
            }
        }
        true
    }

    fn probe_embedding_batch(session: &mut Session) -> bool {
        let Ok(arr) = Array4::from_shape_vec(
            (2, 3, FACE_EMBED_SIZE as usize, FACE_EMBED_SIZE as usize),
            vec![0.0f32; 2 * FACE_EMBED_FLOATS],
        ) else {
            return false;
        };
        let Ok(val) = Value::from_array(arr) else {
            return false;
        };
        let Ok(outputs) = session.run(inputs!["input.1" => val]) else {
            return false;
        };
        if outputs.len() == 0 {
            return false;
        }
        let Ok((_, data)) = outputs[0].try_extract_tensor::<f32>() else {
            return false;
        };
        data.len() == 2 * FACE_EMBED_DIM
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn try_load_hw_session(path: &std::path::Path, model_name: &str) -> Result<Session, String> {
        let intra = face_cpu_intra_threads();
        #[cfg(target_os = "macos")]
        {
            let hw_result = Session::builder()
                .and_then(|b| b.with_optimization_level(GraphOptimizationLevel::Level3))
                .and_then(|b| b.with_intra_threads(intra))
                .and_then(|b| {
                    b.with_execution_providers([
                        ort::execution_providers::CoreMLExecutionProvider::default()
                            .with_model_format(
                                ort::execution_providers::coreml::CoreMLModelFormat::MLProgram,
                            )
                            .with_compute_units(
                                ort::execution_providers::coreml::CoreMLComputeUnits::All,
                            )
                            .build()
                            .error_on_failure(),
                    ])
                })
                .and_then(|b| b.commit_from_file(path));
            match hw_result {
                Ok(session) => {
                    println!("AI {} model loaded with CoreML acceleration", model_name);
                    Ok(session)
                }
                Err(error) => {
                    eprintln!(
                        "CoreML {} model load failed, falling back to CPU: {}",
                        model_name, error
                    );
                    Err(error.to_string())
                }
            }
        }

        #[cfg(target_os = "windows")]
        {
            let hw_result = Session::builder()
                .and_then(|b| b.with_optimization_level(GraphOptimizationLevel::Level1))
                .and_then(|b| b.with_intra_threads(intra))
                .and_then(|b| b.with_memory_pattern(false))
                .and_then(|b| {
                    b.with_execution_providers([
                        ort::execution_providers::DirectMLExecutionProvider::default()
                            .build()
                            .error_on_failure(),
                    ])
                })
                .and_then(|b| b.commit_from_file(path));
            match hw_result {
                Ok(session) => {
                    println!("AI {} model loaded with DirectML acceleration", model_name);
                    Ok(session)
                }
                Err(error) => {
                    eprintln!(
                        "DirectML {} model load failed, falling back to CPU: {}",
                        model_name, error
                    );
                    Err(error.to_string())
                }
            }
        }
    }

    fn load_session(
        path: &std::path::Path,
        model_name: &str,
        use_hw_accel: bool,
    ) -> Result<(Session, bool), String> {
        let _ = use_hw_accel;
        if use_hw_accel {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            if let Ok(session) = Self::try_load_hw_session(path, model_name) {
                return Ok((session, true));
            }
        }

        let intra = face_cpu_intra_threads();
        let session = Session::builder()
            .map_err(|e| e.to_string())?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| e.to_string())?
            .with_intra_threads(intra)
            .map_err(|e| e.to_string())?
            .commit_from_file(path)
            .map_err(|e| format!("Failed to load {} model: {}", model_name, e))?;
        Ok((session, false))
    }

    pub fn is_loaded(&self) -> bool {
        self.detection_model.is_some() && self.embedding_model.is_some()
    }

    pub fn uses_fixed_640_detection(&self) -> bool {
        self.detection_fixed_640
    }

    /// Run SCRFD face detection on a pre-decoded, pre-resized tensor (consuming the
    /// tensor to avoid copying ~4.9 MB per frame).
    fn detect_faces_prepared(
        &mut self,
        tensor: Array4<f32>,
        orig_w: u32,
        orig_h: u32,
        new_w: u32,
        new_h: u32,
        target_size: u32,
    ) -> Result<Vec<FaceBox>, String> {
        let input_value = Value::from_array(tensor).map_err(|e| e.to_string())?;
        let anchors_by_stride = get_or_build_anchors(target_size);

        let inv_scale_x = orig_w as f32 / new_w as f32;
        let inv_scale_y = orig_h as f32 / new_h as f32;

        // Use block scope to ensure outputs is dropped before calling nms.
        let faces = {
            let outputs = self
                .detection_model
                .as_mut()
                .unwrap()
                .run(inputs!["input.1" => input_value])
                .map_err(|e| format!("Detection inference error: {}", e))?;

            let mut all_detections = Vec::new();
            let strides = [8u32, 16, 32];
            let indices = [
                (0, 3, 6), // Stride 8
                (1, 4, 7), // Stride 16
                (2, 5, 8), // Stride 32
            ];
            let confidence_threshold = 0.5f32;

            if outputs.len() < 6 {
                return Err(format!(
                    "Unexpected face detection model outputs count: {}",
                    outputs.len()
                ));
            }
            for (i, &stride) in strides.iter().enumerate() {
                let (score_idx, box_idx, _) = indices[i];
                let (_, scores_data) = outputs[score_idx]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| format!("Failed stride {} scores: {}", stride, e))?;
                let (_, boxes_data) = outputs[box_idx]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| format!("Failed stride {} boxes: {}", stride, e))?;

                let anchors = &anchors_by_stride[i];
                let stride_f = stride as f32;
                let count = anchors.len().min(scores_data.len()).min(boxes_data.len() / 4);

                for j in 0..count {
                    let score = scores_data[j];
                    if score < confidence_threshold {
                        continue;
                    }
                    let anchor = anchors[j];
                    let b_off = j * 4;
                    let x1 = anchor.cx - boxes_data[b_off] * stride_f;
                    let y1 = anchor.cy - boxes_data[b_off + 1] * stride_f;
                    let x2 = anchor.cx + boxes_data[b_off + 2] * stride_f;
                    let y2 = anchor.cy + boxes_data[b_off + 3] * stride_f;

                    let original_x1 = x1 * inv_scale_x;
                    let original_y1 = y1 * inv_scale_y;
                    let original_x2 = x2 * inv_scale_x;
                    let original_y2 = y2 * inv_scale_y;

                    all_detections.push(FaceBox {
                        x: original_x1,
                        y: original_y1,
                        width: original_x2 - original_x1,
                        height: original_y2 - original_y1,
                        confidence: score,
                        landmarks: None,
                    });
                }
            }

            all_detections
        };

        Ok(self.nms(faces, 0.4))
    }

    /// Run MobileFaceNet embeddings on a contiguous batch of `count` 112x112 CHW face crops.
    fn embed_face_batch(
        &mut self,
        flat_chw: &[f32],
        count: usize,
    ) -> Result<Vec<Result<Vec<f32>, String>>, String> {
        if count == 0 {
            return Ok(Vec::new());
        }
        if flat_chw.len() < count * FACE_EMBED_FLOATS {
            return Err("Face embedding batch buffer too short".to_string());
        }

        let mut results = Vec::with_capacity(count);
        let chunk_size = if self.embedding_supports_batch {
            FACE_EMBED_BATCH_SIZE
        } else {
            1
        };

        let mut offset = 0usize;
        while offset < count {
            let n = (count - offset).min(chunk_size);
            let slice = &flat_chw[offset * FACE_EMBED_FLOATS..(offset + n) * FACE_EMBED_FLOATS];
            let arr = Array4::from_shape_vec(
                (n, 3, FACE_EMBED_SIZE as usize, FACE_EMBED_SIZE as usize),
                slice.to_vec(),
            )
            .map_err(|e| e.to_string())?;
            let input_value = Value::from_array(arr).map_err(|e| e.to_string())?;

            let outputs = self
                .embedding_model
                .as_mut()
                .unwrap()
                .run(inputs!["input.1" => input_value])
                .map_err(|e| format!("Embedding inference error: {}", e))?;

            if outputs.len() == 0 {
                return Err("Face embedding model returned no outputs".to_string());
            }
            let (_, embedding_data) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("Failed to extract embedding: {}", e))?;

            if embedding_data.len() % n != 0 || embedding_data.is_empty() {
                return Err(format!(
                    "Unexpected face embedding output length {} for batch {}",
                    embedding_data.len(),
                    n
                ));
            }
            let dim = embedding_data.len() / n;
            for idx in 0..n {
                let raw = &embedding_data[idx * dim..(idx + 1) * dim];
                let norm: f32 = raw.iter().map(|x| x * x).sum::<f32>().sqrt();
                if !norm.is_finite() || norm <= f32::EPSILON {
                    results.push(Err("Invalid face embedding norm".to_string()));
                } else {
                    let inv = 1.0 / norm;
                    results.push(Ok(raw.iter().map(|x| x * inv).collect()));
                }
            }
            offset += n;
        }
        Ok(results)
    }

    /// Compute cosine similarity between two embeddings
    #[allow(dead_code)]
    pub fn compare_faces(emb1: &[f32], emb2: &[f32]) -> f32 {
        if emb1.len() != emb2.len() {
            return 0.0;
        }
        emb1.iter().zip(emb2.iter()).map(|(a, b)| a * b).sum()
    }

    /// Process image: detect all faces and get embeddings
    #[allow(dead_code)]
    pub fn process_image(
        &mut self,
        image_path: &str,
    ) -> Result<(Vec<FaceData>, (u32, u32)), String> {
        let (rgb, w, h) = decode_path_to_rgb8(image_path)?;
        self.process_rgb8(rgb, w, h)
    }

    #[allow(dead_code)]
    pub fn process_image_from_bytes(
        &mut self,
        image_bytes: &[u8],
    ) -> Result<(Vec<FaceData>, (u32, u32)), String> {
        let (rgb, w, h) = decode_bytes_to_rgb8(image_bytes)?;
        self.process_rgb8(rgb, w, h)
    }

    #[allow(dead_code)]
    fn process_rgb8(
        &mut self,
        rgb: Vec<u8>,
        w: u32,
        h: u32,
    ) -> Result<(Vec<FaceData>, (u32, u32)), String> {
        let Some(prepared) =
            prepare_detection_input_from_rgb8(rgb, w, h, self.detection_fixed_640)?
        else {
            return Ok((Vec::new(), (w, h)));
        };
        let PreparedDetectionInput {
            rgb,
            orig_w,
            orig_h,
            new_w,
            new_h,
            target_size,
            tensor,
        } = prepared;
        let faces = self.detect_faces_prepared(tensor, orig_w, orig_h, new_w, new_h, target_size)?;
        let mut kept: Vec<(FaceBox, f32)> = Vec::new();
        let mut crop_buf = Vec::new();
        for face in faces {
            if face.confidence < t_common::MIN_CONFIDENCE {
                continue;
            }
            let blur_score = calculate_blur_score_rgb8(&rgb, orig_w, orig_h, &face);
            if blur_score < t_common::MIN_BLUR_SCORE {
                continue;
            }
            let start = crop_buf.len();
            crop_buf.resize(start + FACE_EMBED_FLOATS, 0.0);
            if crop_face_to_chw_112(&rgb, orig_w, orig_h, &face, &mut crop_buf[start..]).is_ok() {
                kept.push((face, blur_score));
            } else {
                crop_buf.truncate(start);
            }
        }
        let embeddings = self.embed_face_batch(&crop_buf, kept.len())?;
        let mut results = Vec::with_capacity(kept.len());
        for ((bbox, blur_score), emb_res) in kept.into_iter().zip(embeddings) {
            if let Ok(embedding) = emb_res {
                results.push(FaceData {
                    bbox,
                    embedding,
                    blur_score,
                });
            }
        }
        Ok((results, (w, h)))
    }

    /// Quality score used to choose covers and representative samples:
    /// 0.4 * confidence + 0.3 * sharpness + 0.3 * face size, each normalized.
    pub(crate) fn quality_score(confidence: f32, blur_score: f32, face_min_side: f32) -> f32 {
        let sharpness =
            (blur_score / t_common::QUALITY_BLUR_SCORE_NORM).clamp(0.0, 1.0);
        let size = (face_min_side / t_common::QUALITY_FACE_SIDE_NORM).clamp(0.0, 1.0);
        t_common::QUALITY_CONFIDENCE_WEIGHT * confidence.clamp(0.0, 1.0)
            + t_common::QUALITY_SHARPNESS_WEIGHT * sharpness
            + t_common::QUALITY_SIZE_WEIGHT * size
    }

    /// Non-maximum suppression
    fn nms(&self, mut boxes: Vec<FaceBox>, iou_threshold: f32) -> Vec<FaceBox> {
        boxes.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));

        let mut keep = Vec::new();
        let mut suppressed = vec![false; boxes.len()];

        for i in 0..boxes.len() {
            if suppressed[i] {
                continue;
            }
            keep.push(boxes[i].clone());

            for j in (i + 1)..boxes.len() {
                if suppressed[j] {
                    continue;
                }
                if self.iou(&boxes[i], &boxes[j]) > iou_threshold {
                    suppressed[j] = true;
                }
            }
        }

        keep
    }

    /// Intersection over Union
    fn iou(&self, a: &FaceBox, b: &FaceBox) -> f32 {
        let x1 = a.x.max(b.x);
        let y1 = a.y.max(b.y);
        let x2 = (a.x + a.width).min(b.x + b.width);
        let y2 = (a.y + a.height).min(b.y + b.height);

        if x2 <= x1 || y2 <= y1 {
            return 0.0;
        }

        let inter_area = (x2 - x1) * (y2 - y1);
        let a_area = a.width * a.height;
        let b_area = b.width * b.height;

        inter_area / (a_area + b_area - inter_area)
    }
}

#[derive(Clone)]
pub struct FaceState(pub std::sync::Arc<Mutex<FaceEngine>>);

fn prepare_chunk_items(
    chunk: &[t_sqlite::UnprocessedImageFile],
    thumbs: &HashMap<i64, t_sqlite::AThumb>,
    album_accessible: &Arc<Mutex<HashMap<i64, bool>>>,
    fixed_640: bool,
) -> Vec<PreparedItemOutcome> {
    let workers = face_prep_worker_count(chunk.len());
    let mut outcomes: Vec<Option<PreparedItemOutcome>> = (0..chunk.len()).map(|_| None).collect();

    let process_one = |item: &t_sqlite::UnprocessedImageFile| -> PreparedItemOutcome {
        let presence = {
            // Fast single-stat check for regular files; symlinks and errors fall back
            // to `inspect_album_file` so targets and album accessibility are verified.
            match std::fs::symlink_metadata(&item.file_path) {
                Ok(meta) if meta.is_file() => t_sqlite::AlbumFilePresence::Present(meta),
                _ => {
                    let mut guard = album_accessible.lock().unwrap_or_else(|e| e.into_inner());
                    t_sqlite::inspect_album_file(
                        &mut guard,
                        item.album_id,
                        &item.album_path,
                        &item.file_path,
                    )
                }
            }
        };

        let meta = match presence {
            t_sqlite::AlbumFilePresence::Present(meta) => meta,
            t_sqlite::AlbumFilePresence::MissingInAccessibleAlbum => {
                return PreparedItemOutcome::MarkSkipped {
                    file_id: item.file_id,
                };
            }
            t_sqlite::AlbumFilePresence::AlbumOffline
            | t_sqlite::AlbumFilePresence::TransientError => {
                return PreparedItemOutcome::LeaveUnprocessed;
            }
        };

        // Reuse the already-fetched Metadata for thumbnail staleness (eliminates 2nd stat!).
        let valid_thumb_bytes = thumbs.get(&item.file_id).and_then(|thumb| {
            let data = thumb.thumb_data.as_deref()?;
            if thumb.is_stale_with_metadata(&meta) {
                None
            } else {
                Some(data)
            }
        });

        // Reading an online-only original would download it; retry once it is local.
        if valid_thumb_bytes.is_none() && crate::t_utils::is_cloud_only(&meta) {
            return PreparedItemOutcome::LeaveUnprocessed;
        }

        let decoded = if let Some(bytes) = valid_thumb_bytes {
            match decode_bytes_to_rgb8(bytes) {
                Ok(res) => Ok((res, true)),
                Err(_) => {
                    if !crate::t_utils::content_readable(&item.file_path) {
                        Err(false)
                    } else {
                        decode_path_to_rgb8(&item.file_path)
                            .map(|res| (res, false))
                            .map_err(|_| true)
                    }
                }
            }
        } else if !crate::t_utils::content_readable(&item.file_path) {
            Err(false)
        } else {
            decode_path_to_rgb8(&item.file_path)
                .map(|res| (res, false))
                .map_err(|_| true)
        };

        match decoded {
            Ok(((rgb, proc_w, proc_h), used_thumb)) => {
                match prepare_detection_input_from_rgb8(rgb, proc_w, proc_h, fixed_640) {
                    Ok(Some(input)) => PreparedItemOutcome::Ready {
                        file_id: item.file_id,
                        orig_width: item.width,
                        orig_height: item.height,
                        used_thumb,
                        input,
                    },
                    Ok(None) | Err(_) => PreparedItemOutcome::MarkSkipped {
                        file_id: item.file_id,
                    },
                }
            }
            Err(true) => PreparedItemOutcome::MarkSkipped {
                file_id: item.file_id,
            },
            Err(false) => PreparedItemOutcome::LeaveUnprocessed,
        }
    };

    if workers <= 1 || chunk.len() <= 2 {
        for (idx, item) in chunk.iter().enumerate() {
            outcomes[idx] = Some(process_one(item));
        }
    } else {
        let step = chunk.len().div_ceil(workers);
        std::thread::scope(|s| {
            for (in_slice, out_slice) in chunk.chunks(step).zip(outcomes.chunks_mut(step)) {
                s.spawn(move || {
                    for (item, slot) in in_slice.iter().zip(out_slice.iter_mut()) {
                        *slot = Some(process_one(item));
                    }
                });
            }
        });
    }

    outcomes
        .into_iter()
        .map(|o| o.unwrap_or(PreparedItemOutcome::LeaveUnprocessed))
        .collect()
}

pub fn run_face_indexing(
    app_handle: AppHandle,
    face_state: FaceState,
    cancel_token_struct: FaceIndexCancellation,
    status_token_struct: FaceIndexingStatus,
    progress_token_struct: FaceIndexProgressState,
    cluster_epsilon: Option<f32>,
) -> Result<(), String> {
    let cancel_token = cancel_token_struct.0.clone();
    let status_token = status_token_struct.0.clone();
    let progress_token = progress_token_struct.0.clone();
    let epsilon = cluster_epsilon.unwrap_or(t_common::CLUSTER_DISTANCE_THRESHOLD);

    let scan_library_id = crate::t_config::current_library_id()?;

    // Check if already running
    {
        let mut running = status_token.lock().unwrap_or_else(|e| e.into_inner());
        if *running {
            return Err("Face indexing is already running".to_string());
        }
        *running = true;
    }

    // Reset cancellation flag
    *cancel_token.lock().unwrap_or_else(|e| e.into_inner()) = false;

    // Reset progress
    {
        let mut progress = progress_token.lock().unwrap_or_else(|e| e.into_inner());
        progress.current = 0;
        progress.total = 0;
        progress.faces_found = 0;
        progress.phase = "indexing".to_string();
    }

    struct FaceStatusGuard(Arc<Mutex<bool>>);
    impl Drop for FaceStatusGuard {
        fn drop(&mut self) {
            let mut running = self.0.lock().unwrap_or_else(|e| e.into_inner());
            *running = false;
        }
    }

    // Run heavy model load, decode, ONNX inference, SQLite batch writes, and clustering
    // off the Tokio async executor pool so foreground IPC remains responsive.
    tauri::async_runtime::spawn_blocking(move || {
        let _status_guard = FaceStatusGuard(status_token.clone());
        let face_scan_start = std::time::Instant::now();
        let is_cancelled_or_switched = || {
            *cancel_token.lock().unwrap_or_else(|e| e.into_inner())
                || crate::t_config::current_library_id().ok().as_deref()
                    != Some(scan_library_id.as_str())
        };

        // 1. Load models if not already loaded
        let detection_fixed_640 = {
            let mut engine = face_state.0.lock().unwrap_or_else(|e| e.into_inner());
            if !engine.is_loaded() {
                if let Err(e) = engine.load_models(&app_handle) {
                    eprintln!("Failed to load face models: {}", e);
                    let _ = app_handle.emit(
                        "face_index_finished",
                        serde_json::json!({
                            "total_faces": 0,
                            "total_persons": 0,
                            "cancelled": false,
                            "error": e.to_string()
                        }),
                    );
                    return;
                }
            }
            engine.uses_fixed_640_detection()
        };

        // 1b. Validate existing faces and reconcile people before scanning new files
        match crate::t_cmds::with_current_library(&scan_library_id, || {
            t_sqlite::Face::reconcile_existing_faces_cancellable(&is_cancelled_or_switched)
        }) {
            Ok(true) => {
                let _ = app_handle.emit("people-changed", ());
            }
            Ok(false) => {}
            Err(e) => {
                eprintln!("Failed to reconcile existing faces: {}", e);
            }
        }

        if is_cancelled_or_switched() {
            let _ = app_handle.emit(
                "face_index_finished",
                serde_json::json!({
                    "total_faces": 0,
                    "total_persons": 0,
                    "cancelled": true
                }),
            );
            return;
        }

        // 2. Preparation (Get files and stats scoped to the original library)
        let (processed_count, existing_faces_count, files) =
            match crate::t_cmds::with_current_library(&scan_library_id, || {
                let stats = t_sqlite::Face::get_stats().unwrap_or_else(|e| {
                    eprintln!("Failed to get stats: {}", e);
                    (0, 0)
                });
                let files = t_sqlite::Face::get_unprocessed_image_files()?;
                Ok((stats.0, stats.1, files))
            }) {
                Ok(res) => res,
                Err(_) if is_cancelled_or_switched() => {
                    let _ = app_handle.emit(
                        "face_index_finished",
                        serde_json::json!({
                            "total_faces": 0,
                            "total_persons": 0,
                            "cancelled": true
                        }),
                    );
                    return;
                }
                Err(e) => {
                    eprintln!("Failed to get unprocessed files: {}", e);
                    let _ = app_handle.emit(
                        "face_index_finished",
                        serde_json::json!({
                            "total_faces": 0,
                            "total_persons": 0,
                            "cancelled": false,
                            "error": e
                        }),
                    );
                    return;
                }
            };

        let total_files = processed_count + files.len();
        let mut total_faces = existing_faces_count;
        let mut current = processed_count;
        let index_start = std::time::Instant::now();
        let initial_processed = processed_count;

        {
            let mut progress = progress_token.lock().unwrap_or_else(|e| e.into_inner());
            progress.total = total_files;
            progress.current = current;
            progress.faces_found = total_faces;
            progress.phase = "indexing".to_string();
        }

        // 3. Double-Buffered Pipelined Image Processing Loop
        let mut cancelled = false;
        if !files.is_empty() {
            let _ = app_handle.emit(
                "face_index_progress",
                serde_json::json!({
                    "current": current,
                    "total": total_files,
                    "faces_found": total_faces,
                    "phase": "indexing"
                }),
            );

            if is_cancelled_or_switched() {
                let _ = app_handle.emit(
                    "face_index_finished",
                    serde_json::json!({
                        "total_faces": total_faces,
                        "total_persons": 0,
                        "cancelled": true
                    }),
                );
                return;
            }

            let mut db_conn =
                match crate::t_cmds::with_current_library(&scan_library_id, t_sqlite::open_conn) {
                    Ok(conn) => conn,
                    Err(_) if is_cancelled_or_switched() => {
                        let _ = app_handle.emit(
                            "face_index_finished",
                            serde_json::json!({
                                "total_faces": total_faces,
                                "total_persons": 0,
                                "cancelled": true
                            }),
                        );
                        return;
                    }
                    Err(e) => {
                        eprintln!("Failed to open DB connection for face indexing: {}", e);
                        let _ = app_handle.emit(
                            "face_index_finished",
                            serde_json::json!({
                                "total_faces": 0,
                                "total_persons": 0,
                                "cancelled": false,
                                "error": e
                            }),
                        );
                        return;
                    }
                };

            // Bounded channel (depth 2) overlaps batch thumbnail fetch + parallel JPEG decode/SIMD
            // preprocessing for chunk N+1 while chunk N runs ONNX inference and SQLite commit.
            let (tx, rx) = mpsc::sync_channel::<Vec<PreparedItemOutcome>>(2);
            let producer_cancel = cancel_token.clone();
            let producer_lib = scan_library_id.clone();
            let stop_producer = Arc::new(AtomicBool::new(false));
            let producer_stop = Arc::clone(&stop_producer);

            std::thread::scope(|scope| {
                let producer_files = &files;
                let _producer = scope.spawn(move || {
                    let album_accessible = Arc::new(Mutex::new(HashMap::<i64, bool>::new()));
                    for chunk in producer_files.chunks(FACE_INDEX_CHUNK_SIZE) {
                        if producer_stop.load(Ordering::Acquire)
                            || *producer_cancel.lock().unwrap_or_else(|e| e.into_inner())
                            || crate::t_config::current_library_id().ok().as_deref()
                                != Some(producer_lib.as_str())
                        {
                            break;
                        }
                        let file_ids: Vec<i64> = chunk.iter().map(|item| item.file_id).collect();
                        let thumbs = crate::t_cmds::with_current_library(&producer_lib, || {
                            t_sqlite::AThumb::fetch_many_raw_for_library(&file_ids, &producer_lib)
                        })
                        .unwrap_or_default();

                        if producer_stop.load(Ordering::Acquire)
                            || *producer_cancel.lock().unwrap_or_else(|e| e.into_inner())
                            || crate::t_config::current_library_id().ok().as_deref()
                                != Some(producer_lib.as_str())
                        {
                            break;
                        }

                        let prepared =
                            prepare_chunk_items(chunk, &thumbs, &album_accessible, detection_fixed_640);
                        if producer_stop.load(Ordering::Acquire) || tx.send(prepared).is_err() {
                            break;
                        }
                    }
                });

                let mut last_progress_emit = std::time::Instant::now();
                let mut next_log_milestone = 100usize;

                struct PendingFaceCrop {
                    file_id: i64,
                    scaled_bbox: FaceBox,
                    blur_score: f32,
                }

                for chunk_outcomes in rx {
                    if is_cancelled_or_switched() {
                        cancelled = true;
                        stop_producer.store(true, Ordering::Release);
                        break;
                    }

                    // Per-chunk DB write accumulators (flushed in ONE SQLite transaction).
                    let mut scanned_statuses: Vec<(i64, i32)> =
                        Vec::with_capacity(chunk_outcomes.len());
                    let mut pending_crops: Vec<PendingFaceCrop> = Vec::new();
                    let mut crop_tensors: Vec<f32> = Vec::new();
                    let mut ready_file_ids_with_faces: std::collections::HashSet<i64> =
                        std::collections::HashSet::new();

                    // Run detection + batched face embedding under a single engine lock per chunk.
                    let embeddings_res = {
                        let mut engine = face_state.0.lock().unwrap_or_else(|e| e.into_inner());
                        for outcome in chunk_outcomes {
                            if is_cancelled_or_switched() {
                                cancelled = true;
                                break;
                            }
                            current += 1;
                            match outcome {
                                PreparedItemOutcome::LeaveUnprocessed => {}
                                PreparedItemOutcome::MarkSkipped { file_id } => {
                                    scanned_statuses.push((file_id, 2));
                                }
                                PreparedItemOutcome::Ready {
                                    file_id,
                                    orig_width,
                                    orig_height,
                                    used_thumb,
                                    input,
                                } => {
                                    let PreparedDetectionInput {
                                        rgb,
                                        orig_w,
                                        orig_h,
                                        new_w,
                                        new_h,
                                        target_size,
                                        tensor,
                                    } = input;
                                    match engine.detect_faces_prepared(
                                        tensor,
                                        orig_w,
                                        orig_h,
                                        new_w,
                                        new_h,
                                        target_size,
                                    ) {
                                        Ok(faces) => {
                                            let scale_x = if orig_width > 0
                                                && orig_w > 0
                                                && (used_thumb || orig_w as i64 != orig_width)
                                            {
                                                orig_width as f32 / orig_w as f32
                                            } else {
                                                1.0
                                            };
                                            let scale_y = if orig_height > 0
                                                && orig_h > 0
                                                && (used_thumb || orig_h as i64 != orig_height)
                                            {
                                                orig_height as f32 / orig_h as f32
                                            } else {
                                                1.0
                                            };

                                            let mut file_kept = 0usize;
                                            for face in faces {
                                                if face.confidence < t_common::MIN_CONFIDENCE {
                                                    continue;
                                                }
                                                let blur_score = calculate_blur_score_rgb8(
                                                    &rgb,
                                                    orig_w,
                                                    orig_h,
                                                    &face,
                                                );
                                                if blur_score < t_common::MIN_BLUR_SCORE {
                                                    continue;
                                                }
                                                let start = crop_tensors.len();
                                                crop_tensors.resize(start + FACE_EMBED_FLOATS, 0.0);
                                                if crop_face_to_chw_112(
                                                    &rgb,
                                                    orig_w,
                                                    orig_h,
                                                    &face,
                                                    &mut crop_tensors[start..],
                                                )
                                                .is_ok()
                                                {
                                                    let mut scaled = face;
                                                    scaled.x *= scale_x;
                                                    scaled.y *= scale_y;
                                                    scaled.width *= scale_x;
                                                    scaled.height *= scale_y;
                                                    pending_crops.push(PendingFaceCrop {
                                                        file_id,
                                                        scaled_bbox: scaled,
                                                        blur_score,
                                                    });
                                                    file_kept += 1;
                                                } else {
                                                    crop_tensors.truncate(start);
                                                }
                                            }

                                            if file_kept > 0 {
                                                ready_file_ids_with_faces.insert(file_id);
                                            } else {
                                                scanned_statuses.push((file_id, 2));
                                            }
                                        }
                                        Err(e) => {
                                            eprintln!(
                                                "Failed to run face detection for file {}: {}",
                                                file_id, e
                                            );
                                            scanned_statuses.push((file_id, 2));
                                        }
                                    }
                                }
                            }
                        }

                        if cancelled || pending_crops.is_empty() {
                            Ok(Vec::new())
                        } else {
                            engine.embed_face_batch(&crop_tensors, pending_crops.len())
                        }
                    };

                    if cancelled || is_cancelled_or_switched() {
                        cancelled = true;
                        stop_producer.store(true, Ordering::Release);
                        break;
                    }

                    // Pair embeddings with crops and determine final status per file.
                    let mut faces_to_insert: Vec<(i64, String, Vec<f32>, f32)> = Vec::new();
                    let mut files_with_embedded_faces: std::collections::HashSet<i64> =
                        std::collections::HashSet::new();

                    match embeddings_res {
                        Ok(embeddings) => {
                            for (crop, emb_res) in pending_crops.into_iter().zip(embeddings) {
                                if let Ok(embedding) = emb_res {
                                    let bbox_json = serde_json::json!({
                                        "x": crop.scaled_bbox.x,
                                        "y": crop.scaled_bbox.y,
                                        "width": crop.scaled_bbox.width,
                                        "height": crop.scaled_bbox.height,
                                        "confidence": crop.scaled_bbox.confidence,
                                    })
                                    .to_string();
                                    let quality_score = FaceEngine::quality_score(
                                        crop.scaled_bbox.confidence,
                                        crop.blur_score,
                                        crop.scaled_bbox.width.min(crop.scaled_bbox.height),
                                    );
                                    files_with_embedded_faces.insert(crop.file_id);
                                    faces_to_insert.push((
                                        crop.file_id,
                                        bbox_json,
                                        embedding,
                                        quality_score,
                                    ));
                                }
                            }
                        }
                        Err(e) => {
                            eprintln!("Batch face embedding failed: {}", e);
                        }
                    }

                    for file_id in ready_file_ids_with_faces {
                        let status = if files_with_embedded_faces.contains(&file_id) {
                            1
                        } else {
                            2
                        };
                        scanned_statuses.push((file_id, status));
                    }

                    // Single batched SQLite transaction per chunk (instead of 1-3 autocommits per file).
                    if !scanned_statuses.is_empty() || !faces_to_insert.is_empty() {
                        match db_conn.transaction() {
                            Ok(tx_db) => {
                                let mut chunk_added = 0usize;
                                {
                                    for (file_id, status) in &scanned_statuses {
                                        if let Err(e) = t_sqlite::Face::mark_scanned_with_conn(
                                            &tx_db,
                                            *file_id,
                                            *status,
                                        ) {
                                            eprintln!(
                                                "Failed to mark file {} as scanned: {}",
                                                file_id, e
                                            );
                                        }
                                    }
                                    for (file_id, bbox_json, embedding, quality_score) in
                                        &faces_to_insert
                                    {
                                        match t_sqlite::Face::add_with_quality_on(
                                            &tx_db,
                                            *file_id,
                                            bbox_json,
                                            embedding,
                                            Some(*quality_score),
                                        ) {
                                            Ok(_) => chunk_added += 1,
                                            Err(e) => eprintln!("Failed to store face: {}", e),
                                        }
                                    }
                                }
                                if let Err(e) = tx_db.commit() {
                                    eprintln!("Failed to commit face indexing batch: {}", e);
                                } else {
                                    total_faces += chunk_added;
                                }
                            }
                            Err(e) => {
                                eprintln!("Failed to open face indexing transaction: {}", e);
                            }
                        }
                    }

                    // Emit progress (throttled to <= 10 Hz or on completion).
                    if current >= total_files
                        || last_progress_emit.elapsed() >= std::time::Duration::from_millis(100)
                    {
                        last_progress_emit = std::time::Instant::now();
                        {
                            let mut progress =
                                progress_token.lock().unwrap_or_else(|e| e.into_inner());
                            progress.current = current;
                            progress.faces_found = total_faces;
                        }
                        let _ = app_handle.emit(
                            "face_index_progress",
                            serde_json::json!({
                                "current": current,
                                "total": total_files,
                                "faces_found": total_faces,
                                "phase": "indexing"
                            }),
                        );
                    }

                    let session_done = current.saturating_sub(initial_processed);
                    if session_done >= next_log_milestone || current >= total_files {
                        while next_log_milestone <= session_done {
                            next_log_milestone += 100;
                        }
                        let elapsed = index_start.elapsed().as_secs_f64();
                        let rate = if elapsed > 0.0 {
                            session_done as f64 / elapsed
                        } else {
                            0.0
                        };
                        println!(
                            "[face-index] progress={}/{} faces={} elapsed={:.1}s ({:.1} img/s)",
                            current, total_files, total_faces, elapsed, rate
                        );
                    }

                    std::thread::yield_now();
                }
                stop_producer.store(true, Ordering::Release);
            });
        }

        if cancelled {
            let _ = app_handle.emit(
                "face_index_finished",
                serde_json::json!({
                    "total_faces": total_faces,
                    "total_persons": 0,
                    "cancelled": true
                }),
            );
            return;
        }

        // 4. Clustering
        {
            let mut progress = progress_token.lock().unwrap_or_else(|e| e.into_inner());
            progress.phase = "clustering".to_string();
        }

        let _ = app_handle.emit(
            "face_index_progress",
            serde_json::json!({
                "current": total_files,
                "total": total_files,
                "faces_found": total_faces,
                "phase": "clustering"
            }),
        );

        let detect_ms = face_scan_start.elapsed().as_millis() as u64;
        let cluster_start = std::time::Instant::now();
        let total_persons = match crate::t_cmds::with_current_library(&scan_library_id, || {
            t_cluster::cluster_faces(
                epsilon,
                |progress| {
                    let _ = app_handle.emit(
                        "cluster_progress",
                        serde_json::json!({
                            "phase": progress.phase,
                            "current": progress.current,
                            "total": progress.total,
                        }),
                    );
                },
                &is_cancelled_or_switched,
            )
        }) {
            Ok(count) => count,
            Err(e) => {
                eprintln!("Clustering failed: {}", e);
                0
            }
        };
        let cancelled_during_cluster = is_cancelled_or_switched();

        let cluster_ms = cluster_start.elapsed().as_millis() as u64;
        let total_ms = face_scan_start.elapsed().as_millis() as u64;
        let detect_secs = detect_ms as f64 / 1000.0;
        let rate_ips = if detect_secs > 0.0 {
            total_files as f64 / detect_secs
        } else {
            0.0
        };
        let status = if cancelled_during_cluster {
            "cancelled"
        } else {
            "complete"
        };
        crate::t_log::info(
            "perf",
            &format!(
                "face_scan status={} total_images={} faces_found={} persons={} detect_ms={} cluster_ms={} total_ms={} rate_ips={:.1}",
                status, total_files, total_faces, total_persons, detect_ms, cluster_ms, total_ms, rate_ips
            ),
        );

        // 5. Finished
        let _ = app_handle.emit(
            "face_index_finished",
            serde_json::json!({
                "total_faces": total_faces,
                "total_persons": total_persons,
                "cancelled": cancelled_during_cluster
            }),
        );
    });

    Ok(())
}

#[cfg(test)]
mod quality_score_tests {
    use super::*;

    #[test]
    fn quality_score_uses_confidence_sharpness_and_face_size() {
        let score = FaceEngine::quality_score(0.5, 250.0, 100.0);
        assert!((score - 0.5).abs() < 1e-6);
        // Sharpness and size are capped at 1.0 each.
        let best = FaceEngine::quality_score(1.0, 5_000.0, 5_000.0);
        assert!((best - 1.0).abs() < 1e-6);
        let low = FaceEngine::quality_score(0.0, 0.0, 0.0);
        assert_eq!(low, 0.0);
    }

    #[test]
    fn anchor_cache_matches_expected_scrfd_counts_and_reuses_arc() {
        let a640 = get_or_build_anchors(640);
        assert_eq!(a640[0].len(), 12800);
        assert_eq!(a640[1].len(), 3200);
        assert_eq!(a640[2].len(), 800);
        let a640_again = get_or_build_anchors(640);
        assert!(Arc::ptr_eq(&a640, &a640_again));

        let a512 = get_or_build_anchors(512);
        assert_eq!(a512[0].len(), 64 * 64 * 2);
        assert_eq!(a512[1].len(), 32 * 32 * 2);
        assert_eq!(a512[2].len(), 16 * 16 * 2);
    }

    #[test]
    fn lut_letterbox_and_blur_score_match_reference() {
        let w = 64u32;
        let h = 48u32;
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) * 3) as usize;
                // High-frequency checkerboard produces a clear positive Laplacian variance.
                let v = if (x + y) % 2 == 0 { 220u8 } else { 30u8 };
                rgb[off] = v;
                rgb[off + 1] = v.saturating_sub(10);
                rgb[off + 2] = v.saturating_add(10);
            }
        }
        let tensor = rgb8_to_chw_letterbox(&rgb, w, h, 64).unwrap();
        assert_eq!(tensor.shape(), &[1, 3, 64, 64]);
        let expected_r0 = (rgb[0] as f32 - 127.5) / 128.0;
        assert!((tensor[[0, 0, 0, 0]] - expected_r0).abs() < 1e-6);
        // Bottom letterbox padding region remains exact zero.
        assert_eq!(tensor[[0, 0, 60, 10]], 0.0);

        let sharp = calculate_blur_score_rgb8(
            &rgb,
            w,
            h,
            &FaceBox {
                x: 4.0,
                y: 4.0,
                width: 40.0,
                height: 36.0,
                confidence: 0.99,
                landmarks: None,
            },
        );
        assert!(sharp > 1000.0, "expected high Laplacian variance, got {sharp}");

        let flat = vec![128u8; (w * h * 3) as usize];
        let blurry = calculate_blur_score_rgb8(
            &flat,
            w,
            h,
            &FaceBox {
                x: 4.0,
                y: 4.0,
                width: 40.0,
                height: 36.0,
                confidence: 0.99,
                landmarks: None,
            },
        );
        assert!(blurry.abs() < 1e-6);

        let mut crop_chw = vec![0.0f32; FACE_EMBED_FLOATS];
        crop_face_to_chw_112(
            &rgb,
            w,
            h,
            &FaceBox {
                x: 10.0,
                y: 8.0,
                width: 30.0,
                height: 30.0,
                confidence: 0.95,
                landmarks: None,
            },
            &mut crop_chw,
        )
        .unwrap();
        assert!(crop_chw.iter().all(|v| v.is_finite() && *v >= -1.01 && *v <= 1.01));
    }

    /// On-demand benchmark comparing face detection & embedding throughput against
    /// bundled ONNX models (run when CPU/GPU are idle via `cargo test bench_face_pipeline -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn bench_face_pipeline_with_bundled_models() {
        let models_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/models");
        let det_path = models_dir.join(t_common::DETECTION_MODEL);
        let emb_path = models_dir.join(t_common::EMBEDDING_MODEL);
        if !det_path.exists() || !emb_path.exists() {
            println!("Skipping benchmark: bundled models not found");
            return;
        }
        let mut engine = FaceEngine::new();
        engine.load_models_from_paths(&det_path, &emb_path).unwrap();
        let fixed_640 = engine.uses_fixed_640_detection();

        // Synthesize 64 512x384 RGB frames.
        let sample_rgb = vec![128u8; 512 * 384 * 3];
        let mut prepared = Vec::with_capacity(64);
        let t_prep = std::time::Instant::now();
        for _ in 0..64 {
            prepared.push(
                prepare_detection_input_from_rgb8(sample_rgb.clone(), 512, 384, fixed_640)
                    .unwrap()
                    .unwrap(),
            );
        }
        let prep_ms = t_prep.elapsed().as_secs_f64() * 1000.0;

        // Warmup 1 frame.
        let warmup = prepare_detection_input_from_rgb8(sample_rgb.clone(), 512, 384, fixed_640)
            .unwrap()
            .unwrap();
        let _ = engine
            .detect_faces_prepared(
                warmup.tensor,
                warmup.orig_w,
                warmup.orig_h,
                warmup.new_w,
                warmup.new_h,
                warmup.target_size,
            )
            .unwrap();
        let t_det = std::time::Instant::now();
        for item in prepared {
            let _ = engine
                .detect_faces_prepared(
                    item.tensor,
                    item.orig_w,
                    item.orig_h,
                    item.new_w,
                    item.new_h,
                    item.target_size,
                )
                .unwrap();
        }
        let det_ms = t_det.elapsed().as_secs_f64() * 1000.0;

        // Benchmark batched MobileFaceNet embeddings (32 crops).
        let crops = vec![0.1f32; 32 * FACE_EMBED_FLOATS];
        let _ = engine.embed_face_batch(&crops, 32).unwrap();
        let t_emb = std::time::Instant::now();
        let embs = engine.embed_face_batch(&crops, 32).unwrap();
        let emb_ms = t_emb.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(embs.len(), 32);

        println!(
            "[face-bench] fixed_640={} prep_64={:.1}ms det_64={:.1}ms ({:.1} img/s) emb_32={:.1}ms ({:.1} faces/s)",
            fixed_640,
            prep_ms,
            det_ms,
            64_000.0 / det_ms.max(0.001),
            emb_ms,
            32_000.0 / emb_ms.max(0.001),
        );
    }
}
