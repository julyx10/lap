/**
 * AI Engine module
 * Handles ONNX Runtime sessions and model inference.
 */
use crate::t_common;
use fast_image_resize as fir;
use image::DynamicImage;
use ndarray::{Array, Array4};
use ort::{
    inputs,
    session::{Session, builder::GraphOptimizationLevel},
    value::Value,
};
use reqwest::header::{CONTENT_RANGE, RANGE, USER_AGENT};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};
use tokenizers::Tokenizer;
use tokio::io::AsyncWriteExt;

pub struct AiEngine {
    text_model: Option<Session>,
    vision_model: Option<Session>,
    tokenizer: Option<Tokenizer>,
    text_model_kind: ImageSearchTextModel,
    tag_vectors: std::collections::HashMap<String, (Vec<f32>, f32)>,
}

const AI_INTRA_THREADS: usize = 2;
const MULTILINGUAL_TEXT_MODEL_URL: &str =
    "https://github.com/julyx10/lap-binaries/releases/download/models/text_model.onnx";
const MULTILINGUAL_TOKENIZER_URL: &str =
    "https://github.com/julyx10/lap-binaries/releases/download/models/tokenizer.json";
const MULTILINGUAL_CHECKSUMS_URL: &str =
    "https://github.com/julyx10/lap-binaries/releases/download/models/sha256sums.txt";
const MULTILINGUAL_RELEASE_API_URL: &str =
    "https://api.github.com/repos/julyx10/lap-binaries/releases/tags/models";
const MULTILINGUAL_MODEL_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
static MULTILINGUAL_MODEL_DOWNLOAD_ID: AtomicU64 = AtomicU64::new(0);
static MULTILINGUAL_MODEL_INSTALLING: AtomicBool = AtomicBool::new(false);
// A fixed resume directory must have only one writer.
static MULTILINGUAL_DOWNLOAD_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ImageSearchTextModel {
    Default,
    Multilingual,
}

impl ImageSearchTextModel {
    pub fn from_i64(value: i64) -> Self {
        match value {
            1 => Self::Multilingual,
            _ => Self::Default,
        }
    }

    pub fn as_i64(self) -> i64 {
        match self {
            Self::Default => 0,
            Self::Multilingual => 1,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageSearchModelStatus {
    pub active_model: i64,
    pub multilingual_available: bool,
}

#[derive(Debug, Clone)]
struct TextModelPaths {
    model: PathBuf,
    tokenizer: PathBuf,
}

fn checksum_for_file(content: &str, expected_filename: &str) -> Result<String, String> {
    for line in content.lines().filter(|line| !line.trim().is_empty()) {
        let mut fields = line.split_whitespace();
        let Some(hash) = fields.next() else {
            return Err("Invalid multilingual model checksum file".to_string());
        };
        let Some(filename) = fields.next() else {
            return Err("Invalid multilingual model checksum file".to_string());
        };
        if fields.next().is_some()
            || hash.len() != 64
            || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err("Invalid multilingual model checksum file".to_string());
        }
        if filename.trim_start_matches('*') == expected_filename {
            return Ok(hash.to_ascii_lowercase());
        }
    }
    Err(format!("Checksum file is missing {}", expected_filename))
}

struct MultilingualModelInstallGuard;

impl MultilingualModelInstallGuard {
    fn begin() -> Self {
        MULTILINGUAL_MODEL_INSTALLING.store(true, Ordering::SeqCst);
        Self
    }
}

impl Drop for MultilingualModelInstallGuard {
    fn drop(&mut self) {
        MULTILINGUAL_MODEL_INSTALLING.store(false, Ordering::SeqCst);
    }
}

fn file_sha256(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| format!("Failed to open {} for verification: {}", path.display(), e))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];

    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|e| format!("Failed to read {} for verification: {}", path.display(), e))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }

    Ok(format!("{:x}", hasher.finalize()))
}

fn restore_interrupted_multilingual_model(model_dir: &Path) {
    if MULTILINGUAL_MODEL_INSTALLING.load(Ordering::SeqCst) || model_dir.exists() {
        return;
    }
    let Some(parent) = model_dir.parent() else {
        return;
    };
    let Some(model_name) = model_dir.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    let backup_prefix = format!("{}.backup.", model_name);
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    let Some(backup_dir) = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&backup_prefix))
        })
    else {
        return;
    };
    let _ = std::fs::rename(backup_dir, model_dir);
}

impl AiEngine {
    pub fn new() -> Self {
        Self {
            text_model: None,
            vision_model: None,
            tokenizer: None,
            text_model_kind: ImageSearchTextModel::Default,
            tag_vectors: std::collections::HashMap::new(),
        }
    }

    pub fn load_models(&mut self, app: &AppHandle) -> Result<(), String> {
        if self.text_model.is_some() && self.vision_model.is_some() {
            return Ok(());
        }

        println!("Loading AI Models...");

        let resource_dir = Self::resource_model_dir(app)?;
        let vision_model_path = resource_dir.join(t_common::AI_VISION_MODEL);
        // Load Vision Model
        if self.vision_model.is_none() {
            let vision_model = Self::load_session(&vision_model_path, "vision")?;
            self.vision_model = Some(vision_model);
        }

        if self.text_model.is_none() {
            self.set_text_model(app, ImageSearchTextModel::Default)?;
        }

        println!("AI Models Loaded Successfully!");
        Ok(())
    }

    fn load_session(path: &Path, model_name: &str) -> Result<Session, String> {
        if model_name == "vision" {
            #[cfg(target_os = "macos")]
            {
                let hw_result = Session::builder()
                    .and_then(|b| b.with_optimization_level(GraphOptimizationLevel::Level3))
                    .and_then(|b| b.with_intra_threads(AI_INTRA_THREADS))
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
                        println!("AI vision model loaded with CoreML acceleration");
                        return Ok(session);
                    }
                    Err(error) => {
                        eprintln!(
                            "CoreML vision model load failed, falling back to CPU: {}",
                            error
                        );
                    }
                }
            }

