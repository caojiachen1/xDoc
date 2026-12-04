//! Fast title extraction: pdfium text layout + GROBID header CRF (Rust port).
//!
//! Used to rename imported papers immediately, without waiting for the slower
//! metadata pipeline (layout/OCR/CrossRef/GROBID).

pub(crate) mod crf;
pub(crate) mod extract;
pub(crate) mod features;

use std::path::Path;
use std::sync::OnceLock;

use pdfium_render::prelude::*;
use regex::Regex;

use crf::CrfModel;
use features::{Lexicons, TokenMeta};

const HEADER_MODEL: &[u8] = include_bytes!("../../../assets/title-crf/header-model.wapiti");
const LEX_ENGLISH_WF: &[u8] = include_bytes!("../../../assets/title-crf/lexicon/wordforms/english.wf");
const LEX_NAMES_FEMALE: &[u8] =
    include_bytes!("../../../assets/title-crf/lexicon/names/names.female");
const LEX_NAMES_MALE: &[u8] = include_bytes!("../../../assets/title-crf/lexicon/names/names.male");
const LEX_FIRSTNAME_5K: &[u8] =
    include_bytes!("../../../assets/title-crf/lexicon/names/firstname.5k");
const LEX_NAMES_FAMILY: &[u8] =
    include_bytes!("../../../assets/title-crf/lexicon/names/names.family");
const LEX_LASTNAME_5K: &[u8] =
    include_bytes!("../../../assets/title-crf/lexicon/names/lastname.5k");

type Engine = (CrfModel, Lexicons);

static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();

fn engine() -> Result<&'static Engine, String> {
    ENGINE.get_or_init(load).as_ref().map_err(|e| e.clone())
}

fn load() -> Result<Engine, String> {
    let crf = CrfModel::from_bytes(HEADER_MODEL)?;
    let lex = Lexicons::from_bytes(
        LEX_ENGLISH_WF,
        LEX_NAMES_FEMALE,
        LEX_NAMES_MALE,
        LEX_FIRSTNAME_5K,
        LEX_NAMES_FAMILY,
        LEX_LASTNAME_5K,
    );
    Ok((crf, lex))
}

/// Extract the first-page title of a PDF. `None` when nothing title-like exists.
pub(crate) fn extract_title(pdf: &Path) -> Result<Option<String>, String> {
    let (crf, lex) = engine()?;
    let _pdfium_guard = crate::commands::lock_pdfium();
    let bindings = crate::commands::bind_pdfium_with_candidates()?;
    let pdfium = Pdfium::new(bindings);
    let blocks = trim_to_header(extract::extract_page(&pdfium, pdf, 0)?);
    let (cols, metas) = features::build(&blocks, lex);
    let labels = crf.label(&cols);
    let title = assemble_title(crf, &labels, &metas);
    Ok(cjk_fallback(&blocks, title))
}

// ── Full header extraction ────────────────────────────────────────────────
//
// The embedded model is GROBID's header CRF (44 labels). The title path above
// only consumed `<title>`; the same label sequence also carries authors,
// affiliations, abstract, keywords and dates, which is what the Rust engine
// uses instead of the JVM.

