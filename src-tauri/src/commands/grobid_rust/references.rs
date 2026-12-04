//! Reference-section detection, entry segmentation, and field parsing.
//!
//! This replaces GROBID's reference service for the fields xDoc consumes.
//! It is intentionally deterministic: layout boundaries first, bibliographic
//! regexes second. The oracle harness measures field-level differences against
//! the JVM output so regressions are visible.

use std::sync::OnceLock;

use regex::Regex;

use super::doc::DocLine;
use crate::commands::grobid::{GrobidRefOutput, GrobidSectionOutput};

pub(crate) fn reference_start(lines: &[DocLine]) -> Option<usize> {
    if let Some(i) = lines.iter().position(|line| is_reference_heading(&line.text)) {
        return Some(i);
    }
    // Wiley/ACS PDFs often print the bibliography without a "References"
    // heading: the first entry is simply "[1] ...". Detect a run of numbered
    // entries so those papers do not lose the entire bibliography.
    find_numbered_reference_block(lines).map(|i| i.saturating_sub(1))
}

fn find_numbered_reference_block(lines: &[DocLine]) -> Option<usize> {
    static BRACKET: OnceLock<Regex> = OnceLock::new();
    let re = BRACKET.get_or_init(|| Regex::new(r"^\s*\[\s*(\d{1,3})\s*\]\s+\S").expect("bracket ref"));
    for (i, line) in lines.iter().enumerate() {
        let Some(c) = re.captures(&line.text) else { continue };
        if c.get(1).map(|m| m.as_str()) != Some("1") {
            continue;
        }
        let mut expected = 2u32;
        let mut seen = 1usize;
        for next in lines.iter().skip(i + 1).take(40) {
            if let Some(n) = re
                .captures(&next.text)
                .and_then(|c| c.get(1))
                .and_then(|m| m.as_str().parse::<u32>().ok())
            {
                if n == expected {
                    seen += 1;
                    expected += 1;
                    if seen >= 3 {
                        return Some(i);
                    }
                } else if n > expected {
                    break;
                }
            }
        }
    }
    None
}

fn is_reference_heading(text: &str) -> bool {
    let t = text
        .trim()
        .trim_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ':' || c.is_whitespace())
        .to_ascii_lowercase();
    let compact: String = t.chars().filter(|c| c.is_alphabetic()).collect();
    matches!(
        compact.as_str(),
        "references" | "reference" | "bibliography" | "workscited" | "literaturecited"
    ) || t.starts_with("references ")
        || t.starts_with("bibliography ")
}

fn is_back_matter_heading(text: &str) -> bool {
    let t = text.trim().to_ascii_lowercase();
    t.starts_with("appendix")
        || t.starts_with("supplementary information")
        || t.starts_with("acknowledg")
        || t.starts_with("author contribution")
        || t.starts_with("conflict of interest")
        || t.starts_with("about the author")
        || t.starts_with("附录")
        || t.starts_with("致谢")
}

