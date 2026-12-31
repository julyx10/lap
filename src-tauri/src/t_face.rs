/**
 * Face Recognition module
 * Handles face detection (RetinaFace) and embedding (MobileFaceNet) using ONNX Runtime.
 */
use crate::{t_cluster, t_common, t_sqlite};
use image::DynamicImage;
use ndarray::Array;
use ort::{
    inputs,
    session::{Session, builder::GraphOptimizationLevel},
    value::Value,
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};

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

struct Anchor {
    cx: f32,
    cy: f32,
}

pub struct FaceEngine {
    detection_model: Option<Session>, // RetinaFace
    embedding_model: Option<Session>, // MobileFaceNet
}

impl FaceEngine {
    pub fn new() -> Self {
        Self {
            detection_model: None,
            embedding_model: None,
        }
    }

    pub fn load_models(&mut self, app: &AppHandle) -> Result<(), String> {
        if self.detection_model.is_some() {
            return Ok(());
        }

        // Resolve paths
        let resource_dir = app
            .path()
            .resolve("models", tauri::path::BaseDirectory::Resource)
            .map_err(|e| format!("Failed to resolve resource path: {}", e))?;

        let detection_model_path = resource_dir.join(t_common::DETECTION_MODEL);
        let embedding_model_path = resource_dir.join(t_common::EMBEDDING_MODEL);

        // Check if models exist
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

        // Load Detection Model (RetinaFace — dynamic output shapes, keep on CPU for compatibility)
        self.detection_model = Some(Self::load_session(&detection_model_path, "face detection", false)?);

        // Load Embedding Model (MobileFaceNet — fixed 112x112 input, safe for CoreML/DirectML)
        self.embedding_model = Some(Self::load_session(&embedding_model_path, "face embedding", true)?);

        Ok(())
    }