            #[cfg(target_os = "windows")]
            {
                let hw_result = Session::builder()
                    // Level3 enables MatMulIntegerToFloatFusion, which crashes in
                    // onnxruntime::CheckMatMulLargeTensors (0xc0000005) on quantized
                    // CLIP models with DirectML in ort 2.0.0-rc.10.
                    .and_then(|b| b.with_optimization_level(GraphOptimizationLevel::Level1))
                    .and_then(|b| b.with_intra_threads(AI_INTRA_THREADS))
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
                        println!("AI vision model loaded with DirectML acceleration");
                        return Ok(session);
                    }
                    Err(error) => {
                        eprintln!(
                            "DirectML vision model load failed, falling back to CPU: {}",
                            error
                        );
                    }
                }
            }
        }

        Session::builder()
            .map_err(|e| e.to_string())?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| e.to_string())?
            .with_intra_threads(AI_INTRA_THREADS)
            .map_err(|e| e.to_string())?
            .commit_from_file(path)
            .map_err(|e| format!("Failed to load {} model from {:?}: {}", model_name, path, e))
    }

    fn resource_model_dir(app: &AppHandle) -> Result<PathBuf, String> {
        #[cfg(debug_assertions)]
        {
            let manifest_dir = env!("CARGO_MANIFEST_DIR");
            let dev_path = std::path::PathBuf::from(manifest_dir).join("resources/models");
            if dev_path.exists() {
                return Ok(dev_path);
            }
        }

        app.path()
            .resolve("models", tauri::path::BaseDirectory::Resource)
            .map_err(|e| format!("Failed to resolve resource path: {}", e))
    }

    fn multilingual_model_dir(_app: &AppHandle) -> Result<PathBuf, String> {
        crate::t_config::get_app_data_dir().map(|dir| dir.join("models").join("multilingual"))
    }

    fn text_model_paths(
        app: &AppHandle,
        model: ImageSearchTextModel,
    ) -> Result<TextModelPaths, String> {
        let model_dir = match model {
            ImageSearchTextModel::Default => Self::resource_model_dir(app)?,
            ImageSearchTextModel::Multilingual => Self::multilingual_model_dir(app)?,
        };

        Ok(TextModelPaths {
            model: model_dir.join(t_common::AI_TEXT_MODEL),
            tokenizer: model_dir.join(t_common::AI_TOKENIZER),
        })
    }

    pub fn is_multilingual_model_available(app: &AppHandle) -> bool {
        Self::text_model_paths(app, ImageSearchTextModel::Multilingual)
            .map(|paths| {
                if let Some(model_dir) = paths.model.parent() {
                    restore_interrupted_multilingual_model(model_dir);
                }
                paths.model.exists() && paths.tokenizer.exists()
            })
            .unwrap_or(false)
    }

    pub fn model_status(&self, app: &AppHandle) -> ImageSearchModelStatus {
        ImageSearchModelStatus {
            active_model: self.text_model_kind.as_i64(),
            multilingual_available: Self::is_multilingual_model_available(app),
        }
    }

    pub fn set_text_model(
        &mut self,
        app: &AppHandle,
        model: ImageSearchTextModel,
    ) -> Result<(), String> {
        if self.text_model.is_some() && self.text_model_kind == model {
            return Ok(());
        }

        let paths = Self::text_model_paths(app, model)?;
        if model == ImageSearchTextModel::Multilingual {
            if let Some(model_dir) = paths.model.parent() {
                restore_interrupted_multilingual_model(model_dir);
            }
        }
        if !paths.model.exists() || !paths.tokenizer.exists() {
            return Err(format!(
                "Image search model files are missing for {:?}",
                model
            ));
        }

        let tokenizer = Tokenizer::from_file(&paths.tokenizer)
            .map_err(|e| format!("Failed to load tokenizer from {:?}: {}", paths.tokenizer, e))?;
        let text_model = Self::load_session(&paths.model, "text")?;

        let previous_text_model = self.text_model.take();
        let previous_tokenizer = self.tokenizer.take();
        let previous_model_kind = self.text_model_kind;
        self.tokenizer = Some(tokenizer);
        self.text_model = Some(text_model);
        self.text_model_kind = model;
        if let Err(error) = self.ensure_embedding_dimensions_match() {
            self.text_model = previous_text_model;
            self.tokenizer = previous_tokenizer;
            self.text_model_kind = previous_model_kind;
            return Err(error);
        }
        self.tag_vectors.clear();
        Ok(())
    }

    fn ensure_embedding_dimensions_match(&mut self) -> Result<(), String> {
        if self.vision_model.is_none() {
            return Ok(());
        }
        let text_dim = self.encode_text("__lap_embedding_probe__")?.len();
        let vision_dim = self.run_vision_model(Array::zeros((1, 3, 224, 224)))?.len();
        if text_dim != vision_dim {
            return Err(format!(
                "Image search model is incompatible with the bundled vision model (text dimension {}, vision dimension {}). Please select or download a compatible model.",
                text_dim, vision_dim
            ));
        }
        Ok(())
    }

    pub fn is_loaded(&self) -> bool {
        self.text_model.is_some() && self.vision_model.is_some() && self.tokenizer.is_some()
    }

    pub fn text_model_kind(&self) -> ImageSearchTextModel {
        self.text_model_kind
    }

    pub fn cached_text_vector(&mut self, text: &str) -> Result<(&[f32], f32), String> {
        if !self.tag_vectors.contains_key(text) {
            let vector = self.encode_text(text)?;
            let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
            self.tag_vectors.insert(text.to_owned(), (vector, norm));
        }
        let (vector, norm) = &self.tag_vectors[text];
        Ok((vector.as_slice(), *norm))
    }

    pub fn encode_text(&mut self, text: &str) -> Result<Vec<f32>, String> {
        if !self.is_loaded() {
            return Err("AI models not loaded".to_string());
        }

        let tokenizer = self.tokenizer.as_ref().unwrap();
        let encoding = tokenizer
            .encode(text, true)
            .map_err(|e| format!("Tokenization error: {}", e))?;

        let input_ids = encoding.get_ids();
        let attention_mask = encoding.get_attention_mask();

        let input_ids_array = Array::from_shape_vec(
            (1, input_ids.len()),
            input_ids.iter().map(|&x| x as i64).collect(),
        )
        .map_err(|e| e.to_string())?;

        let input_ids_value = Value::from_array(input_ids_array).map_err(|e| e.to_string())?;
        let attention_mask_array = Array::from_shape_vec(
            (1, attention_mask.len()),
            attention_mask.iter().map(|&x| x as i64).collect(),
        )
        .map_err(|e| e.to_string())?;
        let attention_mask_value =
            Value::from_array(attention_mask_array).map_err(|e| e.to_string())?;

        let uses_attention_mask = self
            .text_model
            .as_ref()
            .unwrap()
            .inputs
            .iter()
            .any(|input| input.name == "attention_mask");

        let outputs = if uses_attention_mask {
            self.text_model.as_mut().unwrap().run(inputs![
                "input_ids" => input_ids_value,
                "attention_mask" => attention_mask_value,
            ])
        } else {
            self.text_model.as_mut().unwrap().run(inputs![
                "input_ids" => input_ids_value,
            ])
        }
        .map_err(|e| format!("Inference error: {}", e))?;

        let (embedding, first_token_only) = if let Some(vals) = outputs.get("pooler_output") {
            (vals, false)
        } else if let Some(vals) = outputs.get("text_embeds") {
            (vals, false)
        } else if let Some(vals) = outputs.get("last_hidden_state") {
            (vals, true)
        } else if outputs.len() > 0 {
            (&outputs[0], true)
        } else {
            return Err("Text ONNX model returned no outputs".to_string());
        };

        Self::extract_text_embedding(embedding, first_token_only)
    }

    fn extract_text_embedding(
        embedding: &ort::value::DynValue,
        first_token_only: bool,
    ) -> Result<Vec<f32>, String> {
        let (shape, embedding_data) = embedding
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("Failed to extract tensor: {}", e))?;

        if first_token_only && shape.len() >= 3 {
            let hidden_size = shape
                .last()
                .copied()
                .filter(|dim| *dim > 0)
                .ok_or_else(|| format!("Invalid text embedding shape: {}", shape))?
                as usize;
            if embedding_data.len() < hidden_size {
                return Err(format!(
                    "Text embedding data is shorter than shape {}",
                    shape
                ));
            }
            return Ok(embedding_data[..hidden_size].to_vec());
        }

        Ok(embedding_data.to_vec())
    }

    pub fn encode_image(&mut self, image_path: &str) -> Result<Vec<f32>, String> {
        if !self.is_loaded() {
            return Err("AI models not loaded".to_string());
        }

        let image_input = self.preprocess_image(image_path)?;
        self.run_vision_model(image_input)
    }

    pub fn encode_image_from_bytes(&mut self, image_bytes: &[u8]) -> Result<Vec<f32>, String> {
        if !self.is_loaded() {
            return Err("AI models not loaded".to_string());
        }

        let img = image::load_from_memory(image_bytes)
            .map_err(|e| format!("Failed to load image from memory: {}", e))?;
        let image_input = self.preprocess_dynamic_image(img)?;

        self.run_vision_model(image_input)
    }

    pub(crate) fn run_vision_model_batch(
        &mut self,
        batch_input: Array4<f32>,
    ) -> Result<Vec<Vec<f32>>, String> {
        let Some(vision_model) = self.vision_model.as_mut() else {
            return Err("AI vision model not loaded".to_string());
        };
        let batch_size = batch_input.shape()[0];
        if batch_size == 0 {
            return Ok(Vec::new());
        }

        let image_input_value = Value::from_array(batch_input).map_err(|e| e.to_string())?;
        let outputs = vision_model
            .run(inputs![
                "pixel_values" => image_input_value,
            ])
            .map_err(|e| format!("Batch inference error: {}", e))?;

        let embedding = if let Some(vals) = outputs.get("pooler_output") {
            vals
        } else if let Some(vals) = outputs.get("image_embeds") {
            vals
        } else if outputs.len() > 0 {
            &outputs[0]
        } else {
            return Err("Vision ONNX model returned no outputs".to_string());
        };

        let (_, embedding_data) = embedding
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("Failed to extract batch tensor: {}", e))?;

        if embedding_data.len() % batch_size != 0 || embedding_data.is_empty() {
            return Err(format!(
                "Unexpected batch embedding length {} for batch_size {}",
                embedding_data.len(),
                batch_size
            ));
        }
        let dim = embedding_data.len() / batch_size;
        Ok(embedding_data
            .chunks_exact(dim)
            .map(|chunk| chunk.to_vec())
            .collect())
    }

    fn run_vision_model(&mut self, image_input: Array4<f32>) -> Result<Vec<f32>, String> {
        let image_input_value = Value::from_array(image_input).map_err(|e| e.to_string())?;

        let outputs = self
            .vision_model
            .as_mut()
            .unwrap()
            .run(inputs![
                "pixel_values" => image_input_value,
            ])
            .map_err(|e| format!("Inference error: {}", e))?;

        let embedding = if let Some(vals) = outputs.get("pooler_output") {
            vals
        } else if let Some(vals) = outputs.get("image_embeds") {
            vals
        } else if outputs.len() > 0 {
            &outputs[0]
        } else {
            return Err("Vision ONNX model returned no outputs".to_string());
        };

        let (_, embedding_data) = embedding
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("Failed to extract tensor: {}", e))?;

        Ok(embedding_data.to_vec())
    }

    fn preprocess_image(&self, path: &str) -> Result<Array4<f32>, String> {
        let mut flat = vec![0.0f32; CLIP_IMAGE_FLOATS];
        preprocess_original_image_to_chw(Path::new(path), &mut flat)?;
        Array4::from_shape_vec((1, 3, CLIP_IMAGE_SIZE as usize, CLIP_IMAGE_SIZE as usize), flat)
            .map_err(|e| e.to_string())
    }

    fn preprocess_dynamic_image(&self, img: DynamicImage) -> Result<Array4<f32>, String> {
        let mut flat = vec![0.0f32; CLIP_IMAGE_FLOATS];
        preprocess_dynamic_image_to_chw(img, &mut flat)?;
        Array4::from_shape_vec((1, 3, CLIP_IMAGE_SIZE as usize, CLIP_IMAGE_SIZE as usize), flat)
            .map_err(|e| e.to_string())
    }
}