pub(crate) fn extract_references(lines: &[DocLine]) -> (Vec<GrobidRefOutput>, bool) {
    let Some(start) = reference_start(lines) else {
        return (Vec::new(), true);
    };

    let end = lines.len();

    let body = &lines[start + 1..end];
    if body.is_empty() {
        return (Vec::new(), true);
    }
    let near_first = body
        .iter()
        .take(4)
        .position(|line| marker_number(line.text.trim()) == Some(1));
    let numbered_first = near_first.or_else(|| {
        body.iter()
            .enumerate()
            .filter(|(_, line)| marker_number(line.text.trim()) == Some(1))
            .max_by_key(|(_, line)| line.page)
            .map(|(i, _)| i)
    });
    let first_entry = numbered_first.unwrap_or_else(|| {
        body.iter()
            .enumerate()
            .filter(|(_, line)| {
                let text = line.text.trim();
                !text.is_empty() && (has_entry_marker(text) || is_marker_only(text))
            })
            .min_by(|(_, a), (_, b)| {
                a.page
                    .cmp(&b.page)
                    .then(b.top.partial_cmp(&a.top).unwrap_or(std::cmp::Ordering::Equal))
                    .then(a.left.partial_cmp(&b.left).unwrap_or(std::cmp::Ordering::Equal))
            })
            .map(|(i, _)| i)
            .unwrap_or(0)
    });
    let body = &body[first_entry..];
    if body.is_empty() {
        return (Vec::new(), true);
    }
    let anchor_page = body[0].page;
    let anchor_top = body[0].top;
    let anchor_left = body[0].left;
    let body: Vec<&DocLine> = body
        .iter()
        .filter(|line| {
            line.page != anchor_page
                || (line.left - anchor_left).abs() > 30.0
                || line.top <= anchor_top + 5.0 * line.font_size
        })
        .collect();
    if body.is_empty() {
        return (Vec::new(), true);
    }

    // PDFium sometimes emits all first lines of a reference page before all
    // continuation lines. Restore column-major, top-to-bottom order so each
    // continuation line follows its entry.
    let mut ordered: Vec<&DocLine> = body.clone();
    let mut xs: Vec<f32> = ordered.iter().map(|l| l.left).collect();
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut columns: Vec<f32> = Vec::new();
    for x in xs {
        if columns.last().map_or(true, |last| (x - *last).abs() > 30.0) {
            columns.push(x);
        }
    }
    ordered.sort_by(|a, b| {
        a.page.cmp(&b.page).then_with(|| {
            let col = |line: &DocLine| {
                columns
                    .iter()
                    .enumerate()
                    .min_by(|(_, x), (_, y)| {
                        (line.left - **x)
                            .abs()
                            .partial_cmp(&(line.left - **y).abs())
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|(i, _)| i)
                    .unwrap_or(0)
            };
            col(a).cmp(&col(b)).then_with(|| {
                b.top
                    .partial_cmp(&a.top)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
        })
    });

    let mut entries: Vec<Vec<DocLine>> = Vec::new();
    let mut current: Vec<DocLine> = Vec::new();
    let mut pending_markers: std::collections::VecDeque<String> = std::collections::VecDeque::new();

    for original in ordered.iter() {
        if original.is_empty() {
            continue;
        }
        let original_text = original.text.trim();
        if original_text.is_empty() {
            continue;
        }
        if is_marker_only(original_text) {
            pending_markers.push_back(original_text.to_string());
            continue;
        }
        let mut owned = (*original).clone();
        if let Some(marker) = pending_markers.pop_front() {
            owned.text = format!("{marker} {}", owned.text.trim());
        }
        let line = &owned;
        let text = line.text.trim();
        if text.is_empty() {
            continue;
        }
        let marker = has_entry_marker(text);
        let gap_new = current.last().is_some_and(|prev| {
            line.page == prev.page
                && line.top > prev.bottom
                && (line.top - prev.bottom) > 1.35 * line.font_size.max(prev.font_size)
                && prev.text.trim().ends_with('.')
                && starts_upper(text)
                && !text.to_ascii_lowercase().starts_with("and ")
        });
        let block_new = current.last().is_some_and(|prev| {
            line.page == prev.page
                && line.block != prev.block
                && current.len() >= 2
                && prev.text.trim().ends_with('.')
                && starts_upper(text)
                && !text.to_ascii_lowercase().starts_with("and ")
        });
        let author_new = current
            .last()
            .is_some_and(|prev| {
                ends_with_year(prev.text.trim())
                    && looks_like_author_start(text)
                    && !text.to_ascii_lowercase().starts_with("and ")
            });

        if marker || (current.is_empty() && !text.is_empty()) || gap_new || block_new || author_new {
            if !current.is_empty() {
                entries.push(std::mem::take(&mut current));
            }
        }
        current.push(line.clone());
    }
    if !current.is_empty() {
        entries.push(current);
    }

    let mut out = Vec::new();
    for entry in entries {
        let raw = entry
            .iter()
            .map(|l| l.text.trim())
            .collect::<Vec<_>>()
            .join(" ");
        let raw = clean_raw(&raw);
        if raw.len() < 12 || looks_like_heading_noise(&raw) || looks_like_reference_fragment(&raw) {
            continue;
        }
        out.push(parse_reference(&raw, out.len()));
        if out.len() >= 300 {
            break;
        }
    }
    (out, true)
}

fn clean_raw(raw: &str) -> String {
    static MARKER: OnceLock<Regex> = OnceLock::new();
    let re = MARKER.get_or_init(|| {
        Regex::new(r"^\s*(?:\[\s*\d{1,3}\s*\]|\(\s*\d{1,3}\s*\)|\d{1,3}[.)])\s*").expect("marker")
    });
    re.replace(raw.trim(), "").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn marker_number(text: &str) -> Option<u32> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^\s*(?:\[\s*(\d{1,3})\s*\]|\(\s*(\d{1,3})\s*\)|(\d{1,3})[.)])\s*")
            .expect("marker number")
    });
    let c = re.captures(text)?;
    (1..=3)
        .find_map(|i| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok()))
}

fn looks_like_reference_fragment(raw: &str) -> bool {
    let t = raw.trim();
    if t.starts_with('(') && t.len() < 100 && !t.contains(").") {
        return true;
    }
    if t.starts_with("10.") || (t.starts_with("1021/") && !t.contains(' ')) {
        return true;
    }
    let alpha_words = t
        .split_whitespace()
        .filter(|w| w.chars().any(|c| c.is_alphabetic()))
        .count();
    alpha_words <= 2
}

fn has_entry_marker(text: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^\s*(?:\[\s*\d{1,3}\s*\]|\(\s*\d{1,3}\s*\)|\d{1,3}[.)])(?:\s+|$)").expect("marker"));
    re.is_match(text)
}

fn is_marker_only(text: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^\s*(?:\[\s*\d{1,3}\s*\]|\(\s*\d{1,3}\s*\)|\d{1,3}[.)])\s*$").expect("marker only"));
    re.is_match(text)
}

fn starts_upper(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .map(|c| c.is_uppercase())
        .unwrap_or(false)
}

fn ends_with_year(text: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?:19|20)\d{2}[a-z]?\.?\s*$").expect("year ending")
    });
    re.is_match(text)
}

