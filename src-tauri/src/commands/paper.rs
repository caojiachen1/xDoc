//! Paper library management commands.

use std::path::Path;
use tauri::State;

use crate::settings_db::{get_papers_dir, PaperRecord, SettingsDb};

#[tauri::command]
pub(crate) fn paper_copy_to_managed(source_path: String, _paper_id: String) -> Result<String, String> {
    let src = Path::new(&source_path);
    if !src.exists() {
        return Err(format!("Source file not found: {}", source_path));
    }

    let papers_dir = get_papers_dir();
    std::fs::create_dir_all(&papers_dir)
        .map_err(|e| format!("Failed to create papers dir: {e}"))?;

    let filename = src
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let dest = papers_dir.join(&filename);

    // Handle name conflicts: append counter if file exists with different content
    let dest = if dest.exists() && dest != src {
        let stem = src.file_stem().unwrap_or_default().to_string_lossy();
        let ext = src.extension().unwrap_or_default().to_string_lossy();
        let mut counter = 1u32;
        loop {
            let candidate = papers_dir.join(format!("{}_{}.{}", stem, counter, ext));
            if !candidate.exists() {
                break candidate;
            }
            counter += 1;
        }
    } else {
        dest
    };

    // Only copy if not already in managed dir
    if src != dest.as_path() {
        std::fs::copy(src, &dest)
            .map_err(|e| format!("Failed to copy file: {e}"))?;
    }

    Ok(dest.to_string_lossy().to_string())
}

#[tauri::command]
pub(crate) fn paper_save(paper: PaperRecord, db: State<'_, SettingsDb>) -> Result<(), String> {
    db.upsert_paper(&paper).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn paper_list(db: State<'_, SettingsDb>) -> Result<Vec<PaperRecord>, String> {
    db.list_papers().map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn paper_delete(id: String, db: State<'_, SettingsDb>) -> Result<(), String> {
    let managed_path = db
        .get_paper_managed_path(&id)
        .map_err(|e| e.to_string())?;

    // ── Cascade delete related data BEFORE removing the paper record ──

    // FTS search index
    let _ = db.delete_paper_index(&id);
    // OCR paragraph cache
    let _ = db.clear_ocr_cache(&id);
    // Reading sessions
    let _ = db.delete_reading_sessions(&id);
    // Annotations (keyed by file_path)
    if let Some(ref mp) = managed_path {
        let _ = db.delete_annotations(mp);
    }

    // ── Delete the paper DB record ──
    db.delete_paper(&id).map_err(|e| e.to_string())?;

    // ── Delete associated files on disk ──
    if let Some(mp) = managed_path {
        let p = Path::new(&mp);
        // Only ever delete files inside the managed papers directory. A
        // tampered DB (or IPC call) must not be able to remove arbitrary files.
        let papers_dir = crate::settings_db::get_papers_dir();
        let inside_papers = match (papers_dir.canonicalize(), p.canonicalize()) {
            (Ok(dir), Ok(file)) => file.starts_with(&dir),
            _ => false,
        };
        if !inside_papers {
            eprintln!(
                "[paper] refusing to delete file outside papers dir: {}",
                p.display()
            );
        } else {
            // Delete the managed PDF file
            if p.exists() {
                let _ = std::fs::remove_file(p);
            }
            // Delete grobid cache file (<stem>.grobid.json alongside the PDF)
            let grobid_cache = p.with_file_name(format!(
                "{}.grobid.json",
                p.file_stem().unwrap_or_default().to_string_lossy()
            ));
            if grobid_cache.exists() {
                let _ = std::fs::remove_file(&grobid_cache);
            }
        }
    }

    Ok(())
}

#[tauri::command]
pub(crate) fn paper_get_managed_dir() -> Result<String, String> {
    Ok(get_papers_dir().to_string_lossy().to_string())
}

/// Fast first-page title via the Rust header CRF (no OCR/GROBID wait).
#[tauri::command]
pub(crate) async fn paper_extract_title_fast(file_path: String) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::commands::title_crf::extract_title(Path::new(&file_path))
    })
    .await
    .map_err(|e| format!("spawn_blocking failed: {e}"))?
}