#[derive(Clone, Debug, Default)]
pub(crate) struct HeaderAuthor {
    pub first_name: Option<String>,
    pub middle_name: Option<String>,
    pub last_name: Option<String>,
    pub full_name: Option<String>,
    pub email: Option<String>,
    pub affiliation: Option<String>,
    pub identifier: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct HeaderDate {
    pub year: Option<String>,
    pub month: Option<String>,
    pub day: Option<String>,
    pub raw: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct HeaderVenue {
    pub name: Option<String>,
    pub volume: Option<String>,
    pub issue: Option<String>,
    pub pages: Option<String>,
    pub publisher: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct HeaderResult {
    pub title: Option<String>,
    pub authors: Vec<HeaderAuthor>,
    pub abstract_text: Option<String>,
    pub date: Option<HeaderDate>,
    pub doi: Option<String>,
    pub venue: Option<HeaderVenue>,
    pub keywords: Vec<String>,
    pub affiliations: Vec<String>,
}

/// Parse the front matter of the first two pages with the header CRF.
pub(crate) fn extract_header(pdf: &Path) -> Result<HeaderResult, String> {
    let (crf, lex) = engine()?;
    let _pdfium_guard = crate::commands::lock_pdfium();
    let bindings = crate::commands::bind_pdfium_with_candidates()?;
    let pdfium = Pdfium::new(bindings);
    let pages = extract::extract_document(&pdfium, pdf, Some(2))?;
    let raw_first_page = pages.first().map(|p| p.raw_text.clone()).unwrap_or_default();
    let mut blocks: Vec<extract::Block> = pages.into_iter().flat_map(|p| p.blocks).collect();
    blocks = trim_to_front_matter(blocks);
    if blocks.is_empty() {
        let raw = raw_header_fallback(&raw_first_page, &lex);
        let meta = raw_metadata_fallback(&raw_first_page);
        let mut authors = raw.authors;
        link_people(&mut authors, &meta.affiliations, &meta.emails, &raw_first_page);
        return Ok(HeaderResult {
            title: raw.title,
            authors,
            abstract_text: raw.abstract_text,
            date: meta.date,
            doi: meta.doi,
            venue: meta.venue,
            keywords: meta.keywords,
            affiliations: meta.affiliations,
        });
    }

    let (cols, metas) = features::build(&blocks, lex);
    let labels = crf.label(&cols);
    let clusters = collect_clusters(crf, &labels, &metas);
    let text = blocks_text(&blocks);

    let title = first_cluster(&clusters, "<title>")
        .map(|s| clean_title(&s))
        .filter(|s| !s.is_empty());
    let title = cjk_fallback(&blocks, title);
    let title = extend_multiline_title(title, &blocks).map(|t| clean_title(&t));

    let mut authors = Vec::new();
    for raw in clusters
        .iter()
        .filter(|(base, _)| base == "<author>")
        .flat_map(|(_, text)| split_author_cluster(text, &lex))    {
        if let Some(author) = parse_author(&raw) {
            if !authors
                .iter()
                .any(|a: &HeaderAuthor| a.full_name == author.full_name)
            {
                authors.push(author);
            }
        }
    }

    let affiliations: Vec<String> = {
        let raw: Vec<String> = clusters
            .iter()
            .filter(|(base, _)| base == "<affiliation>" || base == "<address>")
            .map(|(_, text)| clean_affiliation(text))
            .filter(|s| !s.is_empty())
            .collect();
        split_affiliations(&raw)
    };

    let emails: Vec<String> = {
        let mut found: Vec<String> = clusters
            .iter()
            .filter(|(base, _)| base == "<email>")
            .flat_map(|(_, text)| find_emails(text))
            .collect();
        found.extend(find_emails(&text));
        found.sort();
        found.dedup();
        found
    };

    link_people(&mut authors, &affiliations, &emails, &text);

    // Publisher footnotes often repeat the corresponding author as
    // "Prof. Y.-G. Guo" and "Yu-Guo Guo". Deduplicate by surname + first
    // initial while preferring the longer, given-name form.
    authors.sort_by(|a, b| {
        b.full_name
            .as_deref()
            .map(str::len)
            .unwrap_or(0)
            .cmp(&a.full_name.as_deref().map(str::len).unwrap_or(0))
    });
    let mut seen_keys: Vec<(String, bool)> = Vec::new();
    let mut seen_full: Vec<String> = Vec::new();
    authors.retain(|a| {
        let full = a.full_name.clone().unwrap_or_default().to_ascii_lowercase();
        if !full.is_empty() && seen_full.contains(&full) {
            return false;
        }
        let last = a
            .last_name
            .as_deref()
            .unwrap_or(a.full_name.as_deref().unwrap_or(""))
            .to_ascii_lowercase();
        let first = a
            .first_name
            .as_deref()
            .and_then(|s| s.chars().find(|c| c.is_alphabetic()))
            .map(|c| c.to_ascii_lowercase().to_string())
            .unwrap_or_default();
        let abbrev = a
            .first_name
            .as_deref()
            .map(|s| s.chars().filter(|c| c.is_alphabetic()).count() <= 2)
            .unwrap_or(false);
        let key = format!("{last}|{first}");
        if last.is_empty()
            || seen_keys
                .iter()
                .any(|(k, was_abbrev)| k == &key && (*was_abbrev || abbrev))
        {
            false
        } else {
            seen_keys.push((key, abbrev));
            if !full.is_empty() {
                seen_full.push(full);
            }
            true
        }
    });
    // Restore reading order (dedupe above sorted by name length).
    authors.sort_by_key(|a| {
        a.full_name
            .as_deref()
            .and_then(|n| {
                blocks_text(&blocks)
                    .find(n)
            })
            .unwrap_or(usize::MAX)
    });

    let abstract_text = {
        let from_crf = clusters
            .iter()
            .filter(|(base, _)| base == "<abstract>")
            .map(|(_, text)| text.clone())
            .collect::<Vec<_>>()
            .join(" ");
        let cleaned = clean_abstract(&from_crf);
        let crf = {
            let len = cleaned.chars().count();
            if (80..=3500).contains(&len)
                && !cleaned.trim_start().starts_with('[')
                && !cleaned.to_ascii_lowercase().starts_with("introduction")
            {
                Some(cleaned)
            } else {
                None
            }
        };
        let fallback = abstract_fallback(&blocks).filter(|s| {
            let len = s.chars().count();
            (80..=3500).contains(&len)
        });
        match (crf, fallback) {
            (Some(c), Some(f)) if f.chars().count() > c.chars().count()
                && f.starts_with(&c.chars().take(40).collect::<String>()) => Some(f),
            (Some(c), Some(f)) if c.chars().count() < 300 && f.chars().count() > c.chars().count() => Some(f),
            (Some(c), _) => Some(c),
            (None, Some(f)) => Some(f),
            (None, None) => None,
        }
    };

    let date = clusters
        .iter()
        .filter(|(base, _)| base == "<date>")
        .map(|(_, text)| text.as_str())
        .filter(|text| text.chars().count() <= 100)
        .find_map(parse_date)
        .or_else(|| date_from_blocks(&blocks));

    let doi = find_doi(&text);

    let keywords = {
        let mut kws: Vec<String> = clusters
            .iter()
            .filter(|(base, _)| base == "<keyword>")
            .flat_map(|(_, text)| split_keywords(text))
            .collect();
        if kws.is_empty() {
            kws = keyword_fallback(&blocks);
        }
        kws.sort();
        kws.dedup();
        kws
    };

    let venue = find_venue(&blocks, &text);

    let raw = raw_header_fallback(&raw_first_page, &lex);
    let raw_meta = raw_metadata_fallback(&raw_first_page);
    let title = title.or(raw.title);
    if authors.is_empty() {
        for author in raw.authors {
            if !authors.iter().any(|a| a.full_name == author.full_name) {
                authors.push(author);
            }
        }
    } else {
        // The PDFium character stream occasionally drops the last
        // corresponding-author line. Recover the name from the raw text layer
        // only when it is explicitly marked as a corresponding author.
        for line in raw_first_page.lines() {
            let t = line.trim();
            if !(t.ends_with('*') || t.ends_with('†') || t.ends_with('‡')) {
                continue;
            }
            let lower = t.to_ascii_lowercase();
            if lower.contains("university")
                || lower.contains("institute")
                || lower.contains("department")
                || lower.contains('@')
            {
                continue;
            }
            let name = t.trim_end_matches(|c: char| matches!(c, '*' | '†' | '‡') || c.is_whitespace());
            if name.split_whitespace().count() > 4 {
                continue;
            }
            if let Some(author) = parse_author(name) {
                let duplicate = authors.iter().any(|a| {
                    a.full_name == author.full_name
                        || (a.last_name.is_some()
                            && a.last_name == author.last_name
                            && a.first_name
                                .as_deref()
                                .and_then(|s| s.chars().find(|c| c.is_alphabetic()))
                                == author
                                    .first_name
                                    .as_deref()
                                    .and_then(|s| s.chars().find(|c| c.is_alphabetic())))
                });
                if !duplicate {
                    authors.push(author);
                }
            }
        }
    }
    let abstract_text = match (abstract_text, raw.abstract_text) {
        (Some(current), Some(fallback))
            if current.chars().count() < 80 && fallback.chars().count() > current.chars().count() =>
        {
            Some(fallback)
        }
        (Some(current), _) => Some(current),
        (None, fallback) => fallback,
    };

    // The CRF front-matter window often stops before the DOI/keywords/footer
    // block. Fill only missing fields from the page text layer; never override
    // a higher-confidence CRF field with a regex guess.
    let doi = doi.or(raw_meta.doi);
    let date = date.or(raw_meta.date);
    let venue = venue.or(raw_meta.venue);
    let mut keywords = keywords;
    if keywords.is_empty() {
        keywords = raw_meta.keywords;
    }
    if authors.iter().any(|a| a.affiliation.is_none() || a.email.is_none()) {
        let fallback_affiliations = if raw_meta.affiliations.is_empty() {
            affiliations.clone()
        } else {
            raw_meta.affiliations.clone()
        };
        let fallback_emails = if emails.is_empty() {
            raw_meta.emails.clone()
        } else {
            emails.clone()
        };
        link_people(&mut authors, &fallback_affiliations, &fallback_emails, &raw_first_page);
    }

    let mut affiliations = affiliations;
    for affiliation in raw_meta.affiliations {
        if !affiliations.iter().any(|a| a.eq_ignore_ascii_case(&affiliation)) {
            affiliations.push(affiliation);
        }
    }

    Ok(HeaderResult {
        title,
        authors,
        abstract_text,
        date,
        doi,
        venue,
        keywords,
        affiliations,
    })
}

fn blocks_text(blocks: &[extract::Block]) -> String {
    blocks
        .iter()
        .flat_map(|b| b.lines.iter())
        .map(line_text)
        .collect::<Vec<_>>()
        .join("\n")
}

fn line_text(line: &extract::Line) -> String {
    let mut out = String::new();
    let mut prev_cjk = false;
    for tok in &line.tokens {
        let cjk = is_cjk_text(&tok.text);
        if !out.is_empty() && tok.space_before && !(prev_cjk && cjk) {
            out.push(' ');
        }
        out.push_str(&tok.text);
        prev_cjk = cjk;
    }
    out
}

fn trim_to_front_matter(blocks: Vec<extract::Block>) -> Vec<extract::Block> {
    let block_text = |b: &extract::Block| -> String {
        b.lines
            .iter()
            .map(line_text)
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };

    let mut start = 0usize;
    for (i, b) in blocks.iter().take(10).enumerate() {
        let text = block_text(b);
        if text.contains("journal homepage")
            || text.contains("contents lists available")
            || text.contains("sciencedirect")
        {
            start = i + 1;
        }
    }

    let mut end = blocks.len().min(140);
    for (i, b) in blocks.iter().enumerate().skip(start) {
        let text = block_text(b);
        let compact: String = text
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '.')
            .collect();
        if compact.starts_with("1introduction")
            || compact == "introduction"
            || compact.starts_with("references")
            || compact.starts_with("bibliography")
            || compact.starts_with("参考文献")
            || compact.starts_with("appendix")
        {
            end = i;
            break;
        }
    }

    if start >= end {
        return blocks.into_iter().take(140).collect();
    }
    blocks[start..end].to_vec()
}

fn collect_clusters(
    crf: &CrfModel,
    labels: &[u8],
    metas: &[TokenMeta],
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut current_base: Option<String> = None;
    let mut cluster: Vec<usize> = Vec::new();

    let flush = |out: &mut Vec<(String, String)>, base: &Option<String>, cluster: &[usize]| {
        if let Some(base) = base {
            if !cluster.is_empty() {
                let text = cluster_text(cluster, metas);
                if !text.trim().is_empty() {
                    out.push((base.clone(), text));
                }
            }
        }
    };

    for (i, _meta) in metas.iter().enumerate() {
        let label = crf
            .labels
            .get(labels.get(i).copied().unwrap_or(0) as usize)
            .cloned()
            .unwrap_or_default();
        let is_start = label.starts_with("I-");
        let base = base_label(&label).to_string();
        let continue_cluster = !is_start && current_base.as_deref() == Some(base.as_str());
        if continue_cluster {
            cluster.push(i);
        } else {
            flush(&mut out, &current_base, &cluster);
            cluster.clear();
            cluster.push(i);
            current_base = Some(base);
        }
    }
    flush(&mut out, &current_base, &cluster);
    out
}

fn first_cluster(clusters: &[(String, String)], base: &str) -> Option<String> {
    clusters
        .iter()
        .find(|(b, _)| b == base)
        .map(|(_, text)| text.clone())
}

fn split_comma_names(part: &str) -> Vec<String> {
    let segments: Vec<&str> = part
        .split(',')
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && !(s.len() == 1 && s.chars().all(|c| c.is_ascii_alphabetic()))
        })
        .collect();
    if segments.len() < 2 {
        return vec![part.trim().to_string()];
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < segments.len() {
        let words = segments[i].split_whitespace().count();
        if words == 1 && i + 1 < segments.len() {
            // Inverted name: "Rath, Purna Chandra".
            out.push(format!("{}, {}", segments[i], segments[i + 1]));
            i += 2;
        } else {
            out.push(segments[i].to_string());
            i += 1;
        }
    }
    out
}

fn split_author_cluster(text: &str, lex: &features::Lexicons) -> Vec<String> {
    let mut parts = Vec::new();
    for chunk in text.split([';', '\n', '∗', '†', '‡', '*', '∥']) {
        let mut rest = chunk.trim();
        while let Some(pos) = rest.find(" and ") {
            let (a, b) = rest.split_at(pos);
            if !a.trim().is_empty() {
                parts.push(a.trim().to_string());
            }
            rest = b[" and ".len()..].trim();
        }
        if !rest.is_empty() {
            parts.push(rest.to_string());
        }
    }

    // Some publishers put all authors on one line separated by commas:
    // "Rahmandhika ... Hernandha, Purna Chandra Rath, ...". Split those, but
    // keep inverted "Surname, Given Middle" names together.
    let had_commas = text.contains(',');
    let mut expanded = Vec::new();
    for part in parts {
        expanded.extend(split_comma_names(&part));
    }

    // Some publishers put all authors on one line without separators:
    // "Jacob Devlin Ming-Wei Chang Kenton Lee Kristina Toutanova".
    // Split after a likely surname when the next token starts a likely given
    // name, using the GROBID name lexicons already loaded for the CRF.
    let mut out = Vec::new();
    for part in expanded {
        if had_commas {
            if !part.trim().is_empty() {
                out.push(part);
            }
            continue;
        }
        let tokens: Vec<&str> = part.split_whitespace().collect();
        if tokens.len() <= 2 {
            out.push(part);
            continue;
        }
        let mut current: Vec<&str> = Vec::new();
        for (i, token) in tokens.iter().enumerate() {
            current.push(*token);
            let has_next = i + 1 < tokens.len();
            if !has_next || current.len() < 2 {
                continue;
            }
            let next_first = lex.is_first_name(tokens[i + 1])
                || tokens[i + 1]
                    .chars()
                    .next()
                    .map(|c| c.is_uppercase())
                    .unwrap_or(false);
            let surname_like = lex.is_last_name(token)
                || (!lex.is_first_name(token)
                    && current.len() == 2
                    && lex.is_first_name(tokens[i + 1]));
            if surname_like && next_first {
                out.push(current.join(" "));
                current.clear();
            }
        }
        if !current.is_empty() {
            if current.len() >= 4
                && current.len() % 2 == 0
                && current.iter().all(|t| {
                    t.chars()
                        .next()
                        .map(|c| c.is_uppercase())
                        .unwrap_or(false)
                })
            {
                for pair in current.chunks(2) {
                    out.push(pair.join(" "));
                }
            } else {
                out.push(current.join(" "));
            }
        }
    }
    out
}

struct RawHeader {
    title: Option<String>,
    authors: Vec<HeaderAuthor>,
    abstract_text: Option<String>,
}

#[derive(Default)]
struct RawMetadata {
    date: Option<HeaderDate>,
    doi: Option<String>,
    venue: Option<HeaderVenue>,
    keywords: Vec<String>,
    affiliations: Vec<String>,
    emails: Vec<String>,
}

fn raw_metadata_fallback(raw: &str) -> RawMetadata {
    let lines: Vec<String> = raw
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    if lines.is_empty() {
        return RawMetadata::default();
    }

    let doi = find_doi(raw);
    let date = raw_date(&lines);
    let venue = find_venue_in_lines(&lines, raw);
    let keywords = raw_keywords(&lines);

    let mut emails = find_emails(raw);
    emails.sort();
    emails.dedup();

    let affiliations = raw_affiliations(&lines);

    RawMetadata { date, doi, venue, keywords, affiliations, emails }
}

fn is_affiliation_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("university")
        || lower.contains("institute")
        || lower.contains("laboratory")
        || lower.contains("department")
        || lower.contains("college")
        || lower.contains("school of")
        || lower.contains("academy of")
        || lower.contains("research center")
        || lower.contains("research centre")
        || lower.contains("hospital")
        || lower.contains("company")
        || lower.contains("corporation")
}

