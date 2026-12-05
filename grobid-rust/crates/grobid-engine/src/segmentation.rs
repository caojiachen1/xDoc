//! `org.grobid.core.engines.Segmentation` — the line-level feature stream.
//!
//! Only `getAllLinesFeatured` is ported here: it is the part that feeds the CRF.
//! The training-data writers (`createTrainingSegmentation`, `trainingExtraction`)
//! belong to the trainer, which is out of scope.
//!
//! The label unit is a line, not a token, so the vector is built from the text of
//! the block split on newlines while layout features are taken from the *first*
//! token of the block — that is what the Java code does, however odd it looks.

use std::collections::HashMap;

use grobid_core::layout::{Block, Document, Page};
use grobid_core::lexicon::Lexicon;
use grobid_core::unicode::{filter_line, punctuation_profile};

use crate::features::FeatureFactory;
use crate::vectors::FeaturesVectorSegmentation;

const NBBINS_POSITION: i32 = 12;
const NBBINS_SPACE: i32 = 5;
const NBBINS_DENSITY: i32 = 5;
const LINESCALE: i32 = 10;

fn utf16_len(s: &str) -> i32 {
    s.encode_utf16().count() as i32
}

/// Java's `String.split("[\n\r]")` drops trailing empty fields.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split(|c| c == '\n' || c == '\r').collect();
    while lines.last().map(|l| l.is_empty()).unwrap_or(false) {
        lines.pop();
    }
    lines
}

/// `StringTokenizer(line, " \t\f\u00A0")`
fn string_tokens(line: &str) -> Vec<&str> {
    line.split(|c| c == ' ' || c == '\t' || c == '\u{000C}' || c == '\u{00A0}')
        .filter(|s| !s.is_empty())
        .collect()
}

/// `Segmentation.getAllLinesFeatured`
pub fn get_all_lines_featured(doc: &Document, lex: &Lexicon) -> Option<String> {
    if doc.blocks.is_empty() {
        return None;
    }
    let mut patterns: HashMap<String, i32> = HashMap::new();
    let mut first_time_pattern: HashMap<String, bool> = HashMap::new();

    // collect repetitive head/foot patterns from the first and last blocks of each page
    for page in &doc.pages {
        let block_count = page.blocks.len();
        if block_count == 0 {
            continue;
        }
        for block_index in 0..block_count {
            if block_index < 2 || block_index as i32 > block_count as i32 - 2 {
                let block = &doc.blocks[page.blocks[block_index]];
                let local_text = block.text();
                if local_text.is_empty() {
                    continue;
                }
                if let Some(first_line) = split_lines(&local_text).first() {
                    let pattern = FeatureFactory::new(lex).get_pattern(first_line);
                    if pattern.len() > 8 {
                        let nb = *patterns.get(&pattern).unwrap_or(&0);
                        if nb == 0 {
                            patterns.insert(pattern.clone(), 1);
                            first_time_pattern.insert(pattern, false);
                        } else {
                            patterns.insert(pattern, nb + 1);
                        }
                    }
                }
            }
        }
    }

    Some(feature_vectors_as_string(
        doc,
        lex,
        &patterns,
        &mut first_time_pattern,
    ))
}

