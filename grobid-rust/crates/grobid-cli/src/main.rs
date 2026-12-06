//! `rustgrobid` — command line entry point.
//!
//! The CLI is intentionally shaped around the oracle: every command can consume
//! the JSON that `oracle/JavaOracle` dumps from the real Java GROBID, so a Rust
//! run and a Java run can be compared field by field without any glue code.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use grobid_core::layout::{DocumentPiece, DocumentPointer, LayoutToken};
use grobid_core::Lexicon;
use grobid_engine::section_header_featured;
use serde_json::{json, Value};

fn read_text_lossy(path: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn reference_first_author_surname(
    item: &grobid_core::data::BiblioItem,
) -> Option<String> {
    if let Some(surname) = item.first_author_surname.as_deref() {
        let surname = surname.trim();
        if !surname.is_empty() {
            return Some(surname.to_string());
        }
    }
    if let Some(person) = item.full_authors.as_deref().and_then(|authors| authors.first()) {
        if let Some(surname) = person.last_name.as_deref() {
            let surname = surname.trim();
            if !surname.is_empty() {
                return Some(surname.to_string());
            }
        }
    }
    let authors = item.authors.as_deref()?.trim();
    let first = authors.split([',', ';']).next()?.trim();
    let surname = first.split_whitespace().last()?.trim();
    (!surname.is_empty()).then(|| surname.to_string())
}

/// Extract a `2007a`-style year suffix from a raw reference string. Author-year
/// keys must keep it: entries 2007a/2007b/2007c are different papers.
fn reference_year_suffix(text: &str) -> Option<char> {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0usize;
    while index + 4 < chars.len() {
        let candidate: String = chars[index..index + 4].iter().collect();
        let before_ok = index == 0 || !chars[index - 1].is_ascii_digit();
        if before_ok
            && (candidate.starts_with("19") || candidate.starts_with("20"))
            && candidate.chars().all(|ch| ch.is_ascii_digit())
            && chars[index + 4].is_ascii_alphabetic()
        {
            return Some(chars[index + 4].to_ascii_lowercase());
        }
        index += 1;
    }
    None
}

fn infer_reference_callout_type(labels: &[String]) -> String {
    let mut numbered = 0usize;
    let mut author = 0usize;
    for raw in labels {
        let mut label = raw.trim();
        label = label.trim_start_matches(['(', '[', '{', '<', ',', '.', ' ', '\n']);
        label = label.trim_end_matches([')', ']', '}', '>', ',', '.', ':', ' ', '\n']);
        if label.is_empty() {
            continue;
        }
        let first = label.chars().next().unwrap();
        if first.is_ascii_digit()
            || (first == '[' || first == '(')
                && label.chars().any(|ch| ch.is_ascii_digit())
        {
            numbered += 1;
        } else if first.is_ascii_alphabetic() {
            author += 1;
        }
    }
    if numbered > labels.len() / 2 {
        "NUMBER".to_string()
    } else if author > labels.len() / 2 {
        "AUTHOR".to_string()
    } else {
        "UNKNOWN".to_string()
    }
}

fn rewrite_superscript_footnotes(
    section: &mut grobid_engine::bodyassembly::Section,
    labels_by_id: &std::collections::HashMap<&str, &str>,
) {
    for paragraph in &mut section.paragraphs {
        for inline in &mut paragraph.inlines {
            if let grobid_engine::bodyassembly::Inline::Footnote(identifier) = inline {
                if let Some(label) = labels_by_id.get(identifier.as_str()) {
                    *inline =
                        grobid_engine::bodyassembly::Inline::Text(format!(" {label} "));
                }
            }
        }
    }
    for child in &mut section.children {
        rewrite_superscript_footnotes(child, labels_by_id);
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        usage();
        return ExitCode::from(2);
    }
    let result = match args[0].as_str() {
        "header" => cmd_header(&args[1..]),
        "processheader" | "process-header" => cmd_processheader(&args[1..]),
        "processfulltext" | "process-fulltext" => cmd_processfulltext(&args[1..]),
        "processpdf" => cmd_processpdf(&args[1..]),
        "segmentation" => cmd_segmentation(&args[1..]),
        "monographfeatures" => cmd_monographfeatures(&args[1..]),
        "figureparse" => cmd_figureparse(&args[1..], false),
        "tableparse" => cmd_figureparse(&args[1..], true),
        "pipeline" => cmd_pipeline(&args[1..]),
        "zones" => cmd_zones(&args[1..]),
        "fulltext" => cmd_fulltext(&args[1..]),
        "fulltextcascade" => cmd_fulltextcascade(&args[1..]),
        "fulltextlabels" => cmd_fulltextlabels(&args[1..]),
        "labelpost" => cmd_labelpost(&args[1..]),
        "processshort" => cmd_processshort(&args[1..]),
        "references" | "process-references" => cmd_references(&args[1..]),
        "models" => cmd_models(&args[1..]),
        "modellabel" => cmd_modellabel(&args[1..]),
        "sax" => cmd_sax(&args[1..]),
        "textutils" => cmd_textutils(&args[1..]),
        "date" => cmd_date(&args[1..]),
        "author" => cmd_author(&args[1..]),
        "affiliation" => cmd_affiliation(&args[1..]),
        "affiliationfeatures" => cmd_affiliationfeatures(&args[1..]),
        "affiliationclusters" => cmd_affiliationclusters(&args[1..]),
        "citationfeatures" => cmd_citationfeatures(&args[1..]),
        "citation" | "process-citation" => cmd_citation(&args[1..]),
        "citationprocess" => cmd_citationprocess(&args[1..]),
        "fundingfeatures" => cmd_fundingfeatures(&args[1..]),
        "funding" => cmd_funding(&args[1..]),
        "namefeatures" => cmd_namefeatures(&args[1..]),
        "nameclusters" => cmd_nameclusters(&args[1..]),
        "namelabels" => cmd_namelabels(&args[1..]),
        "datefeatures" => cmd_datefeatures(&args[1..]),
        "datelabels" => cmd_datelabels(&args[1..]),
        "help" | "-h" | "--help" => {
            usage();
            Ok(())
        }
        other => Err(format!("unknown command: {other}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn usage() {
    eprintln!(
        "rustgrobid <command>

  header --alto <file.xml> --pieces <oracle.json> --grobid-home <dir>
         [--model <model.wapiti>] [--compare <oracle.json>] [--out <file.json>]

  zones --alto <file.xml> --grobid-home <dir> --compare <oracle.json>
  fulltext --alto <file.xml> --grobid-home <dir> --compare <oracle.json>
  monographfeatures --alto <file.xml> --grobid-home <dir> [--compare <oracle.json>]
  references --alto <file.xml> --grobid-home <dir> --compare <oracle.json>

  models --grobid-home <dir>

`segmentation` rebuilds the line-level segmentation features from an ALTO file:

  segmentation --alto <file.xml> --grobid-home <dir>
               [--model <model.wapiti>] [--compare <oracle.json>] [--out <file.json>]

`header` rebuilds the header feature block from an ALTO file and compares it to
the block the Java implementation produced for the same document."
    );
}

fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(|s| s.as_str())
}

fn canonicalize_generated_ids(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let mut out = String::with_capacity(value.len());
    let mut index = 0usize;
    while index < chars.len() {
        let generated = chars[index] == '_'
            && index > 0
            && (chars[index - 1] == '#' || chars[index - 1] == '"' || chars[index - 1] == ' ')
            && index + 8 <= chars.len()
            && chars[index + 1..index + 8]
                .iter()
                .all(|ch| ch.is_ascii_alphanumeric())
            && (index + 8 == chars.len()
                || chars[index + 8] == '"'
                || chars[index + 8] == ' '
                || chars[index + 8] == '\n');
        if generated {
            out.push_str("_KEY");
            index += 8;
        } else {
            out.push(chars[index]);
            index += 1;
        }
    }
    out
}

fn canonicalize_funder_order(value: &str) -> String {
    let mut blocks: Vec<&str> = Vec::new();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative_start) = value[cursor..].find("<funder") {
        let start = cursor + relative_start;
        let Some(relative_end) = value[start..].find("</funder>") else {
            break;
        };
        let end = start + relative_end + "</funder>".len();
        blocks.push(&value[start..end]);
        spans.push((start, end));
        cursor = end;
    }
    if blocks.len() < 2 {
        return value.to_string();
    }
    blocks.sort_unstable();
    let first = spans[0].0;
    let last = spans[spans.len() - 1].1;
    let mut out = String::with_capacity(value.len());
    out.push_str(&value[..first]);
    for block in blocks {
        out.push_str(block.trim());
        out.push('\n');
    }
    out.push_str(value[last..].trim_start());
    out
}

fn normalize_tei(value: &str) -> String {
    let mut value = value.to_string();
    if let Some(start) = value.find("<application") {
        if let Some(end_rel) = value[start..].find('>') {
            let end = start + end_rel;
            let tag = value[start..end].to_string();
            if let Some(attr) = tag.find("when=\"") {
                let attr_start = start + attr + 6;
                if let Some(close) = value[attr_start..].find('"') {
                    value.replace_range(attr_start..attr_start + close, "");
                }
            }
        }
    }
    let mut out = String::with_capacity(value.len());
    let mut last_was_space = false;
    for ch in value.chars() {
        if ch.is_whitespace() {
            last_was_space = true;
        } else {
            if last_was_space
                && !out.is_empty()
                && !out.ends_with('>')
                && ch != '<'
            {
                out.push(' ');
            }
            last_was_space = false;
            out.push(ch);
        }
    }
    canonicalize_funder_order(&canonicalize_generated_ids(out.trim()))
}

fn clean_abstract_tokens(tokens: &[grobid_core::layout::LayoutToken]) -> Vec<grobid_core::layout::LayoutToken> {
    const ABSTRACT_PREFIXES: [&str; 5] = ["abstract", "summary", "résumé", "abrégé", "a b s t r a c t"];
    const DELIMITERS: [&str; 22] = [
        ".", ",", ";", ":", "(", ")", "[", "]", "{", "}", "<", ">", "!", "?", "-", "_", "/", "\\",
        "\"", "'", "|", "=",
    ];
    let mut index = 0usize;
    while index < tokens.len() {
        let text = grobid_core::unicode::normalize_space(&tokens[index].text.to_lowercase());
        if text.is_empty() || DELIMITERS.contains(&text.as_str()) {
            index += 1;
            continue;
        }
        if !ABSTRACT_PREFIXES.contains(&text.as_str()) {
            break;
        }
        index += 1;
    }
    tokens[index..].to_vec()
}

fn annotate_funding_text(
    text: &str,
    model: &grobid_crf::CrfModel,
    lexicon: &grobid_core::lexicon::Lexicon,
) -> String {
    let text = grobid_core::unicode::normalise_text(text);
    let tokens = grobid_core::analyzer::tokenize_with_layout_token(&text);
    let mut spans: Vec<(usize, usize, String)> = Vec::new();
    if let Some((annotations, _)) = grobid_engine::funding::processing_tokens(&tokens, model, lexicon)
    {
        let mut pos = 0usize;
        for annotation in annotations {
            let Some(relative) = text[pos..].find(&annotation.text) else {
                continue;
            };
            let start = pos + relative;
            let end = start + annotation.text.len();
            let mut tag = format!("<rs type=\"{}\"", annotation.kind);
            if let Some(subtype) = annotation.subtype.as_deref() {
                tag.push_str(&format!(" subtype=\"{subtype}\""));
            }
            tag.push('>');
            spans.push((start, end, format!("{tag}{}</rs>", grobid_core::unicode::xml_encode(&annotation.text))));
            pos = end;
        }
    }
    let mut boundaries = Vec::with_capacity(tokens.len() + 1);
    boundaries.push(0usize);
    for token in &tokens {
        let last = *boundaries.last().unwrap();
        boundaries.push(last + token.text.len());
    }
    if std::env::var_os("GROBID_TRACE_URL").is_some() && text.contains("lambda") {
        eprintln!("URL TEXT {:?}", text);
        eprintln!("URL HITS {:?}", lexicon.token_positions_url_pattern(&tokens));
    }
    for position in lexicon.token_positions_url_pattern(&tokens) {
        if std::env::var_os("GROBID_TRACE_URL").is_some() {
            eprintln!("URL POS {:?} TOKENS {:?}", position, tokens.iter().map(|t| t.text.as_str()).collect::<Vec<_>>());
        }
        let Some(&start) = boundaries.get(position.start) else {
            continue;
        };
        let Some(&end) = boundaries.get(position.end + 1) else {
            continue;
        };
        if start >= end || end > text.len() {
            continue;
        }
        let raw = &text[start..end];
        let url = raw.trim();
        if url.is_empty() {
            continue;
        }
        let target = url.replace(' ', "");
        spans.push((
            start,
            end,
            format!(
                "<ref type=\"url\" target=\"{}\">{}</ref>",
                grobid_core::unicode::xml_encode(&target),
                grobid_core::unicode::xml_encode(url)
            ),
        ));
    }
    spans.sort_by_key(|span| span.0);
    let mut out = String::new();
    let mut pos = 0usize;
    for (start, end, markup) in spans {
        if start < pos || end > text.len() {
            continue;
        }
        out.push_str(&grobid_core::unicode::xml_encode(&text[pos..start]));
        out.push_str(&markup);
        pos = end;
    }
    out.push_str(&grobid_core::unicode::xml_encode(&text[pos..]));
    out
}

fn render_funding_section(
    section: &grobid_engine::bodyassembly::Section,
    model: &grobid_crf::CrfModel,
    lexicon: &grobid_core::lexicon::Lexicon,
    xmlns: bool,
) -> String {
    let mut out = String::new();
    if xmlns {
        out.push_str("<div xmlns=\"http://www.tei-c.org/ns/1.0\">");
    } else {
        out.push_str("<div>");
    }
    if section.level > 0 {
        out.push_str("<head");
        if !section.number.is_empty() {
            out.push_str(&format!(" n=\"{}\"", grobid_core::unicode::xml_encode(&section.number)));
        }
        out.push('>');
        out.push_str(&grobid_core::unicode::xml_encode(&section.head));
        out.push_str("</head>");
    }
    for paragraph in &section.paragraphs {
        out.push_str("<p>");
        out.push_str(&annotate_funding_text(&paragraph.text(), model, lexicon));
        out.push_str("</p>");
    }
    out.push_str("</div>");
    out
}

fn mark_rendered_urls(rendered: &str) -> String {
    let bytes = rendered.as_bytes();
    let mut matches: Vec<(usize, usize)> = Vec::new();
    let mut index = 0usize;
    let mut in_tag = false;
    while index < bytes.len() {
        match bytes[index] {
            b'<' => {
                in_tag = true;
                index += 1;
                continue;
            }
            b'>' => {
                in_tag = false;
                index += 1;
                continue;
            }
            _ => {}
        }
        if !in_tag
            && rendered.is_char_boundary(index)
            && (rendered[index..].starts_with("http://")
                || rendered[index..].starts_with("https://")
                || rendered[index..].starts_with("ftp://"))
        {
            let start = index;
            let mut end = start;
            while end < bytes.len() {
                let ch = rendered[end..].chars().next().unwrap();
                if ch.is_whitespace() || ch == '<' || ch == '"' {
                    break;
                }
                end += ch.len_utf8();
            }
            matches.push((start, end));
            index = end;
            continue;
        }
        index += 1;
    }
    let mut output = rendered.to_string();
    for (mut start, mut end) in matches.into_iter().rev() {
        while end > start {
            let last = rendered[..end].chars().next_back().unwrap();
            if ".,;:)]}".contains(last) {
                end -= last.len_utf8();
            } else {
                break;
            }
        }
        let mut url = &rendered[start..end];
        if start > 0 && rendered.as_bytes()[start - 1] == b' ' {
            start -= 1;
            url = &rendered[start + 1..end];
        }
        let replacement = format!(
            "<ref type=\"url\" target=\"{}\">{}</ref>",
            grobid_core::unicode::xml_encode(url),
            grobid_core::unicode::xml_encode(url)
        );
        output.replace_range(start..end, &replacement);
    }
    output
}

fn zone_sections(
    doc: &grobid_core::layout::Document,
    pieces: &[grobid_core::layout::DocumentPiece],
    fulltext_model: &grobid_crf::CrfModel,
    lexicon: &grobid_core::lexicon::Lexicon,
    bib_ref_callout_type: &str,
    known_labels: &std::collections::HashSet<String>,
) -> Vec<grobid_engine::bodyassembly::Section> {
    let factory = grobid_engine::FeatureFactory::new(lexicon);
    let Some(features) = grobid_engine::fulltext::get_body_text_featured_with_callout_info(
        doc,
        pieces,
        &factory,
        bib_ref_callout_type,
        known_labels,
    ) else {
        return Vec::new();
    };
    if features.is_empty() {
        return Vec::new();
    }
    let labelled = fulltext_model.label(&features);
    let labelled =
        grobid_engine::labelutils::post_process_fulltext_fix_invalid_table_or_figure(&labelled);
    let tokens = grobid_engine::fulltext::get_body_tokenizations(doc, pieces);
    grobid_engine::bodyassembly::assemble(&labelled, &tokens, &[])
}

fn zone_fundings(
    doc: &grobid_core::layout::Document,
    pieces: &[grobid_core::layout::DocumentPiece],
    fulltext_model: &grobid_crf::CrfModel,
    funding_model: &grobid_crf::CrfModel,
    lexicon: &grobid_core::lexicon::Lexicon,
    bib_ref_callout_type: &str,
    known_labels: &std::collections::HashSet<String>,
) -> Vec<grobid_core::data::Funding> {
    let sections = zone_sections(
        doc,
        pieces,
        fulltext_model,
        lexicon,
        bib_ref_callout_type,
        known_labels,
    );
    if std::env::var_os("GROBID_TRACE_ACK").is_some() {
        for section in &sections {
            eprintln!(
                "ACK HEAD level={} num={:?} head={:?}",
                section.level, section.number, section.head
            );
            for paragraph in &section.paragraphs {
                eprintln!("ACK P {:?}", paragraph.text());
            }
        }
    }
    let mut fundings = Vec::new();
    let tokens = grobid_engine::fulltext::get_body_tokenizations(doc, pieces);
    let raw_text = grobid_core::layout::Document::normalize_tokens_text(&tokens);
    let raw_text = raw_text.split_whitespace().collect::<Vec<_>>().join(" ");
    for section in sections {
        for paragraph in section.paragraphs {
            let text = paragraph.text();
            if text.trim().is_empty() {
                continue;
            }
            if let Some((_, parsed)) = grobid_engine::funding::processing_string(
                &text,
                funding_model,
                lexicon,
            ) {
                fundings.extend(parsed.fundings);
            }
        }
    }
    if !grobid_engine::tei::java_compat() {
        complete_funder_names(&mut fundings, &raw_text);
    }
    if fundings.is_empty() && !grobid_engine::tei::java_compat() {
        let text = raw_text.as_str();
        if !text.trim().is_empty() {
            if let Some((_, mut parsed)) =
                grobid_engine::funding::processing_string(text, funding_model, lexicon)
            {
                complete_funder_names(&mut parsed.fundings, text);
                fundings.extend(parsed.fundings);
            }
        }
    }
    fundings
}

fn complete_funder_names(fundings: &mut [grobid_core::data::Funding], text: &str) {
    let lower = text.to_lowercase();
    for funding in fundings {
        let Some(funder) = funding.funder.as_mut() else {
            continue;
        };
        let Some(name) = funder.full_name.clone() else {
            continue;
        };
        let Some(position) = lower.find(&name.to_lowercase()) else {
            continue;
        };
        let tail = text[position + name.len()..].trim_start();
        let stop = tail
            .find(|ch: char| matches!(ch, '(' | ',' | ';' | '.' | '\n'))
            .unwrap_or(tail.len());
        let extension = tail[..stop].trim();
        let words = extension.split_whitespace().count();
        if extension.is_empty()
            || words > 6
            || !extension
                .chars()
                .next()
                .map(|ch| ch.is_uppercase())
                .unwrap_or(false)
        {
            continue;
        }
        funder.full_name = Some(format!("{name} {extension}"));
    }
}

fn squeeze_doi_spaces(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (index, ch) in chars.iter().copied().enumerate() {
        if ch.is_whitespace() {
            let previous = chars[..index].iter().rev().copied().find(|c| !c.is_whitespace());
            let next = chars[index + 1..].iter().copied().find(|c| !c.is_whitespace());
            let punctuation = |value: Option<char>| {
                value
                    .map(|c| matches!(c, '.' | '/' | '-' | '_'))
                    .unwrap_or(false)
            };
            if punctuation(previous) || punctuation(next) {
                continue;
            }
            if out.ends_with(' ') {
                continue;
            }
        }
        out.push(ch);
    }
    out
}

fn find_doi(text: &str, require_label: bool) -> Option<String> {
    let text = squeeze_doi_spaces(text);
    let bytes = text.as_bytes();
    let mut best: Option<(u8, String)> = None;
    for start in 0..bytes.len() {
        if !text.is_char_boundary(start)
            || !text
                .get(start..)
                .map(|value| value.starts_with("10."))
                .unwrap_or(false)
        {
            continue;
        }
        let mut end = start + 3;
        while end < bytes.len() {
            let Some(ch) = text.get(end..).and_then(|value| value.chars().next()) else {
                break;
            };
            if ch.is_ascii_alphanumeric() || matches!(ch, '/' | '.' | '-' | '_' | ';' | ':') {
                end += ch.len_utf8();
            } else {
                break;
            }
        }
        let Some(candidate) = text.get(start..end) else {
            continue;
        };
        let candidate = candidate.trim_end_matches(['.', ',', ';', ':', ')', ']', '}']);
        let Some(slash) = candidate.get(3..).and_then(|value| value.find('/')) else {
            continue;
        };
        let Some(prefix) = candidate.get(3..3 + slash) else {
            continue;
        };
        if !(4..=9).contains(&prefix.len()) || !prefix.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let suffix = candidate.get(3 + slash + 1..).unwrap_or("");
        if suffix
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric())
            .count()
            < 4
        {
            continue;
        }
        let mut before_start = start.saturating_sub(60);
        while before_start > 0 && !text.is_char_boundary(before_start) {
            before_start -= 1;
        }
        let Some(before) = text.get(before_start..start) else {
            continue;
        };
        let before = before.to_lowercase();
        let labelled = before.contains("doi") || before.contains("doi.org");
        if require_label && !labelled {
            continue;
        }
        let score = if labelled { 2 } else { 1 };
        if best
            .as_ref()
            .map(|(current, _)| score > *current)
            .unwrap_or(true)
        {
            best = Some((score, candidate.to_string()));
        }
    }
    best.map(|(_, doi)| doi)
}

/// Corrected output keeps the title printed on Chinese report covers even when
/// the header model tags the label line as ordinary text.
fn compact_match_text(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>()
        .to_lowercase()
}

fn compact_cjk_spaces(value: &str) -> String {    let chars: Vec<char> = value.chars().collect();
    let mut out = String::with_capacity(value.len());
    for (index, ch) in chars.iter().copied().enumerate() {
        if ch.is_whitespace() {
            let previous = chars[..index].iter().rev().copied().find(|c| !c.is_whitespace());
            let next = chars[index + 1..].iter().copied().find(|c| !c.is_whitespace());
            let is_cjk = |c: Option<char>| {
                c.map(|value| ('\u{4e00}'..='\u{9fff}').contains(&value))
                    .unwrap_or(false)
            };
            if is_cjk(previous) && is_cjk(next) {
                continue;
            }
            let is_cjk_punct = |value: Option<char>| {
                value
                    .map(|value| matches!(value, '，' | '。' | '；' | '：' | '、' | '（' | '）' | '《' | '》'))
                    .unwrap_or(false)
            };
            if is_cjk_punct(previous) || is_cjk_punct(next) {
                continue;
            }
            if previous
                .map(|value| matches!(value, '-' | '/' | '–'))
                .unwrap_or(false)
                || next
                    .map(|value| matches!(value, '-' | '/' | '–'))
                    .unwrap_or(false)
            {
                continue;
            }
        }
        out.push(ch);
    }
    out
}

fn strip_abstract_heading(value: &str) -> String {
    let mut value = value.trim();
    for prefix in ["abstract", "Abstract", "ABSTRACT", "摘 要", "摘要"] {
        if let Some(rest) = value.strip_prefix(prefix) {
            value = rest.trim_start_matches([':', '：', ' ', '—', '–', '-', '\u{f02d}']);
            break;
        }
    }
    value.trim().to_string()
}

#[derive(Clone)]
struct LayoutLine {
    page: i32,
    text: String,
    font_size: f64,
    y: f64,
}

fn layout_lines(doc: &grobid_core::layout::Document) -> Vec<LayoutLine> {
    fn flush(
        lines: &mut Vec<LayoutLine>,
        text: &mut String,
        page: &mut i32,
        font_size: &mut f64,
        y: &mut f64,
    ) {
        let value = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !value.is_empty() {
            lines.push(LayoutLine {
                page: *page,
                text: value,
                font_size: *font_size,
                y: *y,
            });
        }
        text.clear();
        *font_size = 0.0;
        *y = f64::MAX;
    }

    let mut lines = Vec::new();
    let mut text = String::new();
    let mut page = 0;
    let mut font_size = 0.0;
    let mut y = f64::MAX;
    let mut line_height: f64 = 0.0;
    for token in &doc.tokenizations {
        if token.page > 3 {
            continue;
        }
        let part = token.text.trim();
        if part.is_empty() {
            if token.new_line_after {
                flush(&mut lines, &mut text, &mut page, &mut font_size, &mut y);
                line_height = 0.0;
            }
            continue;
        }
        let token_y = token.y.max(0.0);
        let token_height: f64 = token.height.max(0.0);
        if !text.is_empty()
            && (token.page != page
                || (token_y - y).abs() > (line_height.max(token_height) * 0.6).max(2.0))
        {
            flush(&mut lines, &mut text, &mut page, &mut font_size, &mut y);
            line_height = 0.0;
        }
        if text.is_empty() {
            page = token.page;
            y = token_y;
        } else {
            text.push(' ');
        }
        text.push_str(part);
        font_size = font_size.max(token.font_size);
        y = y.min(token_y);
        line_height = line_height.max(token_height);
        if token.new_line_after {
            flush(&mut lines, &mut text, &mut page, &mut font_size, &mut y);
            line_height = 0.0;
        }
    }
    flush(&mut lines, &mut text, &mut page, &mut font_size, &mut y);
    lines
}

fn title_boilerplate(value: &str) -> bool {
    if value
        .trim_start()
        .chars()
        .next()
        .map(|ch| matches!(ch, '•' | '●' | '▪' | '◦'))
        .unwrap_or(false)
    {
        return true;
    }
    let lower = value.to_lowercase();
    [
        "contents lists",
        "journal homepage",
        "www.",
        "sciencedirect",
        "elsevier",
        "springer",
        "wiley",
        "rsc.li",
        "received",
        "accepted",
        "article info",
        "article history",
        "available online",
        "abstract",
        "keywords",
        "key words",
        "original article",
        "contents",
        "issn",
        "doi:",
        "doi.org",
        "https://",
        "http://",
        "rare metals",
        "chemical letters",
        "chinese chemical letters",
        "abstracts",
        "copyright",
        "an international journal",
        "international journal",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        || lower.starts_with("journal of ")
        || lower == "paper"
        || lower == "communication"
        || lower == "transactions"
        || lower == "dalton"
}

fn title_like(value: &str) -> bool {
    let count = value.chars().count();
    if !(4..=300).contains(&count) || title_boilerplate(value) {
        return false;
    }
    let letters = value
        .chars()
        .filter(|ch| ch.is_alphabetic() || ('\u{4e00}'..='\u{9fff}').contains(ch))
        .count();
    let cjk = value
        .chars()
        .filter(|ch| ('\u{4e00}'..='\u{9fff}').contains(ch))
        .count();
    let words = value.split_whitespace().count();
    let compact_english = !value.contains(char::is_whitespace) && letters >= 12;
    letters >= 4
        && (cjk >= 6 || words >= 5 || compact_english || value.contains(':'))
        && !value.chars().all(|ch| ch.is_ascii_digit())
}

fn author_like_line(value: &str) -> bool {
    let parts = value.split(',').collect::<Vec<_>>();
    if parts.len() >= 3
        && parts
            .iter()
            .all(|part| part.split_whitespace().count() <= 4)
    {
        return true;
    }
    let digits = value.chars().filter(|ch| ch.is_ascii_digit()).count();
    parts.len() >= 2 && digits > 0 && value.chars().count() < 40
}

fn abstract_looks_like_author(value: &str) -> bool {
    if value.chars().count() >= 300 {
        return false;
    }
    let bracket_letters = value
        .match_indices('[')
        .filter_map(|(index, _)| {
            let rest = value.get(index + 1..)?;
            let end = rest.find(']')?;
            Some(rest.get(..end).unwrap_or("").trim())
        })
        .filter(|marker| {
            marker.len() == 1
                && marker
                    .chars()
                    .all(|ch| ch.is_ascii_alphabetic())
        })
        .count();
    bracket_letters >= 2 && value.matches(',').count() >= 2 && !value.contains('.')
}

fn abstract_looks_like_highlights(value: &str) -> bool {
    let trimmed = value.trim_start();
    trimmed.starts_with('•')
        || trimmed.starts_with('●')
        || trimmed.to_lowercase().starts_with("highlights")
        || (value.chars().count() < 300 && (value.contains('•') || value.contains('●')))
}

fn abstract_looks_like_header_block(value: &str) -> bool {
    value.contains("H I G H L I G H T S")
        || value.contains("HIGHLIGHTS")
        || value.contains("A R T I C L E  I N F O")
        || (affiliation_like_line(value) && value.matches('•').count() >= 2)
}

fn affiliation_like_line(value: &str) -> bool {
    let lower = value.to_lowercase();
    [
        "university",
        "institute",
        "laboratory",
        "college",
        "department",
        "academy",
        "school",
        "state key",
        "center",
        "centre",
        "理工大学",
        "大学",
        "学院",
        "研究所",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn title_continuation_like(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && value.chars().count() <= 200
        && !title_boilerplate(value)
        && !author_like_line(value)
        && value.chars().any(|ch| ch.is_alphabetic())
}

fn title_is_journal(value: &str) -> bool {
    let lower = value.to_lowercase();
    lower == "chinese chemical letters"
        || lower == "transactions"
        || lower == "dalton"
        || lower.starts_with("rsc.li")
        || lower.contains("new carbon materials")
        || lower.contains("abstracts")
}

fn trim_title_author_suffix(value: &str) -> String {
    let mut title = value.to_string();
    for marker in [" 1 ,", " 2 ,", " a ,", " b ,", " c ,"] {
        if let Some(position) = title.find(marker) {
            let before = &title[..position];
            let mut words = before.split_whitespace().collect::<Vec<_>>();
            if words.len() > 2 {
                words.truncate(words.len() - 2);
                title = words.join(" ");
                break;
            }
        }
    }
    if let Some(position) = title.find(" * †") {
        let before = &title[..position];
        let mut words = before.split_whitespace().collect::<Vec<_>>();
        if words.len() > 2 {
            words.truncate(words.len() - 2);
            title = words.join(" ");
        }
    }
    let date_prefix = title
        .split_whitespace()
        .take(3)
        .collect::<Vec<_>>()
        .join(" ");
    let date_parts = date_prefix.split_whitespace().collect::<Vec<_>>();
    if date_parts.len() == 3
        && date_parts[0].chars().all(|ch| ch.is_ascii_digit())
        && date_parts[1].chars().all(|ch| ch.is_ascii_alphabetic())
        && date_parts[2].chars().all(|ch| ch.is_ascii_digit())
    {
        title = title[date_prefix.len()..].trim().to_string();
    }
    title
}

fn clean_title_text(value: &str) -> String {
    let mut title = compact_cjk_spaces(value.trim());
    if let Some(rest) = title.strip_prefix("z ") {
        title = rest.trim().to_string();
    }
    if let Some(position) = title.find(" inc. ") {
        title = title[position + " inc. ".len()..].trim().to_string();
    }
    for prefix in ["Nanomaterials & Polymers ", "Nanomaterials and Polymers "] {
        if let Some(rest) = title.strip_prefix(prefix) {
            title = rest.trim().to_string();
            break;
        }
    }
    if let Some(position) = title.to_lowercase().rfind("abstracts") {
        let suffix = title[position + "abstracts".len()..].trim();
        if suffix.chars().count() >= 12 {
            title = suffix.to_string();
        }
    }
    if let Some(bracket) = title.rfind(']') {
        let suffix = title[bracket + 1..].trim();
        if suffix.chars().count() >= 12 {
            title = suffix.to_string();
        }
    }
    if let Some(position) = title.find(") ") {
        let prefix = &title[..position + 1];
        let has_year = prefix
            .split(|ch: char| !ch.is_ascii_digit())
            .any(|part| {
                part.len() == 4 && (part.starts_with("19") || part.starts_with("20"))
            });
        if has_year {
            let suffix = title[position + 2..]
                .trim_start_matches(|ch: char| ch.is_ascii_digit() || ch.is_whitespace())
                .trim();
            if suffix.chars().count() >= 12 {
                title = suffix.to_string();
            }
        }
    }
    let lower = title.to_lowercase();
    if lower.ends_with(" abstract") {
        title.truncate(title.len() - " abstract".len());
        title = title.trim().to_string();
    }
    title = trim_title_author_suffix(&title);
    title = title
        .trim()
        .trim_end_matches(['*', '†', '‡', '#'])
        .trim()
        .to_string();
    title
}

fn title_from_tiny_layout(lines: &[LayoutLine]) -> Option<String> {
    let mut best: Option<usize> = None;
    for (index, line) in lines.iter().enumerate() {
        if line.page != 1 || !(1.5..=8.0).contains(&line.font_size) {
            continue;
        }
        let count = line.text.chars().count();
        if count < 20
            || !title_like(&line.text)
            || title_boilerplate(&line.text)
            || title_is_journal(&line.text)
            || author_like_line(&line.text)
            || affiliation_like_line(&line.text)
        {
            continue;
        }
        if best
            .map(|current| count > lines[current].text.chars().count())
            .unwrap_or(true)
        {
            best = Some(index);
        }
    }
    let best = best?;
    let font_size = lines[best].font_size;
    let mut title = clean_title_text(&lines[best].text);
    for line in lines.iter().skip(best + 1) {
        if line.page != 1
            || (line.font_size - font_size).abs() > 0.25
            || !title_continuation_like(&line.text)
        {
            break;
        }
        title.push(' ');
        title.push_str(line.text.trim());
    }
    let title = clean_title_text(&title);
    if title_like(&title) {
        Some(title)
    } else {
        None
    }
}

fn title_from_layout(doc: &grobid_core::layout::Document) -> Option<String> {
    let lines = layout_lines(doc)
        .into_iter()
        .filter(|line| line.page == 1)
        .collect::<Vec<_>>();
    if lines.len() < 2 {
        return None;
    }
    let mut sizes = lines.iter().map(|line| line.font_size).collect::<Vec<_>>();
    sizes.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = sizes[sizes.len() / 2];
    let threshold = (median * 1.15).max(10.5);
    let mut best: Option<usize> = None;
    for (index, line) in lines.iter().enumerate() {
        if line.font_size + 0.01 < threshold
            || line.y > 0.7 * lines.iter().map(|line| line.y).fold(0.0, f64::max).max(1.0)
            || !title_like(&line.text)
            || title_is_journal(&line.text)
            || author_like_line(&line.text)
        {
            continue;
        }
        best = match best {
            Some(current) if lines[current].font_size >= line.font_size => Some(current),
            _ => Some(index),
        };
    }
    let best = match best {
        Some(index) if !title_is_journal(&lines[index].text) => index,
        _ => return title_from_tiny_layout(&lines),
    };
    let font_size = lines[best].font_size;
    let mut title = clean_title_text(&lines[best].text);
    for line in lines.iter().skip(best + 1) {
        if title.chars().count() > 280
            || line.font_size + 0.1 < font_size * 0.85
            || !title_continuation_like(&line.text)
        {
            break;
        }
        title.push(' ');
        title.push_str(line.text.trim());
    }
    let title = clean_title_text(&title);
    if title_like(&title) {
        Some(title)
    } else {
        None
    }
}

fn should_replace_title(current: &str, candidate: &str) -> bool {
    if current.is_empty() {
        return true;
    }
    if candidate == current {
        return false;
    }
    if current
        .trim_start()
        .chars()
        .next()
        .map(|ch| matches!(ch, '•' | '●' | '▪' | '◦'))
        .unwrap_or(false)
    {
        return true;
    }
    if title_is_journal(current) {
        return true;
    }
    if candidate.contains(current) && candidate.chars().count() > current.chars().count() + 8 {
        return true;
    }
    let lower = current.to_lowercase();
    if lower.starts_with("z ")
        || lower.contains("materials science inc")
        || lower.contains("abstract")
        || lower.contains("new carbon materials")
    {
        return true;
    }
    if current.chars().count() > 220 && candidate.chars().count() < current.chars().count() {
        return true;
    }
    const CONTINUATIONS: &[&str] = &[
        "with", "as", "for", "from", "by", "in", "of", "on", "to", "using",
        "derived", "prepared", "yolk-shell", "porous", "material", "composite",
        "through", "via", "based", "towards", "toward",
    ];
    let first = current
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|ch: char| !ch.is_alphabetic())
        .to_lowercase();
    CONTINUATIONS.contains(&first.as_str())
        && !candidate.to_lowercase().starts_with(&first)
}

fn title_from_marker(text: &str) -> Option<String> {
    for marker in ["题 目", "题目"] {
        let Some(position) = text.find(marker) else {
            continue;
        };
        let mut rest = text[position + marker.len()..].trim_start();
        rest = rest.trim_start_matches([':', '：', ' ']);
        let end = ["姓 名", "姓名", "学 院", "学院", "专 业", "专业", "学 号", "学号", "摘 要", "摘要"]
            .iter()
            .filter_map(|label| rest.find(label))
            .min()
            .unwrap_or(rest.len());
        let title = compact_cjk_spaces(rest[..end].trim());
        if (4..=200).contains(&title.chars().count()) {
            return Some(title);
        }
    }
    None
}

fn recover_title(biblio: &mut grobid_core::data::BiblioItem, doc: &grobid_core::layout::Document) {
    if grobid_engine::tei::java_compat() {
        return;
    }
    let current = biblio.title.as_deref().map(str::trim).unwrap_or("");
    let text = doc
        .tokenizations
        .iter()
        .filter(|token| token.page <= 1)
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let candidate = title_from_marker(&text).or_else(|| {
        if title_is_journal(current) {
            title_from_tiny_layout(&layout_lines(doc))
        } else {
            title_from_layout(doc)
        }
    });
    if let Some(candidate) = candidate {
        if should_replace_title(current, &candidate) {
            biblio.title = Some(candidate);
            return;
        }
    }
    let cleaned = clean_title_text(current);
    if !cleaned.is_empty() && cleaned != current {
        biblio.title = Some(cleaned);
    }
}

fn abstract_from_layout(doc: &grobid_core::layout::Document, title: &str) -> Option<String> {
    if title.is_empty() {
        return None;
    }
    let lines = layout_lines(doc);
    let title_prefix = compact_match_text(
        &title
            .split_whitespace()
            .take(4)
            .collect::<Vec<_>>()
            .join(" "),
    );
    if title_prefix.is_empty() {
        return None;
    }
    let start = lines
        .iter()
        .position(|line| compact_match_text(&line.text).contains(&title_prefix))?;
    let mut parts = Vec::new();
    let mut started = false;
    for line in lines.iter().skip(start + 1) {
        let lower = line.text.to_lowercase();
        if lower.contains("introduction") || lower.starts_with("1 introduction") {
            if started {
                break;
            }
            continue;
        }
        let mut line_text = line.text.clone();
        if !started {
            let heading = lower.starts_with("摘要") || lower.starts_with("abstract");
            let heading_only = lower == "摘要" || lower == "abstract";
            let min_length = if line
                .text
                .chars()
                .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch))
            {
                20
            } else {
                80
            };
            if heading_only {
                started = true;
                continue;
            }
            if !heading
                && (line.text.chars().count() < min_length
                    || title_boilerplate(&line.text)
                    || author_like_line(&line.text)
                    || affiliation_like_line(&line.text)
                    || line.text.trim_start().starts_with('('))
            {
                continue;
            }
            if heading {
                for prefix in ["abstract", "Abstract", "ABSTRACT", "摘 要", "摘要"] {
                    if let Some(rest) = line_text.strip_prefix(prefix) {
                        line_text = rest.trim_start_matches([':', '：', ' ', '—', '-']).to_string();
                        break;
                    }
                }
            }
            started = true;
        }
        if lower.contains("keywords")
            || lower.contains("key words")
            || lower.contains("关键词")
        {
            break;
        }
        if !line_text.trim().is_empty() {
            parts.push(line_text);
        }
        if parts.join(" ").chars().count() > 4000 {
            break;
        }
    }
    if !started {
        return None;
    }
    let candidate = strip_abstract_heading(&compact_cjk_spaces(parts.join(" ").trim()));
    let length = candidate.chars().count();
    if (80..=4000).contains(&length)
        && !abstract_looks_like_author(&candidate)
        && !abstract_looks_like_highlights(&candidate)
        && !abstract_looks_like_header_block(&candidate)
    {
        Some(candidate)
    } else {
        None
    }
}

fn expand_cjk_author_line(
    biblio: &mut grobid_core::data::BiblioItem,
    doc: &grobid_core::layout::Document,
) {
    if grobid_engine::tei::java_compat() {
        return;
    }
    let Some(authors) = biblio.full_authors.as_deref() else {
        return;
    };
    if authors.len() > 4 {
        return;
    }
    let surnames = authors
        .iter()
        .filter_map(|person| person.last_name.as_deref().map(str::trim))
        .filter(|name| {
            let cjk = name
                .chars()
                .filter(|ch| ('\u{4e00}'..='\u{9fff}').contains(ch))
                .count();
            (2..=6).contains(&cjk) && !name.chars().any(|ch| ch.is_ascii_digit())
        })
        .map(str::to_string)
        .collect::<Vec<_>>();
    if surnames.is_empty() {
        return;
    }
    let mut names = Vec::new();
    if authors.len() == 1 {
        if let Some(last) = authors[0].last_name.as_deref() {
            names.push(last.trim().to_string());
        }
        if let Some(role) = authors[0].title.as_deref() {
            for part in role.split([',', '，']) {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let cjk = part
                    .chars()
                    .filter(|ch| ('\u{4e00}'..='\u{9fff}').contains(ch))
                    .count();
                if (2..=6).contains(&cjk) && !part.chars().any(|ch| ch.is_ascii_digit()) {
                    names.push(part.to_string());
                }
            }
        }
    }
    if names.len() < 2 {
        for line in layout_lines(doc)
            .into_iter()
            .filter(|line| line.page == 1 && line.text.chars().count() < 100)
        {
            if !surnames.iter().any(|surname| line.text.contains(surname)) {
                continue;
            }
            let parts = line
                .text
                .split([',', '，'])
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>();
            if parts.len() < 2
                || !parts.iter().all(|part| {
                    let cjk = part
                        .chars()
                        .filter(|ch| ('\u{4e00}'..='\u{9fff}').contains(ch))
                        .count();
                    (2..=6).contains(&cjk)
                        && !part.chars().any(|ch| ch.is_ascii_digit())
                })
            {
                continue;
            }
            names = parts.into_iter().map(str::to_string).collect();
            break;
        }
    }
    if names.len() < 2 {
        return;
    }
    let expanded = names
        .into_iter()
        .map(|name| {
            let name = compact_cjk_spaces(&name);
            grobid_core::data::Person {
                last_name: Some(name.clone()),
                raw_name: Some(name),
                ..Default::default()
            }
        })
        .collect::<Vec<_>>();
    biblio.full_authors = Some(expanded);
}

/// Corrected output should not keep a journal cover title as the abstract.
/// When the header model copied an earlier page line, recover the paragraph
/// printed after an explicit `Abstract`/`摘要` heading.
fn recover_abstract(biblio: &mut grobid_core::data::BiblioItem, doc: &grobid_core::layout::Document) {
    if grobid_engine::tei::java_compat() {
        return;
    }
    if !biblio.abstract_tokens.is_empty() {
        let tokens = biblio
            .abstract_tokens
            .iter()
            .map(|token| token.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if abstract_looks_like_header_block(&tokens) {
            biblio.abstract_tokens.clear();
            biblio.labeled_abstract = None;
        }
    }
    if let Some(value) = biblio.abstract_.as_deref().map(str::trim).map(str::to_string) {
        let cleaned = strip_abstract_heading(&value);
        if cleaned != value {
            biblio.abstract_ = Some(cleaned);
            biblio.abstract_tokens.clear();
            biblio.labeled_abstract = None;
        }
    }
    if let Some(value) = biblio.abstract_.as_deref().map(str::trim).map(str::to_string) {
        if abstract_looks_like_header_block(&value) {
            biblio.abstract_ = None;
            biblio.abstract_tokens.clear();
            biblio.labeled_abstract = None;
        }
    }
    if let Some(value) = biblio.abstract_.as_deref().map(str::trim).map(str::to_string) {
        if abstract_looks_like_highlights(&value) {
            biblio.abstract_ = None;
            biblio.abstract_tokens.clear();
            biblio.labeled_abstract = None;
        }
    }
    if let Some(value) = biblio.abstract_.as_deref().map(str::trim).map(str::to_string) {
        if value.chars().count() < 300
            && !value.contains('.')
            && !value.contains('。')
            && abstract_looks_like_author(&value)
        {
            biblio.abstract_ = None;
            biblio.abstract_tokens.clear();
            biblio.labeled_abstract = None;
        }
    }
    let current = biblio.abstract_.as_deref().map(str::trim).unwrap_or("");
    let title = biblio.title.as_deref().map(str::trim).unwrap_or("");
    if current.chars().count() < 300 && !current.contains('.') && !current.contains('。') {
        if let Some(candidate) = abstract_from_layout(doc, title) {
            if candidate != title {
                biblio.abstract_ = Some(candidate);
                biblio.abstract_tokens.clear();
                biblio.labeled_abstract = None;
                return;
            }
        }
    }
    let text = doc
        .tokenizations
        .iter()
        .filter(|token| token.page <= 3)
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = text.to_lowercase();
    let marker = ["abstract", "摘 要", "摘要"]
        .iter()
        .filter_map(|needle| lower.find(needle).or_else(|| text.find(needle)))
        .min();
    let Some(marker) = marker else {
        if current.chars().count() < 300
            && !current.contains('.')
            && !current.contains('。')
        {
            if let Some(candidate) = abstract_from_layout(doc, title) {
                if candidate != title {
                    biblio.abstract_ = Some(candidate);
                    biblio.abstract_tokens.clear();
                    biblio.labeled_abstract = None;
                }
            }
        }
        return;
    };
    let mut needs_recovery = current.is_empty() || current.chars().count() < 300;
    if !needs_recovery && current.chars().count() > 40 {
        if let Some(position) = text.find(current) {
            if position < marker {
                needs_recovery = true;
            }
        }
    }
    if !needs_recovery {
        return;
    }
    let mut rest = text[marker..].trim_start();
    for prefix in ["abstract", "Abstract", "ABSTRACT", "摘 要", "摘要"] {
        if let Some(stripped) = rest.strip_prefix(prefix) {
            rest = stripped.trim_start();
            break;
        }
    }
    rest = rest.trim_start_matches([':', '：', ' ', '—', '-']);
    let end = ["introduction", "1. introduction", "keywords", "key words", "关键词", "acm reference"]
        .iter()
        .filter_map(|label| rest.to_lowercase().find(label))
        .min()
        .unwrap_or(rest.len());
    let candidate = strip_abstract_heading(&compact_cjk_spaces(rest[..end].trim()));
    let length = candidate.chars().count();
    if length < 80
        || length > 4000
        || candidate == title
        || abstract_looks_like_author(&candidate)
        || abstract_looks_like_highlights(&candidate)
        || abstract_looks_like_header_block(&candidate)
    {
        return;
    }
    biblio.abstract_ = Some(candidate);
    biblio.abstract_tokens.clear();
    biblio.labeled_abstract = None;
}

fn strip_abstract_title_prefix(biblio: &mut grobid_core::data::BiblioItem) {
    let Some(title) = biblio.title.as_deref().map(str::trim) else {
        return;
    };
    if title.is_empty() {
        return;
    }
    let Some(value) = biblio.abstract_.as_deref().map(str::trim) else {
        return;
    };
    if !value.starts_with(title) {
        return;
    }
    let rest = value[title.len()..].trim_start_matches([' ', '.', ':', '—', '–', '-']);
    if rest.chars().count() < 80 {
        return;
    }
    biblio.abstract_ = Some(rest.to_string());
    biblio.abstract_tokens.clear();
    biblio.labeled_abstract = None;
}

/// Cover pages often print the author after a `姓名` label while the header
/// model tags that line as body text.  Recover it only when no plausible
/// author survived, so normal article headers are never overridden.
fn recover_author(biblio: &mut grobid_core::data::BiblioItem, doc: &grobid_core::layout::Document) {
    if grobid_engine::tei::java_compat() {
        return;
    }
    let has_plausible_author = biblio
        .full_authors
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .any(grobid_engine::tei::plausible_person);
    if has_plausible_author {
        return;
    }
    let text = doc
        .tokenizations
        .iter()
        .filter(|token| token.page <= 1)
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    for marker in ["作者姓名", "作 者 姓 名", "姓 名", "姓名"] {
        let Some(position) = text.find(marker) else {
            continue;
        };
        let mut rest = text[position + marker.len()..].trim_start();
        rest = rest.trim_start_matches([':', '：', ' ']);
        let end = [
            "学 科", "学科", "专 业", "专业", "学 号", "学号", "指 导", "指导", "学 院", "学院",
            "完 成", "完成", "日 期", "日期", "摘 要", "摘要", "关键词", "目 录", "目录",
        ]
        .iter()
        .filter_map(|label| rest.find(label))
        .min()
        .unwrap_or(rest.len());
        let name = compact_cjk_spaces(rest[..end].trim());
        let chars = name.chars().count();
        if !(2..=12).contains(&chars) {
            continue;
        }
        let mut person = grobid_core::data::Person::new();
        person.last_name = Some(name.clone());
        person.raw_name = Some(name.clone());
        if !grobid_engine::tei::plausible_person(&person) {
            continue;
        }
        biblio.authors = Some(name);
        biblio.full_authors = Some(vec![person]);
        return;
    }
}

/// Corrected header metadata can lose a DOI that is printed in a separate
/// line or split across layout tokens.  Java keeps the raw token; recover a
/// syntactically valid DOI while leaving the Java-compat profile untouched.
fn recover_doi(
    biblio: &mut grobid_core::data::BiblioItem,
    header_tokens: &[LayoutToken],
    doc: &grobid_core::layout::Document,
) {
    if grobid_engine::tei::java_compat() {
        return;
    }
    if let Some(doi) = biblio.doi.as_deref().and_then(|value| find_doi(value, false)) {
        biblio.doi = Some(doi);
    } else {
        biblio.doi = None;
    }
    if biblio.doi.is_some() {
        return;
    }
    let header_text = header_tokens
        .iter()
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let page_text = doc
        .tokenizations
        .iter()
        .filter(|token| token.page <= 1)
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    if let Some(doi) = find_doi(&header_text, false).or_else(|| find_doi(&page_text, true)) {
        biblio.doi = Some(doi);
    }
}

fn cmd_processfulltext(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let comparator = arg(args, "--compare").is_some();
    let java_compat = args.iter().any(|value| value == "--java-compat")
        || (comparator && !args.iter().any(|value| value == "--corrected"));
    grobid_engine::tei::set_java_compat(java_compat);

    let alto = read_text_lossy(alto_path)?;
    let mut doc = grobid_alto::parse_alto(&alto)?;
    doc.calculate_page_main_areas();
    doc.produce_statistics();

    let lexicon = Lexicon::load(grobid_home)?;
    let seg_features =
        grobid_engine::get_all_lines_featured(&doc, &lexicon).ok_or("no blocks in document")?;
    let seg_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\segmentation\\model.wapiti"
    )))?;
    let seg_labelled = seg_model.label(&seg_features);
    let zones = grobid_engine::general_result_segmentation(&mut doc, &seg_labelled);
    let header_pieces = zones.get("<header>").cloned().unwrap_or_default();
    let body_pieces = zones.get("<body>").cloned().unwrap_or_default();

    let header_section = section_header_featured(&doc, &header_pieces, &lexicon)
        .ok_or("no header section: document has no blocks")?;
    let header_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\header\\model.wapiti"
    )))?;
    let header_labelled = header_model.label(&header_section.features);
    let name_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\name\\header\\model.wapiti"
    )))?;
    let affiliation_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\affiliation-address\\model.wapiti"
    )))?;
    let date_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\date\\model.wapiti"
    )))?;
    let header_models = grobid_engine::headerparse::HeaderModels {
        name_header: &name_model,
        affiliation: &affiliation_model,
        date: &date_model,
    };
    let mut biblio = grobid_engine::headerparse::parse_header(
        &header_labelled,
        &header_section.tokenizations,
        &header_models,
        &lexicon,
    );
    biblio.labeled_abstract = None;
    recover_title(&mut biblio, &doc);
    recover_abstract(&mut biblio, &doc);
    strip_abstract_title_prefix(&mut biblio);
    recover_author(&mut biblio, &doc);
    expand_cjk_author_line(&mut biblio, &doc);
    recover_doi(&mut biblio, &header_section.tokenizations, &doc);
    if std::env::var_os("GROBID_TRACE_FUNDING").is_some() {
        eprintln!("header funding={:?}", biblio.funding);
    }
    if let Some(funding_text) = biblio.funding.clone() {
        let funding_model = grobid_crf::CrfModel::load(Path::new(&format!(
            "{grobid_home}\\models\\funding-acknowledgement\\model.wapiti"
        )))?;
        if let Some((_, parsed)) =
            grobid_engine::funding::processing_string(&funding_text, &funding_model, &lexicon)
        {
            biblio.fundings = parsed.fundings;
        }
    }

    let factory = grobid_engine::FeatureFactory::new(&lexicon);
    let reference_pieces = zones.get("<references>").cloned().unwrap_or_default();

    // References: reference-segmenter -> entries -> citation parser -> TEI listBibl.
    // Parsed before body features because Java builds the reference marker
    // matcher from the extracted reference labels before labelling the body.
    let mut reference_items: Vec<grobid_core::data::BiblioItem> = Vec::new();
    let mut reference_ordinals: Vec<usize> = Vec::new();
    let mut reference_texts: Vec<String> = Vec::new();
    let mut reference_labels: Vec<String> = Vec::new();
    if !reference_pieces.is_empty() {
        let reference_features =
            grobid_engine::get_references_section_featured(&doc, &reference_pieces, &factory)
                .unwrap_or_default();
        if !reference_features.is_empty() {
            let reference_model = grobid_crf::CrfModel::load(Path::new(&format!(
                "{grobid_home}\\models\\reference-segmenter\\model.wapiti"
            )))?;
            let reference_labelled = reference_model.label(&reference_features);
            let mut reference_tokens: Vec<LayoutToken> = Vec::new();
            for piece in &reference_pieces {
                for index in piece.left.token_doc_pos..=piece.right.token_doc_pos {
                    if let Some(token) = doc.tokenizations.get(index) {
                        reference_tokens.push(token.clone());
                    }
                }
            }
            let entries = grobid_engine::get_extraction_result(&reference_tokens, &reference_labelled);
            let mut pairs: Vec<(String, String)> = entries
                .iter()
                .map(|entry| {
                    (
                        entry.label.clone().unwrap_or_default(),
                        entry.reference.clone(),
                    )
                })
                .filter(|(_, text)| !text.trim().is_empty())
                .collect();
            if let Some(first_labeled) = pairs
                .iter()
                .position(|(label, _)| !label.trim().is_empty())
            {
                pairs.drain(..first_labeled);
            }
            if std::env::var_os("GROBID_TRACE_REFS").is_some() {
                for (index, (label, text)) in pairs.iter().enumerate() {
                    eprintln!(
                        "entry {index} label={label:?} text={:?}",
                        text.chars().take(60).collect::<String>()
                    );
                }
            }
            reference_labels = pairs.iter().map(|(label, _)| label.clone()).collect();
            let texts: Vec<String> = pairs.drain(..).map(|(_, text)| text).collect();
            reference_texts = texts.clone();
            if !texts.is_empty() {
                let citation_model = grobid_crf::CrfModel::load(Path::new(&format!(
                    "{grobid_home}\\models\\citation\\model.wapiti"
                )))?;
                let name_citation = grobid_crf::CrfModel::load(Path::new(&format!(
                    "{grobid_home}\\models\\name\\citation\\model.wapiti"
                )))?;
                let context = grobid_engine::citation::CitationContext {
                    citation: &citation_model,
                    names: &name_citation,
                    dates: &date_model,
                    lexicon: &lexicon,
                };
                let parsed = grobid_engine::citation::processing_string_multiple(&texts, &context);
                for (ordinal, item) in parsed.into_iter().enumerate() {
                    let Some(item) = item else {
                        continue;
                    };
                    if item.title.is_some()
                        || item.authors.is_some()
                        || item.book_title.is_some()
                        || item.journal.is_some()
                        || item.pubnum.is_some()
                        || item.publication_date.is_some()
                        || item.doi.is_some()
                        || item.arxiv_id.is_some()
                        || item.page_range.is_some()
                        || item.volume_block.is_some()
                        || item.publisher.is_some()
                        || item
                            .full_authors
                            .as_ref()
                            .is_some_and(|authors| !authors.is_empty())
                    {
                        reference_items.push(item);
                        reference_ordinals.push(ordinal);
                    }
                }
            }
        }
    }

    let mut known_labels: std::collections::HashSet<String> = std::collections::HashSet::new();
    for raw in &reference_labels {
        let mut label = raw.trim();
        label = label.trim_start_matches(['(', '[', '{', '<', ',', '.', ' ', '\n']);
        label = label.trim_end_matches([')', ']', '}', '>', ',', '.', ':', ' ', '\n']);
        let cleaned: String = label
            .chars()
            .filter(|ch| !matches!(ch, '.' | '[' | ']' | '(' | ')' | '-' | ' '))
            .collect();
        if !cleaned.is_empty() {
            known_labels.insert(cleaned);
        }
    }
    // Java's `ReferenceMarkerMatcher.isKnownFirstAuthor` seeds callout features
    // with the exact first-author surname of every extracted reference.
    for item in &reference_items {
        if let Some(surname) = reference_first_author_surname(item) {
            known_labels.insert(surname);
        }
    }
    if std::env::var_os("GROBID_TRACE_KNOWNLABELS").is_some() {
        let mut labels: Vec<&String> = known_labels.iter().collect();
        labels.sort();
        eprintln!("known_labels={labels:?}");
    }

    let bib_ref_callout_type = infer_reference_callout_type(&reference_labels);
    let body_features = grobid_engine::get_body_text_featured_with_callout_info(
        &doc,
        &body_pieces,
        &factory,
        &bib_ref_callout_type,
        &known_labels,
    )
    .unwrap_or_default();
    if std::env::var_os("GROBID_TRACE_BODY").is_some() {
        eprintln!(
            "body_pieces={} features={} chars={}",
            body_pieces.len(),
            body_features.lines().count(),
            body_features.len()
        );
    }
    if std::env::var_os("GROBID_DUMP_BODY_FEATURES").is_some() {
        std::fs::write("oracle/work/body.features", &body_features).ok();
    }
    let fulltext_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\fulltext\\model.wapiti"
    )))?;
    if let Some(abstract_text) = biblio.abstract_.clone() {
        if !abstract_text.trim().is_empty() && !biblio.abstract_tokens.is_empty() {
            let cleaned = clean_abstract_tokens(&biblio.abstract_tokens);
            if let Some((labels, tokens)) =
                grobid_engine::fulltext::process_short(&doc, &cleaned, &factory, &fulltext_model)
            {
                biblio.labeled_abstract = Some(labels);
                biblio.abstract_tokens = tokens;
            }
        }
    }
    let body_labelled = if body_features.is_empty() {
        String::new()
    } else {
        fulltext_model.label(&body_features)
    };
    let body_tokens = grobid_engine::fulltext::get_body_tokenizations(&doc, &body_pieces);
    if std::env::var_os("GROBID_TRACE_ZONES").is_some() {
        eprintln!("zones={:?}", zones.keys().collect::<Vec<_>>());
    }
    let funding_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\funding-acknowledgement\\model.wapiti"
    )))?;
    if let Some(pieces) = zones.get("<acknowledgement>") {
        let mut merged = zone_fundings(
            &doc,
            pieces,
            &fulltext_model,
            &funding_model,
            &lexicon,
            &bib_ref_callout_type,
            &known_labels,
        );
        merged.append(&mut biblio.fundings);
        biblio.fundings = merged;
    }
    if let Some(pieces) = zones.get("<funding>") {
        biblio.fundings.extend(zone_fundings(
            &doc,
            pieces,
            &fulltext_model,
            &funding_model,
            &lexicon,
            &bib_ref_callout_type,
            &known_labels,
        ));
    }
    if std::env::var_os("GROBID_TRACE_FUNDING").is_some() {
        for funding in &biblio.fundings {
            eprintln!(
                "funding funder={:?} grant={:?} project={:?}",
                funding
                    .funder
                    .as_ref()
                    .and_then(|funder| funder.full_name.clone()),
                funding.grant_number,
                funding.project_full_name
            );
        }
    }
    let mut body_labelled =
        grobid_engine::labelutils::post_process_fulltext_fix_invalid_table_or_figure(&body_labelled);
    if std::env::var_os("GROBID_DUMP_BODY").is_some() {
        std::fs::write("oracle/work/body.labels", &body_labelled).ok();
    }

    let figure_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\figure\\model.wapiti"
    )))?;
    let mut figures = grobid_engine::cascade::process_figures(&body_labelled, &body_tokens, &figure_model, 0);
    let discarded_by_figure =
        grobid_engine::cascade::assign_graphic_objects_to_figures(&doc, &mut figures);
    for discarded in discarded_by_figure {
        if discarded.iter().any(|piece| !piece.is_empty()) {
            body_labelled = grobid_engine::labelutils::revert_discarded_tokens_in_main_results(
                &discarded,
                &body_labelled,
                "<figure>",
            );
        }
    }
    let bad_figures: Vec<grobid_core::data::Figure> = figures
        .iter()
        .filter(|figure| !figure.is_complete_for_tei())
        .cloned()
        .collect();
    if std::env::var_os("GROBID_TRACE_BADFIG").is_some() {
        for figure in &figures {
            eprintln!(
                "FIG id={:?} complete={} tokens={} text={:?}",
                figure.id,
                figure.is_complete_for_tei(),
                figure.layout_tokens.len(),
                grobid_core::layout::Document::normalize_tokens_text(&figure.layout_tokens)
                    .chars()
                    .take(40)
                    .collect::<String>()
            );
        }
    }
    body_labelled = grobid_engine::labelutils::revert_results_for_bad_items(
        &bad_figures,
        &body_labelled,
        "<figure>",
    );
    figures.retain(|figure| figure.is_complete_for_tei());
    if std::env::var_os("GROBID_TRACE_FIGURE").is_some() {
        eprintln!(
            "figures={} labels={:?}",
            figures.len(),
            figures.iter().map(|figure| figure.label.clone()).collect::<Vec<_>>()
        );
    }
    grobid_engine::cascade::post_process_figure_captions(
        &mut figures,
        &doc,
        &factory,
        &fulltext_model,
        &bib_ref_callout_type,
        &known_labels,
    );

    let table_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\table\\model.wapiti"
    )))?;
    let mut tables = grobid_engine::cascade::process_tables(&body_labelled, &body_tokens, &table_model, 0);
    let bad_tables: Vec<grobid_core::data::Figure> = tables
        .iter()
        .filter(|table| {
            if !table.is_complete_for_tei() {
                return true;
            }
            let mut copy = (*table).clone();
            !copy.first_check()
        })
        .map(|table| table.figure.clone())
        .collect();
    if std::env::var_os("GROBID_DUMP_BODY").is_some() {
        for figure in &figures {
            eprintln!(
                "figure id={:?} complete={} labeled={} head={:?} label={:?} caption={:?}",
                figure.id,
                figure.is_complete_for_tei(),
                figure.labeled_caption.as_deref().map(|s| s.len()).unwrap_or(0),
                figure.header,
                figure.label,
                figure.caption.chars().take(80).collect::<String>()
            );
        }
    }
    body_labelled = grobid_engine::labelutils::revert_results_for_bad_items(
        &bad_tables,
        &body_labelled,
        "<table>",
    );
    tables.retain(|table| {
        if !table.is_complete_for_tei() {
            return false;
        }
        let mut copy = table.clone();
        copy.first_check()
    });
    grobid_engine::cascade::post_process_table_captions(
        &mut tables,
        &doc,
        &factory,
        &fulltext_model,
        &bib_ref_callout_type,
        &known_labels,
    );
    let equations = grobid_engine::cascade::process_equations(&body_labelled, &body_tokens, 0);

    let mut notes = Vec::new();
    if let Some(pieces) = zones.get("<footnote>") {
        notes.extend(grobid_engine::tei::build_notes(&doc, pieces, "foot", 0));
    }
    if let Some(pieces) = zones.get("<marginnote>") {
        notes.extend(grobid_engine::tei::build_notes(&doc, pieces, "margin", 0));
    }
    for note in &mut notes {
        let tokens = note.tokens.clone();
        if let Some((labelled, labelled_tokens)) =
            grobid_engine::fulltext::process_short_with_callout(
                &doc,
                &tokens,
                &factory,
                &fulltext_model,
                &bib_ref_callout_type,
                &known_labels,
            )
        {
            if std::env::var_os("GROBID_DUMP_NOTE").is_some() && note.identifier == "foot_0" {
                let mut dump = String::new();
                for (token, label) in labelled_tokens
                    .iter()
                    .zip(labelled.lines())
                {
                    dump.push_str(&format!("{}\t{}\n", token.text, label));
                }
                let _ = std::fs::write("oracle/work/rnote0.labels", dump);
            }
            note.labelled = Some(labelled);
            note.tokens = labelled_tokens;
        }
    }
    let note_ids: std::collections::HashMap<String, String> = notes
        .iter()
        .filter_map(|note| {
            note.label
                .as_ref()
                .map(|label| (label.clone(), note.identifier.clone()))
        })
        .collect();
    let note_pages: std::collections::HashMap<String, i32> = notes
        .iter()
        .map(|note| (note.identifier.clone(), note.page))
        .collect();

    let marker_types = grobid_engine::cascade::post_process_callout(&body_labelled, &body_tokens);
    let citation_policy = match marker_types[0] {
        grobid_engine::callout::MarkerType::SuperscriptNumber => Some(true),
        grobid_engine::callout::MarkerType::Unknown => None,
        _ => Some(false),
    };
    grobid_engine::tei::set_superscript_citations(citation_policy);
    if std::env::var_os("GROBID_TRACE_CALLOUT").is_some() {
        eprintln!(
            "marker types: {:?} {:?} {:?} {:?}",
            marker_types[0], marker_types[1], marker_types[2], marker_types[3]
        );
    }
    let sections = {
        let mut sections = grobid_engine::bodyassembly::assemble_with_notes(
            &body_labelled,
            &body_tokens,
            &equations,
            &note_ids,
            &note_pages,
        );
        if marker_types[0] == grobid_engine::callout::MarkerType::SuperscriptNumber {
            let labels_by_id: std::collections::HashMap<&str, &str> = note_ids
                .iter()
                .map(|(label, id)| (id.as_str(), label.as_str()))
                .collect();
            for section in &mut sections {
                rewrite_superscript_footnotes(section, &labels_by_id);
            }
        }
        sections
    };

    let mut annex_sections = Vec::new();
    let mut annex_figures = Vec::new();
    let mut annex_equations = Vec::new();
    if let Some(annex_pieces) = zones.get("<annex>") {
        let Some(features) = grobid_engine::fulltext::get_body_text_featured_with_callout_info(
            &doc,
            annex_pieces,
            &factory,
            &bib_ref_callout_type,
            &known_labels,
        ) else {
            return Err("no annex features".into());
        };
        let annex_labelled = fulltext_model.label(&features);
        let annex_tokens = grobid_engine::fulltext::get_body_tokenizations(&doc, annex_pieces);
        annex_figures = grobid_engine::cascade::process_figures(
            &annex_labelled,
            &annex_tokens,
            &figure_model,
            figures.len() as i32,
        );
        grobid_engine::cascade::post_process_figure_captions(
            &mut annex_figures,
            &doc,
            &factory,
            &fulltext_model,
            &bib_ref_callout_type,
            &known_labels,
        );
        annex_equations = grobid_engine::cascade::process_equations(
            &annex_labelled,
            &annex_tokens,
            equations.len() as i32,
        );
        if std::env::var_os("GROBID_TRACE_ANNEX").is_some() {
            for figure in &annex_figures {
                eprintln!(
                    "annex fig id={:?} label={:?} caption={:?} tokens={:?} labeled={:?}",
                    figure.id,
                    figure.label,
                    figure.caption.chars().take(80).collect::<String>(),
                    figure
                        .caption_layout_tokens
                        .iter()
                        .map(|token| token.text.as_str())
                        .collect::<String>()
                        .chars()
                        .take(80)
                        .collect::<String>(),
                    figure
                        .labeled_caption
                        .as_deref()
                        .map(|text| text.chars().take(80).collect::<String>())
                );
            }
        }
        annex_sections = grobid_engine::bodyassembly::assemble(
            &annex_labelled,
            &annex_tokens,
            &annex_equations,
        );
    }

    let mut reference_targets: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for equation in equations.iter().chain(annex_equations.iter()) {
        let label = equation.label.trim().trim_matches(|ch: char| {
            ch.is_whitespace() || "()[]{}.,:;".contains(ch)
        });
        if label.is_empty() {
            continue;
        }
        if let Some(id) = equation.id.as_deref().and_then(|id| id.parse::<usize>().ok()) {
            reference_targets.insert(format!("formula:{label}"), id);
        }
    }
    for (figure_index, figure) in figures
        .iter()
        .filter(|figure| figure.is_complete_for_tei())
        .enumerate()
    {
        let label = figure.label.trim();
        if label.is_empty() {
            continue;
        }
        reference_targets
            .entry(format!("figure:{label}"))
            .or_insert(figure_index);
    }
    for (table_index, table) in tables
        .iter()
        .filter(|table| table.is_complete_for_tei())
        .enumerate()
    {
        let label = table.figure.label.trim();
        if label.is_empty() {
            continue;
        }
        reference_targets
            .entry(format!("table:{label}"))
            .or_insert(table_index);
    }
    for (item_index, item) in reference_items.iter_mut().enumerate() {
        let original = reference_ordinals[item_index];
        item.ordinal = Some(item_index as i32);
        if std::env::var_os("GROBID_TRACE_REFS").is_some() {
            eprintln!(
                "ref {item_index} original={original} label={:?} title={:?} book={:?} journal={:?} pubnum={:?} arXiv={:?} pages={:?}",
                reference_labels.get(original),
                item.title,
                item.book_title,
                item.journal,
                item.pubnum,
                item.arxiv_id,
                item.page_range
            );
            if std::env::var_os("GROBID_TRACE_REF_FIELDS").is_some() {
                eprintln!(
                    "  location={:?} publisher_place={:?} event={:?} town={:?} country={:?} note={:?} first_author={:?} date={:?} issue={:?} volume_block={:?} web={:?}",
                    item.location,
                    item.publisher_place,
                    item.event,
                    item.town,
                    item.country,
                    item.note,
                    item.first_author_surname,
                    item.publication_date,
                    item.issue,
                    item.volume_block,
                    item.web
                );
                eprintln!(
                    "  editors={:?} full_editors={:?}",
                    item.editors,
                    item.full_editors
                );
            }
        }
        if let Some(raw) = reference_labels.get(original) {
            let raw_trimmed = raw.trim();
            let label_has_suffix = raw_trimmed.starts_with('[')
                && raw_trimmed
                    .find(']')
                    .map(|close| !raw_trimmed[close + 1..].trim().is_empty())
                    .unwrap_or(false);
            let digits: String = raw_trimmed
                .trim_start_matches(['[', '('])
                .chars()
                .take_while(|ch| ch.is_ascii_digit())
                .collect();
            if !digits.is_empty()
                && !(grobid_engine::tei::java_compat() && label_has_suffix)
            {
                reference_targets.entry(digits.clone()).or_insert(item_index);
                if raw.trim_start().starts_with('(') {
                    reference_targets
                        .entry(format!("paren:{digits}"))
                        .or_insert(item_index);
                }
            }
        }
    }

    for (item_index, item) in reference_items.iter().enumerate() {
        let Some(date) = item.publication_date.as_deref() else {
            continue;
        };
        let year: String = date.chars().filter(|ch| ch.is_ascii_digit()).take(4).collect();
        if year.len() != 4 {
            continue;
        }
        let other = reference_ordinals.get(item_index).copied();
        let suffix = other
            .and_then(|original| reference_texts.get(original))
            .and_then(|text| reference_year_suffix(text));
        let key_year = match suffix {
            Some(suffix) => format!("{year}{suffix}"),
            None => year.clone(),
        };
        let mut surnames: Vec<String> = Vec::new();
        if let Some(authors) = item.full_authors.as_deref() {
            for person in authors {
                if let Some(last_name) = person.last_name.as_deref() {
                    surnames.push(last_name.to_string());
                    if let Some(last_word) = last_name.split_whitespace().last() {
                        if last_word != last_name {
                            surnames.push(last_word.to_string());
                        }
                    }
                }
            }
        }
        if surnames.is_empty() {
            if let Some(authors) = item.authors.as_deref() {
                if let Some(first) = authors.split([',', ';']).next() {
                    if let Some(last_word) = first.split_whitespace().last() {
                        surnames.push(last_word.to_string());
                    }
                }
            }
        }
        if let Some(first) = item.first_author_surname.as_deref() {
            surnames.push(first.to_string());
        }
        for surname in surnames {
            let trimmed = surname.trim();
            if trimmed.chars().count() < 2 {
                continue;
            }
            let key = format!("author:{}|{}", trimmed.to_lowercase(), key_year);
            if !grobid_engine::tei::java_compat() {
                if let Some(previous) = reference_targets.get(&key).copied() {
                    if previous != item_index {
                        reference_targets.insert(key, usize::MAX);
                    }
                } else {
                    reference_targets.insert(key, item_index);
                }
            } else {
                reference_targets.insert(key, item_index);
            }
        }
    }
    let mut annex_reference_targets = reference_targets.clone();
    if std::env::var_os("GROBID_TRACE_AUTHORKEYS").is_some() {
        for (key, value) in &reference_targets {
            if key.starts_with("author:") {
                eprintln!("{key} -> {value}");
            }
        }
    }
    annex_reference_targets.retain(|key, _| !key.starts_with("formula:"));
    for equation in &annex_equations {
        let label = equation.label.trim().trim_matches(|ch: char| {
            ch.is_whitespace() || "()[]{}.,:;".contains(ch)
        });
        if label.is_empty() {
            continue;
        }
        if let Some(id) = equation.id.as_deref().and_then(|id| id.parse::<usize>().ok()) {
            annex_reference_targets.insert(format!("formula:{label}"), id);
        }
    }

    let mut back_prefix = String::new();
    for (kind, zone_label) in [
        ("acknowledgement", "<acknowledgement>"),
        ("funding", "<funding>"),
    ] {
        let Some(pieces) = zones.get(zone_label) else {
            continue;
        };
        for section in zone_sections(
            &doc,
            pieces,
            &fulltext_model,
            &lexicon,
            &bib_ref_callout_type,
            &known_labels,
        ) {
            if section.paragraphs.is_empty() && section.head.trim().is_empty() {
                continue;
            }
            back_prefix.push_str(&format!("<div type=\"{kind}\">\n"));
            back_prefix.push_str(&render_funding_section(
                &section,
                &funding_model,
                &lexicon,
                false,
            ));
            back_prefix.push_str("\n</div>\n");
        }
    }
    if !biblio.fundings.is_empty() {
        back_prefix.push_str("<listOrg type=\"funding\">\n");
        for funding in biblio.fundings.iter_mut() {
            if funding.is_non_empty_funding() {
                back_prefix.push_str(&funding.to_tei(4));
            }
        }
        back_prefix.push_str("</listOrg>\n");
    }
    if let Some(pieces) = zones.get("<availability>") {
        for section in zone_sections(
            &doc,
            pieces,
            &fulltext_model,
            &lexicon,
            &bib_ref_callout_type,
            &known_labels,
        ) {
            if section.paragraphs.is_empty() && section.head.trim().is_empty() {
                continue;
            }
            back_prefix.push_str("<div type=\"availability\">\n");
            back_prefix.push_str(&mark_rendered_urls(&grobid_engine::tei::render_section(
                &section,
                &reference_targets,
                figures.iter().filter(|f| f.is_complete_for_tei()).count(),
                true,
                false,
            )));
            back_prefix.push_str("\n</div>\n");
        }
    }

    if !annex_sections.is_empty() || !annex_figures.is_empty() {
        back_prefix.push_str("\t\t\t<div type=\"annex\">\n");
        let total_figures = figures
            .iter()
            .filter(|figure| figure.is_complete_for_tei())
            .count()
            + annex_figures
                .iter()
                .filter(|figure| figure.is_complete_for_tei())
                .count();
        for section in &annex_sections {
            back_prefix.push_str(&grobid_engine::tei::render_section(
                section,
                &annex_reference_targets,
                total_figures,
                true,
                true,
            ));
            back_prefix.push('\n');
        }
        for figure in &annex_figures {
            if let Some(rendered) = grobid_engine::tei::render_figure(figure) {
                back_prefix.push_str(&rendered);
                back_prefix.push('\n');
            }
        }
        back_prefix.push_str("\t\t\t</div>\n");
    }

    let references = grobid_engine::tei::to_tei_references(&reference_items);
    let back = format!("{back_prefix}{references}");
    for note in &mut notes {
        note.rendered = grobid_engine::tei::render_note(note, &reference_targets);
    }
    let body = grobid_engine::tei::to_tei_body_full(
        &sections,
        &reference_targets,
        &back,
        &figures,
        &tables,
        &notes,
    );
    let tei = grobid_engine::tei::to_tei_document(&biblio, Some("en"), &doc, &body);

    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, &tei).map_err(|e| format!("{out}: {e}"))?;
    }
    if let Some(compare_path) = arg(args, "--compare") {
        let expected =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let actual = normalize_tei(&tei);
        let expected = normalize_tei(&expected);
        if let Some(path) = arg(args, "--diff") {
            std::fs::write(format!("{path}.rust"), &actual).ok();
            std::fs::write(format!("{path}.java"), &expected).ok();
        }
        println!("tei: equal={}", actual == expected);
    }
    Ok(())
}

