//! `org.grobid.core.engines.CitationParser` — feature assembly and result
//! extraction for one raw reference string.
//!
//! The model tags title/author/date/journal/volume/pages and the rest; the
//! assembler below maps each cluster to the flat `BiblioItem` fields. Online
//! consolidation is a separate concern and stays in the Java-side caller.

use grobid_core::data::BiblioItem;
use grobid_core::layout::LayoutToken;
use grobid_core::lexicon::Lexicon;
use grobid_crf::CrfModel;

use crate::tokenization::{cluster, plain_label, synchronize};
use crate::vectors::add_features_citation;

const TITLE: &str = "<title>";
const AUTHOR: &str = "<author>";
const TECH: &str = "<tech>";
const LOCATION: &str = "<location>";
const DATE: &str = "<date>";
const BOOKTITLE: &str = "<booktitle>";
const SERIES: &str = "<series>";
const PAGES: &str = "<pages>";
const PUBLISHER: &str = "<publisher>";
const COLLABORATION: &str = "<collaboration>";
const JOURNAL: &str = "<journal>";
const VOLUME: &str = "<volume>";
const ISSUE: &str = "<issue>";
const EDITOR: &str = "<editor>";
const INSTITUTION: &str = "<institution>";
const NOTE: &str = "<note>";
const PUBNUM: &str = "<pubnum>";
const WEB: &str = "<web>";

fn normalize_space(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn tokens_of(cluster: &crate::tokenization::TaggingTokenCluster) -> Vec<LayoutToken> {
    cluster
        .containers
        .iter()
        .flat_map(|container| container.tokens.iter().cloned())
        .collect()
}

fn content_of(tokens: &[LayoutToken]) -> String {
    let refs: Vec<&LayoutToken> = tokens.iter().collect();
    let dehyphenized = crate::bodyassembly::dehyphenize_tokens(&refs);
    let text: String = dehyphenized.iter().map(|token| token.text.as_str()).collect();
    normalize_space(&text.replace('\n', " "))
}

/// `CitationParser.processingLayoutTokenMultiple` up to the labelled sequence.
pub fn features_for_tokens(tokens: &[LayoutToken], lexicon: &Lexicon) -> String {
    let journals = lexicon.token_positions_journal_names(tokens);
    let abbrev_journals = lexicon.token_positions_abbrev_journal_names(tokens);
    let conferences = lexicon.token_positions_conference_names(tokens);
    let publishers = lexicon.token_positions_publisher_names(tokens);
    let locations = lexicon.token_positions_location_names(tokens);
    let collaborations = lexicon.token_positions_collaboration_names(tokens);
    let identifiers = lexicon.token_positions_identifier_pattern(tokens);
    let urls = lexicon.token_positions_url_pattern(tokens);
    add_features_citation(
        tokens,
        None,
        &journals,
        &abbrev_journals,
        &conferences,
        &publishers,
        &locations,
        &collaborations,
        &identifiers,
        &urls,
        lexicon,
    )
}

/// Models and lexicon needed by the full citation pipeline.
pub struct CitationContext<'a> {
    pub citation: &'a CrfModel,
    pub names: &'a CrfModel,
    pub dates: &'a CrfModel,
    pub lexicon: &'a Lexicon,
}

fn strip_et_al(input: &str) -> String {
    static ET_AL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = ET_AL.get_or_init(|| regex::Regex::new(r"et\.? al\.?").unwrap());
    if let Some(found) = pattern.find(input) {
        format!("{} ", &input[..found.start()])
    } else {
        input.to_string()
    }
}

