//! `BasicStructureBuilder` / `FullTextParser` body assembly: the section and
//! paragraph tree consumed by `TEIFormatter.toTEIBody`.

use grobid_core::layout::LayoutToken;

#[derive(Clone, Debug)]
pub enum Inline {
    Text(String),
    Bibr(String),
    Figure(String),
    Table(String),
    Equation(String),
    Footnote(String),
}

#[derive(Clone, Debug, Default)]
pub struct Paragraph {
    pub inlines: Vec<Inline>,
}

impl Paragraph {
    pub fn text(&self) -> String {
        let mut text = String::new();
        for inline in &self.inlines {
            match inline {
                Inline::Text(value)
                | Inline::Bibr(value)
                | Inline::Figure(value)
                | Inline::Table(value)
                | Inline::Equation(value)
                | Inline::Footnote(value) => text.push_str(value),
            }
        }
        text
    }

    pub fn is_empty(&self) -> bool {
        self.inlines.iter().all(|inline| match inline {
            Inline::Text(text) => text.trim().is_empty(),
            _ => false,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Section {
    pub level: usize,
    pub number: String,
    pub head: String,
    pub paragraphs: Vec<Paragraph>,
    /// Equations rendered after the given number of preceding paragraphs.
    pub equations: Vec<(usize, grobid_core::data::Equation)>,
    pub children: Vec<Section>,
}

fn token_text(cluster: &crate::tokenization::TaggingTokenCluster) -> String {
    cluster
        .containers
        .iter()
        .flat_map(|container| container.tokens.iter())
        .map(|token| token.text.as_str())
        .collect()
}

pub fn spaced_text(cluster: &crate::tokenization::TaggingTokenCluster) -> String {
    let tokens: Vec<&LayoutToken> = cluster
        .containers
        .iter()
        .flat_map(|container| container.tokens.iter())
        .collect();
    let tokens = dehyphenize_tokens(&tokens);
    if std::env::var_os("GROBID_TRACE_TEXT").is_some() {
        static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
        if ONCE.swap(false, std::sync::atomic::Ordering::Relaxed) {
            eprintln!(
                "TOKENS: {:?}",
                tokens.iter().take(40).map(|t| t.text.as_str()).collect::<Vec<_>>()
            );
        }
    }
    let mut out = String::new();
    for token in &tokens {
        out.push_str(&token.text);
    }
    grobid_core::unicode::normalize_space(&out)
}

/// `LayoutTokensUtil.dehyphenize(List<LayoutToken>)`.
fn dehyphenize_tokens<'a>(tokens: &[&'a LayoutToken]) -> Vec<&'a LayoutToken> {
    let mut output: Vec<&LayoutToken> = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let current = tokens[i];
        if current.text == "-" && !(current.subscript || current.superscript) {
            if requires_dehyphenisation(tokens, i) {
                while output.last().map(|t| t.text == " ").unwrap_or(false) {
                    output.pop();
                }
                let mut j = i + 1;
                while j < tokens.len() && (tokens[j].text == " " || tokens[j].text == "\n") {
                    j += 1;
                }
                i = j;
                continue;
            }
            output.push(current);
            let mut j = i + 1;
            while j < tokens.len() && (tokens[j].text == "\n" || tokens[j].text == " ") {
                j += 1;
            }
            i = j;
            continue;
        }
        output.push(current);
        i += 1;
    }
    output
}

/// `LayoutTokensUtil.doesRequireDehypenisation`.
fn requires_dehyphenisation(tokens: &[&LayoutToken], i: usize) -> bool {
    let coordinate_y = tokens[i].y;
    let mut break_line = 0usize;
    let mut j = i + 1;
    while j < tokens.len() && (tokens[j].text == " " || tokens[j].text == "\n") {
        if tokens[j].text == "\n" {
            break_line += 1;
        }
        j += 1;
    }
    if break_line == 0 && j < tokens.len() && tokens[j].y == coordinate_y {
        return false;
    }
    if j >= tokens.len() {
        return false;
    }
    let next = tokens[j].text.as_str();
    let forward = !next.is_empty()
        && next
            .chars()
            .all(|c| c.is_alphabetic() && c.is_lowercase());
    if !forward {
        return false;
    }
    if i < 1 {
        return true;
    }
    if tokens[j].y > coordinate_y {
        return true;
    }
    let mut z = i - 1;
    while z > 0 && (tokens[z].text == " " || tokens[z].text == "\n") {
        z -= 1;
    }
    let previous = tokens[z].text.as_str();
    if !previous.is_empty() && previous.chars().all(|c| c.is_alphabetic()) {
        if tokens[z].y < coordinate_y {
            return true;
        }
        if coordinate_y == -1.0 && break_line > 0 {
            return true;
        }
    }
    false
}

