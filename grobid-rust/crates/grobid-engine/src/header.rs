//! Port of `HeaderParser.getSectionHeaderFeatured`.
//!
//! This is the feature assembly loop the header CRF consumes. It is deliberately
//! written as a literal transcription of the Java control flow — including its
//! quirks — because the output is compared byte-for-byte against the Java
//! implementation by the oracle harness. Two behaviours are load-bearing and
//! easy to "fix" by accident:
//!
//! * the line-end look-ahead compares `text` (the *current* token) against
//!   `"\r"` instead of the look-ahead token, exactly like the Java code;
//! * `blockStatus` is never pre-set, so the `endblock` branch only ever yields
//!   `BLOCKIN` and the trailing `BLOCKEND` comes from the block epilogue.

use grobid_core::layout::{Document, DocumentPiece, LayoutToken};
use grobid_core::lexicon::Lexicon;
use grobid_core::unicode::{filter_line, is_upper};

use crate::features::{FeatureFactory, FeaturesVectorHeader};

pub struct HeaderSection {
    pub features: String,
    pub tokenizations: Vec<LayoutToken>,
}

pub fn section_header_featured(
    doc: &Document,
    pieces: &[DocumentPiece],
    lex: &Lexicon,
) -> Option<HeaderSection> {
    let factory = FeatureFactory::new(lex);
    let blocks = &doc.blocks;
    if blocks.is_empty() {
        return None;
    }

    let mut current_font: Option<String> = None;
    let mut current_font_size: i32 = -1;

    let mut previous_features: Option<FeaturesVectorHeader> = None;
    let mut line_start_x = f64::NAN;
    let mut indented = false;

    let mut header_tokenizations: Vec<LayoutToken> = Vec::new();
    let mut header = String::new();

    // Largest / smallest / average font size over the header section.
    let mut largest_font_size = 0.0f64;
    let mut smallest_font_size = 100000.0f64;
    let mut accumulated_font_size = 0.0f64;
    let mut nb_tokens = 0usize;
    for piece in pieces {
        for block_index in piece.left.block_ptr..=piece.right.block_ptr {
            let Some(block) = blocks.get(block_index) else {
                continue;
            };
            for token in &block.tokens {
                if token.font_size > largest_font_size {
                    largest_font_size = token.font_size;
                }
                if token.font_size < smallest_font_size {
                    smallest_font_size = token.font_size;
                }
                accumulated_font_size += token.font_size;
                nb_tokens += 1;
            }
        }
    }
    let average_font_size = accumulated_font_size / nb_tokens as f64;

    for piece in pieces {
        for block_index in piece.left.block_ptr..=piece.right.block_ptr {
            let Some(block) = blocks.get(block_index) else {
                continue;
            };
            let mut newline = false;
            let mut previous_newline = true;
            let mut endblock = false;

            if let Some(previous) = previous_features.as_mut() {
                previous.block_status = Some("BLOCKEND");
            }

            let tokens = &block.tokens;
            if tokens.is_empty() {
                continue;
            }

            let block_start_token = block.start_token as i64;
            let mut start_index: i64 = 0;
            let mut n: i64 = 0;
            if block_index == piece.left.block_ptr {
                n = piece.left.token_doc_pos as i64 - block_start_token;
                start_index = n;
            }

            // `density` stays 0.0: in the ALTO path `Block.boundingBox` is never
            // populated, so the Java guard `getHeight() != 0 && getWidth() != 0`
            // is always false. `characterDensity` is not part of the vector.
            let _density = 0.0f64;

            let location_positions = lex.token_positions_location_names(tokens);
            let email_positions = lex.token_positions_email_pattern(tokens);
            let url_positions = lex.token_positions_url_pattern(tokens);

            while n < tokens.len() as i64 {
                if block_index == piece.right.block_ptr
                    && n > piece.right.token_doc_pos as i64 - block_start_token
                {
                    break;
                }
                let token = &tokens[n as usize];
                header_tokenizations.push(token.clone());

                let mut text = token.text.clone();
                text = text.replace(' ', "");
                if text.is_empty() {
                    n += 1;
                    continue;
                }
                if text == "\n" || text == "\r" {
                    previous_newline = true;
                    newline = false;
                    n += 1;
                    continue;
                }

                if previous_newline {
                    newline = true;
                    previous_newline = false;
                    if previous_features.is_some() {
                        let previous_line_start_x = line_start_x;
                        line_start_x = token.x;
                        let text_len = token.text.encode_utf16().count() as f64;
                        let character_width = if text_len == 0.0 {
                            0.0
                        } else {
                            token.width / text_len
                        };
                        if !previous_line_start_x.is_nan() {
                            if line_start_x - previous_line_start_x > character_width {
                                indented = true;
                            } else if previous_line_start_x - line_start_x > character_width {
                                indented = false;
                            }
                        }
                    }
                } else {
                    newline = false;
                }

                text = text.replace([' ', '\n'], "");
                if filter_line(&text) {
                    n += 1;
                    continue;
                }

                let mut features = FeaturesVectorHeader {
                    string: Some(text.clone()),
                    ..Default::default()
                };

                if newline {
                    features.line_status = Some("LINESTART");
                }

                if factory.is_punct(&text) {
                    features.punct_type = Some("PUNCT");
                }
                if text == "(" || text == "[" {
                    features.punct_type = Some("OPENBRACKET");
                } else if text == ")" || text == "]" {
                    features.punct_type = Some("ENDBRACKET");
                } else if text == "." {
                    features.punct_type = Some("DOT");
                } else if text == "," {
                    features.punct_type = Some("COMMA");
                } else if text == "-" {
                    features.punct_type = Some("HYPHEN");
                } else if text == "\"" || text == "'" || text == "`" {
                    features.punct_type = Some("QUOTE");
                }

                let right_token_doc_pos = piece.right.token_doc_pos as i64 - block_start_token;
                if n == start_index {
                    features.line_status = Some("LINESTART");
                    features.block_status = Some("BLOCKSTART");
                } else if n == tokens.len() as i64 - 1 || n + 1 > right_token_doc_pos {
                    features.line_status = Some("LINEEND");
                    previous_newline = true;
                    features.block_status = Some("BLOCKEND");
                    endblock = true;
                } else {
                    let mut endline = false;
                    let mut ii: i64 = 1;
                    let mut endloop = false;
                    while (n + ii) < tokens.len() as i64 && !endloop {
                        if let Some(tok) = tokens.get((n + ii) as usize) {
                            let toto = &tok.text;
                            // Java compares `text` (current token) here, not `toto`.
                            if toto == "\n" || text == "\r" {
                                endline = true;
                                endloop = true;
                            } else if !toto.trim().is_empty()
                                && text != "\u{00A0}"
                                && !toto.contains("@IMAGE")
                                && !toto.contains("@PAGE")
                                && !text.contains(".pbm")
                                && !text.contains(".ppm")
                                && !text.contains(".png")
                                && !text.contains(".svg")
                                && !text.contains(".jpg")
                            {
                                endloop = true;
                            }
                        }
                        if n + ii == tokens.len() as i64 - 1 {
                            endblock = true;
                            endline = true;
                        }
                        ii += 1;
                    }

                    if !endline && !newline {
                        features.line_status = Some("LINEIN");
                    } else if !newline {
                        features.line_status = Some("LINEEND");
                        previous_newline = true;
                    }

                    if !endblock && features.block_status.is_none() {
                        features.block_status = Some("BLOCKIN");
                    } else if features.block_status.is_none() {
                        features.block_status = Some("BLOCKEND");
                    }
                }

                features.alignment_status = Some(if indented { "LINEINDENT" } else { "ALIGNEDLEFT" });

                if text.chars().count() == 1 {
                    features.single_char = true;
                }

                if text.chars().next().map(is_upper).unwrap_or(false) {
                    features.capitalisation = Some("INITCAP");
                }
                if factory.test_all_capital(&text) {
                    features.capitalisation = Some("ALLCAP");
                }
                if factory.test_digit(&text) {
                    features.digit = Some("CONTAINSDIGITS");
                }
                if factory.is_all_digits(&text) {
                    features.digit = Some("ALLDIGIT");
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
                if factory.is_year(&text) {
                    features.year = true;
                }

                let n_usize = n as usize;
                if location_positions
                    .iter()
                    .any(|p| n_usize >= p.start && n_usize <= p.end)
                {
                    features.location_name = true;
                }
                if email_positions
                    .iter()
                    .any(|p| n_usize >= p.start && n_usize <= p.end)
                {
                    features.email = true;
                }
                if url_positions
                    .iter()
                    .any(|p| n_usize >= p.start && n_usize <= p.end)
                {
                    features.http = true;
                }

                match &current_font {
                    None => {
                        current_font = token.font.clone();
                        features.font_status = Some("NEWFONT");
                    }
                    Some(font) => {
                        if Some(font) != token.font.as_ref() {
                            current_font = token.font.clone();
                            features.font_status = Some("NEWFONT");
                        } else {
                            features.font_status = Some("SAMEFONT");
                        }
                    }
                }

                let new_font_size = token.font_size as i32;
                if current_font_size == -1 {
                    current_font_size = new_font_size;
                    features.font_size = Some("HIGHERFONT");
                } else if current_font_size == new_font_size {
                    features.font_size = Some("SAMEFONTSIZE");
                } else if current_font_size < new_font_size {
                    features.font_size = Some("HIGHERFONT");
                    current_font_size = new_font_size;
                } else if current_font_size > new_font_size {
                    features.font_size = Some("LOWERFONT");
                    current_font_size = new_font_size;
                }

                if token.font_size == largest_font_size {
                    features.largest_font = true;
                }
                if token.font_size == smallest_font_size {
                    features.smallest_font = true;
                }
                if token.font_size > average_font_size {
                    features.larger_than_average_font = true;
                }

                if token.is_bold() {
                    features.bold = true;
                }
                if token.is_italic() {
                    features.italic = true;
                }

                if features.capitalisation.is_none() {
                    features.capitalisation = Some("NOCAPS");
                }
                if features.digit.is_none() {
                    features.digit = Some("NODIGIT");
                }
                if features.punct_type.is_none() {
                    features.punct_type = Some("NOPUNCT");
                }

                if let Some(previous) = previous_features.as_ref() {
                    if let Some(vector) = previous.print_vector() {
                        header.push_str(&vector);
                    }
                }
                previous_features = Some(features);

                n += 1;
            }

            if let Some(previous) = previous_features.as_mut() {
                previous.block_status = Some("BLOCKEND");
                previous.line_status = Some("LINEEND");
                if let Some(vector) = previous.print_vector() {
                    header.push_str(&vector);
                }
                previous_features = None;
            }
        }
    }

    Some(HeaderSection {
        features: header,
        tokenizations: header_tokenizations,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use grobid_core::layout::{Block, DocumentPointer};

    fn token(text: &str, x: f64, font_size: f64) -> LayoutToken {
        let mut token = LayoutToken::new(text);
        token.x = x;
        token.width = 10.0;
        token.font_size = font_size;
        token.font = Some("times".into());
        token
    }

    /// With two tokens in one block, the first row must be emitted with
    /// BLOCKSTART/LINESTART and the second is the block epilogue.
    #[test]
    fn block_status_is_assigned_like_java() {
        let mut doc = Document::new();
        let mut block = Block::new();
        block.start_token = 0;
        block.add_token(token("Title", 0.0, 10.0));
        block.add_token(token("Here", 40.0, 10.0));
        block.end_token = 2;
        doc.blocks.push(block);

        let lex = Lexicon::empty();
        let piece = DocumentPiece::new(DocumentPointer::new(0, 0), DocumentPointer::new(0, 1));
        let section = section_header_featured(&doc, &[piece], &lex).expect("section");
        let rows: Vec<&str> = section.features.lines().collect();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].contains("BLOCKSTART LINESTART"));
        assert!(rows[1].contains("BLOCKEND LINEEND"));
    }
}
