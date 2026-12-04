//! Shared page/line model for the Rust document engine.
//!
//! PDFium is opened once for the whole document; lines keep their page and
//! block coordinates so header, body and reference heuristics can share one
//! extraction pass.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use pdfium_render::prelude::*;
use regex::Regex;

use crate::commands::title_crf::extract;

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct DocLine {
    pub page: u16,
    pub block: usize,
    pub line: usize,
    pub text: String,
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub block_first: bool,
    pub block_last: bool,
}

impl DocLine {
    pub fn lower(&self) -> String {
        self.text.to_ascii_lowercase()
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// Extract and clean all lines. Repeated running headers/footers and page
/// numbers are removed using cross-page frequency, not hard-coded strings.
pub(crate) fn load_lines(pdf: &Path) -> Result<Vec<DocLine>, String> {
    let _guard = crate::commands::lock_pdfium();
    let bindings = crate::commands::bind_pdfium_with_candidates()?;
    let pdfium = Pdfium::new(bindings);
    let pages = extract::extract_document(&pdfium, pdf, None)?;
    let mut lines = Vec::new();
    for page in &pages {
        for (bi, block) in page.blocks.iter().enumerate() {
            for (li, line) in block.lines.iter().enumerate() {
                let text = line_text(line);
                if text.trim().is_empty() {
                    continue;
                }
                lines.push(DocLine {
                    page: page.page_index,
                    block: bi,
                    line: li,
                    text,
                    font_size: line.font_size,
                    bold: line.tokens.iter().any(|t| t.bold),
                    italic: line.tokens.iter().all(|t| t.italic),
                    left: line.left,
                    top: line.top,
                    right: line.right,
                    bottom: line.bottom,
                    block_first: li == 0,
                    block_last: li + 1 == block.lines.len(),
                });
            }
        }
    }

    augment_raw_headings(&mut lines, &pages);
    augment_raw_references(&mut lines, &pages);
    remove_furniture(&mut lines, pages.len());
    Ok(lines)
}

fn heading_key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect::<String>()
        .trim_start_matches(|c: char| c.is_ascii_digit())
        .to_string()
}

fn raw_heading_title(text: &str) -> Option<String> {
    let t = text.trim();
    if t.len() < 3 || t.len() > 110 {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("figure")
        || lower.starts_with("fig.")
        || lower.starts_with("table")
        || lower.starts_with("scheme")
        || lower.starts_with("abstract")
        || lower.starts_with("keywords")
        || lower.starts_with("key words")
        || lower.starts_with("references")
        || lower.starts_with("bibliography")
        || lower.starts_with("appendix")
        || lower.starts_with("supplementary")
        || lower.starts_with("author information")
        || lower.starts_with("associated content")
        || lower.starts_with("doi")
        || lower.starts_with("http")
        || lower.starts_with("received")
        || lower.starts_with("accepted")
        || lower.starts_with("published")
        || lower.starts_with('©')
    {
        return None;
    }

    static NUMBERED: OnceLock<Regex> = OnceLock::new();
    let numbered = NUMBERED.get_or_init(|| {
        Regex::new(r"^(\d{1,2}(?:\.\d{1,2}){0,3})[.)]?\s+(.+)$").expect("raw heading")
    });
    if let Some(c) = numbered.captures(t) {
        let title = c.get(2).map(|m| m.as_str()).unwrap_or("").trim();
        let first = title.chars().next()?;
        let first_word = title.split_whitespace().next().unwrap_or("");
        let sentence_start = matches!(
            first_word,
            "In" | "The" | "This" | "These" | "It" | "As" | "However" | "Moreover"
                | "Therefore" | "Here" | "We" | "Our"
        );
        let single_letter = title
            .split_whitespace()
            .any(|w| w.chars().all(|c| c.is_alphabetic()) && w.chars().count() == 1);
        if first.is_uppercase()
            && !title.ends_with('.')
            && title.split_whitespace().count() <= 14
            && !sentence_start
            && !single_letter
        {
            return Some(t.to_string());
        }
    }

    let normalized = lower
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ':' || c.is_whitespace())
        .trim_matches(|c: char| c == ':' || c == '.' || c.is_whitespace());
    let known = matches!(
        normalized,
        "introduction"
            | "related work"
            | "background"
            | "experimental"
            | "experimental section"
            | "materials and methods"
            | "methods"
            | "method"
            | "results"
            | "results and discussion"
            | "discussion"
            | "conclusion"
            | "conclusions"
            | "conclusions and outlook"
            | "materials"
            | "characterization"
            | "electrochemical measurements"
    );
    if known {
        return Some(t.to_string());
    }
    None
}

/// PDFium's character API occasionally drops heading glyphs that are present
/// in the raw page text layer. Add those headings as synthetic lines so the
/// section pass can still see them; content stays anchored to the real lines.
fn augment_raw_headings(lines: &mut Vec<DocLine>, pages: &[extract::PageBlocks]) {
    for page in pages {
        let page_top = lines
            .iter()
            .filter(|l| l.page == page.page_index)
            .map(|l| l.top)
            .fold(f32::MIN, f32::max);
        let page_bottom = lines
            .iter()
            .filter(|l| l.page == page.page_index)
            .map(|l| l.top)
            .fold(f32::MAX, f32::min);
        if !page_top.is_finite() || !page_bottom.is_finite() || page_top <= page_bottom {
            continue;
        }
        let raw: Vec<&str> = page
            .raw_text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if raw.is_empty() {
            continue;
        }
        let mut seen: HashSet<String> = lines
            .iter()
            .filter(|l| l.page == page.page_index)
            .map(|l| heading_key(&l.text))
            .collect();
        for (ri, text) in raw.iter().enumerate() {
            let raw_lower = text
                .trim()
                .trim_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ':' || c.is_whitespace())
                .to_ascii_lowercase();
            let is_bibliography = matches!(
                raw_lower.as_str(),
                "references" | "reference" | "bibliography" | "works cited" | "literature cited"
            );
            let title = if is_bibliography {
                text.trim().to_string()
            } else {
                let Some(title) = raw_heading_title(text) else { continue };
                title
            };
            let key = heading_key(&title);
            if key.len() < 3 {
                continue;
            }
            let existing = lines.iter().position(|l| {
                l.page == page.page_index && {
                    let k = heading_key(&l.text);
                    k.len() >= 3 && (key.starts_with(&k) || k.starts_with(&key))
                }
            });
            if let Some(pos) = existing {
                if key.len() > heading_key(&lines[pos].text).len() {
                    lines[pos].text = title;
                }
                seen.insert(key);
                continue;
            }
            if !seen.insert(key) {
                continue;
            }
            let ratio = ri as f32 / raw.len() as f32;
            let top = page_top - ratio * (page_top - page_bottom + 20.0);
            let insert_at = lines
                .iter()
                .position(|l| l.page == page.page_index && l.top < top)
                .unwrap_or_else(|| {
                    lines
                        .iter()
                        .rposition(|l| l.page == page.page_index)
                        .map(|i| i + 1)
                        .unwrap_or(lines.len())
                });
            lines.insert(
                insert_at,
                DocLine {
                    page: page.page_index,
                    block: 10_000 + ri,
                    line: 0,
                    text: title,
                    font_size: 12.0,
                    bold: true,
                    italic: false,
                    left: 0.0,
                    top,
                    right: 600.0,
                    bottom: top - 10.0,
                    block_first: true,
                    block_last: true,
                },
            );
        }
    }
}

