//! Port of `org.grobid.core.engines`: the parsers that turn a `Document` into
//! labelled structures.
//!
//! Implemented so far (see `MIGRATION.md` for the full matrix):
//! * `HeaderParser.getSectionHeaderFeatured` -> [`header::section_header_featured`]
//! * `FeaturesVectorHeader` / `FeatureFactory` -> [`features`]

pub mod affiliation;
pub mod author;
pub mod bodyassembly;
pub mod callout;
pub mod cascade;
pub mod citation;
pub mod date;
pub mod features;
pub mod figure;
pub mod factory;
pub mod fulltext;
pub mod labelutils;
pub mod lang;
pub mod funding;
pub mod grobid_main;
pub mod header;
pub mod headerparse;
pub mod monograph;
pub mod pdf_analyzer;
pub mod process;
pub mod references;
pub mod segmentation;
pub mod structure;
pub mod table;
pub mod tei;
pub mod tokenization;
pub mod vectors;
pub mod visualization;

pub use features::{FeatureFactory, FeaturesVectorHeader};
pub use fulltext::{
    get_body_text_featured, get_body_text_featured_with_callout,
    get_body_text_featured_with_callout_info, infer_bib_ref_callout_info,
    infer_bib_ref_callout_type,
};
pub use header::{section_header_featured, HeaderSection};
pub use references::{get_extraction_result, get_references_section_featured, ReferenceEntry};
pub use segmentation::get_all_lines_featured;
pub use structure::general_result_segmentation;
pub use vectors::{
    add_features_date, FeaturesVectorAffiliationAddress, FeaturesVectorChemicalEntity,
    FeaturesVectorCitation, FeaturesVectorDate, FeaturesVectorFigure, FeaturesVectorFulltext,
    FeaturesVectorFunding, FeaturesVectorMonograph, FeaturesVectorName, FeaturesVectorReference,
    FeaturesVectorReferenceSegmenter, FeaturesVectorSegmentation,
};
