//! OCR backend commands (model init, region recognition, model download).
//!
//! Every vision entry runs on `ocr_engine` (ocr-rs): GLM-OCR, PaddleOCR-VL and dots.ocr share the
//! same backend trait, and the crop is handed over as a temp image path.

use std::{
    collections::HashMap,
    env,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use models_cat::asynchronous::ModelsCat;
use models_cat::Repo;
use regex::Regex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::cuda_ocr::NativeOcr;

use crate::ocr_models::{self, OcrEngine};
use crate::ppocrv6;
use crate::settings_db::SettingsDb;
use super::{
    copy_from_cache, render_pdf_page, resolve_model_path, ModelDownloadProgress,
    TauriProgress,
};

// ── Special token cleanup ──────────────────────────────────────────────────

/// Strips LLM special tokens (e.g. `<|endofassistant|>`, `<s>`, `[INST]`) from OCR output.
fn clean_special_tokens(text: &str) -> String {
    static THINK_BLOCK: OnceLock<Regex> = OnceLock::new();
    static THINK_DANGLING: OnceLock<Regex> = OnceLock::new();
    static SPECIAL_TOKEN: OnceLock<Regex> = OnceLock::new();
    static SOLO_TOKENS: OnceLock<Regex> = OnceLock::new();

    // Strip chain-of-thought blocks (e.g. OvisOCR2 emits <think>...</think> before the answer).
    let think_block = THINK_BLOCK.get_or_init(|| Regex::new(r"(?is)<think>.*?</think>").unwrap());
    let think_dangling = THINK_DANGLING.get_or_init(|| Regex::new(r"(?is)<think>.*").unwrap());
    let special = SPECIAL_TOKEN.get_or_init(|| Regex::new(r"<\|[^|]+\|>").unwrap());
    let solo = SOLO_TOKENS.get_or_init(|| Regex::new(r"</?s>|\[INST\]|\[/INST\]").unwrap());

    let text = think_block.replace_all(text, "");
    let text = think_dangling.replace_all(&text, "");
    let text = special.replace_all(&text, "");
    let text = solo.replace_all(&text, "");
    text.trim_start().to_string()
}

/// Public wrapper for clean_special_tokens, used by other modules (e.g., search indexing).
pub(crate) fn clean_special_tokens_public(text: &str) -> String {
    clean_special_tokens(text)
}

/// Build a temp-file path unique across threads and processes. Fixed names
/// (e.g. `xdoc_ocr_ocr_{model}.png`) made concurrent OCR calls overwrite
/// each other's input image, silently returning the wrong region's text.
pub(crate) fn unique_temp_path(prefix: &str, ext: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    env::temp_dir().join(format!("{}_{}_{}.{}", prefix, std::process::id(), seq, ext))
}


// ── OCR state ──────────────────────────────────────────────────────────────

pub struct OcrState {
    /// The one resident vision engine. Neutral about which model family it holds: the catalog entry
    /// decides, and only one of them can be in VRAM at a time.
    pub native_backend: Arc<Mutex<Option<NativeOcr>>>,
    pub ppocrv6_backend: Arc<Mutex<Option<ppocrv6::Ppocrv6Backend>>>,
    pub active_engine: Arc<Mutex<OcrEngine>>,
    pub active_model_id: Arc<Mutex<Option<String>>>,
    pub model_root: Arc<Mutex<Option<PathBuf>>>,
    pub ocr_cache: Arc<Mutex<HashMap<String, String>>>,
}

// ── OCR types ──────────────────────────────────────────────────────────────

#[derive(Serialize, Clone)]
pub struct OcrRegionResult {
    pub text: String,
}

#[derive(Serialize, Clone)]
struct OcrStreamToken {
    piece: String,
    /// Correlates streamed pieces with the originating `run_ocr_region` call
    /// so overlapping requests cannot interleave their output.
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct OcrModelInfo {
    pub id: String,
    pub label: String,
    pub engine: String,
    pub description: String,
    pub params: String,
    pub downloaded: bool,
    /// Whether the model performs end-to-end (page-level) layout-preserving parsing.
    pub end_to_end: bool,
    /// False when the entry needs hardware this machine does not have (currently: a CUDA device
    /// for the rust-cuda engine). The frontend greys those entries out instead of letting the user
    /// pick a backend that cannot start.
    pub available: bool,
    /// Directory name (under `model/`) where this model is stored/downloaded.
    /// Lets the frontend derive the model path without a hard-coded map.
    pub repo_dir: String,
    /// Ids this row also answers to. One set of weights can be registered once per
    /// runtime, and the engine is chosen at load time; the extra ids stay valid so
    /// a database written by an older build keeps resolving to this row.
    #[serde(default)]
    pub aliases: Vec<String>,
}

// ── Commands ───────────────────────────────────────────────────────────────

#[tauri::command]
pub(crate) async fn init_ocr(
    ocr_model_path: String,
    ocr_model_id: String,
    state: State<'_, OcrState>,
) -> Result<String, String> {
    let model_root = resolve_model_path(&ocr_model_path);
    if !model_root.exists() {
        return Err(format!(
            "OCR model directory not found: {}",
            model_root.display()
        ));
    }

    let is_ppocrv6 = ocr_model_id.starts_with("ppocrv6");

    if is_ppocrv6 {
        let model_info = ocr_models::find_ppocrv6_model_by_id(&ocr_model_id)
            .ok_or_else(|| format!("Unknown PPOCRv6 model: {}", ocr_model_id))?;

        {
            let mut guard = state.ppocrv6_backend.lock().unwrap();
            if guard.is_none() {
                *guard = Some(ppocrv6::Ppocrv6Backend::new());
            }
            guard.as_mut().unwrap()
                .ensure_loaded(&model_root, model_info)
                .map_err(|e| format!("PPOCRv6 init failed: {e}"))?;
        }

        *state.active_engine.lock().unwrap() = OcrEngine::Ppocrv6;
        *state.active_model_id.lock().unwrap() = Some(ocr_model_id.clone());
        *state.model_root.lock().unwrap() = Some(model_root);

        Ok(format!("PPOCRv6 backend initialized with '{}'", ocr_model_id))
    } else {
        let (engine, actual_id) = load_ocr_engine(&state, &model_root, &ocr_model_id)?;
        Ok(format!(
            "{} backend initialized with '{}'",
            engine.as_str(),
            actual_id
        ))
    }
}

/// Bring one engine up for `requested_id` and leave it active, returning the engine that ended up
/// running together with the catalog id it came from.
///
/// An id that is not in the catalog is rejected by name, and a machine without a CUDA device gets an
/// explanation instead of a slow CPU fallback.
pub(crate) fn load_ocr_engine(
    state: &OcrState,
    model_root: &Path,
    requested_id: &str,
) -> Result<(OcrEngine, String), String> {
    let cfg = ocr_models::find_model(requested_id)
        .ok_or_else(|| format!("Unknown OCR model: {requested_id}"))?;

    if !crate::cuda_ocr::available() {
        return Err("未检测到可用的 NVIDIA GPU，视觉 OCR 需要 CUDA 设备".to_string());
    }

    let weights = model_root.join(cfg.text_model_q8);
    let vision = model_root.join(cfg.mmproj_q8);
    if !weights.exists() {
        return Err(format!("模型权重不存在: {}", weights.display()));
    }
    if !vision.exists() {
        return Err(format!("视觉塔权重不存在: {}", vision.display()));
    }

    // Only one engine stays resident: each one holds a full copy of its weights in VRAM, and a
    // 16 GB card cannot afford two of them plus the KV cache.
    //
    // A resident engine also pins the thread-local ggml context it was built against, so swapping to
    // a model with a different width in the same process corrupts the next tower run. Until that is
    // fixed engine-side, a switch is refused with a message the user can act on instead of a crash.
    if let Some(current) = state.active_model_id.lock().unwrap().clone() {
        if current != cfg.id {
            return Err(format!(
                "已加载 “{current}”，同一进程内暂不支持切换模型，请重启应用后再选择 “{}”。",
                cfg.id
            ));
        }
    }

    let backend = NativeOcr::for_model(cfg.id)
        .ok_or_else(|| format!("模型 “{}” 没有可用的推理后端", cfg.label))?;
    *state.native_backend.lock().unwrap() = Some(backend);
    *state.active_engine.lock().unwrap() = cfg.engine;
    *state.active_model_id.lock().unwrap() = Some(cfg.id.to_string());
    *state.model_root.lock().unwrap() = Some(model_root.to_path_buf());

    // Warm the engine off the UI thread: the first load maps the weights and JITs the kernel
    // set through NVRTC (~11 s measured). Paying that while the user is still in settings is much
    // better than on their first crop. The other two engines load lazily on their first inference.
    let cell = state.native_backend.clone();
    let root = model_root.to_path_buf();
    std::thread::spawn(move || {
        let mut guard = cell.lock().unwrap();
        if let Some(backend) = guard.as_mut() {
            if let Err(e) = backend.preload(&root) {
                eprintln!("[ocr] native preload failed: {e}");
            }
        }
    });

    eprintln!(
        "[ocr] {} engine selected for '{}' (root {})",
        cfg.engine.as_str(),
        cfg.id,
        model_root.display()
    );
    Ok((cfg.engine, cfg.id.to_string()))
}

#[tauri::command]
pub(crate) async fn run_ocr_region(
    app: AppHandle,
    file_path: String,
    page_index: u32,
    xmin: f32,
    ymin: f32,
    xmax: f32,
    ymax: f32,
    force_refresh: Option<bool>,
    paper_id: Option<String>,
    request_id: Option<String>,
    state: State<'_, OcrState>,
    db: State<'_, SettingsDb>,
) -> Result<OcrRegionResult, String> {
    let active_model_id = state.active_model_id.lock().unwrap().clone();
    let cache_key = format!(
        "{}::{}::{}_{}_{}_{}_{}",
        active_model_id.as_deref().unwrap_or("uninitialized"),
        file_path, page_index,
        xmin.round() as i32, ymin.round() as i32,
        xmax.round() as i32, ymax.round() as i32
    );
    if !force_refresh.unwrap_or(false) {
        // Check in-memory cache first
        if let Some(cached_text) = state.ocr_cache.lock().unwrap().get(&cache_key) {
            return Ok(OcrRegionResult { text: cached_text.clone() });
        }
        // Check persistent DB cache. Only a cache entry produced by the
        // currently active model may be reused.
        if let (Some(pid), Some(mid)) = (&paper_id, &active_model_id) {
            let ixmin = xmin.round() as i32;
            let iymin = ymin.round() as i32;
            let ixmax = xmax.round() as i32;
            let iymax = ymax.round() as i32;
            if let Ok(Some(cached_text)) =
                db.get_ocr_cache(pid, page_index, ixmin, iymin, ixmax, iymax, mid)
            {
                // Populate in-memory cache for faster subsequent lookups
                state.ocr_cache.lock().unwrap().insert(cache_key, cached_text.clone());
                return Ok(OcrRegionResult { text: cached_text });
            }
        }
    }

    let (engine, model_id, model_root) = {
        let engine = *state.active_engine.lock().unwrap();
        let model_id = state.active_model_id.lock().unwrap().clone()
            .ok_or("OCR model not initialized")?;
        let model_root = state.model_root.lock().unwrap().clone()
            .ok_or("OCR model not initialized")?;
        (engine, model_id, model_root)
    };

    let path = Path::new(&file_path);
    if !path.exists() { return Err("File not found".to_string()); }

    let (image, _actual_page_index, _page_count) = render_pdf_page(path, page_index)?;
    let img_w = image.width() as f32;
    let img_h = image.height() as f32;
    if img_w < 1.0 || img_h < 1.0 {
        return Err("Rendered page is empty".to_string());
    }
    // Clamp x/y to strictly inside the image: `f32::clamp` panics when min >
    // max, which the old `clamp(1.0, img_w - cx)` hit whenever the region sat
    // exactly on the right/bottom edge.
    let cx = ((xmin.clamp(0.0, img_w - 1.0)) as u32, (ymin.clamp(0.0, img_h - 1.0)) as u32);
    let avail_w = (img_w - cx.0 as f32).max(1.0);
    let avail_h = (img_h - cx.1 as f32).max(1.0);
    let crop_w = ((xmax - xmin).clamp(1.0, avail_w) as u32).max(1);
    let crop_h = ((ymax - ymin).clamp(1.0, avail_h) as u32).max(1);

    let cropped = image.crop_imm(cx.0, cx.1, crop_w, crop_h);

    let text = match engine {
        OcrEngine::RustCuda | OcrEngine::PaddleRust => {
            run_native_ocr(&app, &state, &model_id, &model_root, &cropped, request_id.as_deref())?
        }
        OcrEngine::Ppocrv6 => run_ppocrv6_ocr(&app, &state, &model_id, &model_root, &cropped, request_id.as_deref())?,
    };
    let text = clean_special_tokens(&text);

    // Store in in-memory cache
    state.ocr_cache.lock().unwrap().insert(cache_key, text.clone());

    // Store in persistent DB cache (if paper_id is provided)
    if let Some(ref pid) = paper_id {
        let ixmin = xmin.round() as i32;
        let iymin = ymin.round() as i32;
        let ixmax = xmax.round() as i32;
        let iymax = ymax.round() as i32;
        let _ = db.set_ocr_cache(pid, page_index, ixmin, iymin, ixmax, iymax, &text, &model_id);
    }

    Ok(OcrRegionResult { text })
}

/// Run one crop on the resident native engine. The backend takes an image path only, so the crop
/// goes through a temp file; GLM streams tokens back through the callback, while the other two
/// engines return their text in one piece, which is what the reference pipeline does as well.
fn run_native_ocr(
    app: &AppHandle,
    state: &State<'_, OcrState>,
    model_id: &str,
    model_root: &PathBuf,
    cropped: &image::DynamicImage,
    request_id: Option<&str>,
) -> Result<String, String> {
    let temp_path = unique_temp_path(&format!("xdoc_ocr_native_{model_id}"), "png");
    cropped.save(&temp_path).map_err(|e| format!("Failed to save temp image: {e}"))?;

    let infer_result = {
        let start = Instant::now();
        let guard = loop {
            match state.native_backend.try_lock() {
                Ok(g) => break g,
                Err(std::sync::TryLockError::WouldBlock) => {
                    if start.elapsed() > Duration::from_secs(120) {
                        let _ = std::fs::remove_file(&temp_path);
                        return Err("OCR 后端正忙（可能正在索引或加载模型），请稍后再试".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(std::sync::TryLockError::Poisoned(e)) => return Err(format!("Mutex poisoned: {e}")),
            }
        };
        let mut guard = guard;
        let backend = match guard.as_mut() {
            Some(b) => b,
            None => {
                let _ = std::fs::remove_file(&temp_path);
                return Err("OCR 后端未初始化".to_string());
            }
        };
        let app_ref = app;
        let req_id = request_id.map(|s| s.to_string());
        backend
            .infer_streaming(model_root, &temp_path, &mut |piece: &str| {
                let _ = app_ref.emit(
                    "ocr-stream-token",
                    OcrStreamToken {
                        piece: piece.to_string(),
                        request_id: req_id.clone(),
                    },
                );
            })
            .map(|r| r.text)
            .map_err(|e| format!("OCR inference failed: {e}"))
    };

    // Always clean up, including error paths that would have leaked before.
    let _ = std::fs::remove_file(&temp_path);
    infer_result
}

fn run_ppocrv6_ocr(
    app: &AppHandle,
    state: &State<'_, OcrState>,
    model_id: &str,
    model_root: &PathBuf,
    cropped: &image::DynamicImage,
    request_id: Option<&str>,
) -> Result<String, String> {
    let model_info = ocr_models::find_ppocrv6_model_by_id(model_id)
        .ok_or_else(|| format!("Unknown PPOCRv6 model: {}", model_id))?;

    let text = {
        let start = Instant::now();
        let guard = loop {
            match state.ppocrv6_backend.try_lock() {
                Ok(g) => break g,
                Err(std::sync::TryLockError::WouldBlock) => {
                    if start.elapsed() > Duration::from_secs(10) {
                        return Err("OCR 后端正忙（可能正在索引），请稍后再试".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(std::sync::TryLockError::Poisoned(e)) => return Err(format!("Mutex poisoned: {e}")),
            }
        };
        let mut guard = guard;
        let backend = guard.as_mut().ok_or("PPOCRv6 backend not initialized")?;
        let app_ref = app;
        let req_id = request_id.map(|s| s.to_string());
        backend
            .infer_text(model_root, model_info, cropped, &mut |chunk: &str| {
                let _ = app_ref.emit(
                    "ocr-stream-token",
                    OcrStreamToken {
                        piece: chunk.to_string(),
                        request_id: req_id.clone(),
                    },
                );
            })
            .map_err(|e| format!("PPOCRv6 inference failed: {e}"))?
    };

    Ok(text)
}



/// Converts a whole PDF with an end-to-end model. No shipping entry carries that capability, so the
/// command stays registered (the UI still offers it) and explains itself instead of failing deeper.
#[tauri::command]
pub(crate) async fn convert_pdf_document(
    _app: AppHandle,
    _file_path: String,
    _format: String,
    _output_path: String,
    _state: State<'_, OcrState>,
) -> Result<String, String> {
    Err("当前模型不支持整页文档转换，请在设置里选择其他模型。".to_string())
}


#[tauri::command]
pub(crate) async fn download_ocr_models(
    app: tauri::AppHandle,
    ocr_model_id: String,
    target_dir: String,
) -> Result<String, String> {
    let target_path = resolve_model_path(&target_dir);
    std::fs::create_dir_all(&target_path).map_err(|e| format!("无法创建目录: {e}"))?;

    let model_cfg = ocr_models::find_model(&ocr_model_id)
        .ok_or_else(|| format!("Unknown OCR model: {}", ocr_model_id))?;

    let repo = Repo::new_model(model_cfg.repo_id);
    let mc = ModelsCat::new(repo);

    let all_files = mc.list_hub_files().await
        .map_err(|e| format!("获取文件列表失败: {e}"))?;

    let files_to_download: Vec<String> = all_files.into_iter()
        .filter(|f| {
            f == &model_cfg.text_model_q8 || f == &model_cfg.mmproj_q8
        })
        .collect();

    let files_to_download = if files_to_download.is_empty() {
        let mut fb = vec![model_cfg.text_model_q8.to_string(), model_cfg.mmproj_q8.to_string()];
        fb.dedup();
        fb
    } else {
        files_to_download
    };

    if files_to_download.is_empty() {
        return Err("未找到可下载的文件".to_string());
    }

    for (i, file) in files_to_download.iter().enumerate() {
        let progress = TauriProgress { app: app.clone(), model_type: "ocr".to_string() };
        mc.download_with_progress(file, progress).await
            .map_err(|e| format!("下载 {} 失败: {}", file, e))?;

        let cache_dir = mc.repo().cache_dir();
        copy_from_cache(&cache_dir, file, &target_path)?;

        let pct = ((i + 1) as f64 / files_to_download.len() as f64) * 100.0;
        let _ = app.emit("model-download-progress", ModelDownloadProgress {
            model_type: "ocr".to_string(),
            filename: format!("{}/{}", i + 1, files_to_download.len()),
            current: (i + 1) as u64, total: files_to_download.len() as u64,
            progress: pct, status: "downloading".to_string(),
            message: format!("已完成 {}/{} 个文件", i + 1, files_to_download.len()),
        });
    }

    let _ = app.emit("model-download-progress", ModelDownloadProgress {
        model_type: "ocr".to_string(), filename: String::new(),
        current: 0, total: 0, progress: 100.0,
        status: "completed".to_string(),
        message: format!("{} 模型下载完成", model_cfg.label),
    });

    Ok(target_path.to_string_lossy().to_string())
}

#[tauri::command]
pub(crate) async fn download_ppocrv6_models(
    app: tauri::AppHandle,
    ocr_model_id: String,
    target_dir: String,
) -> Result<String, String> {
    let target_path = resolve_model_path(&target_dir);
    std::fs::create_dir_all(&target_path).map_err(|e| format!("无法创建目录: {e}"))?;

    let model_info = ocr_models::find_ppocrv6_model_by_id(&ocr_model_id)
        .ok_or_else(|| format!("Unknown PPOCRv6 model: {}", ocr_model_id))?;

    // PP-OCRv6 downloads from 2 separate repos (det + rec), each containing inference.onnx
    // We rename them to det.onnx / rec.onnx / rec.yml in the target directory
    let downloads: Vec<(&str, &str, &str)> = vec![
        // (repo_id, source_file, local_name)
        (model_info.det_repo, "inference.onnx", model_info.det_onnx),
        (model_info.rec_repo, "inference.onnx", model_info.rec_onnx),
        (model_info.rec_repo, "inference.yml", model_info.rec_yml),
    ];
    let total_files = downloads.len();

    for (i, (repo_id, source_file, local_name)) in downloads.iter().enumerate() {
        let _ = app.emit("model-download-progress", ModelDownloadProgress {
            model_type: "ocr".to_string(),
            filename: local_name.to_string(),
            current: (i + 1) as u64, total: total_files as u64,
            progress: ((i as f64 / total_files as f64) * 100.0),
            status: "downloading".to_string(),
            message: format!("下载 {} ({}/{})", local_name, i + 1, total_files),
        });

        let repo = Repo::new_model(repo_id);
        let mc = ModelsCat::new(repo);

        let progress = TauriProgress { app: app.clone(), model_type: "ocr".to_string() };
        mc.download_with_progress(source_file, progress).await
            .map_err(|e| format!("下载 {} 失败: {}", source_file, e))?;

        // Copy from cache with the original filename
        let cache_dir = mc.repo().cache_dir();
        copy_from_cache(&cache_dir, source_file, &target_path)?;

        // Rename to the local name if different
        let src = target_path.join(source_file);
        let dst = target_path.join(local_name);
        if src != dst && src.exists() {
            std::fs::rename(&src, &dst)
                .map_err(|e| format!("重命名 {} -> {} 失败: {}", source_file, local_name, e))?;
        }
    }

    let _ = app.emit("model-download-progress", ModelDownloadProgress {
        model_type: "ocr".to_string(), filename: String::new(),
        current: 0, total: 0, progress: 100.0,
        status: "completed".to_string(),
        message: format!("{} 模型下载完成", model_info.label),
    });

    Ok(target_path.to_string_lossy().to_string())
}

#[tauri::command]
pub(crate) async fn list_ocr_models() -> Result<Vec<OcrModelInfo>, String> {
    let mut models = Vec::new();
    let cuda_ready = crate::cuda_ocr::available();

    // One row per model directory. The catalog registers each set of weights once, so this is a straight
    // walk with the engine spelled out per entry.
    for m in ocr_models::models() {
        let repo_dir = repo_dir_name(m.repo_id).to_string();
        let model_dir = resolve_model_path(&format!("model/{}", repo_dir));
        let downloaded = model_dir.join(m.text_model_q8).exists();
        models.push(OcrModelInfo {
            id: m.id.to_string(),
            label: m.label.to_string(),
            engine: m.engine.as_str().to_string(),
            description: m.description.to_string(),
            params: m.params.to_string(),
            downloaded,
            end_to_end: m.end_to_end,
            available: cuda_ready,
            repo_dir,
            aliases: m.aliases.iter().map(|s| s.to_string()).collect(),
        });
    }

    for m in ocr_models::ppocrv6_models() {
        let model_dir = resolve_model_path(&format!("model/{}", m.id));
        let downloaded = model_dir.join(m.det_onnx).exists() && model_dir.join(m.rec_onnx).exists();
        models.push(OcrModelInfo {
            id: m.id.to_string(), label: m.label.to_string(),
            engine: "ppocrv6".to_string(), description: m.description.to_string(),
            params: m.params.to_string(), downloaded,
            end_to_end: false,
            available: true,
            repo_dir: m.id.to_string(),
            aliases: Vec::new(),
        });
    }

    Ok(models)
}

fn repo_dir_name(repo_id: &str) -> &str {
    repo_id.split('/').last().unwrap_or(repo_id)
}
