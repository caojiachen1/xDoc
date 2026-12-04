//! Body structure extraction: sections, figure/table captions, equations.
//!
//! GROBID uses a fulltext CRF; this engine uses layout cues that are stable
//! across academic PDFs (numbered headings, bold/larger type, caption regexes)
//! and then evaluates them against the JVM oracle. It deliberately excludes
//! the abstract from sections because xDoc stores it in metadata.

use std::sync::OnceLock;

use regex::Regex;

use super::doc::{join_lines, DocLine};
use crate::commands::grobid::{
    GrobidEquationOutput, GrobidFigureOutput, GrobidSectionOutput, GrobidStructureCoordinate,
    GrobidTableOutput,
};

#[derive(Default)]
pub(crate) struct Structure {
    pub sections: Vec<GrobidSectionOutput>,
    pub figures: Vec<GrobidFigureOutput>,
    pub tables: Vec<GrobidTableOutput>,
    pub equations: Vec<GrobidEquationOutput>,
    pub coordinates: Vec<GrobidStructureCoordinate>,
}

pub(crate) fn extract_structure(
    lines: &[DocLine],
    reference_index: Option<usize>,
    body_font: f32,
) -> Structure {
    let end = reference_index.unwrap_or(lines.len());
    let body = &lines[..end];

    let mut structure = Structure::default();
    structure.sections = extract_sections(body, body_font, &mut structure.coordinates);
    extract_captions(body, &mut structure);
    structure
}

fn extract_sections(
    lines: &[DocLine],
    body_font: f32,
    coordinates: &mut Vec<GrobidStructureCoordinate>,
) -> Vec<GrobidSectionOutput> {
    // Many publisher PDFs (Wiley, ACS, RSC) do not print an "Abstract"
    // heading, so the old "wait for Abstract" gate skipped the whole body and
    // returned one untitled section. Start at the first known section heading
    // instead, falling back to the beginning of the document.
    let start = lines
        .iter()
        .position(|line| {
            let l = line.lower();
            l.contains("abstract") || is_known_heading(&line.text)
        })
        .unwrap_or(0);

    let mut headings: Vec<(usize, u8, String)> = Vec::new();
    for (i, line) in lines.iter().enumerate().skip(start) {
        if is_front_matter_noise(&line.text) {
            continue;
        }
        if let Some((level, title)) = heading_at(line, body_font) {
            if title.eq_ignore_ascii_case("abstract") || title == "摘要" {
                continue;
            }
            let tl = title.to_ascii_lowercase();
            if tl.starts_with("appendix")
                || tl.starts_with("supplementary")
                || tl.contains("angewandte")
                || tl == "chemie"
            {
                continue;
            }
            headings.push((i, level, title));
        }
    }

    let mut sections: Vec<GrobidSectionOutput> = Vec::new();
    for (idx, &(start, level, ref title)) in headings.iter().enumerate() {
        let next = headings
            .get(idx + 1)
            .map(|(i, _, _)| *i)
            .unwrap_or(lines.len());
        let content_lines: Vec<&DocLine> = lines[start + 1..next]
            .iter()
            .filter(|l| !is_page_furniture(&l.text) && !is_affiliation_noise(&l.text))
            .collect();
        let content = join_lines(&content_lines);
        let next_level = headings.get(idx + 1).map(|(_, l, _)| *l).unwrap_or(level);
        if content.is_empty() && next_level <= level {
            continue;
        }
        let section_index = sections.len();
        let heading = &lines[start];
        coordinates.push(coord("section", section_index, heading));
        sections.push(GrobidSectionOutput {
            title: Some(title.clone()),
            level,
            content,
        });
    }

    if sections.is_empty() {
        // No reliable headings: keep the body as one untitled section instead
        // of returning nothing. The UI can still show/read the text.
        let body: Vec<&DocLine> = lines
            .iter()
            .filter(|l| !is_front_matter_noise(&l.text) && !is_page_furniture(&l.text))
            .collect();
        let content = join_lines(&body);
        if content.len() >= 200 {
            if let Some(first) = body.first() {
                coordinates.push(coord("section", 0, first));
            }
            sections.push(GrobidSectionOutput {
                title: None,
                level: 1,
                content,
            });
        }
    }
    sections
}

fn coord(kind: &str, index: usize, line: &DocLine) -> GrobidStructureCoordinate {
    GrobidStructureCoordinate {
        kind: kind.to_string(),
        index,
        page: line.page,
        bbox: [line.left, line.top, line.right, line.bottom],
    }
}

