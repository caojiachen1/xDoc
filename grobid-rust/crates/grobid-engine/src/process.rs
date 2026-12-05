//! `org.grobid.core.engines.ProcessPdfToXml` / `ProcessRunner`: run pdfalto as
//! an external process and return the generated ALTO path.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Locate the packaged pdfalto binary under `grobid-home`.
pub fn pdfalto_path(grobid_home: &Path) -> Option<PathBuf> {
    let candidates = [
        "pdfalto/win-64/pdfalto/pdfalto.exe",
        "pdfalto/win-64/pdfalto.exe",
        "pdfalto/linux-64/pdfalto/pdfalto",
        "pdfalto/linux-64/pdfalto",
        "pdfalto/osx-64/pdfalto",
    ];
    candidates
        .iter()
        .map(|candidate| grobid_home.join(candidate))
        .find(|candidate| candidate.is_file())
}

/// Run `pdfalto -q -blocks -noImage <pdf> <alto>` and return the ALTO path.
pub fn pdf_to_alto(
    grobid_home: &Path,
    pdf: &Path,
    out_dir: &Path,
) -> Result<PathBuf, String> {
    let binary = pdfalto_path(grobid_home)
        .ok_or_else(|| format!("pdfalto not found under {}", grobid_home.display()))?;
    let stem = pdf
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or_else(|| format!("invalid pdf name: {}", pdf.display()))?;
    let alto = out_dir.join(format!("{stem}.alto.xml"));
    let status = Command::new(&binary)
        .arg("-q")
        .arg("-blocks")
        .arg("-noImage")
        .arg(pdf)
        .arg(&alto)
        .status()
        .map_err(|error| format!("{}: {error}", binary.display()))?;
    if !status.success() {
        return Err(format!("pdfalto exited with {status}"));
    }
    Ok(alto)
}

/// `ProcessRunner` wrapper used by the CLI: run an arbitrary console command
/// and capture stdout/stderr.
pub fn run(command: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(command)
        .args(args)
        .output()
        .map_err(|error| format!("{command}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{command} exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_packaged_pdfalto() {
        let home = Path::new(r"D:\Codebase\xDoc\src-tauri\target\grobid_assets\grobid-0.9.1\grobid-home");
        if home.is_dir() {
            assert!(pdfalto_path(home).is_some());
        }
    }
}