/// `TEIFormatter.getSectionNumber`: the number is read from the heading text
/// with the three `BasicStructureBuilder.headerNumbering` patterns, not from a
/// positional counter.
fn section_number(text: &str) -> (String, String) {
    let trimmed = text.trim();
    for pattern in [
        r"^(\d+)\.?\s",
        r"^((\d+)\.)+(\d+)\s",
        r"^((\d+)\.)+\s",
    ] {
        let Ok(regex) = regex::Regex::new(pattern) else {
            continue;
        };
        if let Some(found) = regex.find(trimmed) {
            let raw = found.as_str();
            let number = raw.replace(' ', "");
            let head = trimmed.replace(raw, "").trim().to_string();
            return (number, head);
        }
    }
    (String::new(), trimmed.to_string())
}

fn cluster_text(cluster: &crate::tokenization::TaggingTokenCluster) -> String {
    spaced_text(cluster)
}

/// Assemble the body tree. `labelled` is the fulltext model stream and `tokens`
/// its layout tokens.
pub fn assemble(
    labelled: &str,
    tokens: &[LayoutToken],
    equations: &[grobid_core::data::Equation],
) -> Vec<Section> {
    assemble_with_notes(
        labelled,
        tokens,
        equations,
        &std::collections::HashMap::new(),
        &std::collections::HashMap::new(),
    )
}

