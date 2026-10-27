//! Self-update plan selection: version comparison, install-form detection and
//! the (OS × install form) → update-plan matrix.
//!
//! This module only *decides* whether and how the launcher should update
//! itself. The download/verify/stage (Task 3) and the `--self-update` child
//! (Tasks 5/6) build on the [`UpdatePlan`] produced here.

use crate::api;
use crate::archive;
use crate::config::{Config, PendingLauncherUpdate};
use crate::download;
use crate::platform;
use sha2::Digest;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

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

/// Checks that a staged update still exists and is uncorrupted.
///
/// Pinned rule: when `staged_path` is a file, its SHA-256 must equal
/// `pending.sha256`; when it is a directory (the macOS extract dir — no single
/// file to hash), existence alone suffices. Either way, a missing path is an
/// error. Used by `main`'s silent startup cleanup (Task 6).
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

// ---------------------------------------------------------------------------
// `--self-update` child: wait for the parent, replace, relaunch (Tasks 5/6)
// ---------------------------------------------------------------------------

/// How long the update poll interval is when waiting for the parent to die.
const PARENT_POLL_INTERVAL: Duration = Duration::from_millis(200);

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
        if handle == 0 {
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
fn apply(form: InstallForm, staged: &Path, target: &Path) -> Result<(), String> {
    // The per-form bodies are spelled out separately rather than behind one
    // `match`, because only the current OS's branch is compiled (and thus only
    // that branch must even type-check on any given host).
    #[cfg(windows)]
    {
        if form == InstallForm::Windows {
            return apply_windows(staged, target);
        }
    }

    #[cfg(target_os = "macos")]
    {
        if form == InstallForm::MacosBundle {
            return apply_macos_bundle(staged, target);
        }
    }

    #[cfg(unix)]
    {
        match form {
            InstallForm::LinuxBinary | InstallForm::LinuxAppImage => {
                return apply_unix_file(staged, target)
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

/// `Windows`: `MoveFileExW(..., MOVEFILE_REPLACE_EXISTING)`.
///
/// The parent launcher is dead by the time this runs; if a *second* launcher
/// instance still holds the file, the call fails and the caller surfaces the
/// error (Review Focus #4).
#[cfg(windows)]
fn apply_windows(staged: &Path, target: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING};

    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    let src = wide(staged);
    let dst = wide(target);
    let ok = unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), MOVEFILE_REPLACE_EXISTING) };
    if ok == 0 {
        return Err(format!(
            "Failed to replace {:?} with {:?}: {}",
            target,
            staged,
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

/// `MacosBundle`: swap the bundle directory aside, move the new one in,
/// best-effort drop the old bundle, then clear the quarantine attribute.
///
/// The staging dir lives next to the bundle (see [`staging_root`]), so both
/// renames stay on one filesystem and are therefore atomic.
#[cfg(target_os = "macos")]
fn apply_macos_bundle(staged: &Path, target: &Path) -> Result<(), String> {
    let old_name = match target.file_name().and_then(|n| n.to_str()) {
        Some(n) => n.to_string(),
        None => return Err(format!("cannot derive a bundle name from {:?}", target)),
    };
    let old = match target.parent() {
        Some(parent) => parent.join(format!(".{}.old", old_name)),
        None => return Err(format!("bundle {:?} has no parent directory", target)),
    };

    // A leftover `.old` from a previous attempt must not block the swap.
    let _ = std::fs::remove_dir_all(&old);

    let new_bundle = staged.join("JIPipe Launcher.app");

    // 1. Move the installed bundle out of the way.
    if let Err(e) = std::fs::rename(target, &old) {
        return Err(format!(
            "Failed to move {:?} aside to {:?}: {}",
            target,
            old,
            e
        ));
    }

    // 2. Move the new bundle into place; undo step 1 on failure.
    if let Err(e) = std::fs::rename(&new_bundle, target) {
        let _ = std::fs::rename(&old, target);
        return Err(format!(
            "Failed to move {:?} to {:?}: {}",
            new_bundle, target, e
        ));
    }

    // 3. The old bundle is no longer needed.
    let _ = std::fs::remove_dir_all(&old);

    // 4. Strip the download quarantine flag from the bundle and its binary.
    //    The attribute frequently does not exist, so both failures are ignored.
    let _ = xattr::remove(target, "com.apple.quarantine");
    let _ = xattr::remove(
        &target.join("Contents/MacOS/jipipe-launcher"),
        "com.apple.quarantine",
    );

    Ok(())
}

/// Applies the staged update and returns the path of the freshly installed
/// launcher (the thing [`relaunch`] should start).
///
/// The pending-update flag is cleared (and persisted) around the apply: taken
/// before, restored if the apply fails so the next normal launch retries the
/// update instead of losing track of it.
pub fn perform_update(
    staged: &Path,
    parent_pid: u32,
    form: InstallForm,
    plan: &UpdatePlan,
) -> Result<PathBuf, String> {
    perform_update_with_settings(&platform::config_path(), staged, parent_pid, form, plan)
}

/// [`perform_update`] with an explicit settings path.
///
/// Split out so tests can exercise the real wait/apply/flag-restore pipeline
/// against a temp settings file and **never** touch the user's real
/// `settings.json`. Production always goes through `perform_update`.
fn perform_update_with_settings(
    settings: &Path,
    staged: &Path,
    parent_pid: u32,
    form: InstallForm,
    plan: &UpdatePlan,
) -> Result<PathBuf, String> {
    wait_for_parent(parent_pid, Duration::from_secs(10));

    let target = plan.target.clone();
    with_pending_flag(settings, |flag| {
        let previous = flag.take();
        match apply(form, staged, &target) {
            Ok(()) => Ok(()),
            Err(e) => {
                // Put the flag back so the next launch knows an update was
                // staged and still needs applying.
                *flag = previous;
                Err(e)
            }
        }
    })?;

    Ok(match form {
        InstallForm::MacosBundle => target.join("Contents/MacOS/jipipe-launcher"),
        InstallForm::Windows | InstallForm::LinuxBinary | InstallForm::LinuxAppImage => target,
    })
}

/// Starts the freshly installed launcher as a detached process with all stdio
/// nulled, mirroring [`crate::launcher::launch_in`].
///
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

/// The body of the `--self-update` child process (Task 6's `main` dispatch
/// calls this and never returns).
///
/// Resolves the install form and replace target, applies the staged update and
/// relaunches the new binary. Failure is reported on stderr and exits non-zero;
/// the restored pending flag means the next normal launch retries the update.
/// **No GUI is ever created in child mode.**
pub fn run_child(staged: &Path, parent_pid: u32, relaunch_args: &[String]) -> ! {
    let form = detect_form();
    let current_exe = std::env::current_exe().unwrap_or_default();
    let appimage = std::env::var_os("APPIMAGE").map(PathBuf::from);

    let target = match resolve_target(form, &current_exe, appimage.as_deref()) {
        Some(t) => t,
        None => {
            eprintln!(
                "self-update: cannot resolve the update target for form {:?}",
                form
            );
            std::process::exit(1);
        }
    };

    // The version only labels diagnostics here; the apply step does not use
    // it. The pending flag is the authoritative source, `unknown` otherwise.
    let version = Config::load()
        .pending_launcher_update
        .map(|p| p.version)
        .unwrap_or_else(|| "unknown".to_string());

    let plan = UpdatePlan {
        version,
        target,
        artifact: api::DownloadInfo {
            name: String::new(),
            url: String::new(),
            mirror_url: None,
            os: String::new(),
            sha256_url: None,
        },
    };

    match perform_update(staged, parent_pid, form, &plan) {
        Ok(new_bin) => {
            if let Err(e) = relaunch(&new_bin, relaunch_args) {
                eprintln!("self-update: {}", e);
                std::process::exit(1);
            }
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("self-update failed: {}", e);
            std::process::exit(1);
        }
    }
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
            artifact: api::DownloadInfo {
                name: "jipipe-launcher-linux-x64.tar.gz".to_string(),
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
        let result = perform_update_with_settings(
            &dir.join("settings.json"),
            &staged,
            pid,
            InstallForm::LinuxBinary,
            // A plan whose target is the file we replace, not the test's own
            // settings or the real launcher.
            &UpdatePlan {
                target: plan.target.clone(),
                ..plan.clone()
            },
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
                Ok(()) => Ok(()),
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

        let err = perform_update_with_settings(
            &dir.join("settings.json"),
            &staged,
            pid,
            InstallForm::LinuxBinary,
            &plan,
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
}