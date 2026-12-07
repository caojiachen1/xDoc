//! Layout model loading (native + ggml backends), inference, and model download.

use image::{imageops::FilterType, DynamicImage};
use models_cat::asynchronous::ModelsCat;
use models_cat::Repo;
use std::sync::Arc;
use tauri::{Emitter, State};

use super::{
    copy_from_cache, image_to_data_url, load_document_as_image, make_cache_key, resolve_model_path,
    trim_cache, CachedInference, DetectionResponse, LayoutBox, LayoutEngine, ModelState, ModelDownloadProgress,
    TauriProgress, V4Engine,
};
use crate::ppdl_ffi::{PpdlBackend, PpdlV4Box, PPDL_IMG_SIZE};
use crate::settings_db::SettingsDb;

pub(crate) const GGUF_MODEL_REPO: &str = "cjc1887415157/ppdoclayout-ggml";
pub(crate) const GGUF_MODEL_FILE: &str = "PP-DocLayoutV3-f32.gguf";
pub(crate) const GGUF_MODEL_TARGET_NAME: &str = "PP-DocLayoutV3-f32.gguf";

pub(crate) const V4_MODEL_REPO: &str = "cjc1887415157/ppdoclayout-ggml";
pub(crate) const V4_MODEL_FILE: &str = "PP-DocLayoutV4-f32.gguf";
pub(crate) const V4_MODEL_TARGET_NAME: &str = "PP-DocLayoutV4-f32.gguf";

/// Official PaddlePaddle export on ModelScope. It ships a single `inference.onnx`
/// (136,864,450 bytes), byte-identical to the local `PP-DocLayoutV4.onnx`; only
/// the file name differs, so it is renamed after the download.
pub(crate) const V4_ONNX_REPO: &str = "PaddlePaddle/PP-DocLayoutV4_onnx";
pub(crate) const V4_ONNX_FILE: &str = "inference.onnx";
pub(crate) const V4_ONNX_TARGET_NAME: &str = "PP-DocLayoutV4.onnx";

// ── Commands ───────────────────────────────────────────────────────────────

#[tauri::command]
pub(crate) async fn load_ggml_model(
    model_path: String,
    state: State<'_, ModelState>,
) -> Result<String, String> {
    let resolved = resolve_model_path(&model_path);
    if !resolved.exists() {
        return Err(format!("Model file not found: {}", resolved.display()));
    }

    let resolved_clone = resolved.clone();
    let backend = tauri::async_runtime::spawn_blocking(move || {
        PpdlBackend::load_and_init(&resolved_clone)
    })
    .await
    .map_err(|e| format!("spawn_blocking failed: {e}"))??;

    let msg = if backend.using_cuda {
        "GGML 后端已加载（CUDA 加速）".to_string()
    } else {
        "GGML 后端已加载（GPU 不可用，回退 CPU，速度较慢）".to_string()
    };
    *state.ggml.lock().await = Some(backend);

    // Backend switch invalidates every cached inference.
    state.inference_cache.lock().unwrap().clear();
    state.prefetch_tasks.lock().unwrap().clear();
    state.response_cache.lock().unwrap().clear();

    eprintln!("[model] ggml backend ready: {}", resolved.display());
    Ok(msg)
}

/// Pick the PP-DocLayoutV4 inference backend. Only the native Rust backend is
/// supported now; the CUDA/CPU choice is made by the startup probe, so this
/// command is kept for UI compatibility and always reports `rust`.
#[tauri::command]
pub(crate) fn set_ppdl_backend(_backend: String) -> String {
    crate::ppdl_rust::set_enabled(true);
    "rust".to_string()
}

