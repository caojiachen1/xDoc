//! `FullTextParser` cascade helpers: figure/table/equation clusters from the
//! full-text label stream.
//!
//! The full-text model labels whole regions; each region carries the feature
//! rows that produced it, which are replayed through the figure/table model to
//! split the region into caption/header/content/note.

use std::collections::BTreeSet;

use grobid_core::data::{Equation, Figure, Table};
use grobid_core::layout::{BoundingBox, Document, LayoutToken};
use grobid_crf::CrfModel;

use crate::figure::{figure_extraction_result, table_extraction_result};
use crate::tokenization::cluster_with_features;

pub const FIGURE_LABEL: &str = "<figure>";
pub const TABLE_LABEL: &str = "<table>";
pub const EQUATION_LABEL: &str = "<equation>";
pub const EQUATION_LABEL_LABEL: &str = "<equation_label>";

fn first_content_token(tokens: &[LayoutToken]) -> Option<&LayoutToken> {
    tokens
        .iter()
        .find(|token| token.text != " " && token.text != "\n")
}

fn block_ptrs(tokens: &[LayoutToken]) -> Vec<i32> {
    let mut set = BTreeSet::new();
    for token in tokens {
        if token.text != " " && token.text != "\n" {
            set.insert(token.block_ptr);
        }
    }
    set.into_iter().collect()
}

/// `FullTextParser.postProcessCallout` — majority callout type over the body.
pub fn post_process_callout(
    labelled: &str,
    tokens: &[LayoutToken],
) -> [crate::callout::MarkerType; 4] {
    use crate::callout::{get_callout_type, MarkerType};
    use std::collections::BTreeMap;

    const MARKER_LABELS: [&str; 4] = [
        "<citation_marker>",
        "<figure_marker>",
        "<table_marker>",
        "<equation_marker>",
    ];

    let mut counts: [BTreeMap<MarkerType, i32>; 4] = Default::default();
    let mut seen: [Vec<String>; 4] = Default::default();

    for cluster in crate::tokenization::cluster_with_features(labelled, tokens) {
        let Some(index) = MARKER_LABELS.iter().position(|label| *label == cluster.label) else {
            continue;
        };
        let ref_tokens = cluster.concat_tokens();
        let text: String = ref_tokens.iter().map(|token| token.text.as_str()).collect();
        let ref_text = text.replace('\n', "").replace(' ', "");
        if ref_text.trim().is_empty() || seen[index].contains(&ref_text) {
            continue;
        }
        let marker = get_callout_type(&ref_tokens);
        *counts[index].entry(marker).or_insert(0) += 1;
        seen[index].push(ref_text);
    }

    let best = |map: &BTreeMap<MarkerType, i32>| -> MarkerType {
        let mut best_type = MarkerType::Unknown;
        let mut max_count = 0;
        for (marker, count) in map {
            if *count > max_count {
                best_type = *marker;
                max_count = *count;
            }
        }
        best_type
    };

    [
        best(&counts[0]),
        best(&counts[1]),
        best(&counts[2]),
        best(&counts[3]),
    ]
}

/// `FullTextParser.postProcessFigureCaptions`
pub fn post_process_figure_captions(
    figures: &mut [Figure],
    doc: &Document,
    factory: &crate::features::FeatureFactory,
    model: &CrfModel,
    bib_ref_callout_type: &str,
    known_labels: &std::collections::HashSet<String>,
) {
    for figure in figures {
        if figure.caption_layout_tokens.is_empty() {
            continue;
        }
        if let Some((labels, tokens)) = crate::fulltext::process_short_with_callout(
            doc,
            &figure.caption_layout_tokens,
            factory,
            model,
            bib_ref_callout_type,
            known_labels,
        ) {
            figure.labeled_caption = Some(labels);
            figure.caption_layout_tokens = tokens;
        }
    }
}