fn raw_affiliations(lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        let lower = line.to_ascii_lowercase();
        if line.len() < 8
            || line.len() > 320
            || line.contains('@')
            || lower.starts_with("keywords")
            || lower.starts_with("abstract")
            || lower.starts_with("received")
            || lower.starts_with("accepted")
            || lower.starts_with("published")
            || lower.contains("doi")
            || !is_affiliation_line(line)
        {
            i += 1;
            continue;
        }

        let mut parts = vec![line.to_string()];
        let mut j = i + 1;
        while j < lines.len() && parts.len() < 5 {
            let next = lines[j].trim();
            let next_lower = next.to_ascii_lowercase();
            if next.is_empty()
                || next.contains('@')
                || next.len() > 180
                || next_lower.starts_with("e-mail")
                || next_lower.starts_with("email")
                || next_lower.starts_with("keywords")
                || next_lower.starts_with("abstract")
                || next_lower.starts_with("introduction")
                || next_lower.starts_with("references")
            {
                break;
            }
            if next_lower.len() > 2
                && next_lower.as_bytes()[0].is_ascii_digit()
                && next_lower.as_bytes()[1] == b'.'
            {
                break;
            }
            let continuation = next_lower.contains("university")
                || next_lower.contains("institute")
                || next_lower.contains("college")
                || next_lower.contains("school")
                || next_lower.contains("road")
                || next_lower.contains("street")
                || next_lower.contains("avenue")
                || next_lower.contains("center")
                || next_lower.contains("centre")
                || next_lower.contains("laboratory")
                || next_lower.contains("hospital")
                || next_lower.starts_with("of ")
                || next.chars().any(|c| c.is_ascii_digit());
            if !continuation {
                break;
            }
            parts.push(next.to_string());
            j += 1;
        }

        let cleaned = clean_affiliation(&parts.join(" "));
        if cleaned.len() >= 8 && !out.iter().any(|a| a.eq_ignore_ascii_case(&cleaned)) {
            out.push(cleaned);
        }
        i = j.max(i + 1);
    }
    out.truncate(24);
    out
}

