//! Feature vectors for the parsers beyond the header.
//!
//! Each struct mirrors the matching `org.grobid.core.features.FeaturesVector*`
//! field for field, and `print_vector` reproduces `StringBuffer` appends in the
//! same order — including the ones that are conditional, because a missing
//! column shifts every later feature and the CRF then reads garbage.

use crate::features::FeatureFactory;
use grobid_core::lexicon::Lexicon;
use grobid_core::unicode::{is_upper, prefix, suffix};

/// `FeaturesVectorSegmentation`: 30-33 columns depending on whether block and
/// line status are set.
#[derive(Debug, Clone, Default)]
pub struct FeaturesVectorSegmentation {
    pub string: Option<String>,
    pub second_string: Option<String>,
    pub label: Option<String>,
    pub block_status: Option<String>,
    pub line_status: Option<String>,
    pub font_status: Option<String>,
    pub font_size: Option<String>,
    pub page_status: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub capitalisation: Option<String>,
    pub digit: String,
    pub single_char: bool,
    pub proper_name: bool,
    pub common_name: bool,
    pub first_name: bool,
    pub year: bool,
    pub month: bool,
    pub email: bool,
    pub http: bool,
    pub punct_type: Option<String>,
    pub relative_document_position: i32,
    pub relative_page_position_char: i32,
    pub punctuation_profile: Option<String>,
    pub line_length: i32,
    /// Discretized, not printed by printVector in 0.9.1 but kept for parity.
    pub spacing_with_previous_block: i32,
    pub character_density: i32,
    pub bitmap_around: bool,
    pub vector_around: bool,
    pub repetitive_pattern: bool,
    pub first_repetitive_pattern: bool,
    pub in_main_area: bool,
}

impl FeaturesVectorSegmentation {
    pub fn new() -> Self {
        Self {
            digit: String::new(),
            relative_document_position: -1,
            relative_page_position_char: -1,
            in_main_area: true,
            ..Default::default()
        }
    }

    pub fn print_vector(&self) -> Option<String> {
        let string = self.string.as_deref()?;
        if string.is_empty() {
            return None;
        }
        let mut res = String::new();
        res.push_str(string);

        // second token string, falling back to the token itself
        res.push(' ');
        res.push_str(self.second_string.as_deref().unwrap_or(string));
        res.push(' ');
        res.push_str(&string.to_lowercase());

        for n in 1..=4 {
            res.push(' ');
            res.push_str(&prefix(string, n));
        }

        if let Some(block_status) = &self.block_status {
            res.push(' ');
            res.push_str(block_status);
        }
        if let Some(line_status) = &self.line_status {
            res.push(' ');
            res.push_str(line_status);
        }

        res.push(' ');
        res.push_str(self.page_status.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.font_status.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.font_size.as_deref().unwrap_or(""));

        res.push_str(if self.bold { " 1" } else { " 0" });
        res.push_str(if self.italic { " 1" } else { " 0" });

        // digit overrides capitalisation, same as the header vector
        if self.digit == "ALLDIGIT" {
            res.push_str(" NOCAPS");
        } else {
            res.push(' ');
            res.push_str(self.capitalisation.as_deref().unwrap_or(""));
        }

        res.push(' ');
        res.push_str(&self.digit);
        res.push_str(if self.single_char { " 1" } else { " 0" });
        res.push_str(if self.proper_name { " 1" } else { " 0" });
        res.push_str(if self.common_name { " 1" } else { " 0" });
        res.push_str(if self.first_name { " 1" } else { " 0" });
        res.push_str(if self.year { " 1" } else { " 0" });
        res.push_str(if self.month { " 1" } else { " 0" });
        res.push_str(if self.email { " 1" } else { " 0" });
        res.push_str(if self.http { " 1" } else { " 0" });

        if let Some(punct_type) = &self.punct_type {
            res.push(' ');
            res.push_str(punct_type);
        }

        res.push(' ');
        res.push_str(&self.relative_document_position.to_string());
        res.push(' ');
        res.push_str(&self.relative_page_position_char.to_string());

        match self.punctuation_profile.as_deref() {
            Some(profile) if !profile.is_empty() => {
                res.push(' ');
                res.push_str(profile);
                res.push(' ');
                res.push_str(&profile.chars().count().to_string());
            }
            _ => res.push_str(" no 0"),
        }

        res.push(' ');
        res.push_str(&self.line_length.to_string());
        res.push_str(if self.bitmap_around { " 1" } else { " 0" });
        res.push_str(if self.vector_around { " 1" } else { " 0" });
        res.push_str(if self.repetitive_pattern { " 1" } else { " 0" });
        res.push_str(if self.first_repetitive_pattern { " 1" } else { " 0" });
        res.push_str(if self.in_main_area { " 1" } else { " 0" });

        res.push('\n');
        Some(res)
    }
}

/// `FeaturesVectorDate`: 18 columns, label included.
#[derive(Debug, Clone, Default)]
pub struct FeaturesVectorDate {
    pub string: Option<String>,
    pub label: Option<String>,
    pub line_status: Option<String>,
    pub capitalisation: Option<String>,
    pub digit: String,
    pub single_char: bool,
    pub contain_dash: bool,
    pub year: bool,
    pub month: bool,
    pub punct_type: Option<String>,
    pub contain_punct: bool,
}

impl FeaturesVectorDate {
    pub fn print_vector(&self) -> Option<String> {
        let string = self.string.as_deref()?;
        if string.is_empty() {
            return None;
        }
        let mut res = String::new();
        res.push_str(string);
        res.push(' ');
        res.push_str(&string.to_lowercase());
        for n in 1..=4 {
            res.push(' ');
            res.push_str(&prefix(string, n));
        }
        for n in 1..=4 {
            res.push(' ');
            res.push_str(&suffix(string, n));
        }

        res.push(' ');
        res.push_str(self.line_status.as_deref().unwrap_or(""));

        if self.digit == "ALLDIGIT" {
            res.push_str(" NOCAPS");
        } else {
            res.push(' ');
            res.push_str(self.capitalisation.as_deref().unwrap_or(""));
        }
        res.push(' ');
        res.push_str(&self.digit);
        res.push_str(if self.single_char { " 1" } else { " 0" });
        res.push_str(if self.year { " 1" } else { " 0" });
        res.push_str(if self.month { " 1" } else { " 0" });
        res.push(' ');
        res.push_str(self.punct_type.as_deref().unwrap_or(""));

        res.push(' ');
        res.push_str(self.label.as_deref().unwrap_or("0"));
        res.push('\n');
        Some(res)
    }
}

