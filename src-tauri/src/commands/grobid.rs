//! Academic paper parsing — output types, cache, and Tauri commands.
//!
//! Production parsing is handled by the native Rust engine in `grobid_rust`
//! (PDFium layout + header CRF + heuristics). The JVM-backed `grobid-rs` path
//! is kept only for the explicit `--grobid-oracle` / `--grobid-worker` CLI
//! tools used to build evaluation baselines.

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{mpsc, Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, State};

use crate::commands::grobid_rust;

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
    #[serde(default)]
    pub affiliations: Vec<String>,
    #[serde(default)]
    pub funding: Vec<GrobidFundingOutput>,
    #[serde(default)]
    pub acknowledgements: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub data_availability: Option<String>,
    #[serde(default)]
    pub author_contributions: Option<String>,
    #[serde(default)]
    pub conflicts: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct GrobidFundingOutput {
    pub funder: Option<String>,
    pub grant_number: Option<String>,
    pub statement: String,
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

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct GrobidStructureCoordinate {
    pub kind: String,
    pub index: usize,
    pub page: u16,
    /// PDF points: [left, top, right, bottom].
    pub bbox: [f32; 4],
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
    pub pmid: Option<String>,
    #[serde(default)]
    pub arxiv: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub editor: Option<String>,
    #[serde(default)]
    pub institution: Option<String>,
    #[serde(default)]
    pub patent_number: Option<String>,
    #[serde(default)]
    pub citation_count: u32,
    #[serde(default)]
    pub cited_by: Vec<String>,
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
    #[serde(default)]
    pub structure_coordinates: Vec<GrobidStructureCoordinate>,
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
    /// The Grobid JVM lives in a child process, not in the UI process. A JVM
    /// crash (native abort) then only kills the worker; the app stays alive and
    /// the next request respawns it.
    pub worker: Arc<Mutex<Option<GrobidWorker>>>,
}

impl GrobidEngineState {
    fn client(&self) -> EngineClient {
        EngineClient {
            worker: self.worker.clone(),
            status: self.status.clone(),
            error_msg: self.error_msg.clone(),
        }
    }
}

// ── Out-of-process Grobid worker ───────────────────────────────────────────

#[derive(Serialize, Deserialize)]
struct WorkerRequest {
    id: u64,
    mode: String,
    pdf: String,
}

#[derive(Serialize, Deserialize)]
struct WorkerResponse {
    id: u64,
    ok: bool,
    #[serde(default)]
    tei: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

pub(crate) struct GrobidWorker {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<String>,
    next_id: u64,
}

/// Prefix for failures that mean “the worker process itself is gone/wedged”,
/// as opposed to a normal parse error returned by a healthy worker.
const ENGINE_FATAL_PREFIX: &str = "__ENGINE_FATAL__:";

impl GrobidWorker {
    fn spawn() -> Result<Self, String> {
        let exe = std::env::current_exe()
            .map_err(|e| format!("cannot locate executable: {e}"))?;
        let mut cmd = Command::new(exe);
        cmd.arg("--grobid-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: never flash a console window for the worker.
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().map_err(|e| format!("spawn grobid worker: {e}"))?;
        let stdin = child.stdin.take().ok_or("worker stdin unavailable")?;
        let stdout = child.stdout.take().ok_or("worker stdout unavailable")?;

        let (tx, lines) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(line) => { if tx.send(line).is_err() { break; } }
                    Err(_) => break,
                }
            }
        });

        // The JVM/Grobid logs to stdout as well, so skip non-JSON lines until
        // the worker's handshake record arrives.
        let deadline = Instant::now() + Duration::from_secs(180);
        let ready_json: serde_json::Value = loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let _ = child.kill();
                let _ = child.wait();
                return Err("grobid worker handshake timed out (180s)".to_string());
            }
            let line = match lines.recv_timeout(remaining) {
                Ok(line) => line,
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("grobid worker handshake failed: {e}"));
                }
            };
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) {
                if value.get("ready").is_some() {
                    break value;
                }
            }
        };
        if ready_json.get("ready").and_then(|v| v.as_bool()) != Some(true) {
            let msg = ready_json
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown worker init error")
                .to_string();
            let _ = child.kill();
            let _ = child.wait();
            return Err(msg);
        }

        Ok(Self { child, stdin, lines, next_id: 0 })
    }

    fn request(&mut self, mode: &str, pdf: &Path) -> Result<String, String> {
        self.next_id += 1;
        let id = self.next_id;
        let req = WorkerRequest {
            id,
            mode: mode.to_string(),
            pdf: pdf.to_string_lossy().to_string(),
        };
        let line = serde_json::to_string(&req).map_err(|e| format!("serialize request: {e}"))?;
        writeln!(self.stdin, "{line}").map_err(|e| self.dead(format!("write request: {e}")))?;
        self.stdin.flush().map_err(|e| self.dead(format!("flush request: {e}")))?;

        let deadline = Instant::now() + Duration::from_secs(600);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(self.dead("Grobid parse timed out (600s)".to_string()));
            }
            match self.lines.recv_timeout(remaining) {
                Ok(line) => {
                    // Ignore JVM/Grobid log lines that share stdout.
                    let resp: WorkerResponse = match serde_json::from_str(&line) {
                        Ok(r) => r,
                        Err(_) => continue,
                    };
                    if resp.id != id {
                        continue;
                    }
                    return if resp.ok {
                        resp.tei.ok_or_else(|| "worker returned no TEI".to_string())
                    } else {
                        Err(resp.error.unwrap_or_else(|| "Grobid parse failed".to_string()))
                    };
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(self.dead("Grobid parse timed out (600s)".to_string()));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let status = self.child.try_wait().ok().flatten()
                        .map(|s| format!(" (worker exit: {s})"))
                        .unwrap_or_default();
                    return Err(format!("{ENGINE_FATAL_PREFIX}Grobid worker crashed or exited{status}"));
                }
            }
        }
    }

    fn dead(&mut self, message: String) -> String {
        let _ = self.child.kill();
        let _ = self.child.wait();
        format!("{ENGINE_FATAL_PREFIX}{message}")
    }
}

