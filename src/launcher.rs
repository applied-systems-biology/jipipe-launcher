use crate::channel;
use crate::instance;
use crate::platform::{self, LaunchMode};
use crate::self_update;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Upper bound for `launch.log` (the launched JIPipe's stderr capture): once
/// the file grows past it, the next launch starts a fresh file. A JVM in
/// trouble can print a lot; the log is diagnostics, not an archive.
pub const LAUNCH_LOG_MAX_BYTES: u64 = 256 * 1024;

/// The log file every launched JIPipe process's stderr streams into, next to
/// settings.json and self-update.log. Issue #19: the launcher used to spawn
/// JIPipe with nulled stdio and exit, so a JIPipe that died or misbehaved
/// after the launch was completely undiagnosable ("dead exe in taskmgr").
pub fn launch_log_path() -> PathBuf {
    platform::data_dir().join("launch.log")
}

/// The arguments passed to the launched executable: the channel's
/// display-mode argument for JIPipe (jipipe #1372 - JIPipe ignores it
/// harmlessly until it exists), nothing for ImageJ (fiji is
/// channel-agnostic).
fn launch_args(mode: LaunchMode) -> Vec<String> {
    match mode {
        LaunchMode::Jipipe => vec![channel::DISPLAY_MODE_ARG.to_string()],
        LaunchMode::Imagej => Vec::new(),
    }
}

pub fn find_executable(mode: LaunchMode) -> PathBuf {
    let instance_dir = instance::get_instance_dir();
    let exe_name = platform::jaunch_executable_name(mode);
    instance_dir.join(exe_name)
}

pub fn launch(mode: LaunchMode) -> Result<(), String> {
    launch_in(&instance::get_instance_dir(), mode)
}

/// Launch the JIPipe/ImageJ executable inside `instance_dir`.
///
/// `launch` is the production entry point; tests call this with a
/// controlled directory so they exercise the real code paths without ever
/// touching — or spawning — a real installed instance.
pub fn launch_in(instance_dir: &Path, mode: LaunchMode) -> Result<(), String> {
    launch_in_logged(instance_dir, mode, Some(&launch_log_path()))
}

/// The testable core of [`launch_in`]: `stderr_log` is `None` in tests that
/// must not touch the real user data dir (diagnostics are best-effort).
fn launch_in_logged(
    instance_dir: &Path,
    mode: LaunchMode,
    stderr_log: Option<&Path>,
) -> Result<(), String> {
    let exe_name = platform::jaunch_executable_name(mode);
    let exe_path = instance_dir.join(exe_name);
    if !exe_path.exists() {
        let error = format!("Executable not found: {:?}", exe_path);
        if let Some(log) = stderr_log {
            self_update::append_log_line_at(
                log,
                LAUNCH_LOG_MAX_BYTES,
                self_update::now_unix(),
                std::process::id(),
                &format!("launch failed: {}", error),
            );
        }
        return Err(error);
    }

    // Make executable on Unix
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = std::fs::metadata(&exe_path)
            .map_err(|e| format!("Failed to read executable metadata: {}", e))?;
        let mut perms = metadata.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&exe_path, perms)
            .map_err(|e| format!("Failed to set executable permissions: {}", e))?;
    }

    // Spawn as detached process; the child's stderr streams into launch.log
    // (issue #19) so a post-launch failure leaves a trace. The log line and
    // the child's own writes interleave append-only — good enough for
    // diagnostics.
    match spawn_detached(&exe_path, &launch_args(mode), stderr_log) {
        Ok(pid) => {
            if let Some(log) = stderr_log {
                self_update::append_log_line_at(
                    log,
                    LAUNCH_LOG_MAX_BYTES,
                    self_update::now_unix(),
                    pid,
                    &format!("launched {:?} ({})", exe_path, channel::PRODUCT_NAME),
                );
            }
            Ok(())
        }
        Err(e) => {
            if let Some(log) = stderr_log {
                self_update::append_log_line_at(
                    log,
                    LAUNCH_LOG_MAX_BYTES,
                    self_update::now_unix(),
                    std::process::id(),
                    &format!("launch failed: {}", e),
                );
            }
            Err(e)
        }
    }
}

/// Spawn `exe` fully detached (null stdin/stdout; stderr into `stderr_log`
/// when given and openable). Returns the child's pid. A failing log file
/// never fails the launch — diagnostics are best-effort.
fn spawn_detached(
    exe: &Path,
    args: &[String],
    stderr_log: Option<&Path>,
) -> Result<u32, String> {
    let mut command = Command::new(exe);
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null());
    match stderr_log.and_then(open_append_capped) {
        Some(file) => {
            command.stderr(std::process::Stdio::from(file));
        }
        None => {
            command.stderr(std::process::Stdio::null());
        }
    }
    command.args(args);
    let child = command
        .spawn()
        .map_err(|e| format!("Failed to launch {:?}: {}", exe, e))?;
    Ok(child.id())
}

