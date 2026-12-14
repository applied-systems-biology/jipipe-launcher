//! Self-update plan selection: version comparison, install-form detection and
//! the (OS × install form) → update-plan matrix.
//!
//! This module only *decides* whether and how the launcher should update
//! itself. The download/verify/stage (Task 3) and the `--self-update` child
//! (Tasks 5/6) build on the [`UpdatePlan`] produced here.

use crate::api;
use crate::channel;
use crate::archive;
use crate::config::{Config, PendingLauncherUpdate};
use crate::download;
use crate::instance;
use crate::launcher;
use crate::platform;
use sha2::Digest;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Version of the running launcher. CI release builds set
/// `LAUNCHER_PUBLISH_VERSION` (via build.rs) to the exact published
/// version `X.Y.IID`; without it (local dev), the crate manifest version
/// is used.
pub const CURRENT_VERSION: &str =
    publish_version_override(option_env!("LAUNCHER_PUBLISH_VERSION"), env!("CARGO_PKG_VERSION"));

/// The publish-time override wins; the manifest version is the fallback.
pub const fn publish_version_override(
    publish: Option<&'static str>,
    manifest: &'static str,
) -> &'static str {
    match publish {
        Some(v) => v,
        None => manifest,
    }
}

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

/// A resolved, executable update: the version to reach, the path to replace,
/// the artifact describing what to download and the install form that was
/// detected when the plan was selected (final review M4: downstream steps —
/// staging, child spawn — must not re-detect the form).
#[derive(Debug, Clone)]
pub struct UpdatePlan {
    pub version: String,
    pub target: PathBuf,
    pub artifact: api::DownloadInfo,
    pub form: InstallForm,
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

/// The exact CMS `name` label that designates each install form's launcher
/// artifact (selection rule 2, case-sensitive).
///
/// The labels are produced by the CMS's `launcherName()` and are stable. The
/// download URLs are opaque `…/-/package_files/<id>/download` paths that never
/// end with the artifact file name, so the name label is the cross-repo
/// contract (final review C1).
fn artifact_name(form: InstallForm) -> &'static str {
    match form {
        InstallForm::Windows => "Launcher (Windows .zip)",
        InstallForm::LinuxAppImage => "Launcher (Linux .AppImage)",
        InstallForm::LinuxBinary => "Launcher (Linux .tar.gz)",
        InstallForm::MacosBundle => "Launcher (macOS .zip)",
    }
}

/// The path the update must replace for `form`.
///
/// * `Windows` / `LinuxBinary` → the running executable.
/// * `LinuxAppImage` → the `$APPIMAGE` path (never `current_exe`, which points
///   into the read-only squashfs mount).
/// * `MacosBundle` → the running executable's bundle root, three parents up
///   (`…/JIPipe Volvox.app/Contents/MacOS/jipipe-launcher`).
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
            // …/JIPipe Volvox.app/Contents/MacOS/jipipe-launcher → bundle root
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

    // Rule 2: the first download whose CMS name label matches the form's
    // artifact (C1: the URLs are opaque `…/-/package_files/<id>/download`
    // paths, so only the label identifies the artifact).
    let name = artifact_name(form);
    let artifact = match snapshot.downloads.iter().find(|d| d.name == name) {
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
        form,
    })
}

/// A downloaded and verified update, staged and ready to be applied by
/// Tasks 5/7.
///
/// `staged_path` is the item the apply step swaps into place: the executable
/// / binary / AppImage file, or — for macOS — the new `JIPipe Volvox.app`
/// bundle directory itself. `sha256` is the verified lowercase hex digest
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
///
/// The name carries `-<version>-<pid>` (final review I3) so two concurrent
/// launcher instances stage into different directories instead of wiping
/// each other's in-progress updates.
pub fn staging_root(plan: &UpdatePlan, form: InstallForm) -> PathBuf {
    match form {
        InstallForm::MacosBundle => {
            let parent = plan
                .target
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(std::env::temp_dir);
            parent.join(format!(
                ".jipipe-launcher-update-{}-{}",
                plan.version,
                std::process::id()
            ))
        }
        InstallForm::Windows | InstallForm::LinuxAppImage | InstallForm::LinuxBinary => {
            std::env::temp_dir().join(format!(
                "jipipe-launcher-update-{}-{}",
                plan.version,
                std::process::id()
            ))
        }
    }
}

/// The file-name extension (including the dot) of the artifact described by
/// `artifact`.
///
/// The extension drives both the staged artifact file name and the extraction
/// dispatch, so it must follow the *artifact kind*, which the CMS `name`
/// label pins (`Launcher (Linux .tar.gz)` is a tar.gz even though its URL
/// ends in `/download`). Recognises the three launcher package shapes;
/// anything else falls back to `.bin`.
fn artifact_extension(artifact: &api::DownloadInfo) -> &'static str {
    let name = artifact.name.to_lowercase();
    if name.contains(".tar.gz") || name.contains(".tgz") {
        ".tar.gz"
    } else if name.contains(".appimage") {
        ".AppImage"
    } else if name.contains(".zip") {
        ".zip"
    } else {
        ".bin"
    }
}

/// The single `*.app` bundle directory directly inside `dir`, or `None`.
///
/// A candidate is an entry whose file name ends in `.app` AND that is a
/// directory (a plain `.app` file is not a bundle). `None` when zero or
/// several bundles are found, or when `dir` cannot be read at all.
///
/// Deliberate boundary: the `.app` suffix is matched case-sensitively and
/// directory-ness follows symlinks — macOS bundle suffixes are
/// case-sensitive by convention, and the product zips cannot contain
/// symlinks at that level.
///
/// Rename bridge (#12): the staged macOS bundle is located by what the
/// archive actually contains instead of by
/// [`crate::channel::MACOS_BUNDLE_NAME`], so a launcher deployed before the
/// product rename can still apply an update whose zip already carries the
/// renamed bundle (and vice versa).
pub(crate) fn single_app_bundle(dir: &Path) -> Option<PathBuf> {
    let bundles: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .map_or(false, |name| name.ends_with(".app"))
                && path.is_dir()
        })
        .collect();
    if bundles.len() == 1 {
        Some(bundles[0].clone())
    } else {
        None
    }
}

/// Resolves the staged macOS bundle directory inside `extract_dir`: the one
/// `*.app` directory found there, whatever its name (rename bridge #12),
/// falling back to the compile-time [`crate::channel::MACOS_BUNDLE_NAME`]
/// when zero or several `*.app` entries exist — the old behavior, so a
/// genuinely broken archive still fails with the existing error.
///
/// The single resolution of the staged bundle name, shared by both sides of
/// the update bridge: the staging path ([`download_and_stage`], parent) and
/// the discovery path ([`staged_source`], child) must agree on where the
/// staged bundle sits, so both go through this one definition.
fn resolve_staged_macos_bundle(extract_dir: &Path) -> PathBuf {
    single_app_bundle(extract_dir).unwrap_or_else(|| extract_dir.join(channel::MACOS_BUNDLE_NAME))
}

/// The path under `staging` (the staging root) from which the child replaces
/// `--target`: for `MacosBundle` the staged bundle **directory**, for every
/// other form the staged file itself.
///
/// Pure path computation (final review C2): the child locates its replace
/// source from `(staging, form)` — never from its own `current_exe()`, which
/// for an AppImage child points into the read-only `/tmp/.mount_*/…` squashfs.
///
/// For `MacosBundle` the staged bundle is the one `*.app` directory found in
/// `extract` (rename bridge #12: the archive's bundle name may differ from
/// [`crate::channel::MACOS_BUNDLE_NAME`]); the resolution itself is the
/// shared helper [`resolve_staged_macos_bundle`]. When nothing unambiguous
/// is found (unreadable extract dir, zero or several bundles) the
/// constant-named path is returned — the old behavior — so a genuinely
/// broken archive still fails at apply time with the existing error.
pub fn staged_source(form: InstallForm, staging: &Path) -> PathBuf {
    match form {
        InstallForm::MacosBundle => resolve_staged_macos_bundle(&staging.join("extract")),
        InstallForm::Windows => staging.join("extract").join(channel::WIN_EXE_NAME),
        InstallForm::LinuxBinary => staging.join("extract").join(channel::LINUX_EXE_NAME),
        InstallForm::LinuxAppImage => staging.join(channel::APPIMAGE_NAME),
    }
}