impl Drop for GrobidWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Handle used inside `spawn_blocking` closures.
#[derive(Clone)]
struct EngineClient {
    worker: Arc<Mutex<Option<GrobidWorker>>>,
    status: Arc<Mutex<String>>,
    error_msg: Arc<Mutex<Option<String>>>,
}

impl EngineClient {
    fn call(&self, mode: &str, path: &Path) -> Result<String, String> {
        let mut guard = lock_or_recover(&self.worker);
        if guard.is_none() {
            // The previous worker exited while idle (or never started).
            match GrobidWorker::spawn() {
                Ok(worker) => {
                    *guard = Some(worker);
                    *lock_or_recover(&self.status) = "ready".to_string();
                    *lock_or_recover(&self.error_msg) = None;
                }
                Err(e) => {
                    *lock_or_recover(&self.status) = "error".to_string();
                    *lock_or_recover(&self.error_msg) = Some(e.clone());
                    return Err(e);
                }
            }
        }

        let result = guard.as_mut().unwrap().request(mode, path);
        match result {
            Ok(tei) => Ok(tei),
            Err(e) if e.starts_with(ENGINE_FATAL_PREFIX) => {
                // Worker died mid-request (JVM abort, OOM-kill, timeout).
                // Respawn once and retry the same parse transparently.
                eprintln!("[grobid] worker failed ({e}); restarting engine");
                *guard = None;
                match GrobidWorker::spawn() {
                    Ok(mut fresh) => {
                        let retry = fresh.request(mode, path);
                        *guard = Some(fresh);
                        match retry {
                            Ok(tei) => {
                                *lock_or_recover(&self.status) = "ready".to_string();
                                *lock_or_recover(&self.error_msg) = None;
                                Ok(tei)
                            }
                            Err(retry_err) => {
                                *lock_or_recover(&self.status) = "error".to_string();
                                *lock_or_recover(&self.error_msg) = Some(retry_err.clone());
                                Err(retry_err.trim_start_matches(ENGINE_FATAL_PREFIX).to_string())
                            }
                        }
                    }
                    Err(spawn_err) => {
                        *lock_or_recover(&self.status) = "error".to_string();
                        *lock_or_recover(&self.error_msg) = Some(spawn_err.clone());
                        Err(spawn_err)
                    }
                }
            }
            Err(e) => {
                // A normal parse failure (bad PDF, model miss) — the engine is
                // still healthy, so keep the ready status.
                Err(e)
            }
        }
    }

    fn fulltext_tei(&self, path: &Path) -> Result<String, String> {
        self.call("fulltext", path)
    }

    fn fulltext_doc(&self, path: &Path) -> Result<grobid_rs::GrobidDocument, String> {
        let tei = self.fulltext_tei(path)?;
        match grobid_rs::parse_tei_str(&tei) {
            Ok(grobid_rs::ParsedTei::Full(doc)) => Ok(doc),
            Ok(_) => Err("Grobid returned a non-fulltext TEI document".to_string()),
            Err(e) => Err(format!("parse TEI failed: {e}")),
        }
    }