fn cmd_processpdf(args: &[String]) -> Result<(), String> {
    let pdf_path = arg(args, "--pdf").ok_or("--pdf is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let out_dir = arg(args, "--work-dir").unwrap_or(".");
    std::fs::create_dir_all(out_dir).map_err(|e| format!("{out_dir}: {e}"))?;
    let alto = grobid_engine::process::pdf_to_alto(
        Path::new(grobid_home),
        Path::new(pdf_path),
        Path::new(out_dir),
    )?;
    let mut forwarded = vec![
        "--alto".to_string(),
        alto.to_string_lossy().to_string(),
        "--grobid-home".to_string(),
        grobid_home.to_string(),
    ];
    if let Some(out) = arg(args, "--out") {
        forwarded.push("--out".to_string());
        forwarded.push(out.to_string());
    }
    if let Some(compare) = arg(args, "--compare") {
        forwarded.push("--compare".to_string());
        forwarded.push(compare.to_string());
    }
    cmd_processfulltext(&forwarded)
}

fn cmd_processheader(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let comparator = arg(args, "--compare").is_some();
    let java_compat = args.iter().any(|value| value == "--java-compat")
        || (comparator && !args.iter().any(|value| value == "--corrected"));
    grobid_engine::tei::set_java_compat(java_compat);

    let alto = read_text_lossy(alto_path)?;
    let mut doc = grobid_alto::parse_alto(&alto)?;
    doc.calculate_page_main_areas();
    doc.produce_statistics();

    let lexicon = Lexicon::load(grobid_home)?;
    let seg_features =
        grobid_engine::get_all_lines_featured(&doc, &lexicon).ok_or("no blocks in document")?;
    let seg_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\segmentation\\model.wapiti"
    )))?;
    let seg_labelled = seg_model.label(&seg_features);
    let zones = grobid_engine::general_result_segmentation(&mut doc, &seg_labelled);
    let header_pieces = zones.get("<header>").cloned().unwrap_or_default();
    if header_pieces.is_empty() {
        return Err("no <header> piece after segmentation".to_string());
    }

    let section = section_header_featured(&doc, &header_pieces, &lexicon)
        .ok_or("no header section: document has no blocks")?;
    let header_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\header\\model.wapiti"
    )))?;
    let labelled = header_model.label(&section.features);
    let name_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\name\\header\\model.wapiti"
    )))?;
    let affiliation_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\affiliation-address\\model.wapiti"
    )))?;
    let date_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\date\\model.wapiti"
    )))?;
    let models = grobid_engine::headerparse::HeaderModels {
        name_header: &name_model,
        affiliation: &affiliation_model,
        date: &date_model,
    };
    let mut biblio = grobid_engine::headerparse::parse_header(
        &labelled,
        &section.tokenizations,
        &models,
        &lexicon,
    );
    recover_title(&mut biblio, &doc);
    recover_abstract(&mut biblio, &doc);
    strip_abstract_title_prefix(&mut biblio);
    recover_author(&mut biblio, &doc);
    expand_cjk_author_line(&mut biblio, &doc);
    recover_doi(&mut biblio, &section.tokenizations, &doc);
    if args.iter().any(|a| a == "--debug") {
        for person in biblio.full_authors.as_deref().unwrap_or(&[]) {
            eprintln!(
                "person {:?} {:?} markers={:?} affs={}",
                person.first_name,
                person.last_name,
                person.markers,
                person.affiliations.len()
            );
        }
        for aff in biblio.full_affiliations.as_deref().unwrap_or(&[]) {
            eprintln!(
                "aff marker={:?} fail={} string={:?}",
                aff.marker, aff.fail_affiliation, aff.affiliation_string
            );
        }
    }
    let language = Some("en");
    let tei = grobid_engine::tei::to_tei_header(&biblio, language, &doc);

    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, &tei).map_err(|e| format!("{out}: {e}"))?;
    }
    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let compare: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected = compare.get("tei").and_then(|v| v.as_str()).unwrap_or("");
        let actual = normalize_tei(&tei);
        let expected = normalize_tei(expected);
        let diff = compare_linewise(&actual, &expected);
        println!(
            "tei: rows={} matching={} first_mismatch={}",
            diff["rows"], diff["matching"], diff["firstMismatch"]
        );
        if diff["firstMismatch"].as_i64().unwrap_or(-1) >= 0 {
            if let Some(sample) = diff["sample"].as_str() {
                println!("{sample}");
            }
        }
        if actual != expected {
            let mut out = String::new();
            out.push_str("--- rust ---\n");
            out.push_str(&actual);
            out.push_str("\n--- java ---\n");
            out.push_str(&expected);
            if let Some(path) = arg(args, "--diff") {
                let _ = std::fs::write(path, out);
            }
        }
    }
    Ok(())
}

