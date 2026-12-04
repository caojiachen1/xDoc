//! Back-matter extraction: funding, acknowledgements, licence, data
//! availability and related statements. These are separate TEI constructs in
//! GROBID; xDoc keeps them as small metadata fields instead of generic
//! sections so the reader can show them without guessing from headings.

use std::sync::OnceLock;

use regex::Regex;

use super::doc::DocLine;
use crate::commands::grobid::GrobidFundingOutput;

#[derive(Default)]
pub(crate) struct BackMatter {
    pub funding: Vec<GrobidFundingOutput>,
    pub acknowledgements: Option<String>,
    pub license: Option<String>,
    pub data_availability: Option<String>,
    pub author_contributions: Option<String>,
    pub conflicts: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Funding,
    Acknowledgements,
    License,
    Data,
    Contributions,
    Conflicts,
}

pub(crate) fn extract_back_matter(lines: &[DocLine], end: usize, body_font: f32) -> BackMatter {
    let end = end.min(lines.len());
    let mut out = BackMatter::default();
    let mut current: Option<Kind> = None;
    let mut buffer = String::new();
    let mut anchor_left: Option<f32> = None;

    for line in &lines[..end] {
        let text = line.text.trim();
        if let Some((kind, rest)) = heading_kind(line, body_font) {
            flush(&mut out, current, &mut buffer);
            current = Some(kind);
            anchor_left = Some(line.left);
            if !rest.is_empty() {
                buffer.push_str(&rest);
            }
            continue;
        }
        if current.is_some() && is_section_break(text) {
            flush(&mut out, current, &mut buffer);
            current = None;
            anchor_left = None;
            continue;
        }
        if current.is_some()
            && anchor_left
                .map(|left| (line.left - left).abs() > 50.0)
                .unwrap_or(false)
        {
            flush(&mut out, current, &mut buffer);
            current = None;
            anchor_left = None;
            continue;
        }
        if current.is_some() {
            if current == Some(Kind::Conflicts) && buffer.trim_end().ends_with('.') {
                flush(&mut out, current, &mut buffer);
                current = None;
                anchor_left = None;
                continue;
            }
            if !buffer.is_empty() {
                buffer.push(' ');
            }
            buffer.push_str(text);
        }
    }
    flush(&mut out, current, &mut buffer);

    if out.funding.is_empty() {
        let source = out
            .acknowledgements
            .as_deref()
            .filter(|text| has_funding_cue(text))
            .map(str::to_string)
            .or_else(|| find_funding_statement(&lines[..end]));
        if let Some(statement) = source {
            out.funding.push(parse_funding(&statement));
        }
    }
    if out.license.is_none() {
        out.license = find_license(&lines[..end]);
    }
    out
}

fn flush(out: &mut BackMatter, kind: Option<Kind>, buffer: &mut String) {
    let text = cut_inline_notes(&clean_join(buffer));
    buffer.clear();
    let Some(kind) = kind else { return };
    if text.is_empty() {
        return;
    }
    match kind {
        Kind::Funding => out.funding.push(parse_funding(&text)),
        Kind::Acknowledgements => out.acknowledgements = Some(text),
        Kind::License => out.license = Some(text),
        Kind::Data => out.data_availability = Some(text),
        Kind::Contributions => out.author_contributions = Some(text),
        Kind::Conflicts => {
            let lower = text.to_ascii_lowercase();
            if lower.contains("conflict")
                || lower.contains("competing")
                || lower.contains("declare")
                || lower.contains("interest")
            {
                out.conflicts = Some(text);
            }
        }
    }
}

fn cut_inline_notes(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    for marker in ["notes and references", "notes & references", "references and notes"] {
        if let Some(index) = lower.find(marker) {
            if index > 20 {
                return text[..index]
                    .trim_end_matches(|c: char| c == ' ' || c == '-' || c == ':')
                    .to_string();
            }
        }
    }
    text.to_string()
}

fn clean_join(raw: &str) -> String {
    let mut out = String::new();
    for word in raw.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out.trim_matches(|c: char| c == ':' || c == '-' || c.is_whitespace()).to_string()
}

fn normalized(text: &str) -> String {
    heading_text(text)
        .trim_matches(|c: char| c == ':' || c == '.' || c.is_whitespace())
        .to_ascii_lowercase()
}

/// Strip leading section numbers and decorative glyphs (■, ●, etc.).
fn heading_text(text: &str) -> &str {
    let mut value = text.trim();
    loop {
        let before = value;
        value = value.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c.is_whitespace());
        value = value.trim_start_matches(|c: char| !c.is_alphanumeric());
        if value.len() == before.len() {
            break;
        }
    }
    value
}