pub fn assemble_with_notes(
    labelled: &str,
    tokens: &[LayoutToken],
    equations: &[grobid_core::data::Equation],
    note_ids: &std::collections::HashMap<String, String>,
    note_pages: &std::collections::HashMap<String, i32>,
) -> Vec<Section> {
    let clusters = crate::tokenization::cluster_with_features(labelled, tokens);
    if std::env::var_os("GROBID_TRACE_CLUSTERS").is_some() {
        for (index, cluster) in clusters.iter().enumerate() {
            let text = cluster_text(cluster);
            eprintln!(
                "C{index} {} [{}] {:?}",
                cluster.label,
                text.chars().count(),
                text.chars().take(40).collect::<String>()
            );
        }
    }
    let mut roots: Vec<Section> = Vec::new();
    // Path of open sections; each entry is an index path into the tree.
    let mut path: Vec<usize> = Vec::new();
    let mut paragraph: Option<Paragraph> = None;
    let mut paragraph_owner: Option<Vec<usize>> = None;
    let mut last_label = "";
    let mut equation_index = 0usize;
    let mut note_ids_used: std::collections::HashSet<String> =
        std::collections::HashSet::new();

    fn open_section<'a>(roots: &'a mut Vec<Section>, path: &[usize]) -> &'a mut Section {
        let mut current = &mut roots[path[0]];
        for index in &path[1..] {
            current = &mut current.children[*index];
        }
        current
    }

    fn flush(
        roots: &mut Vec<Section>,
        paragraph: &mut Option<Paragraph>,
        owner: &mut Option<Vec<usize>>,
        force: bool,
    ) {
        let Some(par) = paragraph.take() else { return };
        if !force && par.is_empty() {
            return;
        }
        if let Some(owner) = owner.take() {
            if !owner.is_empty() {
                if let Some(par) = Some(par) {
                    open_section(roots, &owner).paragraphs.push(par);
                }
            }
        }
    }

    for cluster in &clusters {
        let label = cluster.label.as_str();
        if path.is_empty()
            && matches!(
                label,
                "<paragraph>"
                    | "<citation_marker>"
                    | "<figure_marker>"
                    | "<table_marker>"
                    | "<equation_marker>"
                    | "<footnote_marker>"
            )
        {
            roots.push(Section {
                level: 0,
                number: String::new(),
                head: String::new(),
                paragraphs: Vec::new(),
                equations: Vec::new(),
                children: Vec::new(),
            });
            path.push(roots.len() - 1);
        }
        match label {
            "<section>" | "<subsection>" | "<subsubsection>" => {
                // Java's `toTEITextPiece` opens a new sibling `<div>` for every
                // section cluster; it does not nest subsection divs.
                flush(&mut roots, &mut paragraph, &mut paragraph_owner, false);
                let raw_head = cluster_text(cluster);
                let (number, head) = section_number(&raw_head);
                roots.push(Section {
                    level: 1,
                    number,
                    head,
                    paragraphs: Vec::new(),
                    equations: Vec::new(),
                    children: Vec::new(),
                });
                path.clear();
                path.push(roots.len() - 1);
            }
            "<paragraph>" => {
                let marker = matches!(
                    last_label,
                    "<citation_marker>"
                        | "<figure_marker>"
                        | "<table_marker>"
                        | "<equation_marker>"
                        | "<footnote_marker>"
                        | "<figure>"
                        | "<table>"
                );
                if paragraph_owner.as_deref() != Some(path.as_slice())
                    || paragraph.is_none()
                    || !marker
                {
                    flush(&mut roots, &mut paragraph, &mut paragraph_owner, false);
                    paragraph = Some(Paragraph::default());
                    paragraph_owner = Some(path.clone());
                }
                let text = cluster_text(cluster);
                if !text.is_empty() {
                    let tokens: Vec<&LayoutToken> = cluster
                        .containers
                        .iter()
                        .flat_map(|container| container.tokens.iter())
                        .collect();
                    let tokens = dehyphenize_tokens(&tokens);
                    let cluster_page = tokens.last().map(|token| token.page).unwrap_or(-1);
                    let mut segment = String::new();
                    let mut had_note = false;
                    for token in &tokens {
                        if token.superscript {
                            if let Some(identifier) = note_ids.get(token.text.trim()) {
                                let same_page = note_pages
                                    .get(identifier)
                                    .map(|page| *page == cluster_page)
                                    .unwrap_or(false);
                                if same_page && note_ids_used.insert(identifier.clone()) {
                                    let normalized =
                                        grobid_core::unicode::normalize_space(&segment);
                                    if !normalized.is_empty() {
                                        paragraph
                                            .get_or_insert_with(Paragraph::default)
                                            .inlines
                                            .push(Inline::Text(normalized));
                                    }
                                    segment = String::new();
                                    paragraph
                                        .get_or_insert_with(Paragraph::default)
                                        .inlines
                                        .push(Inline::Footnote(identifier.clone()));
                                    had_note = true;
                                    continue;
                                }
                            }
                        }
                        segment.push_str(&token.text);
                    }
                    let segment = grobid_core::unicode::normalize_space(&segment);
                    if !segment.is_empty() {
                        paragraph
                            .get_or_insert_with(Paragraph::default)
                            .inlines
                            .push(Inline::Text(segment));
                    } else if had_note {
                        // nothing left after the note marker
                    } else {
                        paragraph
                            .get_or_insert_with(Paragraph::default)
                            .inlines
                            .push(Inline::Text(text));
                    }
                }
            }
            "<citation_marker>" => {
                if paragraph.is_none() {
                    paragraph = Some(Paragraph::default());
                    paragraph_owner = Some(path.clone());
                }
                paragraph
                    .as_mut()
                    .unwrap()
                    .inlines
                    .push(Inline::Bibr(token_text(cluster)));
            }
            "<figure_marker>" => {
                paragraph
                    .get_or_insert_with(Paragraph::default)
                    .inlines
                    .push(Inline::Figure(token_text(cluster)));
            }
            "<table_marker>" => {
                paragraph
                    .get_or_insert_with(Paragraph::default)
                    .inlines
                    .push(Inline::Table(token_text(cluster)));
            }
            "<equation_marker>" => {
                paragraph
                    .get_or_insert_with(Paragraph::default)
                    .inlines
                    .push(Inline::Equation(token_text(cluster)));
            }
            "<footnote_marker>" => {
                paragraph
                    .get_or_insert_with(Paragraph::default)
                    .inlines
                    .push(Inline::Footnote(token_text(cluster)));
                paragraph_owner.get_or_insert_with(|| path.clone());
            }
            "<figure>" | "<table>" => {
                if let Some(paragraph) = paragraph.as_mut() {
                    paragraph.inlines.push(Inline::Text(" ".to_string()));
                }
            }
            "<equation>" | "<equation_label>" => {
                let start = cluster
                    .concat_tokens()
                    .first()
                    .map(|token| token.offset)
                    .unwrap_or(-1);
                if start != -1 {
                    let mut found = None;
                    for (index, equation) in equations.iter().enumerate().skip(equation_index) {
                        if equation.start() == start {
                            found = Some((index, equation.clone()));
                            break;
                        }
                    }
                    if let Some((index, equation)) = found {
                        flush(&mut roots, &mut paragraph, &mut paragraph_owner, false);
                        equation_index = index;
                        let section = open_section(&mut roots, &path);
                        let position = section.paragraphs.len();
                        section.equations.push((position, equation));
                    }
                }
            }
            _ => {}
        }
        last_label = label;
    }
    flush(&mut roots, &mut paragraph, &mut paragraph_owner, false);
    if std::env::var_os("GROBID_TRACE_TREE").is_some() {
        for (index, section) in roots.iter().enumerate() {
            eprintln!(
                "TREE {index} level={} children={} paragraphs={} head={:?}",
                section.level,
                section.children.len(),
                section.paragraphs.len(),
                section.head.chars().take(50).collect::<String>()
            );
        }
    }
    roots
}