fn cmd_header(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let pieces_path = arg(args, "--pieces").ok_or("--pieces is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;

    let alto = read_text_lossy(alto_path)?;
    let doc = grobid_alto::parse_alto(&alto)?;

    let pieces_json = std::fs::read_to_string(pieces_path).map_err(|e| format!("{pieces_path}: {e}"))?;
    let pieces_value: Value =
        serde_json::from_str(&pieces_json).map_err(|e| format!("{pieces_path}: {e}"))?;
    let pieces = read_pieces(&pieces_value)?;

    let lexicon = Lexicon::load(grobid_home)?;
    let section = section_header_featured(&doc, &pieces, &lexicon)
        .ok_or("no header section: document has no blocks")?;

    let mut output = json!({
        "blocks": doc.blocks.len(),
        "pages": doc.pages.len(),
        "tokenizations": doc.tokenizations.len(),
        "featureRows": section.features.lines().count(),
        "features": section.features,
    });

    if let Some(model_path) = arg(args, "--model") {
        let model = grobid_crf::CrfModel::load(Path::new(model_path))?;
        let labelled = model.label(&section.features);
        let labels: Vec<String> = labelled
            .lines()
            .filter_map(|line| line.split_whitespace().last().map(|s| s.to_string()))
            .collect();
        output["labels"] = json!(labels);
        output["modelLabels"] = json!(model.num_labels());
        output["labelled"] = json!(labelled);
    }

    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let compare: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let report = compare_features(&section.features, &compare);
        output["diff"] = report;
        output["tokenDiff"] = compare_tokens(&doc, &compare);
        if let Some(labelled) = output.get("labelled").and_then(|l| l.as_str()) {
            output["labelDiff"] = compare_labels(labelled, &compare);
        }
    }

    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, serde_json::to_string_pretty(&output).map_err(|e| e.to_string())?)
            .map_err(|e| format!("{out}: {e}"))?;
    }

    if let Some(diff) = output.get("diff") {
        println!(
            "rows={} matching={} first_mismatch={}",
            diff["rows"], diff["matching"], diff["firstMismatch"]
        );
        if let Some(columns) = diff.get("mismatchedColumns").and_then(|c| c.as_object()) {
            let mut items: Vec<(&String, &Value)> = columns.iter().collect();
            items.sort_by_key(|(_, v)| std::cmp::Reverse(v.as_u64().unwrap_or(0)));
            for (name, count) in items.iter().take(12) {
                println!("  column {name:<24} {count}");
            }
        }
        if let Some(sample) = diff.get("sample").and_then(|s| s.as_str()) {
            println!("\n{sample}");
        }
        if let Some(tokens) = output.get("tokenDiff") {
            println!(
                "tokens={} matching={} text={} coords={} font={}",
                tokens["tokens"],
                tokens["matching"],
                tokens["textMismatches"],
                tokens["coordinateMismatches"],
                tokens["fontMismatches"]
            );
            if let Some(sample) = tokens["firstMismatch"].as_str() {
                if !sample.is_empty() {
                    println!("  {sample}");
                }
            }
        }
        if let Some(labels) = output.get("labelDiff") {
            println!(
                "\nlabels={} matching={} first_mismatch={}",
                labels["rows"], labels["matching"], labels["firstMismatch"]
            );
            if let Some(sample) = labels.get("sample").and_then(|s| s.as_str()) {
                println!("{sample}");
            }
        }
    } else {
        println!(
            "blocks={} tokens={} rows={}",
            doc.blocks.len(),
            doc.tokenizations.len(),
            section.features.lines().count()
        );
    }
    Ok(())
}