/// `FullTextParser.postProcessTableCaptions`
pub fn post_process_table_captions(
    tables: &mut [Table],
    doc: &Document,
    factory: &crate::features::FeatureFactory,
    model: &CrfModel,
    bib_ref_callout_type: &str,
    known_labels: &std::collections::HashSet<String>,
) {
    for table in tables {
        if !table.figure.caption_layout_tokens.is_empty() {
            if let Some((labels, tokens)) = crate::fulltext::process_short_with_callout(
                doc,
                &table.figure.caption_layout_tokens,
                factory,
                model,
                bib_ref_callout_type,
                known_labels,
            ) {
                table.figure.labeled_caption = Some(labels);
                table.figure.caption_layout_tokens = tokens;
            }
        }
        if !table.note_layout_tokens.is_empty() {
            if let Some((labels, tokens)) = crate::fulltext::process_short_with_callout(
                doc,
                &table.note_layout_tokens,
                factory,
                model,
                bib_ref_callout_type,
                known_labels,
            ) {
                table.labeled_note = Some(labels);
                table.note_layout_tokens = tokens;
            }
        }
    }
}

/// `FullTextParser.processShortFirstCaption`
pub fn process_short_first_caption(
    tokens: &[LayoutToken],
    doc: &Document,
    factory: &crate::features::FeatureFactory,
    model: &CrfModel,
) -> Option<(String, Vec<LayoutToken>)> {
    crate::fulltext::process_short(doc, tokens, factory, model)
}

/// `FullTextParser.getDocumentFullTextTokens` — merge clusters for the given
/// labels, keeping inline marker labels in the same sequence.
pub fn get_document_full_text_tokens(
    labels: &[&str],
    labelled: &str,
    tokens: &[LayoutToken],
) -> Vec<Vec<LayoutToken>> {
    let inline = [
        "<citation_marker>",
        "<table_marker>",
        "<figure_marker>",
        "<equation_label>",
    ];
    let mut sequences: Vec<Vec<LayoutToken>> = Vec::new();
    let mut current: Vec<LayoutToken> = Vec::new();
    for cluster in crate::tokenization::cluster_with_features(labelled, tokens) {
        let cluster_tokens = cluster.concat_tokens();
        if inline.contains(&cluster.label.as_str()) {
            // sequence is not interrupted
        } else if !current.is_empty() {
            sequences.push(std::mem::take(&mut current));
        }
        if labels.contains(&cluster.label.as_str()) {
            current.extend(cluster_tokens);
        }
    }
    if !current.is_empty() {
        sequences.push(current);
    }
    sequences
}

/// `Document.postProcessTables`
pub fn post_process_tables(tables: &mut [Table]) {
    for table in tables {
        if !table.first_check() {
            continue;
        }
        let mut description = Vec::new();
        let mut current = BoundingBox::from_layout_token(&table.full_description_tokens[0]);
        let mut rejected = false;
        for token in &table.full_description_tokens {
            let bbox = BoundingBox::from_layout_token(token);
            if bbox.x < 0.0 {
                description.push(token.clone());
                continue;
            }
            if bbox.distance_to(&current) > 200.0 {
                rejected = true;
                break;
            }
            current = current.bound_box(&bbox);
            description.push(token.clone());
        }
        if rejected {
            table.good_table = false;
            continue;
        }
        table.full_description_tokens = description;

        let mut content = Vec::new();
        let mut current = BoundingBox::from_layout_token(&table.content_tokens[0]);
        for token in &table.content_tokens {
            let bbox = BoundingBox::from_layout_token(token);
            if bbox.x < 0.0 {
                content.push(token.clone());
                continue;
            }
            if bbox.distance_to(&current) > 200.0 {
                break;
            }
            current = current.bound_box(&bbox);
            content.push(token.clone());
        }
        table.content_tokens = content;
        table.second_check();
    }
}