#[tauri::command]
pub(crate) async fn load_v4_model(
    model_path: String,
    state: State<'_, ModelState>,
) -> Result<String, String> {
    let resolved = resolve_model_path(&model_path);
    if !resolved.exists() {
        return Err(format!("Model file not found: {}", resolved.display()));
    }

    let path = resolved.to_string_lossy().to_string();
    // The native engine reads all three weight formats for either revision: the
    // converted GGUF, the ModelScope safetensors checkpoint, and Paddle's
    // official ONNX export.
    let format = resolved
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(format.as_str(), "gguf" | "safetensors" | "onnx") {
        return Err(format!(
            "PP-DocLayout 需要 .gguf / .safetensors / .onnx 权重：{}",
            resolved.display()
        ));
    }
    let gpu = crate::ppdl_ffi::gpu_probe();
    eprintln!("[ppdl] startup probe: {} ({:?})", gpu.reason(), gpu);

    let engine = tauri::async_runtime::spawn_blocking(move || -> Result<V4Engine, String> {
        let p = std::path::Path::new(&path);
        if gpu.is_ready() {
            match crate::ppdl_rust::RustPpdl::load_and_init(p) {
                Ok(b) => return Ok(V4Engine::Cuda(b)),
                Err(e) => eprintln!("[ppdl] CUDA backend init failed ({e}); using native CPU"),
            }
        }
        let cpu = crate::ppdl_rust::RustPpdlCpu::load_and_init(p)?;
        Ok(V4Engine::Cpu(cpu))
    })
    .await
    .map_err(|e| format!("spawn_blocking failed: {e}"))??;

    let revision = match &engine {
        V4Engine::Cuda(b) => b.version(),
        V4Engine::Cpu(b) => b.version(),
    };
    let where_ = match &engine {
        V4Engine::Cuda(_) => "CUDA",
        V4Engine::Cpu(_) => "CPU",
    };
    let msg = format!("PP-DocLayoutV{revision} 原生 Rust 后端已加载（{where_}）");
    *state.v4.lock().await = Some(engine);
    state.inference_cache.lock().unwrap().clear();
    state.prefetch_tasks.lock().unwrap().clear();
    state.response_cache.lock().unwrap().clear();

    eprintln!("[model] PP-DocLayoutV{revision} ready: {} ({msg})", resolved.display());
    Ok(msg.to_string())
}

#[tauri::command]
pub(crate) async fn run_doclayout(
    file_path: String,
    score_threshold: Option<f32>,
    page_index: Option<u32>,
    state: State<'_, ModelState>,
    db: State<'_, SettingsDb>,
) -> Result<DetectionResponse, String> {
    let threshold = score_threshold.unwrap_or(0.5).clamp(0.0, 1.0);
    // ui.layoutBackend: "ggml" (V3) or "v4"; legacy "onnx"/"v4rust"/"v4onnx"
    // values fold into those two.
    let engine = LayoutEngine::from_setting(
        db.get("ui.layoutBackend").ok().flatten().as_deref(),
    );

    // Check cache first
    {
        let page_idx = page_index.unwrap_or(0);
        let cache_key = make_cache_key(&file_path, page_idx, threshold, engine);
        let cache = state.inference_cache.lock().unwrap();
        if let Some(entry) = cache.get(&cache_key) {
            if let Some(ref pdu) = entry.preview_data_url {
                eprintln!(
                    "[layout] cache HIT {} p{} thr={:.2} backend={} boxes={} (skipping inference)",
                    file_path, page_idx, threshold,
                    engine.as_str(), entry.boxes.len()
                );
                let response = DetectionResponse {
                    width: entry.width,
                    height: entry.height,
                    preview_data_url: pdu.clone(),
                    source_type: entry.source_type.clone(),
                    page_index: page_idx,
                    page_count: entry.page_count,
                    boxes: entry.boxes.clone(),
                };
                return Ok(response);
            }
        }
    }

    let (image, source_type, page_index, page_count) =
        load_document_as_image(&file_path, page_index)?;
    let preview_data_url = image_to_data_url(&image)?;
    let cache_key = make_cache_key(&file_path, page_index, threshold, engine);

    let cached_entry = {
        let cache = state.inference_cache.lock().unwrap();
        cache.get(&cache_key).cloned()
    };

    let (boxes, width, height, response_source_type, response_page_count, cached_preview) =
        if let Some(entry) = cached_entry {
            (
                entry.boxes,
                entry.width,
                entry.height,
                entry.source_type,
                entry.page_count,
                entry.preview_data_url,
            )
        } else {
            eprintln!(
                "[layout] cache MISS {} p{} thr={:.2} -> running {} backend",
                file_path, page_index, threshold, engine.as_str()
            );
            let inferred_boxes = infer_with_engine(
                engine,
                &state.ggml,
                &state.v4,
                &image,
                threshold,
                Some((file_path.as_str(), page_index)),
            )
            .await?;

            let width = image.width();
            let height = image.height();
            let entry = CachedInference {
                boxes: inferred_boxes.clone(),
                width,
                height,
                source_type: source_type.clone(),
                page_count,
                preview_data_url: Some(preview_data_url.clone()),
            };
            {
                let mut cache = state.inference_cache.lock().unwrap();
                cache.insert(cache_key.clone(), entry);
                trim_cache(&mut cache, 96, &cache_key);
            }

            (
                inferred_boxes,
                width,
                height,
                source_type.clone(),
                page_count,
                Some(preview_data_url.clone()),
            )
        };

    let preview_data_url = cached_preview.unwrap_or(preview_data_url);

    if source_type == "pdf" && page_count > 1 {
        super::pdf::spawn_prefetch_for_pdf(
            file_path.clone(),
            page_count,
            page_index,
            threshold,
            engine,
            state.ggml.clone(),
            state.v4.clone(),
            state.inference_cache.clone(),
            state.response_cache.clone(),
            state.prefetch_tasks.clone(),
        );
    }

    Ok(DetectionResponse {
        width,
        height,
        preview_data_url,
        source_type: response_source_type,
        page_index,
        page_count: response_page_count,
        boxes,
    })
}