    fn header(&self, path: &Path) -> Result<grobid_rs::DocumentMetadata, String> {
        let tei = self.call("header", path)?;
        match grobid_rs::parse_tei_str(&tei) {
            Ok(grobid_rs::ParsedTei::Header(meta)) => Ok(meta),
            Ok(_) => Err("Grobid returned a non-header TEI document".to_string()),
            Err(e) => Err(format!("parse TEI failed: {e}")),
        }
    }

    fn references(&self, path: &Path) -> Result<Vec<grobid_rs::Reference>, String> {
        let tei = self.call("references", path)?;
        match grobid_rs::parse_tei_str(&tei) {
            Ok(grobid_rs::ParsedTei::References(refs)) => Ok(refs),
            Ok(_) => Err("Grobid returned a non-references TEI document".to_string()),
            Err(e) => Err(format!("parse TEI failed: {e}")),
        }
    }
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

/// Serializes read-modify-write cycles on a single GROBID JSON cache.
/// Concurrent enrichment saves would otherwise lose one another's updates.
static GROBID_CACHE_WRITE_LOCK: Mutex<()> = Mutex::new(());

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

/// Older native caches can contain titles polluted by the author prefix or
/// replaced by volume/year because of the previous ". " split. The raw entry
/// is still present, so re-run field extraction and persist the repaired
/// values without forcing a full PDF parse.
fn repair_reference_fields(doc: &mut GrobidDocumentOutput) -> bool {
    let mut changed = false;
    for (index, reference) in doc.references.iter_mut().enumerate() {
        let Some(raw) = reference.raw.as_deref().filter(|raw| !raw.trim().is_empty()) else {
            continue;
        };
        let parsed = grobid_rust::reparse_reference(raw, index);
        if let Some(title) = parsed.title {
            if reference.title.as_deref() != Some(title.as_str()) {
                reference.title = Some(title);
                changed = true;
            }
        }
        if !parsed.authors.is_empty() && reference.authors != parsed.authors {
            reference.authors = parsed.authors;
            changed = true;
        }
        if let Some(venue) = parsed.venue {
            if reference.venue.as_deref() != Some(venue.as_str()) {
                reference.venue = Some(venue);
                changed = true;
            }
        }
    }
    changed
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
        let mut doc = wrapper.doc;
        if repair_reference_fields(&mut doc) {
            save_grobid_json_cache(pdf_path, &doc);
        }
        return Some(doc);
    }