fn feature_vectors_as_string(
    doc: &Document,
    lex: &Lexicon,
    patterns: &HashMap<String, i32>,
    first_time_pattern: &mut HashMap<String, bool>,
) -> String {
    let factory = FeatureFactory::new(lex);
    let mut fulltext = String::new();
    let document_length = doc.document_length_char;

    let mut current_font: Option<String> = None;
    let mut current_font_size: i32 = -1;

    let mut nn: i32 = 0; // document position, in characters
    let mut previous: Option<FeaturesVectorSegmentation> = None;

    for page in &doc.pages {
        let page_height = page.height;
        let page_length = page.page_length_char;
        let page_boxes: &Vec<usize> = &page.blocks;
        if page_boxes.is_empty() {
            continue;
        }
        let mut new_page = true;
        let mut spacing_previous_block = 0.0f64;
        let mut lowest_pos = 0.0f64;
        let mut mm: i32 = 0; // page position, in characters

        for (block_index, &block_ptr) in page_boxes.iter().enumerate() {
            let block: &Block = &doc.blocks[block_ptr];
            let block_count = page_boxes.len();

            let last_page_block = block_index == block_count - 1;
            let first_page_block = block_index == 0;

            // graphic flags: no image layer in the ALTO-only path, so both stay false
            let graphic_vector = false;
            let graphic_bitmap = false;

            if lowest_pos > block.y() {
                // vertical shift, likely a column change
                spacing_previous_block = doc.max_block_spacing / 5.0;
            } else {
                spacing_previous_block = block.y() - lowest_pos;
            }

            let local_text = block.text();
            if local_text.is_empty() {
                lowest_pos = block.y() + block.height();
                mm += block.tokens.len() as i32;
                nn += block.tokens.len() as i32;
                continue;
            }

            let mut density = 0.0f64;
            if block.height() != 0.0
                && block.width() != 0.0
                && !local_text.contains("@PAGE")
                && !local_text.contains("@IMAGE")
            {
                density = local_text.len() as f64 / (block.height() * block.width());
            }

            let mut in_page_main_area = true;
            let block_box = grobid_core::layout::BoundingBox::from_point_and_dimensions(
                page.number,
                block.x(),
                block.y(),
                block.width(),
                block.height(),
            );
            match &page.main_area {
                None => in_page_main_area = false,
                Some(main_area) => {
                    if !main_area.contains(&block_box) && !main_area.intersect(&block_box) {
                        in_page_main_area = false;
                    }
                }
            }

            let lines = split_lines(&local_text);
            let mut max_line_length = 0;
            for line in &lines {
                if utf16_len(line) > max_line_length {
                    max_line_length = utf16_len(line);
                }
            }

            let tokens = &block.tokens;
            if tokens.is_empty() {
                lowest_pos = block.y() + block.height();
                mm += tokens.len() as i32;
                nn += tokens.len() as i32;
                continue;
            }
            // layout features come from the first token, for every line of the block
            let token = &tokens[0];
            let coordinate_line_y = token.y;

            for (li, line) in lines.iter().enumerate() {
                let mut features = FeaturesVectorSegmentation::new();

                if block_index < 2 || block_index as i32 > block_count as i32 - 2 {
                    let pattern = factory.get_pattern(line);
                    let nb = *patterns.get(&pattern).unwrap_or(&0);
                    if nb > 1 {
                        features.repetitive_pattern = true;
                        if let Some(false) = first_time_pattern.get(&pattern).copied() {
                            features.first_repetitive_pattern = true;
                            first_time_pattern.insert(pattern, true);
                        }
                    }
                }

                let st2 = string_tokens(line);
                let text = match st2.first() {
                    Some(text) => *text,
                    None => {
                        // Java `continue`s without flushing `previous`
                        continue;
                    }
                };
                let text2 = st2.get(1).map(|s| s.to_string());

                // final sanitization and filtering
                let text: String = text
                    .chars()
                    .filter(|c| *c != ' ' && *c != '\n' && *c != '\r')
                    .collect();
                let text = text.trim().to_string();
                if text.is_empty() || filter_line(line) {
                    continue;
                }

                features.string = Some(text.clone());
                features.second_string = text2;
                features.line_length = factory.linear_scaling(
                    utf16_len(line) as f64,
                    max_line_length as f64,
                    LINESCALE,
                );
                features.punctuation_profile = Some(punctuation_profile(line).to_string());
                if graphic_bitmap {
                    features.bitmap_around = true;
                }
                if graphic_vector {
                    features.vector_around = true;
                }

                // block status
                if li == 0
                    || previous
                        .as_ref()
                        .map(|p| p.block_status.as_deref() == Some("BLOCKEND"))
                        .unwrap_or(false)
                {
                    features.block_status = Some("BLOCKSTART".into());
                } else if li == lines.len() - 1 {
                    features.block_status = Some("BLOCKEND".into());
                } else {
                    features.block_status = Some("BLOCKIN".into());
                }

                if new_page {
                    features.page_status = Some("PAGESTART".into());
                    new_page = false;
                    if let Some(prev) = previous.as_mut() {
                        prev.page_status = Some("PAGEEND".into());
                    }
                } else {
                    features.page_status = Some("PAGEIN".into());
                }

                if text.chars().count() == 1 {
                    features.single_char = true;
                }
                if text.chars().next().map(grobid_core::unicode::is_upper).unwrap_or(false) {
                    features.capitalisation = Some("INITCAP".into());
                }
                if factory.test_all_capital(&text) {
                    features.capitalisation = Some("ALLCAP".into());
                }
                if factory.test_digit(&text) {
                    features.digit = "CONTAINSDIGITS".into();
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
                    features.digit = "ALLDIGIT".into();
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

                match &current_font {
                    None => {
                        current_font = token.font.clone();
                        features.font_status = Some("NEWFONT".into());
                    }
                    Some(font) if Some(font) != token.font.as_ref() => {
                        current_font = token.font.clone();
                        features.font_status = Some("NEWFONT".into());
                    }
                    Some(_) => features.font_status = Some("SAMEFONT".into()),
                }

                let new_font_size = token.font_size as i32;
                if current_font_size == -1 {
                    current_font_size = new_font_size;
                    features.font_size = Some("HIGHERFONT".into());
                } else if current_font_size == new_font_size {
                    features.font_size = Some("SAMEFONTSIZE".into());
                } else if current_font_size < new_font_size {
                    features.font_size = Some("HIGHERFONT".into());
                    current_font_size = new_font_size;
                } else {
                    features.font_size = Some("LOWERFONT".into());
                    current_font_size = new_font_size;
                }

                if token.is_bold() {
                    features.bold = true;
                }
                if token.is_italic() {
                    features.italic = true;
                }

                if features.capitalisation.is_none() {
                    features.capitalisation = Some("NOCAPS".into());
                }
                if features.digit.is_empty() {
                    features.digit = "NODIGIT".into();
                }

                features.relative_document_position =
                    factory.linear_scaling(nn as f64, document_length as f64, NBBINS_POSITION);
                features.relative_page_position_char =
                    factory.linear_scaling(mm as f64, page_length as f64, NBBINS_POSITION);
                let mut page_pos =
                    factory.linear_scaling(coordinate_line_y, page_height, NBBINS_POSITION);
                if page_pos > NBBINS_POSITION {
                    page_pos = NBBINS_POSITION;
                }

                if spacing_previous_block != 0.0 {
                    features.spacing_with_previous_block = factory.linear_scaling(
                        spacing_previous_block - doc.min_block_spacing,
                        doc.max_block_spacing - doc.min_block_spacing,
                        NBBINS_SPACE,
                    );
                }
                if density != -1.0 {
                    features.character_density = factory.linear_scaling(
                        density - doc.min_character_density,
                        doc.max_character_density - doc.min_character_density,
                        NBBINS_DENSITY,
                    );
                }
                features.in_main_area = in_page_main_area;

                if let Some(prev) = previous.take() {
                    if let Some(vector) = prev.print_vector() {
                        fulltext.push_str(&vector);
                    }
                }
                previous = Some(features);
            }

            lowest_pos = block.y() + block.height();
            mm += tokens.len() as i32;
            nn += tokens.len() as i32;
            let _ = (first_page_block, last_page_block);
        }
    }

    if let Some(prev) = previous {
        if let Some(vector) = prev.print_vector() {
            fulltext.push_str(&vector);
        }
    }
    fulltext
}

/// Kept for symmetry with the Java signature; the page is only read for statistics.
pub fn page_feature_count(page: &Page) -> usize {
    page.blocks.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use grobid_core::layout::{Block, LayoutToken};

    fn token(text: &str, x: f64, y: f64, w: f64) -> LayoutToken {
        LayoutToken {
            text: text.to_string(),
            page: 1,
            x,
            y,
            width: w,
            height: 10.0,
            font: Some("Times".into()),
            font_size: 10.0,
            ..Default::default()
        }
    }

    #[test]
    fn emits_one_vector_per_line() {
        let mut block = Block::new();
        block.page = 1;
        block.add_token(token("Introduction", 10.0, 10.0, 80.0));
        block.add_token(token("\n", -1.0, -1.0, 0.0));
        block.add_token(token("Body", 10.0, 30.0, 30.0));

        let mut doc = Document::new();
        let block_ptr = doc.add_block(block);
        let mut page = Page::new(1);
        page.width = 600.0;
        page.height = 800.0;
        page.blocks.push(block_ptr);
        doc.add_page(page);
        doc.calculate_page_main_areas();
        doc.produce_statistics();

        let lex = Lexicon::empty();
        let out = get_all_lines_featured(&doc, &lex).unwrap();
        assert_eq!(out.lines().count(), 2);
        assert!(out.lines().next().unwrap().starts_with("Introduction"));
        assert!(out.contains(" BLOCKSTART"));
        assert!(out.contains(" PAGESTART"));
    }
}
