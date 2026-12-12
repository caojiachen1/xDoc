//! Command module — domain-based split of all Tauri commands.
//!
//! Sub-modules:
//!   pdf      — PDF text extraction, rendering, thumbnails, outline, annotations export
//!   model    — ONNX model loading, layout detection, model download
//!   ocr      — OCR backend init, region recognition, model download
//!   paper    — Paper library management (import, delete, rename)
//!   settings — Settings DB, reading sessions, journal ranking, annotation persistence
//!   grobid   — Grobid academic paper parsing engine
//!   misc     — Miscellaneous utilities (git check, file ops, sentence splitting)

pub(crate) mod assets;
pub(crate) mod env_check;
pub(crate) mod grobid;
pub(crate) mod grobid_rust;
pub(crate) mod misc;
pub(crate) mod model;
pub(crate) mod ocr;
pub(crate) mod paper;
pub(crate) mod pdf;
pub(crate) mod search;
pub(crate) mod settings;
pub(crate) mod title_crf;

// ── Shared types ───────────────────────────────────────────────────────────

use std::{
    collections::{HashMap, HashSet},
    env,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

use async_trait::async_trait;
use base64::Engine;
use image::{DynamicImage, ImageFormat};
use models_cat::asynchronous::{Progress, ProgressUnit};
use models_cat::OpsError;
use pdfium_render::prelude::*;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

#[derive(Serialize, Clone)]
pub struct LayoutBox {
    pub cls_id: u32,
    pub score: f32,
    pub xmin: f32,
    pub ymin: f32,
    pub xmax: f32,
    pub ymax: f32,
    pub read_order: u32,
    /// Quadrilateral corners for PP-DocLayoutV4 (original-image pixels).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quad: Option<[[f32; 2]; 4]>,
}

/// Cache-key tag for the layout engine. There is only one engine — the native
/// Rust one — but the tag stays in the keys so caches written by older builds
/// cannot be mistaken for new results.
pub(crate) const LAYOUT_ENGINE_TAG: &str = "v4";

#[derive(Serialize, Clone)]
pub struct TextSegment {
    pub text: String,
    pub xmin: f32,
    pub ymin: f32,
    pub xmax: f32,
    pub ymax: f32,
}

#[derive(Serialize, Clone)]
pub struct ExtractContentResponse {
    pub width: u32,
    pub height: u32,
    pub preview_data_url: String,
    pub page_index: u32,
    pub page_count: u32,
    pub segments: Vec<TextSegment>,
    /// Layout boxes for this page (empty when layout detection failed).
    pub boxes: Vec<LayoutBox>,
    /// Set when layout detection failed and the response fell back to
    /// text-only paragraphs. The UI can surface this instead of silently
    /// showing a page without boxes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_warning: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct DetectionResponse {
    pub width: u32,
    pub height: u32,
    pub preview_data_url: String,
    pub source_type: String,
    pub page_index: u32,
    pub page_count: u32,
    pub boxes: Vec<LayoutBox>,
}

#[derive(Clone)]
pub(crate) struct CachedInference {
    pub boxes: Vec<LayoutBox>,
    pub width: u32,
    pub height: u32,
    pub source_type: String,
    pub page_count: u32,
    pub preview_data_url: Option<String>,
}

// ── State structs (managed by Tauri) ──────────────────────────────────────

pub struct ModelState {
    pub v4: Arc<tokio::sync::Mutex<Option<V4Engine>>>,
    pub inference_cache: Arc<Mutex<HashMap<String, CachedInference>>>,
    pub response_cache: Arc<Mutex<HashMap<String, ExtractContentResponse>>>,
    pub prefetch_tasks: Arc<Mutex<HashSet<String>>>,
}

/// The only layout engine: CUDA when the startup probe finds a driver, a device
/// and NVRTC, the AVX-512 CPU executor otherwise. The choice is made by the
/// probe, never by the user.
pub(crate) enum V4Engine {
    Cuda(crate::ppdl_rust::RustPpdl),
    Cpu(crate::ppdl_rust::RustPpdlCpu),
}

// ── Model download progress types ─────────────────────────────────────────

#[derive(Serialize, Clone)]
pub(crate) struct ModelDownloadProgress {
    pub model_type: String,
    pub filename: String,
    pub current: u64,
    pub total: u64,
    pub progress: f64,
    pub status: String,
    pub message: String,
}

#[derive(Clone)]
pub(crate) struct TauriProgress {
    pub app: AppHandle,
    pub model_type: String,
}

#[async_trait]
impl Progress for TauriProgress {
    async fn on_start(&mut self, unit: &ProgressUnit) -> std::result::Result<(), OpsError> {
        let _ = self.app.emit(
            "model-download-progress",
            ModelDownloadProgress {
                model_type: self.model_type.clone(),
                filename: unit.filename().to_string(),
                current: 0,
                total: unit.total_size(),
                progress: 0.0,
                status: "downloading".to_string(),
                message: format!("开始下载 {}", unit.filename()),
            },
        );
        Ok(())
    }

    async fn on_progress(&mut self, unit: &ProgressUnit) -> std::result::Result<(), OpsError> {
        let pct = if unit.total_size() > 0 {
            (unit.current() as f64 / unit.total_size() as f64) * 100.0
        } else {
            0.0
        };
        let _ = self.app.emit(
            "model-download-progress",
            ModelDownloadProgress {
                model_type: self.model_type.clone(),
                filename: unit.filename().to_string(),
                current: unit.current(),
                total: unit.total_size(),
                progress: pct,
                status: "downloading".to_string(),
                message: format!("下载中 {} ({:.1}%)", unit.filename(), pct),
            },
        );
        Ok(())
    }

    async fn on_finish(&mut self, unit: &ProgressUnit) -> std::result::Result<(), OpsError> {
        let _ = self.app.emit(
            "model-download-progress",
            ModelDownloadProgress {
                model_type: self.model_type.clone(),
                filename: unit.filename().to_string(),
                current: unit.total_size(),
                total: unit.total_size(),
                progress: 100.0,
                status: "file_completed".to_string(),
                message: format!("{} 下载完成", unit.filename()),
            },
        );
        Ok(())
    }
}

// ── Shared helper functions ────────────────────────────────────────────────

pub(crate) fn threshold_cache_key(threshold: f32) -> i32 {
    (threshold * 1000.0).round() as i32
}

pub(crate) fn make_cache_key(
    file_path: &str,
    page_index: u32,
    threshold: f32,
) -> String {
    // Include the file fingerprint so replacing a PDF in place invalidates
    // cached boxes and previews instead of serving content from the old file.
    let (len, modified) = std::fs::metadata(file_path)
        .map(|m| {
            let len = m.len();
            let modified = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis())
                .unwrap_or(0);
            (len, modified)
        })
        .unwrap_or((0, 0));

    format!(
        "{}::{}::{}::{}::{}::{}",
        file_path,
        page_index,
        threshold_cache_key(threshold),
        LAYOUT_ENGINE_TAG,
        len,
        modified
    )
}

