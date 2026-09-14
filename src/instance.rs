use crate::archive;
use crate::platform;
use std::path::{Path, PathBuf};
use std::fs::{self, File};

pub fn get_instance_dir() -> PathBuf {
    platform::instance_dir()
}

pub fn is_instance_installed() -> bool {
    let dir = get_instance_dir();
    dir.exists() && dir.is_dir()
}

pub fn install_instance(archive_path: &Path) -> Result<PathBuf, String> {
    let temp_dir = platform::instance_temp_dir();
    let instance_dir = get_instance_dir();

    // Clean up any leftover temp directory
    if temp_dir.exists() {
        fs::remove_dir_all(&temp_dir)
            .map_err(|e| format!("Failed to remove old temp directory: {}", e))?;
    }

    // Extract to temp directory
    fs::create_dir_all(&temp_dir)
        .map_err(|e| format!("Failed to create temp directory: {}", e))?;
    archive::extract(archive_path, &temp_dir)?;

    // Check if the extracted content has a top-level directory (common with tar.gz)
    // If so, move its contents up one level
    flatten_if_single_subdir(&temp_dir)?;

    // Remove old instance directory if it exists
    let parent = instance_dir
        .parent()
        .ok_or_else(|| "Invalid instance directory path: no parent".to_string())?;
    let old_dir = parent.join("snapshot-old");
    if old_dir.exists() {
        fs::remove_dir_all(&old_dir)
            .map_err(|e| format!("Failed to remove old backup directory: {}", e))?;
    }

    // Atomic-ish swap: rename current to old, rename temp to current, remove old
    if instance_dir.exists() {
        fs::rename(&instance_dir, &old_dir)
            .map_err(|e| format!("Failed to rename current instance to backup: {}", e))?;
    }

    fs::rename(&temp_dir, &instance_dir)
        .map_err(|e| {
            // Try to restore old instance if rename failed
            if old_dir.exists() {
                let _ = fs::rename(&old_dir, &instance_dir);
            }
            format!("Failed to move new instance into place: {}", e)
        })?;

    // Clean up old instance
    if old_dir.exists() {
        let _ = fs::remove_dir_all(&old_dir);
    }

    Ok(instance_dir)
}

fn flatten_if_single_subdir(dir: &Path) -> Result<(), String> {
    let entries: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("Failed to read temp directory: {}", e))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();

    // If there's exactly one entry and it's a directory, move its contents up
    if entries.len() == 1 && entries[0].is_dir() {
        let inner_dir = &entries[0];
        let inner_entries: Vec<PathBuf> = fs::read_dir(inner_dir)
            .map_err(|e| format!("Failed to read inner directory: {}", e))?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .collect();

        for entry in inner_entries {
            let file_name = entry
                .file_name()
                .ok_or_else(|| format!("Cannot get file name of {:?}", entry))?;
            let dest = dir.join(file_name);
            fs::rename(&entry, &dest)
                .map_err(|e| format!("Failed to move {:?} to {:?}: {}", entry, dest, e))?;
        }
        fs::remove_dir(inner_dir)
            .map_err(|e| format!("Failed to remove inner directory: {}", e))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_is_instance_installed_false_for_nonexistent() {
        // The default instance dir likely doesn't exist in test environment
        // but we can't guarantee this, so just test that the function doesn't panic
        let _ = is_instance_installed();
    }

    #[test]
    fn test_flatten_single_subdir() {
        let base = std::env::temp_dir().join("test_flatten_single");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        // Create a single subdirectory with a file inside
        let inner = base.join("inner_dir");
        fs::create_dir_all(&inner).unwrap();
        let mut file = File::create(inner.join("file.txt")).unwrap();
        file.write_all(b"test").unwrap();

        flatten_if_single_subdir(&base).unwrap();

        // The file should now be directly under base
        assert!(base.join("file.txt").exists());
        assert!(!base.join("inner_dir").exists());

        // Cleanup
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_flatten_no_subdir() {
        let base = std::env::temp_dir().join("test_flatten_none");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        // Create two files directly (no single subdir to flatten)
        File::create(base.join("file1.txt")).unwrap();
        File::create(base.join("file2.txt")).unwrap();

        flatten_if_single_subdir(&base).unwrap();

        // Files should remain directly under base
        assert!(base.join("file1.txt").exists());
        assert!(base.join("file2.txt").exists());

        // Cleanup
        let _ = fs::remove_dir_all(&base);
    }
}
