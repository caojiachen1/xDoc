//! `org.grobid.core.GrobidModels` — the model registry.
//!
//! Only the registry part is reproduced: each model name maps to the folder under
//! `grobid-home/models` that holds its `model.wapiti`. The Java enum also carries
//! a lazily resolved absolute path and a Wapiti/fastText engine flag; both are
//! derived here instead of cached, because Rust needs no global singleton.

/// `GrobidModels` entries: `(enum name, folder name)`.
pub const MODELS: &[(&str, &str)] = &[
    ("AFFILIATION_ADDRESS", "affiliation-address"),
    ("SEGMENTATION", "segmentation"),
    ("SEGMENTATION_ARTICLE_LIGHT", "segmentation/article/light"),
    ("SEGMENTATION_ARTICLE_LIGHT_REF", "segmentation/article/light-ref"),
    ("SEGMENTATION_SDO_IETF", "segmentation/sdo/ietf"),
    ("SEGMENTATION_SDO_3GPP", "segmentation/sdo/3gpp"),
    ("CITATION", "citation"),
    ("REFERENCE_SEGMENTER", "reference-segmenter"),
    ("DATE", "date"),
    ("DICTIONARIES_LEXICAL_ENTRIES", "dictionaries-lexical-entries"),
    ("DICTIONARIES_SENSE", "dictionaries-sense"),
    ("MONOGRAPH", "monograph"),
    ("ENTITIES_CHEMISTRY", "entities/chemistry"),
    ("FULLTEXT", "fulltext"),
    ("SHORTTEXT", "shorttext"),
    ("FIGURE", "figure"),
    ("TABLE", "table"),
    ("HEADER", "header"),
    ("HEADER_ARTICLE_LIGHT", "header/article/light"),
    ("HEADER_ARTICLE_LIGHT_REF", "header/article/light-ref"),
    ("HEADER_SDO_3GPP", "header/sdo/3gpp"),
    ("HEADER_SDO_IETF", "header/sdo/ietf"),
    ("NAMES_CITATION", "name/citation"),
    ("NAMES_HEADER", "name/header"),
    ("PATENT_PATENT", "patent/patent"),
    ("PATENT_NPL", "patent/npl"),
    ("PATENT_CITATION", "patent/citation"),
    ("PATENT_STRUCTURE", "patent/structure"),
    ("PATENT_EDIT", "patent/edit"),
    ("ENTITIES_NER", "ner"),
    ("ENTITIES_NERFR", "nerfr"),
    ("ENTITIES_NERSENSE", "nersense"),
    ("ENTITIES_BIOTECH", "bio"),
    ("ASTRO", "astro"),
    ("SOFTWARE", "software"),
    ("DATASEER", "dataseer"),
    ("FUNDING_ACKNOWLEDGEMENT", "funding-acknowledgement"),
    ("INFRASTRUCTURE", "infrastructure"),
    ("DUMMY", "none"),
    ("LICENSE", "license"),
    ("COPYRIGHT", "copyright"),
];

/// `GrobidModels.DUMMY_FOLDER_LABEL`
pub const DUMMY_FOLDER_LABEL: &str = "none";

/// `GrobidModels.Flavor`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavor {
    Blank,
    ArticleLight,
    ArticleLightWithReferences,
    Sdo3gpp,
    Ietf,
}

impl Flavor {
    pub fn label(self) -> &'static str {
        match self {
            Flavor::Blank => "blank",
            Flavor::ArticleLight => "article/light",
            Flavor::ArticleLightWithReferences => "article/light-ref",
            Flavor::Sdo3gpp => "sdo/3gpp",
            Flavor::Ietf => "sdo/ietf",
        }
    }

    pub fn plain_label(self) -> String {
        self.label().replace('/', "_")
    }

    pub fn from_label(text: &str) -> Option<Flavor> {
        [
            Flavor::Blank,
            Flavor::ArticleLight,
            Flavor::ArticleLightWithReferences,
            Flavor::Sdo3gpp,
            Flavor::Ietf,
        ]
        .into_iter()
        .find(|flavor| flavor.label().eq_ignore_ascii_case(text))
    }
}

/// Folder name for a `GrobidModels` constant, or `None` for an unknown name.
pub fn folder(name: &str) -> Option<&'static str> {
    MODELS
        .iter()
        .find(|(model, _)| *model == name)
        .map(|(_, folder)| *folder)
}

/// Relative path of the Wapiti model file for a folder, as Java builds it:
/// `<model>/<engine>` without the `.wapiti` suffix is the model name, so the file
/// is `<models>/<folder>/model.wapiti`.
pub fn model_file(folder: &str) -> String {
    format!("{folder}/model.wapiti")
}