/// `FeaturesVectorDate.addFeaturesDate`.
pub fn add_features_date(lines: &[String], lex: &Lexicon) -> String {
    let factory = FeatureFactory::new(lex);
    let mut out = String::new();
    let mut newline = true;
    let mut new_block = true;

    for (n, raw) in lines.iter().enumerate() {
        let mut output_line_status = false;
        let Some(line) = Some(raw) else { continue };
        if line.is_empty() && line != "@newline" && line.trim().is_empty() {
            out.push_str("\n \n");
            new_block = true;
            newline = true;
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            out.push_str("\n \n");
            new_block = true;
            newline = true;
            continue;
        }
        if trimmed == "@newline" {
            if newline {
                new_block = true;
            }
            newline = true;
            continue;
        }

        let (text, tag) = match trimmed.split_once(' ') {
            Some((text, tag)) => (text, Some(tag)),
            None => (trimmed, None),
        };

        if text.is_empty()
            || text.starts_with("@IMAGE")
            || text.contains(".pbm")
            || text.contains(".svg")
            || text.contains(".jpg")
            || text.contains(".png")
        {
            continue;
        }

        let mut features = FeaturesVectorDate {
            string: Some(text.to_string()),
            ..Default::default()
        };

        if newline {
            features.line_status = Some("LINESTART".into());
            output_line_status = true;
        }

        if factory.is_punct(text) {
            features.punct_type = Some("PUNCT".into());
        }
        if text == "(" || text == "[" {
            features.punct_type = Some("OPENBRACKET".into());
        } else if text == ")" || text == "]" {
            features.punct_type = Some("ENDBRACKET".into());
        } else if text == "." {
            features.punct_type = Some("DOT".into());
        } else if text == "," {
            features.punct_type = Some("COMMA".into());
        } else if text == "-" {
            features.punct_type = Some("HYPHEN".into());
        } else if text == "\"" || text == "'" || text == "`" {
            features.punct_type = Some("QUOTE".into());
        }

        if n == 0 {
            if !output_line_status {
                features.line_status = Some("LINESTART".into());
                output_line_status = true;
            }
        } else if lines.len() == n + 1 {
            if !output_line_status {
                features.line_status = Some("LINEEND".into());
                output_line_status = true;
            }
        } else {
            // look ahead for the first non-blank line
            let mut endline = false;
            let mut i = 1;
            let mut endloop = false;
            while lines.len() > n + i && !endloop {
                let next = &lines[n + i];
                if next.trim().is_empty() {
                    endline = true;
                    new_block = true;
                    if !output_line_status {
                        features.line_status = Some("LINEEND".into());
                        output_line_status = true;
                    }
                } else if next == "@newline" {
                    endline = true;
                    if !output_line_status {
                        features.line_status = Some("LINEEND".into());
                        output_line_status = true;
                    }
                } else {
                    endloop = true;
                }
                if endline && !output_line_status {
                    features.line_status = Some("LINEEND".into());
                    output_line_status = true;
                }
                i += 1;
            }
        }

        newline = false;
        if !output_line_status {
            features.line_status = Some("LINEIN".into());
        }

        if text.chars().count() == 1 {
            features.single_char = true;
        }
        if text.chars().next().map(is_upper).unwrap_or(false) {
            features.capitalisation = Some("INITCAP".into());
        }
        if factory.test_all_capital(text) {
            features.capitalisation = Some("ALLCAP".into());
        }
        if features.capitalisation.is_none() {
            features.capitalisation = Some("NOCAPS".into());
        }
        if factory.test_digit(text) {
            features.digit = "CONTAINSDIGITS".into();
        }
        if factory.test_month(text) {
            features.month = true;
        }
        if factory.is_all_digits(text) {
            features.digit = "ALLDIGIT".into();
        }
        if features.digit.is_empty() {
            features.digit = "NODIGIT".into();
        }
        if factory.is_year(text) {
            features.year = true;
        }
        if features.punct_type.is_none() {
            features.punct_type = Some("NOPUNCT".into());
        }
        features.label = tag.map(|t| t.to_string());

        if let Some(vector) = features.print_vector() {
            out.push_str(&vector);
        }
    }
    let _ = new_block;
    out
}

/// Placeholder kept for parity with Java's unused `endblock` flag.
#[allow(dead_code)]
fn unused_endblock() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_vector_has_18_columns() {
        let vector = FeaturesVectorDate {
            string: Some("12".into()),
            line_status: Some("LINESTART".into()),
            capitalisation: Some("NOCAPS".into()),
            digit: "ALLDIGIT".into(),
            ..Default::default()
        };
        let out = vector.print_vector().unwrap();
        let fields: Vec<&str> = out.trim_end().split(' ').collect();
        assert_eq!(fields.len(), 18);
        // digit == ALLDIGIT forces NOCAPS and fires `year` off the token
        assert_eq!(fields[11], "NOCAPS");
        assert_eq!(fields[17], "0");
    }

    #[test]
    fn segmentation_column_count_depends_on_status() {
        let mut vector = FeaturesVectorSegmentation::new();
        vector.string = Some("Intro".into());
        vector.page_status = Some("PAGESTART".into());
        vector.font_status = Some("NEWFONT".into());
        vector.font_size = Some("SAMEFONTSIZE".into());
        vector.capitalisation = Some("INITCAP".into());
        vector.digit = "NODIGIT".into();
        vector.punct_type = Some("NOPUNCT".into());
        vector.line_length = 3;
        let with_block = FeaturesVectorSegmentation {
            block_status: Some("BLOCKSTART".into()),
            line_status: Some("LINESTART".into()),
            ..vector.clone()
        };
        let a = with_block.print_vector().unwrap();
        let b = vector.print_vector().unwrap();
        assert_eq!(a.trim_end().split(' ').count(), b.trim_end().split(' ').count() + 2);
    }

    #[test]
    fn date_features_emit_one_row_per_token() {
        let lex = Lexicon::empty();
        let lines: Vec<String> = vec!["12 @month".into(), "@newline".into()];
        let out = add_features_date(&lines, &lex);
        assert_eq!(out.lines().filter(|l| !l.trim().is_empty()).count(), 1);
        // prefix(1)="1", prefix(2..4)="12"; suffix(1)="2", suffix(2..4)="12"
        assert!(out.starts_with("12 12 1 12 12 12 2 12 12 12 LINESTART"));
        assert!(out.trim_end().ends_with("@month"));
    }
}


/// `FeaturesVectorName` — 21 columns.
#[derive(Debug, Clone, Default)]
pub struct FeaturesVectorName {
    pub string: Option<String>,
    pub label: Option<String>,
    pub line_status: Option<String>,
    pub capitalisation: Option<String>,
    pub digit: String,
    pub single_char: bool,
    pub common_name: bool,
    pub first_name: bool,
    pub last_name: bool,
    pub punct_type: Option<String>,
    pub is_known_title: bool,
    pub is_known_suffix: bool,
}