pub(crate) fn make_prefetch_task_key(
    file_path: &str,
    threshold: f32,
) -> String {
    format!(
        "{}::{}::{}",
        file_path,
        threshold_cache_key(threshold),
        LAYOUT_ENGINE_TAG
    )
}

pub(crate) fn collect_pdfium_candidates() -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    let dll_dir = resolve_dll_dir();
    candidates.push(Pdfium::pdfium_platform_library_name_at_path(&dll_dir));

    if let Ok(p) = env::var("PDFIUM_DYNAMIC_LIB_PATH") {
        let path = PathBuf::from(p);
        if path.is_file() {
            candidates.push(path);
        } else {
            candidates.push(Pdfium::pdfium_platform_library_name_at_path(&path));
        }
    }

    if let Ok(exe) = env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(Pdfium::pdfium_platform_library_name_at_path(parent));
            for ancestor in parent.ancestors().take(8) {
                candidates.push(Pdfium::pdfium_platform_library_name_at_path(ancestor));
            }
        }
    }

    if let Ok(cwd) = env::current_dir() {
        candidates.push(Pdfium::pdfium_platform_library_name_at_path(&cwd));
        for ancestor in cwd.ancestors().take(8) {
            candidates.push(Pdfium::pdfium_platform_library_name_at_path(ancestor));
        }
    }

    candidates.sort();
    candidates.dedup();
    candidates
}

/// Process-wide mutual exclusion for PDFium.
///
/// PDFium keeps global state (font cache, allocator, codec registry) and is not
/// thread-safe. The app renders pages from several commands and background
/// prefetch threads, so every binding must be serialized. An atomic-based lock
/// is used instead of `MutexGuard` so the guard stays `Send` and can be held
/// across `async` command bodies.
static PDFIUM_IN_USE: AtomicBool = AtomicBool::new(false);

pub(crate) struct PdfiumGuard;

impl Drop for PdfiumGuard {
    fn drop(&mut self) {
        PDFIUM_IN_USE.store(false, Ordering::Release);
    }
}

