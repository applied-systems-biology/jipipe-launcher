//! Compile-time channel selection: the stable product ("JIPipe") and the
//! rolling product ("JIPipe Volvox") are two builds of this same crate.
//! The channel is fixed at compile time via cargo features - there is no
//! runtime switcher (work item #5).
//!
//! - `--features stable` builds the `jipipe-launcher` binary (stable channel).
//! - `--features volvox` builds the `jipipe-volvox-launcher` binary (rolling).
//!
//! Every channel-dependent value in the launcher reads from here; see
//! `platform.rs` (directories), `api.rs` (CMS endpoint), `launcher.rs`
//! (JIPipe launch argument), `theme.rs`/`main.rs` (product identity) and
//! the packaging scripts/CI.

/// The product name as shown in the UI and the update dialog.
#[cfg(feature = "volvox")]
pub const PRODUCT_NAME: &str = "JIPipe Volvox";
#[cfg(not(feature = "volvox"))]
pub const PRODUCT_NAME: &str = "JIPipe";

/// The native window title (and eframe app id).
#[cfg(feature = "volvox")]
pub const WINDOW_TITLE: &str = "JIPipe Volvox Launcher";
#[cfg(not(feature = "volvox"))]
pub const WINDOW_TITLE: &str = "JIPipe Launcher";

/// The launcher's data directory under `dirs::data_dir()`.
///
/// Maintainer decision (2026-12-06): the volvox launcher INHERITS the
/// legacy `JIPipeLauncher` directory of the snapshot launcher it succeeds
/// (config and installed JIPipe carry over; the handover is a plain
/// self-update). The stable product is new and gets its own namespace so
/// both products coexist on one machine.
#[cfg(feature = "volvox")]
pub const DATA_DIR_NAME: &str = "JIPipeLauncher";
#[cfg(not(feature = "volvox"))]
pub const DATA_DIR_NAME: &str = "JIPipeLauncherStable";

/// The managed JIPipe install directory under `<data dir>/instances/`.
#[cfg(feature = "volvox")]
pub const INSTANCE_DIR_NAME: &str = "volvox";
#[cfg(not(feature = "volvox"))]
pub const INSTANCE_DIR_NAME: &str = "stable";

/// The CMS endpoint path this channel polls for its latest release.
#[cfg(feature = "volvox")]
pub const CMS_LATEST_PATH: &str = "/api/channels/volvox/latest";
#[cfg(not(feature = "volvox"))]
pub const CMS_LATEST_PATH: &str = "/api/channels/stable/latest";

/// The JIPipe launch argument selecting this channel's display mode
/// (jipipe #1372; JIPipe ignores it harmlessly until it exists).
#[cfg(feature = "volvox")]
pub const DISPLAY_MODE_ARG: &str = "--display-mode=volvox";
#[cfg(not(feature = "volvox"))]
pub const DISPLAY_MODE_ARG: &str = "--display-mode=stable";

/// Whether this build is the volvox (rolling) product. Branding selects
/// its assets with this flag.
#[cfg(feature = "volvox")]
pub const IS_VOLVOX: bool = true;
#[cfg(not(feature = "volvox"))]
pub const IS_VOLVOX: bool = false;

/// The Windows executable name inside this channel's archives and NSIS
/// installer. The volvox product keeps the LEGACY name (it is the successor
/// of the snapshot launcher and upgrades such installs in place; the
/// deployed 2.1.3 launcher consumes the same archives during the handover).
#[cfg(feature = "volvox")]
pub const WIN_EXE_NAME: &str = "jipipe-launcher-win64.exe";
#[cfg(not(feature = "volvox"))]
pub const WIN_EXE_NAME: &str = "jipipe-launcher-stable-win64.exe";

/// The Linux executable name inside this channel's tar.gz archive and
/// AppImage bundle.
#[cfg(feature = "volvox")]
pub const LINUX_EXE_NAME: &str = "jipipe-launcher-linux-x64";
#[cfg(not(feature = "volvox"))]
pub const LINUX_EXE_NAME: &str = "jipipe-launcher-stable-linux-x64";