fn raw_date(lines: &[String]) -> Option<HeaderDate> {
    let mut fallback = None;
    for line in lines {
        if line.len() > 180 {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let marked = lower.contains("received")
            || lower.contains("accepted")
            || lower.contains("published")
            || lower.contains("available online")
            || lower.contains("copyright")
            || lower.contains("conference");
        if marked {
            if let Some(date) = parse_date(line) {
                return Some(date);
            }
        }
        if fallback.is_none() && line.len() < 120 {
            fallback = parse_date(line);
        }
    }
    fallback
}

fn raw_keywords(lines: &[String]) -> Vec<String> {
    for (i, line) in lines.iter().enumerate() {
        let lower = line.to_ascii_lowercase();
        if !(lower.starts_with("keywords")
            || lower.starts_with("key words")
            || lower.starts_with("index terms")
            || lower.starts_with("关键词"))
        {
            continue;
        }
        let mut chunk = line.clone();
        let mut j = i + 1;
        while j < lines.len() && j <= i + 5 {
            let next = lines[j].trim();
            if next.is_empty()
                || next.len() > 180
                || next.to_ascii_lowercase().starts_with("introduction")
                || next.starts_with('1')
            {
                break;
            }
            let stripped = split_keywords(&chunk);
            if !stripped.is_empty() && line.to_ascii_lowercase().contains(':') {
                break;
            }
            chunk.push(' ');
            chunk.push_str(next);
            j += 1;
        }
        let mut out = split_keywords(&chunk);
        out.retain(|k| k.len() <= 80);
        out.sort();
        out.dedup();
        if !out.is_empty() {
            return out;
        }
    }
    Vec::new()
}

fn raw_header_fallback(raw: &str, lex: &features::Lexicons) -> RawHeader {
    let lines: Vec<&str> = raw
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() {
        return RawHeader { title: None, authors: Vec::new(), abstract_text: None };
    }
    let abs_idx = lines.iter().position(|line| {
        let t = line.to_ascii_lowercase();
        t == "abstract" || t.starts_with("abstract:") || t.starts_with("abstract ")
    });
    let front_end = abs_idx.unwrap_or(lines.len().min(20));
    let skip_line = |line: &str| {
        let l = line.to_ascii_lowercase();
        l.contains("journal")
            || l.contains("www.")
            || l.contains("doi")
            || l.contains("article info")
            || l.contains("available online")
            || l.contains("received")
            || l.contains("accepted")
            || l.contains("published")
            || l.contains("copyright")
            || l.starts_with('©')
            || l.contains("keywords")
    };
    let affiliation = |line: &str| {
        let l = line.to_ascii_lowercase();
        l.contains("university")
            || l.contains("institute")
            || l.contains("laboratory")
            || l.contains("department")
            || l.contains("association")
            || l.contains("road")
            || l.contains("street")
            || l.contains('@')
    };

    let mut title = None;
    let mut title_idx = None;
    for (i, line) in lines.iter().take(front_end).enumerate() {
        if skip_line(line) || affiliation(line) {
            continue;
        }
        let words = line.split_whitespace().count();
        if line.chars().count() >= 8 && words >= 3 && line.chars().count() <= 180 {
            title = Some(clean_title(line));
            title_idx = Some(i);
            break;
        }
    }

    let mut authors = Vec::new();
    let author_start = title_idx.map(|i| i + 1).unwrap_or(0);
    for line in lines.iter().skip(author_start).take(front_end.saturating_sub(author_start)) {
        if skip_line(line) || affiliation(line) {
            continue;
        }
        let words = line.split_whitespace().count();
        if words == 0 || words > 30 || line.chars().count() > 220 {
            continue;
        }
        for part in split_author_cluster(line, lex) {
            if let Some(author) = parse_author(&part) {
                authors.push(author);
            }
        }
    }

    let abstract_text = abs_idx.and_then(|idx| {
        let mut out = String::new();
        for line in lines.iter().skip(idx + 1) {
            let l = line.to_ascii_lowercase();
            if l.starts_with("keywords")
                || l.starts_with("key words")
                || l.starts_with("1 introduction")
                || l == "introduction"
                || l.starts_with("references")
            {
                break;
            }
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(line);
        }
        let cleaned = clean_abstract(&out);
        if cleaned.chars().count() >= 80 { Some(cleaned) } else { None }
    });

    RawHeader { title, authors, abstract_text }
}

fn parse_author(raw: &str) -> Option<HeaderAuthor> {
    let mut name = raw.trim().to_string();
    if name.is_empty() {
        return None;
    }
    let emails = find_emails(&name);
    let email = emails.into_iter().next();
    name = name
        .split('@')
        .next()
        .unwrap_or(&name)
        .trim()
        .to_string();
    name = name
        .trim_matches(|c: char| {
            c.is_ascii_digit()
                || c.is_whitespace()
                || matches!(c, ',' | ';' | '*' | '†' | '‡' | '§' | '|' | '·' | '∥' | '&' | '#' | '+')
        })
        .to_string();
    for prefix in ["and ", "AND ", "& ", "∥ "] {
        if let Some(rest) = name.strip_prefix(prefix) {
            name = rest.trim().to_string();
        }
    }
    let lower = name.to_ascii_lowercase();
    if lower.contains("metrics & more")
        || lower.contains("read online")
        || lower.contains("supporting information")
        || lower.contains("article recommendations")
        || lower == "access"
        || lower == "abstract"
    {
        return None;
    }
    for prefix in [
        "Prof. ",
        "Professor ",
        "Dr. ",
        "Dr ",
        "Mr. ",
        "Mrs. ",
        "Ms. ",
    ] {
        if let Some(rest) = name.strip_prefix(prefix) {
            name = rest.trim().to_string();
            break;
        }
    }
    if name.is_empty() || name.starts_with("The ") || is_institution_name(&name) {
        return None;
    }

    // Elsevier/Wiley append affiliation markers to the name: "Jian Shi a, b".
    // Strip trailing single-letter markers, but keep legitimate initials.
    let mut words: Vec<&str> = name.split_whitespace().collect();
    while words
        .last()
        .is_some_and(|w| w.len() == 1 && w.chars().all(|c| c.is_ascii_alphabetic()))
    {
        words.pop();
    }
    name = words.join(" ");
    if name.is_empty() {
        return None;
    }

    // Inverted "Surname, Given Middle" form left by comma splitting.
    if let Some((surname, given)) = name.split_once(',') {
        let surname = surname.trim();
        let given = given.trim();
        if !surname.is_empty()
            && !given.is_empty()
            && surname.split_whitespace().count() == 1
        {
            let mut words = given.split_whitespace();
            let first = words.next().map(str::to_string);
            let rest: Vec<&str> = words.collect();
            let middle = if rest.is_empty() {
                None
            } else {
                Some(rest.join(" "))
            };
            let full = format!("{given} {surname}");
            return Some(HeaderAuthor {
                first_name: first,
                middle_name: middle,
                last_name: Some(surname.to_string()),
                full_name: Some(full),
                email,
                ..Default::default()
            });
        }
    }

    let cjk = name.chars().filter(|&c| extract::is_cjk(c)).count();
    if cjk >= 2 && !name.contains(' ') {
        return Some(HeaderAuthor {
            full_name: Some(name.clone()),
            last_name: Some(name),
            email,
            ..Default::default()
        });
    }

    let tokens: Vec<&str> = name.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }
    let (first, middle, last) = match tokens.len() {
        1 => (None, None, Some(tokens[0].to_string())),
        2 => (
            Some(tokens[0].to_string()),
            None,
            Some(tokens[1].to_string()),
        ),
        _ => (
            Some(tokens[0].to_string()),
            Some(tokens[1..tokens.len() - 1].join(" ")),
            Some(tokens[tokens.len() - 1].to_string()),
        ),
    };
    Some(HeaderAuthor {
        first_name: first,
        middle_name: middle,
        last_name: last,
        full_name: Some(name),
        email,
        ..Default::default()
    })
}

