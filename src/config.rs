use crate::platform;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingLauncherUpdate {
    pub version: String,
    pub staged_path: PathBuf,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_api_base_url")]
    pub api_base_url: String,
    #[serde(default)]
    pub installed_version: Option<String>,
    #[serde(default)]
    pub installed_path: Option<PathBuf>,
    #[serde(default)]
    pub last_checked: Option<String>,
    #[serde(default)]
    pub pending_launcher_update: Option<PendingLauncherUpdate>,
}

fn default_api_base_url() -> String {
    "https://jipipe.hki-jena.de".to_string()
}

impl Default for Config {
    fn default() -> Self {
        Config {
            api_base_url: default_api_base_url(),
            installed_version: None,
            installed_path: None,
            last_checked: None,
            pending_launcher_update: None,
        }
    }
}

impl Config {
    pub fn load() -> Config {
        let path = platform::config_path();
        match fs::read_to_string(&path) {
            Ok(content) => serde_json::from_str(&content).unwrap_or_else(|e| {
                eprintln!("Warning: Failed to parse config at {:?}: {}, using defaults", path, e);
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = platform::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        fs::write(&path, content)?;
        Ok(())
    }

    pub fn is_instance_installed(&self) -> bool {
        self.installed_path
            .as_ref()
            .map(|p| p.exists() && p.is_dir())
            .unwrap_or(false)
    }

    /// Returns the stored pending-update info and clears the flag,
    /// so callers can persist the cleared state.
    pub fn take_pending_launcher_update(&mut self) -> Option<PendingLauncherUpdate> {
        self.pending_launcher_update.take()
    }

    pub fn set_pending_launcher_update(&mut self, pending: PendingLauncherUpdate) {
        self.pending_launcher_update = Some(pending);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = Config::default();
        assert_eq!(config.api_base_url, "https://jipipe.hki-jena.de");
        assert!(config.installed_version.is_none());
        assert!(config.installed_path.is_none());
    }

    #[test]
    fn test_config_serialize_deserialize() {
        let config = Config {
            api_base_url: "https://example.com".to_string(),
            installed_version: Some("6.0.0-snapshot123".to_string()),
            installed_path: Some(PathBuf::from("/tmp/jipipe")),
            last_checked: Some("2026-09-14T10:00:00Z".to_string()),
            ..Config::default()
        };
        let json = serde_json::to_string(&config).unwrap();
        let deserialized: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.api_base_url, "https://example.com");
        assert_eq!(deserialized.installed_version, Some("6.0.0-snapshot123".to_string()));
    }

    #[test]
    fn test_config_deserialize_with_defaults() {
        let json = r#"{}"#;
        let config: Config = serde_json::from_str(json).unwrap();
        assert_eq!(config.api_base_url, "https://jipipe.hki-jena.de");
        assert!(config.installed_version.is_none());
    }

    #[test]
    fn test_is_instance_installed_false_for_none() {
        let config = Config::default();
        assert!(!config.is_instance_installed());
    }

    #[test]
    fn test_is_instance_installed_false_for_nonexistent() {
        let config = Config {
            installed_path: Some(PathBuf::from("/nonexistent/path/that/does/not/exist")),
            ..Config::default()
        };
        assert!(!config.is_instance_installed());
    }

    #[test]
    fn config_without_pending_key_deserializes() {
        // Files written by the current 2.0.0 release have no such key.
        let json = r#"{"api_base_url":"https://jipipe.hki-jena.de"}"#;
        let config: Config = serde_json::from_str(json).unwrap();
        assert!(config.pending_launcher_update.is_none());
    }

    #[test]
    fn pending_flag_round_trips() {
        let mut config = Config::default();
        config.set_pending_launcher_update(PendingLauncherUpdate {
            version: "2.1.0".to_string(),
            staged_path: PathBuf::from("/tmp/staged/jipipe-launcher"),
            sha256: "abc123def456".to_string(),
        });
        let json = serde_json::to_string(&config).unwrap();
        let deserialized: Config = serde_json::from_str(&json).unwrap();
        let pending = deserialized
            .pending_launcher_update
            .expect("pending flag should round-trip");
        assert_eq!(pending.version, "2.1.0");
        assert_eq!(pending.staged_path, PathBuf::from("/tmp/staged/jipipe-launcher"));
        assert_eq!(pending.sha256, "abc123def456");
    }

    #[test]
    fn take_pending_launcher_update_returns_value_and_clears() {
        let mut config = Config::default();
        config.set_pending_launcher_update(PendingLauncherUpdate {
            version: "2.1.0".to_string(),
            staged_path: PathBuf::from("/tmp/staged/jipipe-launcher"),
            sha256: "abc123def456".to_string(),
        });
        let taken = config.take_pending_launcher_update();
        assert_eq!(
            taken.as_ref().map(|p| p.version.as_str()),
            Some("2.1.0")
        );
        assert!(config.pending_launcher_update.is_none());
        assert!(config.take_pending_launcher_update().is_none());
    }
}
