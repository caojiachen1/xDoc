//! `org.grobid.core.engines.AuthorParser`.
//!
//! The CRF model is a name tagger: marker/title/forename/middlename/surname/
//! suffix. Assembling persons from those clusters is where the rules live, and
//! they are stateful: a marker opens a new author only when one is already
//! complete, a repeated forename or surname flushes the previous person, and a
//! middle name is appended rather than replaced.

use grobid_core::data::Person;
use grobid_core::layout::LayoutToken;
use grobid_core::lexicon::Lexicon;
use grobid_crf::CrfModel;

use crate::tokenization::{cluster, plain_label, synchronize};
use crate::vectors::add_features_name;

fn normalize_space(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `AuthorParser.MARKER_SPLIT_PATTERN`: alphanumeric runs, runs of two or more
/// commas, and runs of one repeated punctuation character.
pub fn split_markers(marker_cluster: &str) -> Vec<String> {
    let mut result = Vec::new();
    let chars: Vec<char> = marker_cluster.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_alphanumeric() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                i += 1;
            }
            result.push(chars[start..i].iter().collect());
        } else if c == ',' {
            let start = i;
            while i < chars.len() && chars[i] == ',' {
                i += 1;
            }
            if i - start >= 2 {
                result.push(chars[start..i].iter().collect());
            }
        } else if c.is_whitespace() {
            i += 1;
        } else {
            let start = i;
            while i < chars.len() && chars[i] == c {
                i += 1;
            }
            result.push(chars[start..i].iter().collect());
        }
    }
    result
}

fn content_of(cluster: &crate::tokenization::TaggingTokenCluster) -> String {
    let text: String = cluster
        .containers
        .iter()
        .flat_map(|container| container.tokens.iter())
        .map(|token| token.t())
        .collect();
    normalize_space(&text)
}

fn tokens_of(cluster: &crate::tokenization::TaggingTokenCluster) -> Vec<LayoutToken> {
    cluster
        .containers
        .iter()
        .flat_map(|container| container.tokens.iter().cloned())
        .collect()
}

/// `AuthorParser.processing(tokens, null, head, config)`
pub fn processing(
    tokens: &[LayoutToken],
    head: bool,
    model: &CrfModel,
    lexicon: &Lexicon,
) -> Vec<Person> {
    if tokens.is_empty() {
        return Vec::new();
    }
    let title_positions = lexicon.token_positions_person_title(tokens);
    let suffix_positions = lexicon.token_positions_person_suffix(tokens);
    let sequence = add_features_name(tokens, None, &title_positions, &suffix_positions, lexicon);
    if sequence.is_empty() {
        return Vec::new();
    }
    let labelled = model.label(&sequence);
    let mut full_authors: Vec<Person> = Vec::new();
    let mut author = Person::new();
    let mut new_marker = false;

    for cluster in cluster(&synchronize(&labelled, tokens)) {
        let label = plain_label(&cluster.label);
        let label = label.as_str();
        let content = content_of(&cluster);
        if content.trim().is_empty() {
            continue;
        }

        if label == "<marker>" {
            // The shipped 0.9.1 jar stores the marker cluster as printed; the
            // `splitMarkers` helper in the source tree after the release tag is
            // not in the jar, and the jar is the oracle.
            new_marker = true;
            if author.not_null() {
                author.add_marker(&content);
                full_authors.push(author);
                author = Person::new();
            } else {
                author.add_marker(&content);
            }
        } else if label == "<title>" {
            if new_marker {
                author.title = Some(content.clone());
                new_marker = false;
            } else if author.title.is_some() {
                if author.not_null() {
                    full_authors.push(author);
                }
                author = Person::new();
                author.title = Some(content.clone());
            } else {
                author.title = Some(content.clone());
            }
            author.append_layout_tokens(&tokens_of(&cluster));
        } else if label == "<forename>" {
            if new_marker {
                author.first_name = Some(content.clone());
                new_marker = false;
            } else if author.first_name.is_some() {
                if author.not_null() {
                    full_authors.push(author);
                }
                author = Person::new();
                author.first_name = Some(content.clone());
            } else {
                author.first_name = Some(content.clone());
            }
            author.append_layout_tokens(&tokens_of(&cluster));
        } else if label == "<middlename>" {
            if new_marker {
                author.middle_name = Some(content.clone());
                new_marker = false;
            } else if let Some(middle) = author.middle_name.clone() {
                author.middle_name = Some(format!("{middle} {content}"));
            } else {
                author.middle_name = Some(content.clone());
            }
            author.append_layout_tokens(&tokens_of(&cluster));
        } else if label == "<surname>" {
            if new_marker {
                author.last_name = Some(content.clone());
                new_marker = false;
            } else if author.last_name.is_some() {
                if author.not_null() {
                    full_authors.push(author);
                }
                author = Person::new();
                author.last_name = Some(content.clone());
            } else {
                author.last_name = Some(content.clone());
            }
            author.append_layout_tokens(&tokens_of(&cluster));
        } else if label == "<suffix>" {
            if let Some(suffix) = author.suffix.clone() {
                author.suffix = Some(format!("{suffix} {content}"));
            } else {
                author.suffix = Some(content.clone());
            }
            author.append_layout_tokens(&tokens_of(&cluster));
        }
    }

    if author.not_null() {
        full_authors.push(author);
    }
    for person in &mut full_authors {
        person.normalize_name();
    }
    full_authors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_affiliation_marker_runs() {
        assert_eq!(split_markers("1, 2, 3*"), vec!["1", "2", "3", "*"]);
        assert_eq!(split_markers("a,b"), vec!["a", "b"]);
        assert_eq!(split_markers(",,"), vec![",,"]);
        assert_eq!(split_markers("  "), Vec::<String>::new());
    }

    #[test]
    fn normalises_whitespace_like_normalize_space() {
        assert_eq!(normalize_space("  John \n  Smith "), "John Smith");
    }
}
