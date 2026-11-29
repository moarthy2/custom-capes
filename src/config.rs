use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::MOD_ID;

pub const DEFAULT_BASE_URL: &str = "https://moarthy2.github.io/moarthy2/";
pub const DEFAULT_MIRROR_URL: &str = "https://cdn.jsdelivr.net/gh/moarthy2/moarthy2@main/";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NameFallback {
    #[default]
    #[serde(rename = "always")]
    Always,
    #[serde(rename = "offline-only")]
    OfflineOnly,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub enabled: bool,
    pub show_own_cape: bool,
    pub show_others_capes: bool,
    pub prefer_official_cape: bool,
    pub name_fallback: NameFallback,
    pub base_url: String,
    pub mirror_url: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            show_own_cape: true,
            show_others_capes: true,
            prefer_official_cape: false,
            name_fallback: NameFallback::Always,
            base_url: DEFAULT_BASE_URL.to_owned(),
            mirror_url: DEFAULT_MIRROR_URL.to_owned(),
        }
    }
}

impl Config {
    pub fn sanitized(mut self) -> Self {
        self.base_url = normalize_url(&self.base_url, DEFAULT_BASE_URL);
        self.mirror_url = normalize_url(&self.mirror_url, DEFAULT_MIRROR_URL);
        self
    }
}

pub fn config_path(instance_dir: &Path) -> PathBuf {
    instance_dir.join("config").join(MOD_ID).join("config.json")
}

pub fn instance_dir() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("HORIZON_HOME") {
        let home = PathBuf::from(home);
        if home.is_dir() {
            return Some(home);
        }
    }
    let cwd = std::env::current_dir().ok()?;
    (cwd.join("horizon-skins.json").is_file() || cwd.join("options.txt").is_file()).then_some(cwd)
}

pub fn load_or_default(instance_dir: &Path) -> Config {
    let path = config_path(instance_dir);
    match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice::<Config>(&bytes) {
            Ok(config) => config.sanitized(),
            Err(error) => {
                eprintln!("[custom_capes] invalid config: {error}");
                Config::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let config = Config::default();
            if let Err(error) = write_default(instance_dir, &config) {
                eprintln!("[custom_capes] could not write default config: {error}");
            }
            config
        }
        Err(error) => {
            eprintln!("[custom_capes] could not read config: {error}");
            Config::default()
        }
    }
}

pub fn write_default(instance_dir: &Path, config: &Config) -> std::io::Result<()> {
    let path = config_path(instance_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(config).map_err(std::io::Error::other)?;
    std::fs::write(path, bytes)
}

fn normalize_url(value: &str, fallback: &str) -> String {
    let value = value.trim();
    if value.starts_with("https://") && !value.chars().any(char::is_whitespace) {
        let mut value = value.to_owned();
        if !value.ends_with('/') {
            value.push('/');
        }
        value
    } else {
        fallback.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{Config, NameFallback};

    #[test]
    fn defaults_are_camel_case_and_valid() {
        let config = Config::default();
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains("\"showOwnCape\":true"));
        assert!(json.contains("\"nameFallback\":\"always\""));
        let parsed: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, config);
    }

    #[test]
    fn offline_only_round_trips() {
        let config = Config {
            name_fallback: NameFallback::OfflineOnly,
            ..Config::default()
        };
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains("\"nameFallback\":\"offline-only\""));
        let parsed: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.name_fallback, NameFallback::OfflineOnly);
    }

    #[test]
    fn urls_are_https_and_end_in_slash() {
        let config = Config {
            base_url: "http://example.com".to_owned(),
            mirror_url: "https://cdn.example.com/base".to_owned(),
            ..Config::default()
        };
        let config = config.sanitized();
        assert_eq!(config.base_url, super::DEFAULT_BASE_URL);
        assert_eq!(config.mirror_url, "https://cdn.example.com/base/");
    }
}
