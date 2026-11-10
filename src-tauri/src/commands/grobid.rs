//! Grobid academic paper parsing engine — types, state, commands, and helpers.
//!
//! Parsing strategy: a single `fulltext_to_structured` call already yields
//! structure + metadata + references, so fresh parses go through it once.
//! The dedicated header/references services are only used as fallbacks or
//! when a partial cache leaves exactly one piece missing.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard},
};

use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, State};

// ── Grobid output types ────────────────────────────────────────────────────

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GrobidAuthorOutput {
    pub first_name: Option<String>,
    pub middle_name: Option<String>,
    pub last_name: Option<String>,
    pub full_name: Option<String>,
    pub email: Option<String>,
    pub affiliation: Option<String>,
    pub identifier: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GrobidDateOutput {
    pub year: Option<String>,
    pub month: Option<String>,
    pub day: Option<String>,
    pub raw: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GrobidVenueOutput {
    pub name: Option<String>,
    pub volume: Option<String>,
    pub issue: Option<String>,
    pub pages: Option<String>,
    pub publisher: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GrobidMetadataOutput {
    pub title: Option<String>,
    pub authors: Vec<GrobidAuthorOutput>,
    pub abstract_text: Option<String>,
    pub date: Option<GrobidDateOutput>,
    pub doi: Option<String>,
    pub venue: Option<GrobidVenueOutput>,
    pub keywords: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GrobidSectionOutput {
    pub title: Option<String>,
    pub level: u8,
    pub content: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GrobidFigureOutput {
    pub id: Option<String>,
    pub caption: Option<String>,
    pub description: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GrobidTableOutput {
    pub id: Option<String>,
    pub caption: Option<String>,
    pub content: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GrobidEquationOutput {
    pub id: Option<String>,
    pub content: String,
    pub description: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GrobidRefRankingCache {
    pub journal: String,
    pub zone: i32,
    pub is_top: bool,
    pub is_oa: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GrobidRefOutput {
    pub id: Option<String>,
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub year: Option<String>,
    pub month: Option<String>,
    pub day: Option<String>,
    pub date_raw: Option<String>,
    pub venue: Option<String>,
    pub volume: Option<String>,
    pub issue: Option<String>,
    pub pages: Option<String>,
    pub publisher: Option<String>,
    pub doi: Option<String>,
    pub raw: Option<String>,
    #[serde(default)]
    pub crossref_journal: Option<String>,
    #[serde(default)]
    pub crossref_abstract: Option<String>,
    #[serde(default)]
    pub crossref_doi: Option<String>,
    #[serde(default)]
    pub crossref_url: Option<String>,
    #[serde(default)]
    pub crossref_authors: Option<Vec<String>>,
    #[serde(default)]
    pub crossref_date: Option<String>,
    #[serde(default)]
    pub ranking: Option<GrobidRefRankingCache>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GrobidDocumentOutput {
    pub metadata: GrobidMetadataOutput,
    pub sections: Vec<GrobidSectionOutput>,
    pub figures: Vec<GrobidFigureOutput>,
    pub tables: Vec<GrobidTableOutput>,
    pub equations: Vec<GrobidEquationOutput>,
    pub references: Vec<GrobidRefOutput>,
    /// True once reference extraction has actually run. An empty reference
    /// list can be a real result (paper without a bibliography) and must not
    /// trigger a re-parse on every open.
    #[serde(default)]
    pub references_parsed: bool,
}

// ── Grobid engine state ────────────────────────────────────────────────────

pub struct GrobidEngineState {
    pub status: Arc<Mutex<String>>,
    pub error_msg: Arc<Mutex<Option<String>>>,
    pub cached_result: Arc<Mutex<Option<(String, GrobidDocumentOutput)>>>,
    pub init_done: Arc<Condvar>,
}

// ── Internal types ─────────────────────────────────────────────────────────

#[derive(Serialize, Clone)]
struct GrobidParseEvent {
    status: String,
    message: String,
    file_path: Option<String>,
    result: Option<GrobidDocumentOutput>,
    error: Option<String>,
}

// ── Shared helpers ─────────────────────────────────────────────────────────

pub(crate) fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else {
            std::fs::copy(entry.path(), &dst_path)?;
        }
    }
    Ok(())
}

/// Lock a mutex, recovering the data if a previous holder panicked.
/// The GROBID caches are advisory; a poisoned lock must not take down commands.
fn lock_or_recover<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    match m.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

// ── Grobid JSON file cache helpers ─────────────────────────────────────────

fn grobid_cache_path(pdf_path: &Path) -> PathBuf {
    let stem = pdf_path.file_stem().unwrap_or_default().to_string_lossy();
    pdf_path.with_file_name(format!("{}.grobid.json", stem))
}

/// v2 cache wrapper: records the source PDF's (size, mtime) so a replaced or
/// updated PDF invalidates stale parse results.
#[derive(Serialize, Deserialize)]
struct GrobidCacheFile {
    cache_version: u16,
    source_size: Option<u64>,
    source_modified_secs: Option<u64>,
    doc: GrobidDocumentOutput,
}

fn source_fingerprint(pdf_path: &Path) -> (Option<u64>, Option<u64>) {
    match std::fs::metadata(pdf_path) {
        Ok(m) => (
            Some(m.len()),
            m.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs()),
        ),
        Err(_) => (None, None),
    }
}

/// GROBID parses a content-addressed snapshot, so renaming the library copy
/// (done right after import) cannot break an in-flight parse. The snapshot is
/// reused for identical content and pruned after a week.
fn parse_snapshot_path(file_path: &str) -> Result<PathBuf, String> {
    let bytes = std::fs::read(file_path).map_err(|e| format!("read pdf for snapshot: {e}"))?;
    let hash: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let dir = crate::settings_db::get_papers_dir().join(".grobid-parse");
    std::fs::create_dir_all(&dir).map_err(|e| format!("create snapshot dir: {e}"))?;
    let snapshot = dir.join(format!("{hash}.pdf"));

    let up_to_date = std::fs::metadata(&snapshot)
        .map(|m| m.len() as usize == bytes.len())
        .unwrap_or(false);
    if !up_to_date {
        let tmp = dir.join(format!("{hash}.{}.tmp", std::process::id()));
        std::fs::write(&tmp, &bytes).map_err(|e| format!("write snapshot: {e}"))?;
        if std::fs::rename(&tmp, &snapshot).is_err() {
            let _ = std::fs::remove_file(&tmp);
            if !snapshot.is_file() {
                return Err("deploy snapshot failed".to_string());
            }
        }
    }

    prune_snapshots(&dir);
    Ok(snapshot)
}

fn prune_snapshots(dir: &Path) {
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(7 * 24 * 3600));
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let Ok(modified) = meta.modified() else { continue };
        if cutoff.map(|c| modified < c).unwrap_or(false) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Snapshot path for parsing; falls back to the original when the copy fails.
fn parse_input_path(file_path: &str) -> PathBuf {
    if !Path::new(file_path).exists() {
        return PathBuf::from(file_path);
    }
    match parse_snapshot_path(file_path) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[grobid] snapshot failed ({e}); parsing original file");
            PathBuf::from(file_path)
        }
    }
}

fn load_grobid_json_cache(pdf_path: &Path) -> Option<GrobidDocumentOutput> {
    let cache_path = grobid_cache_path(pdf_path);
    if !cache_path.exists() {
        eprintln!("[grobid] JSON cache miss: {} (not found)", cache_path.display());
        return None;
    }
    let content = match std::fs::read_to_string(&cache_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[grobid] JSON cache read error: {e}");
            return None;
        }
    };

    // v2: validate the source PDF fingerprint so an updated file re-parses.
    if let Ok(wrapper) = serde_json::from_str::<GrobidCacheFile>(&content) {
        let (size, mtime) = source_fingerprint(pdf_path);
        let size_changed = wrapper.source_size.is_some_and(|s| Some(s) != size);
        let mtime_changed = wrapper
            .source_modified_secs
            .is_some_and(|s| Some(s) != mtime);
        if size_changed || mtime_changed {
            eprintln!(
                "[grobid] JSON cache STALE (source file changed), re-parsing: {}",
                cache_path.display()
            );
            return None;
        }
        return Some(wrapper.doc);
    }

    // v1 legacy format: the raw document, accepted without fingerprint checks.
    match serde_json::from_str::<GrobidDocumentOutput>(&content) {
        Ok(doc) => {
            eprintln!(
                "[grobid] JSON cache HIT (v1): {} ({} sections, {} refs)",
                cache_path.display(),
                doc.sections.len(),
                doc.references.len()
            );
            Some(doc)
        }
        Err(e) => {
            eprintln!("[grobid] JSON cache parse error: {e}");
            None
        }
    }
}

fn save_grobid_json_cache(pdf_path: &Path, result: &GrobidDocumentOutput) {
    let cache_path = grobid_cache_path(pdf_path);
    let (size, mtime) = source_fingerprint(pdf_path);
    let wrapper = GrobidCacheFile {
        cache_version: 2,
        source_size: size,
        source_modified_secs: mtime,
        doc: result.clone(),
    };
    match serde_json::to_string_pretty(&wrapper) {
        Ok(json) => {
            if let Err(e) = std::fs::write(&cache_path, json) {
                eprintln!(
                    "[grobid] Failed to write JSON cache to {}: {e}",
                    cache_path.display()
                );
            } else {
                eprintln!("[grobid] JSON cache saved to: {}", cache_path.display());
            }
        }
        Err(e) => {
            eprintln!("[grobid] JSON cache serialize error: {e}");
        }
    }
}

// ── grobid-rs → output mapping ─────────────────────────────────────────────

fn map_metadata(meta: &grobid_rs::DocumentMetadata) -> GrobidMetadataOutput {
    GrobidMetadataOutput {
        title: meta.title.clone(),
        authors: meta
            .authors
            .iter()
            .map(|a| GrobidAuthorOutput {
                first_name: a.first_name.clone(),
                middle_name: a.middle_name.clone(),
                last_name: a.last_name.clone(),
                full_name: a.full_name.clone(),
                email: a.email.clone(),
                affiliation: a.affiliation.clone(),
                identifier: a.identifier.clone(),
            })
            .collect(),
        abstract_text: meta.abstract_text.clone(),
        date: meta.date.as_ref().map(|d| GrobidDateOutput {
            year: d.year.clone(),
            month: d.month.clone(),
            day: d.day.clone(),
            raw: d.raw.clone(),
        }),
        doi: meta.doi.clone(),
        venue: meta.venue.as_ref().map(|v| GrobidVenueOutput {
            name: v.name.clone(),
            volume: v.volume.clone(),
            issue: v.issue.clone(),
            pages: v.pages.clone(),
            publisher: v.publisher.clone(),
        }),
        keywords: meta.keywords.clone(),
    }
}

fn map_references(refs: &[grobid_rs::Reference]) -> Vec<GrobidRefOutput> {
    refs.iter()
        .map(|r| GrobidRefOutput {
            id: r.id.clone(),
            title: r.title.clone(),
            authors: r.authors.clone(),
            year: r.date.as_ref().and_then(|d| d.year.clone()),
            month: r.date.as_ref().and_then(|d| d.month.clone()),
            day: r.date.as_ref().and_then(|d| d.day.clone()),
            date_raw: r.date.as_ref().and_then(|d| d.raw.clone()),
            venue: r.venue.clone(),
            volume: r.volume.clone(),
            issue: r.issue.clone(),
            pages: r.pages.clone(),
            publisher: r.publisher.clone(),
            doi: r.doi.clone(),
            raw: r.raw.clone(),
            crossref_journal: None,
            crossref_abstract: None,
            crossref_doi: None,
            crossref_url: None,
            crossref_authors: None,
            crossref_date: None,
            ranking: None,
        })
        .collect()
}

fn metadata_is_empty(meta: &GrobidMetadataOutput) -> bool {
    meta.title.is_none()
        && meta.authors.is_empty()
        && meta.abstract_text.is_none()
        && meta.doi.is_none()
}

/// One-pass parse: a single fulltext call yields structure + metadata +
/// references. The dedicated header service only supplements metadata when
/// the fulltext pipeline produced none.
fn parse_full_document(path: &Path) -> Result<GrobidDocumentOutput, String> {
    let t0 = std::time::Instant::now();
    let doc = grobid_rs::fulltext_to_structured(path)
        .map_err(|e| format!("fulltext parse failed: {e}"))?;

    let has_structure = doc.full_text.is_some();
    let has_refs = !doc.references.is_empty();
    if !has_structure && !has_refs && metadata_is_empty(&map_metadata(&doc.metadata)) {
        return Err("fulltext parse produced no usable content".to_string());
    }

    let mut out = GrobidDocumentOutput {
        metadata: map_metadata(&doc.metadata),
        sections: Vec::new(),
        figures: Vec::new(),
        tables: Vec::new(),
        equations: Vec::new(),
        references: map_references(&doc.references),
        // The fulltext pipeline ran the reference model — an empty list is a
        // real result, not a missing piece.
        references_parsed: true,
    };

    if let Some(ft) = &doc.full_text {
        out.sections = flatten_sections(&ft.sections);
        out.figures = ft
            .figures
            .iter()
            .map(|f| GrobidFigureOutput {
                id: f.id.clone(),
                caption: f.caption.clone(),
                description: f.description.clone(),
            })
            .collect();
        out.tables = ft
            .tables
            .iter()
            .map(|t| GrobidTableOutput {
                id: t.id.clone(),
                caption: t.caption.clone(),
                content: t.content.clone(),
            })
            .collect();
        out.equations = ft
            .equations
            .iter()
            .map(|e| GrobidEquationOutput {
                id: e.id.clone(),
                content: e.content.clone(),
                description: e.description.clone(),
            })
            .collect();
    }

    if metadata_is_empty(&out.metadata) {
        if let Ok(meta) = grobid_rs::process_header_structured(path) {
            out.metadata = map_metadata(&meta);
        }
    }

    eprintln!(
        "[grobid] one-pass parse OK in {}ms: {} sections, {} figures, {} tables, {} equations, {} refs",
        t0.elapsed().as_millis(),
        out.sections.len(),
        out.figures.len(),
        out.tables.len(),
        out.equations.len(),
        out.references.len(),
    );
    Ok(out)
}

// ── Structure extraction ───────────────────────────────────────────────────

type StructureBundle = (
    Vec<GrobidSectionOutput>,
    Vec<GrobidFigureOutput>,
    Vec<GrobidTableOutput>,
    Vec<GrobidEquationOutput>,
);

/// Fallback structure extraction used when the one-pass fulltext parse fails.
/// Strategy 1 uses the structured fulltext API; strategy 2 re-parses the raw
/// TEI XML by hand.
fn extract_structure(path: &Path) -> StructureBundle {
    eprintln!(
        "[grobid] structure fallback 1: calling fulltext_to_structured for {}",
        path.display()
    );
    match grobid_rs::fulltext_to_structured(path) {
        Ok(doc) => {
            if let Some(ft) = &doc.full_text {
                eprintln!(
                    "[grobid] structure fallback 1 OK: {} sections, {} figures, {} tables",
                    ft.sections.len(),
                    ft.figures.len(),
                    ft.tables.len(),
                );
                return structure_from_fulltext(ft);
            }
            eprintln!("[grobid] structure fallback 1: full_text is None — trying TEI parse");
        }
        Err(e) => {
            eprintln!("[grobid] structure fallback 1 FAILED: {e}");
        }
    }

    eprintln!(
        "[grobid] structure fallback 2: calling fulltext_to_tei for {}",
        path.display()
    );
    match grobid_rs::fulltext_to_tei(path) {
        Ok(tei_xml) => {
            eprintln!(
                "[grobid] structure fallback 2: got TEI XML ({} chars), doing manual parse",
                tei_xml.len()
            );
            let (sections, figures, tables) = parse_tei_xml_manual(&tei_xml);
            if !sections.is_empty() || !figures.is_empty() || !tables.is_empty() {
                return (sections, figures, tables, Vec::new());
            }
            eprintln!("[grobid] Manual TEI parse found nothing useful");
        }
        Err(e) => {
            eprintln!("[grobid] structure fallback 2: fulltext_to_tei FAILED: {e}");
        }
    }

    eprintln!("[grobid] All structure extraction strategies failed → empty structure");
    (Vec::new(), Vec::new(), Vec::new(), Vec::new())
}

fn structure_from_fulltext(ft: &grobid_rs::FullText) -> StructureBundle {
    (
        flatten_sections(&ft.sections),
        ft.figures
            .iter()
            .map(|f| GrobidFigureOutput {
                id: f.id.clone(),
                caption: f.caption.clone(),
                description: f.description.clone(),
            })
            .collect(),
        ft.tables
            .iter()
            .map(|t| GrobidTableOutput {
                id: t.id.clone(),
                caption: t.caption.clone(),
                content: t.content.clone(),
            })
            .collect(),
        ft.equations
            .iter()
            .map(|e| GrobidEquationOutput {
                id: e.id.clone(),
                content: e.content.clone(),
                description: e.description.clone(),
            })
            .collect(),
    )
}

fn flatten_sections(sections: &[grobid_rs::Section]) -> Vec<GrobidSectionOutput> {
    let mut result = Vec::new();
    for sec in sections {
        result.push(GrobidSectionOutput {
            title: sec.title.clone(),
            level: sec.level,
            content: sec.content.clone(),
        });
        if !sec.subsections.is_empty() {
            result.extend(flatten_sections(&sec.subsections));
        }
    }
    result
}

// ── Manual TEI XML parser ──────────────────────────────────────────────────

/// Compile a fixed TEI pattern once per process. Patterns are static and
/// known-valid; a compile failure is a programmer error surfaced loudly.
macro_rules! static_regex {
    ($name:ident, $pattern:expr) => {
        fn $name() -> &'static Regex {
            static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
            RE.get_or_init(|| Regex::new($pattern).expect("invalid static TEI regex"))
        }
    };
}

static_regex!(body_re, r"(?is)<body[^>]*>(.*?)</body>");
static_regex!(div_re, r"(?is)<div\b[^>]*>(.*?)</div>");
static_regex!(head_re, r"(?is)<head\b[^>]*>(.*?)</head>");
static_regex!(p_re, r"(?is)<p\b[^>]*>(.*?)</p>");
static_regex!(tag_re, r"<[^>]+>");
static_regex!(figure_re, r#"(?is)<figure\b[^>]*type\s*=\s*"figure"[^>]*>(.*?)</figure>"#);
static_regex!(generic_fig_re, r"(?is)<figure\b[^>]*>(.*?)</figure>");
static_regex!(figdesc_re, r"(?is)<figDesc\b[^>]*>(.*?)</figDesc>");
static_regex!(label_re, r"(?is)<label\b[^>]*>(.*?)</label>");
static_regex!(id_re, r#"xml:id\s*=\s*"([^"]+)""#);
static_regex!(table_re, r#"(?is)<figure\b[^>]*type\s*=\s*"table"[^>]*>(.*?)</figure>"#);
static_regex!(generic_table_re, r"(?is)<table\b[^>]*>(.*?)</table>");

fn strip_tags(raw: &str, tag_re: &Regex) -> String {
    tag_re.replace_all(raw, "").trim().to_string()
}

/// Extract (caption, label, id) from a `<figure>` or table block's inner XML.
fn extract_figure_meta(
    content: &str,
    figdesc_re: &Regex,
    label_re: &Regex,
    id_re: &Regex,
    tag_re: &Regex,
) -> (Option<String>, Option<String>, Option<String>) {
    let caption = figdesc_re
        .captures(content)
        .and_then(|c| c.get(1))
        .map(|m| strip_tags(m.as_str(), tag_re))
        .filter(|s| !s.is_empty());
    let label = label_re
        .captures(content)
        .and_then(|c| c.get(1))
        .map(|m| strip_tags(m.as_str(), tag_re))
        .filter(|s| !s.is_empty());
    let id = id_re
        .captures(content)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());
    (caption, label, id)
}

fn parse_tei_xml_manual(
    tei_xml: &str,
) -> (
    Vec<GrobidSectionOutput>,
    Vec<GrobidFigureOutput>,
    Vec<GrobidTableOutput>,
) {
    let body_re = body_re();
    let div_re = div_re();
    let head_re = head_re();
    let p_re = p_re();
    let tag_re = tag_re();
    let figure_re = figure_re();
    let generic_fig_re = generic_fig_re();
    let figdesc_re = figdesc_re();
    let label_re = label_re();
    let id_re = id_re();
    let table_re = table_re();
    let generic_table_re = generic_table_re();

    let mut sections = Vec::new();
    let mut figures = Vec::new();
    let mut tables = Vec::new();

    let body = body_re
        .captures(tei_xml)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
        .unwrap_or(tei_xml);

    for cap in div_re.captures_iter(body) {
        let div_content = cap.get(1).map(|m| m.as_str()).unwrap_or("");

        let title = head_re
            .captures(div_content)
            .and_then(|c| c.get(1))
            .map(|m| strip_tags(m.as_str(), tag_re))
            .filter(|s| !s.is_empty());

        let mut para_texts: Vec<String> = Vec::new();
        for p_cap in p_re.captures_iter(div_content) {
            let raw = p_cap.get(1).map(|m| m.as_str()).unwrap_or("");
            let clean = strip_tags(raw, tag_re);
            if !clean.is_empty() {
                para_texts.push(clean);
            }
        }

        let content = para_texts.join(" ");
        if title.is_some() || !content.is_empty() {
            sections.push(GrobidSectionOutput {
                title,
                level: 1,
                content: if content.len() > 2000 {
                    let end = content.floor_char_boundary(2000);
                    content[..end].to_string()
                } else {
                    content
                },
            });
        }
    }

    for sec in sections.iter_mut() {
        if let Some(ref title_text) = sec.title {
            let trimmed = title_text.trim();
            if trimmed
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
            {
                let dot_count = trimmed
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .filter(|c| *c == '.')
                    .count();
                sec.level = (dot_count + 1).min(6) as u8;
            }
        }
    }

    // Figures: prefer blocks explicitly typed as "figure".
    for cap in figure_re.captures_iter(body) {
        let fig_content = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let (caption, label, id) = extract_figure_meta(fig_content, figdesc_re, label_re, id_re, tag_re);
        figures.push(GrobidFigureOutput {
            id: id.or(label),
            caption,
            description: None,
        });
    }

    if figures.is_empty() {
        for cap in generic_fig_re.captures_iter(body) {
            let fig_content = cap.get(1).map(|m| m.as_str()).unwrap_or("");
            if fig_content.contains("type=\"table\"") || fig_content.contains("type='table'") {
                continue;
            }
            let (caption, label, id) =
                extract_figure_meta(fig_content, figdesc_re, label_re, id_re, tag_re);
            if caption.is_some() || label.is_some() {
                figures.push(GrobidFigureOutput {
                    id: id.or(label),
                    caption,
                    description: None,
                });
            }
        }
    }

    // Tables: prefer blocks explicitly typed as "table".
    for cap in table_re.captures_iter(body) {
        let tbl_content = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let (caption, label, id) =
            extract_figure_meta(tbl_content, figdesc_re, label_re, id_re, tag_re);
        tables.push(GrobidTableOutput {
            id: id.or(label),
            caption,
            content: None,
        });
    }

    if tables.is_empty() {
        for (idx, cap) in generic_table_re.captures_iter(body).enumerate() {
            let tbl_content = cap.get(1).map(|m| m.as_str()).unwrap_or("");
            let (caption, _, _) =
                extract_figure_meta(tbl_content, figdesc_re, label_re, id_re, tag_re);
            tables.push(GrobidTableOutput {
                id: Some(format!("T{}", idx + 1)),
                caption,
                content: None,
            });
        }
    }

    eprintln!(
        "[grobid] manual TEI parse: {} sections, {} figures, {} tables",
        sections.len(),
        figures.len(),
        tables.len()
    );

    (sections, figures, tables)
}

// ── Condvar helper ─────────────────────────────────────────────────────────

fn wait_for_grobid_done(
    status: Arc<Mutex<String>>,
    init_done: Arc<Condvar>,
    timeout_secs: u64,
) -> Result<String, String> {
    let guard = lock_or_recover(&status);
    let (guard, timeout_result) = init_done
        .wait_timeout_while(
            guard,
            std::time::Duration::from_secs(timeout_secs),
            |s| *s == "initializing" || *s == "uninitialized",
        )
        .map_err(|_| "Grobid state lock poisoned while waiting for initialization".to_string())?;
    if timeout_result.timed_out() {
        return Err("Timed out waiting for Grobid engine initialization".to_string());
    }
    let status_str = guard.clone();
    drop(guard);
    if status_str == "ready" {
        Ok(status_str)
    } else if status_str == "error" {
        Err("Grobid engine initialization failed".to_string())
    } else {
        Err(format!(
            "Grobid engine in unexpected state: {status_str}"
        ))
    }
}

// ── Commands ───────────────────────────────────────────────────────────────

#[tauri::command]
pub(crate) async fn grobid_ensure_ready(
    state: State<'_, GrobidEngineState>,
) -> Result<String, String> {
    let should_init = {
        let mut guard = lock_or_recover(&state.status);
        match guard.as_str() {
            "ready" => return Ok("ready".to_string()),
            "error" => {
                let err = lock_or_recover(&state.error_msg)
                    .clone()
                    .unwrap_or_else(|| "unknown error".to_string());
                return Err(format!(
                    "Grobid engine previously failed to initialize: {err}"
                ));
            }
            "initializing" => false,
            "uninitialized" => {
                *guard = "initializing".to_string();
                true
            }
            other => {
                return Err(format!("Grobid engine in unexpected state: {other}"));
            }
        }
    };

    if !should_init {
        eprintln!("[grobid] ensure_ready: init already in progress, waiting…");
        let status_arc = state.status.clone();
        let init_done = state.init_done.clone();
        return tauri::async_runtime::spawn_blocking(move || {
            wait_for_grobid_done(status_arc, init_done, 300)
        })
        .await
        .map_err(|e| format!("spawn_blocking failed: {e}"))?;
    }

    /// Recursively search for a directory containing `runtime` up to `max_depth` levels.
    /// Returns the path that directly contains `runtime`, or None.
    fn find_runtime_parent(base: &Path, max_depth: usize) -> Option<PathBuf> {
        if max_depth == 0 {
            return None;
        }
        if base.join("runtime").exists() {
            return Some(base.to_path_buf());
        }
        if let Ok(entries) = std::fs::read_dir(base) {
            for entry in entries.filter_map(|e| e.ok()) {
                if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    if let Some(found) = find_runtime_parent(&entry.path(), max_depth - 1) {
                        return Some(found);
                    }
                }
            }
        }
        None
    }

    let dev_path = PathBuf::from(env!("GROBID_RS_ASSETS_PATH"));
    let base_path = if dev_path.join("runtime").exists() {
        dev_path
    } else {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .unwrap_or_default();
        ["grobid-assets", "grobid_assets", "grobid-0.9.1"]
            .iter()
            .map(|name| exe_dir.join(name))
            .find(|p| p.join("runtime").exists())
            .or_else(|| {
                // If not found directly, search recursively inside each candidate
                ["grobid-assets", "grobid_assets", "grobid-0.9.1"]
                    .iter()
                    .find_map(|name| find_runtime_parent(&exe_dir.join(name), 3))
            })
            .unwrap_or(dev_path)
    };
    let status_arc = state.status.clone();
    let error_arc = state.error_msg.clone();
    let init_done = state.init_done.clone();

    let result = tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let grobid_dir = base_path.join("grobid");
        let runtime_dir = base_path.join("runtime");

        if !runtime_dir.exists() {
            return Err(format!(
                "Grobid runtime directory not found: {}",
                runtime_dir.display()
            ));
        }

        let grobid_home_dst = grobid_dir.join("grobid-home");
        if !grobid_home_dst.join("models").exists() {
            let grobid_home_src = base_path.join("grobid-home");
            if grobid_home_src.exists() {
                std::fs::create_dir_all(&grobid_dir)
                    .map_err(|e| format!("Failed to create grobid dir: {e}"))?;
                copy_dir_recursive(&grobid_home_src, &grobid_home_dst)
                    .map_err(|e| format!("Failed to copy grobid-home: {e}"))?;
            }
        }

        let jar_name = "grobid-core-0.9.1-onejar.jar";
        let expected_jar = grobid_dir.join("grobid-core/build/libs").join(jar_name);
        if !expected_jar.exists() {
            let src_jar = base_path.join(jar_name);
            if src_jar.exists() {
                let jar_dir = expected_jar.parent().unwrap();
                std::fs::create_dir_all(jar_dir)
                    .map_err(|e| format!("Failed to create JAR directory: {e}"))?;
                std::fs::copy(&src_jar, &expected_jar)
                    .map_err(|e| format!("Failed to copy JAR: {e}"))?;
            }
        }

        let config = grobid_rs::GrobidConfig::builder()
            .base_path(&base_path)
            .build();

        match grobid_rs::init(&config) {
            Ok(()) => Ok(()),
            Err(e) => Err(format!("Grobid init failed: {e}")),
        }
    })
    .await
    .map_err(|e| format!("spawn_blocking failed: {e}"));

    let final_result = match result {
        Ok(Ok(())) => {
            *lock_or_recover(&status_arc) = "ready".to_string();
            Ok("ready".to_string())
        }
        Ok(Err(e)) | Err(e) => {
            *lock_or_recover(&status_arc) = "error".to_string();
            *lock_or_recover(&error_arc) = Some(e.clone());
            Err(e)
        }
    };
    init_done.notify_all();
    final_result
}

#[tauri::command]
pub(crate) async fn grobid_parse_document(
    app: AppHandle,
    file_path: String,
    force: Option<bool>,
    structure_only: Option<bool>,
    state: State<'_, GrobidEngineState>,
) -> Result<GrobidDocumentOutput, String> {
    let force_reparse = force.unwrap_or(false);
    let structure_only = structure_only.unwrap_or(false);

    // Structure-only re-parse: reuse cached metadata/refs, re-run fulltext.
    if structure_only {
        let cached = lock_or_recover(&state.cached_result).clone();
        if let Some((ref cached_path, ref cached_doc)) = cached {
            if cached_path == &file_path {
                let path = parse_input_path(&file_path);
                let app_clone = app.clone();

                let _ = app.emit(
                    "grobid-parse-event",
                    GrobidParseEvent {
                        status: "parsing".to_string(),
                        message: "正在重新解析文档结构…".to_string(),
                        file_path: Some(file_path.clone()),
                        result: None,
                        error: None,
                    },
                );

                let cached_meta = cached_doc.metadata.clone();
                let cached_refs = cached_doc.references.clone();
                let cached_refs_parsed =
                    cached_doc.references_parsed || !cached_doc.references.is_empty();
                let cached_result_arc = state.cached_result.clone();

                let parse_result =
                    tauri::async_runtime::spawn_blocking(
                        move || -> Result<GrobidDocumentOutput, String> {
                            eprintln!(
                                "[grobid] structure_only re-parse for {}",
                                path.display()
                            );
                            let (sections, figures, tables, equations) = extract_structure(&path);

                            Ok(GrobidDocumentOutput {
                                metadata: cached_meta,
                                sections,
                                figures,
                                tables,
                                equations,
                                references: cached_refs,
                                references_parsed: cached_refs_parsed,
                            })
                        },
                    )
                    .await
                    .map_err(|e| format!("spawn_blocking failed: {e}"))?;

                return match parse_result {
                    Ok(result) => {
                        *lock_or_recover(&cached_result_arc) =
                            Some((file_path.clone(), result.clone()));
                        // Only save cache if result has meaningful content
                        if !result.sections.is_empty() || !result.references.is_empty() {
                            let pdf_path = PathBuf::from(&file_path);
                            save_grobid_json_cache(&pdf_path, &result);
                        }
                        let _ = app_clone.emit(
                            "grobid-parse-event",
                            GrobidParseEvent {
                                status: "completed".to_string(),
                                message: format!(
                                    "结构重解析完成: {} 章节, {} 图片, {} 表格",
                                    result.sections.len(),
                                    result.figures.len(),
                                    result.tables.len()
                                ),
                                file_path: Some(file_path.clone()),
                                result: Some(result.clone()),
                                error: None,
                            },
                        );
                        Ok(result)
                    }
                    Err(e) => {
                        let _ = app_clone.emit(
                            "grobid-parse-event",
                            GrobidParseEvent {
                                status: "error".to_string(),
                                message: format!("结构重解析失败: {e}"),
                                file_path: Some(file_path.clone()),
                                result: None,
                                error: Some(e.clone()),
                            },
                        );
                        Err(e)
                    }
                };
            }
        }
        eprintln!(
            "[grobid] structure_only requested but no cache for {}, doing full parse",
            file_path
        );
    }

    // ── Early exit if PDF file no longer exists (e.g. paper was deleted) ──
    if !Path::new(&file_path).exists() {
        eprintln!("[grobid] PDF file not found, skipping: {}", file_path);
        return Err(format!("PDF file not found: {}", file_path));
    }

    // Check caches
    let mut cached_meta_opt: Option<GrobidMetadataOutput> = None;
    let mut cached_refs_opt: Option<Vec<GrobidRefOutput>> = None;
    let mut cached_sections_opt: Option<Vec<GrobidSectionOutput>> = None;
    let mut cached_figures_opt: Option<Vec<GrobidFigureOutput>> = None;
    let mut cached_tables_opt: Option<Vec<GrobidTableOutput>> = None;
    let mut need_structure = true;
    let mut need_references = true;

    if !force_reparse {
        let mem_cached = {
            let guard = lock_or_recover(&state.cached_result);
            match guard.as_ref() {
                Some((p, r)) if p == &file_path => {
                    eprintln!("[grobid] in-memory cache HIT for {}", file_path);
                    Some(r.clone())
                }
                Some((p, _)) => {
                    eprintln!(
                        "[grobid] in-memory cache MISS (cached={}, requested={})",
                        p, file_path
                    );
                    None
                }
                None => None,
            }
        };
        let file_cached = if mem_cached.is_none() {
            load_grobid_json_cache(&PathBuf::from(&file_path))
        } else {
            None
        };

        if let Some(doc) = mem_cached.or(file_cached) {
            let has_sections = !doc.sections.is_empty();
            // An empty reference list is only "complete" if extraction ran.
            let has_references = !doc.references.is_empty() || doc.references_parsed;

            if has_sections && has_references {
                eprintln!("[grobid] using complete cache for {}", file_path);
                *lock_or_recover(&state.cached_result) = Some((file_path.clone(), doc.clone()));
                let _ = app.emit(
                    "grobid-parse-event",
                    GrobidParseEvent {
                        status: "completed".to_string(),
                        message: "使用缓存结果".to_string(),
                        file_path: Some(file_path.clone()),
                        result: Some(doc.clone()),
                        error: None,
                    },
                );
                return Ok(doc);
            }

            need_structure = !has_sections;
            need_references = !has_references;
            eprintln!(
                "[grobid] partial cache for {} (sections={}, refs={}), will re-parse missing parts",
                file_path,
                if has_sections { "ok" } else { "MISSING" },
                if has_references { "ok" } else { "MISSING" }
            );
            cached_meta_opt = Some(doc.metadata);
            if has_sections {
                cached_sections_opt = Some(doc.sections);
                cached_figures_opt = Some(doc.figures);
                cached_tables_opt = Some(doc.tables);
            }
            if has_references {
                cached_refs_opt = Some(doc.references);
            }
        } else {
            eprintln!(
                "[grobid] no cache found for {}, will do full parse",
                file_path
            );
        }
    }

    // Ensure engine is ready
    let status = lock_or_recover(&state.status).clone();
    if status != "ready" {
        let _ = app.emit(
            "grobid-parse-event",
            GrobidParseEvent {
                status: "initializing".to_string(),
                message: "正在初始化 Grobid 引擎…".to_string(),
                file_path: Some(file_path.clone()),
                result: None,
                error: None,
            },
        );

        if let Err(e) = grobid_ensure_ready(state.clone()).await {
            let _ = app.emit(
                "grobid-parse-event",
                GrobidParseEvent {
                    status: "error".to_string(),
                    message: format!("引擎初始化失败: {e}"),
                    file_path: Some(file_path.clone()),
                    result: None,
                    error: Some(e.clone()),
                },
            );
            return Err(e);
        }
    }

    let parse_desc = if need_structure && need_references {
        "正在解析 PDF（结构与参考文献）…".to_string()
    } else if need_structure {
        "正在重新解析文档结构…".to_string()
    } else if need_references {
        "正在重新解析参考文献…".to_string()
    } else {
        "正在解析 PDF…".to_string()
    };
    let _ = app.emit(
        "grobid-parse-event",
        GrobidParseEvent {
            status: "parsing".to_string(),
            message: parse_desc,
            file_path: Some(file_path.clone()),
            result: None,
            error: None,
        },
    );

    let path = parse_input_path(&file_path);
    let app_clone = app.clone();
    let cached_result_arc = state.cached_result.clone();

    let parse_result = tauri::async_runtime::spawn_blocking(move || -> Result<GrobidDocumentOutput, String> {
        // The common case (fresh parse or everything missing): one fulltext
        // pass produces structure + metadata + references together.
        if need_structure {
            match parse_full_document(&path) {
                Ok(mut doc) => {
                    // Cached metadata (if any partial cache existed) wins — it
                    // may carry enrichment from previous runs. Borrow only:
                    // the multi-pass fallback below still needs these options.
                    if let Some(meta) = cached_meta_opt.as_ref() {
                        doc.metadata = meta.clone();
                    }
                    // Cached references carry crossref/ranking enrichment that
                    // a fresh parse would discard.
                    if !need_references {
                        doc.references = cached_refs_opt.clone().unwrap_or_default();
                    }
                    return Ok(doc);
                }
                Err(e) => {
                    eprintln!("[grobid] one-pass parse failed ({e}); falling back to multi-pass");
                }
            }

            // Multi-pass fallback: manual TEI structure + header + references.
            let (sections, figures, tables, equations) = extract_structure(&path);

            let metadata = if let Some(meta) = cached_meta_opt {
                eprintln!("[grobid] using cached metadata, skipping header re-parse");
                meta
            } else {
                match grobid_rs::process_header_structured(&path) {
                    Ok(meta) => map_metadata(&meta),
                    Err(e) => {
                        eprintln!("[grobid] header parsing failed: {e}");
                        GrobidMetadataOutput {
                            title: None,
                            authors: Vec::new(),
                            abstract_text: None,
                            date: None,
                            doi: None,
                            venue: None,
                            keywords: Vec::new(),
                        }
                    }
                }
            };

            let references = if need_references {
                eprintln!("[grobid] re-parsing references (missing from cache)");
                match grobid_rs::process_references_structured(&path) {
                    Ok(refs) => (map_references(&refs), true),
                    Err(e) => {
                        eprintln!("[grobid] references parsing failed: {e}");
                        (cached_refs_opt.unwrap_or_default(), false)
                    }
                }
            } else {
                eprintln!("[grobid] using cached references, skipping references re-parse");
                (cached_refs_opt.unwrap_or_default(), true)
            };

            return Ok(GrobidDocumentOutput {
                metadata,
                sections,
                figures,
                tables,
                equations,
                references: references.0,
                references_parsed: references.1,
            });
        }

        // Structure is cached; only references may be missing. The dedicated
        // references service is cheaper than a full fulltext pass.
        let metadata = if let Some(meta) = cached_meta_opt {
            meta
        } else {
            match grobid_rs::process_header_structured(&path) {
                Ok(meta) => map_metadata(&meta),
                Err(e) => {
                    eprintln!("[grobid] header parsing failed: {e}");
                    GrobidMetadataOutput {
                        title: None,
                        authors: Vec::new(),
                        abstract_text: None,
                        date: None,
                        doi: None,
                        venue: None,
                        keywords: Vec::new(),
                    }
                }
            }
        };

        let references = if need_references {
            eprintln!("[grobid] re-parsing references (missing from cache)");
            match grobid_rs::process_references_structured(&path) {
                Ok(refs) => (map_references(&refs), true),
                Err(e) => {
                    eprintln!("[grobid] references parsing failed: {e}");
                    (cached_refs_opt.unwrap_or_default(), false)
                }
            }
        } else {
            (cached_refs_opt.unwrap_or_default(), true)
        };

        Ok(GrobidDocumentOutput {
            metadata,
            sections: cached_sections_opt.unwrap_or_default(),
            figures: cached_figures_opt.unwrap_or_default(),
            tables: cached_tables_opt.unwrap_or_default(),
            equations: Vec::new(),
            references: references.0,
            references_parsed: references.1,
        })
    })
    .await
    .map_err(|e| format!("spawn_blocking failed: {e}"))?;

    match parse_result {
        Ok(result) => {
            *lock_or_recover(&cached_result_arc) = Some((file_path.clone(), result.clone()));
            // Only save cache if result has meaningful content (avoid orphan empty caches)
            if !result.sections.is_empty()
                || !result.references.is_empty()
                || result.metadata.title.as_ref().is_some_and(|t| !t.trim().is_empty())
            {
                let pdf_path = PathBuf::from(&file_path);
                save_grobid_json_cache(&pdf_path, &result);
            } else {
                eprintln!("[grobid] skipping cache save: empty result for {}", file_path);
            }

            let _ = app_clone.emit(
                "grobid-parse-event",
                GrobidParseEvent {
                    status: "completed".to_string(),
                    message: format!(
                        "解析完成: {} 条参考文献, {} 章节",
                        result.references.len(),
                        result.sections.len()
                    ),
                    file_path: Some(file_path.clone()),
                    result: Some(result.clone()),
                    error: None,
                },
            );
            Ok(result)
        }
        Err(e) => {
            let _ = app_clone.emit(
                "grobid-parse-event",
                GrobidParseEvent {
                    status: "error".to_string(),
                    message: format!("解析失败: {e}"),
                    file_path: Some(file_path.clone()),
                    result: None,
                    error: Some(e.clone()),
                },
            );
            Err(e)
        }
    }
}

#[tauri::command]
pub(crate) async fn grobid_batch_parse(
    app: AppHandle,
    paths: Vec<String>,
    state: State<'_, GrobidEngineState>,
) -> Result<Vec<String>, String> {
    eprintln!("[grobid] batch parse: {} files", paths.len());

    if let Err(e) = grobid_ensure_ready(state.clone()).await {
        eprintln!("[grobid] batch: engine init failed: {e}");
        let _ = app.emit(
            "grobid-parse-event",
            GrobidParseEvent {
                status: "error".to_string(),
                message: format!("引擎初始化失败: {e}"),
                file_path: None,
                result: None,
                error: Some(e.clone()),
            },
        );
        return Err(e);
    }

    let mut parsed_paths = Vec::new();

    for file_path in &paths {
        // grobid_parse_document emits its own per-file progress/error events.
        match grobid_parse_document(
            app.clone(),
            file_path.clone(),
            Some(false),
            Some(false),
            state.clone(),
        )
        .await
        {
            Ok(_) => {
                parsed_paths.push(file_path.clone());
            }
            Err(e) => {
                eprintln!("[grobid] batch: failed to parse {}: {}", file_path, e);
            }
        }
    }

    eprintln!(
        "[grobid] batch parse done: {}/{} succeeded",
        parsed_paths.len(),
        paths.len()
    );
    Ok(parsed_paths)
}

#[tauri::command]
pub(crate) async fn grobid_save_ref_enrichment(
    file_path: String,
    ref_index: usize,
    crossref_journal: Option<String>,
    crossref_abstract: Option<String>,
    crossref_doi: Option<String>,
    crossref_url: Option<String>,
    crossref_authors: Option<Vec<String>>,
    crossref_date: Option<String>,
    ranking_journal: Option<String>,
    ranking_zone: Option<i32>,
    ranking_is_top: Option<bool>,
    ranking_is_oa: Option<bool>,
    state: State<'_, GrobidEngineState>,
) -> Result<(), String> {
    let pdf_path = PathBuf::from(&file_path);
    let cache_path = grobid_cache_path(&pdf_path);

    let mut doc =
        load_grobid_json_cache(&pdf_path).ok_or_else(|| "No cache file found".to_string())?;

    if ref_index < doc.references.len() {
        let r = &mut doc.references[ref_index];
        if let Some(v) = crossref_journal {
            r.crossref_journal = Some(v);
        }
        if let Some(v) = crossref_abstract {
            r.crossref_abstract = Some(v);
        }
        if let Some(v) = crossref_doi {
            r.crossref_doi = Some(v);
        }
        if let Some(v) = crossref_url {
            r.crossref_url = Some(v);
        }
        if let Some(v) = crossref_authors {
            r.crossref_authors = Some(v);
        }
        if let Some(v) = crossref_date {
            r.crossref_date = Some(v);
        }
        if let (Some(journal), Some(zone)) = (ranking_journal, ranking_zone) {
            r.ranking = Some(GrobidRefRankingCache {
                journal,
                zone,
                is_top: ranking_is_top.unwrap_or(false),
                is_oa: ranking_is_oa.unwrap_or(false),
            });
        }
    } else {
        return Err(format!(
            "ref_index {} out of range (refs: {})",
            ref_index,
            doc.references.len()
        ));
    }

    save_grobid_json_cache(&pdf_path, &doc);

    // Keep the in-memory cache in sync so the UI sees the enrichment without
    // waiting for a reload from disk.
    {
        let mut guard = lock_or_recover(&state.cached_result);
        if let Some((p, cached)) = guard.as_mut() {
            if p == &file_path {
                *cached = doc.clone();
            }
        }
    }

    eprintln!(
        "[grobid] saved enrichment for ref {} in {}",
        ref_index,
        cache_path.display()
    );
    Ok(())
}

#[tauri::command]
pub(crate) fn grobid_clear_cache(
    file_path: String,
    state: State<'_, GrobidEngineState>,
) -> Result<(), String> {
    let pdf_path = PathBuf::from(&file_path);
    let cache_path = grobid_cache_path(&pdf_path);
    if cache_path.exists() {
        std::fs::remove_file(&cache_path)
            .map_err(|e| format!("Failed to delete cache file: {e}"))?;
        eprintln!("[grobid] deleted JSON cache: {}", cache_path.display());
    }
    *lock_or_recover(&state.cached_result) = None;
    Ok(())
}