impl FeaturesVectorName {
    pub fn print_vector(&self) -> Option<String> {
        let string = self.string.as_deref()?;
        if string.is_empty() {
            return None;
        }
        let mut res = String::new();
        push_affixes(&mut res, string);
        res.push(' ');
        res.push_str(self.line_status.as_deref().unwrap_or(""));
        if self.digit == "ALLDIGIT" {
            res.push_str(" NOCAPS");
        } else {
            res.push(' ');
            res.push_str(self.capitalisation.as_deref().unwrap_or(""));
        }
        res.push(' ');
        res.push_str(&self.digit);
        push_flag(&mut res, self.single_char);
        push_flag(&mut res, self.common_name);
        push_flag(&mut res, self.first_name);
        push_flag(&mut res, self.last_name);
        push_flag(&mut res, self.is_known_title);
        push_flag(&mut res, self.is_known_suffix);
        res.push(' ');
        res.push_str(self.punct_type.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.label.as_deref().unwrap_or("0"));
        res.push('\n');
        Some(res)
    }
}

/// `FeaturesVectorAffiliationAddress` — 22 columns.
#[derive(Debug, Clone, Default)]
pub struct FeaturesVectorAffiliationAddress {
    pub string: Option<String>,
    pub label: Option<String>,
    pub line_status: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub capitalisation: Option<String>,
    pub digit: String,
    pub single_char: bool,
    pub proper_name: bool,
    pub common_name: bool,
    pub first_name: bool,
    pub location_name: bool,
    pub country_name: bool,
    pub punct_type: Option<String>,
    pub word_shape: Option<String>,
}

impl FeaturesVectorAffiliationAddress {
    pub fn print_vector(&self) -> Option<String> {
        let string = self.string.as_deref()?;
        if string.is_empty() {
            return None;
        }
        let mut res = String::new();
        push_affixes(&mut res, string);
        res.push(' ');
        res.push_str(self.line_status.as_deref().unwrap_or(""));
        if self.digit == "ALLDIGIT" {
            res.push_str(" NOCAPS");
        } else {
            res.push(' ');
            res.push_str(self.capitalisation.as_deref().unwrap_or(""));
        }
        res.push(' ');
        res.push_str(&self.digit);
        push_flag(&mut res, self.single_char);
        push_flag(&mut res, self.proper_name);
        push_flag(&mut res, self.common_name);
        push_flag(&mut res, self.first_name);
        push_flag(&mut res, self.location_name);
        push_flag(&mut res, self.country_name);
        res.push(' ');
        res.push_str(self.punct_type.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.word_shape.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.label.as_deref().unwrap_or("0"));
        res.push('\n');
        Some(res)
    }
}

/// `FeaturesVectorAffiliationAddress.addFeaturesAffiliationAddress` — builds the
/// CRF input for the affiliation-address model. `location_places` and
/// `country_positions` hold one list per segment; the affiliation cascade feeds
/// exactly one segment because `processingLayoutTokens` flattens its input.
pub fn add_features_affiliation_address(
    lines: &[String],
    all_tokens: &[Vec<grobid_core::layout::LayoutToken>],
    location_places: &[Vec<grobid_core::lexicon::OffsetPosition>],
    country_positions: &[Vec<grobid_core::lexicon::OffsetPosition>],
    lexicon: &Lexicon,
) -> String {
    let factory = FeatureFactory::new(lexicon);
    let mut result = String::new();
    let mut line_status = "LINESTART".to_string();
    let mut loc_place = 0usize;
    let mut current_location_places: &[grobid_core::lexicon::OffsetPosition] =
        &location_places[loc_place];
    let mut current_country_places: &[grobid_core::lexicon::OffsetPosition] =
        &country_positions[loc_place];
    let mut tokens: &[grobid_core::layout::LayoutToken] = &all_tokens[loc_place];
    let mut current_pos_places = 0usize;
    let mut current_pos_countries = 0usize;
    let mut mm = 0usize;

    for i in 0..lines.len() {
        let line = &lines[i];
        let mut is_place = false;
        let mut is_country = false;
        if line == "\n" {
            result.push_str("\n \n");
            continue;
        }

        while mm < tokens.len() {
            let token = &tokens[mm];
            if token.text == " " || token.text == "\n" {
                mm += 1;
            } else {
                break;
            }
        }

        // place-name gazetteer matches
        let mut skip_test = false;
        if !current_location_places.is_empty() {
            if current_pos_places == current_location_places.len() - 1
                && current_location_places[current_pos_places].end < mm
            {
                skip_test = true;
            }
            if !skip_test {
                for j in current_pos_places..current_location_places.len() {
                    let position = current_location_places[j];
                    if position.start <= mm && position.end >= mm {
                        is_place = true;
                        current_pos_places = j;
                        break;
                    } else if position.start > mm {
                        is_place = false;
                        current_pos_places = j;
                        break;
                    }
                }
            }
        }

        // country-name gazetteer matches
        skip_test = false;
        if !current_country_places.is_empty() {
            if current_pos_countries == current_country_places.len() - 1
                && current_country_places[current_pos_countries].end < mm
            {
                skip_test = true;
            }
            if !skip_test {
                for j in current_pos_countries..current_country_places.len() {
                    let position = current_country_places[j];
                    if position.start <= mm && position.end >= mm {
                        is_country = true;
                        current_pos_countries = j;
                        break;
                    } else if position.start > mm {
                        is_country = false;
                        current_pos_countries = j;
                        break;
                    }
                }
            }
        }

        if line.trim().contains("@newline") {
            line_status = "LINESTART".to_string();
            continue;
        }

        if line.trim().is_empty() {
            result.push('\n');
            line_status = "LINESTART".to_string();
            loc_place += 1;
            if loc_place < location_places.len() {
                current_location_places = &location_places[loc_place];
                current_country_places = &country_positions[loc_place];
                tokens = &all_tokens[loc_place];
            } else {
                current_location_places = &[];
                current_country_places = &[];
                tokens = &[];
            }
            current_pos_places = 0;
            current_pos_countries = 0;
            mm = 0;
        } else {
            // look ahead for line status update
            if line_status != "LINESTART" {
                if i + 1 < lines.len() {
                    let next_line = lines[i + 1].trim();
                    if next_line.is_empty() || next_line.contains("@newline") {
                        line_status = "LINEEND".to_string();
                    }
                } else {
                    line_status = "LINEEND".to_string();
                }
            }

            let vector = affiliation_vector(line, &line_status, is_place, is_country, &factory);
            if let Some(vector) = vector.print_vector() {
                result.push_str(&vector);
            }

            if line_status == "LINESTART" {
                line_status = "LINEIN".to_string();
            } else if line_status == "LINEEND" {
                line_status = "LINESTART".to_string();
            }
        }
        mm += 1;
    }
    result
}