fn cmd_pipeline(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let compare_path = arg(args, "--compare").ok_or("--compare is required")?;

    let alto = read_text_lossy(alto_path)?;
    let mut doc = grobid_alto::parse_alto(&alto)?;
    doc.calculate_page_main_areas();
    doc.produce_statistics();

    let lexicon = Lexicon::load(grobid_home)?;
    let seg_features = grobid_engine::get_all_lines_featured(&doc, &lexicon)
        .ok_or("no blocks in document")?;
    let seg_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\segmentation\\model.wapiti"
    )))?;
    let seg_labelled = seg_model.label(&seg_features);
    let zones = grobid_engine::general_result_segmentation(&mut doc, &seg_labelled);
    let pieces = zones
        .get("<header>")
        .cloned()
        .ok_or("segmentation produced no <header> zone")?;

    let section = section_header_featured(&doc, &pieces, &lexicon)
        .ok_or("no header section: document has no blocks")?;
    let header_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\header\\model.wapiti"
    )))?;
    let labelled = header_model.label(&section.features);

    let compare_json =
        std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
    let compare: Value =
        serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
    let expected_features = compare
        .get("headerFeatures")
        .and_then(|s| s.as_str())
        .ok_or("oracle JSON has no headerFeatures")?;
    let feature_diff = compare_linewise(&section.features, expected_features);

    let actual_labels: Vec<String> = labelled
        .lines()
        .filter_map(|line| line.split_whitespace().last().map(|s| s.to_string()))
        .collect();
    let expected_labels: Vec<&str> = compare
        .get("headerLabels")
        .and_then(|l| l.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    let mut label_matching = 0;
    for i in 0..actual_labels.len().max(expected_labels.len()) {
        if actual_labels.get(i).map(|s| s.as_str()) == expected_labels.get(i).copied() {
            label_matching += 1;
        }
    }

    println!(
        "zones={} pieces={} rows={} matching={} labels={} labelMatching={}",
        zones.len(),
        pieces.len(),
        feature_diff["rows"],
        feature_diff["matching"],
        actual_labels.len().max(expected_labels.len()),
        label_matching
    );
    if let Some(sample) = feature_diff["sample"].as_str() {
        if !sample.is_empty() {
            println!("{sample}");
        }
    }
    let total_rows = feature_diff["rows"].as_u64().unwrap_or(0) as usize;
    let total_labels = actual_labels.len().max(expected_labels.len());
    if total_rows == feature_diff["matching"].as_u64().unwrap_or(0) as usize
        && total_labels == label_matching
        && total_rows > 0
    {
        return Ok(());
    }
    Err("DIVERGENCE".to_string())
}