fn looks_like_author_start(text: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^[A-Z][A-Za-z'’\-]+,?\s+(?:[A-Z][a-z]|[A-Z]\.)").expect("author start")
    });
    re.is_match(text.trim())
}

fn looks_like_heading_noise(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    lower == "references"
        || lower == "bibliography"
        || lower.starts_with("downloaded from")
        || lower.starts_with("view publication stats")
}

/// Count numeric and author-year citation callouts in section text and record
/// the section titles where each reference is mentioned. Numeric markers are
/// resolved by bibliography order; author-year markers are resolved by surname
/// and year.
pub(crate) fn citation_contexts(
    sections: &[GrobidSectionOutput],
    refs: &[GrobidRefOutput],
) -> Vec<(u32, Vec<String>)> {
    static CIT: OnceLock<Regex> = OnceLock::new();
    static PAREN: OnceLock<Regex> = OnceLock::new();
    static AUTHOR_YEAR: OnceLock<Regex> = OnceLock::new();
    static NARRATIVE: OnceLock<Regex> = OnceLock::new();

    let re = CIT.get_or_init(|| Regex::new(r"\[([0-9][0-9\s,;–—-]*)\]").expect("citation marker"));
    let paren = PAREN.get_or_init(|| Regex::new(r"\(([^()]{3,180})\)").expect("citation paren"));
    let author_year = AUTHOR_YEAR.get_or_init(|| {
        Regex::new(
            r"(?i)^([A-Z][A-Za-z'\-]+)(?:\s+et\s+al\.?)?(?:\s*(?:&|and)\s*[A-Z][A-Za-z'\-]+)?\s*,?\s*((?:19|20)\d{2}[a-z]?)$",
        )
        .expect("author year")
    });
    let narrative = NARRATIVE.get_or_init(|| {
        Regex::new(
            r"(?i)\b([A-Z][A-Za-z'\-]+)(?:\s+et\s+al\.?)?\s*\(((?:19|20)\d{2}[a-z]?)\)",
        )
        .expect("narrative citation")
    });

    let mut counts = vec![0u32; refs.len()];
    let mut titles: Vec<Vec<String>> = vec![Vec::new(); refs.len()];
    let keys: Vec<(String, String)> = refs.iter().map(ref_key).collect();

    for section in sections {
        let section_title = section
            .title
            .clone()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| "正文".to_string());

        for capture in re.captures_iter(&section.content) {
            let inner = capture.get(1).map(|m| m.as_str()).unwrap_or("");
            for part in inner.split([',', ';']) {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let (start, end) = if let Some((a, b)) = part.split_once(['-', '–', '—']) {
                    match (a.trim().parse::<usize>(), b.trim().parse::<usize>()) {
                        (Ok(a), Ok(b)) if a <= b && b - a <= 30 => (a, b),
                        _ => continue,
                    }
                } else {
                    match part.parse::<usize>() {
                        Ok(n) => (n, n),
                        Err(_) => continue,
                    }
                };
                for number in start..=end {
                    if number == 0 || number > refs.len() {
                        continue;
                    }
                    add_hit(&mut counts, &mut titles, number - 1, &section_title);
                }
            }
        }

        for capture in paren.captures_iter(&section.content) {
            let inner = capture.get(1).map(|m| m.as_str()).unwrap_or("");
            for part in inner.split(';') {
                if let Some(c) = author_year.captures(part.trim()) {
                    let surname = c.get(1).map(|m| m.as_str()).unwrap_or("");
                    let year = c.get(2).map(|m| m.as_str()).unwrap_or("");
                    match_author_year(&keys, surname, year)
                        .into_iter()
                        .for_each(|index| add_hit(&mut counts, &mut titles, index, &section_title));
                }
            }
        }

        for capture in narrative.captures_iter(&section.content) {
            let surname = capture.get(1).map(|m| m.as_str()).unwrap_or("");
            let year = capture.get(2).map(|m| m.as_str()).unwrap_or("");
            match_author_year(&keys, surname, year)
                .into_iter()
                .for_each(|index| add_hit(&mut counts, &mut titles, index, &section_title));
        }
    }

    counts.into_iter().zip(titles).collect()
}

fn add_hit(counts: &mut [u32], titles: &mut [Vec<String>], index: usize, title: &str) {
    counts[index] = counts[index].saturating_add(1);
    if !titles[index].iter().any(|t| t == title) {
        titles[index].push(title.to_string());
    }
}

fn ref_key(reference: &GrobidRefOutput) -> (String, String) {
    let surname = reference
        .authors
        .first()
        .map(|a| surname_key(a))
        .unwrap_or_default();
    let year = reference
        .year
        .as_deref()
        .unwrap_or("")
        .trim_end_matches(|c: char| c.is_ascii_alphabetic())
        .to_string();
    (surname, year)
}