#[tauri::command]
pub(crate) fn paper_file_size(file_path: String) -> Result<i64, String> {
    let p = Path::new(&file_path);
    if !p.exists() {
        return Err(format!("File not found: {}", file_path));
    }
    p.metadata()
        .map(|m| m.len() as i64)
        .map_err(|e| format!("Failed to get file size: {e}"))
}

/// Batch variant used when hydrating a library whose rows predate file_size.
/// One IPC round-trip instead of one per paper.
#[tauri::command]
pub(crate) async fn paper_file_sizes(paths: Vec<String>) -> Result<Vec<Option<i64>>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        paths
            .iter()
            .map(|p| {
                std::fs::metadata(p)
                    .ok()
                    .filter(|m| m.is_file())
                    .map(|m| m.len() as i64)
            })
            .collect::<Vec<Option<i64>>>()
    })
    .await
    .map_err(|e| format!("spawn_blocking failed: {e}"))
}

#[tauri::command]
pub(crate) fn paper_rename(
    old_path: String,
    new_title: String,
    db: State<'_, SettingsDb>,
) -> Result<String, String> {
    let old = Path::new(&old_path);
    if !old.exists() {
        return Err(format!("File not found: {}", old_path));
    }

    let parent = old.parent().unwrap_or(Path::new("."));
    let ext = old
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();

    let sanitized: String = new_title
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            // Control characters are rejected by Windows file APIs.
            c if (c as u32) < 0x20 => '_',
            _ => c,
        })
        // Trailing dots/spaces are stripped by Windows or make the name invalid.
        .collect::<String>()
        .trim()
        .trim_end_matches(['.', ' '])
        .to_string();
    if sanitized.is_empty() {
        return Ok(old_path);
    }

    // Windows reserved device names (CON, PRN, AUX, NUL, COM1-9, LPT1-9)
    // can't be used as file names even with an extension.
    let reserved = ["CON", "PRN", "AUX", "NUL"];
    let stem_upper = sanitized.to_uppercase();
    let is_reserved = reserved.contains(&stem_upper.as_str())
        || (stem_upper.len() >= 4
            && (stem_upper.starts_with("COM") || stem_upper.starts_with("LPT"))
            && stem_upper.as_bytes()[3].is_ascii_digit());
    let sanitized = if is_reserved {
        format!("_{}", sanitized)
    } else {
        sanitized
    };

    let new_name = if ext.is_empty() {
        sanitized.clone()
    } else {
        format!("{}.{}", sanitized, ext)
    };
    let new_path = parent.join(&new_name);

    if old == new_path {
        return Ok(new_path.to_string_lossy().to_string());
    }

    let final_path = if new_path.exists() && new_path != old {
        let mut counter = 1u32;
        loop {
            let candidate = if ext.is_empty() {
                parent.join(format!("{}_{}", sanitized, counter))
            } else {
                parent.join(format!("{}_{:02}.{}", sanitized, counter, ext))
            };
            if !candidate.exists() {
                break candidate;
            }
            counter += 1;
        }
    } else {
        new_path
    };

    std::fs::rename(old, &final_path)
        .map_err(|e| format!("Failed to rename: {e}"))?;

    // Keep the Grobid sidecar cache attached to the renamed PDF.
    let sidecar_for = |p: &Path| -> Option<std::path::PathBuf> {
        let stem = p.file_stem()?.to_string_lossy().to_string();
        Some(p.with_file_name(format!("{stem}.grobid.json")))
    };
    if let (Some(old_sidecar), Some(new_sidecar)) = (sidecar_for(old), sidecar_for(&final_path)) {
        if old_sidecar != new_sidecar && old_sidecar.is_file() {
            let _ = std::fs::rename(&old_sidecar, &new_sidecar);
        }
    }

    // Annotations and the papers row are keyed by path; migrate them so the
    // renamed PDF does not lose its highlights or disappear from the library.
    let old_str = old.to_string_lossy().to_string();
    let new_str = final_path.to_string_lossy().to_string();
    if old_str != new_str {
        if let Err(e) = db.rename_annotations(&old_str, &new_str) {
            eprintln!("[paper_rename] failed to migrate annotations: {e}");
        }
        if let Err(e) = db.update_paper_managed_path(&old_str, &new_str) {
            eprintln!("[paper_rename] failed to update paper path: {e}");
        }
    }

    Ok(new_str)
}
