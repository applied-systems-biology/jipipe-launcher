use crate::channel;
use crate::instance;
use crate::platform::{self, LaunchMode};
use std::path::{Path, PathBuf};
use std::process::Command;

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
    let exe_name = platform::jaunch_executable_name(mode);
    let exe_path = instance_dir.join(exe_name);
    if !exe_path.exists() {
        return Err(format!(
            "Executable not found: {:?}",
            exe_path
        ));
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

    // Spawn as detached process
    Command::new(&exe_path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .args(launch_args(mode))
        .spawn()
        .map_err(|e| format!("Failed to launch {:?}: {}", exe_path, e))?;

    Ok(())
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
        let result = launch_in(&empty, LaunchMode::Jipipe);
        let _ = std::fs::remove_dir_all(&empty);
        match result {
            Err(e) => assert!(
                e.contains("Executable not found"),
                "expected an executable-not-found error, got: {e}"
            ),
            Ok(()) => panic!("launch_in must fail for a directory with no executable"),
        }
    }

    /// A cheap per-test unique suffix so parallel tests don't collide on the
    /// same temp directory name (no `uuid` dependency needed).
    fn uuidless_subdir() -> String {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        COUNTER.fetch_add(1, Ordering::Relaxed).to_string()
    }
}
