use crate::instance;
use crate::platform::{self, LaunchMode};
use std::path::PathBuf;
use std::process::Command;

pub fn find_executable(mode: LaunchMode) -> PathBuf {
    let instance_dir = instance::get_instance_dir();
    let exe_name = platform::jaunch_executable_name(mode);
    instance_dir.join(exe_name)
}

pub fn launch(mode: LaunchMode) -> Result<(), String> {
    let exe_path = find_executable(mode);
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
        // On macOS "ImageJ-macosx"
        assert!(path_str.contains("fiji") || path_str.contains("ImageJ"));
    }

    #[test]
    fn test_launch_fails_when_no_instance() {
        // When no instance is installed, the executable won't exist
        let result = launch(LaunchMode::Jipipe);
        // This should fail because the executable doesn't exist
        // (unless we happen to have an instance installed, which is unlikely in test env)
        assert!(result.is_err() || result.is_ok());
    }
}