pub(crate) const CLIP_IMAGE_SIZE: u32 = 224;
const CLIP_PLANE_LEN: usize = (CLIP_IMAGE_SIZE as usize) * (CLIP_IMAGE_SIZE as usize);
pub(crate) const CLIP_IMAGE_FLOATS: usize = 3 * CLIP_PLANE_LEN;

static CLIP_NORM_LUTS: OnceLock<[[f32; 256]; 3]> = OnceLock::new();

fn clip_norm_luts() -> &'static [[f32; 256]; 3] {
    CLIP_NORM_LUTS.get_or_init(|| {
        const MEAN: [f32; 3] = [0.48145466, 0.4578275, 0.40821073];
        const STD: [f32; 3] = [0.26862954, 0.26130258, 0.27577711];
        let mut luts = [[0.0f32; 256]; 3];
        for c in 0..3 {
            for v in 0..256 {
                luts[c][v] = (v as f32 / 255.0 - MEAN[c]) / STD[c];
            }
        }
        luts
    })
}

fn write_rgb224_to_chw(rgb: &[u8], out_chw: &mut [f32]) {
    let luts = clip_norm_luts();
    let r_lut = &luts[0];
    let g_lut = &luts[1];
    let b_lut = &luts[2];
    let (r_plane, rest) = out_chw.split_at_mut(CLIP_PLANE_LEN);
    let (g_plane, b_plane) = rest.split_at_mut(CLIP_PLANE_LEN);
    for (i, px) in rgb.chunks_exact(3).take(CLIP_PLANE_LEN).enumerate() {
        r_plane[i] = r_lut[px[0] as usize];
        g_plane[i] = g_lut[px[1] as usize];
        b_plane[i] = b_lut[px[2] as usize];
    }
}

/// Resizes an RGB8 buffer to 224x224 with SIMD `fast_image_resize` and writes
/// CLIP-normalized planar CHW floats directly into `out_chw` (`len >= 3 * 224 * 224`).
pub(crate) fn preprocess_rgb8_to_chw(
    raw: Vec<u8>,
    src_w: u32,
    src_h: u32,
    out_chw: &mut [f32],
) -> Result<(), String> {
    if out_chw.len() < CLIP_IMAGE_FLOATS {
        return Err("CLIP output slice too small".to_string());
    }
    if src_w == 0 || src_h == 0 || raw.len() < (src_w as usize) * (src_h as usize) * 3 {
        return Err("Invalid RGB8 image dimensions for CLIP preprocessing".to_string());
    }
    if src_w == CLIP_IMAGE_SIZE && src_h == CLIP_IMAGE_SIZE {
        write_rgb224_to_chw(&raw, out_chw);
        return Ok(());
    }

    if let Ok(src_img) = fir::images::Image::from_vec_u8(src_w, src_h, raw, fir::PixelType::U8x3) {
        let mut dst_img =
            fir::images::Image::new(CLIP_IMAGE_SIZE, CLIP_IMAGE_SIZE, fir::PixelType::U8x3);
        let opts = fir::ResizeOptions::new()
            .resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Bilinear));
        if fir::Resizer::new().resize(&src_img, &mut dst_img, &opts).is_ok() {
            write_rgb224_to_chw(dst_img.buffer(), out_chw);
            return Ok(());
        }
        // Fallback if SIMD resize fails unexpectedly.
        if let Some(fallback_rgb) = image::RgbImage::from_raw(src_w, src_h, src_img.into_vec()) {
            let resized = image::imageops::resize(
                &fallback_rgb,
                CLIP_IMAGE_SIZE,
                CLIP_IMAGE_SIZE,
                image::imageops::FilterType::Triangle,
            );
            write_rgb224_to_chw(resized.as_raw(), out_chw);
            return Ok(());
        }
    }

    Err("Failed to preprocess image for CLIP vision model".to_string())
}

