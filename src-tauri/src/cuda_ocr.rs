//! Thread-safe holder for the native CUDA OCR engines (`ocr_engine`, the ocr-rs crate).
//!
//! Each engine owns opaque `*mut` driver handles (cuBLASLt context, instantiated CUDA graph), so the
//! compiler cannot prove it is `Send` even though the driver API itself is thread-safe on a context.
//! Every call goes through the `Mutex` in `commands::ocr::OcrState`, which means the value is never
//! touched by two threads at once; the assertion below is what lets it live in Tauri's state, which
//! requires `Send + Sync`.
//!
//! One enumeration instead of three separate state cells: the engines are mutually exclusive (each
//! holds a full copy of its weights in VRAM), and the pick is decided by the catalog entry, so a
//! single cell also means a single lock and a single unload path.

use std::path::Path;

use anyhow::Result;
use ocr_engine::backend::dots_native::DotsNativeBackend;
use ocr_engine::backend::paddle_native::PaddleNativeBackend;
use ocr_engine::backend::rust_cuda_backend::RustCudaBackend;
use ocr_engine::backend::{InferResult, OcrBackend};

pub enum NativeOcr {
    /// GLM-OCR: CogViT vision tower + glm4 decoder, the engine in `engine/gpu`.
    Glm(Box<RustCudaBackend>),
    /// dots.ocr: same tower idea, different prompt and tokenizer plumbing.
    Dots(Box<DotsNativeBackend>),
    /// PaddleOCR-VL (1.6 and 1.8 share every constant; the weights carry the differences).
    Paddle(Box<PaddleNativeBackend>),
}

unsafe impl Send for NativeOcr {}

impl NativeOcr {
    /// Pick the engine for a catalog id. Ids are ours, so matching on the prefix is enough and does
    /// not depend on how the model directory happens to be named on disk.
    pub fn for_model(model_id: &str) -> Option<Self> {
        let id = model_id.to_ascii_lowercase();
        if id.starts_with("paddleocr") {
            Some(Self::Paddle(Box::new(PaddleNativeBackend::new())))
        } else if id.contains("dots") {
            Some(Self::Dots(Box::new(DotsNativeBackend::new())))
        } else if id.contains("glm") {
            Some(Self::Glm(Box::new(RustCudaBackend::new())))
        } else {
            None
        }
    }

    /// Upload the weights ahead of the first crop. Only the GLM engine exposes an explicit preload;
    /// the other two load on their first inference.
    pub fn preload(&mut self, model_root: &Path) -> Result<()> {
        match self {
            Self::Glm(b) => b.preload(model_root),
            _ => Ok(()),
        }
    }

    /// Run one image, handing the decoded text to `on_piece` as it arrives. The GLM engine streams
    /// token by token; the other two return their text in one piece, which is what the reference
    /// pipeline does as well.
    pub fn infer_streaming(
        &mut self,
        model_root: &Path,
        image_path: &Path,
        on_piece: &mut dyn FnMut(&str),
    ) -> Result<InferResult> {
        match self {
            Self::Glm(b) => b.infer_streaming(model_root, image_path, on_piece),
            Self::Dots(b) => {
                let res = b.infer(model_root, image_path, 0, 0)?;
                on_piece(&res.text);
                Ok(res)
            }
            Self::Paddle(b) => {
                let res = b.infer(model_root, image_path, 0, 0)?;
                on_piece(&res.text);
                Ok(res)
            }
        }
    }
}

/// Whether a usable CUDA device exists. Cached: the probe initialises the driver once and the
/// answer cannot change while the app runs. On a machine without an NVIDIA GPU (or without a driver)
/// there is no OCR engine at all, so this flag gates the whole feature.
pub fn available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(ocr_engine::backend::rust_cuda_backend::cuda_available)
}

