//! `BasicStructureBuilder` / `FullTextParser` body assembly: the section and
//! paragraph tree consumed by `TEIFormatter.toTEIBody`.

use grobid_core::layout::LayoutToken;

#[derive(Clone, Debug)]
pub enum Inline {
    Text(String),
    Bibr {
        text: String,
        superscript: bool,
    },
    Superscript(String),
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
                | Inline::Superscript(value)
                | Inline::Figure(value)
                | Inline::Table(value)
                | Inline::Equation(value)
                | Inline::Footnote(value) => text.push_str(value),
                Inline::Bibr { text: value, .. } => text.push_str(value),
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
fn ends_sentence(text: &str) -> bool {
    text.trim_end()
        .chars()
        .last()
        .map(|ch| matches!(ch, '.' | '!' | '?' | ':' | ';' | ')' | ']' | '"' | '\''))
        .unwrap_or(true)
}

pub(crate) fn dehyphenize_tokens<'a>(tokens: &[&'a LayoutToken]) -> Vec<&'a LayoutToken> {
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

/// Append a text run that was interrupted by a marker. `normalize_space` trims
/// both ends, but Java keeps a boundary space when the raw run starts/ends with
/// one (the ALTO parser emits a space after every `String`). Losing it glues
/// punctuation to superscript markers, e.g. `[g(1)(τ)]`.
fn push_text_run(
    paragraph: &mut Option<Paragraph>,
    run: &str,
    keep_leading: bool,
    keep_trailing: bool,
) -> bool {
    if run.is_empty() {
        return false;
    }
    let leading = keep_leading && run.starts_with(|ch: char| ch.is_whitespace());
    let trailing = keep_trailing && run.ends_with(|ch: char| ch.is_whitespace());
    let normalized = grobid_core::unicode::normalize_space(run);
    if normalized.is_empty() && !leading && !trailing {
        return false;
    }
    let inlines = &mut paragraph
        .get_or_insert_with(Paragraph::default)
        .inlines;
    if leading {
        inlines.push(Inline::Text(" ".to_string()));
    }
    if !normalized.is_empty() {
        inlines.push(Inline::Text(normalized));
    }
    if trailing {
        inlines.push(Inline::Text(" ".to_string()));
    }
    true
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
                // section cluster; it does not nest subsection divs.  The open
                // paragraph is not closed here: a sentence resumed after a
                // figure can still belong to the previous div.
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
                let paragraph_text = cluster_text(cluster);
                let figure_caption = last_label == "<figure>"
                    && paragraph_text
                        .trim_start()
                        .strip_prefix("Figure ")
                        .and_then(|rest| rest.split_once('.'))
                        .map(|(number, _)| {
                            !number.is_empty()
                                && number.chars().all(|ch| ch.is_ascii_digit())
                        })
                        .unwrap_or(false);
                if figure_caption {
                    last_label = label;
                    continue;
                }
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
                let paragraph_incomplete = paragraph
                    .as_ref()
                    .map(|value| !ends_sentence(&value.text()))
                    .unwrap_or(false);
                let continuation_punctuation = paragraph_text
                    .trim_start()
                    .starts_with([')', ']', ',', ';', ':']);
                let starts_lowercase = paragraph_text
                    .trim_start()
                    .chars()
                    .next()
                    .map(char::is_lowercase)
                    .unwrap_or(false);
                let ends_with_citation = paragraph
                    .as_ref()
                    .map(|value| {
                        let text = value.text();
                        let text = text.trim_end();
                        text.ends_with(']')
                            && text.rfind('[').map(|start| {
                                text[start + 1..text.len() - 1].chars().all(|ch| {
                                    ch.is_ascii_digit() || ch == ',' || ch == '-' || ch == ' '
                                })
                            }).unwrap_or(false)
                    })
                    .unwrap_or(false);
                let continue_open = marker
                    && paragraph.is_some()
                    && (crate::tei::java_compat()
                        || paragraph_incomplete
                        || continuation_punctuation
                        || (starts_lowercase && ends_with_citation));
                if !continue_open
                    && (paragraph_owner.as_deref() != Some(path.as_slice())
                        || paragraph.is_none()
                        || !marker)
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
                    let mut had_marker = false;
                    let mut pushed_text = false;
                    for token in &tokens {
                        if token.superscript {
                            if let Some(identifier) = note_ids.get(token.text.trim()) {
                                let same_page = note_pages
                                    .get(identifier)
                                    .map(|page| *page == cluster_page)
                                    .unwrap_or(false);
                                if same_page && note_ids_used.insert(identifier.clone()) {
                                    pushed_text |= push_text_run(
                                        &mut paragraph,
                                        &segment,
                                        had_marker,
                                        true,
                                    );
                                    segment = String::new();
                                    paragraph
                                        .get_or_insert_with(Paragraph::default)
                                        .inlines
                                        .push(Inline::Footnote(identifier.clone()));
                                    had_note = true;
                                    had_marker = true;
                                    continue;
                                }
                            }
                            let marker = token.text.trim();
                            if !marker.is_empty()
                                && marker.chars().all(|ch| ch.is_ascii_digit())
                            {
                                pushed_text |= push_text_run(
                                    &mut paragraph,
                                    &segment,
                                    had_marker,
                                    true,
                                );
                                segment = String::new();
                                paragraph
                                    .get_or_insert_with(Paragraph::default)
                                    .inlines
                                    .push(Inline::Superscript(marker.to_string()));
                                had_marker = true;
                                continue;
                            }
                        }
                        segment.push_str(&token.text);
                    }
                    pushed_text |= push_text_run(&mut paragraph, &segment, had_marker, false);
                    if !pushed_text && !had_note {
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
                    .push(Inline::Bibr {
                        text: token_text(cluster),
                        superscript: cluster
                            .concat_tokens()
                            .iter()
                            .any(|token| token.superscript),
                    });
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
                        let equation_after_paragraph = paragraph.is_some();
                        if equation_after_paragraph {
                            // Java appends the formula element to the current div
                            // without closing the open paragraph, so the formula
                            // is serialized after that paragraph.
                        } else {
                            flush(&mut roots, &mut paragraph, &mut paragraph_owner, false);
                        }
                        equation_index = index;
                        if path.is_empty() {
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
                        let section = open_section(&mut roots, &path);
                        let position = section.paragraphs.len()
                            + usize::from(equation_after_paragraph);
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