/// The path under `staging` (the staging root) of the new binary the parent
/// spawns as the `--self-update` child.
///
/// For `MacosBundle` this is the bundle's **inner binary** (which differs
/// from [`staged_source`], the bundle directory everything else uses); for
/// the other forms it is the same file that gets moved/renamed into place.
/// The macOS bundle itself is located like in [`staged_source`]: by the one
/// `*.app` directory in `extract`, with the constant-named path as fallback.
/// Pure path computation, unit-tested per form.
pub fn staged_child_image(form: InstallForm, staging: &Path) -> PathBuf {
    match form {
        InstallForm::MacosBundle => staged_source(form, staging)
            .join("Contents/MacOS")
            .join(channel::MACOS_EXE_NAME),
        InstallForm::Windows => staged_source(form, staging),
        InstallForm::LinuxBinary => staged_source(form, staging),
        InstallForm::LinuxAppImage => staged_source(form, staging),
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

/// Checks that a staged update still exists and is uncorrupted.
///
/// Pinned rule: when `staged_path` is a file, its SHA-256 must equal
/// `pending.sha256`; when it is a directory (the macOS staged bundle — no
/// single file to hash), existence alone suffices. Either way, a missing
/// path is an error. Used by `main`'s silent startup cleanup (Task 6).
pub fn verify_staged(pending: &PendingLauncherUpdate) -> Result<(), String> {
    let staged = &pending.staged_path;
    if staged.is_file() {
        verify_sha256_file(staged, &pending.sha256)
    } else if staged.is_dir() {
        Ok(())
    } else {
        Err(format!("staged path {:?} does not exist", staged))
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
    let form = plan.form;
    let root = staging_root(plan, form);

    // Sweep staging leftovers of earlier attempts: one directory per failed
    // update piled up in the staging base on the user's machine (work item
    // #9). The current attempt's root is never swept.
    match form {
        InstallForm::MacosBundle => {
            if let Some(parent) = plan.target.parent() {
                sweep_stale_staging(
                    parent,
                    ".jipipe-launcher-update-",
                    &root,
                    STALE_STAGING_MAX_AGE,
                    std::time::SystemTime::now(),
                );
            }
        }
        InstallForm::Windows | InstallForm::LinuxAppImage | InstallForm::LinuxBinary => {
            sweep_stale_staging(
                &std::env::temp_dir(),
                "jipipe-launcher-update-",
                &root,
                STALE_STAGING_MAX_AGE,
                std::time::SystemTime::now(),
            );
        }
    }

    // Best-effort removal of any leftovers from a previous attempt.
    cleanup_staging(&root);
    std::fs::create_dir_all(&root)
        .map_err(|e| format!("Failed to create staging directory {:?}: {}", root, e))?;

    // For the AppImage form the artifact file IS the staged item and is named
    // canonically so the per-form path functions ([`staged_source`],
    // [`staged_child_image`]) resolve it the same way on every platform.
    let artifact_path = root.join(format!(
        "artifact{}",
        artifact_extension(&plan.artifact)
    ));
    let appimage_staged_path = root.join(channel::APPIMAGE_NAME);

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
        InstallForm::LinuxAppImage => {
            // The AppImage file needs no extraction; move it to the
            // canonical staged name (same filesystem, so a plain rename).
            std::fs::rename(&artifact_path, &appimage_staged_path)
                .map_err(|e| {
                    format!(
                        "Failed to stage AppImage {:?} to {:?}: {}",
                        artifact_path, appimage_staged_path, e
                    )
                })?;
            appimage_staged_path
        }
        InstallForm::Windows => {
            let extract_dir = root.join("extract");
            if let Err(e) = archive::extract(&artifact_path, &extract_dir) {
                cleanup_staging(&root);
                return Err(e);
            }
            extract_dir.join(channel::WIN_EXE_NAME)
        }
        InstallForm::MacosBundle => {
            let extract_dir = root.join("extract");
            if let Err(e) = archive::extract(&artifact_path, &extract_dir) {
                cleanup_staging(&root);
                return Err(e);
            }
            // The apply item is the staged bundle directory itself — the
            // thing [`staged_source`] resolves — located by name (rename
            // bridge #12), with the constant name as fallback so a
            // genuinely broken archive still errors below.
            let bundle = resolve_staged_macos_bundle(&extract_dir);
            if !bundle.is_dir() {
                cleanup_staging(&root);
                return Err(format!(
                    "Staged bundle {:?} is missing after extraction",
                    bundle
                ));
            }
            bundle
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
            extract_dir.join(channel::LINUX_EXE_NAME)
        }
    };

    Ok(StagedUpdate {
        plan: plan.clone(),
        staged_path,
        sha256,
    })
}

// ---------------------------------------------------------------------------
// Work item #9: cooldown, diagnostics, sweep, parent-side child watch
// ---------------------------------------------------------------------------

/// The current time as Unix-epoch seconds.
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// True while the retry cooldown recorded in `config` still blocks a new
/// self-update attempt at `now_unix`. Absent or expired → allowed. The
/// cooldown is deliberately NOT a gate on the JIPipe flow — it only skips the
/// launcher's own update silently (Global Constraint 6).
pub fn in_cooldown_at(config: &Config, now_unix: i64) -> bool {
    config
        .launcher_update_retry_after
        .map(|until| until > now_unix)
        .unwrap_or(false)
}

/// Records the retry cooldown (`now_unix + UPDATE_RETRY_COOLDOWN_SECS`) in the
/// settings file at `path`. Called by the `--self-update` child after a failed
/// apply; whatever else the config carries (notably the pending flag restored
/// by [`perform_update`]) is preserved.
pub fn set_retry_after(settings: &Path, now_unix: i64) -> Result<(), String> {
    let mut config = Config::load_from(settings);
    config.launcher_update_retry_after = Some(now_unix + UPDATE_RETRY_COOLDOWN_SECS);
    config
        .save_to(settings)
        .map_err(|e| format!("Failed to save the retry cooldown to {:?}: {}", settings, e))
}

/// Clears the retry cooldown in the settings file at `path`. Called after a
/// successful apply; a no-op when no cooldown is recorded.
pub fn clear_retry_after(settings: &Path) -> Result<(), String> {
    let mut config = Config::load_from(settings);
    if config.launcher_update_retry_after.is_none() {
        return Ok(());
    }
    config.launcher_update_retry_after = None;
    config
        .save_to(settings)
        .map_err(|e| format!("Failed to clear the retry cooldown in {:?}: {}", settings, e))
}

/// Removes staging directories of earlier update attempts under `base`: names
/// starting with `prefix`, directories only, older than `max_age`, never
/// `keep` (the current attempt's root). Failures are ignored — a leftover is
/// litter, never a blocker (work item #9: one such directory per failed
/// attempt piled up in the user's `%TEMP%`).
pub fn sweep_stale_staging(
    base: &Path,
    prefix: &str,
    keep: &Path,
    max_age: Duration,
    now: std::time::SystemTime,
) {
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == keep || !path.is_dir() {
            continue;
        }
        if !entry.file_name().to_string_lossy().starts_with(prefix) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|mtime| now.duration_since(mtime).ok())
            .map(|age| age >= max_age)
            .unwrap_or(false);
        if stale {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// The log file for self-update attempts, next to `settings.json`. Both the
/// parent and the `--self-update` child append here: the child's stderr is
/// nulled by design and a Windows GUI build has no console at all, so without
/// this file a failed update leaves no trace on the user's machine — exactly
/// why work item #9's failure could not be diagnosed after the fact.
pub fn self_update_log_path() -> PathBuf {
    platform::data_dir().join("self-update.log")
}

/// Appends one timestamped line to [`self_update_log_path`]; best-effort (a
/// failing log must never fail the update flow it documents).
pub fn append_self_update_log(line: &str) {
    append_log_line_at(
        &self_update_log_path(),
        MAX_LOG_BYTES,
        now_unix(),
        std::process::id(),
        line,
    );
}

/// The testable core of [`append_self_update_log`]: appends
/// `[<unix time> <pid>] <line>` to `path`, starting a fresh file once the
/// existing one grew past `max_bytes`. Also shared with the launch log
/// (`launcher.rs`, issue #19) so both diagnostics logs rotate and format
/// identically.
pub(crate) fn append_log_line_at(path: &Path, max_bytes: u64, now_unix: i64, pid: u32, line: &str) {
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() > max_bytes {
            let _ = std::fs::remove_file(path);
        }
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "[{} {}] {}", now_unix, pid, line);
    }
}

/// Watches `child` for up to `wait` and returns its exit status when it
/// terminates inside the window, `None` when it is still running (the normal
/// case: the child is waiting for this process to exit) or cannot be waited
/// on. Never blocks longer than `wait`.
pub fn wait_child_early_exit(
    child: &mut std::process::Child,
    wait: Duration,
) -> Option<std::process::ExitStatus> {
    let deadline = std::time::Instant::now() + wait;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {}
            Err(_) => return None,
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

// ---------------------------------------------------------------------------
// `--self-update` child: wait for the parent, replace, relaunch (Tasks 5/6)
// ---------------------------------------------------------------------------

/// How long the update poll interval is when waiting for the parent to die.
const PARENT_POLL_INTERVAL: Duration = Duration::from_millis(200);

/// How long the `--self-update` child, after a failed update, waits for a
/// possibly-still-exiting parent before deciding who launches JIPipe (see
/// [`rescue_launch`]).
const RESCUE_PARENT_WAIT: Duration = Duration::from_secs(10);

/// How long the parent watches a freshly spawned `--self-update` child before
/// exiting. A child that dies inside this window never got to run its apply
/// step (it is still waiting for this very process) — most plausibly killed
/// by antivirus right after spawn — so the parent stays alive, shows the
/// failure and continues the JIPipe flow instead of leaving the user with
/// nothing (work item #9).
pub const CHILD_EARLY_EXIT_WAIT: Duration = Duration::from_secs(2);

/// Cooldown between launcher-update *apply* failures, in seconds. The apply
/// runs after the parent exited, so its failure is invisible to the user and
/// a next launch would instantly re-download into the same locked target;
/// the cooldown turns that into one bounded retry per hour while still
/// keeping the update available (work item #9).
pub const UPDATE_RETRY_COOLDOWN_SECS: i64 = 3600;

/// Inter-attempt delays (ms) of the Windows replace. Antivirus and indexer
/// locks are transient — a single `MoveFileExW` turning one of them into a
/// permanently failed update is what work item #9 is about.
#[cfg(windows)]
const WINDOWS_APPLY_RETRY_DELAYS_MS: &[u64] = &[250, 500, 1000, 2000, 2000, 2000, 2000];

/// Staging directories older than this are leftovers from failed attempts
/// (the pending-flag cleanup only ever sees the *current* one) and are swept.
const STALE_STAGING_MAX_AGE: Duration = Duration::from_secs(24 * 3600);

/// Upper bound for `self-update.log`; once the file grows past it, the next
/// line starts a fresh file. Best-effort diagnostics, not an audit log.
pub const MAX_LOG_BYTES: u64 = 256 * 1024;

/// Waits until the process with `pid` no longer exists, or until `timeout`
/// elapses.
///
/// A timeout is **not** a failure: the caller proceeds to the replace, and a
/// still-locked file fails there through the normal error path instead
/// (Review Focus #4). Polling is deliberately coarse (200 ms) — the child runs
/// once, at exit, and might as well be cheap.
fn wait_for_parent(pid: u32, timeout: Duration) {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        if !process_is_alive(pid) {
            return;
        }
        std::thread::sleep(PARENT_POLL_INTERVAL);
    }
}

/// True when `pid` still denotes a live process.
#[cfg(unix)]
fn process_is_alive(pid: u32) -> bool {
    // Signal 0 performs error checking without delivering a signal: it
    // succeeds exactly while the process exists (and we may signal it).
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

/// True when `pid` still denotes a live process.
#[cfg(windows)]
fn process_is_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    unsafe {
        // A zero handle means the process is already gone (or inaccessible —
        // treat both as "not waiting any longer").
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        ok != 0 && code == STILL_ACTIVE as u32
    }
}

/// Fallback for platforms that are neither Unix nor Windows: never waits,
/// which is the safe conservative behavior (apply reports a locked file).
#[cfg(not(any(unix, windows)))]
fn process_is_alive(_pid: u32) -> bool {
    false
}

/// Runs `f` on the config's pending-update flag and always persists the result
/// back to `path`.
///
/// The config is loaded **from `path`** (never implicitly from the real user
/// settings), so callers can drive this against a temp file in tests. `f` gets
/// a mutable reference to the flag — `take()`ing it is the normal way to hand
/// it off — and the final state (including anything `f` left behind) is saved
/// to the same path.
fn with_pending_flag<R>(
    path: &Path,
    f: impl FnOnce(&mut Option<PendingLauncherUpdate>) -> Result<R, String>,
) -> Result<R, String> {
    let mut config = Config::load_from(path);
    let result = f(&mut config.pending_launcher_update);
    if let Err(e) = config.save_to(path) {
        return Err(format!(
            "Failed to save pending-update flag to {:?}: {}",
            path,
            e
        ));
    }
    result
}

/// Replaces the installed launcher with the staged one, per install form.
///
/// All bodies are pinned (spec §"Apply per form"); the temporary-file dance on
/// Linux keeps the target path valid at every moment, so a crash mid-replace
/// can never leave a half-written executable behind.
///
/// Returns `Some(final_path)` only for the macOS bundle form: rename-on-apply
/// (#12) installs the staged bundle under its own name, which can differ from
/// `target` (see [`apply_macos_bundle`]). The other forms replace the target
/// in place, so their "final path" is `target` itself, expressed as `None`
/// ("the target path remains the installed path").
fn apply(form: InstallForm, staged: &Path, target: &Path) -> Result<Option<PathBuf>, String> {
    // The per-form bodies are spelled out separately rather than behind one
    // `match`, because only the current OS's branch is compiled (and thus only
    // that branch must even type-check on any given host).
    #[cfg(windows)]
    {
        if form == InstallForm::Windows {
            return apply_windows(staged, target).map(|_| None);
        }
    }

    #[cfg(target_os = "macos")]
    {
        if form == InstallForm::MacosBundle {
            return apply_macos_bundle(staged, target).map(Some);
        }
    }

    #[cfg(unix)]
    {
        match form {
            InstallForm::LinuxBinary | InstallForm::LinuxAppImage => {
                return apply_unix_file(staged, target).map(|_| None)
            }
            // macOS reaches here in builds where the bundle branch above did
            // not match; treat it as an unsupported combination rather than
            // silently doing the wrong thing.
            _ => return Err(format!("unsupported install form on this platform: {:?}", form)),
        }
    }

    #[cfg(not(unix))]
    {
        let _ = (staged, target);
        Err(format!(
            "unsupported install form on this platform: {:?}",
            form
        ))
    }
}

/// `LinuxBinary` / `LinuxAppImage`: copy to `<target>.updatetmp`, mark it
/// executable, then rename it over the target (atomic within a filesystem).
#[cfg(unix)]
fn apply_unix_file(staged: &Path, target: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tmp_path_for(target);
    // Best-effort removal of a leftover from an earlier failed attempt.
    let _ = std::fs::remove_file(&tmp);

    let result = (|| -> Result<(), String> {
        std::fs::copy(staged, &tmp)
            .map_err(|e| format!("Failed to copy {:?} to {:?}: {}", staged, tmp, e))?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("Failed to chmod {:?}: {}", tmp, e))?;
        std::fs::rename(&tmp, target)
            .map_err(|e| format!("Failed to rename {:?} to {:?}: {}", tmp, target, e))?;
        Ok(())
    })();

    if result.is_err() {
        // Best-effort cleanup so a failure does not leave litter next to the
        // installed launcher.
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The sibling temporary file used by the Unix replace.
#[cfg(unix)]
fn tmp_path_for(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_os_string();
    name.push(".updatetmp");
    PathBuf::from(name)
}

/// Calls `try_once`, retrying through failures with the given inter-attempt
/// delays (milliseconds). The first attempt runs immediately; an empty
/// `delays_ms` means exactly one attempt. Returns the last error.
fn retry_until_ok(
    mut try_once: impl FnMut() -> Result<(), String>,
    delays_ms: &[u64],
) -> Result<(), String> {
    let mut last_err = match try_once() {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };
    for &ms in delays_ms {
        std::thread::sleep(Duration::from_millis(ms));
        match try_once() {
            Ok(()) => return Ok(()),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

/// The sibling file the Windows replace copies the staged exe into before
/// renaming it over the target: `<target>.updating-<pid>`, i.e. always on the
/// target's filesystem.
fn updating_sibling_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_os_string();
    name.push(format!(".updating-{}", std::process::id()));
    PathBuf::from(name)
}

/// Removes `<target>.updating-*` leftovers of earlier attempts (a killed
/// child cannot clean up its own copy). Best-effort; the target itself and
/// unrelated files are never touched.
fn remove_stale_updating_siblings(target: &Path) {
    let Some(parent) = target.parent() else {
        return;
    };
    let Some(file_name) = target.file_name() else {
        return;
    };
    let prefix = format!("{}.updating-", file_name.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// `Windows`: copy the staged exe to a sibling of the target, then
/// `MoveFileExW(..., MOVEFILE_REPLACE_EXISTING)` with retries.
///
/// Two resilience rules (work item #9). First, the child copies instead of
/// moving its own image: a copy only reads it (fine even when it is locked as
/// the running image) and crosses volume boundaries, where a move of a
/// running executable is copy+delete and the delete fails with
/// `ACCESS_DENIED`. The final rename always stays on the target's filesystem
/// because the sibling sits next to the target. Second, the replace retries
/// through transient locks (antivirus scanning the freshly extracted exe, a
/// second launcher instance, the parent's exit not fully released yet)
/// instead of failing the whole update on the first `ACCESS_DENIED`.
///
/// The parent launcher is dead by the time this runs (see
/// [`perform_update`]); if a lock survives all retries, the error surfaces
/// through the caller's failure path, which keeps the update retryable.
#[cfg(windows)]
fn apply_windows(staged: &Path, target: &Path) -> Result<(), String> {
    let sibling = updating_sibling_path(target);
    remove_stale_updating_siblings(target);

    std::fs::copy(staged, &sibling)
        .map_err(|e| format!("Failed to copy {:?} to {:?}: {}", staged, sibling, e))?;

    let result = retry_until_ok(
        || {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING};

            fn wide(p: &Path) -> Vec<u16> {
                p.as_os_str()
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect()
            }

            let src = wide(&sibling);
            let dst = wide(target);
            let ok = unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), MOVEFILE_REPLACE_EXISTING) };
            if ok == 0 {
                return Err(format!(
                    "Failed to replace {:?} with {:?}: {}",
                    target,
                    sibling,
                    std::io::Error::last_os_error()
                ));
            }
            Ok(())
        },
        WINDOWS_APPLY_RETRY_DELAYS_MS,
    );

    if result.is_err() {
        // Do not leave the copy behind on a final failure; a crashed child's
        // copy is removed by the next attempt (see
        // [`remove_stale_updating_siblings`]).
        let _ = std::fs::remove_file(&sibling);
    }
    result
}

/// `MacosBundle`: swap the bundle directory aside, move the new one in,
/// best-effort drop the old bundle, then clear the quarantine attribute.
///
/// Rename-on-apply (#12): the staged bundle is installed under its OWN
/// directory name. The final path is
/// `<target's parent>/<staged file name>`, so a future rename release
/// shipping `JIPipe.app` over an installed `JIPipe Launcher.app` lands as
/// `JIPipe.app` on disk (the installed bundle is renamed once, at the first
/// update after the rename release; the one-time dangle of Dock tiles and
/// aliases at the old path is an accepted maintainer decision, see the
/// design doc's Decisions section). When both names match the behavior is
/// identical to the pre-bridge swap.
///
/// `staged` is the staged bundle **directory** itself (see
/// [`staged_source`]) — the rename source, not an extract dir. The staging
/// root lives next to the target bundle (see [`staging_root`]), so both
/// renames stay on one filesystem and are therefore atomic.
///
/// Returns the path of the bundle actually in place (the thing
/// [`perform_update`] derives the relaunched binary from).
#[cfg(target_os = "macos")]
fn apply_macos_bundle(staged: &Path, target: &Path) -> Result<PathBuf, String> {
    let old_name = match target.file_name().and_then(|n| n.to_str()) {
        Some(n) => n.to_string(),
        None => return Err(format!("cannot derive a bundle name from {:?}", target)),
    };
    let parent = match target.parent() {
        Some(p) => p.to_path_buf(),
        None => return Err(format!("bundle {:?} has no parent directory", target)),
    };
    let old = parent.join(format!(".{}.old", old_name));

    // The bundle the update installs: the staged bundle's own name.
    let staged_name = match staged.file_name().and_then(|n| n.to_str()) {
        Some(n) => n.to_string(),
        None => return Err(format!("cannot derive a bundle name from {:?}", staged)),
    };
    let final_bundle = parent.join(staged_name);

    // A leftover `.old` from a previous attempt must not block the swap.
    let _ = std::fs::remove_dir_all(&old);

    // A missing target is only acceptable when a bundle is already in place
    // under the final name (e.g. a previous apply renamed it already and the
    // process died before cleanup); otherwise nothing was installed here and
    // there is nothing to update. When a non-directory entry occupies the
    // final name instead, say so — the update-failed screen should tell the
    // user what to remove.
    if !target.exists() && !final_bundle.is_dir() {
        if final_bundle.exists() {
            return Err(format!(
                "a non-directory entry occupies the final bundle path {:?}; \
                 remove it and retry the update",
                final_bundle
            ));
        }
        return Err(format!(
            "no installed bundle at {:?} (or under the staged name {:?})",
            target, final_bundle
        ));
    }

    if target.exists() {
        // 1. Move the installed bundle out of the way.
        if let Err(e) = std::fs::rename(target, &old) {
            return Err(format!(
                "Failed to move {:?} aside to {:?}: {}",
                target, old, e
            ));
        }

        // 2. Move the new bundle into place under its own name; undo step 1
        //    on failure so the installed bundle is never left missing.
        if let Err(e) = std::fs::rename(staged, &final_bundle) {
            let _ = std::fs::rename(&old, target);
            return Err(format!(
                "Failed to move {:?} to {:?}: {}",
                staged, final_bundle, e
            ));
        }

        // 3. The old bundle is no longer needed.
        let _ = std::fs::remove_dir_all(&old);
    }

    // 4. Strip the download quarantine flag from the bundle and its binary.
    //    The attribute frequently does not exist, so both failures are ignored.
    let _ = xattr::remove(&final_bundle, "com.apple.quarantine");
    let _ = xattr::remove(
        &final_bundle
            .join("Contents/MacOS")
            .join(channel::MACOS_EXE_NAME),
        "com.apple.quarantine",
    );

    Ok(final_bundle)
}

/// Applies the staged update and returns the path of the freshly installed
/// launcher (the thing [`relaunch`] should start).
///
/// `source` is the staged item to move into place (see [`staged_source`]);
/// `target` is the original path passed as `--target`. The pending-update
/// flag is cleared (and persisted) around the apply: taken before, restored
/// if the apply fails so the next normal launch retries the update instead
/// of losing track of it. On macOS the staging root is removed after a
/// successful apply (final review M2: the child, not the parent, cleans up).
///
/// macOS (rename-on-apply, #12): the staged bundle is installed under its
/// own directory name, so the returned path is the inner binary of the
/// bundle actually in place (`<applied bundle>/Contents/MacOS/` +
/// [`channel::MACOS_EXE_NAME`]) and not the old `--target` bundle, whose
/// name a rename release may have changed. The other forms replace the
/// target in place and return it unchanged.
pub fn perform_update(
    settings: &Path,
    source: &Path,
    target: &Path,
    form: InstallForm,
    staging: &Path,
    parent_pid: u32,
) -> Result<PathBuf, String> {
    wait_for_parent(parent_pid, Duration::from_secs(10));

    let apply_result = with_pending_flag(settings, |flag| {
        let previous = flag.take();
        match apply(form, source, target) {
            Ok(final_path) => Ok(final_path),
            Err(e) => {
                // Put the flag back so the next launch knows an update was
                // staged and still needs applying.
                *flag = previous;
                Err(e)
            }
        }
    });

    let final_path = match apply_result {
        Err(e) => return Err(e),
        Ok(final_path) => final_path,
    };

    // M2: no orphan staging directory. The renames are done; the staging root
    // can go (best-effort — a failure here must not undo a successful apply).
    #[cfg(target_os = "macos")]
    if form == InstallForm::MacosBundle {
        let _ = std::fs::remove_dir_all(staging);
    }

    // On non-macOS platforms the staging root is left for the next launch's
    // pending-flag cleanup to remove; keep the parameter referenced so the
    // binding stays meaningful on every target.
    #[cfg(not(target_os = "macos"))]
    {
        let _ = staging;
    }

    Ok(match final_path {
        // `Some` comes only from the macOS bundle branch (rename-on-apply):
        // the applied bundle is what is in place now, so its inner binary is
        // the relaunch target.
        Some(final_bundle) => final_bundle
            .join("Contents/MacOS")
            .join(channel::MACOS_EXE_NAME),
        // In-place replaces (Windows/Linux): the target path remains the
        // installed path.
        None => target.to_path_buf(),
    })
}

/// Starts the freshly installed launcher as a detached process with all stdio
/// nulled, mirroring [`crate::launcher::launch_in`].
///
/// `new_bin` is the actual binary to start (on macOS the bundle's inner
/// binary, computed by the caller); the args are the original launcher argv.
/// Does **not** exit: the caller decides. Kept separate from [`run_child`] so
/// the relaunch can be tested with a stub binary without ever starting a real
/// launcher (Task 5 test ruling).
pub fn relaunch(new_bin: &Path, args: &[String]) -> Result<(), String> {
    Command::new(new_bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to relaunch {:?}: {}", new_bin, e))?;
    Ok(())
}

/// The launch mode the relaunch argv asks for (`--mode jipipe|imagej`),
/// defaulting to JIPipe — mirrors `main.rs`'s `detect_mode` without the
/// argv[0] heuristic: what the *user* launched is decided by the original
/// argv, not by the child's own (staged) image name.
fn relaunch_mode(relaunch_args: &[String]) -> platform::LaunchMode {
    for (i, arg) in relaunch_args.iter().enumerate() {
        if arg == "--mode" {
            if let Some(value) = relaunch_args.get(i + 1) {
                match value.to_lowercase().as_str() {
                    "imagej" => return platform::LaunchMode::Imagej,
                    "jipipe" => return platform::LaunchMode::Jipipe,
                    _ => {}
                }
            }
        }
    }
    platform::LaunchMode::Jipipe
}

/// The failure rescue: start the installed JIPipe snapshot directly, so a
/// failed update never leaves the user without a launch (work item #9: "it
/// should still launch"). Deliberately NOT a relaunch of the old launcher:
/// parents in the field predate the retry cooldown and would immediately
/// re-attempt the failed update — an endless download/fail/window-flash
/// loop. The mode comes from the original argv so an ImageJ launch stays an
/// ImageJ launch.
fn fallback_launch(relaunch_args: &[String]) -> Result<(), String> {
    launcher::launch_in(&instance::get_instance_dir(), relaunch_mode(relaunch_args))
}

/// Runs the fallback launch, but only once the parent is really gone.
///
/// Division of labor (work item #9): whoever survives, launches JIPipe. A
/// still-running parent observed the child's early exit and continues the
/// JIPipe flow itself — launching here too would start JIPipe twice. The
/// wait first gives a parent that is merely *exiting* (it called
/// `std::process::exit` right after spawning this child) time to finish, so
/// the "alive" check is not a race with a millisecond-wide window.
fn rescue_launch(
    parent_pid: u32,
    relaunch_args: &[String],
    fallback: &mut dyn FnMut(&[String]) -> Result<(), String>,
    wait: Duration,
) {
    wait_for_parent(parent_pid, wait);
    if process_is_alive(parent_pid) {
        append_self_update_log("child: parent still alive; leaving the launch to it");
        return;
    }
    match fallback(relaunch_args) {
        Ok(()) => append_self_update_log("child: fallback launched the installed snapshot"),
        Err(e) => append_self_update_log(&format!("child: fallback launch failed: {}", e)),
    }
}

/// The body of the `--self-update` child process (the production dispatch is
/// [`run_child`]).
///
/// The child **is the staged (new) binary** (final review C2): it already
/// runs the update's code, so it replaces the original target with its own
/// staged source — never with its `current_exe()`, which for an AppImage
/// child points into the read-only squashfs mount. Everything is located from
/// `--target`, `--staging` and the install form (detected on this same
/// machine, so it agrees with the parent's `plan.form`).
///
/// **No GUI is ever created in child mode.** Every failure path ends in the
/// same rescue: record the outcome in the self-update log, keep the update
/// retryable (pending flag restored / cooldown set on apply failure), and —
/// once the parent is gone — start the installed snapshot so the user's
/// original action is never lost (work item #9). The spawned-process calls
/// are injected (`relaunch`, `fallback`) so tests can observe both rescue
/// paths without ever starting a real launcher or JIPipe (Task 5 test
/// ruling); [`run_child`] wires in the production implementations.
///
/// Returns the process exit code instead of exiting.
fn run_child_body(
    settings: &Path,
    target: &Path,
    staging: &Path,
    parent_pid: u32,
    relaunch_args: &[String],
    relaunch: &mut dyn FnMut(&Path, &[String]) -> Result<(), String>,
    fallback: &mut dyn FnMut(&[String]) -> Result<(), String>,
) -> i32 {
    let form = detect_form();
    let source = staged_source(form, staging);
    append_self_update_log(&format!(
        "child: start target={} staging={}",
        target.display(),
        staging.display()
    ));

    match perform_update(settings, &source, target, form, staging, parent_pid) {
        Err(e) => {
            append_self_update_log(&format!("child: apply failed: {}", e));
            // The apply failed: keep the update retryable (perform_update
            // restored the pending flag) and cool the next attempt down so
            // the relaunched flow does not instantly re-download into the
            // same lock.
            let _ = set_retry_after(settings, now_unix());
            rescue_launch(parent_pid, relaunch_args, fallback, RESCUE_PARENT_WAIT);
            1
        }
        Ok(new_bin) => {
            let _ = clear_retry_after(settings);
            append_self_update_log(&format!(
                "child: applied update to {}",
                new_bin.display()
            ));
            match relaunch(&new_bin, relaunch_args) {
                Ok(()) => 0,
                Err(e) => {
                    append_self_update_log(&format!("child: relaunch failed: {}", e));
                    rescue_launch(parent_pid, relaunch_args, fallback, RESCUE_PARENT_WAIT);
                    1
                }
            }
        }
    }
}

/// The production `--self-update` child entry point: wires [`run_child_body`]
/// to the real settings path and process spawning, then exits with the
/// body's exit code. Never returns.
pub fn run_child(
    target: &Path,
    staging: &Path,
    parent_pid: u32,
    relaunch_args: &[String],
) -> ! {
    let code = run_child_body(
        &platform::config_path(),
        target,
        staging,
        parent_pid,
        relaunch_args,
        &mut |bin, args| relaunch(bin, args),
        &mut fallback_launch,
    );
    std::process::exit(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};

    /// The CMS `name` label and package-file download URL per artifact —
    /// exactly what the CMS's `launcherName()` and `packageFileUrl()`
    /// produce. The URLs are `…/-/package_files/<id>/download` and never end
    /// with the artifact file name; that is the shape that defeated the old
    /// URL-suffix matcher (final review C1).
    enum Artifact {
        WinZip,
        AppImage,
        TarGz,
        MacZip,
    }

    impl Artifact {
        fn name(&self) -> &'static str {
            match self {
                Artifact::WinZip => "Launcher (Windows .zip)",
                Artifact::AppImage => "Launcher (Linux .AppImage)",
                Artifact::TarGz => "Launcher (Linux .tar.gz)",
                Artifact::MacZip => "Launcher (macOS .zip)",
            }
        }

        fn url(&self, id: u32) -> String {
            format!(
                "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/{id}/download"
            )
        }

        fn sha256_url(&self, id: u32) -> String {
            format!(
                "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/{}/download",
                id + 100
            )
        }
    }

    /// Builds a CMS-shaped snapshot: `launcher_version = version` and one
    /// download per `(Artifact, sha256)` pair, with the CMS name label, a
    /// `…/package_files/<id>/download` URL and (when `sha256` is `Some`) a
    /// paired sha256 download URL.
    fn snap(version: Option<&str>, downloads: &[(Artifact, Option<bool>)]) -> api::SnapshotInfo {
        api::SnapshotInfo {
            version: "6.0.0 (snapshot 123)".to_string(),
            release_date: None,
            launcher_version: version.map(|v| v.to_string()),
            changelog_url: None,
            downloads: downloads
                .iter()
                .enumerate()
                .map(|(i, (artifact, sha256))| {
                    let id = 1400 + i as u32;
                    api::DownloadInfo {
                        name: artifact.name().to_string(),
                        url: artifact.url(id),
                        mirror_url: None,
                        os: "misc".to_string(),
                        sha256_url: sha256.map(|_| artifact.sha256_url(id)),
                    }
                })
                .collect(),
        }
    }

    /// The exact JSON a CMS (`GitLabSnapshotService` + release schema) emits
    /// for a tagged launcher release: `…/package_files/<id>/download` URLs
    /// (never ending with the artifact file name), `launcherName()` labels,
    /// `launcherVersion`, and `sha256Url` paired with the sidecar file. It is
    /// normalized through [`api::normalize`], the same path a live response
    /// takes — this is the cross-repo seam.
    fn cms_index_snapshot() -> api::SnapshotInfo {
        let json = r#"{
            "data": {
                "version": "6.0.0 (snapshot 1998)",
                "launcherVersion": "99.0.0",
                "downloads": [
                    {"os": "misc", "name": "Launcher installer (Windows .exe)",
                     "url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1400/download"},
                    {"os": "misc", "name": "Launcher (Windows .zip)",
                     "url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1401/download",
                     "sha256Url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1404/download"},
                    {"os": "misc", "name": "Launcher (Linux .AppImage)",
                     "url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1402/download",
                     "sha256Url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1405/download"},
                    {"os": "misc", "name": "Launcher (Linux .tar.gz)",
                     "url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1403/download",
                     "sha256Url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1406/download"},
                    {"os": "misc", "name": "Launcher (macOS .zip)",
                     "url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1407/download",
                     "sha256Url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1408/download"}
                ]
            }
        }"#;
        let resp: api::ApiResponse = serde_json::from_str(json).unwrap();
        api::normalize(resp.data.expect("test JSON carries data"))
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
    fn current_version_override_wins_when_set() {
        assert_eq!(publish_version_override(Some("2.3.41"), "2.2.0"), "2.3.41");
    }

    #[test]
    fn current_version_none_uses_manifest_version() {
        assert_eq!(publish_version_override(None, "2.2.0"), "2.2.0");
    }

    #[test]
    fn plan_no_update_when_index_has_no_launcher_version() {
        let dir = scratch("no-launcher-version");
        let exe = touch(&dir, "jipipe-launcher");
        let appimage = touch(&dir, "app.AppImage");
        let snapshot = snap(None, &[(Artifact::AppImage, Some(true))]);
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
            &[(Artifact::AppImage, Some(true))],
        );
        assert!(matches!(
            select_plan(&equal, InstallForm::LinuxAppImage, &exe, Some(&appimage)),
            UpdateAction::NoUpdate
        ));
        // Parseable but lower than the installed version: not newer.
        let lower = snap(Some("0.0.1"), &[(Artifact::AppImage, Some(true))]);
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
        let snapshot = snap(Some("99.0.0"), &[(Artifact::AppImage, Some(true))]);
        match select_plan(
            &snapshot,
            InstallForm::LinuxAppImage,
            &exe,
            Some(&appimage),
        ) {
            UpdateAction::Proceed(plan) => {
                assert_eq!(plan.version, "99.0.0");
                assert_eq!(plan.target, appimage);
                assert_eq!(
                    plan.artifact.name,
                    "Launcher (Linux .AppImage)",
                    "the artifact is selected by its CMS name label"
                );
                assert!(
                    plan.artifact.url.ends_with("/download"),
                    "CMS download URLs are package-file downloads, got: {}",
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
        let snapshot = snap(Some("99.0.0"), &[(Artifact::MacZip, Some(true))]);
        match select_plan(&snapshot, InstallForm::MacosBundle, &exe, None) {
            UpdateAction::Proceed(plan) => {
                assert_eq!(plan.target, bundle);
                assert_eq!(
                    plan.artifact.name, "Launcher (macOS .zip)",
                    "the artifact is selected by its CMS name label"
                );
                assert!(
                    plan.artifact.url.ends_with("/download"),
                    "CMS download URLs are package-file downloads, got: {}",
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
        let snapshot = snap(Some("99.0.0"), &[(Artifact::WinZip, Some(true))]);
        match select_plan(&snapshot, InstallForm::Windows, &exe, None) {
            UpdateAction::Proceed(plan) => {
                assert_eq!(plan.target, exe);
                assert_eq!(
                    plan.artifact.name, "Launcher (Windows .zip)",
                    "the artifact is selected by its CMS name label"
                );
                assert!(
                    plan.artifact.url.ends_with("/download"),
                    "CMS download URLs are package-file downloads, got: {}",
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
        let snapshot = snap(Some("99.0.0"), &[(Artifact::AppImage, None)]);
        assert!(matches!(
            select_plan(&snapshot, InstallForm::LinuxAppImage, &exe, Some(&appimage)),
            UpdateAction::Skip
        ));
    }

    #[test]
    fn plan_skips_appimage_without_appimage_var() {
        let dir = scratch("skip-no-appimage-var");
        let exe = touch(&dir, "jipipe-launcher");
        let snapshot = snap(Some("99.0.0"), &[(Artifact::AppImage, Some(true))]);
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
        let snapshot = snap(Some("99.0.0"), &[(Artifact::TarGz, Some(true))]);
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
        let snapshot = snap(Some("99.0.0"), &[(Artifact::TarGz, Some(true))]);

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
        let snapshot = snap(Some("99.0.0"), &[(Artifact::MacZip, Some(true))]);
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
            form: InstallForm::LinuxBinary,
            artifact: api::DownloadInfo {
                name: "Launcher (Linux .tar.gz)".to_string(),
                url: "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1403/download".to_string(),
                mirror_url: None,
                os: "linux".to_string(),
                sha256_url: Some("https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1406/download".to_string()),
            },
        };
        let root = staging_root(&plan, plan.form);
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
        // I3: the pid suffix keeps concurrent launcher instances from
        // clobbering each other's in-progress staging.
        let suffix = format!("-99.0.0-{}", std::process::id());
        assert!(
            root.to_string_lossy().ends_with(&suffix),
            "expected staging root to carry the -<version>-<pid> suffix, got {:?}",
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
            form: InstallForm::MacosBundle,
            artifact: api::DownloadInfo {
                name: "Launcher (macOS .zip)".to_string(),
                url: "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1407/download".to_string(),
                mirror_url: None,
                os: "macos".to_string(),
                sha256_url: Some("https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1408/download".to_string()),
            },
        };
        let root = staging_root(&plan, plan.form);
        assert!(
            root.starts_with(&nesting),
            "expected staging root under the bundle parent {:?}, got {:?}",
            nesting,
            root
        );
        assert_eq!(
            root.file_name(),
            Some(format!(
                ".jipipe-launcher-update-99.0.0-{}",
                std::process::id()
            )
            .as_ref()),
            "macOS staging root must be the dot-directory with version and pid"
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
            form: InstallForm::LinuxBinary,
            artifact: api::DownloadInfo {
                name: "Launcher (Linux .tar.gz)".to_string(),
                url: "http://127.0.0.1:1/none.tar.gz".to_string(),
                mirror_url: None,
                os: "linux".to_string(),
                sha256_url: None,
            },
        };
        let root = staging_root(&plan, plan.form);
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

    // --- #12 rename bridge: rename-on-apply of the macOS bundle -------------
    // (the discovery half of the bridge, B1, sits further down under its own
    // heading; this block is the apply half)

    /// Creates a fake bundle directory with an inner binary, mirroring the
    /// real layout (`<bundle>/Contents/MacOS/<MACOS_EXE_NAME>`).
    #[cfg(target_os = "macos")]
    fn fake_bundle(parent: &Path, name: &str) -> PathBuf {
        let bundle = parent.join(name);
        touch(&bundle.join("Contents/MacOS"), channel::MACOS_EXE_NAME);
        bundle
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn apply_macos_bundle_renames_when_names_differ() {
        // The staged archive carries the renamed `JIPipe.app` while the
        // installed bundle still has the old name: the apply installs the
        // staged bundle under its OWN name and reports that path.
        let dir = scratch("apply-macos-rename");
        let target = fake_bundle(&dir, "JIPipe Launcher.app");
        let staged = fake_bundle(&dir.join("staging").join("extract"), "JIPipe.app");

        let final_bundle = apply_macos_bundle(&staged, &target).expect("the apply must succeed");

        assert_eq!(final_bundle, dir.join("JIPipe.app"), "the staged name wins");
        assert!(final_bundle.is_dir(), "the new bundle is in place");
        assert!(
            final_bundle
                .join("Contents/MacOS")
                .join(channel::MACOS_EXE_NAME)
                .is_file(),
            "the new bundle carries its inner binary"
        );
        assert!(!target.exists(), "the old-named bundle is gone");
        assert!(!staged.exists(), "the staged bundle was moved");
        assert!(
            !dir.join(".JIPipe Launcher.app.old").exists(),
            "no .old leftover may remain"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn apply_macos_bundle_same_name_keeps_target_path() {
        // Unchanged behavior when the names match (the bridge release
        // itself, and every update before the rename): same path in place.
        let dir = scratch("apply-macos-same-name");
        let name = "JIPipe Launcher.app";
        let target = fake_bundle(&dir, name);
        let staged = fake_bundle(&dir.join("staging").join("extract"), name);

        let final_bundle = apply_macos_bundle(&staged, &target).expect("the apply must succeed");

        assert_eq!(final_bundle, target, "same name: the target path stays");
        assert!(
            final_bundle
                .join("Contents/MacOS")
                .join(channel::MACOS_EXE_NAME)
                .is_file(),
            "the new bundle is in place"
        );
        assert!(!dir.join(format!(".{}.old", name)).exists());
        assert!(!dir.join("staging").join("extract").join(name).exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn apply_macos_bundle_undoes_when_final_move_fails() {
        // The second rename fails because the final path is already occupied
        // by a non-empty directory (renaming a directory onto a non-empty
        // directory always fails). The installed bundle must be back at the
        // target afterwards.
        let dir = scratch("apply-macos-undo");
        let target = fake_bundle(&dir, "JIPipe Launcher.app");
        let staged = fake_bundle(&dir.join("staging").join("extract"), "JIPipe.app");
        // Occupy the final path: rename(dir -> existing non-empty dir) fails.
        touch(&dir.join("JIPipe.app"), "blocker");

        let err = apply_macos_bundle(&staged, &target)
            .expect_err("a blocked final path must fail the apply");
        assert!(!err.is_empty(), "the error must be reported");

        assert!(
            target.is_dir(),
            "the original bundle must be back at target"
        );
        assert!(
            target
                .join("Contents/MacOS")
                .join(channel::MACOS_EXE_NAME)
                .is_file(),
            "the restored bundle carries its inner binary"
        );
        assert!(
            !dir.join(".JIPipe Launcher.app.old").exists(),
            "no .old leftover"
        );
        assert!(staged.is_dir(), "the staged bundle is untouched");

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn apply_macos_bundle_removes_stale_old_before_swapping() {
        // A `.old` left behind by a crashed earlier attempt must not block
        // the rename of the installed bundle aside.
        let dir = scratch("apply-macos-stale-old");
        let target = fake_bundle(&dir, "JIPipe Launcher.app");
        let staged = fake_bundle(&dir.join("staging").join("extract"), "JIPipe Launcher.app");
        let stale = dir.join(".JIPipe Launcher.app.old");
        touch(&stale.join("Contents"), "stale");

        let final_bundle =
            apply_macos_bundle(&staged, &target).expect("a stale .old must not block the apply");
        assert_eq!(final_bundle, target);
        assert!(!stale.exists(), "the stale .old is gone");
        assert!(target.is_dir(), "the bundle is in place");
        assert!(!staged.exists(), "the staged bundle was moved");

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn apply_macos_bundle_reports_a_stray_entry_at_the_final_path() {
        // Target missing AND the final name taken by a regular FILE: the
        // update cannot complete, and the error must name the final path so
        // the update-failed screen tells the user what blocks it.
        let dir = scratch("apply-macos-stray-final");
        let target = dir.join("JIPipe Launcher.app");
        let staged = fake_bundle(&dir.join("staging").join("extract"), "JIPipe.app");
        let blocker = touch(&dir, "JIPipe.app");

        let err = apply_macos_bundle(&staged, &target)
            .expect_err("a stray file at the final path must fail the apply");

        assert!(
            err.contains(&blocker.display().to_string()),
            "the error names the final path {:?}: {}",
            blocker,
            err
        );
        assert!(
            err.contains("non-directory entry"),
            "the error says a non-directory entry occupies the final path: {}",
            err
        );
        assert!(blocker.is_file(), "the blocker is untouched");
        assert!(staged.is_dir(), "the staged bundle is untouched");

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn apply_macos_bundle_succeeds_after_a_crash_between_the_renames() {
        // Crash window: a previous apply moved the old bundle aside and the
        // new one into place, then died before cleanup. The target is gone
        // but the final bundle exists, so the apply succeeds without a swap
        // and reports the final bundle.
        let dir = scratch("apply-macos-crash-window");
        let target = dir.join("JIPipe Launcher.app");
        let final_bundle = fake_bundle(&dir, "JIPipe.app");
        let staged = fake_bundle(&dir.join("staging").join("extract"), "JIPipe.app");

        let applied = apply_macos_bundle(&staged, &target)
            .expect("an already-applied final bundle must not fail the apply");

        // Actual contract: the guard accepts the already-applied state and
        // skips the swap, so the staged bundle is left in staging (the
        // caller removes the whole staging root afterwards).
        assert_eq!(applied, final_bundle, "the final bundle is reported");
        assert!(
            final_bundle
                .join("Contents/MacOS")
                .join(channel::MACOS_EXE_NAME)
                .is_file(),
            "the final bundle is intact"
        );
        assert!(!target.exists(), "the target bundle is still gone");
        assert!(staged.is_dir(), "no swap happened: the staged bundle stays");

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn perform_update_macos_relaunches_the_applied_bundle_inner_binary() {
        // Rename-on-apply end to end: the returned path is the inner binary
        // of the bundle actually in place (the staged name); the exact-path
        // assertion pins THIS channel's exe name (the stable channel's inner
        // exe is `jipipe-launcher-stable`).
        let dir = scratch("perform-update-macos-rename");
        let target = fake_bundle(&dir, "JIPipe Launcher.app");
        let staging = dir.join(".jipipe-launcher-update-9.9.9-1");
        let staged = fake_bundle(&staging.join("extract"), "JIPipe.app");

        let new_bin = perform_update(
            &dir.join("settings.json"),
            &staged,
            &target,
            InstallForm::MacosBundle,
            &staging,
            dead_pid(),
        )
        .expect("the apply should succeed");

        let final_bundle = dir.join("JIPipe.app");
        assert_eq!(
            new_bin,
            final_bundle
                .join("Contents/MacOS")
                .join(channel::MACOS_EXE_NAME),
            "the relaunch target is the applied bundle's inner binary"
        );
        assert!(new_bin.is_file(), "the relaunch target exists");
        assert!(!target.exists(), "the old-named bundle is gone");
        assert!(!staging.exists(), "the staging root is removed on success");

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

    // --- Task 5: `--self-update` child -------------------------------------

    /// A minimal plan whose target is a regular temp file. `apply` never looks
    /// at the artifact, so the URL fields are left empty on purpose.
    fn temp_target(name: &str) -> (PathBuf, UpdatePlan) {
        let dir = scratch(name);
        let target = dir.join("jipipe-launcher");
        fs::write(&target, b"old").unwrap();
        let plan = UpdatePlan {
            version: "9.9.9".to_string(),
            target: target.clone(),
            form: InstallForm::LinuxBinary,
            artifact: api::DownloadInfo {
                name: "Launcher (Linux .tar.gz)".to_string(),
                url: String::new(),
                mirror_url: None,
                os: "linux".to_string(),
                sha256_url: None,
            },
        };
        (dir, plan)
    }

    /// The pending flag used by the `with_pending_flag` tests.
    fn seeded_flag() -> PendingLauncherUpdate {
        PendingLauncherUpdate {
            version: "9.9.9".to_string(),
            staged_path: PathBuf::from("/tmp/staged/jipipe-launcher"),
            sha256: "abc123".to_string(),
        }
    }

    #[cfg(unix)]
    #[test]
    fn perform_update_linux_applies_new_binary() {
        use std::io::Read;

        let (dir, plan) = temp_target("perform-update-ok");
        let staged = dir.join("staged-binary");
        fs::write(&staged, b"new-contents").unwrap();

        // A real, short-lived child so `wait_for_parent` actually polls: the
        // child exits after ~0.2 s and the update proceeds immediately after.
        // No JIPipe/launcher process is ever spawned (Task 5 test ruling).
        let mut sleeper = Command::new("sleep").arg("0.2").spawn().unwrap();
        let pid = sleeper.id();

        // `kill(pid, 0)` keeps succeeding for an unreaped zombie, so reap the
        // child from a helper thread — otherwise the poll would sit out the
        // full 10 s timeout. This is the real production situation too: the
        // child is reaped by the OS (not by us) once a *different* process is
        // the parent.
        let reaper = std::thread::spawn(move || {
            let _ = sleeper.wait();
        });

        let started = std::time::Instant::now();
        let result = perform_update(
            &dir.join("settings.json"),
            &staged,
            &plan.target,
            InstallForm::LinuxBinary,
            &dir.join("staging-root"),
            pid,
        );
        let _ = reaper.join();
        let elapsed = started.elapsed();

        let new_bin = result.expect("apply should succeed");
        // The returned path is the thing to relaunch: the target itself.
        assert_eq!(new_bin, plan.target);
        // The target was replaced by the staged content.
        let mut contents = String::new();
        fs::File::open(&plan.target)
            .unwrap()
            .read_to_string(&mut contents)
            .unwrap();
        assert_eq!(contents, "new-contents");
        // No leftover temp file next to the target.
        assert!(!tmp_path_for(&plan.target).exists(), "tmp file must be cleaned up");
        // It really waited for the parent (>= ~1 poll interval), not zero.
        assert!(
            elapsed >= Duration::from_millis(50),
            "wait_for_parent returned too early: {:?}",
            elapsed
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn perform_update_restores_pending_flag_on_apply_failure() {
        // Review Focus #4 + brief: the flag handling is factored into
        // `with_pending_flag`, which takes an explicit path, so this test is
        // driven against a temp settings file and never touches the real user
        // config. `apply` itself is made to fail by pointing it at a
        // directory (copy over a directory errors on Linux).
        let dir = scratch("pending-flag-restore");
        let settings = dir.join("settings.json");
        let target_dir = dir.join("not-a-file");
        fs::create_dir_all(&target_dir).unwrap();

        // Seed the flag on disk.
        with_pending_flag(&settings, |flag| {
            *flag = Some(seeded_flag());
            Ok(())
        })
        .unwrap();
        assert!(Config::load_from(&settings).pending_launcher_update.is_some());

        // A failing closure must leave the flag in place — `apply` returning an
        // error is what restores it inside `perform_update`.
        let err = with_pending_flag(&settings, |flag| {
            let previous = flag.take();
            match apply(InstallForm::LinuxBinary, Path::new("/nonexistent"), &target_dir) {
                Ok(final_path) => Ok(final_path),
                Err(e) => {
                    *flag = previous;
                    Err(e)
                }
            }
        })
        .unwrap_err();
        assert!(!err.is_empty());

        let restored = Config::load_from(&settings)
            .pending_launcher_update
            .expect("the pending flag must be restored on apply failure");
        assert_eq!(restored.version, "9.9.9");
        assert_eq!(restored.sha256, "abc123");

        // And a `take`-ing closure clears it on disk.
        let taken = with_pending_flag(&settings, |flag| Ok(flag.take())).unwrap();
        assert_eq!(taken.map(|p| p.version), Some("9.9.9".to_string()));
        assert!(
            Config::load_from(&settings).pending_launcher_update.is_none(),
            "the cleared flag must be persisted"
        );

        // Reading a missing settings file yields no flag (not an error).
        let missing = with_pending_flag(&dir.join("absent.json"), |flag| Ok(flag.take())).unwrap();
        assert!(missing.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn perform_update_reports_apply_failure() {
        // Point the target at a directory so the copy step fails; the error
        // must propagate (the wait itself must not mask it).
        let dir = scratch("perform-update-fail");
        let staged = dir.join("staged");
        fs::write(&staged, b"new").unwrap();
        let plan = UpdatePlan {
            version: "9.9.9".to_string(),
            target: dir.join("target-is-a-dir"),
            form: InstallForm::LinuxBinary,
            artifact: api::DownloadInfo {
                name: String::new(),
                url: String::new(),
                mirror_url: None,
                os: String::new(),
                sha256_url: None,
            },
        };
        fs::create_dir_all(&plan.target).unwrap();

        // Dead-ish pid (a just-exited child) so the wait returns immediately.
        let mut child = Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();

        let err = perform_update(
            &dir.join("settings.json"),
            &staged,
            &plan.target,
            InstallForm::LinuxBinary,
            &dir.join("staging-root"),
            pid,
        )
        .expect_err("copying a file over a directory must fail");
        assert!(!err.is_empty());
        // The target directory is untouched.
        assert!(plan.target.is_dir());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn wait_for_parent_returns_immediately_for_a_dead_pid() {
        let mut child = Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();

        let started = std::time::Instant::now();
        wait_for_parent(pid, Duration::from_secs(5));
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "a dead pid must not be waited for: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn wait_for_parent_gives_up_and_is_not_an_error() {
        // A pid that cannot exist (above the process-id range) must be
        // reported dead immediately, so `wait_for_parent` returns at once and
        // the caller proceeds to apply — a timeout is not a failure.
        let started = std::time::Instant::now();
        wait_for_parent(u32::MAX - 1, Duration::from_secs(5));
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(1),
            "an impossible pid must not block: {:?}",
            elapsed
        );
    }

    #[cfg(unix)]
    #[test]
    fn relaunch_spawns_detached_without_exiting() {
        // The Ok-path relaunch is exercised with a stub binary — never the real
        // launcher and never JIPipe (Task 5 test ruling). The real
        // binary relaunch is covered end-to-end in Task 10.
        assert!(Path::new("/bin/true").exists(), "/bin/true is required for this test");
        relaunch(Path::new("/bin/true"), &["--stub".to_string()])
            .expect("relaunching a stub binary must succeed");

        // A nonexistent binary reports an error instead of panicking.
        let err = relaunch(Path::new("/nonexistent/jipipe-launcher"), &[])
            .expect_err("relaunching a missing binary must fail");
        assert!(err.contains("Failed to relaunch"), "unexpected error: {}", err);
    }

    // --- Task 6: staged-artifact verification for startup cleanup ----------

    #[test]
    fn verify_staged_accepts_matching_file_and_missing_ok_for_dir() {
        use sha2::Digest;

        let dir = scratch("verify-staged");

        // Temp file with known content: correct sha256 → Ok.
        let file = dir.join("staged-binary");
        fs::write(&file, b"jipipe-launcher-bytes").unwrap();
        let mut hasher = sha2::Sha256::new();
        hasher.update(b"jipipe-launcher-bytes");
        let good = format!("{:x}", hasher.finalize());

        let pending = PendingLauncherUpdate {
            version: "9.9.9".to_string(),
            staged_path: file.clone(),
            sha256: good.clone(),
        };
        assert!(
            verify_staged(&pending).is_ok(),
            "a staged file with the right digest must verify"
        );

        // Wrong sha256 → Err.
        let corrupt = PendingLauncherUpdate {
            sha256: "0".repeat(64),
            ..pending.clone()
        };
        let err = verify_staged(&corrupt).unwrap_err();
        assert!(!err.is_empty(), "a corrupt staged file must not verify");

        // Staged file missing → Err.
        let missing_file = PendingLauncherUpdate {
            staged_path: dir.join("nope-binary"),
            ..pending.clone()
        };
        assert!(verify_staged(&missing_file).is_err());

        // The macOS extract dir (no single file to hash): exists → Ok.
        let extract = dir.join("extract");
        fs::create_dir_all(extract.join("JIPipe Launcher.app")).unwrap();
        let dir_pending = PendingLauncherUpdate {
            version: "9.9.9".to_string(),
            staged_path: extract.clone(),
            sha256: good, // the artifact's digest; irrelevant for a dir
        };
        assert!(verify_staged(&dir_pending).is_ok());

        // Dir removed → Err.
        fs::remove_dir_all(&extract).unwrap();
        assert!(verify_staged(&dir_pending).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    // --- Final review C1: cross-repo seam (CMS JSON shape → plan) ---------

    /// The one test that would have caught C1: a REALISTIC CMS-shaped index
    /// (deserialized from JSON exactly as the CMS emits it, with
    /// `…/-/package_files/<id>/download` URLs that do **not** end with the
    /// artifact file name) must select the right artifact for every form by
    /// the CMS `name` label.
    #[test]
    fn cross_repo_select_plan_by_cms_name_label() {
        let dir = scratch("cross-repo-select");

        let exe = touch(&dir, "jipipe-launcher");
        let exe_win = touch(&dir, "jipipe-launcher.exe");
        let appimage = touch(&dir, "app.AppImage");
        let mac_bundle = dir.join("JIPipe Launcher.app");
        let mac_exe = touch(&mac_bundle.join("Contents/MacOS"), "jipipe-launcher");

        let snapshot = cms_index_snapshot();
        // Sanity: the fixture really is CMS-shaped — no URL ends with the
        // artifact file name (that is what the old suffix matcher relied on).
        for d in &snapshot.downloads {
            assert!(
                d.url.ends_with("/download"),
                "fixture must use package-file download URLs, got: {}",
                d.url
            );
        }

        // LinuxBinary (tar.gz)
        match select_plan(&snapshot, InstallForm::LinuxBinary, &exe, Some(&appimage)) {
            UpdateAction::Proceed(plan) => {
                assert_eq!(plan.version, "99.0.0");
                assert_eq!(plan.target, exe);
                assert_eq!(plan.form, InstallForm::LinuxBinary);
                assert_eq!(
                    plan.artifact.url,
                    "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1403/download"
                );
            }
            other => panic!("LinuxBinary: expected Proceed, got {:?}", other),
        }

        // LinuxAppImage
        match select_plan(&snapshot, InstallForm::LinuxAppImage, &exe, Some(&appimage)) {
            UpdateAction::Proceed(plan) => {
                assert_eq!(plan.target, appimage);
                assert_eq!(plan.artifact.url,
                    "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1402/download");
            }
            other => panic!("LinuxAppImage: expected Proceed, got {:?}", other),
        }

        // Windows
        match select_plan(&snapshot, InstallForm::Windows, &exe_win, None) {
            UpdateAction::Proceed(plan) => {
                assert_eq!(plan.target, exe_win);
                assert_eq!(plan.artifact.url,
                    "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1401/download");
            }
            other => panic!("Windows: expected Proceed, got {:?}", other),
        }

        // MacosBundle
        match select_plan(&snapshot, InstallForm::MacosBundle, &mac_exe, None) {
            UpdateAction::Proceed(plan) => {
                assert_eq!(plan.target, mac_bundle);
                assert_eq!(plan.artifact.url,
                    "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1407/download");
            }
            other => panic!("MacosBundle: expected Proceed, got {:?}", other),
        }

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&mac_bundle);
    }

    /// A wrong or missing CMS name label → `NoUpdate` (the old suffix matcher
    /// failed like this for *every* CMS-shaped URL).
    #[test]
    fn select_plan_no_update_for_wrong_or_missing_name() {
        let dir = scratch("select-wrong-name");
        let exe = touch(&dir, "jipipe-launcher");
        let appimage = touch(&dir, "app.AppImage");

        // The AppImage artifact is missing from the index entirely.
        let without_appimage = snap(
            Some("99.0.0"),
            &[(Artifact::WinZip, Some(true)), (Artifact::MacZip, Some(true))],
        );
        assert!(matches!(
            select_plan(
                &without_appimage,
                InstallForm::LinuxAppImage,
                &exe,
                Some(&appimage)
            ),
            UpdateAction::NoUpdate
        ));

        // A near-miss label must not match (exact, case-sensitive).
        let wrong_label = snap(Some("99.0.0"), &[(Artifact::AppImage, Some(true))])
            .downloads
            .iter()
            .map(|d| {
                let mut d = d.clone();
                if d.name == "Launcher (Linux .AppImage)" {
                    d.name = "launcher (linux .appimage)".to_string();
                }
                d
            })
            .collect::<Vec<_>>();
        let wrong_label_snapshot = api::SnapshotInfo {
            downloads: wrong_label,
            ..snap(Some("99.0.0"), &[(Artifact::AppImage, Some(true))])
        };
        assert!(matches!(
            select_plan(
                &wrong_label_snapshot,
                InstallForm::LinuxAppImage,
                &exe,
                Some(&appimage)
            ),
            UpdateAction::NoUpdate
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    /// The per-form staged paths are pure (staging, form) computations
    /// (final review C2/I2). These pin the exact table the worker, child and
    /// tests all agree on.
    ///
    /// The macOS assertions exercise the **fallback**: this test never
    /// creates the extract dir on disk, so [`single_app_bundle`] finds
    /// nothing and the constant-named path is returned — exactly the path
    /// the pre-bridge code computed (a broken archive therefore still fails
    /// at apply time with the existing message). The found-bundle behavior
    /// is pinned by `staged_source_macos_uses_the_found_bundle_regardless_of_name`
    /// and `staged_child_image_macos_uses_found_bundle_inner_binary` below.
    #[test]
    fn staged_source_and_child_image_per_form() {
        let staging = Path::new("/tmp/jipipe-launcher-update-99.0.0-123");
        // Precondition for the macOS fallback assertions below: no readable
        // extract dir exists at this (never-created) pure-path location.
        assert_eq!(
            single_app_bundle(&staging.join("extract")),
            None,
            "the fallback assertions require no extract dir at {:?}",
            staging.join("extract")
        );

        assert_eq!(
            staged_source(InstallForm::Windows, staging),
            staging.join("extract").join(channel::WIN_EXE_NAME)
        );
        assert_eq!(
            staged_source(InstallForm::LinuxBinary, staging),
            staging.join("extract").join(channel::LINUX_EXE_NAME)
        );
        assert_eq!(
            staged_source(InstallForm::LinuxAppImage, staging),
            staging.join(channel::APPIMAGE_NAME)
        );
        assert_eq!(
            staged_source(InstallForm::MacosBundle, staging),
            staging.join("extract").join(channel::MACOS_BUNDLE_NAME),
            "the macOS replace source is the bundle DIRECTORY"
        );

        // Windows / Linux: the child image IS the replace source.
        assert_eq!(
            staged_child_image(InstallForm::Windows, staging),
            staged_source(InstallForm::Windows, staging)
        );
        assert_eq!(
            staged_child_image(InstallForm::LinuxBinary, staging),
            staged_source(InstallForm::LinuxBinary, staging)
        );
        assert_eq!(
            staged_child_image(InstallForm::LinuxAppImage, staging),
            staged_source(InstallForm::LinuxAppImage, staging)
        );
        // macOS: the child runs the inner bundle binary, NOT the bundle dir.
        assert_eq!(
            staged_child_image(InstallForm::MacosBundle, staging),
            staging
                .join("extract")
                .join(channel::MACOS_BUNDLE_NAME)
                .join("Contents/MacOS")
                .join(channel::MACOS_EXE_NAME)
        );
    }

    // --- #12 rename bridge: the staged macOS bundle is found by name -------

    #[cfg(target_os = "macos")]
    #[test]
    fn single_app_bundle_finds_the_only_bundle() {
        // The one `*.app` DIRECTORY in `dir` is found, whatever its name.
        let dir = scratch("single-app-bundle-one");
        let bundle = dir.join("JIPipe.app");
        fs::create_dir_all(&bundle).unwrap();
        assert_eq!(single_app_bundle(&dir), Some(bundle.clone()));

        // Unrelated entries do not disqualify the single bundle.
        touch(&dir, "artifact.zip");
        assert_eq!(single_app_bundle(&dir), Some(bundle));

        // A `*.app` entry that is NOT a directory is not a bundle: alone it
        // is not found ...
        let file_dir = scratch("single-app-bundle-file");
        touch(&file_dir, "JIPipe.app");
        assert_eq!(single_app_bundle(&file_dir), None);

        // ... and it does not disqualify the one real bundle either.
        let mixed = scratch("single-app-bundle-mixed");
        let real = mixed.join("JIPipe.app");
        fs::create_dir_all(&real).unwrap();
        touch(&mixed, "Fake.app");
        assert_eq!(single_app_bundle(&mixed), Some(real));

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&file_dir);
        let _ = fs::remove_dir_all(&mixed);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn single_app_bundle_rejects_zero_and_multiple() {
        // Zero bundles in an existing, empty directory.
        let empty = scratch("single-app-bundle-empty");
        assert_eq!(single_app_bundle(&empty), None);

        // Two `*.app` directories are ambiguous.
        let two = scratch("single-app-bundle-two");
        fs::create_dir_all(two.join("A.app")).unwrap();
        fs::create_dir_all(two.join("B.app")).unwrap();
        assert_eq!(single_app_bundle(&two), None);

        // An unreadable (here: missing) directory finds nothing — the
        // condition under which the constant-name fallback applies.
        assert_eq!(single_app_bundle(&empty.join("missing")), None);

        let _ = fs::remove_dir_all(&empty);
        let _ = fs::remove_dir_all(&two);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn staged_source_macos_uses_the_found_bundle_regardless_of_name() {
        // Rename bridge: the archive carries a bundle whose name differs
        // from the compile-time constant (`Renamed.app` is never a channel
        // constant: in the bridge era the constant was the legacy name, and
        // since the rename release (#12) it is `JIPipe.app` /
        // `JIPipe Volvox.app`).
        let dir = scratch("staged-source-found");
        let staging = dir.join("staging");
        let bundle = staging.join("extract").join("Renamed.app");
        fs::create_dir_all(&bundle).unwrap();

        assert_ne!(
            bundle.file_name().unwrap().to_string_lossy(),
            channel::MACOS_BUNDLE_NAME,
            "precondition: the staged bundle must not carry the constant name"
        );
        assert_eq!(
            staged_source(InstallForm::MacosBundle, &staging),
            bundle,
            "the one *.app directory is used whatever its name"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn staged_child_image_macos_uses_found_bundle_inner_binary() {
        let dir = scratch("staged-child-found");
        let staging = dir.join("staging");
        let bundle = staging.join("extract").join("JIPipe.app");
        fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();

        assert_eq!(
            staged_child_image(InstallForm::MacosBundle, &staging),
            bundle.join("Contents/MacOS").join(channel::MACOS_EXE_NAME),
            "the child runs the found bundle's inner binary"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn resolve_staged_macos_bundle_uses_the_found_bundle() {
        // Parent side of the rename bridge: the archive's only .app
        // directory wins, whatever its name: a zip whose bundle name
        // differs from the constant must stage as the update item instead
        // of being rejected as "Staged bundle ... is missing after
        // extraction".
        let dir = scratch("resolve-staged-found");
        let extract = dir.join("extract");
        let bundle = extract.join("Renamed.app");
        fs::create_dir_all(&bundle).unwrap();

        assert_ne!(
            bundle.file_name().unwrap().to_string_lossy(),
            channel::MACOS_BUNDLE_NAME,
            "precondition: the staged bundle must not carry the constant name"
        );
        assert_eq!(
            resolve_staged_macos_bundle(&extract),
            bundle,
            "the found bundle becomes the staged path"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn resolve_staged_macos_bundle_falls_back_to_the_constant_name() {
        // Inverse pin: no .app directory in the extract dir (a genuinely
        // broken archive) resolves to the constant path — which the
        // existence check in `download_and_stage` then reports as missing,
        // the existing error path.
        let dir = scratch("resolve-staged-fallback");
        let extract = dir.join("extract");
        fs::create_dir_all(&extract).unwrap();
        touch(&extract, "artifact.zip");
        assert_eq!(
            resolve_staged_macos_bundle(&extract),
            extract.join(channel::MACOS_BUNDLE_NAME),
            "no *.app entry -> the constant-named path"
        );

        // A missing (unreadable) extract dir behaves the same.
        let absent = dir.join("absent-extract");
        assert_eq!(
            resolve_staged_macos_bundle(&absent),
            absent.join(channel::MACOS_BUNDLE_NAME)
        );

        let _ = fs::remove_dir_all(&dir);
    }

    // --- Work item #9: Windows lock resilience + failure rescue ------------

    /// A pid that is guaranteed dead *and reaped*, so both `wait_for_parent`
    /// and `process_is_alive` report it gone immediately.
    #[cfg(unix)]
    fn dead_pid() -> u32 {
        let mut child = Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        pid
    }

    #[test]
    fn cooldown_blocks_only_within_its_window() {
        let mut config = Config::default();
        assert!(!in_cooldown_at(&config, 1_000), "no cooldown recorded → allowed");
        config.launcher_update_retry_after = Some(1_500);
        assert!(in_cooldown_at(&config, 1_000), "before the deadline → blocked");
        assert!(!in_cooldown_at(&config, 1_500), "at the deadline → expired");
        assert!(!in_cooldown_at(&config, 1_501), "after the deadline → allowed");
    }

    #[test]
    fn retry_after_set_and_clear_persist() {
        let dir = scratch("retry-after");
        let settings = dir.join("settings.json");

        set_retry_after(&settings, 5_000).unwrap();
        let config = Config::load_from(&settings);
        assert_eq!(
            config.launcher_update_retry_after,
            Some(5_000 + UPDATE_RETRY_COOLDOWN_SECS),
            "the deadline is now + the cooldown"
        );
        // The pending flag (restored by perform_update before this) survives.
        assert!(config.pending_launcher_update.is_none());

        clear_retry_after(&settings).unwrap();
        assert!(Config::load_from(&settings).launcher_update_retry_after.is_none());
        // Clearing without a deadline recorded is a no-op, not an error.
        clear_retry_after(&settings).unwrap();

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn retry_until_ok_retries_through_transient_failures() {
        let mut attempts = 0u32;
        let result = retry_until_ok(
            || {
                attempts += 1;
                if attempts < 3 {
                    Err(format!("locked ({})", attempts))
                } else {
                    Ok(())
                }
            },
            &[1, 1],
        );
        assert!(result.is_ok(), "the third attempt must succeed");
        assert_eq!(attempts, 3);
    }

    #[test]
    fn retry_until_ok_gives_up_after_the_last_delay() {
        let mut attempts = 0u32;
        let result = retry_until_ok(
            || {
                attempts += 1;
                Err("locked".to_string())
            },
            &[1, 2],
        );
        assert!(result.is_err(), "all attempts failed → the last error");
        assert_eq!(attempts, 3, "one attempt plus one per delay");
        assert_eq!(result.unwrap_err(), "locked");
    }

    #[test]
    fn updating_sibling_sits_next_to_target_and_stale_ones_are_swept() {
        let dir = scratch("updating-sibling");
        let target = touch(&dir, "jipipe-launcher-win64.exe");

        let sibling = updating_sibling_path(&target);
        assert_eq!(sibling.parent(), Some(dir.as_path()));
        assert!(
            sibling
                .to_string_lossy()
                .starts_with(&format!("{}.updating-", target.to_string_lossy())),
            "the sibling must be named <target>.updating-<pid>, got {:?}",
            sibling
        );

        // A leftover sibling from an earlier crashed attempt is removed; the
        // target itself and unrelated files are never touched.
        let stale = dir.join("jipipe-launcher-win64.exe.updating-99999");
        fs::write(&stale, b"leftover").unwrap();
        fs::write(dir.join("unrelated.txt"), b"keep").unwrap();
        remove_stale_updating_siblings(&target);
        assert!(!stale.exists(), "stale siblings must be removed");
        assert!(target.exists(), "the target is never removed");
        assert!(dir.join("unrelated.txt").exists(), "unrelated files stay");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sweep_removes_old_staging_dirs_but_keeps_current_and_foreign() {
        let base = scratch("sweep");
        let stale = base.join("jipipe-launcher-update-1.0.0-111");
        let fresh = base.join("jipipe-launcher-update-2.0.0-222");
        let keep = base.join("jipipe-launcher-update-3.0.0-333");
        let foreign = base.join("unrelated-dir");
        for d in [&stale, &fresh, &keep, &foreign] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(stale.join("artifact.zip"), b"x").unwrap();
        fs::write(keep.join("artifact.zip"), b"x").unwrap();

        // `now` far in the future makes every directory look old, but the
        // current attempt's root (`keep`) is spared regardless of age.
        let far_future = std::time::SystemTime::now() + Duration::from_secs(48 * 3600);
        sweep_stale_staging(
            &base,
            "jipipe-launcher-update-",
            &keep,
            Duration::from_secs(24 * 3600),
            far_future,
        );

        assert!(!stale.exists(), "old staging dirs must be removed");
        assert!(!fresh.exists(), "everything older than max_age goes");
        assert!(keep.exists(), "the current staging root is never removed");
        assert!(foreign.exists(), "unrelated directories are never touched");

        // Directories with fresh mtimes survive a 24 h sweep.
        let base2 = scratch("sweep-fresh");
        let d2 = base2.join("jipipe-launcher-update-9.9.9-1");
        fs::create_dir_all(&d2).unwrap();
        sweep_stale_staging(
            &base2,
            "jipipe-launcher-update-",
            &base2.join("none"),
            Duration::from_secs(24 * 3600),
            std::time::SystemTime::now(),
        );
        assert!(d2.exists(), "fresh staging dirs are not swept");

        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&base2);
    }

    #[test]
    fn self_update_log_appends_and_truncates() {
        let dir = scratch("log");
        let log = dir.join("self-update.log");

        append_log_line_at(&log, 1024, 100, 7, "first");
        append_log_line_at(&log, 1024, 101, 7, "second");
        let content = fs::read_to_string(&log).unwrap();
        assert_eq!(content.lines().count(), 2, "each call appends one line");
        assert!(content.contains("[100 7] first"));
        assert!(content.contains("[101 7] second"));

        // A line appended once the file is already past the cap truncates the
        // file; the newest line always survives.
        append_log_line_at(&log, 16, 102, 7, "this line pushes the file past the cap");
        let size_after = fs::metadata(&log).unwrap().len();
        assert!(
            size_after <= 16 + 128,
            "the log must be truncated once past the cap, got {} bytes",
            size_after
        );
        let content = fs::read_to_string(&log).unwrap();
        assert!(content.contains("past the cap"), "the newest line must survive");
        assert!(!content.contains("[100 7] first"), "old content is dropped");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn relaunch_mode_parses_the_mode_flag() {
        let s = |v: &str| v.to_string();
        assert_eq!(relaunch_mode(&[]), platform::LaunchMode::Jipipe);
        assert_eq!(relaunch_mode(&[s("--mode"), s("jipipe")]), platform::LaunchMode::Jipipe);
        assert_eq!(relaunch_mode(&[s("--mode"), s("IMAGEJ")]), platform::LaunchMode::Imagej);
        assert_eq!(relaunch_mode(&[s("--mode"), s("bogus")]), platform::LaunchMode::Jipipe);
        assert_eq!(
            relaunch_mode(&[s("unrelated"), s("--mode"), s("imagej")]),
            platform::LaunchMode::Imagej
        );
    }

    #[cfg(unix)]
    #[test]
    fn early_exit_watch_reports_exited_children_only() {
        let mut fast = Command::new("/bin/sh").arg("-c").arg("exit 3").spawn().unwrap();
        let status = wait_child_early_exit(&mut fast, Duration::from_secs(5))
            .expect("an exited child must be reported");
        assert!(!status.success(), "exit 3 is a failure");
        let _ = fast.wait();

        let mut slow = Command::new("/bin/sh").arg("-c").arg("sleep 30").spawn().unwrap();
        assert!(
            wait_child_early_exit(&mut slow, Duration::from_millis(150)).is_none(),
            "a still-running child is not an early exit"
        );
        let _ = slow.kill();
        let _ = slow.wait();
    }

    #[cfg(unix)]
    #[test]
    fn child_body_apply_failure_sets_cooldown_and_launches_snapshot() {
        // The core of work item #9: when the apply fails after the handoff,
        // the child must (a) record the retry cooldown and (b) launch the
        // installed snapshot so the user is never left windowless.
        let dir = scratch("child-apply-fail");
        let settings = dir.join("settings.json");
        let staging = dir.join("staging"); // empty: the staged binary is missing → apply fails
        fs::create_dir_all(&staging).unwrap();
        let target = touch(&dir, "launcher-old");
        let args = vec!["--mode".to_string(), "jipipe".to_string()];

        let mut fallback_calls: Vec<Vec<String>> = Vec::new();
        let code = run_child_body(
            &settings,
            &target,
            &staging,
            dead_pid(),
            &args,
            &mut |_, _| panic!("relaunch must not run when the apply failed"),
            &mut |a| {
                fallback_calls.push(a.to_vec());
                Ok(())
            },
        );

        assert_eq!(code, 1, "the apply failed → non-zero exit");
        assert_eq!(
            fallback_calls,
            vec![args],
            "the failure must rescue the launch via the fallback"
        );
        let config = Config::load_from(&settings);
        let cooldown = config
            .launcher_update_retry_after
            .expect("an apply failure must set the retry cooldown");
        assert!(cooldown > now_unix(), "the deadline must be in the future");

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn child_body_success_relaunches_new_target_and_clears_cooldown() {
        let dir = scratch("child-success");
        let settings = dir.join("settings.json");
        let staging = dir.join("staging");
        let extract = staging.join("extract");
        fs::create_dir_all(&extract).unwrap();
        // The staged binary the LinuxBinary apply renames over the target.
        let _staged = touch(&extract, channel::LINUX_EXE_NAME);
        let target = touch(&dir, "launcher-old");
        // A cooldown left over from an earlier failure: success must clear it.
        let mut cfg = Config::default();
        cfg.launcher_update_retry_after = Some(now_unix() + 999);
        cfg.save_to(&settings).unwrap();
        let args: Vec<String> = Vec::new();

        let mut relaunch_calls: Vec<(PathBuf, Vec<String>)> = Vec::new();
        let code = run_child_body(
            &settings,
            &target,
            &staging,
            dead_pid(),
            &args,
            &mut |bin, a| {
                relaunch_calls.push((bin.to_path_buf(), a.to_vec()));
                Ok(())
            },
            &mut |_| panic!("the fallback must not run when the update applied"),
        );

        assert_eq!(code, 0);
        assert_eq!(
            relaunch_calls,
            vec![(target, args)],
            "the freshly installed binary is relaunched with the original args"
        );
        assert!(
            Config::load_from(&settings).launcher_update_retry_after.is_none(),
            "a successful apply clears the cooldown"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn child_body_relaunch_failure_launches_snapshot_without_cooldown() {
        // The update applied but the relaunched launcher could not be started:
        // rescue the launch, but do NOT cool down — the update itself worked
        // and the next launch runs the new version.
        let dir = scratch("child-relaunch-fail");
        let settings = dir.join("settings.json");
        let staging = dir.join("staging");
        let extract = staging.join("extract");
        fs::create_dir_all(&extract).unwrap();
        let _staged = touch(&extract, channel::LINUX_EXE_NAME);
        let target = touch(&dir, "launcher-old");
        let args = vec!["--mode".to_string(), "imagej".to_string()];

        let mut fallback_calls: Vec<Vec<String>> = Vec::new();
        let code = run_child_body(
            &settings,
            &target,
            &staging,
            dead_pid(),
            &args,
            &mut |_, _| Err("spawn failed".to_string()),
            &mut |a| {
                fallback_calls.push(a.to_vec());
                Ok(())
            },
        );

        assert_eq!(code, 1);
        assert_eq!(fallback_calls, vec![args], "the relaunch failure must rescue the launch");
        assert!(
            Config::load_from(&settings).launcher_update_retry_after.is_none(),
            "a successful apply must not set the cooldown"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn rescue_launch_skips_fallback_while_parent_alive() {
        // A parent that is still alive observed the child's early exit and
        // runs the JIPipe flow itself; the child must not launch the snapshot
        // too (that would start JIPipe twice).
        let mut sleeper = Command::new("/bin/sh").arg("-c").arg("sleep 30").spawn().unwrap();
        let mut calls: Vec<Vec<String>> = Vec::new();
        rescue_launch(
            sleeper.id(),
            &[],
            &mut |a| {
                calls.push(a.to_vec());
                Ok(())
            },
            Duration::from_millis(150),
        );
        assert!(calls.is_empty(), "a live parent owns the launch");
        let _ = sleeper.kill();
        let _ = sleeper.wait();
    }

    #[cfg(unix)]
    #[test]
    fn rescue_launch_runs_fallback_when_parent_dead() {
        let mut calls: Vec<Vec<String>> = Vec::new();
        rescue_launch(
            dead_pid(),
            &["--mode".to_string(), "jipipe".to_string()],
            &mut |a| {
                calls.push(a.to_vec());
                Ok(())
            },
            Duration::from_secs(5),
        );
        assert_eq!(calls.len(), 1, "a dead parent means the child self-rescues");
    }
}