fn surname_key(author: &str) -> String {
    let part = author.split(',').next().unwrap_or(author).trim();
    let token = if part.split_whitespace().count() <= 1 {
        part
    } else {
        part.split_whitespace().last().unwrap_or(part)
    };
    token
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn match_author_year(keys: &[(String, String)], surname: &str, year: &str) -> Option<usize> {
    let surname = surname_key(surname);
    let year = year.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    if surname.is_empty() || year.is_empty() {
        return None;
    }
    keys.iter()
        .position(|(key_surname, key_year)| key_surname == &surname && key_year == year)
}

pub(crate) fn reparse_reference(raw: &str, index: usize) -> GrobidRefOutput {
    parse_reference(raw, index)
}

fn parse_reference(raw: &str, index: usize) -> GrobidRefOutput {
    let doi = find_doi(raw);
    let year = find_year(raw);
    let authors = parse_authors(raw, year.as_deref());
    let title = parse_title(raw, authors.as_slice(), year.as_deref());
    let venue = parse_venue(raw, title.as_deref());
    let (volume, issue, pages) = parse_volume_issue_pages(raw);
    let publisher = parse_publisher(raw);
    let pmid = find_pmid(raw);
    let arxiv = find_arxiv(raw);
    let url = find_url(raw).filter(|value| !(doi.is_some() && value.contains("doi.org")));
    let editor = find_editor(raw);
    let institution = find_institution(raw);
    let patent_number = find_patent(raw);

    GrobidRefOutput {
        id: Some(format!("ref_{}", index + 1)),
        title,
        authors,
        year: year.clone(),
        month: None,
        day: None,
        date_raw: year.clone(),
        venue,
        volume,
        issue,
        pages,
        publisher,
        doi,
        raw: Some(raw.to_string()),
        pmid,
        arxiv,
        url,
        editor,
        institution,
        patent_number,
        citation_count: 0,
        cited_by: Vec::new(),
        crossref_journal: None,
        crossref_abstract: None,
        crossref_doi: None,
        crossref_url: None,
        crossref_authors: None,
        crossref_date: None,
        ranking: None,
    }
}

fn find_doi(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)\b10\.\d{4,9}/[-._;()/:A-Za-z0-9]+").expect("doi")
    });
    re.find_iter(text)
        .map(|m| {
            m.as_str()
                .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ')' | ']' | '}'))
                .to_string()
        })
        .find(|s| s.len() > 8)
}

fn find_pmid(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)\bPMID:?\s*(\d{1,9})\b").expect("pmid"));
    re.captures(text)
        .and_then(|c| c.get(1).map(|m| m.as_str().to_string()))
}

fn find_arxiv(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)(?:arxiv[:\s]*|arxiv\.org/(?:abs|pdf)/)(\d{4}\.\d{4,5}(?:v\d+)?)")
            .expect("arxiv")
    });
    re.captures(text)
        .and_then(|c| c.get(1).map(|m| m.as_str().to_string()))
}

fn find_url(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r#"https?://[^\s<>"']+"#).expect("url"));
    re.find(text).and_then(|m| {
        let value = m
            .as_str()
            .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ')' | ']' | '}'));
        let lower = value.to_ascii_lowercase();
        let plausible = value.len() >= 12
            && !lower.contains("//doi.")
            && !lower.ends_with('-');
        plausible.then(|| value.to_string())
    })
}

fn find_editor(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)(?:edited by|editors?:?)\s+([A-Z][^;]{2,120}?)(?:\.\s|$)")
            .expect("editor")
    });
    re.captures(text)
        .and_then(|c| c.get(1).map(|m| m.as_str().trim().to_string()))
}

fn find_institution(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)(?:ph\.?d\.?\s+thesis|doctoral thesis|master'?s thesis|dissertation)[,;:\s]+([^.;]{3,160})")
            .expect("institution")
    });
    re.captures(text)
        .and_then(|c| c.get(1).map(|m| m.as_str().trim().to_string()))
}

fn find_patent(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"(?i)\b(?:(US|EP|WO|CN|JP|KR|DE|FR|GB)\s+)?patent[^.;]{0,30}?\b((?:[A-Z]{2}\s?)?[\d,]{6,18}(?:[/-]\d{1,7})?(?:\s?[A-Z]\d?)?)",
        )
        .expect("patent number")
    });
    re.captures(text).and_then(|c| {
        let country = c.get(1).map(|m| m.as_str()).unwrap_or("");
        let number = c.get(2)?.as_str().replace(',', "");
        let number = number.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(if country.is_empty() {
            number
        } else {
            format!("{country} {number}")
        })
    })
}

fn find_year(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"\b(?:19|20)\d{2}\b").expect("year"));
    re.find(text).map(|m| m.as_str().to_string())
}

fn trim_name_word(word: &str) -> &str {
    word.trim_matches(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '.' | ',' | ';' | ':' | '(' | ')' | '[' | ']' | '"' | '\''
            )
    })
}

fn is_explicit_initial(word: &str) -> bool {
    let candidate = word.trim_matches(|c: char| {
        c.is_whitespace()
            || matches!(c, ',' | ';' | ':' | '(' | ')' | '[' | ']' | '"' | '\'')
    });
    let letters: String = candidate.chars().filter(|c| c.is_alphabetic()).collect();
    !letters.is_empty()
        && letters.chars().count() <= 3
        && letters.chars().all(|c| c.is_uppercase())
        && (candidate.contains('.') || candidate.contains('-'))
}