fn is_institution_name(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    if name.split_whitespace().count() > 3 {
        return false;
    }
    [
        "google",
        "university",
        "research",
        "institute",
        "department",
        "school",
        "college",
        "laboratory",
        "corporation",
        "microsoft",
        "deepmind",
        "meta ai",
        "facebook",
        "amazon",
        "nvidia",
        "ibm",
    ]
    .iter()
    .any(|w| l.contains(w))
}

fn clean_affiliation(raw: &str) -> String {
    raw.trim()
        .trim_matches(|c: char| {
            c.is_ascii_digit()
                || c.is_whitespace()
                || matches!(c, ',' | ';' | '*' | '†' | '‡' | '§' | '|' | '·')
        })
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ')
        .trim()
        .to_string()
}

/// GROBID often emits adjacent affiliation strings without a separator
/// ("Google BrainGoogle Research"). Split on recognizable institution names.
fn split_affiliations(raw: &[String]) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"(?i)(Google(?:\s+(?:Brain|Research))?|University\s+of\s+(?:[A-Z][a-z]+\s+)*[A-Z][a-z]+|Microsoft(?:\s+Research)?|Meta(?:\s+AI)?|Facebook(?:\s+AI)?|Amazon(?:\s+Web\s+Services)?|Apple|NVIDIA|IBM(?:\s+Research)?|Intel|DeepMind|Department\s+of\s+(?:[A-Z][A-Za-z&.-]+\s*){1,8}|School\s+of\s+(?:[A-Z][A-Za-z&.-]+\s*){1,8}|Institute\s+of\s+(?:[A-Z][A-Za-z&.-]+\s*){1,8})",
        )
        .expect("affiliation split")
    });

    let mut out = Vec::new();
    for text in raw {
        let found: Vec<String> = re
            .find_iter(text)
            .map(|m| m.as_str().trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if found.is_empty() {
            if !text.trim().is_empty() {
                out.push(text.trim().to_string());
            }
        } else {
            out.extend(found);
        }
    }
    out.retain(|s| s.len() <= 180);
    out.sort();
    out.dedup();
    out
}

fn find_emails(text: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}").expect("email regex")
    });
    re.find_iter(text)
        .map(|m| m.as_str().trim_matches(|c: char| c == '.' || c == ',').to_string())
        .collect()
}

fn link_people(
    authors: &mut [HeaderAuthor],
    affiliations: &[String],
    emails: &[String],
    text: &str,
) {
    if authors.is_empty() {
        return;
    }
    let author_count = authors.len();

    let markers: Vec<Option<String>> = authors
        .iter()
        .map(|a| {
            let digits: String = a
                .full_name
                .as_deref()
                .unwrap_or("")
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if digits.is_empty() { None } else { Some(digits) }
        })
        .collect();
    let aff_markers: Vec<Option<String>> = affiliations
        .iter()
        .map(|a| {
            let digits: String = a
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if digits.is_empty() { None } else { Some(digits) }
        })
        .collect();

    for (i, author) in authors.iter_mut().enumerate() {
        if author.affiliation.is_none() && !affiliations.is_empty() {
            let marker = markers.get(i).and_then(|m| m.as_deref());
            author.affiliation = marker
                .and_then(|m| {
                    aff_markers
                        .iter()
                        .position(|am| am.as_deref() == Some(m))
                        .and_then(|idx| affiliations.get(idx).cloned())
                })
                .or_else(|| {
                    if affiliations.len() == author_count {
                        affiliations.get(i).cloned()
                    } else if affiliations.len() == 1 {
                        affiliations.first().cloned()
                    } else {
                        None
                    }
                });
        }
        if author.email.is_none() && !emails.is_empty() {
            let last = author
                .last_name
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase();
            author.email = emails
                .iter()
                .find(|e| !last.is_empty() && e.to_ascii_lowercase().contains(&last))
                .cloned()
                .or_else(|| {
                    if emails.len() == author_count {
                        emails.get(i).cloned()
                    } else {
                        None
                    }
                });
        }
    }

    if let Some(orcid) = find_orcid(text) {
        if let Some(first) = authors.first_mut() {
            first.identifier = Some(orcid);
        }
    }
}