/// Resizes `img` to 224x224 with SIMD `fast_image_resize` and writes CLIP-normalized
/// planar CHW floats directly into `out_chw` (`len >= 3 * 224 * 224`).
pub(crate) fn preprocess_dynamic_image_to_chw(
    img: DynamicImage,
    out_chw: &mut [f32],
) -> Result<(), String> {
    let rgb = match img {
        DynamicImage::ImageRgb8(rgb) => rgb,
        other => other.into_rgb8(),
    };
    let (src_w, src_h) = rgb.dimensions();
    preprocess_rgb8_to_chw(rgb.into_raw(), src_w, src_h, out_chw)
}

pub(crate) fn preprocess_image_bytes_to_chw(
    image_bytes: &[u8],
    out_chw: &mut [f32],
) -> Result<(), String> {
    let img = image::load_from_memory(image_bytes)
        .map_err(|e| format!("Failed to load image from memory: {}", e))?;
    preprocess_dynamic_image_to_chw(img, out_chw)
}

/// Decodes an original on-disk image for CLIP inference without requiring a cached
/// thumbnail. Uses libjpeg-turbo DCT downscaling (up to 1/8) for JPEGs before
/// SIMD-resizing to 224x224 CHW, falling back to `image::open` for other formats.
pub(crate) fn preprocess_original_image_to_chw(
    path: &Path,
    out_chw: &mut [f32],
) -> Result<(), String> {
    if let Some(path_str) = path.to_str() {
        if crate::t_image::is_jpeg_path(path_str) {
            if let Ok((rgb, w, h)) =
                crate::t_jpeg::decode_rgb8_scaled(path_str, CLIP_IMAGE_SIZE, CLIP_IMAGE_SIZE)
            {
                return preprocess_rgb8_to_chw(rgb, w, h, out_chw);
            }
        }
    }
    let img = image::open(path).map_err(|e| format!("Failed to open image: {}", e))?;
    preprocess_dynamic_image_to_chw(img, out_chw)
}

#[cfg(test)]
pub(crate) fn preprocess_bytes_batch_parallel(
    images: &[&[u8]],
    padded_batch_size: usize,
) -> Result<Array4<f32>, String> {
    let batch_slots = padded_batch_size.max(images.len());
    let mut flat = vec![0.0f32; batch_slots * CLIP_IMAGE_FLOATS];
    let workers = std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(2, 8))
        .unwrap_or(2)
        .min(images.len().max(1));

    if workers <= 1 || images.len() <= 2 {
        for (idx, bytes) in images.iter().enumerate() {
            let slot = &mut flat[idx * CLIP_IMAGE_FLOATS..(idx + 1) * CLIP_IMAGE_FLOATS];
            preprocess_image_bytes_to_chw(bytes, slot)?;
        }
    } else {
        let active_slice = &mut flat[..images.len() * CLIP_IMAGE_FLOATS];
        let mut results: Vec<Result<(), String>> = (0..images.len()).map(|_| Ok(())).collect();
        let chunk_items = images.len().div_ceil(workers);
        std::thread::scope(|s| {
            for ((img_chunk, out_chunk), res_chunk) in images
                .chunks(chunk_items)
                .zip(active_slice.chunks_mut(chunk_items * CLIP_IMAGE_FLOATS))
                .zip(results.chunks_mut(chunk_items))
            {
                s.spawn(move || {
                    for ((bytes, slot), res) in img_chunk
                        .iter()
                        .zip(out_chunk.chunks_exact_mut(CLIP_IMAGE_FLOATS))
                        .zip(res_chunk.iter_mut())
                    {
                        *res = preprocess_image_bytes_to_chw(bytes, slot);
                    }
                });
            }
        });
        for res in results {
            res?;
        }
    }

    Array4::from_shape_vec(
        (
            batch_slots,
            3,
            CLIP_IMAGE_SIZE as usize,
            CLIP_IMAGE_SIZE as usize,
        ),
        flat,
    )
    .map_err(|e| e.to_string())
}

pub struct AiState(pub Mutex<AiEngine>);

async fn verify_downloaded_file(
    path: &Path,
    expected_size: Option<u64>,
    expected_sha256: &str,
) -> Result<(), String> {
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|e| format!("Failed to inspect downloaded model file: {}", e))?;
    if let Some(expected_size) = expected_size {
        if metadata.len() != expected_size {
            return Err(format!(
                "Downloaded {} has unexpected size (expected {}, got {})",
                path.display(),
                expected_size,
                metadata.len()
            ));
        }
    }

    let path = path.to_owned();
    let hash_path = path.clone();
    let digest = tokio::task::spawn_blocking(move || file_sha256(&hash_path))
        .await
        .map_err(|e| format!("Failed to verify downloaded model file: {}", e))??;
    if digest != expected_sha256 {
        return Err(format!(
            "Downloaded {} failed integrity verification",
            path.display()
        ));
    }
    Ok(())
}

async fn get_remote_file_size(client: &reqwest::Client, url: &str) -> Option<u64> {
    let response = client
        .get(url)
        .header(RANGE, "bytes=0-0")
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;

    if let Some(content_range) = response.headers().get(CONTENT_RANGE) {
        let content_range = content_range.to_str().ok()?;
        if let Some((_, total)) = content_range.rsplit_once('/') {
            if total != "*" {
                return total.parse::<u64>().ok();
            }
        }
    }

    response.content_length()
}

async fn get_release_asset_total_size(
    client: &reqwest::Client,
    files: &[(&str, &str, &str)],
) -> Option<u64> {
    let response = client
        .get(MULTILINGUAL_RELEASE_API_URL)
        .header(USER_AGENT, "Lap")
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let value = serde_json::from_str::<serde_json::Value>(&response.text().await.ok()?).ok()?;
    let assets = value.get("assets")?.as_array()?;
    let mut total_size = 0u64;

    for (_, filename, _) in files {
        let asset = assets
            .iter()
            .find(|asset| asset.get("name").and_then(|name| name.as_str()) == Some(*filename))?;
        total_size += asset.get("size")?.as_u64()?;
    }

    Some(total_size)
}

async fn get_download_total_size(client: &reqwest::Client, files: &[(&str, &str, &str)]) -> u64 {
    if let Some(total_size) = get_release_asset_total_size(client, files).await {
        return total_size;
    }

    let mut total_size = 0u64;
    for (url, _, _) in files {
        match get_remote_file_size(client, url).await {
            Some(file_size) => total_size += file_size,
            None => return 0,
        }
    }
    total_size
}

fn is_current_multilingual_download(download_id: u64) -> bool {
    MULTILINGUAL_MODEL_DOWNLOAD_ID.load(Ordering::SeqCst) == download_id
}

fn ensure_current_multilingual_download(download_id: u64, _temp_dir: &Path) -> Result<(), String> {
    if is_current_multilingual_download(download_id) {
        return Ok(());
    }

    Err("Download canceled".to_string())
}