fn is_name_word(word: &str) -> bool {
    let candidate = trim_name_word(word);
    if candidate.is_empty() {
        return false;
    }
    if is_explicit_initial(word) {
        return true;
    }
    let lower = candidate.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "van" | "von" | "de" | "der" | "del" | "della" | "da" | "di" | "le" | "la" | "du"
            | "st" | "jr" | "sr" | "ii" | "iii"
    ) {
        return true;
    }
    candidate.chars().next().is_some_and(|c| c.is_uppercase())
        && candidate
            .chars()
            .all(|c| c.is_alphabetic() || matches!(c, '-' | '\'' | '’'))
}

fn is_lower_name_word(word: &str) -> bool {
    let candidate = trim_name_word(word);
    !candidate.is_empty()
        && candidate.chars().next().is_some_and(|c| c.is_lowercase())
        && candidate
            .chars()
            .all(|c| c.is_alphabetic() || matches!(c, '-' | '\'' | '’'))
}

fn strip_author_connector(value: &str) -> &str {
    let value = value.trim();
    let lower = value.to_ascii_lowercase();
    if lower.starts_with("and ") {
        value[4..].trim()
    } else if lower.starts_with("& ") {
        value[2..].trim()
    } else {
        value
    }
}

fn looks_like_author_chunk(chunk: &str) -> bool {
    let chunk = strip_author_connector(chunk);
    let words: Vec<&str> = chunk.split_whitespace().collect();
    if words.is_empty() || words.len() > 5 {
        return false;
    }
    if words
        .iter()
        .any(|word| word.chars().any(|c| c.is_ascii_digit()))
    {
        return false;
    }

    let has_initial = words.iter().any(|word| is_explicit_initial(word));
    let mut seen_initial = false;
    for word in &words {
        if is_explicit_initial(word) {
            seen_initial = true;
            continue;
        }
        if is_name_word(word) {
            continue;
        }
        // PDF text occasionally lowercases a surname ("F. kong"). Once an
        // explicit initial has appeared, allow that within the same chunk.
        if seen_initial && is_lower_name_word(word) {
            continue;
        }
        return false;
    }
    has_initial || words.len() == 2
}

fn is_single_surname(chunk: &str) -> bool {
    let chunk = trim_name_word(strip_author_connector(chunk));
    let mut words = chunk.split_whitespace();
    let Some(word) = words.next() else {
        return false;
    };
    if words.next().is_some() {
        return false;
    }
    word.chars().next().is_some_and(|c| c.is_uppercase())
        && word
            .chars()
            .all(|c| c.is_alphabetic() || matches!(c, '-' | '\'' | '’'))
}

