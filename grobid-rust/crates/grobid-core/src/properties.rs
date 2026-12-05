//! `org.grobid.core.utilities.GrobidProperties` — the small part the Rust port
//! needs: where `grobid-home` is, where models and native libraries live.
//!
//! Java resolves this through a singleton plus a `grobid-home` system property.
//! Here it is an explicit value: every parser takes it, nothing is global.

use std::path::{Path, PathBuf};

use crate::models;

#[derive(Clone, Debug)]
pub struct GrobidProperties {
    pub grobid_home: PathBuf,
}

impl GrobidProperties {
    /// Java throws when `grobid-home` is missing; so do we, early.
    pub fn new(grobid_home: impl AsRef<Path>) -> Result<GrobidProperties, String> {
        let grobid_home = grobid_home.as_ref().to_path_buf();
        if !grobid_home.is_dir() {
            return Err(format!(
                "grobid-home not found: {}",
                grobid_home.display()
            ));
        }
        Ok(GrobidProperties { grobid_home })
    }

    /// `GROBID_HOME` environment variable, else the conventional sibling layout.
    pub fn find() -> Result<GrobidProperties, String> {
        if let Ok(home) = std::env::var("GROBID_HOME") {
            return GrobidProperties::new(home);
        }
        Err("GROBID_HOME is not set; pass --grobid-home".to_string())
    }

    pub fn get_grobid_home(&self) -> &Path {
        &self.grobid_home
    }

    pub fn get_models_dir(&self) -> PathBuf {
        self.grobid_home.join("models")
    }

    /// `GrobidProperties.getModelPath` for a folder name.
    pub fn model_path_from_folder(&self, folder: &str) -> PathBuf {
        self.get_models_dir().join(models::model_file(folder))
    }

    /// `GrobidProperties.getModelPath` for a `GrobidModels` constant.
    pub fn model_path(&self, name: &str) -> Option<PathBuf> {
        models::folder(name).map(|folder| self.model_path_from_folder(folder))
    }

    pub fn get_native_lib_dir(&self) -> PathBuf {
        self.grobid_home.join("lib").join(native_platform())
    }

    pub fn get_pdfalto_path(&self) -> PathBuf {
        self.grobid_home
            .join("pdfalto")
            .join(native_platform())
            .join("pdfalto")
    }
}

/// `GrobidProperties.getNativeLibraryFolderName` — the JVM-dependent folder the
/// shipped distributions use.
pub fn native_platform() -> &'static str {
    if cfg!(target_os = "windows") {
        "win-64"
    } else if cfg!(target_os = "macos") {
        "mac-64"
    } else {
        "linux-64"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_models_under_grobid_home() {
        let home = std::env::temp_dir();
        let props = GrobidProperties::new(&home).expect("temp dir exists");
        assert_eq!(
            props.model_path("HEADER").unwrap(),
            home.join("models").join("header").join("model.wapiti")
        );
        assert_eq!(
            props.model_path("NAMES_HEADER").unwrap(),
            home.join("models").join("name").join("header").join("model.wapiti")
        );
        assert!(props.model_path("UNKNOWN").is_none());
    }
}
