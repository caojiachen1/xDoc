//! Native Rust replacement for the GROBID service used by xDoc.
//!
//! Three passes share one PDFium extraction:
//! 1. header CRF + front-matter heuristics → title/authors/abstract/date/DOI
//! 2. layout + heading heuristics → sections/figures/tables/equations
//! 3. reference section segmentation + bibliographic parsing
//!
//! The JVM remains available only through the explicit oracle path; production
//! parsing never spawns a worker.

mod back_matter;
mod doc;
mod references;
mod structure;

use std::path::Path;

use crate::commands::grobid::{
    GrobidAuthorOutput, GrobidDateOutput, GrobidDocumentOutput, GrobidMetadataOutput,
    GrobidRefOutput, GrobidVenueOutput,
};
use crate::commands::title_crf;

/// Re-run field extraction for one already-segmented reference. Used to
/// repair caches written by older parser versions without touching the PDF.
pub(crate) fn reparse_reference(raw: &str, index: usize) -> GrobidRefOutput {
    references::reparse_reference(raw, index)
}

pub(crate) fn parse_document(path: &Path) -> Result<GrobidDocumentOutput, String> {
    let started = std::time::Instant::now();
    let header = match title_crf::extract_header(path) {
        Ok(header) => header,
        Err(e) => {
            eprintln!("[grobid-rust] header pass failed, continuing with body: {e}");
            title_crf::HeaderResult::default()
        }
    };
    let lines = doc::load_lines(path)?;
    let body_font = doc::median_font_size(&lines);
    let ref_start = references::reference_start(&lines);

    let (mut refs, references_parsed) = references::extract_references(&lines);
    let structure = structure::extract_structure(&lines, ref_start, body_font);
    let back_matter = back_matter::extract_back_matter(&lines, ref_start.unwrap_or(lines.len()), body_font);
    let citation_contexts = references::citation_contexts(&structure.sections, &refs);
    for (reference, (count, cited_by)) in refs.iter_mut().zip(citation_contexts) {
        reference.citation_count = count;
        reference.cited_by = cited_by;
    }

    let metadata = GrobidMetadataOutput {
        title: header.title,
        authors: header
            .authors
            .into_iter()
            .map(|a| GrobidAuthorOutput {
                first_name: a.first_name,
                middle_name: a.middle_name,
                last_name: a.last_name,
                full_name: a.full_name,
                email: a.email,
                affiliation: a.affiliation,
                identifier: a.identifier,
            })
            .collect(),
        abstract_text: header.abstract_text,
        date: header.date.map(|d| GrobidDateOutput {
            year: d.year,
            month: d.month,
            day: d.day,
            raw: d.raw,
        }),
        doi: header.doi,
        venue: header.venue.map(|v| GrobidVenueOutput {
            name: v.name,
            volume: v.volume,
            issue: v.issue,
            pages: v.pages,
            publisher: v.publisher,
        }),
        keywords: header.keywords,
        affiliations: header.affiliations,
        funding: back_matter.funding,
        acknowledgements: back_matter.acknowledgements,
        license: back_matter.license,
        data_availability: back_matter.data_availability,
        author_contributions: back_matter.author_contributions,
        conflicts: back_matter.conflicts,
    };

    let has_content = metadata.title.as_ref().is_some_and(|t| !t.trim().is_empty())
        || !structure.sections.is_empty()
        || !refs.is_empty();
    if !has_content {
        return Err(format!(
            "native parser produced no usable content for {}",
            path.display()
        ));
    }

    eprintln!(
        "[grobid-rust] parsed {} in {}ms: {} authors, {} sections, {} figures, {} tables, {} equations, {} refs",
        path.display(),
        started.elapsed().as_millis(),
        metadata.authors.len(),
        structure.sections.len(),
        structure.figures.len(),
        structure.tables.len(),
        structure.equations.len(),
        refs.len()
    );

    Ok(GrobidDocumentOutput {
        metadata,
        sections: structure.sections,
        figures: structure.figures,
        tables: structure.tables,
        equations: structure.equations,
        structure_coordinates: structure.coordinates,
        references: refs,
        references_parsed,
    })
}

/// Diagnostic helper for the calibration harness: dump the exact line stream
/// the heuristics see (page/block/line/text/font/geometry).
pub(crate) fn debug_lines_json(path: &Path) -> Result<String, String> {
    let lines = doc::load_lines(path)?;
    serde_json::to_string_pretty(&lines).map_err(|e| format!("serialize lines: {e}"))
}

/// Structure-only re-parse. Header/references are normally supplied by the
/// caller from cache, so this only walks the body.
pub(crate) fn parse_structure(
    path: &Path,
) -> Result<
    (
        Vec<crate::commands::grobid::GrobidSectionOutput>,
        Vec<crate::commands::grobid::GrobidFigureOutput>,
        Vec<crate::commands::grobid::GrobidTableOutput>,
        Vec<crate::commands::grobid::GrobidEquationOutput>,
        Vec<crate::commands::grobid::GrobidStructureCoordinate>,
    ),
    String,
> {
    let lines = doc::load_lines(path)?;
    let body_font = doc::median_font_size(&lines);
    let ref_start = references::reference_start(&lines);
    let structure = structure::extract_structure(&lines, ref_start, body_font);
    Ok((
        structure.sections,
        structure.figures,
        structure.tables,
        structure.equations,
        structure.coordinates,
    ))
}