fn heading_at(line: &DocLine, body_font: f32) -> Option<(u8, String)> {
    let raw = line.text.trim();
    let inline = inline_heading(raw);
    let text = inline.unwrap_or(raw);
    if text.len() < 2 || text.len() > 110 {
        return None;
    }
    if line.font_size > body_font * 1.9 {
        return None;
    }
    if is_affiliation_like(text) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("fig.")
        || lower.starts_with("figure")
        || lower.starts_with("table")
        || lower.starts_with("scheme")
        || lower.starts_with("algorithm")
        || lower.starts_with("equation")
        || lower.starts_with("图 ")
        || lower.starts_with("表 ")
    {
        return None;
    }

    static NUMBERED: OnceLock<Regex> = OnceLock::new();
    let numbered = NUMBERED.get_or_init(|| {
        Regex::new(r"^(\d{1,2}(?:\.\d{1,2}){0,3})[.)]?\s+(.+)$").expect("numbered heading")
    });
    if let Some(c) = numbered.captures(text) {
        let title = c.get(2).map(|m| m.as_str()).unwrap_or("").trim();
        let level = (c[1].matches('.').count() as u8 + 1).min(4);
        if title.len() >= 2
            && !title.ends_with('.')
            && title
                .chars()
                .next()
                .map(|c| c.is_uppercase())
                .unwrap_or(false)
            && title
                .split_whitespace()
                .next()
                .map(|w| w.chars().count() >= 2)
                .unwrap_or(false)
            && (line.bold
                || line.font_size >= body_font - 0.3
                || is_known_heading(title)
                || looks_title_case(title))
            && (line.block_first || line.block_last || inline.is_some())
        {
            return Some((level, clean_heading(title)));
        }
    }

    if is_known_heading(text) {
        let upper_start = text.chars().next().map(|c| c.is_uppercase()).unwrap_or(false);
        if upper_start || (line.block_first && line.block_last) {
            return Some((known_level(text), clean_heading(text)));
        }
    }

    // Review articles often use unnumbered all-caps section headings with no
    // bold flag, only a slightly larger font than body text.
    let letters: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
    let all_caps = letters.len() >= 4
        && letters.iter().all(|c| c.is_uppercase())
        && !text.chars().any(|c| c.is_ascii_digit())
        && !text.ends_with('.');
    if all_caps
        && line.block_first
        && line.block_last
        && line.font_size >= body_font + 0.4
        && text.split_whitespace().count() <= 14
    {
        return Some((1, clean_heading(text)));
    }

    if line.block_first
        && line.block_last
        && line.bold
        && line.font_size >= body_font - 0.2
        && !text.ends_with('.')
        && !text.chars().any(|c| c.is_ascii_digit())
        && text.split_whitespace().count() <= 10
        && looks_title_case(text)
    {
        return Some((1, clean_heading(text)));
    }
    None
}

fn inline_heading(text: &str) -> Option<&str> {
    for (pos, _) in text.match_indices(". ") {
        let prefix = text[..pos].trim();
        if prefix.len() < 8
            || prefix.len() > 85
            || !prefix.chars().next()?.is_ascii_digit()
            || prefix.split_whitespace().count() < 2
            || !prefix.chars().any(|c| c.is_uppercase())
        {
            continue;
        }
        let second = prefix
            .split_whitespace()
            .nth(1)
            .unwrap_or("")
            .trim_matches(|c: char| !c.is_alphanumeric());
        if second.chars().filter(|c| c.is_alphabetic()).count() < 2 {
            continue;
        }
        return Some(prefix);
    }
    None
}

fn is_affiliation_like(text: &str) -> bool {
    let l = text.to_ascii_lowercase();
    if l.contains('@') {
        // Email addresses are affiliations; chemistry names such as Si@C@C
        // are not.
        if l
            .split('@')
            .nth(1)
            .is_some_and(|domain| domain.contains('.') && !domain.contains(' '))
        {
            return true;
        }
    }
    if l.contains("http") || l.contains('%') || l.contains('[') {
        return true;
    }
    let address = l.contains("university")
        || l.contains("department")
        || l.contains("institute")
        || l.contains("laboratory")
        || l.contains("road")
        || l.contains("street")
        || l.contains("avenue")
        || l.contains("taiwan")
        || l.contains("china")
        || l.contains("japan")
        || l.contains("korea")
        || l.contains("usa");
    address && text.split_whitespace().count() >= 3
}

fn clean_heading(text: &str) -> String {
    text.trim()
        .trim_matches(|c: char| c == ':' || c == '.' || c.is_whitespace())
        .to_string()
}

fn normalized_heading(text: &str) -> String {
    text.trim()
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ' ')
        .trim_matches(|c: char| c == ':' || c == '.' || c.is_whitespace())
        .to_ascii_lowercase()
}

