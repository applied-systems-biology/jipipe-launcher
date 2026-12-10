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

/// The jaunch launcher for `mode`, RELATIVE to the installed instance
/// directory (callers join it onto the instance dir).
///
/// The macOS package (JIPipe-<version>-Prepackaged-macOS.zip) holds one
/// top-level `JIPipe <version>.app` whose contents the install flattens into
/// the instance root; the working jaunch launchers live nested under
/// `Contents/Resources/Fiji/` (work item #17, paths verified by dry-run: the
/// JIPipe one resolves to org.hkijena.jipipe.launcher.JIPipeLauncher, the
/// Fiji one to net.imagej.Main). The Fiji-root copy of the JIPipe launcher is
/// not usable (its configurator fails), so only the nested apps are targets.
pub fn jaunch_executable_name(mode: LaunchMode) -> &'static str {
    match (current_platform(), mode) {
        (Platform::Linux, LaunchMode::Jipipe) => "jipipe-linux-x64",
        (Platform::Linux, LaunchMode::Imagej) => "fiji-linux-x64",
        (Platform::Windows, LaunchMode::Jipipe) => "jipipe-windows-x64-gui.exe",
        (Platform::Windows, LaunchMode::Imagej) => "ImageJ-win64.exe",
        (Platform::Macos, LaunchMode::Jipipe) => {
            "Contents/Resources/Fiji/JIPipe.app/Contents/MacOS/jipipe-macos-arm64"
        }
        (Platform::Macos, LaunchMode::Imagej) => {
            "Contents/Resources/Fiji/Fiji.app/Contents/MacOS/fiji-macos-arm64"
        }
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

    /// The launch path is always RELATIVE to the instance directory
    /// (`launcher::launch_in` joins it onto the instance dir); an absolute
    /// path would silently ignore the install location.
    #[test]
    fn test_jaunch_executable_names_are_relative() {
        for mode in [LaunchMode::Jipipe, LaunchMode::Imagej] {
            let name = jaunch_executable_name(mode);
            assert!(!name.is_empty());
            assert!(
                !std::path::Path::new(name).is_absolute(),
                "jaunch executable name must be relative to the instance dir: {}",
                name
            );
        }
        assert_ne!(
            jaunch_executable_name(LaunchMode::Jipipe),
            jaunch_executable_name(LaunchMode::Imagej)
        );
    }

    /// macOS package contract (work item #17, verified against the shipped
    /// JIPipe-6.0.3083-Prepackaged-macOS.zip): the zip holds ONE top-level
    /// `JIPipe <version>.app` whose contents the install flattens into the
    /// instance root, and the working jaunch launchers live nested under
    /// `Contents/Resources/Fiji/<JIPipe,Fiji>.app/Contents/MacOS/`. Both
    /// paths were verified by dry-run against an installed instance: the
    /// JIPipe one resolves to org.hkijena.jipipe.launcher.JIPipeLauncher,
    /// the Fiji one to net.imagej.Main.
    #[cfg(target_os = "macos")]
    #[test]
    fn test_macos_jaunch_executable_paths_match_the_package_layout() {
        assert_eq!(
            jaunch_executable_name(LaunchMode::Jipipe),
            "Contents/Resources/Fiji/JIPipe.app/Contents/MacOS/jipipe-macos-arm64"
        );
        assert_eq!(
            jaunch_executable_name(LaunchMode::Imagej),
            "Contents/Resources/Fiji/Fiji.app/Contents/MacOS/fiji-macos-arm64"
        );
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
