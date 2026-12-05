//! `FigureParser` and `TableParser` extraction plus training-data XML.
//!
//! The extraction path is the one the full-text cascade uses: labels are
//! re-aligned with layout tokens, clustered, and folded into `Figure` /
//! `Table` fields. The training path mirrors the Java writers field by field,
//! including the `<other>` / `<content>` bare-text special cases.

use grobid_core::data::{Figure, Table};
use grobid_core::layout::Document;
use grobid_core::layout::LayoutToken;
use grobid_core::unicode::html_encode;

use crate::tokenization::{cluster, plain_label, synchronize, TaggingTokenCluster};

pub const FIG_DESC: &str = "<figDesc>";
pub const FIG_HEAD: &str = "<figure_head>";
pub const FIG_CONTENT: &str = "<content>";
pub const FIG_LABEL: &str = "<label>";
pub const FIG_OTHER: &str = "<other>";
pub const TBL_NOTE: &str = "<note>";

fn clusters_for(result: &str, tokens: &[LayoutToken]) -> Vec<TaggingTokenCluster> {
    let containers = synchronize(result, tokens);
    cluster(&containers)
}

/// `FigureParser.getExtractionResult`
pub fn figure_extraction_result(tokenizations: &[LayoutToken], result: &str) -> Figure {
    let mut figure = Figure::new();
    figure.layout_tokens = tokenizations.to_vec();

    for cluster in clusters_for(result, tokenizations) {
        let content = Document::normalize_tokens_text(&cluster.concat_tokens());
        match cluster.label.as_str() {
            FIG_DESC => {
                figure.append_caption(&content);
                figure.append_caption_layout_tokens(&cluster.concat_tokens());
            }
            FIG_HEAD => figure.append_header(&content),
            FIG_LABEL => {
                figure.append_label(&content);
                figure.append_header(&format!(" {} ", content));
            }
            FIG_OTHER => figure.add_discarded_piece_tokens(cluster.concat_tokens()),
            FIG_CONTENT => figure.append_content(&content),
            _ => {}
        }
    }
    figure
}

/// `TableParser.getExtractionResult`
pub fn table_extraction_result(tokenizations: &[LayoutToken], result: &str) -> Vec<Table> {
    let mut tables = Vec::new();
    let mut table = Table::new();
    let mut previous_label: Option<String> = None;
    if std::env::var_os("GROBID_TRACE_TABLE_LABELS").is_some() {
        let containers = crate::tokenization::synchronize(result, tokenizations);
        eprintln!(
            "TABLE SYNC containers={} some={} labels={:?}",
            containers.len(),
            containers.iter().flatten().count(),
            containers
                .iter()
                .flatten()
                .take(10)
                .map(|container| container.label.as_str())
                .collect::<Vec<_>>()
        );
        let clusters = clusters_for(result, tokenizations);
        let mut counts = std::collections::HashMap::new();
        for cluster in &clusters {
            *counts.entry(cluster.label.clone()).or_insert(0usize) += 1;
        }
        eprintln!(
            "TABLE LABELS clusters={} counts={counts:?}",
            clusters.len()
        );
        for cluster in clusters.iter().take(12) {
            eprintln!(
                "  CL {} {:?}",
                cluster.label,
                crate::bodyassembly::spaced_text(cluster)
                    .chars()
                    .take(40)
                    .collect::<String>()
            );
        }
    }

    for cluster in clusters_for(result, tokenizations) {
        let tokens = cluster.concat_tokens();
        let content = Document::normalize_tokens_text(&tokens);
        match cluster.label.as_str() {
            FIG_DESC => {
                table.figure.append_caption(&content);
                table.figure.append_caption_layout_tokens(&tokens);
                table.full_description_tokens.extend_from_slice(&tokens);
                table.figure.add_layout_tokens(&tokens);
            }
            FIG_HEAD => {
                if !table.figure.header.is_empty()
                    && previous_label
                        .as_deref()
                        .map(|label| label == FIG_CONTENT || label == TBL_NOTE || label == FIG_DESC)
                        .unwrap_or(false)
                {
                    tables.push(table);
                    table = Table::new();
                }
                table.figure.append_header(&content);
                table.full_description_tokens.extend_from_slice(&tokens);
                table.figure.add_layout_tokens(&tokens);
            }
            FIG_LABEL => {
                table.figure.append_header(&format!(" {} ", content));
                table.figure.append_label(&content);
                table.full_description_tokens.extend_from_slice(&tokens);
                table.figure.add_layout_tokens(&tokens);
            }
            TBL_NOTE => {
                table.append_note(&content);
                table.full_description_tokens.extend_from_slice(&tokens);
                table.add_all_note_layout_tokens(&tokens);
                table.figure.add_layout_tokens(&tokens);
            }
            FIG_OTHER => {
                table.figure.add_discarded_piece_tokens(tokens.clone());
                table.figure.add_layout_tokens(&tokens);
            }
            FIG_CONTENT => {
                table.figure.append_content(&content);
                table.content_tokens.extend_from_slice(&tokens);
                table.figure.add_layout_tokens(&tokens);
            }
            _ => {}
        }
        previous_label = Some(cluster.label.clone());
    }
    if std::env::var_os("GROBID_TRACE_TABLE_LABELS").is_some() {
        eprintln!(
            "TABLE RESULT content_tokens={} content_chars={} tables={}",
            table.content_tokens.len(),
            table.figure.content.len(),
            tables.len() + 1
        );
    }
    tables.push(table);
    tables
}

