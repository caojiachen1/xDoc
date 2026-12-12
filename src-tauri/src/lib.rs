use std::path::PathBuf;

#[allow(dead_code)]
mod cuda_ocr;
mod ocr_models;
mod ppocrv6;
mod settings_db;
mod plugin_host;
mod plugin_storage;
mod pptx_gen;
mod docx_export;
mod latex_omml;

mod commands;
pub mod ppdl_gpu;
pub mod ppdl_rust;
pub mod v4;
#[cfg(feature = "ort_oracle")]
pub mod onnx_oracle;

pub use commands::grobid::grobid_worker_main;

/// CLI/oracle helper: parse one PDF with the native Rust engine.
pub fn rust_parse_document_json(path: &str) -> Result<String, String> {
    let doc = commands::grobid_rust::parse_document(std::path::Path::new(path))?;
    serde_json::to_string_pretty(&doc).map_err(|e| format!("serialize native parse: {e}"))
}

/// Diagnostic helper: line stream seen by the native layout engine.
pub fn rust_dump_lines_json(path: &str) -> Result<String, String> {
    commands::grobid_rust::debug_lines_json(std::path::Path::new(path))
}

/// CLI/oracle helper: parse PDFs with the JVM for comparison only.
pub fn grobid_oracle_documents_json(paths: &[String]) -> Result<String, String> {
    commands::grobid::grobid_oracle_documents_json(paths)
}

use commands::{
    env_check,
    grobid::GrobidEngineState,
    model,
    ocr::OcrState,
    pdf,
    ModelState,
};
use ocr_models::OcrEngine;
use settings_db::SettingsDb;
use plugin_host::PluginState;