pub(crate) fn lock_pdfium() -> PdfiumGuard {
    let mut spins = 0u32;
    while PDFIUM_IN_USE
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        if spins < 500 {
            std::hint::spin_loop();
            spins += 1;
        } else {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    PdfiumGuard
}

/// Evict arbitrary entries once a cache exceeds `max`, never touching `keep`.
/// Used to bound the full-page image caches, which otherwise grow with the
/// number of pages visited.
pub(crate) fn trim_cache<K, V>(map: &mut HashMap<K, V>, max: usize, keep: &K)
where
    K: Clone + Eq + std::hash::Hash,
{
    while map.len() > max {
        let victim = map.keys().find(|k| *k != keep).cloned();
        match victim {
            Some(k) => {
                map.remove(&k);
            }
            None => break,
        }
    }
}

pub(crate) fn bind_pdfium_with_candidates() -> Result<Box<dyn PdfiumLibraryBindings>, String> {
    let candidates = collect_pdfium_candidates();
    let existing: Vec<PathBuf> = candidates.into_iter().filter(|p| p.exists()).collect();

    if existing.is_empty() {
        return Err(
            "No pdfium.dll found in candidate paths. Put pdfium.dll in one of: executable directory, current working directory, project root, or set PDFIUM_DYNAMIC_LIB_PATH to the dll full path."
                .to_string(),
        );
    }

    let mut errors: Vec<String> = Vec::new();
    for dll_path in &existing {
        match Pdfium::bind_to_library(dll_path) {
            Ok(bindings) => return Ok(bindings),
            Err(e) => errors.push(format!("{} => {}", dll_path.display(), e)),
        }
    }

    Err(format!(
        "Found pdfium.dll but failed to load from all candidate paths (often due to missing dependent runtime DLLs or x86/x64 mismatch). Attempts:\n{}",
        errors.join("\n")
    ))
}

pub(crate) fn render_pdf_page(
    path: &Path,
    requested_page_index: u32,
) -> Result<(DynamicImage, u32, u32), String> {
    let _pdfium_guard = crate::commands::lock_pdfium();
    let bindings = bind_pdfium_with_candidates()?;

    let pdfium = Pdfium::new(bindings);
    let document = pdfium
        .load_pdf_from_file(path, None)
        .map_err(|e| format!("Failed to open PDF: {e}"))?;

    let page_count = document.pages().len() as u32;
    if page_count == 0 {
        return Err("PDF has no pages".to_string());
    }

    let page_index = requested_page_index.min(page_count - 1);

    let page = document
        .pages()
        .get(page_index as u16)
        .map_err(|e| format!("Failed to get page {page_index}: {e}"))?;

    let rendered = page
        .render_with_config(
            &PdfRenderConfig::new()
                .set_target_width(1600)
                .rotate_if_landscape(PdfPageRenderRotation::None, true),
        )
        .map_err(|e| format!("Failed to render PDF page: {e}"))?;

    Ok((rendered.as_image(), page_index, page_count))
}

pub(crate) fn load_document_as_image(
    path: &str,
    page_index: Option<u32>,
) -> Result<(DynamicImage, String, u32, u32), String> {
    let file_path = Path::new(path);
    if !file_path.exists() {
        return Err("Input file not found".to_string());
    }

    let ext = file_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    if ext == "pdf" {
        let requested = page_index.unwrap_or(0);
        return render_pdf_page(file_path, requested)
            .map(|(img, page_index, page_count)| (img, "pdf".to_string(), page_index, page_count));
    }

    let image = image::open(file_path).map_err(|e| format!("Failed to open image: {e}"))?;
    Ok((image, "image".to_string(), 0, 1))
}

pub(crate) fn image_to_data_url(image: &DynamicImage) -> Result<String, String> {
    let mut bytes = Cursor::new(Vec::<u8>::new());
    image
        .write_to(&mut bytes, ImageFormat::Png)
        .map_err(|e| format!("Failed to encode preview image: {e}"))?;

    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes.into_inner());
    Ok(format!("data:image/png;base64,{encoded}"))
}

pub(crate) fn copy_from_cache(
    cache_dir: &Path,
    filename: &str,
    target_dir: &Path,
) -> Result<(), String> {
    for entry in walkdir::WalkDir::new(cache_dir)
        .max_depth(10)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if entry.file_type().is_file() && entry.file_name() == filename {
            let target = target_dir.join(filename);
            std::fs::copy(entry.path(), &target)
                .map_err(|e| format!("复制文件失败: {e}"))?;
            return Ok(());
        }
    }
    Err(format!("在缓存中未找到文件: {}", filename))
}

/// Folder holding the ggml loader DLLs the GPU engine links against at runtime.
///
/// `resolve_dll_dir` is anchored on pdfium, which the build stages beside the executable, while the
/// ggml DLLs only ever live in a `lib/` folder (source tree or install). Handing the engine the
/// pdfium folder would leave the engine without its vision graph, so this resolver insists on the
/// DLLs themselves.
pub(crate) fn resolve_ggml_dir() -> Option<PathBuf> {
    const NEEDED: [&str; 2] = ["ggml-base.dll", "ggml-cuda.dll"];
    let ok = |d: &Path| NEEDED.iter().all(|n| d.join(n).exists());

    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            for ancestor in dir.ancestors().take(6) {
                if ok(ancestor) {
                    return Some(ancestor.to_path_buf());
                }
                let sub = ancestor.join("lib");
                if ok(&sub) {
                    return Some(sub);
                }
            }
        }
    }
    if let Ok(cwd) = env::current_dir() {
        if ok(&cwd) {
            return Some(cwd.clone());
        }
        let sub = cwd.join("lib");
        if ok(&sub) {
            return Some(sub);
        }
    }
    None
}