async fn clean_multilingual_download_temp_dirs(model_dir: &Path) {
    let Some(parent) = model_dir.parent() else {
        return;
    };
    let Some(model_name) = model_dir.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    let temp_prefix = format!("{}.download", model_name);
    let Ok(mut entries) = tokio::fs::read_dir(parent).await else {
        return;
    };

    while let Ok(Some(entry)) = entries.next_entry().await {
        let should_remove = entry
            .file_name()
            .to_str()
            .map(|name| name.starts_with(&format!("{}.", temp_prefix)))
            .unwrap_or(false);
        if should_remove {
            let _ = tokio::fs::remove_dir_all(entry.path()).await;
        }
    }
}

// Bound response-header waiting without imposing a total time limit on the body.
async fn send_model_request(
    request: reqwest::RequestBuilder,
    timeout: Duration,
) -> Result<reqwest::Response, String> {
    tokio::time::timeout(timeout, request.send())
        .await
        .map_err(|_| "Timed out waiting for model download response".to_string())?
        .map_err(|error| error.to_string())
}

// Shared by the downloader and local HTTP regression tests.
async fn open_model_download(
    client: &reqwest::Client,
    url: &str,
    path: &Path,
    existing: u64,
) -> Result<(reqwest::Response, tokio::fs::File, u64, bool), String> {
    let filename = path.display();
    let mut request = client.get(url);
    if existing > 0 {
        request = request.header(RANGE, format!("bytes={}-", existing));
    }
    let response = send_model_request(request, Duration::from_secs(60))
        .await
        .map_err(|e| format!("Failed to download {}: {}", filename, e))?;
    if response.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        // A complete, valid file was already accepted above. This partial is stale.
        tokio::fs::remove_file(&path)
            .await
            .map_err(|e| e.to_string())?;
        return Err(format!(
            "Resume data for {} is stale; retry to download again",
            filename
        ));
    }
    let response = response
        .error_for_status()
        .map_err(|e| format!("Failed to download {}: {}", filename, e))?;
    let append = existing > 0 && response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    let content_length = if response.status() == reqwest::StatusCode::PARTIAL_CONTENT {
        let range = response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        let prefix = format!("bytes {}-", existing);
        if !range.starts_with(&prefix) {
            tokio::fs::remove_file(path)
                .await
                .map_err(|e| e.to_string())?;
            return Err(format!("Invalid resume response for {}", filename));
        }
        range
            .rsplit_once('/')
            .and_then(|(_, total)| total.parse::<u64>().ok())
            .unwrap_or(0)
    } else {
        response.content_length().unwrap_or(0)
    };
    let file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(&path)
        .await
        .map_err(|e| e.to_string())?;
    Ok((response, file, content_length, append))
}

pub async fn download_multilingual_text_model(app: AppHandle) -> Result<(), String> {
    let _download_guard = MULTILINGUAL_DOWNLOAD_LOCK
        .try_lock()
        .map_err(|_| "A multilingual model download is already running".to_string())?;
    let download_id = MULTILINGUAL_MODEL_DOWNLOAD_ID.fetch_add(1, Ordering::SeqCst) + 1;
    let model_dir = AiEngine::multilingual_model_dir(&app)?;
    clean_multilingual_download_temp_dirs(&model_dir).await;
    let temp_dir = model_dir.with_extension("download");
    tokio::fs::create_dir_all(&temp_dir)
        .await
        .map_err(|e| e.to_string())?;

    let files = [
        (
            MULTILINGUAL_TEXT_MODEL_URL,
            t_common::AI_TEXT_MODEL,
            "text_model",
        ),
        (
            MULTILINGUAL_TOKENIZER_URL,
            t_common::AI_TOKENIZER,
            "tokenizer",
        ),
    ];
    let client = reqwest::Client::builder()
        .connect_timeout(MULTILINGUAL_MODEL_CONNECT_TIMEOUT)
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| format!("Failed to create download client: {}", e))?;
    let expected_total = get_download_total_size(&client, &files).await;
    let checksums = client
        .get(MULTILINGUAL_CHECKSUMS_URL)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| format!("Failed to download multilingual model checksums: {}", e))?
        .error_for_status()
        .map_err(|e| format!("Failed to download multilingual model checksums: {}", e))?
        .text()
        .await
        .map_err(|e| format!("Failed to read multilingual model checksums: {}", e))?;
    let files = files.map(|(url, filename, label)| {
        checksum_for_file(&checksums, filename).map(|checksum| (url, filename, label, checksum))
    });
    let files = files.into_iter().collect::<Result<Vec<_>, String>>()?;
    let total_files = files.len() as f64;
    let mut downloaded_total = 0u64;
    ensure_current_multilingual_download(download_id, &temp_dir)?;

    let _ = app.emit(
        "image_search_model_download_progress",
        serde_json::json!({
            "progress": 0,
            "downloadedBytes": 0,
            "totalBytes": expected_total,
            "downloadId": download_id,
            "file": "start",
        }),
    );

    for (index, (url, filename, label, expected_sha256)) in files.iter().enumerate() {
        ensure_current_multilingual_download(download_id, &temp_dir)?;
        let path = temp_dir.join(filename);
        let existing = tokio::fs::metadata(&path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        // A completed file may remain after a crash or a later file's failure.
        if existing > 0
            && verify_downloaded_file(&path, None, expected_sha256)
                .await
                .is_ok()
        {
            downloaded_total += existing;
            continue;
        }
        let (response, mut file, content_length, append) =
            open_model_download(&client, url, &path, existing).await?;
        let mut downloaded = if append { existing } else { 0 };
        downloaded_total += downloaded;
        let mut response = response;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| format!("Failed to read {}: {}", filename, e))?
        {
            if chunk.is_empty() {
                continue;
            }
            ensure_current_multilingual_download(download_id, &temp_dir)?;
            file.write_all(&chunk).await.map_err(|e| e.to_string())?;
            downloaded += chunk.len() as u64;
            downloaded_total += chunk.len() as u64;

            let file_progress = if content_length > 0 {
                (downloaded as f64 / content_length as f64).min(1.0)
            } else {
                0.0
            };
            let progress = if expected_total > 0 {
                ((downloaded_total as f64 / expected_total as f64).min(1.0) * 100.0).round() as i64
            } else {
                (((index as f64 + file_progress) / total_files) * 100.0).round() as i64
            };
            let _ = app.emit(
                "image_search_model_download_progress",
                serde_json::json!({
                    "progress": progress,
                    "downloadedBytes": downloaded_total,
                    "totalBytes": expected_total,
                    "downloadId": download_id,
                    "file": label,
                }),
            );
        }
        file.flush().await.map_err(|e| e.to_string())?;
        drop(file);
        if content_length > 0 && downloaded < content_length {
            return Err(format!(
                "Download incomplete for {}; retry to resume",
                filename
            ));
        }
        verify_downloaded_file(
            &path,
            (content_length > 0).then_some(content_length),
            expected_sha256,
        )
        .await
        .map_err(|error| {
            let _ = std::fs::remove_file(&path);
            error
        })?;

        let progress = if expected_total > 0 {
            ((downloaded_total as f64 / expected_total as f64).min(1.0) * 100.0).round() as i64
        } else {
            ((((index + 1) as f64) / total_files) * 100.0).round() as i64
        };
        let _ = app.emit(
            "image_search_model_download_progress",
            serde_json::json!({
                "progress": progress,
                "downloadedBytes": downloaded_total,
                "totalBytes": expected_total,
                "downloadId": download_id,
                "file": label,
            }),
        );
    }

    ensure_current_multilingual_download(download_id, &temp_dir)?;
    let temp_text_model_path = temp_dir.join(t_common::AI_TEXT_MODEL);
    let temp_tokenizer_path = temp_dir.join(t_common::AI_TOKENIZER);
    Tokenizer::from_file(&temp_tokenizer_path).map_err(|e| {
        let _ = std::fs::remove_dir_all(&temp_dir);
        format!("Downloaded tokenizer is invalid: {}", e)
    })?;
    if let Err(e) = AiEngine::load_session(&temp_text_model_path, "text") {
        let _ = std::fs::remove_dir_all(&temp_dir);
        return Err(format!("Downloaded text model is invalid: {}", e));
    }

    ensure_current_multilingual_download(download_id, &temp_dir)?;
    let _install_guard = MultilingualModelInstallGuard::begin();
    let backup_dir = model_dir.with_extension(format!("backup.{}", download_id));
    let _ = tokio::fs::remove_dir_all(&backup_dir).await;
    let had_existing_model = model_dir.exists();
    if had_existing_model {
        tokio::fs::rename(&model_dir, &backup_dir)
            .await
            .map_err(|e| format!("Failed to prepare existing model for replacement: {}", e))?;
    }
    if !is_current_multilingual_download(download_id) {
        if had_existing_model {
            let _ = tokio::fs::rename(&backup_dir, &model_dir).await;
        }
        let _ = tokio::fs::remove_dir_all(&temp_dir).await;
        return Err("Download canceled".to_string());
    }
    if let Err(error) = tokio::fs::rename(&temp_dir, &model_dir).await {
        if had_existing_model {
            let _ = tokio::fs::rename(&backup_dir, &model_dir).await;
        }
        return Err(format!(
            "Failed to install downloaded multilingual model: {}",
            error
        ));
    }
    if !is_current_multilingual_download(download_id) {
        if had_existing_model {
            if let Err(error) = tokio::fs::rename(&model_dir, &temp_dir).await {
                return Err(format!(
                    "Failed to cancel multilingual model installation: {}",
                    error
                ));
            }
            if let Err(error) = tokio::fs::rename(&backup_dir, &model_dir).await {
                let _ = tokio::fs::rename(&temp_dir, &model_dir).await;
                return Err(format!(
                    "Failed to restore previous multilingual model: {}",
                    error
                ));
            }
            let _ = tokio::fs::remove_dir_all(&temp_dir).await;
        } else {
            let _ = tokio::fs::remove_dir_all(&model_dir).await;
        }
        return Err("Download canceled".to_string());
    }
    let _ = tokio::fs::remove_dir_all(&backup_dir).await;

    let _ = app.emit(
        "image_search_model_download_progress",
        serde_json::json!({
            "progress": 100,
            "downloadedBytes": downloaded_total,
            "totalBytes": expected_total,
            "downloadId": download_id,
            "file": "complete",
        }),
    );

    Ok(())
}

