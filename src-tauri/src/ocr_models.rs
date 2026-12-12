//! OCR model catalog.
//!
//! All model definitions live in `src-tauri/ocr_models.json` (embedded at compile
//! time via `include_str!`). To add or update an OCR model, edit that JSON file
//! only — no changes to this file or any consuming code are required.
//!
//! The JSON is parsed once on first access and the resulting values are leaked to
//! obtain `&'static` references, so the rest of the codebase can keep treating the
//! catalog exactly like the old hard-coded `&'static` tables.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrEngine {
    RustCuda,
    PaddleRust,
    Ppocrv6,
}

impl Default for OcrEngine { fn default() -> Self { Self::RustCuda } }

impl OcrEngine {
    /// Value surfaced to the frontend in `OcrModelInfo.engine`.
    pub fn as_str(self) -> &'static str {
        match self {

            Self::RustCuda => "rust_cuda",
            Self::PaddleRust => "paddle_rust",
            Self::Ppocrv6 => "ppocrv6",
        }
    }

    /// Engines that need an NVIDIA device.
    #[allow(dead_code)]
    pub fn is_native(self) -> bool {
        matches!(self, Self::RustCuda | Self::PaddleRust)
    }
}

impl std::str::FromStr for OcrEngine {
    type Err = ();
    /// Unknown engine names fall back to the in-house CUDA engine.
    fn from_str(s: &str) -> Result<Self, ()> {
        match s.trim().to_ascii_lowercase().as_str() {
            "rust_cuda" | "rust-cuda" | "rustcuda" => Ok(Self::RustCuda),
            "paddle_rust" | "paddle-rust" | "paddlerust" => Ok(Self::PaddleRust),
            "ppocrv6" => Ok(Self::Ppocrv6),
            _ => Ok(Self::RustCuda),
        }
    }
}

// ── Public catalog types (kept with `&'static str` fields for zero-churn consumers) ──

/// One vision-OCR entry. Every entry runs on the in-house CUDA stack.
#[derive(Debug, Clone, Serialize)]
pub struct OcrModelSpec {
    pub label: &'static str,
    pub id: &'static str,
    /// Which native backend executes this entry: `rust_cuda` for the GLM engine, `paddle_rust` for
    /// PaddleOCR-VL. Both are built into the same `ocr-rs` crate.
    pub engine: OcrEngine,
    /// Ids this entry also answers to. A database written by an older build may hold the id of a
    /// retired sibling (`glm-ocr-rust-cuda`), which has to keep resolving to the same weights.
    pub aliases: &'static [&'static str],
    pub repo_id: &'static str,
    pub text_model_q8: &'static str,
    pub text_model_f16: Option<&'static str>,
    pub mmproj_q8: &'static str,
    pub mmproj_f16: Option<&'static str>,
    pub prompt_template: &'static str,
    pub eos_token_ids: &'static [i32],
    pub n_vocab: usize,
    pub n_ctx: u32,
    pub params: &'static str,
    pub description: &'static str,
    /// Whether the model performs end-to-end (page-level) document parsing. No shipping entry
    /// carries this today.
    pub end_to_end: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ppocrv6Size { Tiny, Small, Medium }

impl Default for Ppocrv6Size { fn default() -> Self { Self::Medium } }

#[derive(Debug, Clone, Serialize)]
pub struct Ppocrv6ModelInfo {
    pub size: Ppocrv6Size,
    pub label: &'static str,
    pub id: &'static str,
    /// ModelScope repo for detection model (contains inference.onnx)
    pub det_repo: &'static str,
    /// ModelScope repo for recognition model (contains inference.onnx + inference.yml)
    pub rec_repo: &'static str,
    /// Local file name for detection ONNX (renamed from inference.onnx)
    pub det_onnx: &'static str,
    /// Local file name for recognition ONNX (renamed from inference.onnx)
    pub rec_onnx: &'static str,
    /// Local file name for recognition config (renamed from inference.yml, contains char dict)
    pub rec_yml: &'static str,
    pub params: &'static str,
    pub description: &'static str,
}

// ── Raw (owned) JSON representation ──────────────────────────────────────

#[derive(Deserialize)]
struct RawCatalog {
    models: Vec<RawModel>,
    ppocrv6: Vec<RawPpocrv6Model>,
}

#[derive(Deserialize)]
struct RawModel {
    label: String,
    id: String,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    engine: Option<String>,
    repo_id: String,
    text_model_q8: String,
    text_model_f16: Option<String>,
    mmproj_q8: String,
    mmproj_f16: Option<String>,
    prompt_template: String,
    eos_token_ids: Vec<i32>,
    n_vocab: usize,
    n_ctx: u32,
    params: String,
    description: String,
    #[serde(default)]
    end_to_end: bool,
}

