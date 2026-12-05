//! A Rust port of GROBID's core library.
//!
//! Module layout follows the Java packages so a class can be found by name:
//!
//! | Java                                    | Rust                        |
//! |-----------------------------------------|-----------------------------|
//! | `org.grobid.core.layout.*`              | [`layout`]                  |
//! | `org.grobid.core.utilities.UnicodeUtil` | [`unicode`]                 |
//! | `org.grobid.core.utilities.TextUtilities` | [`unicode`]               |
//! | `org.grobid.core.analyzers.GrobidAnalyzer` | [`analyzer`]             |
//! | `org.grobid.core.lexicon.Lexicon`       | [`lexicon`]                 |

pub mod analyzer;
pub mod data;
pub mod exceptions;
pub mod layout;
pub mod io;
pub mod lexicon;
pub mod models;
pub mod properties;
pub mod sax;
pub mod unicode;
pub mod utilities;

pub use layout::{
    Block, BoundingBox, Document, DocumentPiece, DocumentPointer, LayoutToken, Page,
};
pub use lexicon::{Lexicon, OffsetPosition};