#[cfg(target_os = "windows")]
extern "system" {
    fn SetDllDirectoryW(lpPathName: *const u16) -> i32;
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let dll_dir = commands::resolve_dll_dir();
    eprintln!("[init] lib dir resolved to: {}", dll_dir.display());

    // The GPU engine resolves its ggml loader DLLs through this variable, and its own fallback only
    // looks at the process working directory. A Tauri app starts with an unrelated CWD, so hand it
    // the folder that actually carries those DLLs; without them the engine cannot build its vision
    // graph and falls back to a slower path.
    if std::env::var_os("GGML_LIB_DIR").is_none() {
        let ggml_dir = commands::resolve_ggml_dir().unwrap_or_else(|| dll_dir.clone());
        eprintln!("[init] ggml dir resolved to: {}", ggml_dir.display());
        std::env::set_var("GGML_LIB_DIR", &ggml_dir);
    }

    // Add the DLL directory to the Windows DLL search path. pdfium and the CUDA runtime DLLs
    // (cudart/cublas) live there, so a bare `Path` lookup from the app folder is not enough.
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = dll_dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe { SetDllDirectoryW(wide.as_ptr()); }
    }

    // Open (or create) the settings DB. The database layer handles fallback
    // locations and always initialises the complete schema.
    let settings_db = SettingsDb::open().expect("failed to open settings database");
    eprintln!("[init] settings db resolved to: {}", settings_db.path.display());

    // Initialize journal rankings table from embedded data
    if let Err(e) = settings_db.init_journal_rankings() {
        eprintln!("[init] failed to init journal rankings: {e}");
    }

    // Initialize plugin system next to the database so both live in the same
    // writable, per-user location.
    let plugin_data_dir = settings_db
        .path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let plugin_state = PluginState::new(&plugin_data_dir);
    let discovered = plugin_state.scan_plugins();
    eprintln!("[init] plugin system initialized: {} plugin(s) found", discovered.len());

    tauri::Builder::default()
        .manage(ModelState {
            v4: std::sync::Arc::new(tokio::sync::Mutex::new(None)),
            inference_cache: std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            response_cache: std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            prefetch_tasks: std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashSet::new())),
        })
        .manage(OcrState {
            native_backend: std::sync::Arc::new(std::sync::Mutex::new(None)),
            ppocrv6_backend: std::sync::Arc::new(std::sync::Mutex::new(None)),
            active_engine: std::sync::Arc::new(std::sync::Mutex::new(OcrEngine::RustCuda)),
            active_model_id: std::sync::Arc::new(std::sync::Mutex::new(None)),
            model_root: std::sync::Arc::new(std::sync::Mutex::new(None)),
            ocr_cache: std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        })
        .manage(GrobidEngineState {
            status: std::sync::Arc::new(std::sync::Mutex::new("uninitialized".to_string())),
            error_msg: std::sync::Arc::new(std::sync::Mutex::new(None)),
            cached_result: std::sync::Arc::new(std::sync::Mutex::new(None)),
            init_done: std::sync::Arc::new(std::sync::Condvar::new()),
            worker: std::sync::Arc::new(std::sync::Mutex::new(None)),
        })
        .manage(settings_db)
        .manage(plugin_state)
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_http::init())
        .plugin(tauri_plugin_fs::init())
        .invoke_handler(tauri::generate_handler![
            // Model & layout detection
            env_check::check_accelerator,
            model::load_v4_model,
            model::run_doclayout,
            model::download_v4_model,
            model::download_v4_onnx_model,
            model::clear_layout_cache,
            // PDF processing
            pdf::get_pdf_paragraphs,
            pdf::get_pdf_text,
            pdf::render_page_preview,
            pdf::prefetch_document,
            pdf::render_pdf_thumbnails,
            pdf::extract_pdf_outline,
            pdf::extract_first_page_metadata,
            pdf::read_file_base64,
            pdf::export_annotated_pdf,
            // OCR
            commands::ocr::init_ocr,
            commands::ocr::run_ocr_region,
            commands::ocr::download_ocr_models,
            commands::ocr::download_ppocrv6_models,
            commands::ocr::list_ocr_models,
            commands::ocr::convert_pdf_document,
            // Settings & DB
            commands::settings::db_get_all_settings,
            commands::settings::db_get_setting,
            commands::settings::db_set_setting,
            commands::settings::db_delete_setting,
            commands::settings::db_get_ai_config,
            commands::settings::db_set_ai_config,
            commands::settings::db_get_path,
            commands::settings::journal_ranking,
            commands::settings::reading_log_session,
            commands::settings::reading_get_report,
            commands::settings::annotation_save,
            commands::settings::annotation_load,
            commands::settings::annotation_delete,
            commands::settings::get_ocr_cache_text,
            // Paper management
            commands::paper::paper_copy_to_managed,
            commands::paper::paper_save,
            commands::paper::paper_list,
            commands::paper::paper_delete,
            commands::paper::paper_get_managed_dir,
            commands::paper::paper_file_size,
            commands::paper::paper_file_sizes,
            commands::paper::paper_rename,
            commands::paper::paper_extract_title_fast,
            // Grobid
            commands::grobid::grobid_ensure_ready,
            commands::grobid::grobid_parse_document,
            commands::grobid::grobid_batch_parse,
            commands::grobid::grobid_save_ref_enrichment,
            commands::grobid::grobid_cache_status,
            commands::grobid::grobid_clear_cache,
            // Grobid assets
            commands::assets::check_grobid_assets_exists,
            commands::assets::download_grobid_assets,
            // Miscellaneous
            commands::misc::check_git,
            commands::misc::check_model_exists,
            commands::misc::save_fulltext_debug,
            commands::misc::split_sentences,
            // Full-text search
            commands::search::search_index_paper,
            commands::search::search_index_paper_ocr,
            commands::search::search_index_all,
            commands::search::search_paper,
            commands::search::search_index_status,
            commands::search::search_delete_index,
            commands::search::search_extract_pages,
            // Plugin system
            plugin_host::plugin_list,
            plugin_host::plugin_get_manifest,
            plugin_host::plugin_emit_event,
            plugin_host::plugin_read_entry,
            plugin_host::plugin_register_builtin,
            plugin_host::plugin_install_from_zip,
            // v2 plugin APIs (permission-checked)
            plugin_host::plugin_get_full_pdf_text,
            plugin_host::plugin_extract_pdf_images,
            plugin_host::plugin_extract_pdf_images_lopdf,
            plugin_host::plugin_pdf_page_count,
            plugin_host::plugin_pdf_page_text,
            plugin_host::plugin_pdf_outline,
            plugin_host::plugin_pdf_search,
            plugin_host::plugin_pdf_info,
            plugin_host::plugin_extract_first_page_metadata,
            plugin_host::plugin_generate_pptx,
            plugin_host::plugin_convert_template_to_html,
            plugin_host::plugin_storage_get,
            plugin_host::plugin_storage_set,
            plugin_host::plugin_storage_delete,
            plugin_host::plugin_storage_list,
            plugin_host::plugin_query_papers,
            plugin_host::plugin_get_paper_metadata,
            plugin_host::plugin_update_paper_metadata,
            plugin_host::plugin_get_platform,
            plugin_host::plugin_get_app_version,
            plugin_host::plugin_get_app_version_public,
            plugin_host::plugin_write_file,
            plugin_host::plugin_read_file,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, event| {
            // The engine frees its CUDA backend when the last model handle goes away; at shutdown the
            // driver is already tearing the primary context down, so tell it to leave that one alone.
            if let tauri::RunEvent::Exit = event {
                ocr_engine::engine::gpu::mm_ref::mark_exiting();
            }
        });
}