/// `addFeaturesAffiliationAddress(line, lineStatus, isPlace, isCountry)`.
fn affiliation_vector(
    line: &str,
    line_status: &str,
    is_place: bool,
    is_country: bool,
    factory: &FeatureFactory<'_>,
) -> FeaturesVectorAffiliationAddress {
    let mut features = FeaturesVectorAffiliationAddress::default();
    let mut fields = line.trim().split(['\t', ' ']).filter(|s| !s.is_empty());
    let Some(word) = fields.next() else {
        return features;
    };
    let label = fields.next();

    features.string = Some(word.to_string());
    features.label = label.map(str::to_string);
    features.line_status = Some(line_status.to_string());
    features.single_char = word.chars().count() == 1;

    features.capitalisation = Some(
        if factory.test_all_capital(word) {
            "ALLCAPS"
        } else if factory.test_first_capital(word) {
            "INITCAP"
        } else {
            "NOCAPS"
        }
        .to_string(),
    );

    features.digit = if factory.test_number(word) {
        "ALLDIGIT"
    } else if factory.test_digit(word) {
        "CONTAINDIGIT"
    } else {
        "NODIGIT"
    }
    .to_string();

    features.common_name = factory.test_common(word);
    features.proper_name = factory.test_names(word);

    let mut punct_type = None;
    if factory.is_punct(word) {
        punct_type = Some("PUNCT");
    }
    let punct = if matches!(word, "(" | "[") {
        "OPENBRACKET"
    } else if matches!(word, ")" | "]") {
        "ENDBRACKET"
    } else if word == "." {
        "DOT"
    } else if word == "," {
        "COMMA"
    } else if word == "-" {
        "HYPHEN"
    } else if matches!(word, "\"" | "'" | "`") {
        "QUOTE"
    } else {
        punct_type.unwrap_or("NOPUNCT")
    };
    features.punct_type = Some(punct.to_string());

    features.location_name = is_place;
    features.country_name = is_country;
    features.word_shape = Some(grobid_core::unicode::word_shape(word));
    features
}