/// `fulltext` — body zone feature stream and `fulltext` model labels.
fn cmd_fulltextlabels(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let out_path = arg(args, "--out").ok_or("--out is required")?;

    let alto = read_text_lossy(alto_path)?;
    let mut doc = grobid_alto::parse_alto(&alto)?;
    doc.calculate_page_main_areas();
    doc.produce_statistics();

    let lexicon = Lexicon::load(grobid_home)?;
    let seg_features =
        grobid_engine::get_all_lines_featured(&doc, &lexicon).ok_or("no blocks in document")?;
    let seg_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\segmentation\\model.wapiti"
    )))?;
    let seg_labelled = seg_model.label(&seg_features);
    let zones = grobid_engine::general_result_segmentation(&mut doc, &seg_labelled);
    let body = zones.get("<body>").cloned().unwrap_or_default();
    let factory = grobid_engine::FeatureFactory::new(&lexicon);
    let features = grobid_engine::get_body_text_featured(&doc, &body, &factory).unwrap_or_default();
    let model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\fulltext\\model.wapiti"
    )))?;
    let labelled = if features.is_empty() {
        String::new()
    } else {
        model.label(&features)
    };
    std::fs::write(out_path, labelled).map_err(|e| format!("{out_path}: {e}"))?;
    Ok(())
}

fn cmd_processshort(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let refs = arg(args, "--refs").ok_or("--refs is required")?;
    let range = std::fs::read_to_string(refs).map_err(|e| format!("{refs}: {e}"))?;
    let values: Vec<usize> = range
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    let start = *values.first().ok_or("missing start")?;
    let end = *values.get(1).ok_or("missing end")?;

    let alto = read_text_lossy(alto_path)?;
    let mut doc = grobid_alto::parse_alto(&alto)?;
    doc.calculate_page_main_areas();
    doc.produce_statistics();

    let lexicon = Lexicon::load(grobid_home)?;
    let factory = grobid_engine::FeatureFactory::new(&lexicon);
    let model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\fulltext\\model.wapiti"
    )))?;
    let end = end.min(doc.tokenizations.len());
    let slice = &doc.tokenizations[start.min(end)..end];
    let (labels, tokens) = grobid_engine::fulltext::process_short(&doc, slice, &factory, &model)
        .ok_or("processShort returned null")?;
    let text: String = tokens.iter().map(|t| t.text.as_str()).collect();
    let output = json!({
        "labels": labels,
        "tokens": tokens.len(),
        "text": text,
    });

    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let compare: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let diff = compare_linewise(
            output["labels"].as_str().unwrap_or(""),
            compare["labels"].as_str().unwrap_or(""),
        );
        println!(
            "labels: rows={} matching={} first_mismatch={}",
            diff["rows"], diff["matching"], diff["firstMismatch"]
        );
        if diff["firstMismatch"].as_i64().unwrap_or(-1) >= 0 {
            if let Some(sample) = diff["sample"].as_str() {
                println!("{sample}");
            }
        }
        println!(
            "tokens: rust={} java={} textEqual={}",
            output["tokens"],
            compare["tokens"],
            output["text"] == compare["text"]
        );
    }
    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, serde_json::to_string_pretty(&output).map_err(|e| e.to_string())?)
            .map_err(|e| format!("{out}: {e}"))?;
    }
    Ok(())
}

fn cmd_labelpost(args: &[String]) -> Result<(), String> {
    let refs = arg(args, "--refs").ok_or("--refs is required")?;
    let input = std::fs::read_to_string(refs).map_err(|e| format!("{refs}: {e}"))?;
    let fixed = grobid_engine::labelutils::post_process_fulltext_fix_invalid_table_or_figure(&input);
    let neutral = grobid_engine::labelutils::post_process_full_text_labeled_text(&input);
    let fixed_neutral = grobid_engine::labelutils::post_process_full_text_labeled_text(&fixed);
    let output = json!({
        "fixed": fixed,
        "neutral": neutral,
        "fixedNeutral": fixed_neutral,
    });

    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let compare: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        for key in ["fixed", "neutral", "fixedNeutral"] {
            let actual = output[key].as_str().unwrap_or("");
            let expected = compare[key].as_str().unwrap_or("");
            let diff = compare_linewise(actual, expected);
            println!(
                "{key}: rows={} matching={} first_mismatch={}",
                diff["rows"], diff["matching"], diff["firstMismatch"]
            );
            if diff["firstMismatch"].as_i64().unwrap_or(-1) >= 0 {
                if let Some(sample) = diff["sample"].as_str() {
                    println!("{sample}");
                }
            }
        }
    }
    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, serde_json::to_string_pretty(&output).map_err(|e| e.to_string())?)
            .map_err(|e| format!("{out}: {e}"))?;
    }
    Ok(())
}

fn cmd_fulltextcascade(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let compare_path = arg(args, "--compare").ok_or("--compare is required")?;

    let alto = read_text_lossy(alto_path)?;
    let mut doc = grobid_alto::parse_alto(&alto)?;
    doc.calculate_page_main_areas();
    doc.produce_statistics();

    let lexicon = Lexicon::load(grobid_home)?;
    let seg_features =
        grobid_engine::get_all_lines_featured(&doc, &lexicon).ok_or("no blocks in document")?;
    let seg_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\segmentation\\model.wapiti"
    )))?;
    let seg_labelled = seg_model.label(&seg_features);
    let zones = grobid_engine::general_result_segmentation(&mut doc, &seg_labelled);
    let body = zones.get("<body>").cloned().unwrap_or_default();

    let factory = grobid_engine::FeatureFactory::new(&lexicon);
    let features = grobid_engine::get_body_text_featured(&doc, &body, &factory).unwrap_or_default();
    let body_tokens = grobid_engine::fulltext::get_body_tokenizations(&doc, &body);
    let fulltext_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\fulltext\\model.wapiti"
    )))?;
    let labelled = if features.is_empty() {
        String::new()
    } else {
        fulltext_model.label(&features)
    };
    let figure_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\figure\\model.wapiti"
    )))?;
    let table_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\table\\model.wapiti"
    )))?;
    let figures = grobid_engine::cascade::process_figures(&labelled, &body_tokens, &figure_model, 0);
    let tables = grobid_engine::cascade::process_tables(&labelled, &body_tokens, &table_model, 0);
    let equations = grobid_engine::cascade::process_equations(&labelled, &body_tokens, 0);

    let output = json!({
        "figures": figures.iter().map(|f| json!({
            "id": f.id,
            "header": f.header,
            "caption": f.caption,
            "content": f.content,
            "label": f.label,
            "page": f.page,
            "tokens": f.layout_tokens.len(),
        })).collect::<Vec<_>>(),
        "tables": tables.iter().map(|t| json!({
            "id": t.figure.id,
            "header": t.figure.header,
            "caption": t.figure.caption,
            "content": t.figure.content,
            "label": t.figure.label,
            "note": t.note,
            "page": t.figure.page,
            "tokens": t.figure.layout_tokens.len(),
        })).collect::<Vec<_>>(),
        "equations": equations.iter().map(|e| json!({
            "id": e.id,
            "content": e.content,
            "label": e.label,
            "tokens": e.layout_tokens.len(),
        })).collect::<Vec<_>>(),
    });

    let compare_json =
        std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
    let compare: Value =
        serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;

    println!(
        "figures={} tables={} equations={}",
        output["figures"].as_array().map(|a| a.len()).unwrap_or(0),
        output["tables"].as_array().map(|a| a.len()).unwrap_or(0),
        output["equations"].as_array().map(|a| a.len()).unwrap_or(0),
    );
    for key in ["figures", "tables", "equations"] {
        let diff = compare_json_cases(&output[key], &compare[key]);
        println!(
            "{key}: rows={} matching={} first_mismatch={}",
            diff["rows"], diff["matching"], diff["firstMismatch"]
        );
        if diff["firstMismatch"].as_i64().unwrap_or(-1) >= 0 {
            if let Some(sample) = diff["sample"].as_str() {
                println!("{sample}");
            }
        }
    }

    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, serde_json::to_string_pretty(&output).map_err(|e| e.to_string())?)
            .map_err(|e| format!("{out}: {e}"))?;
    }
    Ok(())
}

fn cmd_fulltext(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let compare_path = arg(args, "--compare").ok_or("--compare is required")?;

    let alto = read_text_lossy(alto_path)?;
    let mut doc = grobid_alto::parse_alto(&alto)?;
    doc.calculate_page_main_areas();
    doc.produce_statistics();

    let lexicon = Lexicon::load(grobid_home)?;
    let seg_features =
        grobid_engine::get_all_lines_featured(&doc, &lexicon).ok_or("no blocks in document")?;
    let seg_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\segmentation\\model.wapiti"
    )))?;
    let seg_labelled = seg_model.label(&seg_features);
    let zones = grobid_engine::general_result_segmentation(&mut doc, &seg_labelled);
    let body = zones.get("<body>").cloned().unwrap_or_default();

    let factory = grobid_engine::FeatureFactory::new(&lexicon);
    let features = grobid_engine::get_body_text_featured(&doc, &body, &factory).unwrap_or_default();
    let labelled = if features.is_empty() {
        String::new()
    } else {
        let model = grobid_crf::CrfModel::load(Path::new(&format!(
            "{grobid_home}\\models\\fulltext\\model.wapiti"
        )))?;
        model.label(&features)
    };

    let compare_json =
        std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
    let compare: Value =
        serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
    let expected_features = compare
        .get("fulltext")
        .and_then(|s| s.as_str())
        .ok_or("oracle JSON has no fulltext")?;
    let feature_diff = compare_linewise(&features, expected_features);

    let actual_labels: Vec<String> = labelled
        .lines()
        .filter_map(|line| line.split_whitespace().last().map(|s| s.to_string()))
        .collect();
    let expected_labels: Vec<&str> = compare
        .get("labels")
        .and_then(|l| l.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    let mut label_matching = 0;
    for i in 0..actual_labels.len().max(expected_labels.len()) {
        if actual_labels.get(i).map(|s| s.as_str()) == expected_labels.get(i).copied() {
            label_matching += 1;
        }
    }

    println!(
        "pieces={} rows={} matching={} labels={} labelMatching={}",
        body.len(),
        feature_diff["rows"],
        feature_diff["matching"],
        actual_labels.len().max(expected_labels.len()),
        label_matching
    );
    if let Some(sample) = feature_diff["sample"].as_str() {
        if !sample.is_empty() {
            println!("{sample}");
        }
    }
    let total_rows = feature_diff["rows"].as_u64().unwrap_or(0) as usize;
    let total_labels = actual_labels.len().max(expected_labels.len());
    if total_rows == feature_diff["matching"].as_u64().unwrap_or(0) as usize
        && total_labels == label_matching
        && (total_rows > 0 || expected_features.is_empty())
    {
        return Ok(());
    }
    Err("DIVERGENCE".to_string())
}

/// `references` — bibliography zone feature stream and reference-segmenter labels.
fn cmd_references(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let compare_path = arg(args, "--compare").ok_or("--compare is required")?;

    let alto = read_text_lossy(alto_path)?;
    let mut doc = grobid_alto::parse_alto(&alto)?;
    doc.calculate_page_main_areas();
    doc.produce_statistics();

    let lexicon = Lexicon::load(grobid_home)?;
    let seg_features =
        grobid_engine::get_all_lines_featured(&doc, &lexicon).ok_or("no blocks in document")?;
    let seg_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\segmentation\\model.wapiti"
    )))?;
    let seg_labelled = seg_model.label(&seg_features);
    let zones = grobid_engine::general_result_segmentation(&mut doc, &seg_labelled);
    let pieces = zones.get("<references>").cloned().unwrap_or_default();

    let factory = grobid_engine::FeatureFactory::new(&lexicon);
    let features =
        grobid_engine::get_references_section_featured(&doc, &pieces, &factory).unwrap_or_default();
    let labelled = if features.is_empty() {
        String::new()
    } else {
        let model = grobid_crf::CrfModel::load(Path::new(&format!(
            "{grobid_home}\\models\\reference-segmenter\\model.wapiti"
        )))?;
        model.label(&features)
    };

    let compare_json =
        std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
    let compare: Value =
        serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
    let expected_features = compare
        .get("references")
        .and_then(|s| s.as_str())
        .ok_or("oracle JSON has no references")?;
    let feature_diff = compare_linewise(&features, expected_features);

    let actual_labels: Vec<String> = labelled
        .lines()
        .filter_map(|line| line.split_whitespace().last().map(|s| s.to_string()))
        .collect();
    let expected_labels: Vec<&str> = compare
        .get("labels")
        .and_then(|l| l.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    let mut label_matching = 0;
    for i in 0..actual_labels.len().max(expected_labels.len()) {
        if actual_labels.get(i).map(|s| s.as_str()) == expected_labels.get(i).copied() {
            label_matching += 1;
        }
    }

    let entry_diff = compare_reference_entries(&doc, &pieces, &labelled, &compare);

    println!(
        "pieces={} rows={} matching={} labels={} labelMatching={} entries={} entryMatching={}",
        pieces.len(),
        feature_diff["rows"],
        feature_diff["matching"],
        actual_labels.len().max(expected_labels.len()),
        label_matching,
        entry_diff.0,
        entry_diff.1
    );
    if !entry_diff.2.is_empty() {
        println!("{}", entry_diff.2);
    }
    if let Some(sample) = feature_diff["sample"].as_str() {
        if !sample.is_empty() {
            println!("{sample}");
        }
    }
    let total_rows = feature_diff["rows"].as_u64().unwrap_or(0) as usize;
    let total_labels = actual_labels.len().max(expected_labels.len());
    if total_rows == feature_diff["matching"].as_u64().unwrap_or(0) as usize
        && total_labels == label_matching
        && (total_rows > 0 || expected_features.is_empty())
        && entry_diff.0 == entry_diff.1
    {
        return Ok(());
    }
    Err("DIVERGENCE".to_string())
}