fn clean_author(chunk: &str) -> String {
    strip_author_connector(chunk)
        .trim_matches(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .to_string()
}

fn is_et_al_chunk(chunk: &str) -> bool {
    chunk
        .trim()
        .trim_matches(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == '.')
        .eq_ignore_ascii_case("et al")
}

fn strip_et_al_suffix(chunk: &str) -> Option<&str> {
    let lower = chunk.to_ascii_lowercase();
    let marker = lower.rfind(" et al")?;
    let before = chunk[..marker].trim();
    if before.is_empty() {
        None
    } else {
        Some(before)
    }
}

fn strip_et_al_edges(raw: &str) -> (String, bool) {
    let mut value = raw.trim().to_string();
    let mut found = false;
    loop {
        let lower = value.to_ascii_lowercase();
        let prefix_len = if lower.starts_with("et al.") {
            Some(6)
        } else if lower.starts_with("et al") {
            Some(5)
        } else {
            None
        };
        if let Some(len) = prefix_len {
            value = value[len..]
                .trim_start_matches(|c: char| c == ',' || c == '.' || c == ';' || c.is_whitespace())
                .to_string();
            found = true;
            continue;
        }
        break;
    }
    loop {
        let lower = value.to_ascii_lowercase();
        let suffix_len = if lower.ends_with("et al.") {
            Some(6)
        } else if lower.ends_with("et al") {
            Some(5)
        } else {
            None
        };
        if let Some(len) = suffix_len {
            value = value[..value.len() - len]
                .trim_end_matches(|c: char| c == ',' || c == '.' || c == ';' || c.is_whitespace())
                .to_string();
            found = true;
            continue;
        }
        break;
    }
    (value, found)
}

/// Split the leading author list from the title. The old implementation cut
/// on ". ", which breaks multi-initial names such as "S.X. Dou" and leaves
/// the last author glued to the title. Commas are a much safer boundary for
/// the reference styles produced by Elsevier, ACS, Wiley, and Springer.
fn split_author_prefix(raw: &str) -> (Vec<String>, usize) {
    let chunks: Vec<&str> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let mut authors: Vec<String> = Vec::new();
    let mut index = 0;
    while index < chunks.len() {
        let chunk = chunks[index];
        if is_et_al_chunk(chunk) {
            index += 1;
            continue;
        }
        // "Smith, et al." is an author followed by the abbreviation, not a
        // title that starts with "et al.".
        if index + 1 < chunks.len()
            && is_single_surname(chunk)
            && is_et_al_chunk(chunks[index + 1])
        {
            authors.push(clean_author(chunk));
            index += 2;
            continue;
        }
        if looks_like_author_chunk(chunk) {
            let author = clean_author(chunk);
            if !author.is_empty() {
                authors.push(author);
            }
            index += 1;
            continue;
        }
        if let Some(author) = strip_et_al_suffix(chunk) {
            if looks_like_author_chunk(author) || is_single_surname(author) {
                authors.push(clean_author(author));
                index += 1;
                continue;
            }
        }
        // "Smith, J." is two comma chunks but one author.
        if index + 1 < chunks.len()
            && is_single_surname(chunk)
            && is_explicit_initial(chunks[index + 1])
        {
            authors.push(format!(
                "{}, {}",
                clean_author(chunk),
                clean_author(chunks[index + 1])
            ));
            index += 2;
            continue;
        }
        break;
    }
    (authors, index)
}

fn parse_authors(raw: &str, _year: Option<&str>) -> Vec<String> {
    split_author_prefix(raw).0
}

fn raw_chunks(raw: &str) -> Vec<&str> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

fn is_url_chunk(chunk: &str) -> bool {
    let lower = chunk.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("doi:")
        || lower.starts_with("10.")
}

fn is_venue_chunk(chunk: &str) -> bool {
    static YEAR: OnceLock<Regex> = OnceLock::new();
    static VOLUME_YEAR: OnceLock<Regex> = OnceLock::new();
    static TITLE_VOLUME: OnceLock<Regex> = OnceLock::new();

    let lower = chunk.to_ascii_lowercase();
    if lower.starts_with("in:") || is_venue_like(chunk) {
        return true;
    }

    let year = YEAR.get_or_init(|| Regex::new(r"\b(?:19|20)\d{2}\b").expect("venue year"));
    if !year.is_match(chunk) {
        return false;
    }

    let volume_year = VOLUME_YEAR
        .get_or_init(|| Regex::new(r"\b\d{1,4}\s*\((?:19|20)\d{2}\)").expect("volume year"));
    if volume_year.is_match(chunk) {
        return true;
    }
    if lower.contains("vol.") || lower.contains("pp.") {
        return true;
    }

    let period_tokens = chunk
        .split_whitespace()
        .filter(|word| word.ends_with('.'))
        .count();
    if period_tokens >= 2 {
        return true;
    }

    TITLE_VOLUME
        .get_or_init(|| {
            Regex::new(r"^[A-Z][A-Za-z&.\- ]{2,60}\s+\d{1,4}\s*\(").expect("title volume")
        })
        .is_match(chunk)
}

fn parse_title(raw: &str, _authors: &[String], _year: Option<&str>) -> Option<String> {
    static QUOTED: OnceLock<Regex> = OnceLock::new();
    let quoted = QUOTED.get_or_init(|| {
        Regex::new(r#"[“"](.{6,300}?)[”"]"#).expect("quoted title")
    });
    if let Some(c) = quoted.captures(raw) {
        let t = clean_title(c.get(1).map(|m| m.as_str()).unwrap_or(""));
        if !t.is_empty() {
            return Some(t);
        }
    }

    let chunks = raw_chunks(raw);
    let (_, start) = split_author_prefix(raw);
    if start >= chunks.len() {
        return None;
    }

    let mut end = start;
    while end < chunks.len() {
        if is_url_chunk(chunks[end]) {
            break;
        }
        // Always take at least one chunk as the title. A later chunk that
        // looks like a journal + volume/year marks the start of the venue.
        if end > start && is_venue_chunk(chunks[end]) {
            break;
        }
        end += 1;
    }

    let title = clean_title(&chunks[start..end].join(", "));
    let (title, had_et_al) = strip_et_al_edges(&title);
    if had_et_al
        && (looks_like_author_chunk(&title) || is_single_surname(&title))
    {
        return None;
    }
    let length = title.chars().count();
    if (4..=300).contains(&length) {
        Some(title)
    } else {
        None
    }
}

fn clean_title(raw: &str) -> String {
    raw.trim()
        .trim_matches(|c: char| {
            matches!(c, '"' | '\'' | '“' | '”' | '‘' | '’' | ',' | '.' | ':' | ';')
                || c.is_whitespace()
        })
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_venue_like(text: &str) -> bool {
    let l = text.to_ascii_lowercase();
    l.starts_with("in:")
        || l.contains("proceedings")
        || l.contains("conference")
        || l.contains("symposium")
        || l.contains("workshop")
        || l.contains("journal")
        || l.contains("transactions")
        || l.contains("publishing")
        || l.contains("press")
        || l.contains("springer")
        || l.contains("elsevier")
        || l.contains("ieee")
        || l.contains("acm")
        || l.contains("arxiv")
}

fn clean_venue(raw: &str) -> Option<String> {
    static VOLUME_CUT: OnceLock<Regex> = OnceLock::new();

    let mut value = raw.trim();
    if value.to_ascii_lowercase().starts_with("in:") {
        value = value[3..].trim();
    }
    let cut = VOLUME_CUT.get_or_init(|| {
        Regex::new(r"\s+\d{1,4}\s*\(").expect("venue volume cut")
    });
    if let Some(found) = cut.find(value) {
        value = value[..found.start()].trim();
    }
    let value = value.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, ',' | '.' | ';' | ':')
    });
    let length = value.chars().count();
    if (3..=200).contains(&length) {
        Some(value.to_string())
    } else {
        None
    }
}

