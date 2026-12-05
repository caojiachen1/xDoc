//! `org.grobid.core.main` — the pieces of the command line layer that are not
//! process plumbing: locating `grobid-home` and parsing the arguments GROBID
//! accepts. The native `LibraryLoader` has no Rust equivalent because the CRF
//! runtime is pure Rust.

use std::path::{Path, PathBuf};

/// `GrobidMainArgs`.
#[derive(Clone, Debug, Default)]
pub struct GrobidMainArgs {
    pub grobid_home: Option<PathBuf>,
    pub input: Option<PathBuf>,
    pub output: Option<PathBuf>,
    pub process_header: bool,
    pub process_fulltext: bool,
    pub process_citations: bool,
    pub ator: bool,
    pub generate_ids: bool,
    pub generate_coordinates: Option<String>,
    pub consolidate_header: i32,
    pub consolidate_citations: i32,
    pub consolidate_funders: i32,
    pub include_raw_affiliations: bool,
    pub include_raw_citations: bool,
    pub include_raw_copyrights: bool,
    pub start_page: i32,
    pub end_page: i32,
    pub flavor: Option<String>,
}

impl GrobidMainArgs {
    /// Parse the long options used by `GrobidMain`; unknown flags are kept in
    /// `rest` so the caller can decide whether to fail.
    pub fn parse(args: &[String]) -> (Self, Vec<String>) {
        let mut parsed = Self {
            start_page: -1,
            end_page: -1,
            ..Self::default()
        };
        let mut rest = Vec::new();
        let mut index = 0usize;
        while index < args.len() {
            let value = |offset: usize| args.get(index + offset).cloned();
            match args[index].as_str() {
                "-gH" | "--grobid-home" => {
                    parsed.grobid_home = value(1).map(PathBuf::from);
                    index += 2;
                }
                "-dIn" | "--input" => {
                    parsed.input = value(1).map(PathBuf::from);
                    index += 2;
                }
                "-dOut" | "--output" => {
                    parsed.output = value(1).map(PathBuf::from);
                    index += 2;
                }
                "-exe" | "--process" => {
                    match value(1).as_deref() {
                        Some("processHeader") => parsed.process_header = true,
                        Some("processFulltext") | Some("processFullText") => {
                            parsed.process_fulltext = true
                        }
                        Some("processCitation") => parsed.process_citations = true,
                        _ => {}
                    }
                    index += 2;
                }
                "--generateIDs" => {
                    parsed.generate_ids = true;
                    index += 1;
                }
                "--generateTeiCoordinates" => {
                    parsed.generate_coordinates = value(1);
                    index += 2;
                }
                "--consolidateHeader" => {
                    parsed.consolidate_header = value(1)
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    index += 2;
                }
                "--consolidateCitations" => {
                    parsed.consolidate_citations = value(1)
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    index += 2;
                }
                "--includeRawAffiliations" => {
                    parsed.include_raw_affiliations = true;
                    index += 1;
                }
                "--includeRawCitations" => {
                    parsed.include_raw_citations = true;
                    index += 1;
                }
                "--includeRawCopyrights" => {
                    parsed.include_raw_copyrights = true;
                    index += 1;
                }
                other => {
                    rest.push(other.to_string());
                    index += 1;
                }
            }
        }
        (parsed, rest)
    }
}

/// `GrobidHomeFinder`: `GROBID_HOME`, then the packaged layout next to the
/// binary, then `../grobid-home`.
pub fn find_grobid_home(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = explicit {
        if path.is_dir() {
            return Some(path.to_path_buf());
        }
    }
    if let Some(value) = std::env::var_os("GROBID_HOME") {
        let path = PathBuf::from(value);
        if path.is_dir() {
            return Some(path);
        }
    }
    let mut candidates = Vec::new();
    if let Ok(current) = std::env::current_exe() {
        if let Some(parent) = current.parent() {
            candidates.push(parent.join("grobid-home"));
            candidates.push(parent.join("../grobid-home"));
        }
    }
    candidates.push(PathBuf::from("../grobid-home"));
    candidates.push(PathBuf::from("grobid-home"));
    candidates.into_iter().find(|path| path.is_dir())
}

/// `LibraryLoader`: the Java class loads `libwapiti`; the Rust port does not
/// need it, but callers that probe the native library still get an answer.
pub fn native_library_path(grobid_home: &Path) -> Option<PathBuf> {
    let candidates = [
        "lib/win-64/libwapiti.dll",
        "lib/linux-64/libwapiti.so",
        "lib/osx-64/libwapiti.dylib",
    ];
    candidates
        .iter()
        .map(|candidate| grobid_home.join(candidate))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_grobid_main_args() {
        let args: Vec<String> = ["-gH", "/tmp/gh", "-exe", "processFullText", "-dIn", "/tmp/in"]
            .iter()
            .map(|value| value.to_string())
            .collect();
        let (parsed, rest) = GrobidMainArgs::parse(&args);
        assert_eq!(parsed.grobid_home, Some(PathBuf::from("/tmp/gh")));
        assert!(parsed.process_fulltext);
        assert!(rest.is_empty());
    }
}