/// `FigureParser.createTrainingData`
pub fn figure_training_data(
    tokenizations: &[LayoutToken],
    labelled: &str,
) -> String {
    training_xml(tokenizations, labelled, false)
}

/// `TableParser.createTrainingData`
pub fn table_training_data(tokenizations: &[LayoutToken], labelled: &str) -> String {
    training_xml(tokenizations, labelled, true)
}

fn training_xml(tokenizations: &[LayoutToken], labelled: &str, table: bool) -> String {
    let mut out = String::new();
    let mut tok_ptr = 0usize;
    let mut add_space = false;
    let mut add_eol = false;
    let mut last_tag: Option<String> = None;
    let mut open = false;

    let entries: Vec<(String, String)> = labelled
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split(['\t', ' ']).collect();
            (
                fields.first().unwrap_or(&"").to_string(),
                fields.last().unwrap_or(&"").to_string(),
            )
        })
        .collect();

    for (tok, label) in entries {
        while tok_ptr < tokenizations.len() {
            let text = &tokenizations[tok_ptr].text;
            if text == " " {
                add_space = true;
            } else if text == "\n" || text == "\r" {
                add_eol = true;
            } else {
                break;
            }
            tok_ptr += 1;
        }

        if tok_ptr >= tokenizations.len() {
            add_space = true;
        } else if tokenizations[tok_ptr].text != tok {
            add_space = true;
            if !tok.starts_with(&tokenizations[tok_ptr].text) {
                for _ in 0..3 {
                    tok_ptr += 1;
                    if tok_ptr < tokenizations.len() && tok == tokenizations[tok_ptr].text {
                        break;
                    }
                }
            }
        }

        let plain = plain_label(&label);
        if let Some(previous) = &last_tag {
            let trigger = if label.starts_with("I-") { "" } else { plain.as_str() };
            close_tag(&mut out, trigger, previous, add_space, add_eol, table);
        }

        let open_tag = if table {
            "\t\t<figure type=\"table\">\n"
        } else {
            "        <figure>\n"
        };
        for (field, text, indent) in [
            ("<figure_head>", "<head>", 3),
            ("<figDesc>", "<figDesc>", 3),
            ("<label>", "<label>", 3),
            ("<content>", if table { "<table>" } else { "" }, 3),
            ("<note>", "<note>", 3),
            ("<other>", "", 2),
        ] {
            if let Some(fragment) = write_field(&label, last_tag.as_deref(), &tok, field, text, add_space, add_eol, indent, table)
            {
                if !open && field != "<other>" {
                    out.push_str(open_tag);
                    open = true;
                }
                out.push_str(&fragment);
            }
        }

        last_tag = Some(plain);
        add_space = false;
        add_eol = false;
        tok_ptr += 1;
    }

    if open {
        close_tag(&mut out, "", last_tag.as_deref().unwrap_or(""), add_space, add_eol, table);
        out.push_str(if table { "\t\t</figure>\n" } else { "        </figure>\n" });
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn write_field(
    current_tag: &str,
    last_tag: Option<&str>,
    token: &str,
    field: &str,
    out_field: &str,
    add_space: bool,
    add_eol: bool,
    indent: usize,
    table: bool,
) -> Option<String> {
    if !current_tag.ends_with(field) {
        return None;
    }
    let mut result = String::new();
    if !table && (field == "<other>" || field == "<content>") {
        if current_tag.starts_with("I-") || last_tag.is_none() {
            result.push('\n');
            for _ in 0..indent {
                result.push_str("    ");
            }
        }
        if add_eol {
            result.push_str("<lb/>");
        }
        if add_space {
            result.push(' ');
        }
        result.push_str(&html_encode(token));
        return Some(result);
    }
    if let Some(last) = last_tag {
        if current_tag.ends_with(last) {
            if add_eol {
                result.push_str("<lb/>");
            }
            if add_space {
                result.push(' ');
            }
            if current_tag.starts_with("I-") {
                result.push_str(out_field);
            }
            result.push_str(&html_encode(token));
            return Some(result);
        }
    }
    if add_eol {
        result.push_str("<lb/>");
    }
    if add_space {
        result.push(' ');
    }
    result.push('\n');
    if !out_field.is_empty() {
        for _ in 0..indent {
            result.push_str("    ");
        }
    }
    result.push_str(out_field);
    result.push_str(&html_encode(token));
    Some(result)
}

fn close_tag(
    out: &mut String,
    current: &str,
    last: &str,
    add_space: bool,
    add_eol: bool,
    table: bool,
) {
    if current == last {
        return;
    }
    let closing = match (table, last) {
        (_, "<other>") => "\n",
        (_, "<figure_head>") => "</head>\n",
        (_, "<figDesc>") => "</figDesc>\n",
        (_, "<label>") => "</label>\n",
        (true, "<content>") => "</table>\n",
        (false, "<content>") => "\n",
        (true, "<note>") => "</note>\n",
        _ => return,
    };
    if add_eol {
        out.push_str("<lb/>");
    }
    if add_space {
        out.push(' ');
    }
    out.push_str(closing);
}
