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

    // Atomic-ish swap: temp dir -> instance dir, old instance -> derived
    // backup. The helper derives the temp dir as the sibling
    // `<instance name>-temp`, which is exactly `platform::instance_temp_dir()`
    // for the real instance dir.
    swap_instance_dirs(&instance_dir)?;

    Ok(instance_dir)
}

/// Swaps the freshly extracted (and flattened) temp instance dir into place.
///
/// `temp_dir` is the sibling `<instance name>-temp` directory and `backup` is
/// the sibling `<instance name>-old` directory, both derived from the instance
/// directory's own file name (so "volvox" -> "volvox-old"). Sequence:
///
/// 1. remove a leftover backup from an interrupted install,
/// 2. rename the current instance dir to the backup,
/// 3. rename the temp dir to the instance dir, restoring the backup on
///    failure,
/// 4. remove the backup.
pub(crate) fn swap_instance_dirs(instance_dir: &Path) -> Result<(), String> {
    swap_instance_dirs_observed(instance_dir).0
}

/// The observable core of [`swap_instance_dirs`]: it additionally reports the
/// backup path it created for the current instance (if any), so tests can pin
/// the DERIVED backup name even though the swap removes the backup again
/// within the same call.
fn swap_instance_dirs_observed(instance_dir: &Path) -> (Result<(), String>, Option<PathBuf>) {
    let parent = match instance_dir.parent() {
        Some(parent) => parent,
        None => {
            return (
                Err("Invalid instance directory path: no parent".to_string()),
                None,
            )
        }
    };
    let name = match instance_dir.file_name() {
        Some(name) => name,
        None => {
            return (
                Err("Invalid instance directory path: no file name".to_string()),
                None,
            )
        }
    };
    let temp_dir = parent.join(format!("{}-temp", name.to_string_lossy()));
    let old_dir = parent.join(format!("{}-old", name.to_string_lossy()));

    // Remove a leftover backup from an interrupted install
    if old_dir.exists() {
        if let Err(e) = fs::remove_dir_all(&old_dir) {
            return (
                Err(format!("Failed to remove old backup directory: {}", e)),
                None,
            );
        }
    }

    // Rename current to old, rename temp to current, remove old
    let mut backup = None;
    if instance_dir.exists() {
        if let Err(e) = fs::rename(instance_dir, &old_dir) {
            return (
                Err(format!("Failed to rename current instance to backup: {}", e)),
                None,
            );
        }
        backup = Some(old_dir.clone());
    }

    if let Err(e) = fs::rename(&temp_dir, instance_dir) {
        // Try to restore old instance if rename failed
        if backup.is_some() && old_dir.exists() {
            let _ = fs::rename(&old_dir, instance_dir);
        }
        return (
            Err(format!("Failed to move new instance into place: {}", e)),
            backup,
        );
    }

    // Clean up old instance
    if old_dir.exists() {
        let _ = fs::remove_dir_all(&old_dir);
    }

    (Ok(()), backup)
}

