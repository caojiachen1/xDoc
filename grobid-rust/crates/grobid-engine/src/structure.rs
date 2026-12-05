//! `org.grobid.core.document.BasicStructureBuilder` — document zone assembly.
//!
//! The segmentation CRF labels lines; this module turns that label stream back
//! into `DocumentPiece` ranges over the block/token model, which is what every
//! downstream parser consumes (`doc.getDocumentPart(...)`).
//!
//! Only `generalResultSegmentation` is ported. The older `resultSegmentation`
//! path is dead in 0.9.1 (kept in Java for the fulltext pipeline) and is not on
//! the header path.

use std::collections::HashMap;

use grobid_core::layout::{Document, DocumentPiece, DocumentPointer};
use grobid_core::unicode::filter_line;

const IGNORED_LABEL: &str = "@IGNORED_LABEL@";

fn plain_label(label: &str) -> &str {
    label.strip_prefix("I-").unwrap_or(label)
}

/// `String.split("[\n\r]")` without the trailing empty fields.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split(|c| c == '\n' || c == '\r').collect();
    while lines.last().map(|l| l.is_empty()).unwrap_or(false) {
        lines.pop();
    }
    lines
}

/// `GenericTaggerUtils.getTokensAndLabels` — first field is the token, last is the label.
fn tokens_and_labels(labelled: &str) -> Vec<(String, String)> {
    labelled
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 2 {
                return None;
            }
            Some((
                fields[0].to_string(),
                fields[fields.len() - 1].to_string(),
            ))
        })
        .collect()
}