    fn load_session(
        path: &std::path::Path,
        model_name: &str,
        use_hw_accel: bool,
    ) -> Result<Session, String> {
        if use_hw_accel {
            #[cfg(target_os = "macos")]
            {
                let hw_result = Session::builder()
                    .and_then(|b| b.with_optimization_level(GraphOptimizationLevel::Level3))
                    .and_then(|b| b.with_intra_threads(4))
                    .and_then(|b| {
                        b.with_execution_providers([
                            ort::execution_providers::CoreMLExecutionProvider::default()
                                .with_model_format(
                                    ort::execution_providers::coreml::CoreMLModelFormat::MLProgram,
                                )
                                .with_compute_units(
                                    ort::execution_providers::coreml::CoreMLComputeUnits::All,
                                )
                                .build(),
                        ])
                    })
                    .and_then(|b| b.commit_from_file(path));
                match hw_result {
                    Ok(session) => {
                        println!("AI {} model loaded with CoreML acceleration", model_name);
                        return Ok(session);
                    }
                    Err(error) => {
                        eprintln!(
                            "CoreML {} model load failed, falling back to CPU: {}",
                            model_name, error
                        );
                    }
                }
            }

            #[cfg(target_os = "windows")]
            {
                let hw_result = Session::builder()
                    .and_then(|b| b.with_optimization_level(GraphOptimizationLevel::Level1))
                    .and_then(|b| b.with_intra_threads(4))
                    .and_then(|b| b.with_memory_pattern(false))
                    .and_then(|b| {
                        b.with_execution_providers([
                            ort::execution_providers::DirectMLExecutionProvider::default().build(),
                        ])
                    })
                    .and_then(|b| b.commit_from_file(path));
                match hw_result {
                    Ok(session) => {
                        println!("AI {} model loaded with DirectML acceleration", model_name);
                        return Ok(session);
                    }
                    Err(error) => {
                        eprintln!(
                            "DirectML {} model load failed, falling back to CPU: {}",
                            model_name, error
                        );
                    }
                }
            }
        }

        Session::builder()
            .map_err(|e| e.to_string())?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| e.to_string())?
            .with_intra_threads(4)
            .map_err(|e| e.to_string())?
            .commit_from_file(path)
            .map_err(|e| format!("Failed to load {} model: {}", model_name, e))
    }

    pub fn is_loaded(&self) -> bool {
        self.detection_model.is_some() && self.embedding_model.is_some()
    }

    /// Detect faces implementation (from DynamicImage)
    fn detect_faces(&mut self, img: &DynamicImage) -> Result<Vec<FaceBox>, String> {
        let original_width = img.width() as f32;
        let original_height = img.height() as f32;

        // SCRFD/RetinaFace expects input divisible by 32 (stride 32).
        // For small images (like thumbnails), use their native size rounded up.
        // For large images, downscale to 640px max dimension.
        let max_dim = original_width.max(original_height);
        if max_dim <= 0.0 || !max_dim.is_finite() {
            return Ok(Vec::new());
        }
        let target_size = if max_dim < 640.0 {
            (((max_dim as u32).saturating_add(31)) / 32).max(1) * 32
        } else {
            640
        };
        // Resize preserving aspect ratio (Letterbox)
        // Use max dimension to fit within target
        let scale = (target_size as f32) / original_width.max(original_height);
        // Use round() to minimize truncation error
        let new_w = (original_width * scale).round() as u32;
        let new_h = (original_height * scale).round() as u32;

        let rgb_buf; // Owned buffer if needed
        let rgb_img = if new_w == img.width() && new_h == img.height() {
            // Optimization: Skip resize if unnecessary
            if let Some(buf) = img.as_rgb8() {
                buf
            } else {
                rgb_buf = img.to_rgb8();
                &rgb_buf
            }
        } else {
            rgb_buf = img
                .resize_exact(new_w, new_h, image::imageops::FilterType::Triangle)
                .into_rgb8();
            &rgb_buf
        };

        // Standard InsightFace/RetinaFace preprocessing aligns to Top-Left (0,0)

        // Normalize: (pixel - 127.5) / 128.0
        // Initialize with zeros (padding)
        let mut array = Array::zeros((1, 3, target_size as usize, target_size as usize));

        if let Some(slice) = array.as_slice_mut() {
            let area = (target_size as usize) * (target_size as usize);
            let offset_r = 0;
            let offset_g = area;
            let offset_b = area * 2;
            let target_w = target_size as usize;

            for (x, y, pixel) in rgb_img.enumerate_pixels() {
                let r = (pixel[0] as f32 - 127.5) / 128.0;
                let g = (pixel[1] as f32 - 127.5) / 128.0;
                let b = (pixel[2] as f32 - 127.5) / 128.0;

                let idx = (y as usize) * target_w + (x as usize);

                slice[offset_r + idx] = r;
                slice[offset_g + idx] = g;
                slice[offset_b + idx] = b;
            }
        } else {
            // Fallback if array is not contiguous (should not happen with default init)
            for (x, y, pixel) in rgb_img.enumerate_pixels() {
                let r = (pixel[0] as f32 - 127.5) / 128.0;
                let g = (pixel[1] as f32 - 127.5) / 128.0;
                let b = (pixel[2] as f32 - 127.5) / 128.0;

                array[[0, 0, y as usize, x as usize]] = r;
                array[[0, 1, y as usize, x as usize]] = g;
                array[[0, 2, y as usize, x as usize]] = b;
            }
        }

        let input_value = Value::from_array(array).map_err(|e| e.to_string())?;

        // Use block scope to ensure outputs is dropped before calling nms
        let mut faces = {
            let outputs = self
                .detection_model
                .as_mut()
                .unwrap()
                .run(inputs!["input.1" => input_value])
                .map_err(|e| format!("Detection inference error: {}", e))?;

            let mut all_detections = Vec::new();
            let strides = [8, 16, 32];
            let min_sizes = [[16, 32], [64, 128], [256, 512]]; // Standard RetinaFace config

            // Map output indices based on observation
            // Scores, Boxes, Landmarks indices per stride
            let indices = [
                (0, 3, 6), // Stride 8
                (1, 4, 7), // Stride 16
                (2, 5, 8), // Stride 32
            ];

            let confidence_threshold = 0.5;

            for (i, &stride) in strides.iter().enumerate() {
                let (score_idx, box_idx, _) = indices[i];

                let scores_tensor = &outputs[score_idx];
                let boxes_tensor = &outputs[box_idx];

                let (_, scores_data) = scores_tensor
                    .try_extract_tensor::<f32>()
                    .map_err(|e| format!("Failed stride {} scores: {}", stride, e))?;
                let (_, boxes_data) = boxes_tensor
                    .try_extract_tensor::<f32>()
                    .map_err(|e| format!("Failed stride {} boxes: {}", stride, e))?;

                let feature_map_w = target_size / stride;
                let feature_map_h = target_size / stride;
                let anchors =
                    Self::generate_anchors(stride, &min_sizes[i], feature_map_w, feature_map_h);

                for (j, anchor) in anchors.iter().enumerate() {
                    let score = scores_data[j];
                    if score < confidence_threshold {
                        continue;
                    }

                    // Decode box: [l, t, r, b] (distances from center, normalized by stride)
                    // This assumes SCRFD model (det_10g.onnx) which outputs distances
                    let l = boxes_data[j * 4];
                    let t = boxes_data[j * 4 + 1];
                    let r = boxes_data[j * 4 + 2];
                    let b = boxes_data[j * 4 + 3];

                    // SCRFD uses stride-scaled distances
                    // x1 = cx - l * stride
                    // y1 = cy - t * stride
                    // x2 = cx + r * stride
                    // y2 = cy + b * stride

                    let x1 = anchor.cx - l * stride as f32;
                    let y1 = anchor.cy - t * stride as f32;
                    let x2 = anchor.cx + r * stride as f32;
                    let y2 = anchor.cy + b * stride as f32;

                    // Scale back to original image
                    // Use effective scale factors derived from actual resized dimensions
                    let inv_scale_x = original_width / new_w as f32;
                    let inv_scale_y = original_height / new_h as f32;

                    // Scale directly (no padding offset)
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

        // Non-maximum suppression
        faces = self.nms(faces, 0.4);

        if faces.is_empty() {
            // No faces found after NMS
        }

        Ok(faces)
    }

    /// Generate anchors for a specific stride
    fn generate_anchors(
        stride: u32,
        min_sizes: &[u32],
        feature_w: u32,
        feature_h: u32,
    ) -> Vec<Anchor> {
        let mut anchors =
            Vec::with_capacity((feature_w * feature_h * min_sizes.len() as u32) as usize);

        for y in 0..feature_h {
            for x in 0..feature_w {
                for &_min_size in min_sizes {
                    // Dense anchor centers
                    // Adjusted to 0.0 (top-left) from 0.5 (center) to fix systematic bottom-right shift
                    let cx = (x as f32) * stride as f32;
                    let cy = (y as f32) * stride as f32;

                    anchors.push(Anchor { cx, cy });
                }
            }
        }
        anchors
    }

    /// Get face embedding implementation (from DynamicImage)
    fn get_face_embedding(
        &mut self,
        img: &DynamicImage,
        bbox: &FaceBox,
    ) -> Result<Vec<f32>, String> {
        // Crop face region with some padding
        let padding = 0.2;
        if img.width() == 0 || img.height() == 0
            || !bbox.x.is_finite() || !bbox.y.is_finite()
            || !bbox.width.is_finite() || !bbox.height.is_finite()
            || bbox.width <= 0.0 || bbox.height <= 0.0
        {
            return Err("Invalid face bounding box".to_string());
        }
        let x = ((bbox.x - bbox.width * padding).max(0.0) as u32).min(img.width().saturating_sub(1));
        let y = ((bbox.y - bbox.height * padding).max(0.0) as u32).min(img.height().saturating_sub(1));
        let w = (bbox.width * (1.0 + 2.0 * padding)).max(1.0) as u32;
        let h = (bbox.height * (1.0 + 2.0 * padding)).max(1.0) as u32;

        let max_x = x.saturating_add(w).min(img.width());
        let max_y = y.saturating_add(h).min(img.height());
        let crop_w = max_x.saturating_sub(x);
        let crop_h = max_y.saturating_sub(y);
        if crop_w == 0 || crop_h == 0 {
            return Err("Empty face crop".to_string());
        }

        // Optimize: check if we can reuse the crop or if we need to resize
        // MobileFaceNet expects 112x112
        let target_size = 112;
        let face_crop = img.crop_imm(x, y, crop_w, crop_h);
        let rgb_buf;
        let rgb_face = if face_crop.width() == target_size && face_crop.height() == target_size {
            if let Some(buf) = face_crop.as_rgb8() {
                buf
            } else {
                rgb_buf = face_crop.to_rgb8();
                &rgb_buf
            }
        } else {
            rgb_buf = face_crop
                .resize_exact(
                    target_size,
                    target_size,
                    image::imageops::FilterType::Triangle,
                )
                .into_rgb8();
            &rgb_buf
        };

        // Normalize: (pixel - 127.5) / 128.0
        let mut array = Array::zeros((1, 3, 112, 112));

        // Optimize: use slice access
        if let Some(slice) = array.as_slice_mut() {
            let area = 112 * 112;
            let offset_g = area;
            let offset_b = area * 2;
            let width = 112;

            for (x, y, pixel) in rgb_face.enumerate_pixels() {
                let r = (pixel[0] as f32 - 127.5) / 128.0;
                let g = (pixel[1] as f32 - 127.5) / 128.0;
                let b = (pixel[2] as f32 - 127.5) / 128.0;

                let idx = (y as usize) * width + (x as usize);

                slice[idx] = r;
                slice[offset_g + idx] = g;
                slice[offset_b + idx] = b;
            }
        } else {
            for (fx, fy, pixel) in rgb_face.enumerate_pixels() {
                let r = (pixel[0] as f32 - 127.5) / 128.0;
                let g = (pixel[1] as f32 - 127.5) / 128.0;
                let b = (pixel[2] as f32 - 127.5) / 128.0;

                array[[0, 0, fy as usize, fx as usize]] = r;
                array[[0, 1, fy as usize, fx as usize]] = g;
                array[[0, 2, fy as usize, fx as usize]] = b;
            }
        }

        let input_value = Value::from_array(array).map_err(|e| e.to_string())?;

        let outputs = self
            .embedding_model
            .as_mut()
            .unwrap()
            .run(inputs!["input.1" => input_value])
            .map_err(|e| format!("Embedding inference error: {}", e))?;

        let embedding = &outputs[0];
        let (_, embedding_data) = embedding
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("Failed to extract embedding: {}", e))?;

        // Normalize embedding to unit vector
        let emb_vec = embedding_data.to_vec();
        let norm: f32 = emb_vec.iter().map(|x| x * x).sum::<f32>().sqrt();
        if !norm.is_finite() || norm <= f32::EPSILON {
            return Err("Invalid face embedding norm".to_string());
        }
        let normalized: Vec<f32> = emb_vec.iter().map(|x| x / norm).collect();

        Ok(normalized)
    }

    /// Compute cosine similarity between two embeddings
    #[allow(dead_code)]
    pub fn compare_faces(emb1: &[f32], emb2: &[f32]) -> f32 {
        if emb1.len() != emb2.len() {
            return 0.0;
        }
        // Embeddings are already normalized, so dot product = cosine similarity
        emb1.iter().zip(emb2.iter()).map(|(a, b)| a * b).sum()
    }

    /// Process image: detect all faces and get embeddings
    /// Filters out low-quality faces (low confidence, small size, blurry)
    pub fn process_image(
        &mut self,
        image_path: &str,
    ) -> Result<(Vec<FaceData>, (u32, u32)), String> {
        let img = image::open(image_path).map_err(|e| format!("Failed to open image: {}", e))?;
        self.process_dynamic_image(&img)
    }

    pub fn process_image_from_bytes(
        &mut self,
        image_bytes: &[u8],
    ) -> Result<(Vec<FaceData>, (u32, u32)), String> {
        let img = image::load_from_memory(image_bytes)
            .map_err(|e| format!("Failed to load image from memory: {}", e))?;
        self.process_dynamic_image(&img)
    }

    fn process_dynamic_image(
        &mut self,
        img: &DynamicImage,
    ) -> Result<(Vec<FaceData>, (u32, u32)), String> {
        let faces = self.detect_faces(img)?;

        let mut results = Vec::new();
        for face in faces {
            // Filter 1: Skip low confidence faces
            if face.confidence < t_common::MIN_CONFIDENCE {
                continue;
            }

            // Filter 2: Skip very small faces (likely background people)
            // let face_area = face.width * face.height;
            // let img_width = img.width() as f32;
            // let img_height = img.height() as f32;
            // let img_area = img_width * img_height;
            // if face_area / img_area < t_common::MIN_FACE_RATIO {
            //     continue;
            // }

            // Filter 3: Skip faces smaller than minimum pixel size
            // if face.width < t_common::MIN_FACE_SIZE || face.height < t_common::MIN_FACE_SIZE {
            //     continue;
            // }

            // Filter 4: Skip blurry faces
            let blur_score = self.calculate_blur_score(img, &face);
            if blur_score < t_common::MIN_BLUR_SCORE {
                continue;
            }

            // Get embedding for quality face
            let embedding = self.get_face_embedding(img, &face)?;
            results.push(FaceData {
                bbox: face,
                embedding,
                blur_score,
            });
        }

        Ok((results, (img.width(), img.height())))
    }

    /// Calculate blur score using Variance of Laplacian
    /// Optimized: Uses Welford's online algorithm to avoid allocating a large vector
    fn calculate_blur_score(&self, img: &DynamicImage, bbox: &FaceBox) -> f32 {
        let x = bbox.x.max(0.0) as u32;
        let y = bbox.y.max(0.0) as u32;
        // Check bounds to ensure we don't crash on cropping
        let w = bbox.width.min(img.width() as f32 - bbox.x) as u32;
        let h = bbox.height.min(img.height() as f32 - bbox.y) as u32;

        if w < 3 || h < 3 {
            return 0.0;
        }

        let crop = img.crop_imm(x, y, w, h).to_luma8();
        let (width, height) = crop.dimensions();

        // Online variance calculation (Welford's algorithm)
        let mut count = 0usize;
        let mut m2 = 0.0;
        let mut mean = 0.0;

        for y in 1..height - 1 {
            for x in 1..width - 1 {
                let p = crop.get_pixel(x, y).0[0] as i16;
                let top = crop.get_pixel(x, y - 1).0[0] as i16;
                let bottom = crop.get_pixel(x, y + 1).0[0] as i16;
                let left = crop.get_pixel(x - 1, y).0[0] as i16;
                let right = crop.get_pixel(x + 1, y).0[0] as i16;

                let sum = top + bottom + left + right - 4 * p;
                let val = sum as f32;

                count += 1;
                let delta = val - mean;
                mean += delta / count as f32;
                let delta2 = val - mean;
                m2 += delta * delta2;
            }
        }

        if count < 2 {
            return 0.0;
        }

        // Variance
        m2 / (count as f32)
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
    /// Optimized: Simplified redundant max(0.0) for valid boxes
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
    // Use provided epsilon or the shared clustering threshold.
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

    tauri::async_runtime::spawn(async move {
        let _status_guard = FaceStatusGuard(status_token.clone());
        let face_scan_start = std::time::Instant::now();
        // 1. Initialization
        let reset_status = || {
            let mut running = status_token.lock().unwrap_or_else(|e| e.into_inner());
            *running = false;
        };

        // Load models if not already loaded
        {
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
                    reset_status();
                    return;
                }
            }
        }

        // 1b. Validate existing faces and reconcile people before scanning new files
        let reconcile_library = scan_library_id.clone();
        let reconcile_cancel = cancel_token.clone();
        let reconcile_expected_lib = scan_library_id.clone();
        match tauri::async_runtime::spawn_blocking(move || {
            crate::t_cmds::with_current_library(&reconcile_library, || {
                t_sqlite::Face::reconcile_existing_faces_cancellable(|| {
                    *reconcile_cancel.lock().unwrap_or_else(|e| e.into_inner())
                        || crate::t_config::current_library_id().ok().as_deref()
                            != Some(reconcile_expected_lib.as_str())
                })
            })
        })
        .await
        {
            Ok(Ok(true)) => {
                let _ = app_handle.emit("people-changed", ());
            }
            Ok(Ok(false)) => {}
            Ok(Err(e)) => {
                eprintln!("Failed to reconcile existing faces: {}", e);
            }
            Err(e) => {
                eprintln!("Face reconciliation task failed: {}", e);
            }
        }

        if *cancel_token.lock().unwrap_or_else(|e| e.into_inner())
            || crate::t_config::current_library_id().ok().as_deref()
                != Some(scan_library_id.as_str())
        {
            let _ = app_handle.emit(
                "face_index_finished",
                serde_json::json!({
                    "total_faces": 0,
                    "total_persons": 0,
                    "cancelled": true
                }),
            );
            reset_status();
            return;
        }

        // 2. Preparation (Get files and stats)
        let (processed_count, existing_faces_count) = match t_sqlite::Face::get_stats() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("Failed to get stats: {}", e);
                (0, 0)
            }
        };

        let files = match t_sqlite::Face::get_unprocessed_image_files() {
            Ok(f) => f,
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
                reset_status();
                return;
            }
        };

        let total_files = processed_count + files.len();
        let mut total_faces = existing_faces_count;
        let mut current = processed_count;
        let index_start = std::time::Instant::now();
        let initial_processed = processed_count;

        // Init progress
        {
            let mut progress = progress_token.lock().unwrap_or_else(|e| e.into_inner());
            progress.total = total_files;
            progress.current = current;
            progress.faces_found = total_faces;
            progress.phase = "indexing".to_string();
        }

        // 3. Image Processing Loop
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

            let db_conn = match t_sqlite::open_conn() {
                Ok(conn) => conn,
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
                    reset_status();
                    return;
                }
            };

            let mut album_accessible: std::collections::HashMap<i64, bool> =
                std::collections::HashMap::new();
            let mut last_progress_emit = std::time::Instant::now();

            for item in files {
                let file_id = item.file_id;
                let file_path = item.file_path;
                let width = item.width;
                let height = item.height;

                if *cancel_token.lock().unwrap_or_else(|e| e.into_inner())
                    || crate::t_config::current_library_id().ok().as_deref()
                        != Some(scan_library_id.as_str())
                {
                    cancelled = true;
                    break;
                }

                current += 1;

                let mut should_process = true;
                // Never run face detection on stale cached thumbnails of files missing on disk.
                // inspect_album_file checks symlink_metadata without downloading cloud placeholders,
                // and re-verifies album_path live on NotFound so a mid-run disconnect stays safe.
                match t_sqlite::inspect_album_file(
                    &mut album_accessible,
                    item.album_id,
                    &item.album_path,
                    &file_path,
                ) {
                    t_sqlite::AlbumFilePresence::Present(_) => {}
                    t_sqlite::AlbumFilePresence::MissingInAccessibleAlbum => {
                        if let Err(mark_error) =
                            t_sqlite::Face::mark_scanned_with_conn(&db_conn, file_id, 2)
                        {
                            eprintln!(
                                "Failed to mark missing file {} as skipped: {}",
                                file_id, mark_error
                            );
                        }
                        should_process = false;
                    }
                    t_sqlite::AlbumFilePresence::AlbumOffline
                    | t_sqlite::AlbumFilePresence::TransientError => {
                        should_process = false;
                    }
                }

                if should_process {
                    // Optimization: Try to use thumbnail first
                    // We need to know if we used a thumbnail to scale the bbox
                    let thumb = crate::t_cmds::with_current_library(&scan_library_id, || {
                        t_sqlite::AThumb::fetch(file_id)
                    });
                    if crate::t_config::current_library_id().ok().as_deref()
                        != Some(scan_library_id.as_str())
                    {
                        cancelled = true;
                        break;
                    }
                    // Reading the online-only original would download it; retry once it is local.
                    let skip_cloud_only = !matches!(&thumb, Ok(Some(t)) if t.thumb_data.is_some() && !t.is_stale(&file_path))
                        && crate::t_utils::is_cloud_only_path(&file_path);

                    if !skip_cloud_only {
                        let mut engine = face_state.0.lock().unwrap_or_else(|e| e.into_inner());
                        let load_original = |engine: &mut FaceEngine| {
                            if !crate::t_utils::content_readable(&file_path) {
                                return Err("Skipped: the original is not local".to_string());
                            }
                            engine.process_image(&file_path)
                        };
                        let (process_result, used_thumb) = match thumb {
                            Ok(Some(thumb))
                                if thumb.thumb_data.is_some() && !thumb.is_stale(&file_path) =>
                            {
                                let thumb_bytes = thumb.thumb_data.as_ref().unwrap();
                                match engine.process_image_from_bytes(thumb_bytes) {
                                    Ok(res) => (Ok(res), true),
                                    Err(_) => (load_original(&mut engine), false),
                                }
                            }
                            _ => (load_original(&mut engine), false),
                        };

                        match process_result {
                            Ok((mut faces, (proc_w, proc_h))) => {
                                // If we used a thumbnail, scale bbox to original size
                                if used_thumb {
                                    let scale_x = width as f32 / proc_w as f32;
                                    let scale_y = height as f32 / proc_h as f32;

                                    for face in &mut faces {
                                        face.bbox.x *= scale_x;
                                        face.bbox.y *= scale_y;
                                        face.bbox.width *= scale_x;
                                        face.bbox.height *= scale_y;
                                    }
                                }

                                let has_faces = !faces.is_empty();
                                let status = if has_faces { 1 } else { 2 };

                                if let Err(e) =
                                    t_sqlite::Face::mark_scanned_with_conn(&db_conn, file_id, status)
                                {
                                    eprintln!("Failed to mark file {} as scanned: {}", file_id, e);
                                }

                                if has_faces {
                                    for face_data in &faces {
                                        let bbox_json = serde_json::json!({
                                            "x": face_data.bbox.x,
                                            "y": face_data.bbox.y,
                                            "width": face_data.bbox.width,
                                            "height": face_data.bbox.height,
                                            "confidence": face_data.bbox.confidence,
                                        })
                                        .to_string();

                                        let quality_score = FaceEngine::quality_score(
                                            face_data.bbox.confidence,
                                            face_data.blur_score,
                                            face_data.bbox.width.min(face_data.bbox.height),
                                        );
                                        match t_sqlite::Face::add_with_conn(
                                            &db_conn,
                                            file_id,
                                            &bbox_json,
                                            &face_data.embedding,
                                        ) {
                                            Ok(face_id) => {
                                                if let Err(e) = db_conn.execute(
                                                    "UPDATE faces SET quality_score = ?1, embedding_version = 1
                                                     WHERE id = ?2",
                                                    rusqlite::params![quality_score, face_id],
                                                ) {
                                                    eprintln!("Failed to store face quality: {}", e);
                                                }
                                                total_faces += 1;
                                            }
                                            Err(e) => eprintln!("Failed to store face: {}", e),
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                if crate::t_utils::content_readable(&file_path) {
                                    eprintln!("Failed to process image {}: {}", file_path, e);
                                    // Do not retry files the decoder cannot read on every resume.
                                    // Status 2 means the image was processed without a face result.
                                    if let Err(mark_error) =
                                        t_sqlite::Face::mark_scanned_with_conn(&db_conn, file_id, 2)
                                    {
                                        eprintln!(
                                            "Failed to mark unreadable file {} as skipped: {}",
                                            file_id, mark_error
                                        );
                                    }
                                }
                            }
                        }
                    }
                }

                // Periodic progress update (throttled so fast skip loops never flood IPC)
                if current == total_files
                    || (current % 10 == 0
                        && last_progress_emit.elapsed() >= std::time::Duration::from_millis(100))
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
                if session_done > 0 && (session_done % 100 == 0 || current == total_files) {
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
                if current % 20 == 0 {
                    // Give foreground reads and edits a scheduling opportunity.
                    std::thread::yield_now();
                }
            }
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
            reset_status();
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
        let cancel_token_cluster = cancel_token.clone();
        let cluster_library_id = scan_library_id.clone();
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
                || {
                    *cancel_token_cluster.lock().unwrap_or_else(|e| e.into_inner())
                        || crate::t_config::current_library_id().ok().as_deref() != Some(cluster_library_id.as_str())
                },
            )
        }) {
            Ok(count) => count,
            Err(e) => {
                eprintln!("Clustering failed: {}", e);
                0
            }
        };
        let cancelled_during_cluster = *cancel_token.lock().unwrap_or_else(|e| e.into_inner())
            || crate::t_config::current_library_id().ok().as_deref() != Some(scan_library_id.as_str());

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
        reset_status();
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
}
