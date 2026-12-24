use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub base_url: String,
    pub model: String,
    pub target_language: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            base_url: "http://localhost:52625/v1".into(),
            model: "translategemma:4b".into(),
            target_language: "Traditional Chinese (zh-TW)".into(),
        }
    }
}

/// The project folder, which holds the config file and the models. The path is
/// fixed at compile time, so rebuild after moving the folder.
pub fn project_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

pub fn models_dir() -> PathBuf {
    project_dir().join("models")
}

impl Config {
    pub fn load() -> Result<Self, String> {
        let path = project_dir().join("config.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text)
                .map_err(|e| format!("Invalid config file {}:\n{e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
        }
    }
}