#[cfg(test)]
mod smoke {
    //! End-to-end check of the glue this module owns: catalog id -> engine -> weights -> text.
    //!
    //! Ignored by default (it needs the GPU and the real model folders). Run with
    //! `XDOC_OCR_MODELS=E:\models cargo test --release --lib smoke -- --ignored --nocapture`.
    //! The expected character counts are the ones the standalone ocr-rs CLI prints for the same
    //! image, so a mismatch means the glue picked the wrong engine or the wrong directory.

    use super::*;
    use std::path::PathBuf;

    /// The app sets this at startup; a test binary runs from `src-tauri`, where `lib\` holds neither
    /// the loader DLLs nor the engine's vision graph, so resolve it the same way the app does.
    fn ensure_ggml_dir() {
        if std::env::var_os("GGML_LIB_DIR").is_none() {
            if let Some(dir) = crate::commands::resolve_ggml_dir() {
                std::env::set_var("GGML_LIB_DIR", dir);
            }
        }
    }

    /// Free VRAM after the previous engine went away: what tells a leak apart from a slow load.
    fn vram_note() -> String {
        std::process::Command::new("nvidia-smi")
            .args(["--query-gpu=memory.used", "--format=csv,noheader"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    fn model_root(repo_dir: &str) -> PathBuf {        PathBuf::from(std::env::var("XDOC_OCR_MODELS").expect("set XDOC_OCR_MODELS"))
            .join(repo_dir)
    }

    #[test]
    #[ignore]
    fn four_models_produce_the_reference_text() {
        ensure_ggml_dir();
        let image = PathBuf::from(
            std::env::var("XDOC_OCR_IMAGE")
                .unwrap_or_else(|_| r"D:\Codebase\glmocr-rs\bench_crops\q00_paper.png".to_string()),
        );
        // (catalog id, repo dir, expected chars from the reference run)
        let cases = [
            ("glm-ocr", "glm-ocr", 1465usize),
            ("paddleocr-vl-1.6", "paddleocr-vl-1.6", 1470),
            ("paddleocr-vl-1.8", "paddleocr-vl-1.8", 1578),
            ("dots-ocr", "dots-ocr", 1501),
        ];

        for (id, dir, want) in cases {
            // `XDOC_OCR_ONLY=<substring>` narrows the run to one model, which is how a failure is
            // told apart from state left behind by the previously loaded engine.
            // `XDOC_OCR_ONLY` takes a comma separated list of substrings so any pair can be tried.
            if let Ok(only) = std::env::var("XDOC_OCR_ONLY") {
                let keep = only.split(',').any(|o| !o.is_empty() && id.contains(o.trim()));
                if !keep {
                    continue;
                }
            }
            // Scoped so the previous engine is dropped before the next one loads: two engines alive
            // at once is not a supported state (each keeps a full KV arena and its own ggml context).
            {
                let mut backend = NativeOcr::for_model(id).expect("catalog id has no engine");
                let root = model_root(dir);
                backend.preload(&root).expect("preload");
                let mut streamed = String::new();
                let mut pieces = 0usize;
                let res = backend
                    .infer_streaming(&root, &image, &mut |piece| {
                        pieces += 1;
                        streamed.push_str(piece);
                    })
                    .unwrap_or_else(|e| panic!("{id}: inference failed: {e}"));
                let chars = res.text.chars().count();
                eprintln!(
                    "[smoke] {id} -> {} chars (streamed {} in {} pieces)",
                    chars,
                    streamed.chars().count(),
                    pieces
                );
                assert_eq!(chars, want, "{id}: text length drifted from the reference run");
                assert_eq!(streamed, res.text, "{id}: streamed text != final text");
            }
            eprintln!("[smoke] after {id}: {}", vram_note());
            // Release the whole CUDA backend, the way a model switch does, and show what the card
            // holds afterwards: the point of the switch path is that this returns to the idle figure.
            let freed = ocr_engine::engine::gpu::mm_ref::MmRef::teardown();
            eprintln!("[smoke]   released backend={freed}: {}", vram_note());
        }
    }
}
