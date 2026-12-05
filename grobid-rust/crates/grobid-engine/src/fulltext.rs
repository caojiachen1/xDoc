//! `org.grobid.core.engines.FullTextParser.getBodyTextFeatured` — the body
//! feature stream, which is the input of the `fulltext` model.
//!
//! Two Java inputs are constant for the lane this crate can reach:
//!
//! * `Document.getConnectedGraphics` returns nothing, because pdfalto runs with
//!   `-noImage`, so no `GraphicObject` reaches the document.
//! * `doc.getBibDataSets()` is null, so `bibRefCalloutType` stays `"UNKNOWN"` and
//!   `referenceMarkerMatcher` stays null; the callout columns are UNKNOWN/0.
//!
//! Everything else — indentation tracking, the block/line look-ahead, the
//! retroactive `BLOCKEND` fix-up — is reproduced literally.

use grobid_core::layout::{Document, DocumentPiece, DocumentPointer, LayoutToken};
use grobid_core::unicode::filter_line;

use crate::features::FeatureFactory;
use crate::vectors::FeaturesVectorFulltext;

const NBBINS_POSITION: i32 = 12;

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn page_height(doc: &Document, block_page: i32) -> f64 {
    doc.pages
        .iter()
        .find(|p| p.number == block_page)
        .map(|p| p.height)
        .unwrap_or(0.0)
}

/// `DocumentPointer.getTokenBlockPos()`
fn token_block_pos(doc: &Document, block_index: usize, token_doc_pos: usize) -> i64 {
    let start = doc.blocks[block_index].start_token;
    token_doc_pos as i64 - start as i64
}

/// `FullTextParser.getFulltextLength`
fn fulltext_length(doc: &Document, pieces: &[DocumentPiece]) -> i64 {
    let mut total = 0i64;
    for piece in pieces {
        let start = piece.left.token_doc_pos;
        let end = piece.right.token_doc_pos;
        let mut i = start;
        while i <= end && i < doc.tokenizations.len() {
            total += utf16_len(&doc.tokenizations[i].text) as i64;
            i += 1;
        }
    }
    total
}

/// `FullTextParser.getBodyTextFeatured(doc, documentParts)`
/// The `LayoutTokenization` half of `getBodyTextFeatured`: every token visited
/// in the piece ranges, in document order.
pub fn get_body_tokenizations(doc: &Document, pieces: &[DocumentPiece]) -> Vec<LayoutToken> {
    let mut layout_tokens = Vec::new();
    for piece in pieces {
        let dp1 = piece.left;
        let dp2 = piece.right;
        for block_index in dp1.block_ptr..=dp2.block_ptr {
            let block = &doc.blocks[block_index];
            let tokens = &block.tokens;
            if tokens.is_empty() {
                continue;
            }
            let mut n: i64 = if block_index == dp1.block_ptr {
                token_block_pos(doc, block_index, dp1.token_doc_pos)
            } else {
                0
            };
            let mut last_pos: i64 = tokens.len() as i64;
            if block_index == dp2.block_ptr {
                last_pos = token_block_pos(doc, block_index, dp2.token_doc_pos) + 1;
                if last_pos > tokens.len() as i64 {
                    last_pos = tokens.len() as i64;
                }
                if last_pos < 0 {
                    last_pos = 0;
                }
            }
            while n >= 0 && n < last_pos {
                if block_index == dp2.block_ptr
                    && n > token_block_pos(doc, block_index, dp2.token_doc_pos)
                {
                    break;
                }
                layout_tokens.push(tokens[n as usize].clone());
                n += 1;
            }
        }
    }
    layout_tokens
}

/// `FullTextParser.getDocIndexToken` — global document token index.
fn doc_index_token(doc: &Document, token: &LayoutToken) -> i32 {
    let block_index = token.block_ptr;
    if block_index < 0 || block_index as usize >= doc.blocks.len() {
        return -1;
    }
    let block = &doc.blocks[block_index as usize];
    for (i, local) in block.tokens.iter().enumerate() {
        if local.offset >= token.offset {
            return block.start_token + i as i32;
        }
    }
    block.start_token + block.tokens.len() as i32
}

/// `FullTextParser.processShort` — run the fulltext model over an arbitrary
/// token list, then neutralize figure/table labels.
pub fn process_short(
    doc: &Document,
    tokens: &[LayoutToken],
    factory: &FeatureFactory,
    model: &grobid_crf::CrfModel,
) -> Option<(String, Vec<LayoutToken>)> {
    process_short_with_callout(
        doc,
        tokens,
        factory,
        model,
        "UNKNOWN",
        &std::collections::HashSet::new(),
    )
}