/// Debug helper: drop every cached layout inference so the next run_doclayout
/// recomputes from scratch.
#[tauri::command]
pub(crate) async fn clear_layout_cache(state: State<'_, ModelState>) -> Result<(), String> {
    state.inference_cache.lock().unwrap().clear();
    state.response_cache.lock().unwrap().clear();
    state.prefetch_tasks.lock().unwrap().clear();
    Ok(())
}

#[tauri::command]
pub(crate) async fn download_ggml_model(
    app: tauri::AppHandle,
    target_dir: String,
) -> Result<String, String> {
    let target_path = resolve_model_path(&target_dir);
    std::fs::create_dir_all(&target_path).map_err(|e| format!("无法创建目录: {e}"))?;

    let repo = Repo::new_model(GGUF_MODEL_REPO);
    let mc = ModelsCat::new(repo);
    let progress = TauriProgress {
        app: app.clone(),
        model_type: "layout".to_string(),
    };

    mc.download_with_progress(GGUF_MODEL_FILE, progress)
        .await
        .map_err(|e| format!("下载失败: {e}"))?;

    let cache_dir = mc.repo().cache_dir();
    copy_from_cache(&cache_dir, GGUF_MODEL_FILE, &target_path)?;

    // Normalize the file name to the app-facing default model path.
    let target_file = target_path.join(GGUF_MODEL_TARGET_NAME);
    let staged = target_path.join(GGUF_MODEL_FILE);
    if staged != target_file {
        if target_file.exists() {
            std::fs::remove_file(&target_file).map_err(|e| format!("无法覆盖旧模型: {e}"))?;
        }
        std::fs::rename(&staged, &target_file).map_err(|e| format!("重命名失败: {e}"))?;
    }

    let _ = app.emit(
        "model-download-progress",
        ModelDownloadProgress {
            model_type: "layout".to_string(),
            filename: String::new(),
            current: 0,
            total: 0,
            progress: 100.0,
            status: "completed".to_string(),
            message: "布局分析模型（GGML）下载完成".to_string(),
        },
    );

    Ok(target_file.to_string_lossy().to_string())
}

#[tauri::command]
pub(crate) async fn download_v4_model(
    app: tauri::AppHandle,
    target_dir: String,
) -> Result<String, String> {
    let target_path = resolve_model_path(&target_dir);
    std::fs::create_dir_all(&target_path).map_err(|e| format!("无法创建目录: {e}"))?;

    let repo = Repo::new_model(V4_MODEL_REPO);
    let mc = ModelsCat::new(repo);
    let progress = TauriProgress {
        app: app.clone(),
        model_type: "layout".to_string(),
    };

    mc.download_with_progress(V4_MODEL_FILE, progress)
        .await
        .map_err(|e| format!("下载失败: {e}"))?;

    let cache_dir = mc.repo().cache_dir();
    copy_from_cache(&cache_dir, V4_MODEL_FILE, &target_path)?;

    let target_file = target_path.join(V4_MODEL_TARGET_NAME);
    let staged = target_path.join(V4_MODEL_FILE);
    if staged != target_file {
        if target_file.exists() {
            std::fs::remove_file(&target_file).map_err(|e| format!("无法覆盖旧模型: {e}"))?;
        }
        std::fs::rename(&staged, &target_file).map_err(|e| format!("重命名失败: {e}"))?;
    }

    let _ = app.emit(
        "model-download-progress",
        ModelDownloadProgress {
            model_type: "layout".to_string(),
            filename: String::new(),
            current: 0,
            total: 0,
            progress: 100.0,
            status: "completed".to_string(),
            message: "布局分析模型（V4）下载完成".to_string(),
        },
    );

    Ok(target_file.to_string_lossy().to_string())
}