fn compare_reference_entries(
    doc: &grobid_core::layout::Document,
    pieces: &[DocumentPiece],
    labelled: &str,
    oracle: &Value,
) -> (usize, usize, String) {
    let expected: Vec<Value> = oracle
        .get("entries")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if labelled.is_empty() {
        return (0, 0, String::new());
    }
    // Java synchronises against `featured.getRight()`, i.e. the reference slice,
    // not the whole document tokenization.
    let mut slice: Vec<grobid_core::layout::LayoutToken> = Vec::new();
    for piece in pieces {
        for i in piece.left.token_doc_pos..=piece.right.token_doc_pos {
            if let Some(token) = doc.tokenizations.get(i) {
                slice.push(token.clone());
            }
        }
    }
    let entries = grobid_engine::get_extraction_result(&slice, labelled);
    if std::env::var("GROBID_DEBUG_ENTRIES").is_ok() {
        if let Some(first) = entries.first() {
            eprintln!("entry0 text={:?} tokens={}", first.reference, first.token_count);
            for b in &first.boxes {
                eprintln!("  box {} {} {} {} {}", b.page, b.x, b.y, b.width, b.height);
            }
            for t in slice.iter().take(15) {
                eprintln!("  tok {:?} x={} y={} w={} h={}", t.text, t.x, t.y, t.width, t.height);
            }
        }
    }
    let actual: Vec<Value> = entries
        .iter()
        .map(|entry| {
            json!({
                "label": entry.label,
                "text": entry.reference,
                "tokens": entry.token_count,
                "boxes": entry.boxes.iter().map(|b| json!([b.page, b.x, b.y, b.width, b.height])).collect::<Vec<_>>(),
            })
        })
        .collect();
    let total = actual.len().max(expected.len());
    let mut matching = 0usize;
    let mut first_diff = String::new();
    for i in 0..total {
        if json_close(actual.get(i), expected.get(i)) {
            matching += 1;
        } else if first_diff.is_empty() {
            first_diff = format!(
                "entry {i}: rust={} java={}",
                actual.get(i).map(|v| v.to_string()).unwrap_or_else(|| "<none>".into()),
                expected.get(i).map(|v| v.to_string()).unwrap_or_else(|| "<none>".into())
            );
        }
    }
    (total, matching, first_diff)
}

/// Geometry is compared with a tolerance: the two implementations sum the same
/// doubles in a different order, so last-bit differences are expected.
fn json_close(left: Option<&Value>, right: Option<&Value>) -> bool {
    const EPS: f64 = 1e-6;
    match (left, right) {
        (None, None) => true,
        (Some(Value::Number(a)), Some(Value::Number(b))) => match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() <= EPS,
            _ => a == b,
        },
        (Some(Value::Array(a)), Some(Value::Array(b))) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|(x, y)| json_close(Some(x), Some(y)))
        }
        (Some(Value::Object(a)), Some(Value::Object(b))) => {
            a.len() == b.len()
                && a.iter().all(|(key, value)| json_close(Some(value), b.get(key)))
        }
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

fn hex_decode(value: &str) -> Result<String, String> {
    if value.len() % 2 != 0 {
        return Err("odd hex length".to_string());
    }
    let mut bytes = Vec::with_capacity(value.len() / 2);
    let chars: Vec<char> = value.chars().collect();
    for pair in chars.chunks(2) {
        let digit = |c: char| -> Result<u8, String> {
            c.to_digit(16)
                .map(|d| d as u8)
                .ok_or_else(|| format!("bad hex digit {c:?}"))
        };
        bytes.push((digit(pair[0])? << 4) | digit(pair[1])?);
    }
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

fn read_figure_cases(path: &str) -> Result<Vec<(Vec<LayoutToken>, String)>, String> {
    let content = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let mut cases = Vec::new();
    let mut tokens = Vec::new();
    let mut labelled = Vec::new();
    for line in content.lines() {
        if line.trim().is_empty() {
            if !tokens.is_empty() {
                cases.push((tokens, labelled.join("\n")));
                tokens = Vec::new();
                labelled = Vec::new();
            }
            continue;
        }
        let hex = line.split_once('\t').map(|(hex, _)| hex).unwrap_or(line);
        let text = hex_decode(hex)?;
        if let Some((_, label)) = line.split_once('\t') {
            labelled.push(format!("{text}\t{label}"));
        }
        tokens.push(LayoutToken::new(text));
    }
    if !tokens.is_empty() {
        cases.push((tokens, labelled.join("\n")));
    }
    Ok(cases)
}

fn compare_json_cases(actual: &Value, expected: &Value) -> Value {
    let actual = actual.as_array().cloned().unwrap_or_default();
    let expected = expected.as_array().cloned().unwrap_or_default();
    let rows = actual.len().max(expected.len());
    let mut matching = 0usize;
    let mut first_mismatch = -1i64;
    let mut sample = String::new();
    for i in 0..rows {
        let a = actual.get(i);
        let b = expected.get(i);
        if a == b {
            matching += 1;
        } else if first_mismatch < 0 {
            first_mismatch = i as i64;
            sample = format!(
                "case {i}\n  rust: {}\n  java: {}",
                a.map(|v| v.to_string()).unwrap_or_else(|| "<missing>".into()),
                b.map(|v| v.to_string()).unwrap_or_else(|| "<missing>".into())
            );
        }
    }
    json!({
        "rows": rows,
        "matching": matching,
        "firstMismatch": first_mismatch,
        "sample": sample,
    })
}

fn cmd_figureparse(args: &[String], table: bool) -> Result<(), String> {
    let refs = arg(args, "--refs").ok_or("--refs is required")?;
    let cases = read_figure_cases(refs)?;

    let mut output = json!({"cases": []});
    let entries = output["cases"].as_array_mut().unwrap();
    for (tokens, labelled) in &cases {
        if table {
            let tables = grobid_engine::figure::table_extraction_result(tokens, labelled);
            entries.push(json!({
                "type": "tableparse",
                "tables": tables.iter().map(|table| json!({
                    "header": table.figure.header,
                    "caption": table.figure.caption,
                    "label": table.figure.label,
                    "content": table.figure.content,
                    "note": table.note,
                    "layoutTokens": table.figure.layout_tokens.len(),
                })).collect::<Vec<_>>(),
            }));
        } else {
            let figure = grobid_engine::figure::figure_extraction_result(tokens, labelled);
            entries.push(json!({
                "type": "figureparse",
                "header": figure.header,
                "caption": figure.caption,
                "label": figure.label,
                "content": figure.content,
                "layoutTokens": figure.layout_tokens.len(),
            }));
        }
    }

    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let compare: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        output["diff"] = compare_json_cases(&output["cases"], &compare["cases"]);
    }

    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, serde_json::to_string_pretty(&output).map_err(|e| e.to_string())?)
            .map_err(|e| format!("{out}: {e}"))?;
    }
    if let Some(diff) = output.get("diff") {
        println!(
            "rows={} matching={} first_mismatch={}",
            diff["rows"], diff["matching"], diff["firstMismatch"]
        );
        if let Some(sample) = diff.get("sample").and_then(|s| s.as_str()) {
            if !sample.is_empty() {
                println!("{sample}");
            }
        }
    }
    Ok(())
}

fn cmd_monographfeatures(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;

    let alto = read_text_lossy(alto_path)?;
    let mut doc = grobid_alto::parse_alto(&alto)?;
    doc.calculate_page_main_areas();
    doc.produce_statistics();

    let lexicon = Lexicon::load(grobid_home)?;
    let factory = grobid_engine::FeatureFactory::new(&lexicon);
    let features = grobid_engine::monograph::get_blocks_featured(&doc, &factory)
        .ok_or("no blocks in document")?;

    let mut output = json!({
        "blocks": doc.blocks.len(),
        "pages": doc.pages.len(),
        "featureRows": features.lines().count(),
        "monograph": features,
    });

    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let compare: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected = compare
            .get("monograph")
            .and_then(|s| s.as_str())
            .ok_or("oracle JSON has no monograph field")?;
        output["diff"] = compare_linewise(&features, expected);
    }

    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, serde_json::to_string_pretty(&output).map_err(|e| e.to_string())?)
            .map_err(|e| format!("{out}: {e}"))?;
    }
    if let Some(diff) = output.get("diff") {
        println!(
            "rows={} matching={} first_mismatch={}",
            diff["rows"], diff["matching"], diff["firstMismatch"]
        );
        if let Some(sample) = diff.get("sample").and_then(|s| s.as_str()) {
            if !sample.is_empty() {
                println!("{sample}");
            }
        }
    } else {
        println!("{}", serde_json::to_string(&output).map_err(|e| e.to_string())?);
    }
    Ok(())
}

fn cmd_segmentation(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;

    let alto = read_text_lossy(alto_path)?;
    let mut doc = grobid_alto::parse_alto(&alto)?;
    // same order as Segmentation.prepareDocument: main areas, then statistics
    doc.calculate_page_main_areas();
    doc.produce_statistics();

    let lexicon = Lexicon::load(grobid_home)?;
    let features = grobid_engine::get_all_lines_featured(&doc, &lexicon)
        .ok_or("no blocks in document")?;

    let mut output = json!({
        "blocks": doc.blocks.len(),
        "pages": doc.pages.len(),
        "tokenizations": doc.tokenizations.len(),
        "featureRows": features.lines().count(),
        "features": features,
    });

    if let Some(model_path) = arg(args, "--model") {
        let model = grobid_crf::CrfModel::load(Path::new(model_path))?;
        let labelled = model.label(&features);
        let labels: Vec<String> = labelled
            .lines()
            .filter_map(|line| line.split_whitespace().last().map(|s| s.to_string()))
            .collect();
        output["labels"] = json!(labels);
        output["modelLabels"] = json!(model.num_labels());
        output["labelled"] = json!(labelled);
    }

    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let compare: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected = compare
            .get("segmentation")
            .and_then(|s| s.as_str())
            .ok_or("oracle JSON has no segmentation field")?;
        output["diff"] = compare_linewise(&features, expected);
        if let (Some(labelled), Some(expected_labels)) = (
            output.get("labels").and_then(|l| l.as_array()),
            compare.get("labels").and_then(|l| l.as_array()),
        ) {
            let rows = labelled.len().max(expected_labels.len());
            let mut matching = 0;
            let mut first_mismatch = -1i64;
            let mut sample = String::new();
            for i in 0..rows {
                let a = labelled.get(i).and_then(|v| v.as_str()).unwrap_or("<missing>");
                let b = expected_labels.get(i).and_then(|v| v.as_str()).unwrap_or("<missing>");
                if a == b {
                    matching += 1;
                } else if first_mismatch < 0 {
                    first_mismatch = i as i64;
                    sample = format!("row {i}: rust={a} java={b}");
                }
            }
            output["labelDiff"] = json!({
                "rows": rows,
                "matching": matching,
                "firstMismatch": first_mismatch,
                "sample": sample,
            });
        }
    }

    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, serde_json::to_string_pretty(&output).map_err(|e| e.to_string())?)
            .map_err(|e| format!("{out}: {e}"))?;
    }

    match output.get("diff") {
        Some(diff) => {
            println!(
                "rows={} matching={} first_mismatch={}",
                diff["rows"], diff["matching"], diff["firstMismatch"]
            );
            if let Some(labels) = output.get("labelDiff") {
                println!(
                    "labels={} matching={} first_mismatch={}",
                    labels["rows"], labels["matching"], labels["firstMismatch"]
                );
                if let Some(sample) = labels.get("sample").and_then(|s| s.as_str()) {
                    if !sample.is_empty() {
                        println!("{sample}");
                    }
                }
            }
            if let Some(sample) = diff.get("sample").and_then(|s| s.as_str()) {
                println!("\n{sample}");
            }
        }
        None => println!(
            "blocks={} tokens={} rows={}",
            doc.blocks.len(),
            doc.tokenizations.len(),
            output["featureRows"]
        ),
    }
    Ok(())
}

/// Row-by-row comparison of the segmentation feature stream.
/// Java's `labelAndCapture` keeps a tab between the feature row and the label;
/// Rust rebuilds the row with spaces. Compare the fields rather than raw bytes.
fn label_streams_equal(actual: &str, expected: &str) -> bool {
    let actual: Vec<Vec<&str>> = actual
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.split_whitespace().collect())
        .collect();
    let expected: Vec<Vec<&str>> = expected
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.split_whitespace().collect())
        .collect();
    actual == expected
}

fn compare_linewise(actual: &str, expected: &str) -> Value {
    let actual_lines: Vec<&str> = actual.lines().collect();
    let expected_lines: Vec<&str> = expected.lines().collect();
    let rows = actual_lines.len().max(expected_lines.len());
    let mut matching = 0;
    let mut first_mismatch = -1i64;
    let mut sample = String::new();
    for i in 0..rows {
        match (actual_lines.get(i), expected_lines.get(i)) {
            (Some(a), Some(b)) if a == b => matching += 1,
            (a, b) => {
                if first_mismatch < 0 {
                    first_mismatch = i as i64;
                    let a = a.copied().unwrap_or("<missing>");
                    let b = b.copied().unwrap_or("<missing>");
                    let af: Vec<&str> = a.split(' ').collect();
                    let bf: Vec<&str> = b.split(' ').collect();
                    let width = af.len().max(bf.len());
                    sample.push_str(&format!("row {i}\n  rust: {a}\n  java: {b}\n"));
                    for c in 0..width {
                        let av = af.get(c).copied().unwrap_or("-");
                        let bv = bf.get(c).copied().unwrap_or("-");
                        if av != bv {
                            sample.push_str(&format!(
                                "  column {c}: rust={av:?} java={bv:?}\n"
                            ));
                        }
                    }
                }
            }
        }
    }
    json!({
        "rows": rows,
        "matching": matching,
        "firstMismatch": first_mismatch,
        "sample": sample,
    })
}

fn read_pieces(value: &Value) -> Result<Vec<DocumentPiece>, String> {
    let array = value
        .get("headerPieces")
        .and_then(|p| p.as_array())
        .ok_or("oracle JSON has no headerPieces")?;
    let mut pieces = Vec::with_capacity(array.len());
    for item in array {
        let left = item.get("left").ok_or("piece.left missing")?;
        let right = item.get("right").ok_or("piece.right missing")?;
        pieces.push(DocumentPiece::new(
            DocumentPointer::new(
                left["blockPtr"].as_u64().ok_or("left.blockPtr")? as usize,
                left["tokenDocPos"].as_u64().ok_or("left.tokenDocPos")? as usize,
            ),
            DocumentPointer::new(
                right["blockPtr"].as_u64().ok_or("right.blockPtr")? as usize,
                right["tokenDocPos"].as_u64().ok_or("right.tokenDocPos")? as usize,
            ),
        ));
    }
    Ok(pieces)
}

/// Field-by-field comparison of two feature blocks. Reports how many rows match,
/// where the first divergence is, and which columns diverge most often — the
/// column histogram is what tells you which Java method to look at next.
fn compare_features(rust: &str, oracle: &Value) -> Value {
    let java = oracle
        .get("headerFeatures")
        .and_then(|f| f.as_str())
        .unwrap_or_default();

    const COLUMNS: [&str; 32] = [
        "string",
        "lower",
        "prefix1",
        "prefix2",
        "prefix3",
        "prefix4",
        "suffix1",
        "suffix2",
        "suffix3",
        "suffix4",
        "blockStatus",
        "lineStatus",
        "alignmentStatus",
        "fontStatus",
        "fontSize",
        "bold",
        "italic",
        "capitalisation",
        "digit",
        "singleChar",
        "properName",
        "commonName",
        "year",
        "month",
        "locationName",
        "email",
        "http",
        "punctType",
        "largestFont",
        "smallestFont",
        "largerThanAverage",
        "label",
    ];

    let rust_rows: Vec<&str> = rust.lines().collect();
    let java_rows: Vec<&str> = java.lines().collect();
    let rows = rust_rows.len().max(java_rows.len());
    let mut matching = 0usize;
    let mut first_mismatch: Option<usize> = None;
    let mut columns: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    let mut sample = String::new();

    for i in 0..rows {
        let left = rust_rows.get(i).copied().unwrap_or("<missing>");
        let right = java_rows.get(i).copied().unwrap_or("<missing>");
        if left == right {
            matching += 1;
            continue;
        }
        if first_mismatch.is_none() {
            first_mismatch = Some(i);
            sample = format!(
                "first divergence at row {i}\n  rust:   {left}\n  oracle: {right}"
            );
        }
        let left_fields: Vec<&str> = left.split(' ').collect();
        let right_fields: Vec<&str> = right.split(' ').collect();
        for (index, name) in COLUMNS.iter().enumerate() {
            let a = left_fields.get(index).copied().unwrap_or("");
            let b = right_fields.get(index).copied().unwrap_or("");
            if a != b {
                *columns.entry((*name).to_string()).or_insert(0) += 1;
            }
        }
    }

    json!({
        "rows": rows,
        "rustRows": rust_rows.len(),
        "oracleRows": java_rows.len(),
        "matching": matching,
        "firstMismatch": first_mismatch.map(|i| i as u64).unwrap_or(0),
        "mismatchedColumns": columns,
        "sample": sample,
    })
}

/// Compares the CRF label column. `headerLabels` in the oracle dump is the full
/// labeled output (features, tab, label), so the label is the last field.
fn compare_labels(labelled: &str, oracle: &Value) -> Value {
    let java = oracle
        .get("headerLabels")
        .and_then(|l| l.as_str())
        .unwrap_or_default();
    let last_field = |line: &str| {
        line.split_whitespace()
            .last()
            .unwrap_or("<empty>")
            .to_string()
    };

    let rust_rows: Vec<&str> = labelled.lines().filter(|l| !l.is_empty()).collect();
    let java_rows: Vec<&str> = java.lines().filter(|l| !l.is_empty()).collect();
    let rows = rust_rows.len().max(java_rows.len());
    let mut matching = 0usize;
    let mut first_mismatch: Option<usize> = None;
    let mut sample = String::new();

    for i in 0..rows {
        let left = rust_rows.get(i).map(|l| last_field(l)).unwrap_or_else(|| "<missing>".to_string());
        let right = java_rows.get(i).map(|l| last_field(l)).unwrap_or_else(|| "<missing>".to_string());
        if left == right {
            matching += 1;
        } else if first_mismatch.is_none() {
            first_mismatch = Some(i);
            sample = format!("first label divergence at row {i}\n  rust:   {left}\n  oracle: {right}");
        }
    }

    json!({
        "rows": rows,
        "rustRows": rust_rows.len(),
        "oracleRows": java_rows.len(),
        "matching": matching,
        "firstMismatch": first_mismatch.map(|i| i as u64).unwrap_or(0),
        "sample": sample,
    })
}

/// Compares the document token stream the ALTO layer produced against the
/// oracle's dump. This isolates "the layout parser/tokenizer disagrees" from
/// "the feature assembly disagrees" — the two failure modes need different fixes.
fn compare_tokens(doc: &grobid_core::layout::Document, oracle: &Value) -> Value {
    let java_blocks = oracle
        .get("blocks")
        .and_then(|b| b.as_array())
        .cloned()
        .unwrap_or_default();

    let mut tokens = 0usize;
    let mut matching = 0usize;
    let mut text_mismatches = 0usize;
    let mut coordinate_mismatches = 0usize;
    let mut font_mismatches = 0usize;
    let mut first_mismatch: Option<String> = None;

    for (index, java_block) in java_blocks.iter().enumerate() {
        let java_tokens = java_block
            .get("tokens")
            .and_then(|t| t.as_array())
            .cloned()
            .unwrap_or_default();
        let rust_tokens = match doc.blocks.get(index) {
            Some(block) => &block.tokens,
            None => {
                if first_mismatch.is_none() {
                    first_mismatch = Some(format!("rust document has no block {index}"));
                }
                continue;
            }
        };
        if rust_tokens.len() != java_tokens.len() && first_mismatch.is_none() {
            first_mismatch = Some(format!(
                "block {index}: rust has {} tokens, oracle has {}",
                rust_tokens.len(),
                java_tokens.len()
            ));
        }
        for (position, java_token) in java_tokens.iter().enumerate() {
            tokens += 1;
            let Some(rust_token) = rust_tokens.get(position) else {
                continue;
            };
            let java_text = java_token.get("text").and_then(|t| t.as_str()).unwrap_or("");
            let number = |key: &str| java_token.get(key).and_then(|v| v.as_f64()).unwrap_or(0.0);
            let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
            let geometry_ok = close(rust_token.x, number("x"))
                && close(rust_token.y, number("y"))
                && close(rust_token.width, number("w"))
                && close(rust_token.height, number("h"));
            let font_ok = close(rust_token.font_size, number("fontSize"))
                && rust_token.font.as_deref().unwrap_or("")
                    == java_token.get("font").and_then(|f| f.as_str()).unwrap_or("")
                && rust_token.bold == java_token.get("bold").and_then(|v| v.as_bool()).unwrap_or(false)
                && rust_token.italic == java_token.get("italic").and_then(|v| v.as_bool()).unwrap_or(false);
            let text_ok = rust_token.text == java_text;

            if !text_ok {
                text_mismatches += 1;
            }
            if !geometry_ok {
                coordinate_mismatches += 1;
            }
            if !font_ok {
                font_mismatches += 1;
            }
            if text_ok && geometry_ok && font_ok {
                matching += 1;
            } else if first_mismatch.is_none() {
                first_mismatch = Some(format!(
                    "block {index} token {position}: rust {:?} ({}, {}), oracle {:?} ({}, {})",
                    rust_token.text,
                    rust_token.x,
                    rust_token.y,
                    java_text,
                    number("x"),
                    number("y")
                ));
            }
        }
    }

    json!({
        "blocks": java_blocks.len(),
        "tokens": tokens,
        "matching": matching,
        "textMismatches": text_mismatches,
        "coordinateMismatches": coordinate_mismatches,
        "fontMismatches": font_mismatches,
        "firstMismatch": first_mismatch.unwrap_or_default(),
    })
}

