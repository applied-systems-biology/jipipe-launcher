use crate::channel;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Linux,
    Macos,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchMode {
    Jipipe,
    Imagej,
}

pub fn current_platform() -> Platform {
    #[cfg(target_os = "windows")]
    { Platform::Windows }
    #[cfg(target_os = "linux")]
    { Platform::Linux }
    #[cfg(target_os = "macos")]
    { Platform::Macos }
}

pub fn detect_mode_from_name(binary_name: &str) -> Option<LaunchMode> {
    let name = binary_name.to_lowercase();
    if name.contains("imagej") {
        Some(LaunchMode::Imagej)
    } else if name.contains("jipipe") {
        Some(LaunchMode::Jipipe)
    } else {
        None
    }
}

pub fn data_dir() -> PathBuf {
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join(channel::DATA_DIR_NAME)
}

pub fn config_path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn instance_dir() -> PathBuf {
    data_dir().join("instances").join(channel::INSTANCE_DIR_NAME)
}

pub fn instance_temp_dir() -> PathBuf {
    instance_temp_dir_for(&instance_dir())
}

/// The `<name>-temp` sibling of an instance directory: the temp dir that
/// pairs with it during installs. `instance_temp_dir()` builds on this so
/// the rule lives in one place, and the install swap in `instance.rs` derives
/// the same sibling from the instance dir it is given; an instance.rs test
/// pins both derivations to this rule (work item #14).
pub fn instance_temp_dir_for(instance_dir: &Path) -> PathBuf {
    match instance_dir.file_name() {
        Some(name) => instance_dir.with_file_name(format!("{}-temp", name.to_string_lossy())),
        None => instance_dir.to_path_buf(),
    }
}

pub fn jaunch_executable_name(mode: LaunchMode) -> &'static str {
    match (current_platform(), mode) {
        (Platform::Linux, LaunchMode::Jipipe) => "jipipe-linux-x64",
        (Platform::Linux, LaunchMode::Imagej) => "fiji-linux-x64",
        (Platform::Windows, LaunchMode::Jipipe) => "jipipe-windows-x64-gui.exe",
        (Platform::Windows, LaunchMode::Imagej) => "ImageJ-win64.exe",
        (Platform::Macos, LaunchMode::Jipipe) => "jipipe-macos-arm64",
        (Platform::Macos, LaunchMode::Imagej) => "Contents/MacOS/ImageJ-macosx",
    }
}

pub fn download_filter() -> &'static str {
    match current_platform() {
        Platform::Linux => "Linux64.tar.gz",
        Platform::Windows => "Win64.zip",
        Platform::Macos => "macOS.zip",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_mode_jipipe() {
        assert_eq!(detect_mode_from_name("jipipe-snapshot"), Some(LaunchMode::Jipipe));
    }

    #[test]
    fn test_detect_mode_imagej() {
        assert_eq!(detect_mode_from_name("imagej-jipipe-snapshot"), Some(LaunchMode::Imagej));
    }

    #[test]
    fn test_detect_mode_unknown() {
        assert_eq!(detect_mode_from_name("launcher"), None);
    }

    #[test]
    fn test_jaunch_executable_names() {
        let name = jaunch_executable_name(LaunchMode::Jipipe);
        assert!(!name.is_empty());
    }

    #[test]
    fn test_download_filter_nonempty() {
        assert!(!download_filter().is_empty());
    }

    #[test]
    fn test_instance_dir_is_channel_scoped() {
        let dir = instance_dir();
        assert!(dir.to_string_lossy().contains(channel::INSTANCE_DIR_NAME));
    }

    #[test]
    fn test_data_dir_is_channel_scoped() {
        let dir = data_dir();
        assert!(dir.ends_with(channel::DATA_DIR_NAME));
    }
}
