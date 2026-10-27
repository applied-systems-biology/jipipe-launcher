//! Self-update plan selection: version comparison, install-form detection and
//! the (OS × install form) → update-plan matrix.
//!
//! This module only *decides* whether and how the launcher should update
//! itself. The download/verify/stage (Task 3) and the `--self-update` child
//! (Tasks 5/6) build on the [`UpdatePlan`] produced here.

use crate::api;
use crate::archive;
use crate::download;
use sha2::Digest;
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

/// A downloaded and verified update, staged and ready to be applied by
/// Tasks 5/7.
///
/// `staged_path` is the item the apply step swaps into place: the executable
/// / binary / AppImage file, or — for macOS — the directory containing the new
/// `JIPipe Launcher.app` bundle. `sha256` is the verified lowercase hex digest
/// of the **downloaded artifact file** (the zip/AppImage/tar.gz), not of the
/// extracted content.
#[derive(Debug, Clone)]
pub struct StagedUpdate {
    pub plan: UpdatePlan,
    pub staged_path: PathBuf,
    pub sha256: String,
}

/// Removes the staging directory of `plan` best-effort, used to satisfy the
/// cleanup contract on every error path.
fn cleanup_staging(root: &Path) {
    let _ = std::fs::remove_dir_all(root);
}

/// The directory the update artifact is downloaded and staged into.
///
/// * `Windows` / `LinuxBinary` / `LinuxAppImage` → a fresh directory under
///   [`std::env::temp_dir`].
/// * `MacosBundle` → a dot-directory next to the bundle itself, so the later
///   directory renames cannot cross a filesystem boundary (Review Focus #3).
pub fn staging_root(plan: &UpdatePlan, form: InstallForm) -> PathBuf {
    match form {
        InstallForm::MacosBundle => {
            let parent = plan
                .target
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(std::env::temp_dir);
            parent.join(format!(".jipipe-launcher-update-{}", plan.version))
        }
        InstallForm::Windows | InstallForm::LinuxAppImage | InstallForm::LinuxBinary => {
            std::env::temp_dir().join(format!("jipipe-launcher-update-{}", plan.version))
        }
    }
}

/// The file-name extension (including the dot) of the artifact at `url`.
///
/// Recognises the three launcher package shapes: `.zip`, `.tar.gz` and
/// `.AppImage`; anything else falls back to `.bin`.
fn artifact_extension(url: &str) -> &'static str {
    // Strip any query/fragment before looking at the tail.
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let lower = path.to_lowercase();
    if lower.ends_with(".tar.gz") {
        ".tar.gz"
    } else if lower.ends_with(".tgz") {
        ".tgz"
    } else if lower.ends_with(".zip") {
        ".zip"
    } else if lower.ends_with(".appimage") {
        ".AppImage"
    } else {
        ".bin"
    }
}

/// Fetches the expected SHA-256 digest from `url`.
///
/// A plain blocking GET with the same 10 s timeout as [`api::fetch_latest_snapshot`];
/// a non-2xx status is an error and the body is `trim()`ed.
fn fetch_sha256_url(url: &str) -> Result<String, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {}", e))?;
    let resp = client
        .get(url)
        .send()
        .map_err(|e| format!("Failed to fetch checksum from {}: {}", url, e))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Checksum URL {} returned HTTP {}",
            url,
            resp.status()
        ));
    }
    let body = resp
        .text()
        .map_err(|e| format!("Failed to read checksum body from {}: {}", url, e))?;
    Ok(body.trim().to_string())
}