/// The post-processing block of `CitationParser.processingLayoutTokenMultiple`.
fn post_process(biblio: &mut BiblioItem, context: &CitationContext<'_>) {
    biblio.clean_titles();

    biblio.original_authors = biblio.authors.clone();
    if let Some(authors) = biblio.authors.clone() {
        let authors = strip_et_al(authors.trim());
        let tokens = grobid_core::analyzer::tokenize_with_layout_token(&authors);
        biblio.full_authors = Some(crate::author::processing(
            &tokens,
            false,
            context.names,
            context.lexicon,
        ));
    }

    if let Some(publication_date) = biblio.publication_date.clone() {
        let tokens = grobid_core::analyzer::tokenize_with_layout_token(&publication_date);
        if let Ok(dates) = crate::date::process(&tokens, context.dates, context.lexicon) {
            let mut best: Option<crate::date::ParserDate> = None;
            for date in dates {
                if best.is_none() || crate::date::compare(best.as_ref().unwrap(), &date) == 1 {
                    best = Some(date);
                }
            }
            if let Some(best) = best {
                biblio.normalized_publication_date = Some(crate::date::to_core(&best));
            }
        }
    }

    biblio.page_range = biblio
        .page_range
        .clone()
        .and_then(|value| grobid_core::unicode::clean_field(&value, true));
    biblio.publisher = biblio
        .publisher
        .clone()
        .and_then(|value| grobid_core::unicode::clean_field(&value, true));
    biblio.journal = biblio
        .journal
        .clone()
        .and_then(|value| grobid_core::unicode::clean_field(&value, true));
    biblio.post_process_pages();

    biblio.original_editors = biblio.editors.clone();
    if let Some(editors) = biblio.editors.clone() {
        let tokens = grobid_core::analyzer::tokenize_with_layout_token(editors.trim());
        biblio.full_editors = Some(crate::author::processing(
            &tokens,
            false,
            context.names,
            context.lexicon,
        ));
    }
}

/// `CitationParser.processingStringMultiple` with `consolidate == 0`.
pub fn processing_string_multiple(
    inputs: &[String],
    context: &CitationContext<'_>,
) -> Vec<Option<BiblioItem>> {
    let mut token_lists: Vec<Vec<LayoutToken>> = Vec::new();
    let mut stripped_inputs: Vec<Option<String>> = Vec::new();
    for input in inputs {
        let input = grobid_core::unicode::normalise_text(input);
        let stripped = strip_reference_chars(&input);
        if stripped.trim().is_empty() {
            token_lists.push(Vec::new());
            stripped_inputs.push(None);
            continue;
        }
        token_lists.push(grobid_core::analyzer::retokenize_subdigits_from_layout_token(
            &grobid_core::analyzer::tokenize_with_layout_token(&stripped),
        ));
        stripped_inputs.push(Some(stripped));
    }

    let mut features = String::new();
    for tokens in &token_lists {
        if tokens.is_empty() {
            continue;
        }
        features.push_str(&features_for_tokens(tokens, context.lexicon));
        features.push_str("\n\n");
    }
    if features.is_empty() {
        return Vec::new();
    }
    let labelled = context.citation.label(&features);
    let blocks: Vec<&str> = labelled.split("\n\n").collect();
    let mut block_index = 0;
    let mut results = Vec::new();
    for (index, tokens) in token_lists.iter().enumerate() {
        if tokens.is_empty() {
            results.push(None);
            continue;
        }
        let Some(block) = blocks.get(block_index) else {
            results.push(None);
            continue;
        };
        block_index += 1;
        let mut item = result_extraction_layout_tokens(block, tokens);
        post_process(&mut item, context);
        item.reference = stripped_inputs[index].clone();
        results.push(Some(item));
    }
    results
}

/// Processes one reference string: tokenize, features, CRF, extraction and
/// post-processing.
pub fn processing_string(
    input: &str,
    context: &CitationContext<'_>,
) -> Option<BiblioItem> {
    let mut results = processing_string_multiple(&[input.to_string()], context);
    if results.is_empty() {
        None
    } else {
        results.remove(0)
    }
}

/// `TextUtilities.removeLeadingAndTrailingChars(input, "[({.,])}: \n", " \n")`.
pub fn strip_reference_chars(input: &str) -> String {
    const LEADING: &[char] = &['[', '(', '{', '.', ',', ']', ')', '}', ':', ' ', '\n'];
    const TRAILING: &[char] = &[' ', '\n'];
    input.trim_start_matches(LEADING).trim_end_matches(TRAILING).to_string()
}

