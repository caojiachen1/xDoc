//! `org.grobid.core.utilities.LabelUtils` (Kotlin) label-stream rewrites.
//!
//! Both functions operate on Wapiti rows (`features... \t label`), drop trailing
//! empty rows, and rewrite only the label column while keeping the row bytes.

fn rows(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    while lines.last().map(|line| line.is_empty()).unwrap_or(false) {
        lines.pop();
    }
    lines
}

fn split_pieces(line: &str) -> Vec<&str> {
    let mut pieces: Vec<&str> = line.split('\t').collect();
    while pieces.last().map(|piece| piece.is_empty()).unwrap_or(false) {
        pieces.pop();
    }
    pieces
}

/// `postProcessFullTextLabeledText` — figure/table labels become paragraphs.
pub fn post_process_full_text_labeled_text(text: &str) -> String {
    let mut result = String::with_capacity(text.len() + 16);
    let mut previous_label: Option<String> = None;

    for line in rows(text) {
        if line.trim().is_empty() {
            continue;
        }
        let mut pieces = split_pieces(line);
        if pieces.is_empty() {
            continue;
        }
        let label = pieces[pieces.len() - 1].to_string();
        let last = pieces.len() - 1;

        if label == "I-<figure>" || label == "I-<table>" {
            let previous_is_paragraph = previous_label
                .as_deref()
                .map(|previous| previous.ends_with("<paragraph>"))
                .unwrap_or(false);
            if previous_is_paragraph {
                pieces[last] = "<paragraph>";
            } else {
                pieces[last] = "I-<paragraph>";
            }
        } else if label == "<figure>" || label == "<table>" {
            pieces[last] = "<paragraph>";
        }

        result.push_str(&pieces.join("\t"));
        previous_label = Some(label);
        result.push('\n');
    }
    result
}

/// `postProcessFulltextFixInvalidTableOrFigure` — a repeated `I-<figure>` (or
/// table) marker becomes a continuation label.
pub fn post_process_fulltext_fix_invalid_table_or_figure(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut previous_label: Option<String> = None;

    for line in rows(text) {
        if line.trim().is_empty() {
            continue;
        }
        let mut pieces = split_pieces(line);
        if pieces.is_empty() {
            continue;
        }
        let label = pieces[pieces.len() - 1].to_string();
        let last = pieces.len() - 1;

        if label == "I-<figure>" && previous_label.as_deref() == Some("I-<figure>") {
            pieces[last] = "<figure>";
        } else if label == "I-<table>" && previous_label.as_deref() == Some("I-<table>") {
            pieces[last] = "<table>";
        }

        result.push_str(&pieces.join("\t"));
        previous_label = Some(label);
        result.push('\n');
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutralizes_figure_header_after_null_previous() {
        let input = "Figure\ta\tI-<figure>\n1\tb\t<figure>\nnext\tc\t<paragraph>\n";
        let output = post_process_full_text_labeled_text(input);
        assert_eq!(
            output,
            "Figure\ta\tI-<paragraph>\n1\tb\t<paragraph>\nnext\tc\t<paragraph>\n"
        );
    }

    #[test]
    fn keeps_plain_after_paragraph() {
        let input = "text\tx\t<paragraph>\nFigure\ta\tI-<figure>\n";
        let output = post_process_full_text_labeled_text(input);
        assert_eq!(output, "text\tx\t<paragraph>\nFigure\ta\t<paragraph>\n");
    }

    #[test]
    fn fixes_repeated_figure_marker() {
        let input = "a\tx\tI-<figure>\nb\ty\tI-<figure>\n";
        let output = post_process_fulltext_fix_invalid_table_or_figure(input);
        assert_eq!(output, "a\tx\tI-<figure>\nb\ty\t<figure>\n");
    }
}

use grobid_core::layout::LayoutToken;

fn split_result_body(result_body: &str) -> Vec<Vec<String>> {
    result_body
        .split('\n')
        .map(|line| line.split('\t').map(|field| field.to_string()).collect())
        .collect()
}

fn join_result_body(lines: &[Vec<String>]) -> String {
    lines
        .iter()
        .map(|line| line.join("\t"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn find_candidate_index(
    item: &[LayoutToken],
    lines: &[Vec<String>],
    item_label: &str,
    strict: bool,
) -> Vec<usize> {
    let Some(first) = item.first() else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.is_empty() {
            continue;
        }
        let first_field = line.first().map(|s| s.as_str()).unwrap_or("");
        let label = line.last().map(|s| s.as_str()).unwrap_or("");
        let label_matches = if strict {
            label == format!("I-{item_label}")
        } else {
            label == item_label || label == format!("I-{item_label}")
        };
        if first_field == first.text && label_matches {
            candidates.push(index);
        }
    }
    candidates
}

fn consolidate_candidate(
    candidates: &[usize],
    lines: &[Vec<String>],
    tokens: &[String],
) -> Option<usize> {
    if candidates.len() == 1 {
        return Some(candidates[0]);
    }
    let target: String = tokens.concat();
    for &candidate in candidates {
        let end = (candidate + tokens.len()).min(lines.len());
        let text: String = lines[candidate..end]
            .iter()
            .filter_map(|line| line.first().cloned())
            .collect();
        if text == target {
            return Some(candidate);
        }
    }
    None
}

fn revert_tokens(
    pieces: &[Vec<LayoutToken>],
    result_body: &str,
    item_label: &str,
    discarded: bool,
) -> String {
    if pieces.is_empty() {
        return result_body.to_string();
    }
    let mut lines = split_result_body(result_body);
    for tokens in pieces {
        if tokens.is_empty() {
            continue;
        }
        let mut candidates = find_candidate_index(tokens, &lines, item_label, !discarded);
        if candidates.is_empty() && !discarded {
            // Our CRF occasionally drops the `I-` prefix at a table/caption
            // boundary; fall back to a non-strict lookup so the bad item can
            // still be reverted to paragraphs.
            candidates = find_candidate_index(tokens, &lines, item_label, false);
        }
        if candidates.is_empty() {
            continue;
        }
        let sequence: Vec<String> = tokens
            .iter()
            .map(|token| token.text.trim().to_string())
            .filter(|text| !text.is_empty())
            .collect();
        let Some(candidate) = consolidate_candidate(&candidates, &lines, &sequence) else {
            continue;
        };
        let mut first = true;
        for i in candidate..(candidate + sequence.len()).min(lines.len()) {
            let label = lines[i].last().cloned().unwrap_or_default();
            if first {
                first = false;
                if discarded && !label.starts_with("I-") {
                    let new_label = label.replace(item_label, "I-<paragraph>");
                    let last = lines[i].len() - 1;
                    lines[i][last] = new_label;
                    continue;
                }
            } else if label.starts_with("I-") {
                break;
            }
            let new_label = label.replace(item_label, "<paragraph>");
            let last = lines[i].len() - 1;
            lines[i][last] = new_label;
        }
    }
    join_result_body(&lines)
}

/// `FullTextParser.revertResultsForBadItems`
pub fn revert_results_for_bad_items(
    bad_items: &[grobid_core::data::Figure],
    result_body: &str,
    item_label: &str,
) -> String {
    let mut output = result_body.to_string();
    for item in bad_items {
        output = revert_tokens(&[item.layout_tokens.clone()], &output, item_label, false);
    }
    output
}

/// `FullTextParser.revertDiscardedTokensInMainResults`
pub fn revert_discarded_tokens_in_main_results(
    pieces: &[Vec<LayoutToken>],
    result_body: &str,
    item_label: &str,
) -> String {
    revert_tokens(pieces, result_body, item_label, true)
}