fn parse_venue(raw: &str, title: Option<&str>) -> Option<String> {
    let chunks = raw_chunks(raw);
    let (_, start) = split_author_prefix(raw);
    for chunk in chunks.iter().skip(start) {
        if is_url_chunk(chunk) {
            continue;
        }
        if !is_venue_chunk(chunk) {
            continue;
        }
        if title.is_some_and(|t| chunk.contains(t) || t.contains(*chunk)) {
            continue;
        }
        if let Some(venue) = clean_venue(chunk) {
            return Some(venue);
        }
    }
    None
}

fn parse_volume_issue_pages(raw: &str) -> (Option<String>, Option<String>, Option<String>) {
    static VIP: OnceLock<Regex> = OnceLock::new();
    static VOL: OnceLock<Regex> = OnceLock::new();
    static ISSUE: OnceLock<Regex> = OnceLock::new();
    static PAGES: OnceLock<Regex> = OnceLock::new();
    let vip = VIP.get_or_init(|| {
        Regex::new(r"\b(\d{1,4})\s*\((\d{1,3})\)\s*[,:]?\s*(\d{1,6}\s*[-–]\s*\d{1,6})").expect("vip")
    });
    let vol = VOL.get_or_init(|| Regex::new(r"(?i)\bvol(?:ume)?\.?\s*(\d{1,4})").expect("vol"));
    let issue = ISSUE.get_or_init(|| Regex::new(r"(?i)\b(?:no|issue)\.?\s*(\d{1,3})").expect("issue"));
    let pages = PAGES.get_or_init(|| Regex::new(r"(?i)\bpp?\.?\s*(\d{1,6}\s*[-–]\s*\d{1,6})").expect("pages"));

    if let Some(c) = vip.captures(raw) {
        return (
            Some(c[1].to_string()),
            Some(c[2].to_string()),
            Some(c[3].replace(' ', "").replace('–', "-")),
        );
    }
    (
        vol.captures(raw).map(|c| c[1].to_string()),
        issue.captures(raw).map(|c| c[1].to_string()),
        pages
            .captures(raw)
            .map(|c| c[1].replace(' ', "").replace('–', "-")),
    )
}