fn cmd_sax(args: &[String]) -> Result<(), String> {
    let kind = arg(args, "--kind").ok_or("--kind is required")?;
    let file = arg(args, "--file").ok_or("--file is required")?;
    let xml = std::fs::read_to_string(&file).map_err(|error| format!("{file}: {error}"))?;
    let value = match kind {
        "metadata" => serde_json::to_value(
            grobid_core::sax::parse_metadata(&xml).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?,
        "annotations" => serde_json::to_value(
            grobid_core::sax::parse_annotations(&xml).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?,
        "outline" => serde_json::to_value(
            grobid_core::sax::parse_outline(&xml).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?,
        "st36" => serde_json::to_value(
            grobid_core::sax::parse_st36(&xml).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?,
        "crossref" => serde_json::to_value(
            grobid_core::sax::parse_crossref(&xml).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?,
        "countrycodes" => serde_json::to_value(
            grobid_core::sax::parse_country_codes(&xml).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?,
        other => return Err(format!("unknown sax kind: {other}")),
    };
    let json = serde_json::to_string(&value).map_err(|error| error.to_string())?;
    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, &json).map_err(|error| format!("{out}: {error}"))?;
    } else {
        println!("{json}");
    }
    Ok(())
}

fn cmd_modellabel(args: &[String]) -> Result<(), String> {
    let features_path = arg(args, "--features").ok_or("--features is required")?;
    let model_path = arg(args, "--model").ok_or("--model is required")?;
    let out_path = arg(args, "--out").ok_or("--out is required")?;
    let features =
        std::fs::read_to_string(features_path).map_err(|e| format!("{features_path}: {e}"))?;
    let model = grobid_crf::CrfModel::load(Path::new(model_path))?;
    let labelled = model.label(&features);
    std::fs::write(out_path, labelled).map_err(|e| format!("{out_path}: {e}"))?;
    Ok(())
}

fn cmd_models(args: &[String]) -> Result<(), String> {
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let models_dir = PathBuf::from(grobid_home).join("models");
    let mut models = Vec::new();
    collect_models(&models_dir, &mut models)?;
    models.sort();
    if models.is_empty() {
        return Err(format!("no .wapiti models under {}", models_dir.display()));
    }
    let mut total = 0usize;
    for path in &models {
        match grobid_crf::CrfModel::load(path) {
            Ok(model) => {
                total += model.num_labels();
                println!(
                    "{:<70} labels={:<3} features={}",
                    path.strip_prefix(&models_dir).unwrap_or(path).display(),
                    model.num_labels(),
                    model.num_observations()
                );
            }
            Err(error) => println!("{:<70} ERROR {error}", path.display()),
        }
    }
    println!("{} models, {} label slots", models.len(), total);
    Ok(())
}

fn collect_models(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if !dir.exists() {
        return Err(format!("missing directory: {}", dir.display()));
    }
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if path.is_dir() {
            collect_models(&path, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("wapiti") {
            out.push(path);
        }
    }
    Ok(())
}

/// `zones` — the segmentation result as zone ranges, which is what every
/// downstream parser consumes. Java dumps the same list from `-mode zones`.
fn cmd_zones(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let compare_path = arg(args, "--compare").ok_or("--compare is required")?;

    let alto = read_text_lossy(alto_path)?;
    let mut doc = grobid_alto::parse_alto(&alto)?;
    doc.calculate_page_main_areas();
    doc.produce_statistics();

    let lexicon = Lexicon::load(grobid_home)?;
    let seg_features =
        grobid_engine::get_all_lines_featured(&doc, &lexicon).ok_or("no blocks in document")?;
    let seg_model = grobid_crf::CrfModel::load(Path::new(&format!(
        "{grobid_home}\\models\\segmentation\\model.wapiti"
    )))?;
    let seg_labelled = seg_model.label(&seg_features);
    let zones = grobid_engine::general_result_segmentation(&mut doc, &seg_labelled);

    let mut labels: Vec<&String> = zones.keys().collect();
    labels.sort();
    let mut actual: Vec<Value> = Vec::new();
    for label in labels {
        let Some(pieces) = zones.get(label) else { continue };
        if pieces.is_empty() {
            continue;
        }
        let pieces: Vec<Value> = pieces
            .iter()
            .map(|p| {
                json!({
                    "block": p.left.block_ptr,
                    "start": p.left.token_doc_pos,
                    "endBlock": p.right.block_ptr,
                    "end": p.right.token_doc_pos,
                })
            })
            .collect();
        actual.push(json!({ "label": label, "pieces": pieces }));
    }

    let compare_json =
        std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
    let expected: Value =
        serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
    let expected = expected.as_array().ok_or("oracle JSON is not an array")?;

    let total = actual.len().max(expected.len());
    let mut matching = 0;
    let mut first_diff = String::new();
    for i in 0..total {
        let left = actual.get(i);
        let right = expected.get(i);
        if left == right {
            matching += 1;
        } else if first_diff.is_empty() {
            first_diff = format!(
                "zone {i}: rust={} java={}",
                left.map(|v| v.to_string()).unwrap_or_else(|| "<none>".into()),
                right.map(|v| v.to_string()).unwrap_or_else(|| "<none>".into())
            );
        }
    }
    println!("zones={total} matching={matching}");
    if !first_diff.is_empty() {
        println!("{first_diff}");
    }
    if total > 0 && matching == total {
        Ok(())
    } else {
        Err("DIVERGENCE".to_string())
    }
}

/// Strings appended after the corpus tokens on both sides, so the lane also
/// covers inputs no PDF produces (empty prefix, astral chars, punctuation runs).
const TEXTUTILS_SAMPLES: &[&str] = &[
    "A", "AB", "ABC", "ABCD", "AbCd", "aBcDeF", "Hello", "HELLO", "12", "123", "A1", "a1b2",
    "A.B.C.", "U.S.A.", "e-mail", "co-op", "don't", "\u{201C}quoted\u{201D}", "(bracketed)",
    "[x]", "a,b;c:d", "na\u{00EF}ve", "\u{00DC}n\u{00EF}code", "The quick brown fox",
    "  leading", "trailing  ", "@PAGE", "@IMAGE", "x@PAGEy", "\u{216B}",
    "\u{2460}", "\u{5B66}", "\u{4E2D}\u{6587}", "\u{FF0C}\u{3002}", "a\tb", "\u{2026}",
    "\u{00A0}", "\u{2666}", "1.2", "1,2", "Page 3 of 9", "pp. 11-19", "\u{2013}\u{2014}",
    "a b c",
];

fn cmd_textutils(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let alto = read_text_lossy(alto_path)?;
    let doc = grobid_alto::parse_alto(&alto)?;

    let mut samples: Vec<String> = doc.tokenizations.iter().map(|t| t.t().to_string()).collect();
    samples.extend(TEXTUTILS_SAMPLES.iter().map(|s| s.to_string()));

    let mut records = Vec::with_capacity(samples.len());
    for s in &samples {
        let p: Vec<String> = (1..=4)
            .map(|n| grobid_core::unicode::prefix_utf16(s, n))
            .collect();
        let u: Vec<String> = (1..=4)
            .map(|n| grobid_core::unicode::suffix_utf16(s, n))
            .collect();
        records.push(json!({
            "s": s,
            "p": p,
            "u": u,
            "pp": grobid_core::unicode::punctuation_profile(s),
            "fl": grobid_core::unicode::filter_line(s),
            "ws": grobid_core::unicode::word_shape(s),
            "wt": grobid_core::unicode::word_shape_trimmed(s),
            "up": grobid_core::unicode::is_all_upper_case(s),
            "lo": grobid_core::unicode::is_all_lower_case(s),
            "dg": grobid_core::unicode::test_digit(s),
        }));
    }
    let actual = Value::Array(records);

    if let Some(out_path) = arg(args, "--out") {
        std::fs::write(out_path, actual.to_string()).map_err(|e| format!("{out_path}: {e}"))?;
    }

    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected = expected.as_array().ok_or("textutils oracle is not an array")?;
        let actual = actual.as_array().unwrap();
        let mut diffs = Vec::new();
        if expected.len() != actual.len() {
            diffs.push(format!(
                "sample count: rust {} java {}",
                actual.len(),
                expected.len()
            ));
        }
        let mut compared = 0usize;
        for (index, (rust, java)) in actual.iter().zip(expected.iter()).enumerate() {
            for field in ["s", "p", "u", "pp", "fl", "ws", "wt", "up", "lo", "dg"] {
                if rust.get(field) != java.get(field) {
                    if diffs.len() < 25 {
                        diffs.push(format!(
                            "#{index} {field}: rust {} java {}",
                            rust.get(field).map(|v| v.to_string()).unwrap_or_default(),
                            java.get(field).map(|v| v.to_string()).unwrap_or_default()
                        ));
                    }
                }
            }
            compared += 1;
        }
        println!(
            "textutils: {compared} samples x 10 fields, {} differences",
            diffs.len()
        );
        if diffs.is_empty() {
            println!("TEXTUTILS PARITY OK");
        } else {
            for diff in &diffs {
                println!("  {diff}");
            }
            return Err("textutils parity failed".to_string());
        }
    }
    Ok(())
}

fn cmd_date(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let alto = read_text_lossy(alto_path)?;
    let doc = grobid_alto::parse_alto(&alto)?;

    let home = grobid_core::properties::GrobidProperties::new(grobid_home)?;
    let model_path = home.model_path("DATE").ok_or("no DATE model")?;
    let model = grobid_crf::CrfModel::load(&model_path)?;
    let lexicon = Lexicon::load(grobid_home)?;
    let dates = grobid_engine::date::process(&doc.tokenizations, &model, &lexicon)?;

    let records: Vec<Value> = dates
        .iter()
        .map(|date| {
            json!({
                "d": date.day,
                "m": date.month,
                "y": date.year,
                "ds": date.day_string,
                "ms": date.month_string,
                "ys": date.year_string,
            })
        })
        .collect();
    let actual = Value::Array(records);

    if let Some(out_path) = arg(args, "--out") {
        std::fs::write(out_path, actual.to_string()).map_err(|e| format!("{out_path}: {e}"))?;
    }
    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected = expected.as_array().ok_or("date oracle is not an array")?;
        let actual = actual.as_array().unwrap();
        let mut diffs = Vec::new();
        if expected.len() != actual.len() {
            diffs.push(format!("dates: rust {} java {}", actual.len(), expected.len()));
        }
        for (index, (rust, java)) in actual.iter().zip(expected.iter()).enumerate() {
            for field in ["d", "m", "y", "ds", "ms", "ys"] {
                if rust.get(field) != java.get(field) {
                    if diffs.len() < 20 {
                        diffs.push(format!(
                            "#{index} {field}: rust {} java {}",
                            rust.get(field).map(|v| v.to_string()).unwrap_or_default(),
                            java.get(field).map(|v| v.to_string()).unwrap_or_default()
                        ));
                    }
                }
            }
        }
        println!("date: {} dates, {} differences", actual.len(), diffs.len());
        if diffs.is_empty() {
            println!("DATE PARITY OK");
        } else {
            for diff in &diffs {
                println!("  {diff}");
            }
            return Err("date parity failed".to_string());
        }
    }
    Ok(())
}

fn cmd_datefeatures(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let alto = read_text_lossy(alto_path)?;
    let doc = grobid_alto::parse_alto(&alto)?;
    let lexicon = Lexicon::load(grobid_home)?;
    let (lines, _) = grobid_engine::date::prepare(&doc.tokenizations);
    let features = grobid_engine::vectors::add_features_date(&lines, &lexicon);

    if let Some(out_path) = arg(args, "--out") {
        let payload = json!({ "features": features });
        std::fs::write(out_path, payload.to_string()).map_err(|e| format!("{out_path}: {e}"))?;
    }
    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected = expected.get("features").and_then(|v| v.as_str()).unwrap_or("");
        let report = compare_linewise(&features, expected);
        println!("datefeatures diff: {report}");
        if report.get("firstDiff").is_some() {
            return Err("datefeatures parity failed".to_string());
        }
        println!("DATEFEATURES PARITY OK");
    }
    Ok(())
}

fn cmd_datelabels(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let alto = read_text_lossy(alto_path)?;
    let doc = grobid_alto::parse_alto(&alto)?;
    let home = grobid_core::properties::GrobidProperties::new(grobid_home)?;
    let model = grobid_crf::CrfModel::load(&home.model_path("DATE").ok_or("no DATE model")?)?;
    let lexicon = Lexicon::load(grobid_home)?;
    let (lines, _) = grobid_engine::date::prepare(&doc.tokenizations);
    let features = grobid_engine::vectors::add_features_date(&lines, &lexicon);
    let labelled = model.label(&features);
    let out_path = arg(args, "--out").ok_or("--out is required")?;
    std::fs::write(out_path, json!({ "labels": labelled }).to_string())
        .map_err(|e| format!("{out_path}: {e}"))?;
    Ok(())
}

fn cmd_author(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let alto = read_text_lossy(alto_path)?;
    let doc = grobid_alto::parse_alto(&alto)?;
    let home = grobid_core::properties::GrobidProperties::new(grobid_home)?;
    let model = grobid_crf::CrfModel::load(&home.model_path("NAMES_HEADER").ok_or("no NAMES_HEADER model")?)?;
    let lexicon = Lexicon::load(grobid_home)?;
    let persons = grobid_engine::author::processing(&doc.tokenizations, true, &model, &lexicon);
    let records: Vec<Value> = persons
        .iter()
        .map(|person| {
            json!({
                "first": person.first_name,
                "middle": person.middle_name,
                "last": person.last_name,
                "title": person.title,
                "suffix": person.suffix,
                "markers": person.markers,
            })
        })
        .collect();
    let actual = Value::Array(records);
    if let Some(out_path) = arg(args, "--out") {
        std::fs::write(out_path, actual.to_string()).map_err(|e| format!("{out_path}: {e}"))?;
    }
    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected = expected.as_array().ok_or("author oracle is not an array")?;
        let actual = actual.as_array().unwrap();
        let mut diffs = Vec::new();
        if expected.len() != actual.len() {
            diffs.push(format!("persons: rust {} java {}", actual.len(), expected.len()));
        }
        for (index, (rust, java)) in actual.iter().zip(expected.iter()).enumerate() {
            for field in ["first", "middle", "last", "title", "suffix", "markers"] {
                if rust.get(field) != java.get(field) {
                    if diffs.len() < 20 {
                        diffs.push(format!(
                            "#{index} {field}: rust {} java {}",
                            rust.get(field).map(|v| v.to_string()).unwrap_or_default(),
                            java.get(field).map(|v| v.to_string()).unwrap_or_default()
                        ));
                    }
                }
            }
        }
        println!("author: {} persons, {} differences", actual.len(), diffs.len());
        if diffs.is_empty() {
            println!("AUTHOR PARITY OK");
        } else {
            for diff in &diffs {
                println!("  {diff}");
            }
            return Err("author parity failed".to_string());
        }
    }
    Ok(())
}

fn cmd_affiliation(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let alto = read_text_lossy(alto_path)?;
    let doc = grobid_alto::parse_alto(&alto)?;
    let home = grobid_core::properties::GrobidProperties::new(grobid_home)?;
    let model = grobid_crf::CrfModel::load(
        &home
            .model_path("AFFILIATION_ADDRESS")
            .ok_or("no AFFILIATION_ADDRESS model")?,
    )?;
    let lexicon = Lexicon::load(grobid_home)?;
    let segments = vec![doc.tokenizations.clone()];
    let affiliations =
        grobid_engine::affiliation::processing_layout_tokens(&segments, &model, &lexicon);
    let records: Vec<Value> = affiliations
        .iter()
        .map(|a| {
            json!({
                "marker": a.marker,
                "institutions": a.institutions,
                "departments": a.departments,
                "laboratories": a.laboratories,
                "country": a.country,
                "postCode": a.post_code,
                "postBox": a.post_box,
                "region": a.region,
                "settlement": a.settlement,
                "addrLine": a.addr_line,
                "raw": a.raw_affiliation_string,
            })
        })
        .collect();
    let actual = Value::Array(records);
    if let Some(out_path) = arg(args, "--out") {
        std::fs::write(out_path, actual.to_string()).map_err(|e| format!("{out_path}: {e}"))?;
    }
    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected = expected.as_array().ok_or("affiliation oracle is not an array")?;
        let actual = actual.as_array().unwrap();
        let mut diffs = Vec::new();
        if expected.len() != actual.len() {
            diffs.push(format!(
                "affiliations: rust {} java {}",
                actual.len(),
                expected.len()
            ));
        }
        for (index, (rust, java)) in actual.iter().zip(expected.iter()).enumerate() {
            for field in [
                "marker",
                "institutions",
                "departments",
                "laboratories",
                "country",
                "postCode",
                "postBox",
                "region",
                "settlement",
                "addrLine",
                "raw",
            ] {
                if rust.get(field) != java.get(field) {
                    if diffs.len() < 25 {
                        diffs.push(format!(
                            "#{index} {field}: rust {} java {}",
                            rust.get(field).map(|v| v.to_string()).unwrap_or_default(),
                            java.get(field).map(|v| v.to_string()).unwrap_or_default()
                        ));
                    }
                }
            }
        }
        println!(
            "affiliation: {} records, {} differences",
            actual.len(),
            diffs.len()
        );
        if diffs.is_empty() {
            println!("AFFILIATION PARITY OK");
        } else {
            for diff in &diffs {
                println!("  {diff}");
            }
            return Err("affiliation parity failed".to_string());
        }
    }
    Ok(())
}

fn cmd_affiliationfeatures(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let alto = read_text_lossy(alto_path)?;
    let doc = grobid_alto::parse_alto(&alto)?;
    let home = grobid_core::properties::GrobidProperties::new(grobid_home)?;
    let model = grobid_crf::CrfModel::load(
        &home
            .model_path("AFFILIATION_ADDRESS")
            .ok_or("no AFFILIATION_ADDRESS model")?,
    )?;
    let lexicon = Lexicon::load(grobid_home)?;
    let segments = vec![doc.tokenizations.clone()];
    let blocks = grobid_engine::affiliation::get_affiliation_blocks_from_segments(&segments);
    let places = vec![lexicon.token_positions_location_names(&doc.tokenizations)];
    let countries = vec![lexicon.token_positions_country_names(&doc.tokenizations)];
    let all_tokens = vec![doc.tokenizations.clone()];
    let features = grobid_engine::vectors::add_features_affiliation_address(
        &blocks,
        &all_tokens,
        &places,
        &countries,
        &lexicon,
    );
    let labelled = model.label(&features);
    if let Some(out_path) = arg(args, "--out") {
        std::fs::write(out_path, json!({"features": features, "labels": labelled}).to_string())
            .map_err(|e| format!("{out_path}: {e}"))?;
    }
    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected_features = expected.get("features").and_then(|v| v.as_str()).unwrap_or("");
        let report = compare_linewise(&features, expected_features);
        println!("affiliationfeatures diff: {report}");
        if report
            .get("firstMismatch")
            .map(|v| v.as_i64().unwrap_or(-1))
            .unwrap_or(-1)
            >= 0
        {
            return Err("affiliationfeatures parity failed".to_string());
        }
        let expected_labels = expected.get("labels").and_then(|v| v.as_str()).unwrap_or("");
        if !label_streams_equal(&labelled, expected_labels) {
            return Err("affiliation labels differ".to_string());
        }
        println!("AFFILIATIONFEATURES PARITY OK");
    }
    Ok(())
}

