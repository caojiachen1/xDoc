//! `org.grobid.core.utilities.IOUtilities` — file helpers.
//!
//! The interesting part for parity is the encoding: Java reads UTF-8 with
//! `REPLACE` on malformed input, which several shipped gazetteers depend on, so
//! every read here goes through `String::from_utf8_lossy`.

use std::io::Read;
use std::path::{Path, PathBuf};

/// `IOUtilities.readFile`-style read with UTF-8 replacement on malformed bytes.
pub fn read_file(path: impl AsRef<Path>) -> Result<String, String> {
    let path = path.as_ref();
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Every regular file with the given extension, sorted, non-recursive.
pub fn list_files(dir: impl AsRef<Path>, extension: &str) -> Result<Vec<PathBuf>, String> {
    let dir = dir.as_ref();
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            path.extension()
                .map(|ext| ext.eq_ignore_ascii_case(extension))
                .unwrap_or(false)
        })
        .collect();
    files.sort();
    Ok(files)
}

pub fn ensure_dir(path: impl AsRef<Path>) -> Result<(), String> {
    let path = path.as_ref();
    std::fs::create_dir_all(path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn write_file(path: impl AsRef<Path>, contents: &str) -> Result<(), String> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }
    std::fs::write(path, contents).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_with_replacement_instead_of_failing() {
        let dir = std::env::temp_dir().join("grobid-rs-io-test");
        ensure_dir(&dir).unwrap();
        let path = dir.join("latin1.txt");
        std::fs::write(&path, b"caf\xe9\n").unwrap();
        assert_eq!(read_file(&path).unwrap(), "caf\u{FFFD}\n");
        std::fs::remove_file(&path).ok();
    }
}