/// `CitationParser.resultExtractionLayoutTokens`.
pub fn result_extraction_layout_tokens(result: &str, tokens: &[LayoutToken]) -> BiblioItem {
    let mut biblio = BiblioItem::new();

    for cluster in cluster(&synchronize(result, tokens)) {
        let label = plain_label(&cluster.label);
        let label = label.as_str();
        let cluster_tokens = tokens_of(&cluster);
        let cluster_content = content_of(&cluster_tokens);

        if label == TITLE {
            if biblio.title.is_none() {
                biblio.title = Some(cluster_content);
            } else if biblio.title.as_deref().unwrap_or("").chars().count()
                >= cluster_content.chars().count()
            {
                biblio.set_note_or_concatenate_if_not_empty(&cluster_content);
            } else {
                let previous = biblio.title.take().unwrap_or_default();
                biblio.set_note_or_concatenate_if_not_empty(&previous);
                biblio.title = Some(cluster_content);
            }
        } else if label == AUTHOR {
            biblio.authors = Some(match biblio.authors.take() {
                Some(existing) => format!("{existing} ; {cluster_content}"),
                None => cluster_content,
            });
        } else if label == TECH {
            biblio.book_type = Some(cluster_content);
        } else if label == LOCATION {
            biblio.location = Some(match biblio.location.take() {
                Some(existing) => format!("{existing}; {cluster_content}"),
                None => cluster_content,
            });
        } else if label == DATE {
            biblio.publication_date = Some(match biblio.publication_date.take() {
                Some(existing) => format!("{existing}. {cluster_content}"),
                None => cluster_content,
            });
        } else if label == BOOKTITLE {
            if biblio.book_title.is_none() {
                biblio.book_title = Some(cluster_content);
            } else if biblio.book_title.as_deref().unwrap_or("").chars().count()
                >= cluster_content.chars().count()
            {
                biblio.set_note_or_concatenate_if_not_empty(&cluster_content);
            } else {
                let previous = biblio.book_title.take().unwrap_or_default();
                biblio.set_note_or_concatenate_if_not_empty(&previous);
                biblio.book_title = Some(cluster_content);
            }
        } else if label == SERIES {
            if biblio.serie_title.is_none() {
                biblio.serie_title = Some(cluster_content);
            } else if biblio.serie_title.as_deref().unwrap_or("").chars().count()
                >= cluster_content.chars().count()
            {
                biblio.set_note_or_concatenate_if_not_empty(&cluster_content);
            } else {
                let previous = biblio.serie_title.take().unwrap_or_default();
                biblio.set_note_or_concatenate_if_not_empty(&previous);
                biblio.serie_title = Some(cluster_content);
            }
        } else if label == PAGES {
            let raw: String = cluster_tokens.iter().map(|t| t.text.as_str()).collect();
            biblio.page_range = Some(normalize_space(&raw));
        } else if label == PUBLISHER {
            biblio.publisher = Some(cluster_content);
        } else if label == COLLABORATION {
            biblio.collaboration = Some(match biblio.collaboration.take() {
                Some(existing) => format!("{existing} ; {cluster_content}"),
                None => cluster_content,
            });
        } else if label == JOURNAL {
            let content = cluster_content;
            if biblio.journal.is_none() {
                biblio.journal = Some(normalize_space(&content));
            } else if biblio.journal.as_deref().unwrap_or("").chars().count()
                >= content.chars().count()
            {
                biblio.set_note_or_concatenate_if_not_empty(&content);
            } else {
                let previous = biblio.journal.take().unwrap_or_default();
                biblio.set_note_or_concatenate_if_not_empty(&previous);
                biblio.journal = Some(normalize_space(&content));
            }
        } else if label == VOLUME {
            if biblio.volume_block.is_none() {
                biblio.set_volume_block(&cluster_content);
                biblio.post_process_volume_block();
            }
        } else if label == ISSUE {
            if biblio.issue.is_none() {
                biblio.issue = Some(cluster_content);
            }
        } else if label == EDITOR {
            biblio.editors = Some(cluster_content);
        } else if label == INSTITUTION {
            let content = normalize_space(&cluster_content);
            biblio.institution = Some(match biblio.institution.take() {
                Some(existing) => format!("{existing} ; {content}"),
                None => content,
            });
        } else if label == NOTE {
            biblio.set_note_or_concatenate_if_not_empty(&cluster_content);
        } else if label == PUBNUM {
            let raw: String = cluster_tokens.iter().map(|t| t.text.as_str()).collect();
            biblio.pubnum = Some(raw);
            biblio.check_identifier();
        } else if label == WEB {
            let raw: String = cluster_tokens.iter().map(|t| t.text.as_str()).collect();
            biblio.web = Some(raw);
        }
    }

    biblio
}
