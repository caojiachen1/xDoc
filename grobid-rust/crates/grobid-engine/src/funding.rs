//! `org.grobid.core.engines.FundingAcknowledgementParser` — the token-level
//! path: 18-column features, CRF labels, entity grouping, acronym inference and
//! the `rs` annotation spans used by the sentence-level TEI assembly.

use grobid_core::data::{
    Affiliation, Funding, FundingAcknowledgmentParse, FundingAnnotation, Funder, Person,
};
use grobid_core::layout::LayoutToken;
use grobid_core::lexicon::Lexicon;
use grobid_crf::CrfModel;

use crate::tokenization::{cluster, plain_label, synchronize};
use crate::vectors::add_features_funding;

const OTHER: &str = "<other>";
const FUNDER_NAME: &str = "<funderName>";
const GRANT_NAME: &str = "<grantName>";
const PERSON: &str = "<person>";
const AFFILIATION: &str = "<affiliation>";
const INSTITUTION: &str = "<institution>";
const INFRASTRUCTURE: &str = "<infrastructure>";
const GRANT_NUMBER: &str = "<grantNumber>";
const PROGRAM_NAME: &str = "<programName>";
const PROJECT_NAME: &str = "<projectName>";

fn normalize_text(text: &str) -> String {
    text.replace('\n', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn content_of(tokens: &[LayoutToken]) -> String {
    let text: String = tokens.iter().map(|t| t.text.as_str()).collect();
    normalize_text(&text)
}

fn tokens_of(cluster: &crate::tokenization::TaggingTokenCluster) -> Vec<LayoutToken> {
    cluster
        .containers
        .iter()
        .flat_map(|container| container.tokens.iter().cloned())
        .collect()
}

/// `TextUtilities.isAllUpperCaseOrDigitOrDot`.
fn is_all_upper_or_digit_or_dot(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_uppercase() || c.is_ascii_digit() || c == '.')
}

/// `TextUtilities.fieldAcronymCandidate`: `(BASE (ACRONYM))`.
fn field_acronym_candidate(tokens: &[LayoutToken]) -> Option<(usize, usize, usize, usize)> {
    if tokens.is_empty() {
        return None;
    }
    let mut open_parenthesis = false;
    let mut position_parenthesis = 0usize;
    let mut acronym: Option<usize> = None;
    let mut acronym_start = 0usize;
    let mut acronym_position: Option<(usize, usize)> = None;
    let mut base_position: Option<(usize, usize)> = None;

    for (i, token) in tokens.iter().enumerate() {
        let text = token.text.as_str();
        if text == "(" {
            open_parenthesis = true;
            position_parenthesis = i;
            acronym = None;
        } else if text == ")" {
            open_parenthesis = false;
        } else if open_parenthesis {
            if is_all_upper_or_digit_or_dot(text) {
                acronym = Some(i);
                acronym_start = i;
            } else {
                acronym = None;
            }
        }

        if acronym.is_some() && !open_parenthesis {
            acronym_position = Some((acronym_start, acronym_start + 1));
            let mut j = position_parenthesis;
            let mut stop = false;
            while j > 0 && !stop {
                j -= 1;
                let candidate = tokens[j].text.as_str();
                if candidate.trim().is_empty()
                    || matches!(candidate, "(" | ")" | "," | ";" | ":" | ".")
                {
                    continue;
                }
                stop = true;
            }
            base_position = Some((0, j + 1));
        }
    }

    match (acronym_position, base_position) {
        (Some((astart, aend)), Some((bstart, bend))) => Some((astart, aend, bstart, bend)),
        _ => None,
    }
}

/// `Funder.inferAcronyms` plus the `Funding` prefix heuristics.
pub fn infer_acronyms(funding: &mut Funding) {
    if let Some(funder) = funding.funder.as_mut() {
        if funder.full_name_layout_tokens.is_empty() {
            return;
        }
        if let Some((astart, aend, bstart, bend)) =
            field_acronym_candidate(&funder.full_name_layout_tokens)
        {
            let mut profile = String::new();
            for token in &funder.full_name_layout_tokens {
                if let Some(first) = token.text.chars().next() {
                    profile.push(first);
                }
            }
            let acronym_string: String = funder.full_name_layout_tokens[astart..aend]
                .iter()
                .map(|t| t.text.as_str())
                .collect();
            let mut profile_index = 0usize;
            let mut valid = true;
            for c in acronym_string.chars() {
                let Some(found) = profile[profile_index..].find(c) else {
                    valid = false;
                    break;
                };
                profile_index += found;
            }
            if valid {
                funder.abbreviated_name = Some(acronym_string);
                funder.abbreviated_name_layout_tokens =
                    funder.full_name_layout_tokens[astart..aend].to_vec();
                funder.full_name = Some(
                    funder.full_name_layout_tokens[bstart..bend]
                        .iter()
                        .map(|t| t.text.as_str())
                        .collect(),
                );
                funder.full_name_layout_tokens =
                    funder.full_name_layout_tokens[bstart..bend].to_vec();
            }
        }

        if funder.abbreviated_name.is_none() {
            if let Some(grant_number) = funding.grant_number.as_deref() {
                for (prefix, full) in Funder::PREFIX_FUNDERS {
                    if grant_number.starts_with(&format!("{prefix}-")) {
                        funder.abbreviated_name = Some(prefix.to_string());
                        funder.abbreviated_name_layout_tokens.clear();
                        funder.full_name = Some(full.to_string());
                        funder.full_name_layout_tokens.clear();
                        break;
                    }
                }
            }
        }

        if funder.abbreviated_name.is_none() {
            if let Some(full_name) = funder.full_name.clone() {
                for (prefix, full) in Funder::PREFIX_FUNDERS {
                    if full_name == prefix {
                        funder.abbreviated_name = Some(prefix.to_string());
                        funder.abbreviated_name_layout_tokens =
                            funder.full_name_layout_tokens.clone();
                        funder.full_name = Some(full.to_string());
                        funder.full_name_layout_tokens.clear();
                        break;
                    }
                }
            }
        }
    }
}

/// `FundingAcknowledgementParser.getExtractionResult`.
pub fn get_extraction_result(
    tokens_paragraph: &[LayoutToken],
    labelling: &str,
) -> (Vec<FundingAnnotation>, FundingAcknowledgmentParse) {
    let mut fundings: Vec<Funding> = Vec::new();
    let mut persons: Vec<Person> = Vec::new();
    let mut affiliations: Vec<Affiliation> = Vec::new();
    let mut institutions: Vec<Affiliation> = Vec::new();
    let mut annotations: Vec<FundingAnnotation> = Vec::new();

    let mut funding = Funding::new();
    let mut person = Person::new();
    let mut affiliation = Affiliation::new();
    let mut institution = Affiliation::new();

    let mut pos_tokenization = 0usize;
    let mut pos_characters = 0usize;

    for cluster in cluster(&synchronize(labelling, tokens_paragraph)) {
        let label = plain_label(&cluster.label);
        let label = label.as_str();
        let tokens = tokens_of(&cluster);
        let content = content_of(&tokens);
        let content_len = content.chars().count();
        if tokens.is_empty() {
            continue;
        }

        if label == OTHER {
            pos_tokenization += tokens.len();
            pos_characters += content_len;
            continue;
        }

        let mut end_tokenization = pos_tokenization + tokens.len();
        if tokens.last().map(|t| t.text == " ").unwrap_or(false) {
            end_tokenization -= 1;
        }
        let mut end_characters = pos_characters + content.chars().count();
        if tokens.last().map(|t| t.text == " ").unwrap_or(false) {
            end_characters -= 1;
        }

        match label {
            FUNDER_NAME => {
                if funding.funder.is_none() {
                    funding.funder = Some(Funder::new());
                }
                if funding
                    .funder
                    .as_ref()
                    .and_then(|f| f.full_name.as_deref())
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
                    && funding.is_valid()
                {
                    fundings.push(funding);
                    funding = Funding::new();
                    funding.funder = Some(Funder::new());
                }
                let funder = funding.funder.as_mut().unwrap();
                funder.full_name = Some(content.clone());
                funder.full_name_layout_tokens.extend_from_slice(&tokens);
                funder.add_layout_tokens(&tokens);
                funding.add_layout_tokens(&tokens);
                annotations.push(FundingAnnotation {
                    kind: "funder".to_string(),
                    subtype: None,
                    text: content,
                    start: pos_tokenization,
                    end: end_tokenization,
                });
            }
            GRANT_NAME => {
                if funding
                    .grant_name
                    .as_deref()
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
                    && funding.is_valid()
                {
                    fundings.push(funding);
                    funding = Funding::new();
                }
                funding.grant_name = Some(content.clone());
                funding.grant_name_layout_tokens.extend_from_slice(&tokens);
                funding.add_layout_tokens(&tokens);
                annotations.push(FundingAnnotation {
                    kind: "grantName".to_string(),
                    subtype: None,
                    text: content,
                    start: pos_tokenization,
                    end: end_tokenization,
                });
            }
            PERSON => {
                if person
                    .raw_name
                    .as_deref()
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
                    && person.is_valid()
                {
                    persons.push(person);
                    person = Person::new();
                }
                person.raw_name = Some(content.clone());
                person.layout_tokens.extend_from_slice(&tokens);
                annotations.push(FundingAnnotation {
                    kind: "person".to_string(),
                    subtype: None,
                    text: content,
                    start: pos_tokenization,
                    end: end_tokenization,
                });
            }
            AFFILIATION => {
                if affiliation
                    .affiliation_string
                    .as_deref()
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
                    && affiliation.is_not_null()
                {
                    affiliations.push(affiliation);
                    affiliation = Affiliation::new();
                }
                affiliation.raw_affiliation_string = Some(content.clone());
                affiliation.layout_tokens.extend_from_slice(&tokens);
                annotations.push(FundingAnnotation {
                    kind: "affiliation".to_string(),
                    subtype: None,
                    text: content,
                    start: pos_tokenization,
                    end: end_tokenization,
                });
            }
            INSTITUTION | INFRASTRUCTURE => {
                if institution
                    .affiliation_string
                    .as_deref()
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
                {
                    institutions.push(institution);
                    institution = Affiliation::new();
                }
                institution.affiliation_string = Some(content.clone());
                institution.layout_tokens.extend_from_slice(&tokens);
                if label == INFRASTRUCTURE {
                    institution.is_infrastructure = true;
                }
                annotations.push(FundingAnnotation {
                    kind: "institution".to_string(),
                    subtype: (label == INFRASTRUCTURE).then(|| "infrastructure".to_string()),
                    text: content,
                    start: pos_tokenization,
                    end: end_tokenization,
                });
            }
            GRANT_NUMBER => {
                let previous = if funding
                    .grant_number
                    .as_deref()
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
                    && funding.is_valid()
                {
                    let previous = funding.clone();
                    fundings.push(funding);
                    funding = Funding::new();
                    Some(previous)
                } else {
                    None
                };
                funding.set_grant_number(Some(content.clone()));
                funding.grant_number_layout_tokens.extend_from_slice(&tokens);
                funding.add_layout_tokens(&tokens);
                if let Some(previous) = previous {
                    if previous.grant_number.is_some()
                        && content.chars().count()
                            == previous.grant_number.as_deref().unwrap_or("").chars().count()
                    {
                        funding.funder = previous.funder;
                    }
                }
                annotations.push(FundingAnnotation {
                    kind: "grantNumber".to_string(),
                    subtype: None,
                    text: content,
                    start: pos_tokenization,
                    end: end_tokenization,
                });
            }
            PROGRAM_NAME => {
                if funding
                    .program_full_name
                    .as_deref()
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
                    && funding.is_valid()
                {
                    fundings.push(funding);
                    funding = Funding::new();
                }
                funding.program_full_name = Some(content.clone());
                funding.program_full_name_layout_tokens.extend_from_slice(&tokens);
                funding.add_layout_tokens(&tokens);
                annotations.push(FundingAnnotation {
                    kind: "programName".to_string(),
                    subtype: None,
                    text: content,
                    start: pos_tokenization,
                    end: end_tokenization,
                });
            }
            PROJECT_NAME => {
                if funding
                    .project_full_name
                    .as_deref()
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
                    && funding.is_valid()
                {
                    fundings.push(funding);
                    funding = Funding::new();
                }
                funding.project_full_name = Some(content.clone());
                funding.project_full_name_layout_tokens.extend_from_slice(&tokens);
                funding.add_layout_tokens(&tokens);
                annotations.push(FundingAnnotation {
                    kind: "projectName".to_string(),
                    subtype: None,
                    text: content,
                    start: pos_tokenization,
                    end: end_tokenization,
                });
            }
            _ => {}
        }

        pos_tokenization += tokens.len();
        pos_characters += content_len;
    }

    if person.is_valid() {
        persons.push(person);
    }
    if funding.is_valid() {
        fundings.push(funding);
    }
    if institution.is_not_null() {
        institutions.push(institution);
    }
    if affiliation.is_not_null() {
        affiliations.push(affiliation);
    }
    if !institutions.is_empty() {
        affiliations.extend(institutions);
    }
    for funding in &mut fundings {
        infer_acronyms(funding);
    }

    (
        annotations,
        FundingAcknowledgmentParse {
            fundings,
            persons,
            affiliations,
        },
    )
}

/// `FundingAcknowledgementParser.processing(List<LayoutToken>)`.
pub fn processing_tokens(
    tokens: &[LayoutToken],
    model: &CrfModel,
    lexicon: &Lexicon,
) -> Option<(Vec<FundingAnnotation>, FundingAcknowledgmentParse)> {
    if tokens.is_empty() {
        return None;
    }
    let features = add_features_funding(tokens, None, lexicon);
    if features.is_empty() {
        return None;
    }
    let labelled = model.label(&features);
    Some(get_extraction_result(tokens, &labelled))
}

/// `FundingAcknowledgementParser.processing(String)`, the raw-text convenience
/// path (paragraph assembly and sentence segmentation live in the document
/// layer).
pub fn processing_string(
    text: &str,
    model: &CrfModel,
    lexicon: &Lexicon,
) -> Option<(Vec<FundingAnnotation>, FundingAcknowledgmentParse)> {
    let text = grobid_core::unicode::normalise_text(text);
    let tokens = grobid_core::analyzer::tokenize_with_layout_token(&text);
    processing_tokens(&tokens, model, lexicon)
}