pub async fn cancel_multilingual_text_model_download(app: AppHandle) -> Result<(), String> {
    MULTILINGUAL_MODEL_DOWNLOAD_ID.fetch_add(1, Ordering::SeqCst);
    let model_dir = AiEngine::multilingual_model_dir(&app)?;
    clean_multilingual_download_temp_dirs(&model_dir).await;
    Ok(())
}

#[cfg(test)]
mod download_resume_tests {
    use super::*;

    #[tokio::test]
    async fn staging_survives_cleanup_and_only_complete_bytes_pass_verification() {
        let root = std::env::temp_dir().join(format!(
            "lap-resume-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let model = root.join("multilingual");
        let staging = model.with_extension("download");
        let legacy = model.with_extension("download.1");
        tokio::fs::create_dir_all(&staging).await.unwrap();
        tokio::fs::create_dir_all(&legacy).await.unwrap();
        let path = staging.join("model.onnx");
        let payload = b"complete model bytes";
        let checksum = format!("{:x}", Sha256::digest(payload));
        tokio::fs::write(&path, &payload[..5]).await.unwrap();
        clean_multilingual_download_temp_dirs(&model).await;
        assert!(path.exists());
        assert!(!legacy.exists());
        assert!(
            verify_downloaded_file(&path, None, &checksum)
                .await
                .is_err()
        );
        tokio::fs::write(&path, payload).await.unwrap();
        assert!(verify_downloaded_file(&path, None, &checksum).await.is_ok());
        tokio::fs::remove_dir_all(root).await.unwrap();
    }
    async fn check_http_resume(partial: bool) {
        use std::io::{Read, Write};
        let payload = b"complete model bytes";
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = [0; 4096];
            let read = stream.read(&mut request).unwrap();
            assert!(
                String::from_utf8_lossy(&request[..read])
                    .to_lowercase()
                    .contains("range: bytes=5-")
            );
            let body = if partial { &payload[5..] } else { &payload[..] };
            let range = if partial {
                format!(
                    "Content-Range: bytes 5-{}/{}\r\n",
                    payload.len() - 1,
                    payload.len()
                )
            } else {
                String::new()
            };
            write!(
                stream,
                "HTTP/1.1 {}\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n",
                if partial {
                    "206 Partial Content"
                } else {
                    "200 OK"
                },
                range,
                body.len()
            )
            .unwrap();
            stream.write_all(body).unwrap();
        });
        let path = std::env::temp_dir().join(format!(
            "lap-http-resume-{}-{}",
            std::process::id(),
            address.port()
        ));
        tokio::fs::write(&path, &payload[..5]).await.unwrap();
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let (mut response, mut file, total, append) =
            open_model_download(&client, &format!("http://{address}/model"), &path, 5)
                .await
                .unwrap();
        assert_eq!(append, partial);
        assert_eq!(total, payload.len() as u64);
        while let Some(chunk) = response.chunk().await.unwrap() {
            file.write_all(&chunk).await.unwrap();
        }
        file.flush().await.unwrap();
        drop(file);
        assert_eq!(tokio::fs::read(&path).await.unwrap(), payload);
        let checksum = format!("{:x}", Sha256::digest(payload));
        verify_downloaded_file(&path, Some(total), &checksum)
            .await
            .unwrap();
        server.join().unwrap();
        tokio::fs::remove_file(path).await.unwrap();
    }

    #[tokio::test]
    async fn range_206_appends_missing_bytes() {
        check_http_resume(true).await;
    }

    #[tokio::test]
    async fn range_ignored_200_replaces_partial_bytes() {
        check_http_resume(false).await;
    }

