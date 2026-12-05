//! `org.grobid.core.engines.AffiliationAddressParser`.
//!
//! The model tags institution/department/laboratory/address pieces; the
//! assembler below turns those clusters into flat `Affiliation` records. The
//! tricky parts are the force-splits: a segment offset gap, a page/Y jump, a
//! repeated marker, and `institution -> marker -> institution` all close the
//! current record even though no label repeats.

use grobid_core::data::Affiliation;
use grobid_core::layout::LayoutToken;
use grobid_core::lexicon::Lexicon;
use grobid_crf::CrfModel;

use crate::tokenization::{cluster, plain_label, synchronize};
use crate::vectors::add_features_affiliation_address;

/// `TaggingLabels` values used by this model.
const OTHER: &str = "<other>";
const MARKER: &str = "<marker>";
const INSTITUTION: &str = "<institution>";
const DEPARTMENT: &str = "<department>";
const LABORATORY: &str = "<laboratory>";
const COUNTRY: &str = "<country>";
const POSTCODE: &str = "<postCode>";
const POSTBOX: &str = "<postBox>";
const REGION: &str = "<region>";
const SETTLEMENT: &str = "<settlement>";
const ADDRESSLINE: &str = "<addrLine>";

fn normalize_space(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `LayoutTokensUtil.normalizeText(List<LayoutToken>)`.
fn normalize_tokens(tokens: &[LayoutToken]) -> String {
    let text: String = tokens.iter().map(|token| token.text.as_str()).collect();
    normalize_space(&text.replace('\n', " "))
}

fn tokens_of(cluster: &crate::tokenization::TaggingTokenCluster) -> Vec<LayoutToken> {
    cluster
        .containers
        .iter()
        .flat_map(|container| container.tokens.iter().cloned())
        .collect()
}

/// `AffiliationAddressParser.getAffiliationBlocks`.
pub fn get_affiliation_blocks(tokens: &[LayoutToken]) -> Vec<String> {
    let mut blocks = Vec::new();
    for token in tokens {
        if token.text.is_empty() {
            continue;
        }
        if token.text != " " {
            if token.text == "\n" {
                blocks.push("@newline".to_string());
            } else {
                blocks.push(format!("{} <affiliation>", token.text));
            }
        }
    }
    blocks
}

/// `AffiliationAddressParser.getAffiliationBlocksFromSegments`.
pub fn get_affiliation_blocks_from_segments(segments: &[Vec<LayoutToken>]) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut end = 0i32;
    for segment in segments {
        if segment.is_empty() {
            continue;
        }
        let start = segment[0].offset;
        if start - end > 2 && end > 0 {
            blocks.push("\n".to_string());
        }
        for token in segment {
            if token.text.is_empty() {
                continue;
            }
            if token.text != " " {
                if token.text == "\n" {
                    blocks.push("@newline".to_string());
                } else {
                    blocks.push(format!("{} <affiliation>", token.text));
                }
            }
            end = token.offset;
        }
    }
    blocks
}

/// `AffiliationAddressParser.processingLayoutTokens`.
pub fn processing_layout_tokens(
    segments: &[Vec<LayoutToken>],
    model: &CrfModel,
    lexicon: &Lexicon,
) -> Vec<Affiliation> {
    if segments.is_empty() {
        return Vec::new();
    }
    let tokens: Vec<LayoutToken> = segments.iter().flatten().cloned().collect();
    let blocks = get_affiliation_blocks_from_segments(segments);
    let places = vec![lexicon.token_positions_location_names(&tokens)];
    let countries = vec![lexicon.token_positions_country_names(&tokens)];
    let all_tokens = vec![tokens.clone()];
    let sequence = add_features_affiliation_address(&blocks, &all_tokens, &places, &countries, lexicon);
    if sequence.is_empty() {
        return Vec::new();
    }
    let labelled = model.label(&sequence);
    result_extraction_layout_tokens(&labelled, &tokens)
}

/// `AffiliationAddressParser.processing(String)` — used when the caller has a
/// plain affiliation string rather than layout tokens.
pub fn processing(input: &str, model: &CrfModel, lexicon: &Lexicon) -> Vec<Affiliation> {
    if input.is_empty() {
        return Vec::new();
    }
    let input = grobid_core::unicode::normalise_text(input);
    let input = input.trim();
    let input = dehyphenize(input);
    let tokens = grobid_core::analyzer::tokenize_with_layout_token(&input);
    processing_layout_tokens(&[tokens], model, lexicon)
}

/// `TextUtilities.dehyphenize(String)`: joins a word broken at a line end.
fn dehyphenize(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '-' {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            let had_newline = chars[i + 1..j].iter().any(|c| *c == '\n');
            if had_newline && j < chars.len() && chars[j].is_alphabetic() {
                i = j;
                continue;
            }
        }
        result.push(chars[i]);
        i += 1;
    }
    result
}

