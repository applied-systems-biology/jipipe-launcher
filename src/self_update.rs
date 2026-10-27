//! Self-update plan selection: version comparison, install-form detection and
//! the (OS × install form) → update-plan matrix.
//!
//! This module only *decides* whether and how the launcher should update
//! itself. The download/verify/stage (Task 3) and the `--self-update` child
//! (Tasks 5/6) build on the [`UpdatePlan`] produced here.

use crate::api;
use std::path::{Path, PathBuf};

/// Version of the running launcher, from the crate manifest.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// How the running launcher is installed, which selects the artifact and the
/// replace target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallForm {
    Windows,
    LinuxAppImage,
    LinuxBinary,
    MacosBundle,
}

/// Detects the running launcher's install form at runtime.
///
/// On Linux, a set `APPIMAGE` environment variable means the AppImage runtime
/// launched us; otherwise we are a plain binary. Windows and macOS are single
/// forms.
pub fn detect_form() -> InstallForm {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("APPIMAGE").is_some() {
            return InstallForm::LinuxAppImage;
        }
        InstallForm::LinuxBinary
    }
    #[cfg(target_os = "windows")]
    {
        InstallForm::Windows
    }
    #[cfg(target_os = "macos")]
    {
        InstallForm::MacosBundle
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        InstallForm::LinuxBinary
    }
}

/// Strict `major.minor.patch` numeric comparison.
///
/// Returns `true` only when `available` is strictly newer than `installed`.
/// Both sides must be exactly three dot-separated `u32` parts; anything else
/// (pre-release strings, garbage, two- or four-part versions) → `false`.
pub fn version_is_newer(installed: &str, available: &str) -> bool {
    fn parse(v: &str) -> Option<(u32, u32, u32)> {
        let mut parts = v.split('.');
        let major = parts.next()?.parse::<u32>().ok()?;
        let minor = parts.next()?.parse::<u32>().ok()?;
        let patch = parts.next()?.parse::<u32>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some((major, minor, patch))
    }

    match (parse(installed), parse(available)) {
        (Some(i), Some(a)) => a > i,
        _ => false,
    }
}

/// A resolved, executable update: the version to reach, the path to replace
/// and the artifact describing what to download.
#[derive(Debug, Clone)]
pub struct UpdatePlan {
    pub version: String,
    pub target: PathBuf,
    pub artifact: api::DownloadInfo,
}

/// Outcome of plan selection.
#[derive(Debug)]
pub enum UpdateAction {
    /// Nothing to do: no newer version, or no matching artifact.
    NoUpdate,
    /// An update was available but must not be attempted (silent skip,
    /// Global Constraint 6).
    Skip,
    /// An update should be downloaded and applied.
    Proceed(UpdatePlan),
}

/// The artifact URL file-name suffix that designates each install form's
/// launcher package (selection rule 2, case-sensitive).
fn artifact_suffix(form: InstallForm) -> &'static str {
    match form {
        InstallForm::Windows => "jipipe-launcher-win64.zip",
        InstallForm::LinuxAppImage => "jipipe-launcher-linux-x64.AppImage",
        InstallForm::LinuxBinary => "jipipe-launcher-linux-x64.tar.gz",
        InstallForm::MacosBundle => "jipipe-launcher-macos.zip",
    }
}

/// The path the update must replace for `form`.
///
/// * `Windows` / `LinuxBinary` → the running executable.
/// * `LinuxAppImage` → the `$APPIMAGE` path (never `current_exe`, which points
///   into the read-only squashfs mount).
/// * `MacosBundle` → the running executable's bundle root, three parents up
///   (`…/JIPipe Launcher.app/Contents/MacOS/jipipe-launcher`).
///
/// `None` means the target cannot be resolved (missing `$APPIMAGE`, or too few
/// parents for a bundle) — callers must skip.
pub fn resolve_target(
    form: InstallForm,
    current_exe: &Path,
    appimage: Option<&Path>,
) -> Option<PathBuf> {
    match form {
        InstallForm::Windows | InstallForm::LinuxBinary => Some(current_exe.to_path_buf()),
        InstallForm::LinuxAppImage => appimage.map(|p| p.to_path_buf()),
        InstallForm::MacosBundle => {
            // …/JIPipe Launcher.app/Contents/MacOS/jipipe-launcher → bundle root
            // is three parents up.
            let contents = current_exe.parent()?;
            let bundle = contents.parent()?.parent()?;
            Some(bundle.to_path_buf())
        }
    }
}