fn cmd_affiliationclusters(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let alto = read_text_lossy(alto_path)?;
    let doc = grobid_alto::parse_alto(&alto)?;
    let home = grobid_core::properties::GrobidProperties::new(grobid_home)?;
    let model = grobid_crf::CrfModel::load(
        &home
            .model_path("AFFILIATION_ADDRESS")
            .ok_or("no AFFILIATION_ADDRESS model")?,
    )?;
    let lexicon = Lexicon::load(grobid_home)?;
    let segments = vec![doc.tokenizations.clone()];
    let blocks = grobid_engine::affiliation::get_affiliation_blocks_from_segments(&segments);
    let places = vec![lexicon.token_positions_location_names(&doc.tokenizations)];
    let countries = vec![lexicon.token_positions_country_names(&doc.tokenizations)];
    let all_tokens = vec![doc.tokenizations.clone()];
    let features = grobid_engine::vectors::add_features_affiliation_address(
        &blocks,
        &all_tokens,
        &places,
        &countries,
        &lexicon,
    );
    let labelled = model.label(&features);
    let mut records = Vec::new();
    for cluster in grobid_engine::tokenization::cluster(&grobid_engine::tokenization::synchronize(
        &labelled,
        &doc.tokenizations,
    )) {
        let tokens: Vec<_> = cluster
            .containers
            .iter()
            .flat_map(|container| container.tokens.iter().cloned())
            .collect();
        let text: String = tokens.iter().map(|t| t.text.as_str()).collect();
        let text = text.replace('\n', " ");
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let first = tokens.first();
        let last = tokens.last();
        records.push(json!({
            "label": cluster.label,
            "text": text,
            "n": tokens.len(),
            "firstOffset": first.map(|t| t.offset).unwrap_or(-1),
            "lastEnd": last.map(|t| t.offset + t.text.encode_utf16().count() as i32).unwrap_or(-1),
            "lastY": last.map(|t| t.y).unwrap_or(-1.0),
            "lastPage": last.map(|t| t.page).unwrap_or(-1),
        }));
    }
    let out_path = arg(args, "--out").ok_or("--out is required")?;
    std::fs::write(out_path, Value::Array(records).to_string())
        .map_err(|e| format!("{out_path}: {e}"))?;
    Ok(())
}

fn load_citation_tokens(path: &str) -> Result<Vec<Vec<grobid_core::layout::LayoutToken>>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let mut all = Vec::new();
    for raw in text.lines() {
        let input = grobid_core::unicode::normalise_text(raw);
        let input = grobid_engine::citation::strip_reference_chars(&input);
        if input.trim().is_empty() {
            continue;
        }
        let tokens = grobid_core::analyzer::retokenize_subdigits_from_layout_token(
            &grobid_core::analyzer::tokenize_with_layout_token(&input),
        );
        all.push(tokens);
    }
    Ok(all)
}

fn cmd_fundingfeatures(args: &[String]) -> Result<(), String> {
    let refs_path = arg(args, "--refs").ok_or("--refs is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let home = grobid_core::properties::GrobidProperties::new(grobid_home)?;
    let lexicon = Lexicon::load(grobid_home)?;
    let model = grobid_crf::CrfModel::load(
        &home
            .model_path("FUNDING_ACKNOWLEDGEMENT")
            .ok_or("no FUNDING_ACKNOWLEDGEMENT model")?,
    )?;
    let text = std::fs::read_to_string(refs_path).map_err(|e| format!("{refs_path}: {e}"))?;
    let mut records = Vec::new();
    for raw in text.lines() {
        if raw.trim().is_empty() {
            continue;
        }
        let normalized = grobid_core::unicode::normalise_text(raw);
        let tokens = grobid_core::analyzer::tokenize_with_layout_token(&normalized);
        let features = grobid_engine::vectors::add_features_funding(&tokens, None, &lexicon);
        let labels = model.label(&features);
        records.push(json!({ "features": features, "labels": labels }));
    }
    let actual = json!({ "records": records });
    if let Some(out_path) = arg(args, "--out") {
        std::fs::write(out_path, actual.to_string()).map_err(|e| format!("{out_path}: {e}"))?;
    }
    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected = expected
            .get("records")
            .and_then(|v| v.as_array())
            .ok_or("funding oracle has no records")?;
        let actual_records = actual.get("records").and_then(|v| v.as_array()).unwrap();
        let mut differences = 0usize;
        for (index, (rust, java)) in actual_records.iter().zip(expected.iter()).enumerate() {
            let rust_features = rust.get("features").and_then(|v| v.as_str()).unwrap_or("");
            let java_features = java.get("features").and_then(|v| v.as_str()).unwrap_or("");
            let report = compare_linewise(rust_features, java_features);
            if report
                .get("firstMismatch")
                .map(|v| v.as_i64().unwrap_or(-1))
                .unwrap_or(-1)
                >= 0
            {
                println!("record {index} features: {report}");
                differences += 1;
            }
            let rust_labels = rust.get("labels").and_then(|v| v.as_str()).unwrap_or("");
            let java_labels = java.get("labels").and_then(|v| v.as_str()).unwrap_or("");
            if !label_streams_equal(rust_labels, java_labels) {
                println!("record {index} labels differ");
                differences += 1;
            }
        }
        println!(
            "fundingfeatures: {} records, {} differences",
            actual_records.len(),
            differences
        );
        if differences == 0 {
            println!("FUNDINGFEATURES PARITY OK");
        } else {
            return Err("fundingfeatures parity failed".to_string());
        }
    }
    Ok(())
}

fn funding_json(funding: &grobid_core::data::Funding) -> Value {
    json!({
        "funder": funding.funder.as_ref().map(|funder| json!({
            "fullName": funder.full_name.clone(),
            "abbreviatedName": funder.abbreviated_name.clone(),
        })),
        "grantNumber": funding.grant_number.clone(),
        "grantName": funding.grant_name.clone(),
        "programFullName": funding.program_full_name.clone(),
        "programAbbreviatedName": funding.program_abbreviated_name.clone(),
        "projectFullName": funding.project_full_name.clone(),
        "projectAbbreviatedName": funding.project_abbreviated_name.clone(),
        "url": funding.url.clone(),
    })
}

fn cmd_funding(args: &[String]) -> Result<(), String> {
    let refs_path = arg(args, "--refs").ok_or("--refs is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let home = grobid_core::properties::GrobidProperties::new(grobid_home)?;
    let lexicon = Lexicon::load(grobid_home)?;
    let model = grobid_crf::CrfModel::load(
        &home
            .model_path("FUNDING_ACKNOWLEDGEMENT")
            .ok_or("no FUNDING_ACKNOWLEDGEMENT model")?,
    )?;
    let text = std::fs::read_to_string(refs_path).map_err(|e| format!("{refs_path}: {e}"))?;
    let mut records = Vec::new();
    for raw in text.lines() {
        if raw.trim().is_empty() {
            continue;
        }
        let Some((annotations, parsed)) =
            grobid_engine::funding::processing_string(raw, &model, &lexicon)
        else {
            records.push(Value::Null);
            continue;
        };
        records.push(json!({
            "annotations": annotations,
            "fundings": parsed.fundings.iter().map(funding_json).collect::<Vec<_>>(),
            "persons": parsed.persons.iter().map(|person| json!({ "rawName": person.raw_name.clone() })).collect::<Vec<_>>(),
            "affiliations": parsed.affiliations.iter().map(|affiliation| json!({
                "affiliationString": affiliation.affiliation_string.clone(),
                "rawAffiliationString": affiliation.raw_affiliation_string.clone(),
                "isInfrastructure": affiliation.is_infrastructure,
            })).collect::<Vec<_>>(),
        }));
    }
    let actual = json!({ "records": records });
    if let Some(out_path) = arg(args, "--out") {
        std::fs::write(out_path, actual.to_string()).map_err(|e| format!("{out_path}: {e}"))?;
    }
    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected = expected
            .get("records")
            .and_then(|v| v.as_array())
            .ok_or("funding oracle has no records")?;
        let actual_records = actual.get("records").and_then(|v| v.as_array()).unwrap();
        let mut differences = 0usize;
        for (index, (rust, java)) in actual_records.iter().zip(expected.iter()).enumerate() {
            for field in ["annotations", "fundings", "persons", "affiliations"] {
                if rust.get(field) != java.get(field) {
                    if differences < 20 {
                        println!(
                            "#{index} {field}: rust {} java {}",
                            rust.get(field).map(|v| v.to_string()).unwrap_or_default(),
                            java.get(field).map(|v| v.to_string()).unwrap_or_default()
                        );
                    }
                    differences += 1;
                }
            }
        }
        println!(
            "funding: {} records, {} differences",
            actual_records.len(),
            differences
        );
        if differences == 0 {
            println!("FUNDING PARITY OK");
        } else {
            return Err("funding parity failed".to_string());
        }
    }
    Ok(())
}

fn cmd_citationfeatures(args: &[String]) -> Result<(), String> {
    let refs_path = arg(args, "--refs").ok_or("--refs is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let lexicon = Lexicon::load(grobid_home)?;
    let token_lists = load_citation_tokens(refs_path)?;
    let mut features = String::new();
    for tokens in &token_lists {
        let block = grobid_engine::citation::features_for_tokens(tokens, &lexicon);
        features.push_str(&block);
        features.push_str("\n\n");
    }
    let home = grobid_core::properties::GrobidProperties::new(grobid_home)?;
    let model = grobid_crf::CrfModel::load(&home.model_path("CITATION").ok_or("no CITATION model")?)?;
    let labelled = model.label(&features);
    if let Some(out_path) = arg(args, "--out") {
        let payload = json!({ "features": features, "labels": labelled });
        std::fs::write(out_path, payload.to_string()).map_err(|e| format!("{out_path}: {e}"))?;
    }
    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected_features = expected.get("features").and_then(|v| v.as_str()).unwrap_or("");
        let report = compare_linewise(&features, expected_features);
        println!("citationfeatures diff: {report}");
        if report
            .get("firstMismatch")
            .map(|v| v.as_i64().unwrap_or(-1))
            .unwrap_or(-1)
            >= 0
        {
            return Err("citationfeatures parity failed".to_string());
        }
        let expected_labels = expected.get("labels").and_then(|v| v.as_str()).unwrap_or("");
        if !label_streams_equal(&labelled, expected_labels) {
            return Err("citation labels differ".to_string());
        }
        println!("CITATIONFEATURES PARITY OK");
    }
    Ok(())
}

fn cmd_citation(args: &[String]) -> Result<(), String> {
    let refs_path = arg(args, "--refs").ok_or("--refs is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let home = grobid_core::properties::GrobidProperties::new(grobid_home)?;
    let model = grobid_crf::CrfModel::load(&home.model_path("CITATION").ok_or("no CITATION model")?)?;
    let lexicon = Lexicon::load(grobid_home)?;
    let token_lists = load_citation_tokens(refs_path)?;
    let mut features = String::new();
    for tokens in &token_lists {
        features.push_str(&grobid_engine::citation::features_for_tokens(tokens, &lexicon));
        features.push_str("\n\n");
    }
    let labelled = model.label(&features);
    let blocks: Vec<&str> = labelled.split("\n\n").collect();
    let mut records = Vec::new();
    for (index, tokens) in token_lists.iter().enumerate() {
        let Some(block) = blocks.get(index) else { break };
        let item = grobid_engine::citation::result_extraction_layout_tokens(block, tokens);
        records.push(json!({
            "title": item.title,
            "authors": item.authors,
            "journal": item.journal,
            "bookTitle": item.book_title,
            "serieTitle": item.serie_title,
            "volume": item.volume_block,
            "issue": item.issue,
            "pages": item.page_range,
            "publisher": item.publisher,
            "date": item.publication_date,
            "location": item.location,
            "institution": item.institution,
            "editors": item.editors,
            "collaboration": item.collaboration,
            "note": item.note,
            "doi": item.doi,
            "arxiv": item.arxiv_id,
            "web": item.web,
        }));
    }
    let actual = json!({ "records": records });
    if let Some(out_path) = arg(args, "--out") {
        std::fs::write(out_path, actual.to_string()).map_err(|e| format!("{out_path}: {e}"))?;
    }
    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected = expected
            .get("records")
            .and_then(|v| v.as_array())
            .ok_or("citation oracle has no records")?;
        let actual_records = actual.get("records").and_then(|v| v.as_array()).unwrap();
        let fields = [
            "title",
            "authors",
            "journal",
            "bookTitle",
            "serieTitle",
            "volume",
            "issue",
            "pages",
            "publisher",
            "date",
            "location",
            "institution",
            "editors",
            "collaboration",
            "note",
            "doi",
            "arxiv",
            "web",
        ];
        let mut diffs = Vec::new();
        if expected.len() != actual_records.len() {
            diffs.push(format!(
                "records: rust {} java {}",
                actual_records.len(),
                expected.len()
            ));
        }
        for (index, (rust, java)) in actual_records.iter().zip(expected.iter()).enumerate() {
            for field in fields {
                if rust.get(field) != java.get(field) {
                    if diffs.len() < 25 {
                        diffs.push(format!(
                            "#{index} {field}: rust {} java {}",
                            rust.get(field).map(|v| v.to_string()).unwrap_or_default(),
                            java.get(field).map(|v| v.to_string()).unwrap_or_default()
                        ));
                    }
                }
            }
        }
        println!(
            "citation: {} records, {} differences",
            actual_records.len(),
            diffs.len()
        );
        if diffs.is_empty() {
            println!("CITATION PARITY OK");
        } else {
            for diff in &diffs {
                println!("  {diff}");
            }
            return Err("citation parity failed".to_string());
        }
    }
    Ok(())
}

fn person_json(person: &grobid_core::data::Person) -> Value {
    json!({
        "firstName": person.first_name.clone(),
        "middleName": person.middle_name.clone(),
        "lastName": person.last_name.clone(),
        "title": person.title.clone(),
        "suffix": person.suffix.clone(),
    })
}

fn cmd_citationprocess(args: &[String]) -> Result<(), String> {
    let refs_path = arg(args, "--refs").ok_or("--refs is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let home = grobid_core::properties::GrobidProperties::new(grobid_home)?;
    let lexicon = Lexicon::load(grobid_home)?;
    let citation_model =
        grobid_crf::CrfModel::load(&home.model_path("CITATION").ok_or("no CITATION model")?)?;
    let names_model =
        grobid_crf::CrfModel::load(&home.model_path("NAMES_CITATION").ok_or("no NAMES_CITATION model")?)?;
    let date_model = grobid_crf::CrfModel::load(&home.model_path("DATE").ok_or("no DATE model")?)?;
    let context = grobid_engine::citation::CitationContext {
        citation: &citation_model,
        names: &names_model,
        dates: &date_model,
        lexicon: &lexicon,
    };
    let text = std::fs::read_to_string(refs_path).map_err(|e| format!("{refs_path}: {e}"))?;
    let refs: Vec<String> = text.lines().map(str::to_string).collect();
    let items = grobid_engine::citation::processing_string_multiple(&refs, &context);
    let mut records = Vec::new();
    for item in &items {
        let Some(item) = item else {
            records.push(Value::Null);
            continue;
        };
        records.push(json!({
            "title": item.title,
            "authors": item.authors,
            "journal": item.journal,
            "bookTitle": item.book_title,
            "serieTitle": item.serie_title,
            "volume": item.volume_block,
            "issue": item.issue,
            "pages": item.page_range,
            "publisher": item.publisher,
            "date": item.publication_date,
            "normalizedDate": item.normalized_publication_date.as_ref().and_then(|d| d.normalized.clone()),
            "location": item.location,
            "institution": item.institution,
            "editors": item.editors,
            "collaboration": item.collaboration,
            "note": item.note,
            "doi": item.doi,
            "arxiv": item.arxiv_id,
            "web": item.web,
            "reference": item.reference,
            "originalAuthors": item.original_authors,
            "originalEditors": item.original_editors,
            "fullAuthors": item.full_authors.as_ref().map(|people| people.iter().map(person_json).collect::<Vec<_>>()),
            "fullEditors": item.full_editors.as_ref().map(|people| people.iter().map(person_json).collect::<Vec<_>>()),
        }));
    }
    let actual = json!({ "records": records });
    if let Some(out_path) = arg(args, "--out") {
        std::fs::write(out_path, actual.to_string()).map_err(|e| format!("{out_path}: {e}"))?;
    }
    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected = expected
            .get("records")
            .and_then(|v| v.as_array())
            .ok_or("citation oracle has no records")?;
        let actual_records = actual.get("records").and_then(|v| v.as_array()).unwrap();
        let mut diffs = Vec::new();
        if expected.len() != actual_records.len() {
            diffs.push(format!(
                "records: rust {} java {}",
                actual_records.len(),
                expected.len()
            ));
        }
        for (index, (rust, java)) in actual_records.iter().zip(expected.iter()).enumerate() {
            let Some(rust) = rust.as_object() else {
                if rust != java && diffs.len() < 25 {
                    diffs.push(format!("#{index}: rust null"));
                }
                continue;
            };
            let Some(java) = java.as_object() else {
                if diffs.len() < 25 {
                    diffs.push(format!("#{index}: java null"));
                }
                continue;
            };
            for (field, value) in rust {
                if java.get(field) != Some(value) {
                    if diffs.len() < 25 {
                        diffs.push(format!(
                            "#{index} {field}: rust {} java {}",
                            value,
                            java.get(field).map(|v| v.to_string()).unwrap_or_default()
                        ));
                    }
                }
            }
        }
        println!(
            "citationprocess: {} records, {} differences",
            actual_records.len(),
            diffs.len()
        );
        if diffs.is_empty() {
            println!("CITATIONPROCESS PARITY OK");
        } else {
            for diff in &diffs {
                println!("  {diff}");
            }
            return Err("citationprocess parity failed".to_string());
        }
    }
    Ok(())
}

fn cmd_namefeatures(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let alto = read_text_lossy(alto_path)?;
    let doc = grobid_alto::parse_alto(&alto)?;
    let lexicon = Lexicon::load(grobid_home)?;
    let titles = lexicon.token_positions_person_title(&doc.tokenizations);
    let suffixes = lexicon.token_positions_person_suffix(&doc.tokenizations);
    let features = grobid_engine::vectors::add_features_name(
        &doc.tokenizations,
        None,
        &titles,
        &suffixes,
        &lexicon,
    );
    if let Some(compare_path) = arg(args, "--compare") {
        let compare_json =
            std::fs::read_to_string(compare_path).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected: Value =
            serde_json::from_str(&compare_json).map_err(|e| format!("{compare_path}: {e}"))?;
        let expected = expected.get("features").and_then(|v| v.as_str()).unwrap_or("");
        let report = compare_linewise(&features, expected);
        println!("namefeatures diff: {report}");
        if report.get("firstMismatch").map(|v| v.as_i64().unwrap_or(-1)).unwrap_or(-1) >= 0 {
            return Err("namefeatures parity failed".to_string());
        }
        println!("NAMEFEATURES PARITY OK");
    }
    Ok(())
}

fn cmd_nameclusters(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let alto = read_text_lossy(alto_path)?;
    let doc = grobid_alto::parse_alto(&alto)?;
    let home = grobid_core::properties::GrobidProperties::new(grobid_home)?;
    let model = grobid_crf::CrfModel::load(&home.model_path("NAMES_HEADER").ok_or("no NAMES_HEADER model")?)?;
    let lexicon = Lexicon::load(grobid_home)?;
    let titles = lexicon.token_positions_person_title(&doc.tokenizations);
    let suffixes = lexicon.token_positions_person_suffix(&doc.tokenizations);
    let features = grobid_engine::vectors::add_features_name(
        &doc.tokenizations,
        None,
        &titles,
        &suffixes,
        &lexicon,
    );
    let labelled = model.label(&features);
    let clusters = grobid_engine::tokenization::cluster(&grobid_engine::tokenization::synchronize(
        &labelled,
        &doc.tokenizations,
    ));
    let records: Vec<Value> = clusters
        .iter()
        .map(|cluster| {
            let text: String = cluster
                .containers
                .iter()
                .flat_map(|c| c.tokens.iter())
                .map(|t| t.t())
                .collect();
            json!({
                "l": cluster.label,
                "t": text.split_whitespace().collect::<Vec<_>>().join(" "),
            })
        })
        .collect();
    let out_path = arg(args, "--out").ok_or("--out is required")?;
    std::fs::write(out_path, Value::Array(records).to_string()).map_err(|e| format!("{out_path}: {e}"))?;
    Ok(())
}

fn cmd_namelabels(args: &[String]) -> Result<(), String> {
    let alto_path = arg(args, "--alto").ok_or("--alto is required")?;
    let grobid_home = arg(args, "--grobid-home").ok_or("--grobid-home is required")?;
    let alto = read_text_lossy(alto_path)?;
    let doc = grobid_alto::parse_alto(&alto)?;
    let home = grobid_core::properties::GrobidProperties::new(grobid_home)?;
    let model = grobid_crf::CrfModel::load(&home.model_path("NAMES_HEADER").ok_or("no NAMES_HEADER model")?)?;
    let lexicon = Lexicon::load(grobid_home)?;
    let titles = lexicon.token_positions_person_title(&doc.tokenizations);
    let suffixes = lexicon.token_positions_person_suffix(&doc.tokenizations);
    let features = grobid_engine::vectors::add_features_name(
        &doc.tokenizations,
        None,
        &titles,
        &suffixes,
        &lexicon,
    );
    let labelled = model.label(&features);
    let out_path = arg(args, "--out").ok_or("--out is required")?;
    std::fs::write(out_path, json!({ "labels": labelled }).to_string()).map_err(|e| format!("{out_path}: {e}"))?;
    Ok(())
}