/// Recover numbered bibliography entries that PDFium emitted as bare marker
/// lines (`[1]`) while the actual entry text remained in the raw text layer.
/// Split the raw layer on the next marker so a compressed line containing
/// several entries never becomes one merged reference.
fn augment_raw_references(lines: &mut Vec<DocLine>, pages: &[extract::PageBlocks]) {
    static MARKER: OnceLock<Regex> = OnceLock::new();
    let re = MARKER.get_or_init(|| Regex::new(r"\[\s*(\d{1,3})\s*\]").expect("raw ref marker"));
    for page in pages {
        let raw = &page.raw_text;
        let lower = raw.to_ascii_lowercase();
        let heading = ["references", "bibliography", "works cited", "literature cited"]
            .iter()
            .filter_map(|h| lower.find(h))
            .min();
        let Some(heading) = heading else { continue };
        let tail = &raw[heading..];
        let matches: Vec<_> = re.find_iter(tail).collect();
        let mut entries: HashMap<String, String> = HashMap::new();
        for (i, m) in matches.iter().enumerate() {
            let Some(c) = re.captures(m.as_str()) else { continue };
            let Some(n) = c.get(1) else { continue };
            let end = matches.get(i + 1).map(|next| next.start()).unwrap_or(tail.len());
            let segment = tail[m.start()..end].trim();
            if segment.len() < 20 {
                continue;
            }
            let text = segment.split_whitespace().collect::<Vec<_>>().join(" ");
            entries.entry(format!("[{}]", n.as_str())).or_insert(text);
        }
        if entries.is_empty() {
            continue;
        }
        for line in lines.iter_mut().filter(|l| l.page == page.page_index) {
            let key = line.text.trim();
            if key.len() < 3 {
                continue;
            }
            let is_marker = re
                .captures(key)
                .and_then(|c| c.get(0))
                .is_some_and(|m| m.as_str() == key);
            if !is_marker {
                continue;
            }
            if let Some(full) = entries.get(key) {
                line.text = full.clone();
            }
        }
    }
}