/// `FullTextParser.processFigures`
pub fn process_figures(
    labelled: &str,
    tokens: &[LayoutToken],
    model: &CrfModel,
    start_id: i32,
) -> Vec<Figure> {
    let mut figures = Vec::new();
    let mut figure_id = start_id;
    for cluster in cluster_with_features(labelled, tokens) {
        if cluster.label != FIGURE_LABEL {
            continue;
        }
        let cluster_tokens = cluster.concat_tokens();
        let labels = model.label(&cluster.feature_block());
        if std::env::var_os("GROBID_TRACE_FIGLABELS").is_some() {
            eprintln!("FIGLABELS {:?}", labels.lines().take(12).collect::<Vec<_>>());
        }
        let mut figure = figure_extraction_result(&cluster_tokens, &labels);
        figure.layout_tokens = cluster_tokens.clone();
        figure.block_ptrs = block_ptrs(&cluster_tokens);
        if let Some(token) = first_content_token(&cluster_tokens) {
            figure.page = token.page;
        }
        figure.id = Some(figure_id.to_string());
        figure_id += 1;
        figures.push(figure);
    }
    figures
}

/// `Document.assignGraphicObjectsToFigures` — the part that re-derives the
/// caption token span from the figure blocks. It runs even when the ALTO has
/// no images, and Java uses it before checking `isCompleteForTEI`.
pub fn assign_graphic_objects_to_figures(
    doc: &Document,
    figures: &mut [Figure],
) -> Vec<Vec<Vec<LayoutToken>>> {
    let mut differences = Vec::new();
    let block_box = |block: &grobid_core::layout::Block| -> BoundingBox {
        block.bounding_box.clone().unwrap_or_else(|| {
            let mut box_ = BoundingBox::from_layout_token(&block.tokens[0]);
            for token in &block.tokens[1..] {
                box_ = box_.bound_box(&BoundingBox::from_layout_token(token));
            }
            box_
        })
    };
    let box_distance = |a: &BoundingBox, b: &BoundingBox| -> f64 { a.distance_to(b) };

    for figure in figures.iter_mut() {
        let mut result: Vec<LayoutToken> = Vec::new();
        let mut discarded: Vec<Vec<LayoutToken>> = Vec::new();
        let ptrs = figure.block_ptrs.clone();
        let mut index = 0usize;
        while index < ptrs.len() {
            let Some(block) = doc.blocks.get(ptrs[index] as usize) else {
                index += 1;
                continue;
            };
            let norm = Document::normalize_tokens_text(&block.tokens)
                .trim()
                .to_lowercase();
            let starts_figure = ["fig", "abb", "scheme", "photo", "gambar", "quadro", "wykres", "fuente", "video"]
                .iter()
                .any(|prefix| norm.starts_with(prefix));
            if starts_figure {
                result.extend(block.tokens.iter().cloned());
                let mut prev_box = block_box(block);
                index += 1;
                let mut after_gap = false;
                while index < ptrs.len() {
                    let Some(next) = doc.blocks.get(ptrs[index] as usize) else {
                        index += 1;
                        continue;
                    };
                    let next_box = block_box(next);
                    if !after_gap && box_distance(&prev_box, &next_box) < 15.0 {
                        result.extend(next.tokens.iter().cloned());
                        prev_box = next_box;
                        index += 1;
                    } else {
                        // Java trims the overrunning block to the suffix that is already
                        // present at the end of the figure layout tokens.
                        let figure_text =
                            Document::normalize_tokens_text(&figure.layout_tokens).to_lowercase();
                        let block_text =
                            Document::normalize_tokens_text(&next.tokens).to_lowercase();
                        let mut trimmed = next.tokens.clone();
                        if !figure_text.contains(&block_text) {
                            let mut size = next.tokens.len();
                            while size > 0
                                && !figure_text.ends_with(
                                    &Document::normalize_tokens_text(&next.tokens[..size])
                                        .to_lowercase(),
                                )
                            {
                                size -= 1;
                            }
                            trimmed = next.tokens[..size].to_vec();
                        }
                        after_gap = true;
                        if discarded.is_empty() {
                            discarded.push(Vec::new());
                        }
                        discarded
                            .last_mut()
                            .expect("discarded piece")
                            .extend(trimmed);
                        index += 1;
                    }
                }
                break;
            } else {
                let figure_text = Document::normalize_tokens_text(&figure.layout_tokens).to_lowercase();
                if !Document::normalize_tokens_text(&block.tokens)
                    .trim()
                    .to_lowercase()
                    .contains(figure_text.trim())
                {
                    figure.discarded_pieces_tokens.push(block.tokens.clone());
                }
            }
            index += 1;
        }
        if !result.is_empty() {
            if std::env::var_os("GROBID_TRACE_FIGTOK").is_some() {
                eprintln!(
                    "FIGTOK id={:?} head={:?}",
                    figure.id,
                    result.iter().take(12).map(|t| t.text.as_str()).collect::<Vec<_>>()
                );
            }
            figure.caption = Document::normalize_tokens_text(&result);
            figure.caption_layout_tokens = result.clone();
            figure.layout_tokens = result;
            if !discarded.is_empty() {
                differences.push(discarded.clone());
            }
            figure.discarded_pieces_tokens.extend(discarded);
        }
    }
    differences
}