/// Fetch the official PP-DocLayoutV4 ONNX export from ModelScope and store it
/// under the app-facing name. This is the default backend's model, so it must
/// not depend on anyone's personal mirror repo.
#[tauri::command]
pub(crate) async fn download_v4_onnx_model(
    app: tauri::AppHandle,
    target_dir: String,
) -> Result<String, String> {
    let target_path = resolve_model_path(&target_dir);
    std::fs::create_dir_all(&target_path).map_err(|e| format!("无法创建目录: {e}"))?;

    let repo = Repo::new_model(V4_ONNX_REPO);
    let mc = ModelsCat::new(repo);
    let progress = TauriProgress {
        app: app.clone(),
        model_type: "layout".to_string(),
    };

    mc.download_with_progress(V4_ONNX_FILE, progress)
        .await
        .map_err(|e| format!("下载失败: {e}"))?;

    let cache_dir = mc.repo().cache_dir();
    copy_from_cache(&cache_dir, V4_ONNX_FILE, &target_path)?;

    let target_file = target_path.join(V4_ONNX_TARGET_NAME);
    let staged = target_path.join(V4_ONNX_FILE);
    if staged != target_file {
        if target_file.exists() {
            std::fs::remove_file(&target_file).map_err(|e| format!("无法覆盖旧模型: {e}"))?;
        }
        std::fs::rename(&staged, &target_file).map_err(|e| format!("重命名失败: {e}"))?;
    }

    let _ = app.emit(
        "model-download-progress",
        ModelDownloadProgress {
            model_type: "layout".to_string(),
            filename: String::new(),
            current: 0,
            total: 0,
            progress: 100.0,
            status: "completed".to_string(),
            message: "布局分析模型（V4 ONNX）下载完成".to_string(),
        },
    );

    Ok(target_file.to_string_lossy().to_string())
}

// ── Internal helpers ───────────────────────────────────────────────────────
/// Dispatch one page to the selected layout backend.
pub(crate) async fn infer_with_engine(
    engine: LayoutEngine,
    ggml: &Arc<tokio::sync::Mutex<Option<PpdlBackend>>>,
    v4: &Arc<tokio::sync::Mutex<Option<V4Engine>>>,
    image: &DynamicImage,
    threshold: f32,
    log_ctx: Option<(&str, u32)>,
) -> Result<Vec<LayoutBox>, String> {
    match engine {
        LayoutEngine::Ggml => {
            let mut guard = ggml.lock().await;
            let backend = guard.as_mut().ok_or("GGML model not loaded")?;
            infer_layout_boxes_ggml(backend, image, threshold, log_ctx)
        }
        LayoutEngine::V4 => {
            let mut guard = v4.lock().await;
            let model = guard.as_mut().ok_or("PP-DocLayout model not loaded")?;
            let t_pre = std::time::Instant::now();
            let input = crate::v4::preprocess(image);
            let preprocess_ms = t_pre.elapsed().as_secs_f64() * 1000.0;
            let (out, backend) = match model {
                V4Engine::Cuda(b) => (
                    b.infer_v4(&input, image.height() as i32, image.width() as i32, threshold)?,
                    "native-cuda",
                ),
                V4Engine::Cpu(b) => (
                    b.infer_v4(&input, image.height() as i32, image.width() as i32, threshold)?,
                    "native-cpu",
                ),
            };
            let boxes = v4_out_to_boxes(out.boxes);
            eprintln!(
                "[rust-v4] {} backend={} img={}x{} thr={:.2} | preprocess {:.1} ms | graph {:.1} ms | total {:.1} ms | dets {}",
                log_ctx
                    .map(|(f, p)| format!("{} p{}",
                        std::path::Path::new(f).file_name().and_then(|s| s.to_str()).unwrap_or(f), p))
                    .unwrap_or_else(|| "-".to_string()),
                backend,
                image.width(), image.height(), threshold,
                preprocess_ms, out.graph_ms, out.infer_ms, boxes.len()
            );
            Ok(boxes)
        }
    }
}