fn heading_kind(line: &DocLine, body_font: f32) -> Option<(Kind, String)> {
    let text = line.text.trim();
    let lower = normalized(text);
    let (kind, prefixes): (Kind, &[&str]) = if lower.starts_with("acknowledg") || lower == "致谢" {
        (Kind::Acknowledgements, &["acknowledgements", "acknowledgments", "致谢"])
    } else if lower.starts_with("funding")
        || lower.starts_with("financial support")
        || lower.starts_with("funding information")
        || lower.starts_with("资助")
    {
        (Kind::Funding, &["funding information", "financial support", "funding", "资助"])
    } else if lower.starts_with("data availability")
        || lower.starts_with("availability of data")
        || lower.starts_with("data and code availability")
        || lower.starts_with("数据可用性")
    {
        (
            Kind::Data,
            &[
                "data and code availability",
                "data availability statement",
                "data availability",
                "availability of data",
                "数据可用性",
            ],
        )
    } else if lower == "license"
        || lower == "licence"
        || lower == "licensing"
        || lower.starts_with("license:")
        || lower.starts_with("licence:")
        || lower.starts_with("creative commons")
    {
        (Kind::License, &["license", "licence", "licensing", "creative commons"])
    } else if lower.starts_with("author contribution")
        || lower.starts_with("authors' contribution")
        || lower.starts_with("authors contribution")
        || lower.starts_with("credit author")
        || lower.starts_with("作者贡献")
    {
        (
            Kind::Contributions,
            &[
                "author contributions",
                "author contribution",
                "authors' contributions",
                "authors contribution",
                "credit authorship contribution statement",
                "credit author statement",
                "作者贡献",
            ],
        )
    } else if lower.starts_with("conflict")
        || lower.starts_with("competing interest")
        || lower.starts_with("declaration of competing")
        || lower == "notes"
        || lower.starts_with("notes:")
        || lower.starts_with("利益冲突")
    {
        (
            Kind::Conflicts,
            &[
                "conflict of interest",
                "conflicts of interest",
                "competing interests",
                "competing interest",
                "declaration of competing interest",
                "notes",
                "note",
                "利益冲突",
            ],
        )
    } else {
        return None;
    };

    let mut rest = heading_text(text);
    let heading_value = rest;
    let mut matched_len = 0usize;
    for prefix in prefixes {
        if rest.to_ascii_lowercase().starts_with(prefix) {
            matched_len = prefix.len();
            rest = rest[prefix.len()..].trim_start_matches(|c: char| c == ':' || c == ' ' || c == '-' || c == '—');
            break;
        }
    }
    let after_prefix = &heading_value[matched_len.min(heading_value.len())..];
    let inline = after_prefix.trim_start().starts_with(':');
    let short_heading = text.len() <= 64
        && !text.ends_with('.')
        && text.split_whitespace().count() <= 8;
    let styled_heading = (line.bold || line.font_size >= body_font * 1.08) && text.len() <= 120;
    if !(rest.is_empty() || inline || short_heading || styled_heading) {
        return None;
    }
    Some((kind, rest.to_string()))
}

fn is_section_break(text: &str) -> bool {
    let lower = normalized(text);
    if lower.is_empty() {
        return false;
    }
    static NUMBERED: OnceLock<Regex> = OnceLock::new();
    let numbered = NUMBERED.get_or_init(|| {
        Regex::new(r"^\d{1,2}(?:\.\d{1,2}){0,3}\s+\S+").expect("numbered section")
    });
    numbered.is_match(heading_text(text))
        || (text.trim().ends_with(':') && text.split_whitespace().count() <= 6)
        || lower.starts_with("keywords:")
        || lower.starts_with("key words:")
        || matches!(
            lower.as_str(),
            "abstract"
                | "introduction"
                | "related work"
                | "background"
                | "methods"
                | "method"
                | "materials and methods"
                | "results"
                | "results and discussion"
                | "discussion"
                | "conclusion"
                | "conclusions"
                | "references"
                | "bibliography"
                | "notes and references"
                | "notes & references"
                | "references and notes"
                | "appendix"
                | "keywords"
                | "key words"
                | "notes"
                | "note"
                | "abbreviations"
                | "nomenclature"
                | "highlights"
                | "graphical abstract"
                | "supplementary information"
                | "supporting information"
                | "author information"
                | "corresponding author"
                | "experimental"
                | "experimental section"
                | "materials"
                | "characterization"
                | "electrochemical measurements"
        )
}

fn parse_funding(statement: &str) -> GrobidFundingOutput {
    let funder = find_funder(statement);
    let grant_number = find_grant_number(statement);
    GrobidFundingOutput {
        funder,
        grant_number,
        statement: statement.to_string(),
    }
}

fn find_funder(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"(?i)(National Natural Science Foundation of China|National Key R&D Program(?: of China)?|National Basic Research Program(?: of China)?|Fundamental Research Funds for the Central Universities|China Postdoctoral Science Foundation|Ministry of Science and Technology(?: \(MOST\))?(?: of Taiwan)?|National Science Foundation|Department of Energy|National Institutes of Health|European Research Council|European Union|Engineering and Physical Sciences Research Council|Japan Society for the Promotion of Science|KAKENHI|NSFC|NSF|DOE|NIH|EPSRC|JSPS)",
        )
        .expect("funder")
    });
    if let Some(m) = re.find(text) {
        return Some(m.as_str().trim().to_string());
    }
    static SUPPORT_BY: OnceLock<Regex> = OnceLock::new();
    let support = SUPPORT_BY.get_or_init(|| {
        Regex::new(r"(?i:financial support[^.;]{0,40}?\bby)\s+([A-Z][^.;]{2,90})")
            .expect("support by")
    });
    support.captures(text).and_then(|c| {
        let raw = c.get(1)?.as_str();
        let funder = raw.split(" and ").next().unwrap_or(raw).trim();
        (!funder.is_empty()).then(|| funder.to_string())
    })
}