pub fn process_short_with_callout(
    doc: &Document,
    tokens: &[LayoutToken],
    factory: &FeatureFactory,
    model: &grobid_crf::CrfModel,
    bib_ref_callout_type: &str,
    known_labels: &std::collections::HashSet<String>,
) -> Option<(String, Vec<LayoutToken>)> {
    if tokens.is_empty() {
        return None;
    }

    let mut chunks: Vec<Vec<LayoutToken>> = Vec::new();
    let mut current: Vec<LayoutToken> = Vec::new();
    let mut current_pos = 0i32;
    for token in tokens {
        if !current.is_empty() {
            let token_pos = token.offset;
            if current_pos != token_pos {
                chunks.push(std::mem::take(&mut current));
            }
        }
        current.push(token.clone());
        current_pos = token.offset + token.text.chars().count() as i32;
    }
    chunks.push(current);

    let mut pieces: Vec<DocumentPiece> = Vec::new();
    for chunk in &chunks {
        let start = doc_index_token(doc, chunk.first().unwrap());
        let end = doc_index_token(doc, chunk.last().unwrap());
        if start < 0 || end < 0 {
            continue;
        }
        pieces.push(DocumentPiece::new(
            DocumentPointer::new(
                chunk.first().unwrap().block_ptr as usize,
                start as usize,
            ),
            DocumentPointer::new(
                chunk.last().unwrap().block_ptr as usize,
                end as usize,
            ),
        ));
    }
    pieces.sort_by_key(|piece| (piece.left.block_ptr, piece.left.token_doc_pos));
    pieces.dedup_by_key(|piece| (piece.left.block_ptr, piece.left.token_doc_pos, piece.right.block_ptr, piece.right.token_doc_pos));

    let features = get_body_text_featured_with_callout_info(
        doc,
        &pieces,
        factory,
        bib_ref_callout_type,
        known_labels,
    )?;
    if std::env::var_os("GROBID_DUMP_NOTE_FEATURES").is_some()
        && features.contains("These")
        && features.contains("theorems")
    {
        let _ = std::fs::write("oracle/work/rnote0.features", &features);
    }
    if features.trim().is_empty() {
        return None;
    }
    let labelled = model.label(&features);
    let neutral = crate::labelutils::post_process_full_text_labeled_text(&labelled);
    Some((neutral, get_body_tokenizations(doc, &pieces)))
}

/// Layout tokens corresponding one-to-one with the labelled body stream.
///
/// `get_body_text_featured` skips spaces, newlines and filtered lines; replay
/// the same skips over the body pieces so the label lines and tokens align.
pub fn body_tokens_for_labels(
    doc: &Document,
    pieces: &[DocumentPiece],
    labelled: &str,
) -> Vec<LayoutToken> {
    let wanted = labelled.lines().filter(|line| !line.trim().is_empty()).count();
    let mut tokens = Vec::with_capacity(wanted);
    for piece in pieces {
        let dp1 = &piece.left;
        let dp2 = &piece.right;
        for block_index in dp1.block_ptr..=dp2.block_ptr {
            let Some(block) = doc.blocks.get(block_index) else { continue };
            let block_tokens = &block.tokens;
            let mut start = if block_index == dp1.block_ptr {
                token_block_pos(doc, block_index, dp1.token_doc_pos)
            } else {
                0
            };
            let mut end = if block_index == dp2.block_ptr {
                token_block_pos(doc, block_index, dp2.token_doc_pos) + 1
            } else {
                block_tokens.len() as i64
            };
            start = start.max(0);
            end = end.min(block_tokens.len() as i64);
            for index in start..end {
                let token = &block_tokens[index as usize];
                let text = token.text.replace(' ', "");
                if text.is_empty() || text == "\n" || filter_line(&text) {
                    continue;
                }
                tokens.push(token.clone());
                if tokens.len() == wanted {
                    return tokens;
                }
            }
        }
    }
    tokens
}

/// Infers the `bibRefCalloutType` used by the fulltext feature vector.
///
/// Java builds a reference matcher from the bibliographic reference section and
/// checks whether most entries start with a number or with an author name.
pub fn infer_bib_ref_callout_type(doc: &Document, pieces: &[DocumentPiece]) -> String {
    infer_bib_ref_callout_info(doc, pieces).0
}

