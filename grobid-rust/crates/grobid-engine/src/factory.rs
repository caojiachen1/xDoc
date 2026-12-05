//! `org.grobid.core.engines.EngineParsers` / model factory: one place that
//! maps a model name to the `.wapiti` file under `grobid-home`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use grobid_crf::CrfModel;

pub struct ModelFactory {
    home: PathBuf,
    cache: HashMap<String, Rc<CrfModel>>,
}

impl ModelFactory {
    pub fn new(grobid_home: impl AsRef<Path>) -> Self {
        Self {
            home: grobid_home.as_ref().to_path_buf(),
            cache: HashMap::new(),
        }
    }

    pub fn path_for(&self, model: &str) -> PathBuf {
        self.home.join("models").join(model).join("model.wapiti")
    }

    pub fn get(&mut self, model: &str) -> Result<Rc<CrfModel>, String> {
        if let Some(cached) = self.cache.get(model) {
            return Ok(cached.clone());
        }
        let path = self.path_for(model);
        let loaded = CrfModel::load(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let loaded = Rc::new(loaded);
        self.cache.insert(model.to_string(), loaded.clone());
        Ok(loaded)
    }
}

/// `EngineParsers` groups the parsers that share a model directory.
pub struct EngineParsers {
    pub factory: ModelFactory,
}

impl EngineParsers {
    pub fn new(grobid_home: impl AsRef<Path>) -> Self {
        Self {
            factory: ModelFactory::new(grobid_home),
        }
    }
}
