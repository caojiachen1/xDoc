//! Thread-safe holder for the in-process CUDA OCR engine (`glmocr_rs::RustCudaBackend`).
//!
//! The engine owns opaque `*mut` driver handles (cuBLASLt context, instantiated CUDA graph), so the
//! compiler cannot prove it is `Send` even though the driver API itself is thread-safe on a context.
//! Every call goes through the `Mutex` in `commands::ocr::OcrState`, which means the value is never
//! touched by two threads at once; the assertion below is what lets it live in Tauri's state, which
//! requires `Send + Sync`.

use glmocr_rs::backend::rust_cuda_backend::RustCudaBackend;

pub struct CudaBackend(pub RustCudaBackend);

unsafe impl Send for CudaBackend {}

/// Whether a usable CUDA device exists. Cached: the probe initialises the driver once and the
/// answer cannot change while the app runs. On a machine without an NVIDIA GPU (or without a
/// driver) this is the flag that keeps the rust-cuda entry out of reach and drives the llama.cpp
/// fallback in `commands::ocr::init_ocr`.
pub fn available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(glmocr_rs::backend::rust_cuda_backend::cuda_available)
}