/// True when `dir` is a directory we can create files in.
///
/// Probes by creating, writing one byte to and deleting a uniquely-named temp
/// file; any failing step → `false`.
pub fn is_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!("jipipe-launcher-writetest-{}", std::process::id()));
    if std::fs::write(&probe, b"1").is_err() {
        return false;
    }
    std::fs::remove_file(&probe).is_ok()
}

/// Selects the update action for `snapshot` given the current install form and
/// paths. See the module docs; the rules are pinned by the task brief.
pub fn select_plan(
    snapshot: &api::SnapshotInfo,
    form: InstallForm,
    current_exe: &Path,
    appimage: Option<&Path>,
) -> UpdateAction {
    // Rule 1: a tagged launcher version must be present and strictly newer.
    let version = match &snapshot.launcher_version {
        Some(v) => v.clone(),
        None => return UpdateAction::NoUpdate,
    };
    if !version_is_newer(CURRENT_VERSION, &version) {
        return UpdateAction::NoUpdate;
    }

    // Rule 2: first download whose URL ends with the form's file name.
    let suffix = artifact_suffix(form);
    let artifact = match snapshot.downloads.iter().find(|d| d.url.ends_with(suffix)) {
        Some(a) => a.clone(),
        None => return UpdateAction::NoUpdate,
    };

    // Rule 3: never update without a verifiable hash (Review Focus #2).
    if artifact.sha256_url.is_none() {
        return UpdateAction::Skip;
    }

    // Rule 4: never target an AppImage squashfs mount as a plain binary
    // (Review Focus #1).
    if form == InstallForm::LinuxBinary
        && current_exe.to_string_lossy().contains("/tmp/.mount_")
    {
        return UpdateAction::Skip;
    }

    let target = match resolve_target(form, current_exe, appimage) {
        Some(t) => t,
        None => return UpdateAction::Skip,
    };

    // Rule 5: the target must exist, and its parent directory must be
    // writable (MacosBundle targets the bundle directory itself).
    let target_exists = match form {
        InstallForm::MacosBundle => target.is_dir(),
        _ => target.is_file(),
    };
    if !target_exists {
        return UpdateAction::Skip;
    }
    let parent_writable = target
        .parent()
        .map(is_dir_writable)
        .unwrap_or(false);
    if !parent_writable {
        return UpdateAction::Skip;
    }

    // Rule 6.
    UpdateAction::Proceed(UpdatePlan {
        version,
        target,
        artifact,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};

    /// The exact URL file-name suffix per install form (selection rule 2).
    enum Suffix {
        WinZip,
        AppImage,
        TarGz,
        MacZip,
    }

    impl Suffix {
        fn file_name(&self) -> &'static str {
            match self {
                Suffix::WinZip => "jipipe-launcher-win64.zip",
                Suffix::AppImage => "jipipe-launcher-linux-x64.AppImage",
                Suffix::TarGz => "jipipe-launcher-linux-x64.tar.gz",
                Suffix::MacZip => "jipipe-launcher-macos.zip",
            }
        }
    }

    /// Builds a snapshot with `launcher_version = version` and one download per
    /// `(Suffix, sha256)` pair. The URL is `https://x/<file name>` and, when
    /// `sha256` is `Some`, `sha256_url = Some("https://x/<file name>.sha256")`.
    fn snap(version: Option<&str>, downloads: &[(Suffix, Option<bool>)]) -> api::SnapshotInfo {
        api::SnapshotInfo {
            version: "6.0.0 (snapshot 123)".to_string(),
            release_date: None,
            launcher_version: version.map(|v| v.to_string()),
            downloads: downloads
                .iter()
                .map(|(suffix, sha256)| {
                    let file_name = suffix.file_name();
                    api::DownloadInfo {
                        name: file_name.to_string(),
                        url: format!("https://x/{}", file_name),
                        mirror_url: None,
                        os: "misc".to_string(),
                        sha256_url: sha256
                            .map(|_| format!("https://x/{}.sha256", file_name)),
                    }
                })
                .collect(),
        }
    }

    /// Unique per-test scratch directory under `temp_dir()`.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "jipipe-launcher-su-{}-{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Creates (and returns) an existing regular file inside `dir`.
    fn touch(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, b"x").unwrap();
        path
    }

    #[test]
    fn version_compare_matrix() {
        assert!(version_is_newer("2.0.0", "2.0.1"));
        assert!(version_is_newer("2.0.9", "2.1.0"));
        assert!(version_is_newer("1.9.9", "2.0.0"));
        assert!(!version_is_newer("2.1.0", "2.1.0"));
        assert!(!version_is_newer("2.2.0", "2.1.0"));
        assert!(!version_is_newer("garbage", "2.1.0"));
        assert!(!version_is_newer("2.1.0", "snapshot5"));
    }

    #[test]
    fn plan_no_update_when_index_has_no_launcher_version() {
        let dir = scratch("no-launcher-version");
        let exe = touch(&dir, "jipipe-launcher");
        let appimage = touch(&dir, "app.AppImage");
        let snapshot = snap(None, &[(Suffix::AppImage, Some(true))]);
        let action = select_plan(
            &snapshot,
            InstallForm::LinuxAppImage,
            &exe,
            Some(&appimage),
        );
        assert!(matches!(action, UpdateAction::NoUpdate));
    }

    #[test]
    fn plan_no_update_when_version_not_newer() {
        let dir = scratch("not-newer");
        let exe = touch(&dir, "jipipe-launcher");
        let appimage = touch(&dir, "app.AppImage");
        // Equal to the installed version: not newer.
        let equal = snap(
            Some(CURRENT_VERSION),
            &[(Suffix::AppImage, Some(true))],
        );
        assert!(matches!(
            select_plan(&equal, InstallForm::LinuxAppImage, &exe, Some(&appimage)),
            UpdateAction::NoUpdate
        ));
        // Parseable but lower than the installed version: not newer.
        let lower = snap(Some("0.0.1"), &[(Suffix::AppImage, Some(true))]);
        assert!(matches!(
            select_plan(&lower, InstallForm::LinuxAppImage, &exe, Some(&appimage)),
            UpdateAction::NoUpdate
        ));
    }

    #[test]
    fn plan_proceeds_linux_appimage() {
        let dir = scratch("proceed-appimage");
        let exe = touch(&dir, "jipipe-launcher");
        let appimage = touch(&dir, "app.AppImage");
        let snapshot = snap(Some("99.0.0"), &[(Suffix::AppImage, Some(true))]);
        match select_plan(
            &snapshot,
            InstallForm::LinuxAppImage,
            &exe,
            Some(&appimage),
        ) {
            UpdateAction::Proceed(plan) => {
                assert_eq!(plan.version, "99.0.0");
                assert_eq!(plan.target, appimage);
                assert!(
                    plan.artifact.url.ends_with("jipipe-launcher-linux-x64.AppImage"),
                    "unexpected artifact url: {}",
                    plan.artifact.url
                );
            }
            other => panic!("expected Proceed, got {:?}", other),
        }
    }

    #[test]
    fn plan_proceeds_macos_bundle_resolves_bundle_root() {
        let dir = scratch("proceed-macos");
        let bundle = dir.join("JIPipe Launcher.app");
        let exe = touch(&bundle.join("Contents/MacOS"), "jipipe-launcher");
        let snapshot = snap(Some("99.0.0"), &[(Suffix::MacZip, Some(true))]);
        match select_plan(&snapshot, InstallForm::MacosBundle, &exe, None) {
            UpdateAction::Proceed(plan) => {
                assert_eq!(plan.target, bundle);
                assert!(
                    plan.artifact.url.ends_with("jipipe-launcher-macos.zip"),
                    "unexpected artifact url: {}",
                    plan.artifact.url
                );
            }
            other => panic!("expected Proceed, got {:?}", other),
        }
    }

    #[test]
    fn plan_proceeds_windows() {
        // Exercises the Windows artifact branch (rule 2) and the
        // Windows → current_exe target (rule 4).
        let dir = scratch("proceed-windows");
        let exe = touch(&dir, "jipipe-launcher.exe");
        let snapshot = snap(Some("99.0.0"), &[(Suffix::WinZip, Some(true))]);
        match select_plan(&snapshot, InstallForm::Windows, &exe, None) {
            UpdateAction::Proceed(plan) => {
                assert_eq!(plan.target, exe);
                assert!(
                    plan.artifact.url.ends_with("jipipe-launcher-win64.zip"),
                    "unexpected artifact url: {}",
                    plan.artifact.url
                );
            }
            other => panic!("expected Proceed, got {:?}", other),
        }
    }

    #[test]
    fn plan_skips_when_sha256_url_missing() {
        let dir = scratch("skip-sha256");
        let exe = touch(&dir, "jipipe-launcher");
        let appimage = touch(&dir, "app.AppImage");
        let snapshot = snap(Some("99.0.0"), &[(Suffix::AppImage, None)]);
        assert!(matches!(
            select_plan(&snapshot, InstallForm::LinuxAppImage, &exe, Some(&appimage)),
            UpdateAction::Skip
        ));
    }

    #[test]
    fn plan_skips_appimage_without_appimage_var() {
        let dir = scratch("skip-no-appimage-var");
        let exe = touch(&dir, "jipipe-launcher");
        let snapshot = snap(Some("99.0.0"), &[(Suffix::AppImage, Some(true))]);
        assert!(matches!(
            select_plan(&snapshot, InstallForm::LinuxAppImage, &exe, None),
            UpdateAction::Skip
        ));
    }

    #[test]
    fn plan_skips_appimage_mount_without_appimage_var() {
        // Review Focus #1: the binary form running from the AppImage squashfs
        // mount must never be targeted. The marker the rule matches on is the
        // literal "/tmp/.mount_" string in the path.
        let mount = PathBuf::from("/tmp/.mount_fake");
        let exe = touch(&mount, "jipipe-launcher");
        // Sanity: the crafted path carries the squashfs marker.
        assert!(exe.to_string_lossy().contains("/tmp/.mount_"));
        let appimage = touch(&scratch("skip-mount-appimage"), "app.AppImage");
        let snapshot = snap(Some("99.0.0"), &[(Suffix::TarGz, Some(true))]);
        assert!(matches!(
            select_plan(&snapshot, InstallForm::LinuxBinary, &exe, Some(&appimage)),
            UpdateAction::Skip
        ));
        let _ = fs::remove_dir_all(&mount);
    }

    #[cfg(unix)]
    #[test]
    fn plan_skips_when_target_dir_not_writable() {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } == 0 {
            // Root bypasses filesystem permissions; the test is meaningless.
            return;
        }
        let parent = scratch("skip-not-writable");
        let target = touch(&parent, "jipipe-launcher");
        let appimage = touch(&scratch("skip-not-writable-appimage"), "app.AppImage");
        let snapshot = snap(Some("99.0.0"), &[(Suffix::TarGz, Some(true))]);

        fs::set_permissions(&parent, fs::Permissions::from_mode(0o555)).unwrap();
        let action = select_plan(&snapshot, InstallForm::LinuxBinary, &target, Some(&appimage));
        // Restore perms before asserting so cleanup always works.
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();

        assert!(matches!(action, UpdateAction::Skip));
        let _ = fs::remove_dir_all(&parent);
    }

    #[test]
    fn plan_skips_macos_when_exe_outside_bundle() {
        // Not enough parents to reach a bundle root → Skip.
        let dir = scratch("skip-macos-outside");
        let exe = touch(&dir, "jipipe-launcher");
        let snapshot = snap(Some("99.0.0"), &[(Suffix::MacZip, Some(true))]);
        assert!(matches!(
            select_plan(&snapshot, InstallForm::MacosBundle, &exe, None),
            UpdateAction::Skip
        ));
    }

    #[cfg(unix)]
    #[test]
    fn is_dir_writable_reflects_permissions() {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } == 0 {
            // Root bypasses filesystem permissions; the test is meaningless.
            return;
        }
        let dir = scratch("writable-perms");
        assert!(is_dir_writable(&dir));

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        let read_only = is_dir_writable(&dir);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();

        assert!(!read_only);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_target_matrix() {
        let dir = scratch("resolve-target");
        let exe = touch(&dir, "jipipe-launcher");
        let appimage = touch(&dir, "app.AppImage");

        // Windows / LinuxBinary → current_exe.
        assert_eq!(
            resolve_target(InstallForm::Windows, &exe, None),
            Some(exe.clone())
        );
        assert_eq!(
            resolve_target(InstallForm::LinuxBinary, &exe, None),
            Some(exe.clone())
        );

        // LinuxAppImage → the $APPIMAGE path when present, None when absent.
        assert_eq!(
            resolve_target(InstallForm::LinuxAppImage, &exe, Some(&appimage)),
            Some(appimage.clone())
        );
        assert_eq!(resolve_target(InstallForm::LinuxAppImage, &exe, None), None);

        // MacosBundle → three parents up from the bundle's MacOS binary.
        let mac_exe = touch(
            &dir.join("nest/JIPipe Launcher.app/Contents/MacOS"),
            "jipipe-launcher",
        );
        assert_eq!(
            resolve_target(InstallForm::MacosBundle, &mac_exe, None),
            Some(dir.join("nest/JIPipe Launcher.app"))
        );

        // Too few parents → None (a bare file name has no parent at all).
        assert_eq!(
            resolve_target(InstallForm::MacosBundle, Path::new("jipipe-launcher"), None),
            None
        );
    }
}