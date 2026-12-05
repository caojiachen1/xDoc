//! `ReferenceSegmenterParser.getReferencesSectionFeatured` — the feature stream
//! that splits the bibliography zone into individual references.
//!
//! Like the body lane, this runs without graphics and without bibliographic
//! data: the references zone is a plain token range and every column comes from
//! the token stream itself.

use grobid_core::layout::{Document, DocumentPiece};
use grobid_core::unicode::{filter_line, punctuation_profile};

use crate::features::FeatureFactory;
use crate::vectors::FeaturesVectorReferenceSegmenter;

const LINE_SCALE: i32 = 10;

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `ReferenceSegmenterParser.getReferencesSectionFeatured(doc, referencesParts)`
pub fn get_references_section_featured(
    doc: &Document,
    pieces: &[DocumentPiece],
    factory: &FeatureFactory,
) -> Option<String> {
    if pieces.is_empty() || doc.blocks.is_empty() {
        return None;
    }

    let tokenizations = &doc.tokenizations;
    let blocks = &doc.blocks;

    let mut max_line_length: i64 = 1;
    let mut current_line_length: i64 = 0;
    for piece in pieces {
        let dp1 = piece.left;
        let dp2 = piece.right;
        let mut i = dp1.token_doc_pos;
        while i <= dp2.token_doc_pos && i < tokenizations.len() {
            let text = &tokenizations[i].text;
            current_line_length += utf16_len(text) as i64;
            if text == "\n" || text == "\r" {
                if current_line_length > max_line_length {
                    max_line_length = current_line_length;
                }
                current_line_length = 0;
            }
            i += 1;
        }
    }

    let mut out = String::new();
    let mut previous: Option<FeaturesVectorReferenceSegmenter> = None;

    for piece in pieces {
        let dp1 = piece.left;
        let dp2 = piece.right;

        let mut nn: i64 = 0;
        let mut token_index = 0usize;
        let mut block_index = dp1.block_ptr;
        let mut block_valid = false;
        let mut previous_newline = true;
        let mut current_line_length: i64 = 0;
        let mut current_line_profile: Option<String> = None;
        let mut line_start_x = f64::NAN;
        let mut indented = false;

        let mut n = dp1.token_doc_pos;
        while n <= dp2.token_doc_pos && n < tokenizations.len() {
            let text = tokenizations[n].text.clone();
            let mut startblock = false;
            let mut endblock = false;

            if block_valid && n as i64 > blocks[block_index].end_token as i64 {
                block_index += 1;
                token_index = 0;
                current_line_length = 0;
                current_line_profile = None;
            }

            if block_index < blocks.len() {
                block_valid = true;
                let start = blocks[block_index].start_token;
                let end = blocks[block_index].end_token;
                if n as i64 == start as i64 {
                    startblock = true;
                } else if n as i64 == end as i64 {
                    endblock = true;
                }
            } else {
                block_valid = false;
            }

            let tokens: Option<&Vec<grobid_core::layout::LayoutToken>> = if block_valid {
                Some(&blocks[block_index].tokens)
            } else {
                None
            };

            if text == "\n" || text == "\r" {
                previous_newline = true;
                nn = 0;
                current_line_length = 0;
                current_line_profile = None;
                n += 1;
                continue;
            } else {
                nn += utf16_len(&text) as i64;
            }

            if text == " " || text == "\t" {
                nn += 1;
                n += 1;
                continue;
            }
            if text.trim().is_empty() {
                n += 1;
                continue;
            }

            let mut token: Option<&grobid_core::layout::LayoutToken> = None;
            if let Some(tokens) = tokens {
                let mut i = token_index;
                while i < tokens.len() {
                    if tokens[i].text == text {
                        token_index = i;
                        token = Some(&tokens[i]);
                        break;
                    }
                    i += 1;
                }
            }

            let mut newline = false;
            if previous_newline {
                newline = true;
                previous_newline = false;
                if let (Some(token), Some(_)) = (token, previous.as_ref()) {
                    let previous_line_start_x = line_start_x;
                    line_start_x = token.x;
                    let character_width = token.width / utf16_len(&token.text) as f64;
                    if !previous_line_start_x.is_nan() {
                        if line_start_x - previous_line_start_x > character_width {
                            indented = true;
                        } else if previous_line_start_x - line_start_x > character_width {
                            indented = false;
                        }
                    }
                }
            }

            if filter_line(&text) {
                n += 1;
                continue;
            }

            let mut features = FeaturesVectorReferenceSegmenter::default();
            features.string = Some(text.clone());

            if newline {
                features.line_status = Some("LINESTART".to_string());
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

            // Java reads `previousNewline` here, but the block above has just
            // cleared it, so in practice only the very first token of the piece
            // resets the line position.
            if n == 0 {
                features.line_status = Some("LINESTART".to_string());
                features.block_status = Some("BLOCKSTART".to_string());
                nn = 0;
            }

            features.alignment_status =
                Some(if indented { "LINEINDENT" } else { "ALIGNEDLEFT" }.to_string());

            {
                let mut endline = true;
                let mut ii = 1usize;
                let mut endloop = false;
                let mut accumulated = text.clone();
                while n + ii < tokenizations.len() && !endloop {
                    let tok = &tokenizations[n + ii].text;
                    if current_line_profile.is_none() {
                        accumulated.push_str(tok);
                    }
                    if tok == "\n" || tok == "\r" {
                        endloop = true;
                        if current_line_length == 0 {
                            current_line_length = utf16_len(&accumulated) as i64;
                        }
                        if current_line_profile.is_none() {
                            current_line_profile = Some(punctuation_profile(&accumulated));
                        }
                    } else if tok != " " && tok != "\t" {
                        endline = false;
                    } else if filter_line(tok) {
                        endloop = true;
                        if current_line_length == 0 {
                            current_line_length = utf16_len(&accumulated) as i64;
                        }
                        if current_line_profile.is_none() {
                            current_line_profile = Some(punctuation_profile(&accumulated));
                        }
                    }

                    if n + ii >= tokenizations.len() - 1 {
                        endblock = true;
                        endline = true;
                    }

                    if endline && block_valid && n + ii == blocks[block_index].end_token as usize {
                        endblock = true;
                    }
                    ii += 1;
                }

                if !endline && !newline {
                    features.line_status = Some("LINEIN".to_string());
                } else if !newline {
                    features.line_status = Some("LINEEND".to_string());
                    previous_newline = true;
                }

                if startblock {
                    features.block_status = Some("BLOCKSTART".to_string());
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
            if factory.test_common(&text) {
                features.common_name = true;
            }
            if factory.test_names(&text) {
                features.proper_name = true;
            }
            if factory.test_month(&text) {
                features.month = true;
            }
            if factory.is_all_digits(&text) {
                features.digit = "ALLDIGIT".to_string();
            }
            if factory.is_year(&text) {
                features.year = true;
            }
            if factory.is_email(&text) {
                features.email = true;
            }
            if factory.is_http(&text) {
                features.http = true;
            }

            if let Some(token) = token {
                if token.is_bold() {
                    features.bold = true;
                }
                if token.is_italic() {
                    features.italic = true;
                }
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

            features.line_length =
                factory.linear_scaling(current_line_length as f64, max_line_length as f64, LINE_SCALE);
            features.relative_position =
                factory.linear_scaling(nn as f64, current_line_length as f64, LINE_SCALE);
            features.punctuation_profile = current_line_profile.clone();

            if let Some(prev) = previous.take() {
                if let Some(vector) = prev.print_vector() {
                    out.push_str(&vector);
                }
            }
            previous = Some(features);
            n += 1;
        }
    }

    if let Some(prev) = previous {
        if let Some(vector) = prev.print_vector() {
            out.push_str(&vector);
        }
    }

    Some(out)
}

/// `BoundingBoxCalculator.calculate` — merges boxes of tokens that sit next to
/// each other on the same line.
fn calculate_boxes(tokens: &[grobid_core::layout::LayoutToken]) -> Vec<grobid_core::layout::BoundingBox> {
    const EPS_X: f64 = 15.0;
    const EPS_Y: f64 = 4.0;
    let mut boxes: Vec<grobid_core::layout::BoundingBox> = Vec::new();
    let usable: Vec<&grobid_core::layout::LayoutToken> = tokens
        .iter()
        .filter(|t| t.width.abs() > f64::MIN_POSITIVE && t.height.abs() > f64::MIN_POSITIVE)
        .collect();
    if usable.is_empty() {
        return boxes;
    }

    let mut last = grobid_core::layout::BoundingBox::from_layout_token(usable[0]);
    boxes.push(last.clone());
    for token in usable.iter().skip(1) {
        let b = grobid_core::layout::BoundingBox::from_layout_token(token);
        let mut pushed = false;
        if b.width.abs() <= f64::MIN_POSITIVE || b.height.abs() <= f64::MIN_POSITIVE {
            continue;
        }
        let near = last.page == b.page
            && (last.y - b.y).abs() < EPS_Y
            && (last.y2() - b.y2()).abs() < EPS_Y
            && b.x - last.x2() < EPS_X
            && b.x >= last.x;
        if near {
            // Java merges into the accumulated box, not into the previous token.
            let last_index = boxes.len() - 1;
            boxes[last_index] = boxes[last_index].bound_box(&b);
        } else {
            boxes.push(b.clone());
            pushed = true;
        }
        let _ = pushed;
        last = b;
    }
    boxes
}

/// `org.grobid.core.engines.citations.LabeledReferenceResult`
#[derive(Debug, Clone)]
pub struct ReferenceEntry {
    pub label: Option<String>,
    pub reference: String,
    pub token_count: usize,
    pub boxes: Vec<grobid_core::layout::BoundingBox>,
}

/// `ReferenceSegmenterParser.getExtractionResult`
pub fn get_extraction_result(
    tokenizations: &[grobid_core::layout::LayoutToken],
    labelled: &str,
) -> Vec<ReferenceEntry> {
    use crate::tokenization::{plain_label, synchronize};

    let containers = synchronize(labelled, tokenizations);
    let mut result: Vec<ReferenceEntry> = Vec::new();
    let mut reference = String::new();
    let mut reference_label = String::new();
    let mut reference_tokens: Vec<grobid_core::layout::LayoutToken> = Vec::new();

    let flush = |label: &str,
                 text: &str,
                 tokens: &[grobid_core::layout::LayoutToken],
                 out: &mut Vec<ReferenceEntry>| {
        let label = label.trim();
        let boxes = calculate_boxes(tokens);
        out.push(ReferenceEntry {
            label: if label.is_empty() {
                None
            } else {
                Some(label.to_string())
            },
            reference: text.trim().to_string(),
            token_count: tokens.len(),
            boxes,
        });
    };

    let last_index = containers.len().saturating_sub(1);
    for (index, container) in containers.iter().enumerate() {
        let Some(container) = container else { continue };

        if container.beginning && !reference.is_empty() {
            flush(&reference_label, &reference, &reference_tokens, &mut result);
            reference.clear();
            reference_label.clear();
            reference_tokens.clear();
        }

        let plain = plain_label(&container.label);
        if plain == "<label>" {
            reference_label.push_str(&container.token);
            if container.trailing_space || container.trailing_newline {
                reference_label.push(' ');
            }
        } else if plain == "<reference>" {
            reference.push_str(&container.token);
            if container.trailing_space {
                reference.push(' ');
            }
            if container.trailing_newline {
                reference.push('\n');
            }
            reference_tokens.extend(container.tokens.iter().cloned());
        }

        if index == last_index {
            flush(&reference_label, &reference, &reference_tokens, &mut result);
            reference.clear();
            reference_label.clear();
        }
    }

    result
}
