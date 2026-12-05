//! `org.grobid.core.tokenization.TaggingTokenSynchronizer` — re-aligns a tagging
//! result with the layout tokens it was produced from.
//!
//! Every post-processing step in GROBID (references, citations, header) walks
//! this iterator, so the flags it carries (`trailingSpace`, `trailingNewLine`,
//! `beginning`) decide how the entity strings are glued back together.

use grobid_core::layout::LayoutToken;

/// `org.grobid.core.tokenization.LabeledTokensContainer`
#[derive(Clone, Debug, Default)]
pub struct LabeledTokensContainer {
    pub tokens: Vec<LayoutToken>,
    pub token: String,
    pub label: String,
    pub beginning: bool,
    pub feature_string: Option<String>,
    pub trailing_space: bool,
    pub trailing_newline: bool,
}

/// `TaggingLabels.GROBID_START_ENTITY_LABEL_PREFIX` / `ENAMEX_...`
pub fn is_beginning_of_entity(label: &str) -> bool {
    label.starts_with("I-") || label.starts_with("<I-")
}

/// `GenericTaggerUtils.getPlainLabel`
pub fn plain_label(label: &str) -> String {
    if let Some(rest) = label.strip_prefix("I-") {
        rest.to_string()
    } else if let Some(rest) = label.strip_prefix("<I-") {
        rest.to_string()
    } else {
        label.to_string()
    }
}

/// `LayoutTokensUtil.newLineToken`
pub fn new_line_token(tok: &str) -> bool {
    tok == "\n"
}

/// `LayoutTokensUtil.spaceyToken`
pub fn spacey_token(tok: &str) -> bool {
    tok == " "
}

fn parse_labeled_with_features(
    labeled: &str,
    with_features: bool,
) -> Vec<Option<(String, String, Option<String>)>> {
    let mut parsed: Vec<Option<(String, String, Option<String>)>> = labeled
        .split('\n')
        .map(|line| {
            let line = line.trim();
            if line.is_empty() {
                return None;
            }
            let fields: Vec<&str> = line.split(['\t', ' ']).collect();
            let feature = if with_features && fields.len() > 1 {
                Some(fields[..fields.len() - 1].join("\t"))
            } else {
                None
            };
            Some((
                fields.first().unwrap_or(&"").to_string(),
                fields.last().unwrap_or(&"").to_string(),
                feature,
            ))
        })
        .collect();
    // `String.split` drops trailing empty fields; keeping them would hide the
    // final entity, because the flush is triggered by "last line reached".
    while parsed.last().map(|entry| entry.is_none()).unwrap_or(false) {
        parsed.pop();
    }
    parsed
}

/// `TaggingTokenSynchronizer` over a whole result string.
pub fn synchronize(labeled: &str, tokenizations: &[LayoutToken]) -> Vec<Option<LabeledTokensContainer>> {
    synchronize_internal(labeled, tokenizations, false)
}

/// Same, but keeps the feature part of every result row so a cascade model
/// (figure/table) can be applied to the cluster.
pub fn synchronize_with_features(
    labeled: &str,
    tokenizations: &[LayoutToken],
) -> Vec<Option<LabeledTokensContainer>> {
    synchronize_internal(labeled, tokenizations, true)
}

fn synchronize_internal(
    labeled: &str,
    tokenizations: &[LayoutToken],
    with_features: bool,
) -> Vec<Option<LabeledTokensContainer>> {
    let parsed = parse_labeled_with_features(labeled, with_features);
    let mut containers = Vec::with_capacity(parsed.len());
    let mut ptr = 0usize;

    for entry in parsed {
        let Some((result_token, label, feature_string)) = entry else {
            containers.push(None);
            continue;
        };

        let mut buffer: Vec<LayoutToken> = Vec::new();
        let mut stop = false;
        let mut add_space = false;
        let mut new_line = false;

        while !stop && ptr < tokenizations.len() {
            let layout_token = &tokenizations[ptr];
            buffer.push(layout_token.clone());
            let original = layout_token.text.as_str();

            if new_line_token(original) {
                new_line = true;
            } else if spacey_token(original) {
                add_space = true;
            } else if original.replace([' ', '\n'], "") == result_token {
                stop = true;
            } else if original.is_empty() {
                // no op
            } else {
                // Java throws IllegalStateException here; surface it as a panic so
                // an out-of-sync pair can never be silently swallowed.
                panic!(
                    "tagging result desynchronised at token {ptr}: expected {result_token:?}, saw {original:?}"
                );
            }
            ptr += 1;
        }

        while ptr < tokenizations.len() {
            let next = &tokenizations[ptr].text;
            if spacey_token(next) || new_line_token(next) {
                buffer.push(tokenizations[ptr].clone());
                if new_line_token(next) {
                    new_line = true;
                } else {
                    add_space = true;
                }
                ptr += 1;
            } else {
                break;
            }
        }

        containers.push(Some(LabeledTokensContainer {
            tokens: buffer,
            token: result_token,
            label: label.clone(),
            beginning: is_beginning_of_entity(&label),
            feature_string,
            trailing_space: add_space,
            trailing_newline: new_line,
        }));
    }

    containers
}

/// `org.grobid.core.tokenization.TaggingTokenCluster` — one entity.
#[derive(Clone, Debug, Default)]
pub struct TaggingTokenCluster {
    pub label: String,
    pub containers: Vec<LabeledTokensContainer>,
}

impl TaggingTokenCluster {
    /// `TaggingTokenCluster.concatTokens`
    pub fn concat_tokens(&self) -> Vec<LayoutToken> {
        let mut tokens = Vec::new();
        for container in &self.containers {
            tokens.extend_from_slice(&container.tokens);
        }
        tokens
    }

    /// `TaggingTokenCluster.getFeatureBlock` — feature rows joined by newlines.
    pub fn feature_block(&self) -> String {
        self.containers
            .iter()
            .map(|container| container.feature_string.as_deref().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// `TaggingTokenClusteror.cluster`
pub fn cluster(containers: &[Option<LabeledTokensContainer>]) -> Vec<TaggingTokenCluster> {
    let mut result: Vec<TaggingTokenCluster> = Vec::new();
    let Some(first) = containers.iter().flatten().next() else {
        return result;
    };
    let mut begin = true;
    let mut current_label = plain_label(&first.label);

    for container in containers.iter().flatten() {
        let label = plain_label(&container.label);
        if begin || container.beginning || label != current_label {
            current_label = label.clone();
            result.push(TaggingTokenCluster {
                label,
                containers: Vec::new(),
            });
        }
        if let Some(last) = result.last_mut() {
            last.containers.push(container.clone());
        }
        if begin {
            begin = false;
        }
    }

    result
}

/// `TaggingTokenClusteror.cluster` over a result that carries feature rows.
pub fn cluster_with_features(
    labelled: &str,
    tokenizations: &[LayoutToken],
) -> Vec<TaggingTokenCluster> {
    let containers = synchronize_with_features(labelled, tokenizations);
    cluster(&containers)
}