/// The AppImage file name this channel's updater stages and replaces.
#[cfg(feature = "volvox")]
pub const APPIMAGE_NAME: &str = "jipipe-launcher-linux-x64.AppImage";
#[cfg(not(feature = "volvox"))]
pub const APPIMAGE_NAME: &str = "jipipe-launcher-stable-linux-x64.AppImage";

/// The macOS app bundle directory name inside this channel's zip archive.
#[cfg(feature = "volvox")]
pub const MACOS_BUNDLE_NAME: &str = "JIPipe Launcher.app";
#[cfg(not(feature = "volvox"))]
pub const MACOS_BUNDLE_NAME: &str = "JIPipe Stable Launcher.app";

/// The macOS executable name inside the bundle.
#[cfg(feature = "volvox")]
pub const MACOS_EXE_NAME: &str = "jipipe-launcher";
#[cfg(not(feature = "volvox"))]
pub const MACOS_EXE_NAME: &str = "jipipe-launcher-stable";

#[cfg(all(test, feature = "stable", not(feature = "volvox")))]
mod stable_channel_tests {
    use super::*;
    #[test]
    fn stable_channel_constants_are_pinned() {
        assert_eq!(PRODUCT_NAME, "JIPipe");
        assert_eq!(DATA_DIR_NAME, "JIPipeLauncherStable");
        assert_eq!(INSTANCE_DIR_NAME, "stable");
        assert_eq!(CMS_LATEST_PATH, "/api/channels/stable/latest");
        assert_eq!(DISPLAY_MODE_ARG, "--display-mode=stable");
        assert!(!IS_VOLVOX);
        // separation from the legacy volvox namespace (Review Focus 2): the
        // stable data dir is its own, and the stable instance dir is neither
        // the retired "snapshot" name nor the volvox "volvox" name (the
        // volvox product renamed its instance dir in #14)
        assert_ne!(DATA_DIR_NAME, "JIPipeLauncher");
        assert_ne!(INSTANCE_DIR_NAME, "snapshot");
        assert_ne!(INSTANCE_DIR_NAME, "volvox");
        // the artifact member names the stable updater consumes
        assert_eq!(WIN_EXE_NAME, "jipipe-launcher-stable-win64.exe");
        assert_eq!(LINUX_EXE_NAME, "jipipe-launcher-stable-linux-x64");
        assert_eq!(APPIMAGE_NAME, "jipipe-launcher-stable-linux-x64.AppImage");
        assert_eq!(MACOS_BUNDLE_NAME, "JIPipe Stable Launcher.app");
        assert_eq!(MACOS_EXE_NAME, "jipipe-launcher-stable");
    }
}

#[cfg(all(test, feature = "volvox", not(feature = "stable")))]
mod volvox_channel_tests {
    use super::*;
    #[test]
    fn volvox_channel_inherits_the_legacy_namespace() {
        assert_eq!(PRODUCT_NAME, "JIPipe Volvox");
        assert_eq!(DATA_DIR_NAME, "JIPipeLauncher"); // legacy dir (Review Focus 1)
        // #14: the managed JIPipe now lives in its own "volvox" directory;
        // the legacy "snapshot" dir is migrated on startup (see
        // instance::migrate_legacy_instance_dir)
        assert_eq!(INSTANCE_DIR_NAME, "volvox");
        assert_eq!(CMS_LATEST_PATH, "/api/channels/volvox/latest");
        assert_eq!(DISPLAY_MODE_ARG, "--display-mode=volvox");
        assert!(IS_VOLVOX);
        // the artifact member names the volvox updater consumes: the LEGACY
        // names, so the deployed 2.1.3 launcher can consume the same
        // archives during the handover (Review Focus 1)
        assert_eq!(WIN_EXE_NAME, "jipipe-launcher-win64.exe");
        assert_eq!(LINUX_EXE_NAME, "jipipe-launcher-linux-x64");
        assert_eq!(APPIMAGE_NAME, "jipipe-launcher-linux-x64.AppImage");
        assert_eq!(MACOS_BUNDLE_NAME, "JIPipe Launcher.app");
        assert_eq!(MACOS_EXE_NAME, "jipipe-launcher");
    }
}