/// `FullTextParser.processTables` without `Document.postProcessTables`, which
/// belongs to the data closeout; extraction itself is identical.
pub fn process_tables(
    labelled: &str,
    tokens: &[LayoutToken],
    model: &CrfModel,
    start_id: i32,
) -> Vec<Table> {
    let mut tables = Vec::new();
    let mut table_id = start_id;
    for cluster in cluster_with_features(labelled, tokens) {
        if cluster.label != TABLE_LABEL {
            continue;
        }
        let cluster_tokens = cluster.concat_tokens();
        let labels = model.label(&cluster.feature_block());
        if std::env::var_os("GROBID_TRACE_TABLE_LABELS").is_some() {
            eprintln!(
                "TABLE CLUSTER tokens={} feature_rows={} labels={}",
                cluster_tokens.len(),
                cluster.feature_block().lines().count(),
                labels.lines().count()
            );
            eprintln!(
                "TABLE LABEL HEAD {:?}",
                labels.lines().take(20).collect::<Vec<_>>()
            );
        }
        for mut table in table_extraction_result(&cluster_tokens, &labels) {
            table.figure.block_ptrs = block_ptrs(&table.figure.layout_tokens);
            if let Some(token) = first_content_token(&table.figure.layout_tokens) {
                table.figure.page = token.page;
            }
            table.figure.id = Some(table_id.to_string());
            table_id += 1;
            tables.push(table);
        }
    }
    post_process_tables(&mut tables);
    tables
}

/// `FullTextParser.processEquations`
pub fn process_equations(
    labelled: &str,
    tokens: &[LayoutToken],
    start_id: i32,
) -> Vec<Equation> {
    let mut results: Vec<Equation> = Vec::new();
    let mut current: Option<Equation> = None;

    for cluster in cluster_with_features(labelled, tokens) {
        if cluster.label != EQUATION_LABEL && cluster.label != EQUATION_LABEL_LABEL {
            if let Some(equation) = current.take() {
                results.push(equation);
            }
            continue;
        }
        let cluster_tokens = cluster.concat_tokens();
        let content = Document::normalize_tokens_text(&cluster_tokens);
        if current.is_none() {
            current = Some(Equation::new());
        }
        let equation = current.as_mut().unwrap();
        if !equation.content.is_empty() && !equation.label.is_empty() {
            results.push(equation.clone());
            *equation = Equation::new();
        }
        if cluster.label == EQUATION_LABEL {
            if !equation.content.is_empty() {
                results.push(equation.clone());
                *equation = Equation::new();
            }
            equation.append_content(&content);
            equation.add_layout_tokens(&cluster_tokens);
            equation.content_tokens.extend_from_slice(&cluster_tokens);
        } else {
            equation.append_label(&content);
            equation.add_layout_tokens(&cluster_tokens);
            equation.label_tokens.extend_from_slice(&cluster_tokens);
        }
    }

    if let Some(equation) = current {
        results.push(equation);
    }
    for (index, equation) in results.iter_mut().enumerate() {
        equation.id = Some((start_id + index as i32).to_string());
    }
    results
}
