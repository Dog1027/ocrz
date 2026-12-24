use serde::Deserialize;
use std::ffi::OsString;
use std::path::PathBuf;

const APP: &str = "ocrz0u44";

#[derive(Debug, Clone, PartialEq, Deserialize)]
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

/// `~/.config/ocrz0u44/config.toml`. The file is optional and never created.
fn config_file() -> Option<PathBuf> {
    let dir = base_dir(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::home_dir(),
        ".config",
    )?;
    Some(dir.join(APP).join("config.toml"))
}

/// `~/.cache/ocrz0u44`, which can be deleted at any time.
pub fn models_dir() -> Option<PathBuf> {
    let dir = base_dir(
        std::env::var_os("XDG_CACHE_HOME"),
        std::env::home_dir(),
        ".cache",
    )?;
    Some(dir.join(APP))
}

/// Resolves an XDG base directory. The specification says to ignore relative
/// paths in the variables.
fn base_dir(variable: Option<OsString>, home: Option<PathBuf>, default: &str) -> Option<PathBuf> {
    variable
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| Some(home.filter(|path| path.is_absolute())?.join(default)))
}

impl Config {
    pub fn load() -> Result<Self, String> {
        let Some(path) = config_file() else {
            return Ok(Self::default());
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text)
                .map_err(|e| format!("Invalid config file {}:\n{e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_xdg_rules() {
        let home = || Some(PathBuf::from("/home/me"));
        let dir =
            |variable: Option<&str>, home| base_dir(variable.map(OsString::from), home, ".cache");
        assert_eq!(dir(None, home()), Some("/home/me/.cache".into()));
        assert_eq!(dir(Some("/data"), home()), Some("/data".into()));
        assert_eq!(
            dir(Some("relative"), home()),
            Some("/home/me/.cache".into())
        );
        assert_eq!(dir(Some(""), home()), Some("/home/me/.cache".into()));
        assert_eq!(dir(None, None), None);
    }

    #[test]
    fn example_file_matches_the_defaults() {
        let example: Config = toml::from_str(include_str!("../config.example.toml")).unwrap();
        assert_eq!(example, Config::default());
    }
}