pub fn infer_bib_ref_callout_info(
    doc: &Document,
    pieces: &[DocumentPiece],
) -> (String, usize) {
    use std::collections::BTreeSet;

    let mut seen_blocks = BTreeSet::new();
    let mut numeric = 0usize;
    let mut author = 0usize;
    for piece in pieces {
        let first = piece.left.block_ptr;
        let last = piece.right.block_ptr;
        for block_ptr in first..=last {
            if !seen_blocks.insert(block_ptr) {
                continue;
            }
            let Some(block) = doc.blocks.get(block_ptr) else {
                continue;
            };
            let Some(token) = block
                .tokens
                .iter()
                .find(|token| !token.text.trim().is_empty() && token.text != "\n")
            else {
                continue;
            };
            let text = token.text.trim();
            if std::env::var_os("GROBID_DUMP_REFS").is_some() {
                let head: String = block
                    .tokens
                    .iter()
                    .take(6)
                    .map(|t| t.text.as_str())
                    .collect();
                eprintln!("REFBLOCK {block_ptr} {:?}", head);
            }
            let first_char = text.chars().next();
            if text.starts_with('[') || first_char.is_some_and(|c| c.is_ascii_digit()) {
                numeric += 1;
            } else if first_char.is_some_and(|c| c.is_ascii_alphabetic()) {
                author += 1;
            }
        }
    }
    let total = numeric + author;
    let callout_type = if total == 0 {
        "UNKNOWN"
    } else if numeric * 2 > total {
        "NUMBER"
    } else if author * 2 > total {
        "AUTHOR"
    } else {
        "UNKNOWN"
    };
    (callout_type.to_string(), numeric)
}

pub fn get_body_text_featured(
    doc: &Document,
    pieces: &[DocumentPiece],
    factory: &FeatureFactory,
) -> Option<String> {
    get_body_text_featured_with_callout(doc, pieces, factory, "UNKNOWN")
}

pub fn get_body_text_featured_with_callout(
    doc: &Document,
    pieces: &[DocumentPiece],
    factory: &FeatureFactory,
    bib_ref_callout_type: &str,
) -> Option<String> {
    let empty = std::collections::HashSet::new();
    get_body_text_featured_with_callout_info(doc, pieces, factory, bib_ref_callout_type, &empty)
}