/// Streams `path` through SHA-256 and compares the lowercase hex digest to
/// `expected_hex` (case-insensitively).
pub fn verify_sha256_file(path: &Path, expected_hex: &str) -> Result<(), String> {
    use std::io::Read;

    let mut file =
        std::fs::File::open(path).map_err(|e| format!("Failed to open {:?}: {}", path, e))?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = [0u8; 8192];
    loop {
        let n = file
            .read(&mut buffer)
            .map_err(|e| format!("Failed to read {:?}: {}", path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    let actual = format!("{:x}", hasher.finalize());
    if actual.eq_ignore_ascii_case(expected_hex.trim()) {
        Ok(())
    } else {
        Err(format!(
            "checksum mismatch: expected {}, got {}",
            expected_hex.trim().to_lowercase(),
            actual
        ))
    }
}

/// Flattens a single top-level directory into its parent, mirroring the
/// tar.gz handling in [`crate::instance::install_instance`] (factored inline
/// rather than calling the instance swap).
fn flatten_if_single_subdir(dir: &Path) -> Result<(), String> {
    let entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("Failed to read {:?}: {}", dir, e))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();

    if entries.len() == 1 && entries[0].is_dir() {
        let inner_dir = &entries[0];
        let inner_entries: Vec<PathBuf> = std::fs::read_dir(inner_dir)
            .map_err(|e| format!("Failed to read inner directory: {}", e))?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .collect();

        for entry in inner_entries {
            let file_name = entry
                .file_name()
                .ok_or_else(|| format!("Cannot get file name of {:?}", entry))?;
            let dest = dir.join(file_name);
            std::fs::rename(&entry, &dest)
                .map_err(|e| format!("Failed to move {:?} to {:?}: {}", entry, dest, e))?;
        }
        std::fs::remove_dir(inner_dir)
            .map_err(|e| format!("Failed to remove inner directory: {}", e))?;
    }

    Ok(())
}

/// Downloads, verifies and stages the artifact of `plan` for the running
/// install form.
///
/// Progress is reported straight through to `on_progress` from the download
/// callback; the caller (Task 7's worker) is responsible for throttling and
/// GUI wake-ups, so this module has no dependency on `gui.rs`.
///
/// On any error — download, digest fetch, hash mismatch or extraction — the
/// staging root is removed best-effort before returning `Err` (Review Focus
/// #5).
pub fn download_and_stage(
    plan: &UpdatePlan,
    mut on_progress: impl FnMut(u64, u64, f64),
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<StagedUpdate, String> {
    let form = detect_form();
    let root = staging_root(plan, form);

    // Best-effort removal of any leftovers from a previous attempt.
    cleanup_staging(&root);
    std::fs::create_dir_all(&root)
        .map_err(|e| format!("Failed to create staging directory {:?}: {}", root, e))?;

    let artifact_path = root.join(format!("artifact{}", artifact_extension(&plan.artifact.url)));

    // 1. Download (with mirror fallback).
    if let Err(e) = download::download_with_mirror(
        &plan.artifact,
        &artifact_path,
        &mut on_progress,
        cancel,
    ) {
        cleanup_staging(&root);
        return Err(e);
    }

    // 2. Fetch the expected digest.
    let sha256_url = match &plan.artifact.sha256_url {
        Some(u) => u.clone(),
        None => {
            cleanup_staging(&root);
            return Err("artifact has no sha256_url; refusing to verify".to_string());
        }
    };
    let expected = match fetch_sha256_url(&sha256_url) {
        Ok(digest) => digest,
        Err(e) => {
            cleanup_staging(&root);
            return Err(e);
        }
    };

    // Persist the digest alongside the artifact, as required by the layout.
    if let Err(e) = std::fs::write(root.join("artifact.sha256"), &expected) {
        cleanup_staging(&root);
        return Err(format!("Failed to write artifact.sha256: {}", e));
    }

    // 3. Verify.
    if let Err(e) = verify_sha256_file(&artifact_path, &expected) {
        cleanup_staging(&root);
        return Err(e);
    }
    let sha256 = expected.trim().to_lowercase();

    // 4. Produce the apply-ready staged item.
    let staged_path = match form {
        InstallForm::LinuxAppImage => artifact_path.clone(),
        InstallForm::Windows => {
            let extract_dir = root.join("extract");
            if let Err(e) = archive::extract(&artifact_path, &extract_dir) {
                cleanup_staging(&root);
                return Err(e);
            }
            extract_dir.join("jipipe-launcher-win64.exe")
        }
        InstallForm::MacosBundle => {
            let extract_dir = root.join("extract");
            if let Err(e) = archive::extract(&artifact_path, &extract_dir) {
                cleanup_staging(&root);
                return Err(e);
            }
            extract_dir
        }
        InstallForm::LinuxBinary => {
            let extract_dir = root.join("extract");
            if let Err(e) = archive::extract(&artifact_path, &extract_dir) {
                cleanup_staging(&root);
                return Err(e);
            }
            if let Err(e) = flatten_if_single_subdir(&extract_dir) {
                cleanup_staging(&root);
                return Err(e);
            }
            extract_dir.join("jipipe-launcher-linux-x64")
        }
    };

    Ok(StagedUpdate {
        plan: plan.clone(),
        staged_path,
        sha256,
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
    fn verify_sha256_passes_and_fails() {
        use sha2::Digest;

        let dir = scratch("verify-sha256");
        let file = dir.join("artifact.zip");
        fs::write(&file, b"jipipe").unwrap();

        let mut hasher = sha2::Sha256::new();
        hasher.update(b"jipipe");
        let good = format!("{:x}", hasher.finalize());

        // Correct digest → ok.
        assert!(verify_sha256_file(&file, &good).is_ok());

        // Upper-case digest is accepted too (case-insensitive compare).
        assert!(verify_sha256_file(&file, &good.to_uppercase()).is_ok());

        // Wrong digest → Err containing "checksum mismatch".
        let wrong = "0".repeat(64);
        let err = verify_sha256_file(&file, &wrong).unwrap_err();
        assert!(
            err.contains("checksum mismatch"),
            "unexpected error: {}",
            err
        );

        // Missing file → Err.
        assert!(verify_sha256_file(&dir.join("nope.zip"), &good).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn staging_root_linux_is_temp_dir() {
        let plan = UpdatePlan {
            version: "99.0.0".to_string(),
            target: PathBuf::from("/some/where/jipipe-launcher"),
            artifact: api::DownloadInfo {
                name: "jipipe-launcher-linux-x64.tar.gz".to_string(),
                url: "https://x/jipipe-launcher-linux-x64.tar.gz".to_string(),
                mirror_url: None,
                os: "linux".to_string(),
                sha256_url: Some("https://x/jipipe-launcher-linux-x64.tar.gz.sha256".to_string()),
            },
        };
        let root = staging_root(&plan, InstallForm::LinuxBinary);
        assert!(
            root.starts_with(std::env::temp_dir()),
            "expected staging root under temp_dir, got {:?}",
            root
        );
        assert!(
            root.to_string_lossy().contains("99.0.0"),
            "expected staging root to contain the version, got {:?}",
            root
        );
    }

    #[test]
    fn macos_staging_lives_in_bundle_parent() {
        // Review Focus #3: the macOS staging dir must sit next to the bundle
        // (same filesystem) so the later rename cannot cross devices. Use a
        // nested dir under temp_dir so it differs from temp_dir itself.
        let nesting = scratch("macos-nesting");
        let bundle = nesting.join("JIPipe Launcher.app");
        let plan = UpdatePlan {
            version: "99.0.0".to_string(),
            target: bundle.clone(),
            artifact: api::DownloadInfo {
                name: "jipipe-launcher-macos.zip".to_string(),
                url: "https://x/jipipe-launcher-macos.zip".to_string(),
                mirror_url: None,
                os: "macos".to_string(),
                sha256_url: Some("https://x/jipipe-launcher-macos.zip.sha256".to_string()),
            },
        };
        let root = staging_root(&plan, InstallForm::MacosBundle);
        assert!(
            root.starts_with(&nesting),
            "expected staging root under the bundle parent {:?}, got {:?}",
            nesting,
            root
        );
        assert_ne!(
            root,
            std::env::temp_dir().join(format!("jipipe-launcher-update-{}", plan.version)),
            "macOS staging must not use the plain temp_dir root"
        );
        let _ = fs::remove_dir_all(&nesting);
    }

    #[test]
    fn download_and_stage_cleans_up_on_failure() {
        // Review Focus #5: any error during staging must remove the staging
        // root. Point the artifact at a closed port so the download fails
        // immediately with a connection error.
        let dir = scratch("stage-failure");
        let target = touch(&dir, "jipipe-launcher");
        let plan = UpdatePlan {
            version: "99.0.0".to_string(),
            target,
            artifact: api::DownloadInfo {
                name: "jipipe-launcher-linux-x64.tar.gz".to_string(),
                url: "http://127.0.0.1:1/none.tar.gz".to_string(),
                mirror_url: None,
                os: "linux".to_string(),
                sha256_url: None,
            },
        };
        let root = staging_root(&plan, InstallForm::LinuxBinary);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let result = download_and_stage(&plan, |_, _, _| {}, &cancel);

        assert!(result.is_err(), "expected the download to fail");
        assert!(
            !root.exists(),
            "staging root must be removed on failure: {:?}",
            root
        );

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