fn is_known_heading(text: &str) -> bool {
    let t = normalized_heading(text);
    matches!(
        t.as_str(),
        "abstract"
            | "introduction"
            | "related work"
            | "background"
            | "method"
            | "methods"
            | "methodology"
            | "approach"
            | "materials and methods"
            | "experiment"
            | "experiments"
            | "experimental setup"
            | "evaluation"
            | "results"
            | "results and discussion"
            | "discussion"
            | "conclusion"
            | "conclusions"
            | "conclusion and future work"
            | "future work"
            | "acknowledgements"
            | "acknowledgments"
            | "references"
            | "bibliography"
            | "appendix"
            | "摘要"
            | "引言"
            | "绪论"
            | "相关研究"
            | "背景"
            | "方法"
            | "实验"
            | "结果"
            | "讨论"
            | "结论"
            | "参考文献"
            | "致谢"
    ) || t.starts_with("introduction ")
        || t.starts_with("related work ")
        || t.starts_with("conclusion ")
}

fn known_level(text: &str) -> u8 {
    let t = normalized_heading(text);
    if t.starts_with("appendix") || t.starts_with("附录") {
        1
    } else {
        1
    }
}

fn looks_title_case(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() || words.len() > 12 {
        return false;
    }
    words
        .iter()
        .filter(|w| w.chars().next().map(|c| c.is_uppercase()).unwrap_or(false))
        .count()
        * 3
        >= words.len() * 2
}

fn is_front_matter_noise(text: &str) -> bool {
    let t = text.trim().to_ascii_lowercase();
    let compact = t.trim_matches(|c: char| !c.is_alphanumeric());
    t.starts_with("keywords")
        || t.starts_with("key words")
        || t.starts_with("关键词")
        || t.starts_with("doi")
        || t.starts_with("https://doi")
        || t.starts_with("received ")
        || t.starts_with("accepted ")
        || t.starts_with("published ")
        || t.starts_with("supporting information")
        || t.starts_with("acknowledg")
        || t.starts_with("conflict of interest")
        || t.starts_with("conflicts of interest")
        || t.starts_with("declaration of interest")
        || t.starts_with("declaration of competing interest")
        || t.starts_with("competing interests")
        || t.starts_with("data availability")
        || t.starts_with("author contribution")
        || t.starts_with("author information")
        || t.starts_with("associated content")
        || t.starts_with("supplementary information")
        || t.starts_with("appendix a. supplementary")
        || t.starts_with('■')
        || t == "hybrid materials"
        || matches!(
            compact,
            "research article"
                | "review article"
                | "review"
                | "communication"
                | "full paper"
                | "research paper"
        )
}

fn is_affiliation_noise(text: &str) -> bool {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    if t.is_empty() {
        return false;
    }
    if lower.starts_with("e-mail")
        || lower.starts_with("email")
        || lower.starts_with("orcid")
        || lower.starts_with("the orcid")
        || lower.starts_with("www.")
        || lower.contains("©")
    {
        return true;
    }
    if lower.starts_with("department of")
        || lower.starts_with("institute of")
        || lower.starts_with("school of")
        || lower.starts_with("state key laboratory")
        || lower.starts_with("national ") && lower.contains("university")
    {
        return true;
    }
    // Wrapped author/affiliation blocks often begin with a name prefix such as
    // "R. F. H. Hernandha, Dr. P. C. Rath ... Department of ...".
    let initial_prefix = t
        .chars()
        .next()
        .map(|c| c.is_ascii_uppercase())
        .unwrap_or(false)
        && t.contains('.');
    initial_prefix
        && (lower.contains("department of")
            || lower.contains("university")
            || lower.contains("institute of"))
        && t.len() < 400
}

fn is_page_furniture(text: &str) -> bool {
    let t = text.trim().to_ascii_lowercase();
    t.starts_with("downloaded from")
        || t.starts_with("this article is protected")
        || t.starts_with("all rights reserved")
}