/// `TextUtilities.prefix` x4 + `suffix` x4, in the exact order the vectors use.
fn push_affixes(res: &mut String, string: &str) {
    res.push_str(string);
    res.push(' ');
    res.push_str(&string.to_lowercase());
    for n in 1..=4 {
        res.push(' ');
        res.push_str(&prefix(string, n));
    }
    for n in 1..=4 {
        res.push(' ');
        res.push_str(&suffix(string, n));
    }
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn push_flag(res: &mut String, flag: bool) {
    res.push_str(if flag { " 1" } else { " 0" });
}


/// `FeaturesVectorCitation` — 30 columns.
#[derive(Debug, Clone, Default)]
pub struct FeaturesVectorCitation {
    pub string: Option<String>,
    pub label: Option<String>,
    pub block_status: Option<String>,
    pub line_status: Option<String>,
    pub font_status: Option<String>,
    pub font_size: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub capitalisation: Option<String>,
    pub digit: String,
    pub single_char: bool,
    pub proper_name: bool,
    pub common_name: bool,
    pub first_name: bool,
    pub last_name: bool,
    pub year: bool,
    pub month: bool,
    pub http: bool,
    pub punct_type: Option<String>,
    pub contain_punct: bool,
    pub relative_position: i32,
    pub is_known_journal_title: bool,
    pub is_known_abbrev_journal_title: bool,
    pub is_known_conference_title: bool,
    pub is_known_publisher: bool,
    pub is_known_location: bool,
    pub is_known_collaboration: bool,
    pub is_known_identifier: bool,
}

impl FeaturesVectorCitation {
    pub fn print_vector(&self) -> Option<String> {
        let string = self.string.as_deref()?;
        if string.is_empty() {
            return None;
        }
        let mut res = String::new();
        push_affixes(&mut res, string);
        res.push(' ');
        res.push_str(self.line_status.as_deref().unwrap_or(""));
        if self.digit == "ALLDIGIT" {
            res.push_str(" NOCAPS");
        } else {
            res.push(' ');
            res.push_str(self.capitalisation.as_deref().unwrap_or(""));
        }
        res.push(' ');
        res.push_str(&self.digit);
        push_flag(&mut res, self.single_char);
        push_flag(&mut res, self.proper_name);
        push_flag(&mut res, self.common_name);
        push_flag(&mut res, self.first_name);
        push_flag(&mut res, self.last_name);
        push_flag(&mut res, self.is_known_location);
        push_flag(&mut res, self.year);
        push_flag(&mut res, self.month);
        push_flag(&mut res, self.http);
        push_flag(&mut res, self.is_known_collaboration);
        push_flag(
            &mut res,
            self.is_known_journal_title || self.is_known_abbrev_journal_title,
        );
        push_flag(&mut res, self.is_known_conference_title);
        push_flag(&mut res, self.is_known_publisher);
        push_flag(&mut res, self.is_known_identifier);
        res.push(' ');
        res.push_str(self.punct_type.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(&self.relative_position.to_string());
        res.push(' ');
        res.push_str(self.label.as_deref().unwrap_or("0"));
        res.push('\n');
        Some(res)
    }
}


/// `FeaturesVectorCitation.addFeaturesCitation`.
pub fn add_features_citation(
    tokens: &[grobid_core::layout::LayoutToken],
    labels: Option<&[String]>,
    journal_positions: &[grobid_core::lexicon::OffsetPosition],
    abbrev_journal_positions: &[grobid_core::lexicon::OffsetPosition],
    conference_positions: &[grobid_core::lexicon::OffsetPosition],
    publisher_positions: &[grobid_core::lexicon::OffsetPosition],
    location_positions: &[grobid_core::lexicon::OffsetPosition],
    collaboration_positions: &[grobid_core::lexicon::OffsetPosition],
    identifier_positions: &[grobid_core::lexicon::OffsetPosition],
    url_positions: &[grobid_core::lexicon::OffsetPosition],
    lexicon: &Lexicon,
) -> String {
    let factory = FeatureFactory::new(lexicon);
    let mut citation = String::new();
    let mut current_journal = 0usize;
    let mut current_abbrev_journal = 0usize;
    let mut current_conference = 0usize;
    let mut current_publisher = 0usize;
    let mut current_location = 0usize;
    let mut current_collaboration = 0usize;
    let mut current_identifier = 0usize;
    let mut current_url = 0usize;
    let sentence_length = tokens.len() as f64;

    for (n, token) in tokens.iter().enumerate() {
        let text = token.text.as_str();
        if text == " " || text == "\n" {
            continue;
        }
        let text = grobid_core::unicode::normalise_text_and_remove_spaces(text);
        if text.trim().is_empty() || text.contains("@IMAGE") || text.contains("@PAGE") {
            continue;
        }

        let is_journal = position_matches(journal_positions, &mut current_journal, n);
        let is_abbrev_journal =
            position_matches(abbrev_journal_positions, &mut current_abbrev_journal, n);
        let is_conference = position_matches(conference_positions, &mut current_conference, n);
        let is_publisher = position_matches(publisher_positions, &mut current_publisher, n);
        let is_location = position_matches(location_positions, &mut current_location, n);
        let is_collaboration =
            position_matches(collaboration_positions, &mut current_collaboration, n);
        let is_identifier = position_matches(identifier_positions, &mut current_identifier, n);
        let is_url = position_matches(url_positions, &mut current_url, n);

        let mut features = FeaturesVectorCitation::default();
        features.string = Some(text.clone());
        features.relative_position = factory.linear_scaling(n as f64, sentence_length, 12);

        features.line_status = Some(
            if n == 0 {
                "LINESTART"
            } else if n + 1 == tokens.len() {
                "LINEEND"
            } else {
                "LINEIN"
            }
            .to_string(),
        );

        features.punct_type = Some(
            if matches!(text.as_str(), "(" | "[") {
                "OPENBRACKET"
            } else if matches!(text.as_str(), ")" | "]") {
                "ENDBRACKET"
            } else if text == "." {
                "DOT"
            } else if text == "," {
                "COMMA"
            } else if text == "-" {
                "HYPHEN"
            } else if matches!(text.as_str(), "\"" | "'" | "`") {
                "QUOTE"
            } else if factory.is_punct(&text) {
                "PUNCT"
            } else {
                "NOPUNCT"
            }
            .to_string(),
        );

        features.single_char = text.chars().count() == 1;
        features.capitalisation = Some(
            if factory.test_all_capital(&text) {
                "ALLCAP"
            } else if text.chars().next().map(char::is_uppercase).unwrap_or(false) {
                "INITCAP"
            } else {
                "NOCAPS"
            }
            .to_string(),
        );
        features.digit = if factory.is_all_digits(&text) {
            "ALLDIGIT"
        } else if factory.test_digit(&text) {
            "CONTAINSDIGITS"
        } else {
            "NODIGIT"
        }
        .to_string();
        features.common_name = factory.test_common(&text);
        features.proper_name = factory.test_names(&text);
        features.month = factory.test_month(&text);
        features.last_name = factory.test_last_names(&text);
        features.first_name = factory.test_first_names(&text);
        features.year = factory.is_year(&text);
        features.is_known_collaboration = is_collaboration;
        features.is_known_journal_title = is_journal;
        features.is_known_abbrev_journal_title = is_abbrev_journal;
        features.is_known_conference_title = is_conference;
        features.is_known_publisher = is_publisher;
        features.is_known_location = is_location;
        features.is_known_identifier = is_identifier;
        features.http = is_url;
        features.label = labels
            .and_then(|labels| labels.get(n))
            .filter(|label| !label.is_empty())
            .cloned();

        if let Some(vector) = features.print_vector() {
            citation.push_str(&vector);
        }
    }
    citation
}

/// Tracks one gazetteer's cursor over the token sequence, exactly like the
/// `currentXxxPositions` loops in `addFeaturesCitation`.
fn position_matches(
    positions: &[grobid_core::lexicon::OffsetPosition],
    cursor: &mut usize,
    n: usize,
) -> bool {
    if positions.is_empty() {
        return false;
    }
    if *cursor == positions.len() - 1 && positions[*cursor].end < n {
        return false;
    }
    for i in *cursor..positions.len() {
        if positions[i].start <= n && positions[i].end >= n {
            *cursor = i;
            return true;
        }
        if positions[i].start > n {
            *cursor = i;
            return false;
        }
    }
    false
}

/// `FeaturesVectorFunding` — 18 columns.
#[derive(Debug, Clone, Default)]
pub struct FeaturesVectorFunding {
    pub string: Option<String>,
    pub label: Option<String>,
    pub line_status: Option<String>,
    pub capitalisation: Option<String>,
    pub digit: String,
    pub single_char: bool,
    pub contain_dash: bool,
    pub known_funder: bool,
    pub known_infrastructure: bool,
    pub punct_type: Option<String>,
    pub contain_punct: bool,
}

impl FeaturesVectorFunding {
    pub fn print_vector(&self) -> Option<String> {
        let string = self.string.as_deref()?;
        if string.is_empty() {
            return None;
        }
        let mut res = String::new();
        push_affixes(&mut res, string);
        res.push(' ');
        res.push_str(self.line_status.as_deref().unwrap_or(""));
        if self.digit == "ALLDIGIT" {
            res.push_str(" NOCAPS");
        } else {
            res.push(' ');
            res.push_str(self.capitalisation.as_deref().unwrap_or(""));
        }
        res.push(' ');
        res.push_str(&self.digit);
        push_flag(&mut res, self.single_char);
        push_flag(&mut res, self.known_funder);
        push_flag(&mut res, self.known_infrastructure);
        res.push(' ');
        res.push_str(self.punct_type.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.label.as_deref().unwrap_or("0"));
        res.push('\n');
        Some(res)
    }
}

/// `FeaturesVectorFunding.addFeatures`.
pub fn add_features_funding(
    tokens: &[grobid_core::layout::LayoutToken],
    tags: Option<&[String]>,
    lexicon: &Lexicon,
) -> String {
    let factory = FeatureFactory::new(lexicon);
    let funder_positions = lexicon.token_positions_funder_names(tokens);
    let infrastructure_positions = lexicon.token_positions_research_infrastructure_names(tokens);
    let mut result = String::new();
    let mut newline = true;
    let mut current_funder = 0usize;
    let mut current_infrastructure = 0usize;
    let mut is_known_funder = false;
    let mut is_known_infrastructure = false;

    for (n, token) in tokens.iter().enumerate() {
        is_known_funder = false;
        let mut skip_test = false;
        let mut output_line_status = false;
        let raw = token.text.as_str();
        if raw.is_empty() || raw == " " || raw == "\n" {
            continue;
        }
        let text = grobid_core::unicode::normalise_text_and_remove_spaces(raw);
        if text.trim().is_empty() {
            continue;
        }

        let mut features = FeaturesVectorFunding::default();
        features.string = Some(text.clone());

        if !funder_positions.is_empty() {
            if current_funder == funder_positions.len() - 1
                && funder_positions[current_funder].end < n
            {
                skip_test = true;
            }
            if !skip_test {
                for i in current_funder..funder_positions.len() {
                    if funder_positions[i].start <= n && funder_positions[i].end >= n {
                        is_known_funder = true;
                        current_funder = i;
                        break;
                    } else if funder_positions[i].start > n {
                        is_known_funder = false;
                        current_funder = i;
                        break;
                    }
                }
            }
        }

        is_known_infrastructure = false;
        if !infrastructure_positions.is_empty() {
            if current_infrastructure == infrastructure_positions.len() - 1
                && infrastructure_positions[current_infrastructure].end < n
            {
                skip_test = true;
            }
            if !skip_test {
                for i in current_infrastructure..infrastructure_positions.len() {
                    if infrastructure_positions[i].start <= n
                        && infrastructure_positions[i].end >= n
                    {
                        is_known_infrastructure = true;
                        current_infrastructure = i;
                        break;
                    } else if infrastructure_positions[i].start > n {
                        is_known_infrastructure = false;
                        current_infrastructure = i;
                        break;
                    }
                }
            }
        }

        if newline {
            features.line_status = Some("LINESTART".to_string());
            output_line_status = true;
        }

        features.punct_type = Some(
            if matches!(text.as_str(), "(" | "[") {
                "OPENBRACKET"
            } else if matches!(text.as_str(), ")" | "]") {
                "ENDBRACKET"
            } else if text == "." {
                "DOT"
            } else if text == "," {
                "COMMA"
            } else if text == "-" {
                "HYPHEN"
            } else if matches!(text.as_str(), "\"" | "'" | "`") {
                "QUOTE"
            } else if factory.is_punct(&text) {
                "PUNCT"
            } else {
                "NOPUNCT"
            }
            .to_string(),
        );

        if n == 0 {
            if !output_line_status {
                features.line_status = Some("LINESTART".to_string());
                output_line_status = true;
            }
        } else if n == tokens.len() - 1 {
            if !output_line_status {
                features.line_status = Some("LINEEND".to_string());
                output_line_status = true;
            }
        } else {
            let mut i = 1;
            let mut end_line = false;
            while tokens.len() > n + i && !end_line {
                let next = tokens[n + i].text.as_str();
                if next == "\n" || next == "@newline" {
                    end_line = true;
                    if !output_line_status {
                        features.line_status = Some("LINEEND".to_string());
                        output_line_status = true;
                    }
                } else {
                    break;
                }
                i += 1;
            }
        }

        newline = false;
        if !output_line_status {
            features.line_status = Some("LINEIN".to_string());
        }

        features.single_char = text.chars().count() == 1;
        features.capitalisation = Some(
            if factory.test_all_capital(&text) {
                "ALLCAP"
            } else if text.chars().next().map(char::is_uppercase).unwrap_or(false) {
                "INITCAP"
            } else {
                "NOCAPS"
            }
            .to_string(),
        );
        features.digit = if factory.test_number(&text) {
            "ALLDIGIT"
        } else if factory.test_digit(&text) {
            "CONTAINSDIGITS"
        } else {
            "NODIGIT"
        }
        .to_string();
        features.known_funder = is_known_funder;
        features.known_infrastructure = is_known_infrastructure;
        if let Some(tags) = tags {
            if tags.len() == tokens.len() {
                features.label = tags.get(n).cloned();
            }
        }
        if let Some(vector) = features.print_vector() {
            result.push_str(&vector);
        }
    }
    result
}

/// `FeaturesVectorReference` — 27-28 columns; the label is only emitted when known,
/// and then it carries the line break.
#[derive(Debug, Clone, Default)]
pub struct FeaturesVectorReference {
    pub string: Option<String>,
    pub label: Option<String>,
    pub capitalisation: Option<String>,
    pub digit: String,
    pub single_char: bool,
    pub proper_name: bool,
    pub common_name: bool,
    pub first_name: bool,
    pub location_name: bool,
    pub year: bool,
    pub month: bool,
    pub http: bool,
    pub punct_type: Option<String>,
    pub is_known_journal_title: bool,
    pub is_known_abbrev_journal_title: bool,
    pub is_known_conference_title: bool,
    pub is_known_publisher: bool,
    pub is_country_code: bool,
    pub is_kind_code: bool,
    pub relative_document_position: i32,
}

impl FeaturesVectorReference {
    pub fn print_vector(&self) -> Option<String> {
        let string = self.string.as_deref()?;
        if string.is_empty() {
            return None;
        }
        let mut res = String::new();
        push_affixes(&mut res, string);
        if self.digit == "ALLDIGIT" {
            res.push_str(" NOCAPS");
        } else {
            res.push(' ');
            res.push_str(self.capitalisation.as_deref().unwrap_or(""));
        }
        res.push(' ');
        res.push_str(&self.digit);
        push_flag(&mut res, self.single_char);
        push_flag(&mut res, self.proper_name);
        push_flag(&mut res, self.common_name);
        push_flag(&mut res, self.first_name);
        push_flag(&mut res, self.location_name);
        push_flag(&mut res, self.year);
        push_flag(&mut res, self.month);
        push_flag(&mut res, self.http);
        push_flag(
            &mut res,
            self.is_known_journal_title || self.is_known_abbrev_journal_title,
        );
        push_flag(&mut res, self.is_known_conference_title);
        push_flag(&mut res, self.is_known_publisher);
        push_flag(&mut res, self.is_country_code);
        push_flag(&mut res, self.is_kind_code);
        res.push(' ');
        res.push_str(self.punct_type.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(&utf16_len(string).to_string());
        res.push(' ');
        res.push_str(&self.relative_document_position.to_string());
        if let Some(label) = &self.label {
            res.push(' ');
            res.push_str(label);
            res.push('\n');
        }
        Some(res)
    }
}


/// `FeaturesVectorMonograph` has the same column layout as the segmentation
/// vector; Java duplicates the code, we delegate instead.
#[derive(Debug, Clone, Default)]
pub struct FeaturesVectorMonograph {
    pub inner: FeaturesVectorSegmentation,
}

impl FeaturesVectorMonograph {
    pub fn print_vector(&self) -> Option<String> {
        self.inner.print_vector()
    }
}

/// `FeaturesVectorChemicalEntity` — 21 columns.
#[derive(Debug, Clone, Default)]
pub struct FeaturesVectorChemicalEntity {
    pub string: Option<String>,
    pub label: Option<String>,
    pub capitalisation: Option<String>,
    pub digit: String,
    pub single_char: bool,
    pub proper_name: bool,
    pub common_name: bool,
    pub first_name: bool,
    pub punct_type: Option<String>,
    pub is_known_chemical_token: bool,
    pub is_known_chemical_name_token: bool,
    pub relative_document_position: i32,
}

impl FeaturesVectorChemicalEntity {
    pub fn print_vector(&self) -> Option<String> {
        let string = self.string.as_deref()?;
        if string.is_empty() {
            return None;
        }
        let mut res = String::new();
        push_affixes(&mut res, string);
        if self.digit == "ALLDIGIT" {
            res.push_str(" NOCAPS");
        } else {
            res.push(' ');
            res.push_str(self.capitalisation.as_deref().unwrap_or(""));
        }
        res.push(' ');
        res.push_str(&self.digit);
        push_flag(&mut res, self.single_char);
        push_flag(&mut res, self.proper_name);
        push_flag(&mut res, self.common_name);
        push_flag(&mut res, self.is_known_chemical_token);
        push_flag(&mut res, self.is_known_chemical_name_token);
        res.push(' ');
        res.push_str(self.punct_type.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(&utf16_len(string).to_string());
        res.push(' ');
        res.push_str(&self.relative_document_position.to_string());
        res.push(' ');
        res.push_str(self.label.as_deref().unwrap_or("0"));
        res.push('\n');
        Some(res)
    }
}

/// `FeaturesVectorFigure` — 30 columns, no label.
#[derive(Debug, Clone, Default)]
pub struct FeaturesVectorFigure {
    pub string: Option<String>,
    pub block_status: Option<String>,
    pub line_status: Option<String>,
    pub font_status: Option<String>,
    pub font_size: Option<String>,
    pub page_status: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub capitalisation: Option<String>,
    pub digit: String,
    pub single_char: bool,
    pub proper_name: bool,
    pub common_name: bool,
    pub first_name: bool,
    pub year: bool,
    pub month: bool,
    pub email: bool,
    pub http: bool,
    pub punct_type: Option<String>,
    pub relative_document_position: i32,
    pub relative_page_position: i32,
    pub bitmap_around: bool,
    pub vector_around: bool,
    pub closest_graphic_height: i32,
    pub closest_graphic_width: i32,
    pub closest_graphic_surface: i32,
}

impl FeaturesVectorFigure {
    pub fn print_vector(&self) -> Option<String> {
        let string = self.string.as_deref()?;
        if string.is_empty() {
            return None;
        }
        let mut res = String::new();
        push_affixes(&mut res, string);
        res.push(' ');
        res.push_str(self.block_status.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.line_status.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.page_status.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.font_status.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.font_size.as_deref().unwrap_or(""));
        push_flag(&mut res, self.bold);
        push_flag(&mut res, self.italic);
        if self.digit == "ALLDIGIT" {
            res.push_str(" NOCAPS");
        } else {
            res.push(' ');
            res.push_str(self.capitalisation.as_deref().unwrap_or(""));
        }
        res.push(' ');
        res.push_str(&self.digit);
        push_flag(&mut res, self.single_char);
        push_flag(&mut res, self.proper_name);
        push_flag(&mut res, self.common_name);
        push_flag(&mut res, self.first_name);
        push_flag(&mut res, self.year);
        push_flag(&mut res, self.month);
        push_flag(&mut res, self.email);
        push_flag(&mut res, self.http);
        res.push(' ');
        res.push_str(self.punct_type.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(&self.relative_document_position.to_string());
        res.push(' ');
        res.push_str(&self.relative_page_position.to_string());
        push_flag(&mut res, self.bitmap_around);
        push_flag(&mut res, self.vector_around);
        res.push('\n');
        Some(res)
    }
}

/// `FeaturesVectorFulltext` — 27 columns, no label.
#[derive(Debug, Clone, Default)]
pub struct FeaturesVectorFulltext {
    pub string: Option<String>,
    pub block_status: Option<String>,
    pub line_status: Option<String>,
    pub alignment_status: Option<String>,
    pub font_status: Option<String>,
    pub font_size: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub capitalisation: Option<String>,
    pub digit: String,
    pub single_char: bool,
    pub punct_type: Option<String>,
    pub relative_document_position: i32,
    pub relative_page_position: i32,
    pub bitmap_around: bool,
    pub vector_around: bool,
    pub callout_type: Option<String>,
    pub callout_known: bool,
    pub superscript: bool,
}

impl FeaturesVectorFulltext {
    pub fn print_vector(&self) -> Option<String> {
        let string = self.string.as_deref()?;
        if string.is_empty() {
            return None;
        }
        let mut res = String::new();
        push_affixes(&mut res, string);
        res.push(' ');
        res.push_str(self.block_status.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.line_status.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.alignment_status.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.font_status.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.font_size.as_deref().unwrap_or(""));
        push_flag(&mut res, self.bold);
        push_flag(&mut res, self.italic);
        if self.digit == "ALLDIGIT" {
            res.push_str(" NOCAPS");
        } else {
            res.push(' ');
            res.push_str(self.capitalisation.as_deref().unwrap_or(""));
        }
        res.push(' ');
        res.push_str(&self.digit);
        push_flag(&mut res, self.single_char);
        res.push(' ');
        res.push_str(self.punct_type.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(&self.relative_document_position.to_string());
        res.push(' ');
        res.push_str(&self.relative_page_position.to_string());
        push_flag(&mut res, self.bitmap_around);
        res.push(' ');
        res.push_str(self.callout_type.as_deref().unwrap_or("UNKNOWN"));
        push_flag(&mut res, self.callout_known);
        push_flag(&mut res, self.superscript);
        res.push('\n');
        Some(res)
    }
}

/// `FeaturesVectorReferenceSegmenter` — 28 columns.
#[derive(Debug, Clone, Default)]
pub struct FeaturesVectorReferenceSegmenter {
    pub string: Option<String>,
    pub label: Option<String>,
    pub block_status: Option<String>,
    pub line_status: Option<String>,
    pub alignment_status: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub rotation: bool,
    pub capitalisation: Option<String>,
    pub digit: String,
    pub single_char: bool,
    pub contain_dash: bool,
    pub proper_name: bool,
    pub common_name: bool,
    pub first_name: bool,
    pub location_name: bool,
    pub year: bool,
    pub month: bool,
    pub email: bool,
    pub http: bool,
    pub punct_type: Option<String>,
    pub relative_position: i32,
    pub line_length: i32,
    pub punctuation_profile: Option<String>,
}

impl FeaturesVectorReferenceSegmenter {
    pub fn print_vector(&self) -> Option<String> {
        let string = self.string.as_deref()?;
        if string.is_empty() {
            return None;
        }
        let mut res = String::new();
        push_affixes(&mut res, string);
        res.push(' ');
        res.push_str(self.line_status.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(self.alignment_status.as_deref().unwrap_or(""));
        if self.digit == "ALLDIGIT" {
            res.push_str(" NOCAPS");
        } else {
            res.push(' ');
            res.push_str(self.capitalisation.as_deref().unwrap_or(""));
        }
        res.push(' ');
        res.push_str(&self.digit);
        push_flag(&mut res, self.single_char);
        push_flag(&mut res, self.proper_name);
        push_flag(&mut res, self.common_name);
        push_flag(&mut res, self.first_name);
        push_flag(&mut res, self.location_name);
        push_flag(&mut res, self.year);
        push_flag(&mut res, self.month);
        push_flag(&mut res, self.http);
        res.push(' ');
        res.push_str(self.punct_type.as_deref().unwrap_or(""));
        res.push(' ');
        res.push_str(&self.relative_position.to_string());
        res.push(' ');
        res.push_str(&self.line_length.to_string());
        res.push(' ');
        res.push_str(self.block_status.as_deref().unwrap_or(""));
        match self.punctuation_profile.as_deref() {
            Some(profile) if !profile.is_empty() => {
                res.push(' ');
                res.push_str(&profile.chars().count().min(10).to_string());
            }
            _ => res.push_str(" no"),
        }
        res.push(' ');
        res.push_str(self.label.as_deref().unwrap_or("0"));
        res.push('\n');
        Some(res)
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    fn columns(vector: Option<String>) -> usize {
        vector.unwrap().trim_end().split(' ').count()
    }

    fn base_name() -> FeaturesVectorName {
        FeaturesVectorName {
            string: Some("Smith".into()),
            digit: "NODIGIT".into(),
            ..Default::default()
        }
    }

    #[test]
    fn every_vector_matches_the_java_column_count() {
        assert_eq!(columns(base_name().print_vector()), 21);

        let affil = FeaturesVectorAffiliationAddress {
            string: Some("University".into()),
            digit: "NODIGIT".into(),
            ..Default::default()
        };
        assert_eq!(columns(affil.print_vector()), 22);

        let citation = FeaturesVectorCitation {
            string: Some("Nature".into()),
            digit: "NODIGIT".into(),
            ..Default::default()
        };
        assert_eq!(columns(citation.print_vector()), 30);

        let funding = FeaturesVectorFunding {
            string: Some("NIH".into()),
            digit: "NODIGIT".into(),
            ..Default::default()
        };
        assert_eq!(columns(funding.print_vector()), 18);

        let reference = FeaturesVectorReference {
            string: Some("Nature".into()),
            digit: "NODIGIT".into(),
            label: Some("<ref>".into()),
            ..Default::default()
        };
        assert_eq!(columns(reference.print_vector()), 29);
        // without a label Java emits no trailing field and no newline at all
        let mut unlabelled = reference.clone();
        unlabelled.label = None;
        assert_eq!(columns(unlabelled.print_vector()), 28);

        let chemical = FeaturesVectorChemicalEntity {
            string: Some("H2O".into()),
            digit: "CONTAINDIGITS".into(),
            ..Default::default()
        };
        assert_eq!(columns(chemical.print_vector()), 21);

        let figure = FeaturesVectorFigure {
            string: Some("Figure".into()),
            digit: "NODIGIT".into(),
            ..Default::default()
        };
        assert_eq!(columns(figure.print_vector()), 32);

        let fulltext = FeaturesVectorFulltext {
            string: Some("text".into()),
            digit: "NODIGIT".into(),
            ..Default::default()
        };
        assert_eq!(columns(fulltext.print_vector()), 27);

        let segmenter = FeaturesVectorReferenceSegmenter {
            string: Some("[1]".into()),
            digit: "CONTAINDIGITS".into(),
            ..Default::default()
        };
        assert_eq!(columns(segmenter.print_vector()), 28);
    }
}

/// `FeaturesVectorName.addFeaturesName`
pub fn add_features_name(
    tokens: &[grobid_core::layout::LayoutToken],
    labels: Option<&[String]>,
    title_positions: &[grobid_core::lexicon::OffsetPosition],
    suffix_positions: &[grobid_core::lexicon::OffsetPosition],
    lexicon: &Lexicon,
) -> String {
    let factory = crate::features::FeatureFactory::new(lexicon);
    let mut header = String::new();
    let mut newline = true;
    let mut current_title_position = 0usize;
    let mut current_suffix_position = 0usize;

    for (n, token) in tokens.iter().enumerate() {
        let mut is_title_token = false;
        let mut is_suffix_token = false;
        let mut skip_test;

        let text = token.t();
        if text == " " {
            continue;
        }
        newline = false;
        if text == "\n" {
            newline = true;
            continue;
        }
        let text = grobid_core::unicode::normalise_text_and_remove_spaces(text);
        if text.trim().is_empty() {
            continue;
        }

        if !title_positions.is_empty() {
            if current_title_position == title_positions.len() - 1
                && title_positions[current_title_position].end < n
            {
                skip_test = true;
            } else {
                skip_test = false;
            }
            if !skip_test {
                for i in current_title_position..title_positions.len() {
                    if title_positions[i].start <= n && title_positions[i].end >= n {
                        is_title_token = true;
                        current_title_position = i;
                        break;
                    } else if title_positions[i].start > n {
                        is_title_token = false;
                        current_title_position = i;
                        break;
                    }
                }
            }
        }

        skip_test = false;
        if !suffix_positions.is_empty() {
            if current_suffix_position == suffix_positions.len() - 1
                && suffix_positions[current_suffix_position].end < n
            {
                skip_test = true;
            } else {
                skip_test = false;
            }
            if !skip_test {
                for i in current_suffix_position..suffix_positions.len() {
                    if suffix_positions[i].start <= n && suffix_positions[i].end >= n {
                        is_suffix_token = true;
                        current_suffix_position = i;
                        break;
                    } else if suffix_positions[i].start > n {
                        is_suffix_token = false;
                        current_suffix_position = i;
                        break;
                    }
                }
            }
        }

        let tag = labels
            .and_then(|labels| labels.get(n))
            .cloned();

        if grobid_core::unicode::filter_line(&text) {
            continue;
        }

        let mut features = FeaturesVectorName::default();
        features.string = Some(text.clone());
        let mut output_line_status = false;
        if newline {
            features.line_status = Some("LINESTART".to_string());
            output_line_status = true;
        }

        if factory.is_punct(&text) {
            features.punct_type = Some("PUNCT".to_string());
        }
        match text.as_str() {
            "(" | "[" => features.punct_type = Some("OPENBRACKET".to_string()),
            ")" | "]" => features.punct_type = Some("ENDBRACKET".to_string()),
            "." => features.punct_type = Some("DOT".to_string()),
            "," => features.punct_type = Some("COMMA".to_string()),
            "-" => features.punct_type = Some("HYPHEN".to_string()),
            "\"" | "'" | "`" => features.punct_type = Some("QUOTE".to_string()),
            _ => {}
        }

        if n == 0 {
            if !output_line_status {
                features.line_status = Some("LINESTART".to_string());
                output_line_status = true;
            }
        } else if tokens.len() == n + 1 {
            if !output_line_status {
                features.line_status = Some("LINEEND".to_string());
                output_line_status = true;
            }
        } else {
            let mut i = 1usize;
            let mut endloop = false;
            while tokens.len() > n + i && !endloop {
                let new_line = tokens[n + i].t();
                if new_line == "\n" {
                    if !output_line_status {
                        features.line_status = Some("LINEEND".to_string());
                        output_line_status = true;
                    }
                    endloop = true;
                } else if new_line != " " {
                    endloop = true;
                }
                i += 1;
            }
        }

        if !output_line_status {
            features.line_status = Some("LINEIN".to_string());
        }

        if text.chars().count() == 1 {
            features.single_char = true;
        }
        if text.chars().next().map(grobid_core::unicode::is_upper).unwrap_or(false) {
            features.capitalisation = Some("INITCAP".to_string());
        }
        if factory.test_all_capital(&text) {
            features.capitalisation = Some("ALLCAP".to_string());
        }
        if features.capitalisation.is_none() {
            features.capitalisation = Some("NOCAPS".to_string());
        }
        if factory.test_digit(&text) {
            features.digit = "CONTAINSDIGITS".to_string();
        }
        if factory.test_common(&text) {
            features.common_name = true;
        }
        let lower = text.to_lowercase();
        if lexicon.in_first_names(&lower) {
            features.first_name = true;
        }
        if lexicon.in_last_names(&lower) {
            features.last_name = true;
        }
        if factory.is_all_digits(&text) {
            features.digit = "ALLDIGIT".to_string();
        }
        if features.digit.is_empty() {
            features.digit = "NODIGIT".to_string();
        }
        if features.punct_type.is_none() {
            features.punct_type = Some("NOPUNCT".to_string());
        }
        if is_title_token {
            features.is_known_title = true;
        }
        if is_suffix_token {
            features.is_known_suffix = true;
        }
        features.label = tag;
        if let Some(vector) = features.print_vector() {
            header.push_str(&vector);
        }
    }

    header
}