/// Migrates the legacy `snapshot` instance directory (the retired snapshot
/// launcher's name) to the channel's instance directory, once at startup.
///
/// Runs the rename only when `instance_dir`'s parent has a `snapshot`
/// directory AND `instance_dir` itself does not exist yet. In every other case
/// (target already present, legacy absent, neither present) it is a no-op.
/// It never deletes anything: when both exist, the legacy copy is left in
/// place for manual cleanup.
// The startup call site is volvox-only (main.rs); under the stable feature
// the function exists so the migration tests can run on both channels.
#[cfg_attr(not(feature = "volvox"), allow(dead_code))]
pub fn migrate_legacy_instance_dir(instance_dir: &Path) -> Result<(), String> {
    let Some(parent) = instance_dir.parent() else {
        return Ok(());
    };
    let legacy = parent.join("snapshot");
    if !legacy.is_dir() || instance_dir.exists() {
        return Ok(());
    }
    fs::rename(&legacy, instance_dir).map_err(|e| {
        format!(
            "Failed to migrate legacy instance dir {:?} to {:?}: {}",
            legacy, instance_dir, e
        )
    })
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
    use crate::channel;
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

    // A unique temp root per test. Every function under test receives an
    // explicit path under this root, so the tests never touch the real user
    // data directory.
    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "jipipe-launcher-test-{}-{}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn migrate_legacy_moves_snapshot_into_volvox() {
        // root/instances/snapshot/{file} -> migrate(root/instances/volvox)
        // -> the file ends up at root/instances/volvox/{file}, snapshot gone.
        let root = temp_root("migrate-moves");
        let instances = root.join("instances");
        let legacy = instances.join("snapshot");
        fs::create_dir_all(&legacy).unwrap();
        File::create(legacy.join("jipipe.jar")).unwrap();

        let target = instances.join("volvox");
        migrate_legacy_instance_dir(&target).unwrap();

        assert!(target.join("jipipe.jar").is_file());
        assert!(!legacy.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn migrate_legacy_is_a_noop_when_target_exists() {
        // Both dirs exist with distinct files: nothing is merged into the
        // target and nothing (legacy dir included) is removed.
        let root = temp_root("migrate-noop-both");
        let instances = root.join("instances");
        let legacy = instances.join("snapshot");
        fs::create_dir_all(&legacy).unwrap();
        File::create(legacy.join("legacy-file.txt")).unwrap();
        let target = instances.join("volvox");
        fs::create_dir_all(&target).unwrap();
        File::create(target.join("target-file.txt")).unwrap();

        migrate_legacy_instance_dir(&target).unwrap();

        assert!(target.join("target-file.txt").is_file());
        assert!(!target.join("legacy-file.txt").exists());
        assert!(legacy.join("legacy-file.txt").is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn migrate_legacy_is_a_noop_when_neither_exists() {
        let root = temp_root("migrate-noop-none");
        let instances = root.join("instances");
        fs::create_dir_all(&instances).unwrap();

        let target = instances.join("volvox");
        migrate_legacy_instance_dir(&target).unwrap();

        // Nothing was conjured up, and nothing was created on the way.
        assert!(!target.exists());
        assert_eq!(fs::read_dir(&instances).unwrap().count(), 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn migrate_legacy_is_a_noop_when_only_target_exists() {
        let root = temp_root("migrate-noop-target-only");
        let instances = root.join("instances");
        let target = instances.join("volvox");
        fs::create_dir_all(&target).unwrap();
        File::create(target.join("installed.txt")).unwrap();

        migrate_legacy_instance_dir(&target).unwrap();

        assert!(target.join("installed.txt").is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn migrate_legacy_tolerates_a_missing_instances_parent() {
        // Brand-new machine: neither the data dir nor instances/ exists.
        let root = temp_root("migrate-noop-no-parent");
        let target = root.join("instances").join("volvox");

        migrate_legacy_instance_dir(&target).unwrap();

        assert!(!target.exists());
        assert!(!target.parent().unwrap().exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn install_backup_name_derives_from_instance_dir() {
        // The swap's backup dir is derived from the instance dir's own name:
        // "volvox" -> "volvox-old" (the retired literal "snapshot-old" must
        // never appear, including for the volvox instance dir).
        //
        // The swap is sub-millisecond, so the backup is gone by the time the
        // helper returns. The name is therefore pinned exactly by capturing
        // the path the helper renames the current dir to (test hook) and by
        // the restore-on-failure path: with the current instance present but
        // the sibling temp dir absent, moving the temp dir into place fails
        // (ENOENT), the instance is restored from that same backup, and the
        // restore deletes it.
        let root = temp_root("swap-backup-name");
        let instances = root.join("instances");
        let instance_dir = instances.join("volvox");
        fs::create_dir_all(&instance_dir).unwrap();
        File::create(instance_dir.join("current-install.txt")).unwrap();
        // Note: no volvox-temp sibling - the move into place must fail.

        let (outcome, backup_used) = swap_instance_dirs_observed(&instance_dir);

        // The captured backup path is exactly "<name>-old".
        assert_eq!(
            backup_used,
            Some(instances.join("volvox-old")),
            "the backup must be derived from the instance dir name"
        );
        assert!(outcome.is_err(), "swap must fail when the temp dir is absent");

        // Restored from the derived backup: the content is back, the backup
        // path was consumed by the restore, and the retired hard-coded name
        // materialized nowhere.
        assert!(instance_dir.join("current-install.txt").is_file());
        assert!(!instances.join("volvox-old").exists());
        assert!(!instances.join("snapshot-old").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn swap_instance_dirs_succeeds_and_leaves_no_backup() {
        let root = temp_root("swap-happy");
        let instances = root.join("instances");
        let instance_dir = instances.join("volvox");
        fs::create_dir_all(&instance_dir).unwrap();
        File::create(instance_dir.join("old-content.txt")).unwrap();
        // A leftover backup from a crashed install is removed first.
        let leftover = instances.join("volvox-old");
        fs::create_dir_all(&leftover).unwrap();
        File::create(leftover.join("stale.txt")).unwrap();
        // The temp dir install_instance would have filled.
        let temp_dir = instances.join("volvox-temp");
        fs::create_dir_all(&temp_dir).unwrap();
        File::create(temp_dir.join("fresh.txt")).unwrap();

        swap_instance_dirs(&instance_dir).unwrap();

        assert!(instance_dir.join("fresh.txt").is_file());
        assert!(!instance_dir.join("old-content.txt").exists());
        assert!(!leftover.exists());
        assert!(!temp_dir.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn platform_temp_dir_rule_is_the_swap_sibling_rule() {
        // Pins, with pure path algebra on an explicit fake root (never the
        // real user data dir), the invariant the install comments rely on:
        // the temp dir the platform pairs with an instance dir is exactly
        // the `<name>-temp` sibling the swap helper derives from the dir it
        // is given. instance_temp_dir() builds on the same helper, so the
        // install extraction target and the swap source can never diverge.
        let instances = std::env::temp_dir()
            .join("jipipe-launcher-test-invariant")
            .join("instances");
        let instance_dir = instances.join(channel::INSTANCE_DIR_NAME);

        assert_eq!(
            platform::instance_temp_dir_for(&instance_dir),
            instance_dir
                .parent()
                .unwrap()
                .join(format!("{}-temp", channel::INSTANCE_DIR_NAME))
        );
    }
}
