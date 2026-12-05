//! `MonographParser.getAllBlocksFeatured` — one feature vector per text line of
//! every block, using the first token of the block for layout features.
//!
//! The monograph model is not shipped with the 0.9.1 grobid-home, so the lane
//! covers the feature stream; segmentation itself is the existing
//! `BasicStructureBuilder.generalResultSegmentation`.

use std::collections::BTreeMap;

use grobid_core::layout::{Block, BoundingBox, Document, Page};
use grobid_core::unicode::{filter_line, punctuation_profile};

use crate::features::FeatureFactory;
use crate::vectors::FeaturesVectorMonograph;

const NBBINS_POSITION: i32 = 12;
const NBBINS_SPACE: i32 = 5;
const NBBINS_DENSITY: i32 = 5;
const LINESCALE: i32 = 10;

fn split_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split(|c| c == '\n' || c == '\r').collect();
    while lines.last().map(|line| line.is_empty()).unwrap_or(false) {
        lines.pop();
    }
    lines
}

/// `MonographParser.getFeatureVectorsAsString`
pub fn get_blocks_featured(doc: &Document, factory: &FeatureFactory) -> Option<String> {
    feature_vectors(doc, factory, false)
}

/// `MonographParser.getAllLinesFeatured` — same loop, but the repetitive pattern
/// map is built from the first line of each head/foot block.
pub fn get_lines_featured(doc: &Document, factory: &FeatureFactory) -> Option<String> {
    feature_vectors(doc, factory, true)
}