fn find_orcid(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"\b\d{4}-\d{4}-\d{4}-\d{3}[\dXx]\b").expect("orcid regex")
    });
    re.find(text).map(|m| m.as_str().to_string())
}

fn clean_abstract(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for stop in [
        "∗Equal contribution",
        "*Equal contribution",
        "†Work performed",
        "‡Work performed",
        "Corresponding author",
    ] {
        if let Some(pos) = s.find(stop) {
            s.truncate(pos);
        }
    }
    for prefix in ["abstract", "摘要", "a b s t r a c t"] {
        if s.to_ascii_lowercase().starts_with(prefix) {
            s = s[prefix.len()..]
                .trim_start_matches(|c: char| c == ':' || c == '：' || c.is_whitespace())
                .to_string();
            break;
        }
    }
    s.trim().to_string()
}

fn abstract_fallback(blocks: &[extract::Block]) -> Option<String> {
    let mut lines: Vec<&extract::Line> = blocks.iter().flat_map(|b| b.lines.iter()).collect();
    let heading_index = lines.iter().position(|line| {
        let t = line_text(line).trim().to_ascii_lowercase();
        let compact: String = t.chars().filter(|c| !c.is_whitespace()).collect();
        t == "abstract" || t.starts_with("abstract ") || compact == "abstract" || t.starts_with("摘要")
    })?;
    let heading_left = lines[heading_index].left;
    let heading_top = lines[heading_index].top;
    lines.sort_by(|a, b| {
        b.top
            .partial_cmp(&a.top)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.left.partial_cmp(&b.left).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mut out = String::new();
    let mut started = false;
    for line in lines {
        if !started {
            if (line.top - heading_top).abs() < 0.01 && (line.left - heading_left).abs() < 0.01 {
                started = true;
            }
            continue;
        }
        if line.top > heading_top + 1.0 {
            continue;
        }
        let t = line_text(line).trim().to_string();
        let lower = t.to_ascii_lowercase();
        if lower.starts_with("keywords")
            || lower.starts_with("key words")
            || lower.starts_with("关键词")
            || lower.starts_with("1 introduction")
            || lower.starts_with("1. introduction")
            || lower == "introduction"
            || lower.starts_with('©')
            || lower.starts_with("copyright")
        {
            break;
        }
        // Keep the column that contains the abstract heading. This drops the
        // article-history sidebar that Elsevier puts next to the abstract.
        if (line.left - heading_left).abs() > 45.0 {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&t);
        if out.chars().count() > 3500 {
            break;
        }
    }
    let cleaned = clean_abstract(&out);
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn parse_date(text: &str) -> Option<HeaderDate> {
    static YEAR: OnceLock<Regex> = OnceLock::new();
    static NUMERIC: OnceLock<Regex> = OnceLock::new();
    let year_re = YEAR.get_or_init(|| Regex::new(r"\b(19|20)\d{2}\b").expect("year regex"));
    let numeric = NUMERIC
        .get_or_init(|| Regex::new(r"\b(\d{1,2})[/-](\d{1,2})[/-]((19|20)\d{2})\b").expect("date regex"));

    let year = year_re.find(text).map(|m| m.as_str().to_string());
    let (month, day) = if let Some(c) = numeric.captures(text) {
        (month_name(c.get(1).map(|m| m.as_str()).unwrap_or("")), c.get(2).map(|m| m.as_str().to_string()))
    } else {
        (find_month(text), None)
    };
    if year.is_none() && month.is_none() {
        return None;
    }
    let raw = if text.chars().count() <= 80 {
        text.trim().to_string()
    } else {
        [day.as_deref(), month.as_deref(), year.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ")
    };
    Some(HeaderDate {
        year,
        month,
        day,
        raw: Some(raw).filter(|s| !s.is_empty()),
    })
}

fn date_from_blocks(blocks: &[extract::Block]) -> Option<HeaderDate> {
    let mut fallback = None;
    for line in blocks.iter().flat_map(|b| b.lines.iter()).map(line_text) {
        let t = line.trim();
        if t.len() > 180 {
            continue;
        }
        let lower = t.to_ascii_lowercase();
        if lower.contains("received")
            || lower.contains("accepted")
            || lower.contains("published")
            || lower.contains("conference")
            || lower.contains("proceedings")
            || lower.contains("copyright")
            || lower.contains('©')
        {
            if let Some(date) = parse_date(t) {
                return Some(date);
            }
        }
        if fallback.is_none() && t.len() < 120 {
            fallback = parse_date(t);
        }
    }
    fallback
}

fn month_name(num: &str) -> Option<String> {
    let n: u32 = num.parse().ok()?;
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August",
        "September", "October", "November", "December",
    ];
    MONTHS.get((n as usize).saturating_sub(1)).map(|s| s.to_string())
}

fn find_month(text: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August",
        "September", "October", "November", "December",
    ];
    let lower = text.to_ascii_lowercase();
    MONTHS
        .iter()
        .find(|m| lower.contains(&m.to_ascii_lowercase()))
        .map(|s| s.to_string())
}

fn find_doi(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)\b10\.\d{4,9}/[-._;()/:A-Za-z0-9]+").expect("doi regex")
    });
    re.find_iter(text)
        .map(|m| {
            m.as_str()
                .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ')' | ']' | '}'))
                .to_string()
        })
        .find(|s| s.len() > 8)
}

fn split_keywords(raw: &str) -> Vec<String> {
    let mut s = raw.trim().to_string();
    for prefix in ["keywords", "key words", "index terms", "关键词"] {
        if s.to_ascii_lowercase().starts_with(prefix) {
            s = s[prefix.len()..]
                .trim_start_matches(|c: char| c == ':' || c == '：' || c.is_whitespace())
                .to_string();
            break;
        }
    }
    s.split([';', ',', '，', '、', '|', '·'])
        .map(|k| k.trim().trim_matches('.').to_string())
        .filter(|k| !k.is_empty() && k.len() <= 80)
        .collect()
}

fn keyword_fallback(blocks: &[extract::Block]) -> Vec<String> {
    for line in blocks.iter().flat_map(|b| b.lines.iter()).map(line_text) {
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("keywords") || lower.starts_with("key words") || lower.starts_with("关键词") {
            return split_keywords(&line);
        }
    }
    Vec::new()
}