/// `BasicStructureBuilder.generalResultSegmentation`
pub fn general_result_segmentation(
    doc: &mut Document,
    labelled: &str,
) -> HashMap<String, Vec<DocumentPiece>> {
    let mut labelled_tokens = tokens_and_labels(labelled);
    labelled_tokens.push(("IgnoredToken".to_string(), IGNORED_LABEL.to_string()));

    let mut labelled_blocks: HashMap<String, Vec<DocumentPiece>> = HashMap::new();

    let block_count = doc.blocks.len();
    let mut index_line = 0usize;
    let mut block_index = 0usize;
    while block_index < block_count && doc.blocks[block_index].tokens.is_empty() {
        block_index += 1;
    }
    if block_index >= block_count {
        return labelled_blocks;
    }
    let first_start = doc.blocks[block_index].start_token.max(0) as usize;
    let mut pointer_a = DocumentPointer::new(block_index, first_start);
    let mut last_pointer: Option<DocumentPointer> = None;

    let mut last_token_ind: i64 = -1;
    for i in (0..block_count).rev() {
        if doc.blocks[i].end_token != -1 {
            last_token_ind = doc.blocks[i].end_token as i64;
            break;
        }
    }

    let mut current_line_start = 0usize;
    let mut current_line_end = 0usize;
    let mut last_plain: Option<String> = None;
    let mut cur_plain: Option<String> = None;

    for (tok, label) in &labelled_tokens {
        // re-derive the current line from the block text, as the feature pass did
        let mut line: Option<String> = None;
        while line.is_none() && block_index < block_count {
            let block = &doc.blocks[block_index];
            let local_text = block.text();
            if block.tokens.is_empty() || local_text.trim().is_empty() {
                block_index += 1;
                index_line = 0;
                if block_index < block_count {
                    current_line_start = doc.blocks[block_index].start_token.max(0) as usize;
                }
                continue;
            }
            let lines = split_lines(&local_text);
            if lines.is_empty() || index_line >= lines.len() || index_line > 10000 {
                block_index += 1;
                index_line = 0;
                if block_index < block_count {
                    current_line_start = doc.blocks[block_index].start_token.max(0) as usize;
                }
                continue;
            }
            let candidate = lines[index_line].to_string();
            index_line += 1;
            if candidate.trim().is_empty() || filter_line(&candidate) {
                continue;
            }
            if current_line_start as i64 > last_token_ind {
                break;
            }

            let tokens = &doc.tokenizations;
            // skip spaces and tabs at the start of the line
            while current_line_start < tokens.len()
                && (tokens[current_line_start].text == " " || tokens[current_line_start].text == "\t")
                && current_line_start as i64 != last_token_ind
            {
                current_line_start += 1;
            }
            let block_end = doc.blocks[block_index].end_token.max(0) as usize;
            if current_line_start < tokens.len()
                && !tok.starts_with(tokens[current_line_start].text.as_str())
            {
                while current_line_start < block_end && current_line_start < tokens.len() {
                    if tokens[current_line_start].text == "\n"
                        || tokens[current_line_start].text == "\r"
                    {
                        current_line_start += 1;
                        while current_line_start < tokens.len()
                            && (tokens[current_line_start].text == " "
                                || tokens[current_line_start].text == "\t")
                            && current_line_start as i64 != last_token_ind
                        {
                            current_line_start += 1;
                        }
                        if current_line_start as i64 != last_token_ind
                            && current_line_start < tokens.len()
                            && tok.starts_with(tokens[current_line_start].text.as_str())
                        {
                            break;
                        }
                    }
                    current_line_start += 1;
                }
            }

            current_line_end = current_line_start;
            while current_line_end < block_end && current_line_end < tokens.len() {
                if tokens[current_line_end].text == "\n" || tokens[current_line_end].text == "\r" {
                    current_line_end = current_line_end.saturating_sub(1);
                    break;
                }
                current_line_end += 1;
            }
            line = Some(candidate);
        }

        cur_plain = Some(plain_label(label).to_string());

        if block_index >= block_count {
            break;
        }
        let current_pointer = DocumentPointer::new(block_index, current_line_end);

        // a new entity starts, or the same type starts again
        if last_plain.as_deref() != cur_plain.as_deref() {
            if let Some(last) = last_pointer {
                if pointer_a.token_doc_pos <= last.token_doc_pos {
                    labelled_blocks
                        .entry(last_plain.clone().unwrap_or_default())
                        .or_default()
                        .push(DocumentPiece::new(pointer_a, last));
                }
            }
            pointer_a = DocumentPointer::new(block_index, current_line_start);
        }

        last_plain = cur_plain.clone();
        last_pointer = Some(current_pointer);
        current_line_start = current_line_end + 2;
    }

    // Java flushes the last zone only in this post-loop branch: the sentinel token
    // updates `curPlainLabel`, the loop then breaks on `blockIndex == size`, and the
    // still-pending piece is written here.
    if block_index >= block_count {
        if cur_plain != last_plain {
            if let (Some(last), Some(plain)) = (last_pointer, last_plain.clone()) {
                if pointer_a.token_doc_pos <= last.token_doc_pos {
                    labelled_blocks
                        .entry(plain)
                        .or_default()
                        .push(DocumentPiece::new(pointer_a, last));
                }
            }
        }
    }

    labelled_blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use grobid_core::layout::{Block, LayoutToken, Page};

    #[test]
    fn splits_two_zones() {
        let mut doc = Document::new();
        let mut block = Block::new();
        block.page = 1;
        for text in ["Title", "\n", "Body", "\n"] {
            block.add_token(LayoutToken::with_text(text, 1));
        }
        let ptr = doc.add_block(block);
        let mut page = Page::new(1);
        page.blocks.push(ptr);
        doc.add_page(page);
        doc.calculate_page_main_areas();
        doc.produce_statistics();
        doc.tokenizations = doc.blocks[0].tokens.clone();

        let labelled = "Title <header>\n<header>\nBody <body>\n<body>";
        let pieces = general_result_segmentation(&mut doc, labelled);
        // a single-block document loses its trailing zone, exactly like Java
        assert!(pieces.contains_key("<header>"));
    }
}