/// Map V4 quads onto the shared layout-box shape (axis-aligned bounds plus the
/// original quad).
fn v4_out_to_boxes(boxes: Vec<PpdlV4Box>) -> Vec<LayoutBox> {
    boxes
        .into_iter()
        .map(|b| LayoutBox {
            cls_id: b.cls_id,
            score: b.score,
            xmin: b.quad.iter().map(|p| p[0]).fold(f32::MAX, f32::min),
            ymin: b.quad.iter().map(|p| p[1]).fold(f32::MAX, f32::min),
            xmax: b.quad.iter().map(|p| p[0]).fold(f32::MIN, f32::max),
            ymax: b.quad.iter().map(|p| p[1]).fold(f32::MIN, f32::max),
            read_order: b.read_order,
            quad: Some(b.quad),
        })
        .collect()
}

// ── ggml backend ───────────────────────────────────────────────────────────

/// ggml-path inference: official preprocessing is resize-to-800×800 + /255
/// (mean 0, std 1).
/// The C API restores box coordinates into the original image pixel space.
pub(crate) fn infer_layout_boxes_ggml(
    backend: &mut PpdlBackend,
    image: &DynamicImage,
    threshold: f32,
    log_ctx: Option<(&str, u32)>,
) -> Result<Vec<LayoutBox>, String> {
    let t_all = std::time::Instant::now();
    let (input, ori_h, ori_w) = preprocess_image_ggml(image);
    let preprocess_ms = t_all.elapsed().as_secs_f64() * 1000.0;

    let (dets, infer_ms) = backend.infer(&input, ori_h as i32, ori_w as i32)?;

    let t_post = std::time::Instant::now();
    let mut boxes = Vec::new();
    for row in &dets {
        if row[1] > threshold {
            boxes.push(LayoutBox {
                cls_id: row[0] as u32,
                score: row[1],
                xmin: row[2],
                ymin: row[3],
                xmax: row[4],
                ymax: row[5],
                read_order: row[6] as u32,
                quad: None,
            });
        }
    }
    boxes.sort_by_key(|b| b.read_order);
    let postprocess_ms = t_post.elapsed().as_secs_f64() * 1000.0;

    // detailed per-inference log (stderr; visible in `pnpm tauri dev` console)
    let mut top = dets.iter().cloned().collect::<Vec<_>>();
    top.sort_by(|a, b| b[1].total_cmp(&a[1]));
    let top_desc = top.iter().take(3)
        .map(|r| format!("cls{}={:.3}", r[0] as u32, r[1]))
        .collect::<Vec<_>>()
        .join(" ");
    let ctx = log_ctx
        .map(|(f, p)| format!("{} p{}",
            std::path::Path::new(f).file_name().and_then(|s| s.to_str()).unwrap_or(f), p))
        .unwrap_or_else(|| "-".to_string());
    eprintln!(
        "[ggml] {} backend={} img={}x{} thr={:.2} | preprocess {:.1} ms | graph {:.1} ms | post {:.2} ms | total {:.1} ms | dets {} rows, {} conf, top: {}",
        ctx, if backend.using_cuda { "CUDA" } else { "CPU" },
        ori_w, ori_h, threshold, preprocess_ms, infer_ms, postprocess_ms,
        t_all.elapsed().as_secs_f64() * 1000.0,
        dets.len(), boxes.len(), top_desc
    );
    Ok(boxes)
}

fn preprocess_image_ggml(image: &DynamicImage) -> (Vec<f32>, u32, u32) {
    let (ori_w, ori_h) = (image.width(), image.height());
    let resized = image.resize_exact(
        PPDL_IMG_SIZE as u32,
        PPDL_IMG_SIZE as u32,
        FilterType::Triangle,
    );
    let rgb = resized.to_rgb8();

    let plane = PPDL_IMG_SIZE * PPDL_IMG_SIZE;
    let mut blob = vec![0f32; 3 * plane];
    for (x, y, pixel) in rgb.enumerate_pixels() {
        let idx = y as usize * PPDL_IMG_SIZE + x as usize;
        blob[idx] = pixel[0] as f32 / 255.0;
        blob[plane + idx] = pixel[1] as f32 / 255.0;
        blob[2 * plane + idx] = pixel[2] as f32 / 255.0;
    }
    (blob, ori_h, ori_w)
}