fn line_text(line: &extract::Line) -> String {    let mut out = String::new();
    let mut prev_cjk = false;
    for tok in &line.tokens {
        let cjk = tok.text.chars().next().map(extract::is_cjk).unwrap_or(false);
        if !out.is_empty() && tok.space_before && !(prev_cjk && cjk) {
            out.push(' ');
        }
        out.push_str(&tok.text);
        prev_cjk = cjk;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn furniture_key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn remove_furniture(lines: &mut Vec<DocLine>, page_count: usize) {
    if lines.is_empty() {
        return;
    }
    // Count each key once per page, and only consider the top/bottom six
    // lines where running heads and folios live.
    let mut page_keys: HashMap<(u16, String), ()> = HashMap::new();
    for line in lines.iter() {
        let idx_in_page = lines
            .iter()
            .filter(|l| l.page == line.page)
            .position(|l| std::ptr::eq(l, line))
            .unwrap_or(0);
        let page_len = lines.iter().filter(|l| l.page == line.page).count();
        if idx_in_page < 6 || idx_in_page + 6 >= page_len {
            page_keys.insert((line.page, furniture_key(&line.text)), ());
        }
    }
    let mut counts: HashMap<String, u16> = HashMap::new();
    for ((_, key), _) in page_keys {
        if key.len() >= 4 {
            *counts.entry(key).or_default() += 1;
        }
    }
    let threshold = if page_count >= 6 { 3 } else { 2 };

    lines.retain(|line| {
        let trimmed = line.text.trim();
        if trimmed.is_empty() {
            return false;
        }
        if is_page_number(trimmed) {
            return false;
        }
        let key = furniture_key(trimmed);
        if key.len() >= 8 && counts.get(&key).copied().unwrap_or(0) >= threshold {
            return false;
        }
        !is_obvious_furniture(trimmed)
    });
}

fn is_page_number(text: &str) -> bool {
    let t = text.trim();
    if t.chars().all(|c| c.is_ascii_digit()) && t.len() <= 4 {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("page ") && lower[5..].trim().chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    false
}

fn is_obvious_furniture(text: &str) -> bool {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    lower.starts_with("downloaded from")
        || lower.starts_with("this article is protected")
        || lower.starts_with("all rights reserved")
        || lower.starts_with("journal homepage")
        || lower.starts_with("contents lists available")
        || lower.contains("sciencedirect")
        || (lower.starts_with("issn") && t.len() < 40)
        || (lower.starts_with("doi:") && t.len() < 60)
}

pub(crate) fn median_font_size(lines: &[DocLine]) -> f32 {
    let mut sizes: Vec<f32> = lines
        .iter()
        .map(|l| l.font_size)
        .filter(|s| *s > 0.0)
        .collect();
    if sizes.is_empty() {
        return 10.0;
    }
    sizes.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    sizes[sizes.len() / 2]
}

/// Join wrapped lines, dropping a hyphen at a line break (GROBID-style
/// dehyphenization) and avoiding spaces between CJK characters.
pub(crate) fn join_lines(lines: &[&DocLine]) -> String {
    let mut out = String::new();
    let mut pending_join = false;
    for line in lines {
        let text = line.text.trim();
        if text.is_empty() {
            continue;
        }
        if let Some(stripped) = text.strip_suffix('-') {
            if !out.is_empty() {
                out.push_str(stripped);
                pending_join = true;
                continue;
            }
        }
        let first = text.chars().next().unwrap_or(' ');
        let last_prev = out.chars().last().unwrap_or(' ');
        let cjk_boundary = extract::is_cjk(first) && extract::is_cjk(last_prev);
        if !out.is_empty() && !pending_join && !cjk_boundary {
            out.push(' ');
        }
        out.push_str(text);
        pending_join = false;
    }
    out.trim().to_string()
}

pub(crate) fn page_set(lines: &[DocLine]) -> HashSet<u16> {
    lines.iter().map(|l| l.page).collect()
}