fn find_venue(blocks: &[extract::Block], full_text: &str) -> Option<HeaderVenue> {
    let lines: Vec<String> = blocks.iter().flat_map(|b| b.lines.iter()).map(line_text).collect();
    find_venue_in_lines(&lines, full_text)
}

fn find_venue_in_lines(lines: &[String], full_text: &str) -> Option<HeaderVenue> {
    let venue_line = lines
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && s.len() <= 240)
        .find(|s| {
            let l = s.to_ascii_lowercase();
            let precise = l.contains("journal of")
                || l.contains("journal on")
                || l.contains("proceedings of")
                || l.contains("transactions on")
                || l.contains("conference on")
                || l.contains("symposium on")
                || l.contains(" ieee ")
                || l.contains(" acm ")
                || l.starts_with("nature ")
                || l.starts_with("science ")
                || l.contains("arxiv preprint");
            precise
                && !l.contains("journal homepage")
                && !l.contains("journalistic")
                && !l.contains("sciencedirect")
                && !l.contains("contents lists")
                && !l.contains("reproduce the")
                && !l.contains("permission to")
        })
        .map(|s| s.to_string())?;

    let mut venue = HeaderVenue {
        name: Some(venue_line.clone()),
        ..Default::default()
    };
    static VOL: OnceLock<Regex> = OnceLock::new();
    static ISSUE: OnceLock<Regex> = OnceLock::new();
    static PAGES: OnceLock<Regex> = OnceLock::new();
    static PUB: OnceLock<Regex> = OnceLock::new();
    let vol = VOL.get_or_init(|| Regex::new(r"(?i)\bvol(?:ume)?\.?\s*(\d+)").expect("vol"));
    let issue = ISSUE.get_or_init(|| Regex::new(r"(?i)\b(?:no|issue)\.?\s*(\d+)").expect("issue"));
    let pages = PAGES
        .get_or_init(|| Regex::new(r"(?i)\bpp?\.?\s*(\d+)\s*[-–]\s*(\d+)").expect("pages"));
    let publisher = PUB.get_or_init(|| {
        Regex::new(r"(?i)\b(Elsevier|Springer|IEEE|ACM|Wiley|Taylor\s*&\s*Francis|SAGE|Nature|Science|AAAS|MDPI|Frontiers)\b")
            .expect("publisher")
    });

    venue.volume = vol.captures(&venue_line).and_then(|c| c.get(1)).map(|m| m.as_str().to_string());
    venue.issue = issue
        .captures(&venue_line)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());
    venue.pages = pages
        .captures(&venue_line)
        .map(|c| format!("{}-{}", &c[1], &c[2]));
    venue.publisher = publisher
        .find(&venue_line)
        .map(|m| m.as_str().to_string())
        .or_else(|| publisher.find(full_text).map(|m| m.as_str().to_string()));
    Some(venue)
}

fn base_label(label: &str) -> &str {
    label.strip_prefix("I-").unwrap_or(label)
}

/// Approximate GROBID's segmentation-defined header region: drop the publisher
/// running header at the top and stop before the abstract.
fn trim_to_header(blocks: Vec<extract::Block>) -> Vec<extract::Block> {
    let block_text = |b: &extract::Block| -> String {
        b.lines
            .iter()
            .flat_map(|l| l.tokens.iter())
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };

    let mut start = 0usize;
    for (i, b) in blocks.iter().take(8).enumerate() {
        let text = block_text(b);
        if text.contains("journal homepage")
            || text.contains("contents lists available")
            || text.contains("sciencedirect")
        {
            start = i + 1;
        }
    }

    let mut end = blocks.len();
    for (i, b) in blocks.iter().enumerate().skip(start) {
        let text = block_text(b);
        let compact: String = text
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '.')
            .collect();
        if compact.starts_with("abstract")
            || compact.starts_with("articleinfo")
            || compact.starts_with("keywords")
            || compact.starts_with("1introduction")
            || compact.starts_with("摘要")
            || compact.starts_with("关键词")
            || compact.starts_with("中图分类号")
        {
            end = i;
            break;
        }
    }

    if start >= end {
        return blocks;
    }
    blocks[start..end].to_vec()
}

fn is_cjk_text(s: &str) -> bool {
    s.chars().next().map(extract::is_cjk).unwrap_or(false)
}

/// The header CRF is trained on Latin layouts and rarely labels Chinese text.
/// For CJK-heavy first pages, fall back to the largest-font line(s) of the
/// header region, which in Chinese journals is the article title.
fn cjk_fallback(blocks: &[extract::Block], title: Option<String>) -> Option<String> {
    let good_title = title
        .as_ref()
        .map(|t| t.chars().filter(|&c| extract::is_cjk(c)).count() >= 2)
        .unwrap_or(false);
    if good_title {
        return title;
    }

    let mut total = 0usize;
    let mut cjk = 0usize;
    for block in blocks {
        for line in &block.lines {
            for tok in &line.tokens {
                total += tok.text.chars().count();
                cjk += tok.text.chars().filter(|&c| extract::is_cjk(c)).count();
            }
        }
    }
    if total == 0 || cjk * 5 < total {
        return title;
    }

    let line_info: Vec<(f32, String, usize)> = blocks
        .iter()
        .flat_map(|b| b.lines.iter())
        .map(|line| {
            let mut fs = 0f32;
            let mut text = String::new();
            let mut len = 0usize;
            let mut prev_cjk = false;
            for tok in &line.tokens {
                fs = fs.max(tok.font_size);
                let tok_cjk = is_cjk_text(&tok.text);
                if !text.is_empty() && tok.space_before && !(prev_cjk && tok_cjk) {
                    text.push(' ');
                }
                text.push_str(&tok.text);
                len += tok.text.chars().count();
                prev_cjk = tok_cjk;
            }
            (fs, text, len)
        })
        .collect();

    let mut best_fs = 0f32;
    for (fs, text, len) in &line_info {
        if is_metadata_block(text) || *len > 80 {
            continue;
        }
        if *len >= 6 && text.chars().filter(|&c| extract::is_cjk(c)).count() >= 3 && *fs > best_fs {
            best_fs = *fs;
        }
    }
    if best_fs <= 0.0 {
        return title;
    }

    let mut parts: Vec<String> = Vec::new();
    let mut started = false;
    for (fs, text, len) in &line_info {
        let qualifies = (*fs - best_fs).abs() <= 0.4
            && (6..=80).contains(len)
            && !is_metadata_block(text)
            && !starts_meta_line(text);
        if !started {
            if qualifies {
                let cleaned = strip_title_prefix(text);
                if !cleaned.is_empty() {
                    parts.push(cleaned);
                    started = true;
                }
            }
            continue;
        }
        if qualifies {
            parts.push(strip_title_prefix(text));
        } else {
            break;
        }
    }
    if parts.is_empty() {
        return title;
    }
    let candidate = clean_title(&parts.join(" "));
    if candidate.chars().count() >= 6 {
        Some(candidate)
    } else {
        title
    }
}