/// Open `path` for appending, rotating it first when it grew past the log
/// size cap. `None` when the file cannot be opened (best-effort logging).
fn open_append_capped(path: &Path) -> Option<std::fs::File> {
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() > LAUNCH_LOG_MAX_BYTES {
            let _ = std::fs::remove_file(path);
        }
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_executable_returns_path_with_name() {
        let path = find_executable(LaunchMode::Jipipe);
        let path_str = path.to_string_lossy();
        assert!(path_str.contains("jipipe") || path_str.contains("ImageJ"));
    }

    #[test]
    fn test_find_executable_imagej_mode() {
        let path = find_executable(LaunchMode::Imagej);
        let path_str = path.to_string_lossy();
        // On Linux this should contain "fiji-linux-x64"
        // On Windows "ImageJ-win64.exe"
        // On macOS "Contents/Resources/Fiji/Fiji.app/Contents/MacOS/fiji-macos-arm64"
        assert!(path_str.contains("fiji") || path_str.contains("ImageJ"));
    }

    #[test]
    fn launch_args_pass_the_display_mode_only_to_jipipe() {
        // The JIPipe launch carries the channel's display-mode argument
        // (jipipe #1372); fiji/ImageJ is channel-agnostic and gets none.
        assert_eq!(launch_args(LaunchMode::Jipipe), vec![channel::DISPLAY_MODE_ARG.to_string()]);
        assert!(launch_args(LaunchMode::Imagej).is_empty());
    }

    #[test]
    fn test_launch_fails_when_no_instance() {
        // Dry-run: point at a guaranteed-empty temp directory so this test
        // exercises the real not-found code path WITHOUT touching (or
        // spawning) any actually-installed JIPipe instance. The old version
        // called `launch(LaunchMode::Jipipe)` directly, which on a machine
        // with an installed snapshot would spawn a real ~1.4 GB JIPipe JVM,
        // and its `is_err() || is_ok()` assertion could never catch that.
        let empty = std::env::temp_dir().join(format!(
            "jipipe-launcher-test-noinstance-{}-{}",
            std::process::id(),
            uuidless_subdir()
        ));
        std::fs::create_dir_all(&empty).unwrap();
        // `None`: no launch log — the test must not append to the real user
        // data dir (side-effect-free dry run).
        let result = launch_in_logged(&empty, LaunchMode::Jipipe, None);
        let _ = std::fs::remove_dir_all(&empty);
        match result {
            Err(e) => assert!(
                e.contains("Executable not found"),
                "expected an executable-not-found error, got: {e}"
            ),
            Ok(()) => panic!("launch_in must fail for a directory with no executable"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn spawn_detached_captures_child_stderr_into_the_launch_log() {
        // Issue #19: the launcher must not discard the launched process's
        // stderr — a JIPipe that dies or misbehaves after the launcher closes
        // was completely undiagnosable ("dead exe in taskmgr"). The spawned
        // child's stderr must land in the given log file.
        let log = std::env::temp_dir().join(format!(
            "jipipe-launcher-test-stderr-{}-{}.log",
            std::process::id(),
            uuidless_subdir()
        ));
        let _ = std::fs::remove_file(&log);

        let pid = spawn_detached(
            Path::new("/bin/sh"),
            &[
                "-c".to_string(),
                "echo boom-from-test >&2".to_string(),
            ],
            Some(&log),
        )
        .expect("spawning /bin/sh must succeed");
        assert!(pid > 0, "spawn must report the child's pid");

        // The child writes asynchronously: poll for the line instead of
        // assuming a fixed delay.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut content = String::new();
        while std::time::Instant::now() < deadline {
            content = std::fs::read_to_string(&log).unwrap_or_default();
            if content.contains("boom-from-test") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(
            content.contains("boom-from-test"),
            "the child's stderr must be captured in {:?}, got: {:?}",
            log,
            content
        );
        let _ = std::fs::remove_file(&log);
    }

    #[cfg(unix)]
    #[test]
    fn spawn_detached_without_a_log_still_spawns() {
        // A failing/absent log file must never prevent the launch itself:
        // diagnostics are best-effort (same rule as self-update.log).
        let pid = spawn_detached(Path::new("/bin/true"), &[], None).expect("spawn must succeed");
        assert!(pid > 0);
    }

    #[test]
    fn launch_failure_is_recorded_in_the_launch_log() {
        // A launch that cannot even spawn (no executable) is logged, so a
        // "nothing appeared" report shows WHY in launch.log.
        let empty = std::env::temp_dir().join(format!(
            "jipipe-launcher-test-noinstance-{}-{}",
            std::process::id(),
            uuidless_subdir()
        ));
        std::fs::create_dir_all(&empty).unwrap();
        let log = std::env::temp_dir().join(format!(
            "jipipe-launcher-test-launchfail-{}-{}.log",
            std::process::id(),
            uuidless_subdir()
        ));
        let _ = std::fs::remove_file(&log);

        let result = launch_in_logged(&empty, LaunchMode::Jipipe, Some(&log));
        assert!(result.is_err(), "no executable: launch must fail");

        let content = std::fs::read_to_string(&log).unwrap_or_default();
        assert!(
            content.contains("launch failed"),
            "the failure must be recorded in the launch log, got: {content:?}"
        );
        let _ = std::fs::remove_dir_all(&empty);
        let _ = std::fs::remove_file(&log);
    }

    #[test]
    fn launch_log_path_lives_in_the_data_dir() {
        // The log must sit next to settings.json and self-update.log so
        // support only ever needs one directory.
        let path = launch_log_path();
        assert_eq!(
            path.parent().map(|p| p.to_path_buf()),
            Some(crate::platform::data_dir()),
            "launch.log belongs into the channel data dir"
        );
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("launch.log"));
    }


    /// A cheap per-test unique suffix so parallel tests don't collide on the
    /// same temp directory name (no `uuid` dependency needed).
    fn uuidless_subdir() -> String {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        COUNTER.fetch_add(1, Ordering::Relaxed).to_string()
    }
}