pub(crate) fn resolve_dll_dir() -> PathBuf {
    // Anchored on the DLLs that actually load at runtime.
    const ANCHORS: [&str; 2] = ["pdfium.dll", "cudart64_13.dll"];
    if let Ok(exe) = env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            for anchor in ANCHORS {
                if exe_dir.join(anchor).exists() {
                    return exe_dir.to_path_buf();
                }
            }
            for anchor in ANCHORS {
                for ancestor in exe_dir.ancestors() {
                    let candidate = ancestor.join("lib").join(anchor);
                    if candidate.exists() {
                        return ancestor.join("lib");
                    }
                }
            }
        }
    }
    PathBuf::from("lib")
}

/// Directories a relative model path may be rooted at, most specific first.
///
/// A settings database written by one build has to keep working in the next:
/// `model/PP-DocLayoutV4-f32.gguf` means the folder beside the executable for an
/// installed app, but the repository root for a dev build running out of
/// `target\debug`. Resolving against a single base silently misses the file in
/// the other layout and surfaces as "model file not found" until the user picks
/// the file again by hand, so every plausible base is tried.
pub(crate) fn model_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut push = |candidate: PathBuf| {
        if !candidate.as_os_str().is_empty() && !roots.contains(&candidate) {
            roots.push(candidate);
        }
    };
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            // exe dir, then up to the repository root: target\debug -> target ->
            // src-tauri -> repo.
            for ancestor in dir.ancestors().take(5) {
                push(ancestor.to_path_buf());
            }
        }
    }
    if let Ok(cwd) = env::current_dir() {
        push(cwd);
    }
    roots
}

pub(crate) fn resolve_model_path(model_path: &str) -> PathBuf {
    let path = PathBuf::from(model_path);
    if path.is_absolute() {
        return path;
    }
    for root in model_roots() {
        let candidate = root.join(&path);
        if candidate.exists() {
            return candidate;
        }
    }
    // Nothing on disk yet (a fresh install before the download): keep the
    // executable directory as the canonical place and let the caller create it.
    model_roots()
        .into_iter()
        .next()
        .unwrap_or_default()
        .join(path)
}

/// Find a layout checkpoint that is already on disk, for when the configured
/// path no longer exists. Returns the first hit, preferring V4 over V3 and the
/// converted GGUF over the raw exports.
pub(crate) fn discover_layout_model() -> Option<PathBuf> {
    const NAMES: [&str; 6] = [
        "PP-DocLayoutV4-f32.gguf",
        "PP-DocLayoutV4.safetensors",
        "PP-DocLayoutV4.onnx",
        "PP-DocLayoutV3-f32.gguf",
        "PP-DocLayoutV3.safetensors",
        "PP-DocLayoutV3.onnx",
    ];
    for root in model_roots() {
        for dir in [root.join("model"), root.clone()] {
            for name in NAMES {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    // Renamed checkpoints: accept anything that looks like a layout export.
    for root in model_roots() {
        let dir = root.join("model");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let supported = name.ends_with(".gguf")
                || name.ends_with(".onnx")
                || name.ends_with(".safetensors");
            if supported && name.contains("doclayout") && entry.path().is_file() {
                return Some(entry.path());
            }
        }
    }
    None
}

/// Append one line to `C:\xDoc\xdoc.log`, rotating past 4 MB.
///
/// A model load that fails on the user's machine cannot be reproduced from the
/// sources alone, and stderr goes nowhere when the app is started from Explorer,
/// so the path and the error are recorded where they can be read afterwards.
pub(crate) fn log_line(message: &str) {
    use std::io::Write;

    let dir = PathBuf::from("C:\\xDoc");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let file = dir.join("xdoc.log");
    if std::fs::metadata(&file).map(|m| m.len() > 4 * 1024 * 1024).unwrap_or(false) {
        let _ = std::fs::rename(&file, dir.join("xdoc.old.log"));
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| format_utc(d.as_secs()))
        .unwrap_or_default();
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) else {
        return;
    };
    let _ = writeln!(f, "[{stamp}] {message}");
}

/// `YYYY-MM-DD HH:MM:SS` in UTC, so the log needs no date dependency.
fn format_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!(
        "{year:04}-{m:02}-{d:02} {:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}