    // v1 legacy format: the raw document, accepted without fingerprint checks.
    match serde_json::from_str::<GrobidDocumentOutput>(&content) {
        Ok(mut doc) => {
            eprintln!(
                "[grobid] JSON cache HIT (v1): {} ({} sections, {} refs)",
                cache_path.display(),
                doc.sections.len(),
                doc.references.len()
            );
            if repair_reference_fields(&mut doc) {
                save_grobid_json_cache(pdf_path, &doc);
            }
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
        affiliations: Vec::new(),
        funding: Vec::new(),
        acknowledgements: None,
        license: None,
        data_availability: None,
        author_contributions: None,
        conflicts: None,
    }
}

fn oracle_strip_tags(input: &str) -> String {
    let tag_re = regex::Regex::new(r"(?s)<[^>]+>").unwrap();
    let space_re = regex::Regex::new(r"\s+").unwrap();
    let text = tag_re.replace_all(input, " ");
    let text = text
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#160;", " ")
        .replace("&nbsp;", " ");
    space_re.replace_all(&text, " ").trim().to_string()
}

fn oracle_capture_all(input: &str, pattern: &str) -> Vec<(String, String)> {
    let re = regex::Regex::new(pattern).unwrap();
    re.captures_iter(input)
        .filter_map(|c| {
            Some((
                c.get(1)?.as_str().to_string(),
                c.get(2).map(|m| m.as_str().to_string()).unwrap_or_default(),
            ))
        })
        .collect()
}

fn oracle_parse_tei(
    tei: &str,
) -> (
    GrobidMetadataOutput,
    Vec<GrobidSectionOutput>,
    Vec<GrobidFigureOutput>,
    Vec<GrobidTableOutput>,
    Vec<GrobidEquationOutput>,
) {
    let header_end = tei.find("<text").unwrap_or(tei.len());
    let header = &tei[..header_end];

    let title = regex::Regex::new(r#"(?s)<title[^>]*level="a"[^>]*type="main"[^>]*>(.*?)</title>"#)
        .ok()
        .and_then(|re| re.captures(header))
        .map(|c| oracle_strip_tags(&c[1]))
        .filter(|s| !s.is_empty());

    let mut authors = Vec::new();
    let author_re = regex::Regex::new(r"(?s)<author[^>]*>(.*?)</author>").unwrap();
    let forename_re = regex::Regex::new(r"(?s)<forename[^>]*>(.*?)</forename>").unwrap();
    let surname_re = regex::Regex::new(r"(?s)<surname[^>]*>(.*?)</surname>").unwrap();
    let email_re = regex::Regex::new(r"(?s)<email[^>]*>(.*?)</email>").unwrap();
    let org_re = regex::Regex::new(r#"(?s)<orgName[^>]*type="institution"[^>]*>(.*?)</orgName>"#).unwrap();
    for c in author_re.captures_iter(header) {
        let block = &c[1];
        let surname = surname_re
            .captures(block)
            .map(|m| oracle_strip_tags(&m[1]))
            .filter(|s| !s.is_empty());
        let Some(last_name) = surname else { continue };
        let forenames: Vec<String> = forename_re
            .captures_iter(block)
            .map(|m| oracle_strip_tags(&m[1]))
            .filter(|s| !s.is_empty())
            .collect();
        let first_name = forenames.first().cloned();
        let middle_name = if forenames.len() > 1 {
            Some(forenames[1..].join(" "))
        } else {
            None
        };
        let full_name = match &first_name {
            Some(f) => format!("{f} {last_name}"),
            None => last_name.clone(),
        };
        authors.push(GrobidAuthorOutput {
            first_name,
            middle_name,
            last_name: Some(last_name),
            full_name: Some(full_name),
            email: email_re
                .captures(block)
                .map(|m| oracle_strip_tags(&m[1]))
                .filter(|s| !s.is_empty()),
            affiliation: org_re
                .captures(block)
                .map(|m| oracle_strip_tags(&m[1]))
                .filter(|s| !s.is_empty()),
            identifier: None,
        });
    }

    let abstract_text = regex::Regex::new(r"(?s)<abstract[^>]*>(.*?)</abstract>")
        .ok()
        .and_then(|re| re.captures(header))
        .map(|c| oracle_strip_tags(&c[1]))
        .filter(|s| !s.is_empty());

    let date = regex::Regex::new(r#"(?s)<date[^>]*type="published"[^>]*when="([^"]+)"[^>]*>(.*?)</date>"#)
        .ok()
        .and_then(|re| re.captures(header))
        .map(|c| {
            let raw = oracle_strip_tags(&c[2]);
            let year = c[1].get(0..4).map(|s| s.to_string());
            GrobidDateOutput {
                year,
                month: None,
                day: None,
                raw: if raw.is_empty() { Some(c[1].to_string()) } else { Some(raw) },
            }
        });

    let doi = regex::Regex::new(r#"(?i)(?s)<idno[^>]*type="doi"[^>]*>(.*?)</idno>"#)
        .ok()
        .and_then(|re| re.captures(header))
        .map(|c| oracle_strip_tags(&c[1]))
        .filter(|s| !s.is_empty());

    let keywords: Vec<String> = regex::Regex::new(r"(?s)<term[^>]*>(.*?)</term>")
        .ok()
        .map(|re| {
            re.captures_iter(header)
                .map(|c| oracle_strip_tags(&c[1]))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let venue = regex::Regex::new(r"(?s)<monogr[^>]*>.*?<title[^>]*>(.*?)</title>")
        .ok()
        .and_then(|re| re.captures(header))
        .map(|c| oracle_strip_tags(&c[1]))
        .filter(|s| !s.is_empty())
        .map(|name| GrobidVenueOutput {
            name: Some(name),
            volume: None,
            issue: None,
            pages: None,
            publisher: None,
        });

    let metadata = GrobidMetadataOutput {
        title,
        authors,
        abstract_text,
        date,
        doi,
        venue,
        keywords,
        affiliations: Vec::new(),
        funding: Vec::new(),
        acknowledgements: None,
        license: None,
        data_availability: None,
        author_contributions: None,
        conflicts: None,
    };

    let body_start = tei.find("<body").unwrap_or(0);
    let body_end = tei[body_start..]
        .find("</body>")
        .map(|i| body_start + i)
        .unwrap_or(tei.len());
    let body = &tei[body_start..body_end];

    let mut sections = Vec::new();
    let div_re = regex::Regex::new(
        r#"(?s)<div[^>]*>\s*<head([^>]*)>(.*?)</head>(.*?)</div>"#,
    )
    .unwrap();
    let head_n_re = regex::Regex::new(r#"n="([^"]+)""#).unwrap();
    for c in div_re.captures_iter(body) {
        let attrs = &c[1];
        let title = oracle_strip_tags(&c[2]);
        let content = oracle_strip_tags(&c[3]);
        if title.is_empty() && content.is_empty() {
            continue;
        }
        let level = head_n_re
            .captures(attrs)
            .map(|m| m[1].matches('.').count() as u8 + 1)
            .unwrap_or(1);
        sections.push(GrobidSectionOutput {
            title: if title.is_empty() { None } else { Some(title) },
            level,
            content,
        });
    }

    let mut figures = Vec::new();
    let mut tables = Vec::new();
    let figure_re = regex::Regex::new(r#"(?s)<figure([^>]*)>(.*?)</figure>"#).unwrap();
    for c in figure_re.captures_iter(body) {
        let attrs = &c[1];
        let block = &c[2];
        let head_caption = regex::Regex::new(r"(?s)<head[^>]*>(.*?)</head>")
            .ok()
            .and_then(|re| re.captures(block))
            .map(|m| oracle_strip_tags(&m[1]))
            .filter(|s| !s.is_empty());
        let fig_desc = regex::Regex::new(r"(?s)<figDesc[^>]*>(.*?)</figDesc>")
            .ok()
            .and_then(|re| re.captures(block))
            .map(|m| oracle_strip_tags(&m[1]))
            .filter(|s| !s.is_empty());
        let caption = fig_desc.or(head_caption);
        if attrs.contains(r#"type="table""#) {
            tables.push(GrobidTableOutput {
                id: None,
                caption,
                content: Some(oracle_strip_tags(block)),
            });
        } else {
            figures.push(GrobidFigureOutput {
                id: None,
                caption,
                description: None,
            });
        }
    }

    let equations: Vec<GrobidEquationOutput> = regex::Regex::new(r"(?s)<formula[^>]*>(.*?)</formula>")
        .ok()
        .map(|re| {
            re.captures_iter(body)
                .map(|c| GrobidEquationOutput {
                    id: None,
                    content: oracle_strip_tags(&c[1]),
                    description: None,
                })
                .filter(|e| !e.content.is_empty())
                .collect()
        })
        .unwrap_or_default();

    (metadata, sections, figures, tables, equations)
}

fn oracle_parse_references(tei: &str) -> Vec<GrobidRefOutput> {
    let list_start = tei.find("<listBibl").unwrap_or(0);
    let list_end = tei[list_start..]
        .find("</listBibl>")
        .map(|i| list_start + i)
        .unwrap_or(tei.len());
    let list = &tei[list_start..list_end];

    let bibl_re = regex::Regex::new(r"(?s)<biblStruct[^>]*>(.*?)</biblStruct>").unwrap();
    let title_re =
        regex::Regex::new(r#"(?s)<title[^>]*type="main"[^>]*>(.*?)</title>"#).unwrap();
    let any_title_re = regex::Regex::new(r"(?s)<title[^>]*>(.*?)</title>").unwrap();
    let note_re =
        regex::Regex::new(r#"(?s)<note[^>]*type="report_type"[^>]*>(.*?)</note>"#).unwrap();
    let author_re = regex::Regex::new(r"(?s)<author[^>]*>(.*?)</author>").unwrap();
    let forename_re = regex::Regex::new(r"(?s)<forename[^>]*>(.*?)</forename>").unwrap();
    let surname_re = regex::Regex::new(r"(?s)<surname[^>]*>(.*?)</surname>").unwrap();
    let year_re = regex::Regex::new(r#"(?s)<date[^>]*when="(\d{4})"#).unwrap();
    let doi_re = regex::Regex::new(r#"(?i)(?s)<idno[^>]*type="doi"[^>]*>(.*?)</idno>"#).unwrap();
    let venue_re = regex::Regex::new(r"(?s)<monogr[^>]*>.*?<title[^>]*>(.*?)</title>").unwrap();
    let publisher_re = regex::Regex::new(r"(?s)<publisher[^>]*>(.*?)</publisher>").unwrap();
    let volume_re =
        regex::Regex::new(r#"(?s)<biblScope[^>]*unit="volume"[^>]*>(.*?)</biblScope>"#).unwrap();
    let pages_re =
        regex::Regex::new(r#"(?s)<biblScope[^>]*unit="page"[^>]*>(.*?)</biblScope>"#).unwrap();

    let mut out = Vec::new();
    for (idx, c) in bibl_re.captures_iter(list).enumerate() {
        let block = &c[1];
        let mut title = title_re
            .captures(block)
            .map(|m| oracle_strip_tags(&m[1]))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                any_title_re
                    .captures(block)
                    .map(|m| oracle_strip_tags(&m[1]))
                    .filter(|s| !s.is_empty())
            });
        if title.is_none() {
            title = note_re
                .captures(block)
                .map(|m| oracle_strip_tags(&m[1]))
                .filter(|s| !s.is_empty())
                .map(|s| {
                    s.split(". arXiv")
                        .next()
                        .unwrap_or(&s)
                        .split(". In ")
                        .next()
                        .unwrap_or(&s)
                        .trim()
                        .to_string()
                });
        }

        let mut authors = Vec::new();
        for a in author_re.captures_iter(block) {
            let ab = &a[1];
            let surname = surname_re
                .captures(ab)
                .map(|m| oracle_strip_tags(&m[1]))
                .filter(|s| !s.is_empty());
            let Some(surname) = surname else { continue };
            let forenames: Vec<String> = forename_re
                .captures_iter(ab)
                .map(|m| oracle_strip_tags(&m[1]))
                .filter(|s| !s.is_empty())
                .collect();
            authors.push(match forenames.first() {
                Some(first) => format!("{first} {surname}"),
                None => surname,
            });
        }

        let year = year_re
            .captures(block)
            .map(|m| m[1].to_string());
        let doi = doi_re
            .captures(block)
            .map(|m| oracle_strip_tags(&m[1]))
            .filter(|s| !s.is_empty());
        let venue = venue_re
            .captures(block)
            .map(|m| oracle_strip_tags(&m[1]))
            .filter(|s| !s.is_empty())
            .filter(|s| title.as_deref() != Some(s.as_str()));
        let publisher = publisher_re
            .captures(block)
            .map(|m| oracle_strip_tags(&m[1]))
            .filter(|s| !s.is_empty());
        let volume = volume_re
            .captures(block)
            .map(|m| oracle_strip_tags(&m[1]))
            .filter(|s| !s.is_empty());
        let pages = pages_re
            .captures(block)
            .map(|m| oracle_strip_tags(&m[1]))
            .filter(|s| !s.is_empty());

        out.push(GrobidRefOutput {
            id: Some(format!("ref_{}", idx + 1)),
            title,
            authors,
            year: year.clone(),
            month: None,
            day: None,
            date_raw: year,
            venue,
            volume,
            issue: None,
            pages,
            publisher,
            doi,
            raw: Some(oracle_strip_tags(block)),
            pmid: None,
            arxiv: None,
            url: None,
            editor: None,
            institution: None,
            patent_number: None,
            citation_count: 0,
            cited_by: Vec::new(),
            crossref_journal: None,
            crossref_abstract: None,
            crossref_doi: None,
            crossref_url: None,
            crossref_authors: None,
            crossref_date: None,
            ranking: None,
        });
    }
    out
}

fn map_references(refs: &[grobid_rs::Reference]) -> Vec<GrobidRefOutput> {    refs.iter()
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
            pmid: None,
            arxiv: None,
            url: None,
            editor: None,
            institution: None,
            patent_number: None,
            citation_count: 0,
            cited_by: Vec::new(),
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
fn parse_full_document(client: &EngineClient, path: &Path) -> Result<GrobidDocumentOutput, String> {
    let t0 = std::time::Instant::now();
    let doc = client.fulltext_doc(path)?;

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
        structure_coordinates: Vec::new(),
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
        if let Ok(meta) = client.header(path) {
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
fn extract_structure(client: &EngineClient, path: &Path) -> StructureBundle {
    eprintln!("[grobid] structure fallback: fulltext TEI for {}", path.display());
    let tei = match client.fulltext_tei(path) {
        Ok(tei) => tei,
        Err(e) => {
            eprintln!("[grobid] structure extraction failed: {e}");
            return (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        }
    };

    // Prefer the structured TEI parser; fall back to the manual regex parser
    // only when it cannot recover sections.
    if let Ok(grobid_rs::ParsedTei::Full(doc)) = grobid_rs::parse_tei_str(&tei) {
        if let Some(ft) = &doc.full_text {
            eprintln!(
                "[grobid] structure OK: {} sections, {} figures, {} tables",
                ft.sections.len(),
                ft.figures.len(),
                ft.tables.len(),
            );
            return structure_from_fulltext(ft);
        }
    }

    let (sections, figures, tables) = parse_tei_xml_manual(&tei);
    if sections.is_empty() && figures.is_empty() && tables.is_empty() {
        eprintln!("[grobid] manual TEI parse found nothing useful");
    }
    (sections, figures, tables, Vec::new())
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

/// Search for a directory containing `runtime` up to `max_depth` levels.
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

fn resolve_grobid_assets_base() -> PathBuf {
    let dev_path = PathBuf::from(env!("GROBID_RS_ASSETS_PATH"));
    if dev_path.join("runtime").exists() {
        return dev_path;
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_default();
    ["grobid-assets", "grobid_assets", "grobid-0.9.1"]
        .iter()
        .map(|name| exe_dir.join(name))
        .find(|p| p.join("runtime").exists())
        .or_else(|| {
            ["grobid-assets", "grobid_assets", "grobid-0.9.1"]
                .iter()
                .find_map(|name| find_runtime_parent(&exe_dir.join(name), 3))
        })
        .unwrap_or(dev_path)
}

/// Stage the grobid-home models and the onejar where grobid-rs expects them.
fn prepare_grobid_assets(base_path: &Path) -> Result<(), String> {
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
    Ok(())
}

fn init_grobid_process(base_path: &Path) -> Result<(), String> {
    prepare_grobid_assets(base_path)?;
    let config = grobid_rs::GrobidConfig::builder()
        .base_path(base_path)
        .build();
    grobid_rs::init(&config).map_err(|e| format!("Grobid init failed: {e}"))
}

/// Entry point for the isolated engine process (`xdoc --grobid-worker`).
///
/// Everything Grobid/JNI runs here. If the JVM aborts, only this process dies;
/// the UI keeps running and respawns a worker on demand.
pub fn grobid_worker_main() -> i32 {
    let base_path = resolve_grobid_assets_base();
    if let Err(e) = init_grobid_process(&base_path) {
        println!("{}", serde_json::json!({ "ready": false, "error": e }));
        let _ = std::io::stdout().flush();
        return 1;
    }
    println!("{}", serde_json::json!({ "ready": true }));
    let _ = std::io::stdout().flush();

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let req: WorkerRequest = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                println!(
                    "{}",
                    serde_json::json!({ "id": 0u64, "ok": false, "error": format!("bad request: {e}") })
                );
                let _ = std::io::stdout().flush();
                continue;
            }
        };
        let path = PathBuf::from(&req.pdf);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            match req.mode.as_str() {
                "fulltext" => grobid_rs::fulltext_to_tei(&path),
                "header" => grobid_rs::process_header(&path),
                "references" => grobid_rs::process_references(&path),
                other => Err(grobid_rs::GrobidError::Configuration(format!(
                    "unknown mode: {other}"
                ))),
            }
        }));
        let resp = match result {
            Ok(Ok(tei)) => serde_json::json!({ "id": req.id, "ok": true, "tei": tei }),
            Ok(Err(e)) => serde_json::json!({ "id": req.id, "ok": false, "error": e.to_string() }),
            Err(_) => serde_json::json!({ "id": req.id, "ok": false, "error": "Grobid worker panicked" }),
        };
        println!("{resp}");
        let _ = std::io::stdout().flush();
    }
    0
}

/// Oracle-only entry point: parse PDFs with the JVM in this process and emit
/// the same JSON shape as the native engine. Production never calls this.
pub fn grobid_oracle_documents_json(paths: &[String]) -> Result<String, String> {
    let base_path = resolve_grobid_assets_base();
    init_grobid_process(&base_path)?;

    let mut docs = Vec::with_capacity(paths.len());
    for path in paths {
        let pdf = PathBuf::from(path);
        let started = std::time::Instant::now();
        let (metadata, sections, figures, tables, equations, references) =
            match grobid_rs::fulltext_to_tei(&pdf) {
                Ok(tei) => {
                    let (metadata, sections, figures, tables, equations) =
                        oracle_parse_tei(&tei);
                    let references = oracle_parse_references(&tei);
                    (metadata, sections, figures, tables, equations, references)
                }
                Err(_) => {
                    let metadata = grobid_rs::process_header(&pdf)
                        .ok()
                        .and_then(|tei| match grobid_rs::parse_tei_str(&tei) {
                            Ok(grobid_rs::ParsedTei::Header(m)) => Some(map_metadata(&m)),
                            _ => None,
                        })
                        .unwrap_or(GrobidMetadataOutput {
                            title: None,
                            authors: Vec::new(),
                            abstract_text: None,
                            date: None,
                            doi: None,
                            venue: None,
                            keywords: Vec::new(),
                            affiliations: Vec::new(),
                            funding: Vec::new(),
                            acknowledgements: None,
                            license: None,
                            data_availability: None,
                            author_contributions: None,
                            conflicts: None,
                        });
                    let references = grobid_rs::process_references(&pdf)
                        .ok()
                        .and_then(|tei| match grobid_rs::parse_tei_str(&tei) {
                            Ok(grobid_rs::ParsedTei::References(r)) => {
                                Some(map_references(&r))
                            }
                            _ => None,
                        })
                        .unwrap_or_default();
                    (
                        metadata,
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        references,
                    )
                }
            };
        let doc = GrobidDocumentOutput {
            metadata,
            sections,
            figures,
            tables,
            equations,
            structure_coordinates: Vec::new(),
            references,
            references_parsed: true,
        };
        eprintln!(
            "[grobid-oracle] parsed {} in {}ms",
            path,
            started.elapsed().as_millis()
        );
        docs.push(serde_json::json!({
            "path": path,
            "doc": doc,
        }));
    }
    serde_json::to_string(&docs).map_err(|e| format!("serialize oracle output: {e}"))
}

#[tauri::command]
pub(crate) async fn grobid_ensure_ready(
    state: State<'_, GrobidEngineState>,
) -> Result<String, String> {
    // The parser is now native Rust: there is no JVM worker to boot, no
    // multi-gigabyte model to load and no Grobid HTTP handshake. Keep the
    // command for front-end compatibility and report ready immediately.
    *lock_or_recover(&state.status) = "ready".to_string();
    *lock_or_recover(&state.error_msg) = None;
    state.init_done.notify_all();
    Ok("ready".to_string())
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
        let cached = lock_or_recover(&state.cached_result)
            .clone()
            .or_else(|| {
                // After a restart the in-memory cache is empty; the sidecar
                // still has metadata/references we can reuse.
                load_grobid_json_cache(Path::new(&file_path))
                    .map(|doc| (file_path.clone(), doc))
            });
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
                                "[grobid-rust] structure_only re-parse for {}",
                                path.display()
                            );
                            let (sections, figures, tables, equations, structure_coordinates) =
                                grobid_rust::parse_structure(&path)?;

                            Ok(GrobidDocumentOutput {
                                metadata: cached_meta,
                                sections,
                                figures,
                                tables,
                                equations,
                                structure_coordinates,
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
    let cached_meta = cached_meta_opt.take();
    let cached_refs = cached_refs_opt.take();
    let cached_sections = cached_sections_opt.take();
    let cached_figures = cached_figures_opt.take();
    let cached_tables = cached_tables_opt.take();

    let parse_result = tauri::async_runtime::spawn_blocking(move || -> Result<GrobidDocumentOutput, String> {
        // Native Rust engine: one PDFium pass, no JVM, no HTTP worker.
        let mut doc = grobid_rust::parse_document(&path)?;

        // Partial-cache semantics are unchanged: cached metadata wins (it may
        // carry enrichment), and cached sections/references are reused when
        // the caller only asked for the missing half.
        if let Some(meta) = cached_meta {
            doc.metadata = meta;
        }
        if let Some(sections) = cached_sections {
            doc.sections = sections;
            doc.figures = cached_figures.unwrap_or_default();
            doc.tables = cached_tables.unwrap_or_default();
            doc.equations = Vec::new();
        }
        if !need_references {
            doc.references = cached_refs.unwrap_or_default();
            doc.references_parsed = true;
        }
        Ok(doc)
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

    // Serialize the whole read-modify-write; parallel saves for different
    // references of the same paper must not clobber each other.
    let _write_guard = lock_or_recover(&GROBID_CACHE_WRITE_LOCK);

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
pub(crate) async fn grobid_cache_status(paths: Vec<String>) -> Result<Vec<bool>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        paths
            .iter()
            .map(|p| {
                let pdf = PathBuf::from(p);
                let cache = grobid_cache_path(&pdf);
                // Cheap freshness check for the list icons: existence plus
                // cache mtime >= PDF mtime. Full fingerprint validation still
                // happens when the cache is actually loaded.
                match (std::fs::metadata(&pdf), std::fs::metadata(&cache)) {
                    (Ok(pdf_meta), Ok(cache_meta)) => cache_meta
                        .modified()
                        .ok()
                        .zip(pdf_meta.modified().ok())
                        .map(|(c, p)| c >= p)
                        .unwrap_or(true),
                    _ => false,
                }
            })
            .collect::<Vec<bool>>()
    })
    .await
    .map_err(|e| format!("spawn_blocking failed: {e}"))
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
