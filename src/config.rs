use crate::platform;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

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
    /// Whether the launcher may update JIPipe without asking first (the
    /// "Automatically update JIPipe" checkbox). Absent key → true, so
    /// configs written before this flag keep today's auto-update behavior.
    #[serde(default = "default_auto_update")]
    pub auto_update: bool,
    /// Release versions the user chose to skip ("Skip this version" in the
    /// update prompt): the prompt never re-appears for them. Absent key →
    /// empty, so configs written before this field keep working.
    #[serde(default)]
    pub skipped_versions: Vec<String>,
    /// Unix-epoch seconds before which the launcher must not re-attempt the
    /// launcher self-update. Set by the `--self-update` child after a failed
    /// apply — the one failure the user cannot see (the parent has already
    /// exited), where an immediate retry on the next launch would churn a
    /// fresh download into the same locked target. Absent or expired →
    /// attempts allowed; it is a cooldown, never a gate (work item #9).
    #[serde(default)]
    pub launcher_update_retry_after: Option<i64>,
}

fn default_auto_update() -> bool {
    true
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
            auto_update: default_auto_update(),
            skipped_versions: Vec::new(),
            launcher_update_retry_after: None,
        }
    }
}

impl Config {
    pub fn load() -> Config {
        Config::load_from(&platform::config_path())
    }

    /// Loads the config from an explicit path.
    ///
    /// `load()` delegates here; production behavior is identical. Explicit
    /// paths exist so callers — notably the `--self-update` child and its
    /// tests — can operate on a settings file without touching the real user
    /// config.
    pub fn load_from(path: &Path) -> Config {
        match fs::read_to_string(path) {
            Ok(content) => serde_json::from_str(&content).unwrap_or_else(|e| {
                eprintln!("Warning: Failed to parse config at {:?}: {}, using defaults", path, e);
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&platform::config_path())
    }

    /// Writes the config to an explicit path (see [`Config::load_from`]).
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        fs::write(path, content)?;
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
    fn skipped_versions_default_empty_for_old_configs() {
        // Files written before the skip feature have no such key.
        let config: Config = serde_json::from_str("{}").unwrap();
        assert!(config.skipped_versions.is_empty());
    }

    #[test]
    fn skipped_versions_round_trip() {
        let mut config = Config::default();
        config.skipped_versions = vec!["2.2.0".to_string(), "2.3.0".to_string()];
        let json = serde_json::to_string(&config).unwrap();
        let reloaded: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(reloaded.skipped_versions, vec!["2.2.0", "2.3.0"]);
    }

    #[test]
    fn config_without_auto_update_key_defaults_to_true() {
        // Files written by 2.1.1 have no such key: auto-update must stay on.
        let config: Config =
            serde_json::from_str(r#"{"api_base_url":"https://jipipe.hki-jena.de"}"#).unwrap();
        assert!(config.auto_update);
    }

    #[test]
    fn auto_update_false_round_trips() {
        let mut config = Config::default();
        config.auto_update = false;
        let json = serde_json::to_string(&config).unwrap();
        assert!(!serde_json::from_str::<Config>(&json).unwrap().auto_update);
    }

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
    fn config_without_retry_after_key_deserializes() {
        // Files written before the retry cooldown (≤ 2.1.3) have no such key.
        let json = r#"{"api_base_url":"https://jipipe.hki-jena.de"}"#;
        let config: Config = serde_json::from_str(json).unwrap();
        assert!(config.launcher_update_retry_after.is_none());
    }

    #[test]
    fn retry_after_round_trips() {
        let mut config = Config::default();
        config.launcher_update_retry_after = Some(1_800_000_000);
        let json = serde_json::to_string(&config).unwrap();
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(back.launcher_update_retry_after, Some(1_800_000_000));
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

    #[test]
    fn load_from_and_save_to_use_the_explicit_path() {
        // The explicit-path pair must never fall back to the real user
        // settings file: round-trip through a temp path and confirm the value
        // lands there.
        let path = std::env::temp_dir().join(format!(
            "jipipe-launcher-config-test-{}-{}.json",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = fs::remove_file(&path);

        // Missing file → defaults.
        let missing = Config::load_from(&path);
        assert_eq!(missing.api_base_url, "https://jipipe.hki-jena.de");

        let mut config = Config::default();
        config.installed_version = Some("6.0.0".to_string());
        config.save_to(&path).unwrap();

        let reloaded = Config::load_from(&path);
        assert_eq!(reloaded.installed_version, Some("6.0.0".to_string()));

        let _ = fs::remove_file(&path);
    }

    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
}