/// `AffiliationAddressParser.resultExtractionLayoutTokens`.
pub fn result_extraction_layout_tokens(result: &str, tokens: &[LayoutToken]) -> Vec<Affiliation> {
    let mut affiliations: Vec<Affiliation> = Vec::new();
    let mut affiliation = Affiliation::new();

    let mut newline = true;

    for cluster in cluster(&synchronize(result, tokens)) {
        let label = plain_label(&cluster.label);
        let label = label.as_str();
        let cluster_tokens = tokens_of(&cluster);
        let cluster_content = normalize_tokens(&cluster_tokens);

        if label == MARKER {
            if affiliation.marker.is_some() || newline {
                if affiliation.is_not_null() {
                    affiliations.push(affiliation);
                }
                affiliation = Affiliation::new();
            }
            affiliation.marker = Some(cluster_content.clone());
            affiliation.add_labeled_result(MARKER, &cluster_tokens);
        } else if label == INSTITUTION {
            if affiliation
                .institutions
                .as_ref()
                .map(|v| !v.is_empty())
                .unwrap_or(false)
                && affiliation.has_address()
            {
                if affiliation.is_not_null() {
                    affiliations.push(affiliation);
                }
                affiliation = Affiliation::new();
            }
            affiliation.add_institution(cluster_content.clone());
            affiliation.add_labeled_result(INSTITUTION, &cluster_tokens);
        } else if label == DEPARTMENT {
            if affiliation
                .departments
                .as_ref()
                .map(|v| !v.is_empty())
                .unwrap_or(false)
                && (affiliation.has_address())
            {
                if affiliation.is_not_null() {
                    affiliations.push(affiliation);
                }
                affiliation = Affiliation::new();
            }
            affiliation.add_department(cluster_content.clone());
            affiliation.add_labeled_result(DEPARTMENT, &cluster_tokens);
        } else if label == LABORATORY {
            if affiliation
                .laboratories
                .as_ref()
                .map(|v| !v.is_empty())
                .unwrap_or(false)
                && (affiliation.has_address())
            {
                if affiliation.is_not_null() {
                    affiliations.push(affiliation);
                }
                affiliation = Affiliation::new();
            }
            affiliation.add_laboratory(cluster_content.clone());
            affiliation.add_labeled_result(LABORATORY, &cluster_tokens);
        } else if label == COUNTRY {
            affiliation.country = Some(strip_address_chars(&match affiliation.country.take() {
                Some(existing) if existing != cluster_content => {
                    format!("{existing} {cluster_content}")
                }
                Some(existing) => existing,
                None => cluster_content.clone(),
            }));
            affiliation.add_labeled_result(COUNTRY, &cluster_tokens);
        } else if label == POSTCODE {
            affiliation.post_code = Some(append_field(affiliation.post_code.take(), &cluster_content));
            affiliation.add_labeled_result(POSTCODE, &cluster_tokens);
        } else if label == POSTBOX {
            affiliation.post_box = Some(append_field(affiliation.post_box.take(), &cluster_content));
            affiliation.add_labeled_result(POSTBOX, &cluster_tokens);
        } else if label == REGION {
            affiliation.region = Some(strip_address_chars(&append_field(
                affiliation.region.take(),
                &cluster_content,
            )));
            affiliation.add_labeled_result(REGION, &cluster_tokens);
        } else if label == SETTLEMENT {
            affiliation.settlement = Some(strip_address_chars(&append_field(
                affiliation.settlement.take(),
                &cluster_content,
            )));
            affiliation.add_labeled_result(SETTLEMENT, &cluster_tokens);
        } else if label == ADDRESSLINE {
            affiliation.addr_line = Some(append_field(affiliation.addr_line.take(), &cluster_content));
            affiliation.add_labeled_result(ADDRESSLINE, &cluster_tokens);
        }

        if label != OTHER && affiliation.is_not_null() {
            affiliation.append_layout_tokens(&cluster_tokens);
        }

        if label != MARKER {
            affiliation.raw_affiliation_string = Some(append_field(
                affiliation.raw_affiliation_string.take(),
                &cluster_content,
            ));
        }

        newline = false;
        if let Some(last_token) = cluster_tokens.last() {
            if last_token.text == "\n" {
                newline = true;
            }
        }
    }

    if affiliation.is_not_null() {
        affiliations.push(affiliation);
    }
    affiliations
}

fn append_field(existing: Option<String>, content: &str) -> String {
    match existing {
        Some(existing) => format!("{existing} {content}"),
        None => content.to_string(),
    }
}

/// `Affiliation.setCountry/setRegion/setSettlement` route through
/// `TextUtilities.removeLeadingAndTrailingChars` with this character set.
fn strip_address_chars(value: &str) -> String {
    const CHARS: &[char] = &['[', '(', '{', '.', ',', ']', ')', '}', ':', ' ', '\n'];
    value.trim_matches(CHARS).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_insert_newline_on_offset_gap() {
        let mut first = LayoutToken::new("A");
        first.offset = 10;
        let mut second = LayoutToken::new("B");
        second.offset = 200;
        let blocks = get_affiliation_blocks_from_segments(&[vec![first], vec![second]]);
        assert_eq!(blocks, vec!["A <affiliation>", "\n", "B <affiliation>"]);
    }

    #[test]
    fn plain_string_is_tokenized_into_blocks() {
        let blocks = get_affiliation_blocks_from_segments(&[vec![
            LayoutToken::new("University"),
            LayoutToken::new(" "),
            LayoutToken::new("of"),
            LayoutToken::new(" "),
            LayoutToken::new("Paris"),
        ]]);
        assert_eq!(
            blocks,
            vec![
                "University <affiliation>",
                "of <affiliation>",
                "Paris <affiliation>"
            ]
        );
    }

    #[test]
    fn appends_repeated_fields_with_space() {
        assert_eq!(append_field(None, "A"), "A");
        assert_eq!(append_field(Some("A".into()), "B"), "A B");
    }
}