pub fn get_body_text_featured_with_callout_info(
    doc: &Document,
    pieces: &[DocumentPiece],
    factory: &FeatureFactory,
    bib_ref_callout_type: &str,
    known_labels: &std::collections::HashSet<String>,
) -> Option<String> {
    if pieces.is_empty() || doc.blocks.is_empty() {
        return None;
    }
    let mut out = String::new();

    let mut current_font: Option<String> = None;
    let mut current_font_size: i32 = -1;

    let mut previous: Option<FeaturesVectorFulltext> = None;

    let mut end_page = true;
    let mut new_page = true;
    let mut mm = 0i64; // page position
    let mut nn = 0i64; // document position
    let mut line_start_x = f64::NAN;
    let mut indented = false;
    let mut page_length = 0i64;
    let mut lowest_pos = 0.0f64;
    let mut spacing_previous_block = 0.0f64;
    let mut current_page = 0i32;

    let fulltext_len = fulltext_length(doc, pieces);

    for piece in pieces {
        let dp1 = piece.left;
        let dp2 = piece.right;

        for block_index in dp1.block_ptr..=dp2.block_ptr {
            let mut graphic_vector = false;
            let mut graphic_bitmap = false;
            let block = &doc.blocks[block_index];
            let page_height = page_height(doc, block.page);
            let local_page = block.page;
            if local_page != current_page {
                new_page = true;
                current_page = local_page;
                mm = 0;
                lowest_pos = 0.0;
                spacing_previous_block = 0.0;
            }

            let mut newline;
            let mut previous_newline = false;
            let mut endblock = false;

            if lowest_pos > block.y() {
                spacing_previous_block = doc.max_block_spacing / 5.0;
            } else {
                spacing_previous_block = block.y() - lowest_pos;
            }

            let local_text = block.text();
            if filter_line(&local_text) {
                continue;
            }

            let mut density = 0.0f64;
            if block.height() != 0.0
                && block.width() != 0.0
                && !local_text.contains("@PAGE")
                && !local_text.contains("@IMAGE")
            {
                density = utf16_len(&local_text) as f64 / (block.height() * block.width());
            }

            let tokens = &block.tokens;
            if tokens.is_empty() {
                continue;
            }

            let mut n: i64 = if block_index == dp1.block_ptr {
                token_block_pos(doc, block_index, dp1.token_doc_pos)
            } else {
                0
            };
            let mut last_pos: i64 = tokens.len() as i64;
            if block_index == dp2.block_ptr {
                last_pos = token_block_pos(doc, block_index, dp2.token_doc_pos) + 1;
                if last_pos > tokens.len() as i64 {
                    last_pos = tokens.len() as i64;
                }
                if last_pos < 0 {
                    last_pos = 0;
                }
            }

            let mut is_first_block_token = true;
            while n >= 0 && n < last_pos {
                if block_index == dp2.block_ptr
                    && n > token_block_pos(doc, block_index, dp2.token_doc_pos)
                {
                    break;
                }

                let token: &LayoutToken = &tokens[n as usize];
                let mut features = FeaturesVectorFulltext::default();

                let coordinate_line_y = token.y;

                let mut text = token.text.clone();
                if text.is_empty() {
                    n += 1;
                    continue;
                }
                text = text.replace(' ', "");
                if text.is_empty() {
                    n += 1;
                    mm += 1;
                    nn += 1;
                    continue;
                }

                if text == "\n" {
                    newline = true;
                    previous_newline = true;
                    n += 1;
                    mm += 1;
                    nn += 1;
                    continue;
                } else {
                    newline = false;
                }

                text = text.replace([' ', '\n'], "");
                if filter_line(&text) {
                    n += 1;
                    continue;
                }

                if previous_newline {
                    newline = true;
                    previous_newline = false;
                    if previous.is_some() {
                        let previous_line_start_x = line_start_x;
                        line_start_x = token.x;
                        let character_width = token.width / utf16_len(&text) as f64;
                        if !previous_line_start_x.is_nan() {
                            if previous_line_start_x - line_start_x > character_width {
                                indented = false;
                            } else if line_start_x - previous_line_start_x > character_width {
                                indented = true;
                            }
                        }
                    }
                }

                features.string = Some(text.clone());

                if graphic_bitmap {
                    features.bitmap_around = true;
                }
                if graphic_vector {
                    features.vector_around = true;
                }

                if newline {
                    features.line_status = Some("LINESTART".to_string());
                    line_start_x = token.x;
                    if let Some(prev) = previous.as_mut() {
                        if prev.line_status.as_deref() != Some("LINESTART") {
                            prev.line_status = Some("LINEEND".to_string());
                        }
                    }
                }

                if factory.is_punct(&text) {
                    features.punct_type = Some("PUNCT".to_string());
                }
                if text == "(" || text == "[" {
                    features.punct_type = Some("OPENBRACKET".to_string());
                } else if text == ")" || text == "]" {
                    features.punct_type = Some("ENDBRACKET".to_string());
                } else if text == "." {
                    features.punct_type = Some("DOT".to_string());
                } else if text == "," {
                    features.punct_type = Some("COMMA".to_string());
                } else if text == "-" {
                    features.punct_type = Some("HYPHEN".to_string());
                } else if text == "\"" || text == "'" || text == "`" {
                    features.punct_type = Some("QUOTE".to_string());
                }

                features.alignment_status = Some(
                    if indented { "LINEINDENT" } else { "ALIGNEDLEFT" }.to_string(),
                );

                if is_first_block_token {
                    features.line_status = Some("LINESTART".to_string());
                    if let Some(prev) = previous.as_mut() {
                        if prev.line_status.as_deref() != Some("LINESTART") {
                            prev.line_status = Some("LINEEND".to_string());
                        }
                    }
                    line_start_x = token.x;
                    features.block_status = Some("BLOCKSTART".to_string());
                } else if n == tokens.len() as i64 - 1 {
                    features.line_status = Some("LINEEND".to_string());
                    previous_newline = true;
                    features.block_status = Some("BLOCKEND".to_string());
                    endblock = true;
                } else {
                    let mut endline = false;
                    let mut ii = 1i64;
                    let mut endloop = false;
                    while n + ii < tokens.len() as i64 && !endloop {
                        let tok = &tokens[(n + ii) as usize];
                        let toto = &tok.text;
                        if toto == "\n" {
                            endline = true;
                            endloop = true;
                        } else if !toto.is_empty()
                            && !toto.starts_with("@IMAGE")
                            && !toto.starts_with("@PAGE")
                            && !text.contains(".pbm")
                            && !text.contains(".svg")
                            && !text.contains(".png")
                            && !text.contains(".jpg")
                        {
                            endloop = true;
                        }

                        if n + ii == tokens.len() as i64 - 1 {
                            endblock = true;
                            endline = true;
                        }
                        ii += 1;
                    }

                    if !endline && !newline {
                        features.line_status = Some("LINEIN".to_string());
                    } else if !newline {
                        features.line_status = Some("LINEEND".to_string());
                        previous_newline = true;
                    }

                    if !endblock && features.block_status.is_none() {
                        features.block_status = Some("BLOCKIN".to_string());
                    } else if features.block_status.is_none() {
                        features.block_status = Some("BLOCKEND".to_string());
                    }
                }

                if utf16_len(&text) == 1 {
                    features.single_char = true;
                }

                if text.chars().next().map(|c| c.is_uppercase()).unwrap_or(false) {
                    features.capitalisation = Some("INITCAP".to_string());
                }
                if factory.test_all_capital(&text) {
                    features.capitalisation = Some("ALLCAP".to_string());
                }
                if factory.test_digit(&text) {
                    features.digit = "CONTAINSDIGITS".to_string();
                }
                if factory.is_all_digits(&text) {
                    features.digit = "ALLDIGIT".to_string();
                }

                let token_font = token.font.clone();
                match &current_font {
                    None => {
                        current_font = token_font;
                        features.font_status = Some("NEWFONT".to_string());
                    }
                    Some(font) if Some(font) != token_font.as_ref() => {
                        current_font = token_font;
                        features.font_status = Some("NEWFONT".to_string());
                    }
                    Some(_) => features.font_status = Some("SAMEFONT".to_string()),
                }

                let new_font_size = token.font_size as i32;
                if current_font_size == -1 {
                    current_font_size = new_font_size;
                    features.font_size = Some("HIGHERFONT".to_string());
                } else if current_font_size == new_font_size {
                    features.font_size = Some("SAMEFONTSIZE".to_string());
                } else if current_font_size < new_font_size {
                    features.font_size = Some("HIGHERFONT".to_string());
                    current_font_size = new_font_size;
                } else if current_font_size > new_font_size {
                    features.font_size = Some("LOWERFONT".to_string());
                    current_font_size = new_font_size;
                }

                if token.is_bold() {
                    features.bold = true;
                }
                if token.is_italic() {
                    features.italic = true;
                }

                if features.capitalisation.is_none() {
                    features.capitalisation = Some("NOCAPS".to_string());
                }
                if features.digit.is_empty() {
                    features.digit = "NODIGIT".to_string();
                }
                if features.punct_type.is_none() {
                    features.punct_type = Some("NOPUNCT".to_string());
                }

                features.relative_document_position =
                    factory.linear_scaling(nn as f64, fulltext_len as f64, NBBINS_POSITION);
                features.relative_page_position = {
                    let mut page_pos =
                        factory.linear_scaling(coordinate_line_y, page_height, NBBINS_POSITION);
                    if page_pos > NBBINS_POSITION {
                        page_pos = NBBINS_POSITION;
                    }
                    page_pos
                };

                features.callout_type = Some(bib_ref_callout_type.to_string());
                if known_labels.contains(token.text.trim()) {
                    features.callout_known = true;
                }
                if token.superscript {
                    features.superscript = true;
                }

                if let Some(mut prev) = previous.take() {
                    if features.block_status.as_deref() == Some("BLOCKSTART")
                        && prev.block_status.as_deref() == Some("BLOCKIN")
                    {
                        prev.block_status = Some("BLOCKEND".to_string());
                        prev.line_status = Some("LINEEND".to_string());
                    }
                    if let Some(vector) = prev.print_vector() {
                        out.push_str(&vector);
                    }
                }

                let _ = &mut endblock;
                let _ = end_page;
                let _ = new_page;
                let _ = page_length;
                let _ = density;
                let _ = spacing_previous_block;

                n += 1;
                mm += utf16_len(&text) as i64;
                nn += utf16_len(&text) as i64;
                previous = Some(features);
                is_first_block_token = false;
            }

            lowest_pos = block.y() + block.height();
        }
    }

    if let Some(prev) = previous {
        if let Some(vector) = prev.print_vector() {
            out.push_str(&vector);
        }
    }

    Some(out)
}