fn parse_publisher(raw: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)\b(Elsevier|Springer|IEEE|ACM|Wiley|Taylor\s*&\s*Francis|SAGE|Nature|Science|AAAS|MDPI|Frontiers|Cambridge University Press|Oxford University Press)\b")
            .expect("publisher")
    });
    re.find(raw).map(|m| m.as_str().to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        citation_contexts, find_arxiv, find_editor, find_institution, find_patent, find_pmid,
        find_url, parse_reference,
    };
    use crate::commands::grobid::{GrobidRefOutput, GrobidSectionOutput};

    fn section(title: &str, content: &str) -> GrobidSectionOutput {
        GrobidSectionOutput {
            title: Some(title.to_string()),
            level: 1,
            content: content.to_string(),
        }
    }

    fn reference(id: usize, author: &str, year: &str) -> GrobidRefOutput {
        GrobidRefOutput {
            id: Some(format!("ref_{id}")),
            title: None,
            authors: vec![author.to_string()],
            year: Some(year.to_string()),
            month: None,
            day: None,
            date_raw: None,
            venue: None,
            volume: None,
            issue: None,
            pages: None,
            publisher: None,
            doi: None,
            raw: None,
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
        }
    }

    #[test]
    fn maps_numeric_citation_ranges_to_references() {
        let sections = vec![
            section("Introduction", "See [1,2-4] and [2]."),
            section("Results", "Again [1]."),
        ];
        let refs = (1..=5)
            .map(|i| reference(i, "Smith", "2020"))
            .collect::<Vec<_>>();
        let counts = citation_contexts(&sections, &refs);
        assert_eq!(counts[0].0, 2);
        assert_eq!(counts[1].0, 2);
        assert_eq!(counts[2].0, 1);
        assert_eq!(counts[3].0, 1);
        assert_eq!(counts[4].0, 0);
        assert_eq!(counts[0].1, vec!["Introduction", "Results"]);
    }

    #[test]
    fn maps_author_year_citations_to_references() {
        let sections = vec![section(
            "Introduction",
            "Earlier work (Jones et al., 2019; Smith & Lee, 2020) and Smith (2020).",
        )];
        let refs = vec![
            reference(1, "Jones, A.", "2019"),
            reference(2, "J. Smith", "2020"),
        ];
        let counts = citation_contexts(&sections, &refs);
        assert_eq!(counts[0].0, 1);
        assert_eq!(counts[1].0, 2);
    }

    #[test]
    fn extracts_reference_identifiers() {
        let raw = "J. Doe, Nat. Mater. 12, 34 (2020). PMID: 12345678. \
                   arXiv: 2101.12345v2. https://example.org/paper.pdf. \
                   Edited by A. Smith. PhD thesis, Massachusetts Institute of Technology. \
                   US Patent 9,123,456 B2.";
        assert_eq!(find_pmid(raw).as_deref(), Some("12345678"));
        assert_eq!(find_arxiv(raw).as_deref(), Some("2101.12345v2"));
        assert_eq!(find_url(raw).as_deref(), Some("https://example.org/paper.pdf"));
        assert_eq!(find_editor(raw).as_deref(), Some("A. Smith"));
        assert_eq!(
            find_institution(raw).as_deref(),
            Some("Massachusetts Institute of Technology")
        );
        assert_eq!(find_patent(raw).as_deref(), Some("US 9123456 B2"));

        let parsed = parse_reference(raw, 0);
        assert_eq!(parsed.pmid.as_deref(), Some("12345678"));
        assert_eq!(parsed.arxiv.as_deref(), Some("2101.12345v2"));
        assert_eq!(parsed.url.as_deref(), Some("https://example.org/paper.pdf"));
        assert_eq!(parsed.editor.as_deref(), Some("A. Smith"));
        assert_eq!(
            parsed.institution.as_deref(),
            Some("Massachusetts Institute of Technology")
        );
        assert_eq!(parsed.patent_number.as_deref(), Some("US 9123456 B2"));
    }

    #[test]
    fn splits_authors_before_title_with_multi_initials() {
        let raw = "P. Li, G. Zhao, X. Zheng, X. Xu, C. Yao, W. Sun, S.X. Dou, \
                   Recent progress on silicon-based anode materials for practical \
                   lithium-ion battery applications, Energy Storage Mater. 15 (2018) \
                   422–446, https://doi.org/10.1016/j.ensm.2018.07.014.";
        let parsed = parse_reference(raw, 0);
        assert_eq!(parsed.authors.len(), 7);
        assert_eq!(parsed.authors.last().map(String::as_str), Some("S.X. Dou"));
        assert_eq!(
            parsed.title.as_deref(),
            Some("Recent progress on silicon-based anode materials for practical lithium-ion battery applications")
        );
        assert_eq!(parsed.venue.as_deref(), Some("Energy Storage Mater"));
    }

    #[test]
    fn keeps_commas_and_lowercase_surname_in_reference() {
        let raw = "F. kong, Y. Zhou, Q. Li, G. Diao, Si@ porous carbon fiber fabricated \
                   via wet spinning as a high-performance anode material for lithium-ion \
                   battery, Vacuum 227 (2024) 113412, https://doi.org/10.1016/j.vacuum.2024.113412.";
        let parsed = parse_reference(raw, 0);
        assert_eq!(parsed.authors.first().map(String::as_str), Some("F. kong"));
        assert_eq!(
            parsed.title.as_deref(),
            Some("Si@ porous carbon fiber fabricated via wet spinning as a high-performance anode material for lithium-ion battery")
        );
        assert_eq!(parsed.venue.as_deref(), Some("Vacuum"));
    }

    #[test]
    fn recovers_title_when_old_parser_returned_volume() {
        let raw = "Z. Xiao, C. Lei, C. Yu, X. Chen, Z. Zhu, H. Jiang, F. Wei, \
                   Si@Si3N4@C composite with egg-like structure as high-performance \
                   anode material for lithium ion batteries, Energy Storage Mater. 24 \
                   (2020) 565–573, https://doi.org/10.1016/j.ensm.2019.06.031.";
        let parsed = parse_reference(raw, 0);
        assert_eq!(
            parsed.title.as_deref(),
            Some("Si@Si3N4@C composite with egg-like structure as high-performance anode material for lithium ion batteries")
        );
        assert_eq!(parsed.venue.as_deref(), Some("Energy Storage Mater"));
    }

    #[test]
    fn drops_et_al_from_reference_title() {
        let raw = "A. Ramar, M. Sakthivel, F.-M. Wang, et al., Super microporous \
                   sulfur-doped hard carbon synthesized from a π-stacked \
                   polybenzo[c]thiophene boosting reversible lithium-ion insertion at \
                   room temperature, Carbon 213 (2023).";
        let parsed = parse_reference(raw, 0);
        assert_eq!(
            parsed.title.as_deref(),
            Some("Super microporous sulfur-doped hard carbon synthesized from a π-stacked polybenzo[c]thiophene boosting reversible lithium-ion insertion at room temperature")
        );
        assert_eq!(parsed.authors.len(), 3);
    }

    #[test]
    fn does_not_use_et_al_author_suffix_as_title() {
        let raw = "P.P. Prosini et al. / Solid State Ionics 269 (2015) 93–97";
        let parsed = parse_reference(raw, 0);
        assert!(parsed.title.is_none());
        assert_eq!(parsed.authors.first().map(String::as_str), Some("P.P. Prosini"));
    }

    #[test]
    fn finds_arxiv_url_form() {
        assert_eq!(
            find_arxiv("Available at https://arxiv.org/abs/2401.01234.").as_deref(),
            Some("2401.01234")
        );
    }
}