    #[tokio::test]
    async fn header_timeout_releases_download_lock() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (_stream, _) = listener.accept().await.unwrap();
            std::future::pending::<()>().await;
        });
        let result = {
            let _guard = MULTILINGUAL_DOWNLOAD_LOCK.try_lock().unwrap();
            send_model_request(
                reqwest::Client::new().get(format!("http://{address}")),
                Duration::from_millis(100),
            )
            .await
        };
        assert!(result.unwrap_err().contains("Timed out"));
        assert!(MULTILINGUAL_DOWNLOAD_LOCK.try_lock().is_ok());
        server.abort();
    }

    #[tokio::test]
    async fn invalid_range_discards_partial_for_next_attempt() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            stream.read(&mut request).await.unwrap();
            stream.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-3/4\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndata").await.unwrap();
        });
        let path = std::env::temp_dir().join(format!("lap-invalid-range-{}", address.port()));
        tokio::fs::write(&path, b"part").await.unwrap();
        let client = reqwest::Client::new();
        assert!(
            open_model_download(&client, &format!("http://{address}"), &path, 4)
                .await
                .is_err()
        );
        assert!(!path.exists());
        server.await.unwrap();
    }

    #[test]
    fn simd_clip_preprocess_matches_reference_normalization() {
        let mean = [0.48145466f32, 0.4578275, 0.40821073];
        let std = [0.26862954f32, 0.26130258, 0.27577711];

        // 1. Exact 224x224 match (< 1e-6)
        let exact_img = image::RgbImage::from_fn(224, 224, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
        });
        let mut out_exact = vec![0.0f32; CLIP_IMAGE_FLOATS];
        preprocess_dynamic_image_to_chw(DynamicImage::ImageRgb8(exact_img.clone()), &mut out_exact)
            .unwrap();
        for (x, y, px) in exact_img.enumerate_pixels() {
            let idx = (y as usize) * 224 + (x as usize);
            for c in 0..3 {
                let expected = (px[c] as f32 / 255.0 - mean[c]) / std[c];
                let actual = out_exact[c * CLIP_PLANE_LEN + idx];
                assert!(
                    (actual - expected).abs() < 1e-6,
                    "mismatch at ({x},{y},c={c}): actual={actual} expected={expected}"
                );
            }
        }

        // 2. Resized 512x341 thumbnail cosine similarity > 0.999 vs reference Triangle resize
        let big_img = image::RgbImage::from_fn(512, 341, |x, y| {
            image::Rgb([
                ((x * 3 + y) % 256) as u8,
                ((x + y * 5) % 256) as u8,
                ((x * 2 + y * 2) % 256) as u8,
            ])
        });
        let jpeg = crate::t_jpeg::encode_rgb8(&big_img, 85).unwrap();
        let ref_img = image::load_from_memory(&jpeg)
            .unwrap()
            .resize_exact(224, 224, image::imageops::FilterType::Triangle)
            .to_rgb8();
        let mut ref_vec = vec![0.0f32; CLIP_IMAGE_FLOATS];
        for (x, y, px) in ref_img.enumerate_pixels() {
            let idx = (y as usize) * 224 + (x as usize);
            for c in 0..3 {
                ref_vec[c * CLIP_PLANE_LEN + idx] = (px[c] as f32 / 255.0 - mean[c]) / std[c];
            }
        }
        let mut simd_vec = vec![0.0f32; CLIP_IMAGE_FLOATS];
        preprocess_image_bytes_to_chw(&jpeg, &mut simd_vec).unwrap();

        let dot: f64 = ref_vec
            .iter()
            .zip(simd_vec.iter())
            .map(|(a, b)| (*a as f64) * (*b as f64))
            .sum();
        let norm_a = ref_vec.iter().map(|a| (*a as f64).powi(2)).sum::<f64>().sqrt();
        let norm_b = simd_vec.iter().map(|b| (*b as f64).powi(2)).sum::<f64>().sqrt();
        let cosine = dot / (norm_a * norm_b);
        assert!(cosine > 0.999, "expected cosine > 0.999, got {cosine}");
    }

    #[test]
    fn original_image_preprocess_uses_turbo_jpeg_and_png_fallback() {
        let dir = std::env::temp_dir().join(format!(
            "lap-orig-clip-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // Large 2048x1365 JPEG so libjpeg-turbo exercises 1/4 or 1/8 DCT scaling.
        let big_img = image::RgbImage::from_fn(2048, 1365, |x, y| {
            image::Rgb([
                ((x / 8) % 256) as u8,
                ((y / 6) % 256) as u8,
                (((x + y) / 14) % 256) as u8,
            ])
        });
        let jpg_path = dir.join("sample.jpg");
        let jpg_bytes = crate::t_jpeg::encode_rgb8(&big_img, 90).unwrap();
        std::fs::write(&jpg_path, &jpg_bytes).unwrap();

        let mut turbo_vec = vec![0.0f32; CLIP_IMAGE_FLOATS];
        preprocess_original_image_to_chw(&jpg_path, &mut turbo_vec).unwrap();

        let mut ref_vec = vec![0.0f32; CLIP_IMAGE_FLOATS];
        preprocess_dynamic_image_to_chw(DynamicImage::ImageRgb8(big_img), &mut ref_vec).unwrap();

        let dot: f64 = ref_vec
            .iter()
            .zip(turbo_vec.iter())
            .map(|(a, b)| (*a as f64) * (*b as f64))
            .sum();
        let norm_a = ref_vec.iter().map(|a| (*a as f64).powi(2)).sum::<f64>().sqrt();
        let norm_b = turbo_vec.iter().map(|b| (*b as f64).powi(2)).sum::<f64>().sqrt();
        let cosine = dot / (norm_a * norm_b);
        assert!(
            cosine > 0.995,
            "expected DCT-scaled JPEG cosine > 0.995 vs full decode, got {cosine}"
        );

        // Non-JPEG (PNG) path falls back cleanly to `image::open`.
        let png_path = dir.join("sample.png");
        let small_png = image::RgbImage::from_fn(300, 200, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        small_png.save(&png_path).unwrap();
        let mut png_vec = vec![0.0f32; CLIP_IMAGE_FLOATS];
        preprocess_original_image_to_chw(&png_path, &mut png_vec).unwrap();
        assert!(png_vec.iter().any(|&v| v.abs() > 0.01));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_embedding_pipeline_benchmark() {
        if std::env::var("LAP_TEST_EMBED_BENCH").ok().as_deref() != Some("1") {
            return;
        }
        let model_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("models")
            .join(t_common::AI_VISION_MODEL);
        assert!(model_path.exists(), "vision model missing at {:?}", model_path);

        // Generate 256 synthetic 512x341 JPEG thumbnails in RAM
        let thumbs: Vec<Vec<u8>> = (0..256u32)
            .map(|i| {
                let img = image::RgbImage::from_fn(512, 341, |x, y| {
                    image::Rgb([
                        ((x + i * 7) % 256) as u8,
                        ((y + i * 13) % 256) as u8,
                        (((x ^ y) + i * 3) % 256) as u8,
                    ])
                });
                crate::t_jpeg::encode_rgb8(&img, 85).unwrap()
            })
            .collect();
        let slices: Vec<&[u8]> = thumbs.iter().map(|b| b.as_slice()).collect();

        let session = AiEngine::load_session(&model_path, "vision").unwrap();
        let mut engine = AiEngine::new();
        engine.vision_model = Some(session);

        // Warm up GPU plan
        let warmup = preprocess_bytes_batch_parallel(&slices[..16], 16).unwrap();
        let _ = engine.run_vision_model_batch(warmup).unwrap();

        // 1. Baseline: legacy serial 1-thread pure-Rust resize_exact + sync batch=16 GPU
        let mean = [0.48145466f32, 0.4578275, 0.40821073];
        let std = [0.26862954f32, 0.26130258, 0.27577711];
        let t_base = std::time::Instant::now();
        let mut base_prep_ms = 0.0f64;
        let mut base_gpu_ms = 0.0f64;
        for chunk in slices.chunks(16) {
            let tp = std::time::Instant::now();
            let mut arr = ndarray::Array::zeros((chunk.len(), 3, 224, 224));
            for (b, bytes) in chunk.iter().enumerate() {
                let img = image::load_from_memory(bytes)
                    .unwrap()
                    .resize_exact(224, 224, image::imageops::FilterType::Triangle)
                    .to_rgb8();
                for (x, y, px) in img.enumerate_pixels() {
                    arr[[b, 0, y as usize, x as usize]] = (px[0] as f32 / 255.0 - mean[0]) / std[0];
                    arr[[b, 1, y as usize, x as usize]] = (px[1] as f32 / 255.0 - mean[1]) / std[1];
                    arr[[b, 2, y as usize, x as usize]] = (px[2] as f32 / 255.0 - mean[2]) / std[2];
                }
            }
            base_prep_ms += tp.elapsed().as_secs_f64() * 1000.0;
            let tg = std::time::Instant::now();
            let out = engine.run_vision_model_batch(arr).unwrap();
            assert_eq!(out.len(), chunk.len());
            base_gpu_ms += tg.elapsed().as_secs_f64() * 1000.0;
        }
        let base_s = t_base.elapsed().as_secs_f64();
        println!(
            "[BASELINE serial prep + sync batch=16] 256 imgs: {:.3}s ({:.1} img/s) | prep={:.1}ms gpu={:.1}ms",
            base_s,
            256.0 / base_s,
            base_prep_ms,
            base_gpu_ms
        );

        // 2. Compare pipelined parallel SIMD+LUT at batch sizes 16, 32, 64
        for batch_size in [16usize, 32, 64] {
            // Warm up this batch size once
            let wu = preprocess_bytes_batch_parallel(&slices[..batch_size], batch_size).unwrap();
            let _ = engine.run_vision_model_batch(wu).unwrap();

            let t_pipe = std::time::Instant::now();
            let mut gpu_ms = 0.0f64;
            let (tx, rx) = std::sync::mpsc::sync_channel::<Array4<f32>>(2);
            std::thread::scope(|s| {
                let slices_ref = &slices;
                s.spawn(move || {
                    for chunk in slices_ref.chunks(batch_size) {
                        let arr = preprocess_bytes_batch_parallel(chunk, batch_size).unwrap();
                        if tx.send(arr).is_err() {
                            break;
                        }
                    }
                });
                while let Ok(arr) = rx.recv() {
                    let tg = std::time::Instant::now();
                    let out = engine.run_vision_model_batch(arr).unwrap();
                    assert_eq!(out.len(), batch_size);
                    gpu_ms += tg.elapsed().as_secs_f64() * 1000.0;
                }
            });
            let pipe_s = t_pipe.elapsed().as_secs_f64();
            println!(
                "[OPTIMIZED parallel SIMD+LUT + double-buffered batch={batch_size}] 256 imgs: {:.3}s ({:.1} img/s) | gpu={:.1}ms ({:.1}% GPU busy)",
                pipe_s,
                256.0 / pipe_s,
                gpu_ms,
                (gpu_ms / (pipe_s * 1000.0)) * 100.0
            );
        }

        // 3. Optional unthumbnailed full-res JPEG benchmark when LAP_TEST_EMBED_ORIG_DIR is set.
        if let Ok(orig_dir) = std::env::var("LAP_TEST_EMBED_ORIG_DIR") {
            let mut jpegs: Vec<PathBuf> = std::fs::read_dir(&orig_dir)
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.to_str().is_some_and(crate::t_image::is_jpeg_path))
                .collect();
            jpegs.sort();
            jpegs.truncate(32);
            if jpegs.len() >= 16 {
                let n = (jpegs.len() / 16) * 16;
                let jpegs = &jpegs[..n];

                // Baseline: serial image::open + Triangle resize + batch=1 GPU (legacy fallback_ids path)
                let t_legacy = std::time::Instant::now();
                for path in jpegs {
                    let img = image::open(path)
                        .unwrap()
                        .resize_exact(224, 224, image::imageops::FilterType::Triangle)
                        .to_rgb8();
                    let mut arr = ndarray::Array::zeros((1, 3, 224, 224));
                    for (x, y, px) in img.enumerate_pixels() {
                        arr[[0, 0, y as usize, x as usize]] =
                            (px[0] as f32 / 255.0 - mean[0]) / std[0];
                        arr[[0, 1, y as usize, x as usize]] =
                            (px[1] as f32 / 255.0 - mean[1]) / std[1];
                        arr[[0, 2, y as usize, x as usize]] =
                            (px[2] as f32 / 255.0 - mean[2]) / std[2];
                    }
                    let out = engine.run_vision_model_batch(arr).unwrap();
                    assert_eq!(out.len(), 1);
                }
                let legacy_s = t_legacy.elapsed().as_secs_f64();

                // Optimized: parallel libjpeg-turbo DCT 1/8 + SIMD + double-buffered batch=16 GPU
                let t_opt = std::time::Instant::now();
                let workers = std::thread::available_parallelism()
                    .map(|c| (c.get() / 2).clamp(2, 8))
                    .unwrap_or(2);
                let (tx, rx) = std::sync::mpsc::sync_channel::<Array4<f32>>(2);
                std::thread::scope(|s| {
                    s.spawn(move || {
                        for chunk in jpegs.chunks(16) {
                            let mut flat = vec![0.0f32; 16 * CLIP_IMAGE_FLOATS];
                            let per_w = chunk.len().div_ceil(workers.min(chunk.len()));
                            std::thread::scope(|inner| {
                                for (p_slice, out_slice) in chunk
                                    .chunks(per_w)
                                    .zip(flat.chunks_mut(per_w * CLIP_IMAGE_FLOATS))
                                {
                                    inner.spawn(move || {
                                        for (p, slot) in p_slice
                                            .iter()
                                            .zip(out_slice.chunks_exact_mut(CLIP_IMAGE_FLOATS))
                                        {
                                            preprocess_original_image_to_chw(p, slot).unwrap();
                                        }
                                    });
                                }
                            });
                            let arr = Array4::from_shape_vec((16, 3, 224, 224), flat).unwrap();
                            if tx.send(arr).is_err() {
                                break;
                            }
                        }
                    });
                    while let Ok(arr) = rx.recv() {
                        let out = engine.run_vision_model_batch(arr).unwrap();
                        assert_eq!(out.len(), 16);
                    }
                });
                let opt_s = t_opt.elapsed().as_secs_f64();
                println!(
                    "[UNTHUMBNAILED ORIGINALS n={n}] legacy serial image::open+b1={:.3}s ({:.1} img/s) vs parallel turbo+SIMD+b16={:.3}s ({:.1} img/s) => {:.2}x faster",
                    legacy_s,
                    n as f64 / legacy_s,
                    opt_s,
                    n as f64 / opt_s,
                    legacy_s / opt_s
                );
            }
        }
    }
}
