//! `org.grobid.core.analyzers.PDFAnalyzer`: page/block statistics used by the
//! consolidation and visualization helpers.

use grobid_core::layout::Document;

#[derive(Clone, Debug, Default)]
pub struct PdfStatistics {
    pub pages: usize,
    pub blocks: usize,
    pub tokens: usize,
    pub characters: usize,
    pub average_token_length: f64,
    pub language: Option<String>,
}

pub fn analyze(doc: &Document) -> PdfStatistics {
    let tokens = &doc.tokenizations;
    let characters: usize = tokens.iter().map(|token| token.text.chars().count()).sum();
    let visible = tokens
        .iter()
        .filter(|token| !token.text.trim().is_empty())
        .count();
    PdfStatistics {
        pages: doc.pages.len(),
        blocks: doc.blocks.len(),
        tokens: visible,
        characters,
        average_token_length: if visible == 0 {
            0.0
        } else {
            characters as f64 / visible as f64
        },
        language: doc.language.clone(),
    }
}

/// `PDFAnalyzer.isTextual`: true when the page has real text, not just images.
pub fn is_textual(doc: &Document) -> bool {
    doc.tokenizations
        .iter()
        .filter(|token| token.text.chars().any(|ch| ch.is_alphanumeric()))
        .count()
        > 20
}