fn extract_captions(lines: &[DocLine], out: &mut Structure) {
    static FIG: OnceLock<Regex> = OnceLock::new();
    static TAB: OnceLock<Regex> = OnceLock::new();
    static EQ: OnceLock<Regex> = OnceLock::new();
    let mut seen_figures: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut seen_tables: std::collections::HashSet<String> = std::collections::HashSet::new();
    let fig = FIG.get_or_init(|| {
        Regex::new(r"(?i)^\s*(?:fig(?:ure)?\.?|图)\s*(\d{1,3}[a-z]?)[.:：]?\s*(.*)$")
            .expect("figure caption")
    });
    let tab = TAB.get_or_init(|| {
        Regex::new(r"(?i)^\s*(?:table|表)\s*(\d{1,3}[a-z]?)[.:：]?\s*(.*)$").expect("table caption")
    });
    let eq = EQ.get_or_init(|| Regex::new(r"^(.*?)\s*\((\d{1,3}[a-z]?)\)\s*$").expect("equation"));

    for (i, line) in lines.iter().enumerate() {
        let text = line.text.trim();
        if let Some(c) = fig.captures(text) {
            let id = c.get(1).map(|m| m.as_str()).unwrap_or("").to_string();
            let base = id.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            if !seen_figures.insert(base.to_string()) {
                continue;
            }
            let mut caption = c.get(2).map(|m| m.as_str()).unwrap_or("").to_string();
            if !caption_like(text, &id, &caption) {
                seen_figures.remove(base);
                continue;
            }
            caption = extend_caption(caption, lines, i);
            let figure_index = out.figures.len();
            out.coordinates.push(coord("figure", figure_index, line));
            out.figures.push(GrobidFigureOutput {
                id: Some(format!("fig_{id}")),
                caption: Some(caption).filter(|s| !s.is_empty()),
                description: None,
            });
            continue;
        }
        if let Some(c) = tab.captures(text) {
            let id = c.get(1).map(|m| m.as_str()).unwrap_or("").to_string();
            let base = id.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            if !seen_tables.insert(base.to_string()) {
                continue;
            }
            let mut caption = c.get(2).map(|m| m.as_str()).unwrap_or("").to_string();
            caption = extend_caption(caption, lines, i);
            let table_index = out.tables.len();
            out.coordinates.push(coord("table", table_index, line));
            out.tables.push(GrobidTableOutput {
                id: Some(format!("tab_{id}")),
                caption: Some(caption).filter(|s| !s.is_empty()),
                content: None,
            });
            continue;
        }
        if let Some(c) = eq.captures(text) {
            let content = c.get(1).map(|m| m.as_str()).unwrap_or("").trim();
            let id = c.get(2).map(|m| m.as_str()).unwrap_or("");
            if content.len() >= 6
                && !content.to_ascii_lowercase().starts_with("fig")
                && !content.to_ascii_lowercase().starts_with("table")
                && (content.contains('=')
                    || content.contains('+')
                    || content.contains('∑')
                    || content.contains('∫')
                    || content.contains('√')
                    || content.contains('\\'))
            {
                let equation_index = out.equations.len();
                out.coordinates.push(coord("equation", equation_index, line));
                out.equations.push(GrobidEquationOutput {
                    id: Some(format!("eq_{id}")),
                    content: content.to_string(),
                    description: None,
                });
            }
        }
    }
}

fn caption_like(_line: &str, _id: &str, caption: &str) -> bool {
    let rest = caption.trim_start();
    if rest.is_empty() {
        return true;
    }
    let first = rest.chars().next().unwrap_or(' ');
    if matches!(first, ',' | ';' | '，' | '；') {
        return false;
    }
    let lower = rest.to_ascii_lowercase();
    let body_verb = [
        "shows ", "show ", "illustrates ", "illustrate ", "llustrates ", "presents ",
        "present ", "compares ", "compare ", "displays ", "display ", "reveals ",
        "depicts ", "is ", "are ", "was ", "were ",
    ]
    .iter()
    .any(|v| lower.starts_with(v));
    !body_verb
}

fn extend_caption(mut caption: String, lines: &[DocLine], index: usize) -> String {
    if caption.trim().ends_with('.') {
        return caption.trim().to_string();
    }
    for next in lines.iter().skip(index + 1).take(2) {
        let t = next.text.trim();
        if t.is_empty() || t.len() > 260 {
            break;
        }
        let l = t.to_ascii_lowercase();
        if l.starts_with("fig")
            || l.starts_with("table")
            || l.starts_with("scheme")
            || l.starts_with("algorithm")
        {
            break;
        }
        if !caption.is_empty() {
            caption.push(' ');
        }
        caption.push_str(t);
        if t.ends_with('.') {
            break;
        }
    }
    caption.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::caption_like;

    #[test]
    fn rejects_running_text_figure_reference() {
        assert!(!caption_like("Figure 1a shows the XRD patterns", "1a", "shows the XRD patterns"));
        assert!(!caption_like("Figure 3a,b show the TEM images", "3a", ",b show the TEM images"));
    }

    #[test]
    fn accepts_panel_label_caption() {
        assert!(caption_like("Fig. 2 a SEM images of flour", "2", "a SEM images of flour"));
        assert!(caption_like("Figure 4. Schematic illustration", "4", "Schematic illustration"));
    }
}