fn feature_vectors(
    doc: &Document,
    factory: &FeatureFactory,
    line_patterns: bool,
) -> Option<String> {
    if doc.blocks.is_empty() {
        return None;
    }

    let mut patterns: BTreeMap<String, i32> = BTreeMap::new();
    let mut first_time_pattern: BTreeMap<String, bool> = BTreeMap::new();
    for page in &doc.pages {
        for (index, &block_index) in page.blocks.iter().enumerate() {
            if index < 2 || index + 2 > page.blocks.len() {
                let text = doc.blocks[block_index].text();
                if text.is_empty() {
                    continue;
                }
                let pattern = if line_patterns {
                    let line = text.split(['\n', '\r']).next().unwrap_or("");
                    factory.get_pattern(line)
                } else {
                    factory.get_pattern(&text)
                };
                if pattern.chars().count() > 8 {
                    let count = patterns.entry(pattern.clone()).or_insert(0);
                    if *count == 0 {
                        first_time_pattern.insert(pattern, false);
                    }
                    *count += 1;
                }
            }
        }
    }

    let document_length = doc.document_length_char;
    let mut out = String::new();
    let mut current_font: Option<String> = None;
    let mut current_font_size: i32 = -1;
    let mut previous: Option<FeaturesVectorMonograph> = None;
    let mut nn = 0i32;
    let mut mm = 0i32;

    for page in &doc.pages {
        let page_height = page.height;
        let page_length = page.page_length_char;
        let page_box = page.main_area.clone();
        mm = 0;
        let mut spacing_previous_block = 0.0f64;
        let mut lowest_pos = 0.0f64;
        let mut new_page = true;

        for (block_index, &bi) in page.blocks.iter().enumerate() {
            let block = &doc.blocks[bi];
            let first_page_block = block_index == 0;
            let last_page_block = block_index + 1 == page.blocks.len();
            let _ = (first_page_block, last_page_block);

            if lowest_pos > block.y() {
                spacing_previous_block = doc.max_block_spacing / 5.0;
            } else {
                spacing_previous_block = block.y() - lowest_pos;
            }

            let local_text = block.text();
            if local_text.is_empty() {
                continue;
            }

            let mut density = 0.0f64;
            if block.height() != 0.0
                && block.width() != 0.0
                && !local_text.contains("@PAGE")
                && !local_text.contains("@IMAGE")
            {
                density = local_text.chars().count() as f64 / (block.height() * block.width());
            }

            let in_page_main_area = match page_box.as_ref() {
                None => true,
                Some(area) => {
                    let block_box = BoundingBox::from_point_and_dimensions(
                        page.number,
                        block.x(),
                        block.y(),
                        block.width(),
                        block.height(),
                    );
                    area.contains(&block_box) || area.intersect(&block_box)
                }
            };

            let lines = split_lines(&local_text);
            let max_line_length = lines.iter().map(|line| line.chars().count()).max().unwrap_or(0) as i32;
            let tokens = &block.tokens;
            if tokens.is_empty() {
                continue;
            }
            let token = &tokens[0];

            for (li, line) in lines.iter().enumerate() {
                let mut features = FeaturesVectorMonograph::default();
                features.inner.string = None;

                if block_index < 2 || block_index + 2 > page.blocks.len() {
                    let pattern = factory.get_pattern(line);
                    if let Some(&nb) = patterns.get(&pattern) {
                        if nb > 1 {
                            features.inner.repetitive_pattern = true;
                            if let Some(first) = first_time_pattern.get_mut(&pattern) {
                                if !*first {
                                    features.inner.first_repetitive_pattern = true;
                                    *first = true;
                                }
                            }
                        }
                    }
                }

                let mut split = line.split([' ', '\t']).filter(|part| !part.is_empty());
                let Some(text) = split.next() else { continue };
                let text2 = split.next();

                let text = text.replace([' ', '\n'], "");
                let text = text.trim();
                if text.is_empty() || filter_line(line) {
                    continue;
                }

                features.inner.string = Some(text.to_string());
                features.inner.second_string = text2.map(|s| s.to_string());
                features.inner.line_length =
                    factory.linear_scaling(line.chars().count() as f64, max_line_length as f64, LINESCALE);
                features.inner.punctuation_profile = Some(punctuation_profile(line));

                if li == 0
                    || previous
                        .as_ref()
                        .map(|p| p.inner.block_status.as_deref() == Some("BLOCKEND"))
                        .unwrap_or(false)
                {
                    features.inner.block_status = Some("BLOCKSTART".to_string());
                } else if li == lines.len() - 1 {
                    features.inner.block_status = Some("BLOCKEND".to_string());
                } else {
                    features.inner.block_status = Some("BLOCKIN".to_string());
                }

                if new_page {
                    features.inner.page_status = Some("PAGESTART".to_string());
                    new_page = false;
                    if let Some(prev) = previous.as_mut() {
                        prev.inner.page_status = Some("PAGEEND".to_string());
                    }
                } else {
                    features.inner.page_status = Some("PAGEIN".to_string());
                }

                if text.chars().count() == 1 {
                    features.inner.single_char = true;
                }
                if text.chars().next().map(char::is_uppercase).unwrap_or(false) {
                    features.inner.capitalisation = Some("INITCAP".to_string());
                }
                if factory.test_all_capital(text) {
                    features.inner.capitalisation = Some("ALLCAP".to_string());
                }
                if factory.test_digit(text) {
                    features.inner.digit = "CONTAINSDIGITS".to_string();
                }
                if factory.test_common(text) {
                    features.inner.common_name = true;
                }
                if factory.test_names(text) {
                    features.inner.proper_name = true;
                }
                if factory.test_month(text) {
                    features.inner.month = true;
                }
                if factory.is_all_digits(text) {
                    features.inner.digit = "ALLDIGIT".to_string();
                }
                if factory.is_year(text) {
                    features.inner.year = true;
                }
                if factory.is_email(text) {
                    features.inner.email = true;
                }
                if factory.is_http(text) {
                    features.inner.http = true;
                }

                match &current_font {
                    None => {
                        current_font = token.font.clone();
                        features.inner.font_status = Some("NEWFONT".to_string());
                    }
                    Some(font) if Some(font) != token.font.as_ref() => {
                        current_font = token.font.clone();
                        features.inner.font_status = Some("NEWFONT".to_string());
                    }
                    Some(_) => features.inner.font_status = Some("SAMEFONT".to_string()),
                }

                let new_font_size = token.font_size as i32;
                if current_font_size == -1 {
                    current_font_size = new_font_size;
                    features.inner.font_size = Some("HIGHERFONT".to_string());
                } else if current_font_size == new_font_size {
                    features.inner.font_size = Some("SAMEFONTSIZE".to_string());
                } else if current_font_size < new_font_size {
                    features.inner.font_size = Some("HIGHERFONT".to_string());
                    current_font_size = new_font_size;
                } else if current_font_size > new_font_size {
                    features.inner.font_size = Some("LOWERFONT".to_string());
                    current_font_size = new_font_size;
                }

                if token.is_bold() {
                    features.inner.bold = true;
                }
                if token.is_italic() {
                    features.inner.italic = true;
                }
                if features.inner.capitalisation.is_none() {
                    features.inner.capitalisation = Some("NOCAPS".to_string());
                }
                if features.inner.digit.is_empty() {
                    features.inner.digit = "NODIGIT".to_string();
                }

                features.inner.relative_document_position =
                    factory.linear_scaling(nn as f64, document_length as f64, NBBINS_POSITION);
                features.inner.relative_page_position_char =
                    factory.linear_scaling(mm as f64, page_length as f64, NBBINS_POSITION);
                let mut page_pos =
                    factory.linear_scaling(token.y, page_height, NBBINS_POSITION);
                if page_pos > NBBINS_POSITION {
                    page_pos = NBBINS_POSITION;
                }
                features.inner.in_main_area = in_page_main_area;

                if spacing_previous_block != 0.0 {
                    features.inner.spacing_with_previous_block = factory.linear_scaling(
                        spacing_previous_block - doc.min_block_spacing,
                        doc.max_block_spacing - doc.min_block_spacing,
                        NBBINS_SPACE,
                    );
                }
                if density != -1.0 {
                    features.inner.character_density = factory.linear_scaling(
                        density - doc.min_character_density,
                        doc.max_character_density - doc.min_character_density,
                        NBBINS_DENSITY,
                    );
                }

                if let Some(prev) = previous.take() {
                    if let Some(vector) = prev.print_vector() {
                        out.push_str(&vector);
                    }
                }
                previous = Some(features);
            }

            lowest_pos = block.y() + block.height();
            mm += tokens.len() as i32;
            nn += tokens.len() as i32;
        }
    }

    if let Some(prev) = previous {
        if let Some(vector) = prev.print_vector() {
            out.push_str(&vector);
        }
    }
    Some(out)
}

fn _page_main_area(page: &Page) -> Option<BoundingBox> {
    page.main_area.clone()
}

fn _unused(_: &Block) {}