fn is_metadata_block(text: &str) -> bool {
    let t = text.trim();
    t.starts_with('《')
        || t.contains("网络首发")
        || t.contains("[J/OL]")
        || t.contains("https://doi.org")
        || t.contains("ISSN")
        || t.starts_with("出版")
        || t.starts_with("版权")
        || t.starts_with("声明")
        || t.starts_with("引用")
        || t.starts_with("收稿日期")
        || t.starts_with("基金项目")
        || t.starts_with("作者简介")
        || t.starts_with("通信作者")
        || t.starts_with("中图分类号")
        || t.starts_with("文章编号")
        || t.starts_with("DOI")
        || t.starts_with("doi")
}

fn starts_meta_line(text: &str) -> bool {
    let t = text.trim();
    ["作者", "单位", "通信作者", "收稿", "摘要", "关键词", "基金"]
        .iter()
        .any(|m| t.starts_with(m))
}

fn strip_title_prefix(text: &str) -> String {
    let mut s = text.trim();
    for prefix in ["题目：", "题目:", "文章题目：", "文章题目:", "Title:", "Title："] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim();
            break;
        }
    }
    s.to_string()
}

fn assemble_title(crf: &CrfModel, labels: &[u8], metas: &[TokenMeta]) -> Option<String> {
    let mut first_title: Option<String> = None;
    let mut current_base: Option<String> = None;
    let mut cluster: Vec<usize> = Vec::new();

    for (i, _meta) in metas.iter().enumerate() {
        let label = crf
            .labels
            .get(labels.get(i).copied().unwrap_or(0) as usize)
            .cloned()
            .unwrap_or_default();
        // GROBID convention: "I-" marks the *start* of an entity; plain labels
        // continue the current cluster.
        let is_start = label.starts_with("I-");
        let base = base_label(&label).to_string();

        let continue_cluster = !is_start && current_base.as_deref() == Some(base.as_str());
        if continue_cluster {
            cluster.push(i);
        } else {
            flush_title(&mut first_title, current_base.as_deref(), &cluster, metas);
            cluster.clear();
            cluster.push(i);
            current_base = Some(base);
        }
    }
    flush_title(&mut first_title, current_base.as_deref(), &cluster, metas);

    first_title.filter(|t| !t.is_empty())
}

fn flush_title(
    first_title: &mut Option<String>,
    base: Option<&str>,
    cluster: &[usize],
    metas: &[TokenMeta],
) {
    if first_title.is_some() || base != Some("<title>") || cluster.is_empty() {
        return;
    }
    let text = cluster_text(cluster, metas);
    if !text.is_empty() {
        *first_title = Some(clean_title(&text));
    }
}

/// Rebuild the cluster text with layout spacing; a hyphen that ends a line is
/// dropped and the next line joins directly (GROBID dehyphenization).
fn cluster_text(cluster: &[usize], metas: &[TokenMeta]) -> String {
    let mut out = String::new();
    let mut pending_join = false;
    for (k, &idx) in cluster.iter().enumerate() {
        let meta = &metas[idx];
        let prev = if k == 0 { None } else { Some(&metas[cluster[k - 1]]) };
        let next = cluster.get(k + 1).map(|&n| &metas[n]);
        let line_break = prev
            .map(|p| p.block != meta.block || p.line != meta.line)
            .unwrap_or(false);
        let hyphen_at_line_end = meta.text == "-"
            && next
                .map(|n| n.block != meta.block || n.line != meta.line)
                .unwrap_or(false);
        if hyphen_at_line_end {
            pending_join = true;
            continue;
        }
        let need_space = if pending_join || out.is_empty() {
            false
        } else if meta.space_before {
            true
        } else if line_break {
            // Chinese lines wrap without spaces; Latin words need one.
            !(prev.map(|p| is_cjk_text(&p.text)).unwrap_or(false) && is_cjk_text(&meta.text))
        } else {
            false
        };
        if need_space {
            out.push(' ');
        }
        out.push_str(&meta.text);
        pending_join = false;
    }
    out
}

fn extend_multiline_title(title: Option<String>, blocks: &[extract::Block]) -> Option<String> {
    let mut title = title?;
    let mut lines: Vec<&extract::Line> = blocks.iter().flat_map(|b| b.lines.iter()).collect();
    lines.sort_by(|a, b| {
        b.top
            .partial_cmp(&a.top)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.left.partial_cmp(&b.left).unwrap_or(std::cmp::Ordering::Equal))
    });
    let Some(i) = lines
        .iter()
        .position(|line| line_text(line).trim() == title.trim())
    else {
        return Some(title);
    };
    let fs = lines[i].font_size;
    if !lines[i].tokens.iter().any(|t| t.bold) {
        return Some(title);
    }
    let mut last_top = lines[i].top;
    let title_top = lines[i].top;
    let mut extra = Vec::new();
    for line in lines.iter().skip(i + 1) {
        if line.top < title_top - fs * 4.0 {
            break;
        }
        let text = line_text(line);
        if text.trim().is_empty()
            || (line.font_size - fs).abs() > 0.6
            || !line.tokens.iter().any(|t| t.bold)
            || text.chars().next().is_some_and(|c| c.is_ascii_digit())
            || last_top - line.top > fs * 1.65
        {
            continue;
        }
        extra.push(text.trim().to_string());
        last_top = line.top;
    }
    if !extra.is_empty() {
        title.push(' ');
        title.push_str(&extra.join(" "));
    }
    Some(title)
}

fn clean_title(raw: &str) -> String {
    static SPLIT_LIGATURE: OnceLock<regex::Regex> = OnceLock::new();
    let normalized: String = raw
        .chars()
        .map(|c| match c {
            '\u{2010}' | '\u{2011}' => '-',
            c => c,
        })
        .collect();
    let lig = SPLIT_LIGATURE.get_or_init(|| {
        regex::Regex::new(r"([A-Za-z])(fi|fl|ff|ffi) ([a-z])").expect("split ligature")
    });
    let normalized = lig.replace_all(&normalized, "$1$2$3").to_string();
    let mut s = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    // Elsevier PDFs often place the journal name on the same extracted line
    // as the article title.
    for prefix in [
        "Journal of Power Sources ",
        "Journal of Energy Chemistry ",
        "Journal of Alloys and Compounds ",
        "Electrochimica Acta ",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim().to_string();
            break;
        }
    }
    if s.starts_with("Carbon ") && s.contains(':') {
        s = s["Carbon ".len()..].trim().to_string();
    }
    // GROBID strips a spurious leading "1" digit from titles.
    if s.len() > 2 && s.starts_with('1') && s.chars().nth(1).map(|c| c == ' ').unwrap_or(false) {
        s = s[1..].trim().to_string();
    }
    s.trim_matches(|c: char| c == '\u{200b}' || c.is_whitespace())
        .to_string()
}