fn find_grant_number(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:\b(?:grant|award|contract|project|number)\b|\bNo\.?)\s*[:#]?\s*([A-Z0-9][A-Z0-9._/-]{3,})",
        )
        .expect("grant number")
    });
    re.captures(text)
        .and_then(|c| c.get(1).map(|m| m.as_str().trim_matches(|c: char| c == '.' || c == ',').to_string()))
        .filter(|value| value.chars().any(|c| c.is_ascii_digit()))
}

fn has_funding_cue(text: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:supported by|funded by|financed by|financial support (?:from|provided)|grant (?:no|number)|award (?:no|number)|under (?:grant|award|contract))",
        )
        .expect("funding cue")
    });
    re.is_match(text)
}

fn find_funding_statement(lines: &[DocLine]) -> Option<String> {
    for line in lines.iter().rev() {
        let text = line.text.trim();
        if has_funding_cue(text) && text.len() >= 30 && text.len() <= 500 {
            return Some(text.to_string());
        }
    }
    None
}

fn find_license(lines: &[DocLine]) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"(?i)(creative commons|licensed under|licensee|open access (?:article|license)|©\s*\d{4}\s+the authors)",
        )
        .expect("license")
    });
    for line in lines {
        let text = line.text.trim();
        if re.is_match(text) && text.len() <= 300 {
            return Some(text.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, bold: bool) -> DocLine {
        DocLine {
            page: 0,
            block: 0,
            line: 0,
            text: text.to_string(),
            font_size: 9.0,
            bold,
            italic: false,
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            block_first: false,
            block_last: false,
        }
    }

    #[test]
    fn separates_back_matter_blocks_and_stops_at_keywords() {
        let lines = vec![
            line("Acknowledgements", true),
            line("This work was supported by the National Natural Science Foundation of China under Grant 52073112.", false),
            line("Data Availability Statement: Research data are not shared.", true),
            line("Keywords", true),
            line("carbon precursors, silicon anode", false),
            line("Conflicts of interest", true),
            line("The authors declare no conflict of interest.", false),
            line("Experimental Section", true),
            line("Electrochemical measurements were carried out.", false),
        ];
        let back = extract_back_matter(&lines, lines.len(), 9.0);
        assert!(back
            .acknowledgements
            .as_deref()
            .unwrap_or_default()
            .contains("National Natural Science Foundation"));
        assert_eq!(
            back.data_availability.as_deref(),
            Some("Research data are not shared.")
        );
        assert_eq!(
            back.conflicts.as_deref(),
            Some("The authors declare no conflict of interest.")
        );
        assert_eq!(back.funding.len(), 1);
        assert_eq!(
            back.funding[0].funder.as_deref(),
            Some("National Natural Science Foundation of China")
        );
        assert_eq!(back.funding[0].grant_number.as_deref(), Some("52073112"));
    }

    #[test]
    fn ignores_body_sentence_starting_with_funding() {
        let lines = vec![
            line(
                "Funding for this project was discussed in the introduction and does not describe a real source.",
                false,
            ),
            line("Introduction", true),
        ];
        let back = extract_back_matter(&lines, lines.len(), 9.0);
        assert!(back.funding.is_empty());
    }

    #[test]
    fn stops_acknowledgements_before_notes_and_references() {
        let lines = vec![
            line("Acknowledgements", true),
            line("This work was supported by the National Natural Science Foundation of China.", false),
            line("Notes and references", true),
            line("1. A. Author, Nature 1, 1 (2020).", false),
        ];
        let back = extract_back_matter(&lines, lines.len(), 9.0);
        assert_eq!(
            back.acknowledgements.as_deref(),
            Some("This work was supported by the National Natural Science Foundation of China.")
        );
        assert!(back.license.is_none());
    }

    #[test]
    fn maps_notes_heading_to_conflict_statement() {
        let lines = vec![
            line("Notes", true),
            line("The authors declare no competing financial interest.", false),
            line("Acknowledgments", true),
        ];
        let back = extract_back_matter(&lines, lines.len(), 9.0);
        assert_eq!(
            back.conflicts.as_deref(),
            Some("The authors declare no competing financial interest.")
        );
    }

    #[test]
    fn stops_back_matter_at_column_change() {
        let mut heading = line("Acknowledgements", true);
        heading.left = 303.0;
        let mut body = line("This work was supported by the National Natural Science Foundation of China.", false);
        body.left = 303.0;
        let mut other_column = line("Body text from the left column that must not be appended.", false);
        other_column.left = 42.0;
        let lines = vec![heading, body, other_column];
        let back = extract_back_matter(&lines, lines.len(), 9.0);
        let ack = back.acknowledgements.unwrap_or_default();
        assert!(ack.contains("National Natural Science Foundation"));
        assert!(!ack.contains("Body text"));
    }
}