#[derive(Deserialize)]
struct RawPpocrv6Model {
    size: Ppocrv6Size,
    label: String,
    id: String,
    det_repo: String,
    rec_repo: String,
    det_onnx: String,
    rec_onnx: String,
    rec_yml: String,
    params: String,
    description: String,
}

// ── Catalog loading (parse once, leak to `&'static`) ─────────────────────

/// The catalog JSON, embedded into the binary at compile time.
const CATALOG_JSON: &str = include_str!("../ocr_models.json");

struct Catalog {
    models: &'static [OcrModelSpec],
    ppocrv6: &'static [Ppocrv6ModelInfo],
}

static CATALOG: OnceLock<Catalog> = OnceLock::new();

fn leak_str(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn leak_opt(s: Option<String>) -> Option<&'static str> {
    s.map(leak_str)
}

fn load_catalog() -> Catalog {
    let raw: RawCatalog = serde_json::from_str(CATALOG_JSON)
        .expect("Failed to parse embedded ocr_models.json — check its syntax");

    let models: Vec<OcrModelSpec> = raw.models.into_iter().map(|m| OcrModelSpec {
        label: leak_str(m.label),
        id: leak_str(m.id),
        engine: m.engine.as_deref().unwrap_or("rust_cuda").parse().unwrap_or(OcrEngine::RustCuda),
        aliases: Box::leak(
            m.aliases.into_iter().map(leak_str).collect::<Vec<&'static str>>().into_boxed_slice(),
        ),
        repo_id: leak_str(m.repo_id),
        text_model_q8: leak_str(m.text_model_q8),
        text_model_f16: leak_opt(m.text_model_f16),
        mmproj_q8: leak_str(m.mmproj_q8),
        mmproj_f16: leak_opt(m.mmproj_f16),
        prompt_template: leak_str(m.prompt_template),
        eos_token_ids: Box::leak(m.eos_token_ids.into_boxed_slice()),
        n_vocab: m.n_vocab,
        n_ctx: m.n_ctx,
        params: leak_str(m.params),
        description: leak_str(m.description),
        end_to_end: m.end_to_end,
    }).collect();

    let ppocrv6: Vec<Ppocrv6ModelInfo> = raw.ppocrv6.into_iter().map(|m| Ppocrv6ModelInfo {
        size: m.size,
        label: leak_str(m.label),
        id: leak_str(m.id),
        det_repo: leak_str(m.det_repo),
        rec_repo: leak_str(m.rec_repo),
        det_onnx: leak_str(m.det_onnx),
        rec_onnx: leak_str(m.rec_onnx),
        rec_yml: leak_str(m.rec_yml),
        params: leak_str(m.params),
        description: leak_str(m.description),
    }).collect();

    Catalog {
        models: Box::leak(models.into_boxed_slice()),
        ppocrv6: Box::leak(ppocrv6.into_boxed_slice()),
    }
}

fn catalog() -> &'static Catalog {
    CATALOG.get_or_init(load_catalog)
}

/// All vision-OCR models defined in the catalog.
pub fn models() -> &'static [OcrModelSpec] {
    catalog().models
}

/// All PP-OCRv6 (ONNX) OCR models defined in the catalog.
pub fn ppocrv6_models() -> &'static [Ppocrv6ModelInfo] {
    catalog().ppocrv6
}

// ── Lookups ──────────────────────────────────────────────────────────────

/// Resolve an id, including the aliases an entry also answers to. A stored selection has to keep
/// resolving to the same weights.
pub fn find_model(id: &str) -> Option<&'static OcrModelSpec> {
    models().iter().find(|m| m.id == id || m.aliases.contains(&id))
}

#[allow(dead_code)]
pub fn find_ppocrv6_model(size: Ppocrv6Size) -> &'static Ppocrv6ModelInfo {
    let models = ppocrv6_models();
    models.iter().find(|m| m.size == size).unwrap_or(&models[0])
}

pub fn find_ppocrv6_model_by_id(id: &str) -> Option<&'static Ppocrv6ModelInfo> {
    ppocrv6_models().iter().find(|m| m.id == id)
}

#[allow(dead_code)]
pub fn all_ocr_model_ids() -> Vec<&'static str> {
    let mut ids: Vec<&'static str> = Vec::new();
    for m in models() {
        ids.push(m.id);
        ids.extend(m.aliases.iter().copied());
    }
    ids.extend(ppocrv6_models().iter().map(|m| m.id));
    ids
}
