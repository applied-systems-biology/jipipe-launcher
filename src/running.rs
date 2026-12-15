//! Detects a running JIPipe instance (issue #19): the launcher must never
//! download or install a snapshot while any process executes from inside
//! the managed instance directory — on Windows the running JVM holds file
//! locks that would break the install swap, and replacing the files under a
//! working instance is wrong on every platform.
//!
//! A process counts as "the instance" when its executable image path lies
//! inside the instance directory (the jaunch executable at the root, or the
//! bundled JVM/MCP broker deep under `java/`). The comparison is
//! component-wise: a sibling directory that merely shares the name prefix
//! (the swap's `<name>-old` backup) never matches.

use std::path::{Path, PathBuf};

/// True when a JIPipe process runs from the channel's managed instance
/// directory. The production gate for the update flow.
pub fn is_instance_running() -> bool {
    is_instance_running_in(&crate::instance::get_instance_dir())
}

/// True when at least one running process executes from inside
/// `instance_dir`. Each platform enumerates the running processes'
/// executable image paths and feeds them through the same decision core.
pub fn is_instance_running_in(instance_dir: &Path) -> bool {
    let image_paths = running_image_paths();
    any_process_inside(instance_dir, &image_paths)
}

/// The executable image paths of all running processes. Best-effort: a
/// process whose image path cannot be read (permissions, exited between
/// snapshot and query) is skipped — a missed detection degrades to the old
/// behavior (the update runs and a locked file fails the swap with a clean
/// error), never to a wrong kill or skip.
#[cfg(target_os = "linux")]
fn running_image_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return paths;
    };
    for entry in entries.flatten() {
        // Only numeric entries are processes.
        if !entry
            .file_name()
            .to_string_lossy()
            .chars()
            .all(|c| c.is_ascii_digit())
        {
            continue;
        }
        if let Ok(image) = std::fs::read_link(entry.path().join("exe")) {
            paths.push(image);
        }
    }
    paths
}

/// macOS has no `/proc`; `ps -axww -o command=` lists full command lines
/// (the jaunch image path is argv[0]). The lines are matched against the
/// instance directory as a path prefix with a boundary check (see
/// [`macos_line_inside`]): a process running FROM the dir matches, while a
/// mere reference to the sibling `-old` backup does not. A residual false
/// positive (a command line that quotes a file inside the dir) is benign: it
/// only defers the update, and the prompt's live re-check clears the block
/// once the process exits.
#[cfg(target_os = "macos")]
fn running_image_paths() -> Vec<PathBuf> {
    let output = std::process::Command::new("ps")
        .args(["-axww", "-o", "command="])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(PathBuf::from)
        .collect()
}

/// macOS decision core over full command lines: the dir string must occur
/// in the line AND be followed by a path boundary (`/`, whitespace, quote,
/// end) — a `volvox-old` reference continues with `-` and never matches.
#[cfg(target_os = "macos")]
fn any_process_inside(instance_dir: &Path, lines: &[PathBuf]) -> bool {
    let dir = instance_dir.to_string_lossy();
    let dir = dir.trim_end_matches('/');
    lines
        .iter()
        .any(|line| macos_line_inside(&line.to_string_lossy(), dir))
}

#[cfg(target_os = "macos")]
fn macos_line_inside(line: &str, dir: &str) -> bool {
    line.match_indices(dir).any(|(start, _)| {
        let after = &line[start + dir.len()..];
        after.is_empty()
            || after.starts_with('/')
            || after.starts_with(char::is_whitespace)
            || after.starts_with('"')
    })
}

/// Windows: a Toolhelp process snapshot (cheap, kernel-side) gives the pids;
/// each pid's full image path comes from `QueryFullProcessImageNameW`
/// (PROCESS_QUERY_LIMITED_INFORMATION works without elevation for normal
/// processes).
#[cfg(windows)]
fn running_image_paths() -> Vec<PathBuf> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let mut paths = Vec::new();

    // SAFETY: Toolhelp enumeration per its contract; the snapshot handle is
    // closed on every exit path below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return paths;
    }

    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

    let mut next = unsafe { Process32FirstW(snapshot, &mut entry) };
    while next != 0 {
        let pid = entry.th32ProcessID;
        // SAFETY: pid comes from a live snapshot entry; the per-process
        // handle is closed right after the query.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if !handle.is_null() {
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = unsafe {
                QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
            };
            if ok != 0 {
                let mut image = String::from_utf16_lossy(&buf[..len as usize]);
                // The API may return the extended-form prefix; strip it so
                // the comparison sees a plain drive path.
                if let Some(stripped) = image.strip_prefix(r"\\?\") {
                    image = stripped.to_string();
                }
                paths.push(PathBuf::from(image));
            }
            unsafe { CloseHandle(handle) };
        }
        next = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    unsafe { CloseHandle(snapshot) };
    paths
}

/// True when at least one of `image_paths` (running processes' executable
/// images) lies inside `instance_dir`. The testable decision core; the
/// platform enumerators feed it.
#[cfg(not(target_os = "macos"))]
fn any_process_inside(instance_dir: &Path, image_paths: &[PathBuf]) -> bool {
    image_paths
        .iter()
        .any(|image_path| image_path_inside(instance_dir, image_path))
}

/// Component-wise "is `image_path` inside `instance_dir`" (case-insensitive
/// on Windows, whose paths carry no guaranteed case).
fn image_path_inside(instance_dir: &Path, image_path: &Path) -> bool {
    #[cfg(windows)]
    {
        let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        lower(image_path).starts_with(lower(instance_dir))
    }
    #[cfg(not(windows))]
    {
        image_path.starts_with(instance_dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(v: &[&str]) -> Vec<PathBuf> {
        v.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn detects_an_executable_directly_inside_the_instance_dir() {
        let dir = Path::new("/data/JIPipeLauncher/instances/volvox");
        assert!(any_process_inside(
            dir,
            &paths(&["/data/JIPipeLauncher/instances/volvox/jipipe-windows-x64-gui.exe"])
        ));
    }

    #[test]
    fn detects_an_executable_in_a_subdirectory_of_the_instance_dir() {
        // The bundled JVM and the MCP broker's java.exe live deep under
        // <instance>/java/win64/<jdk>/bin — they count as the running
        // instance just like the jaunch executable at the root.
        let dir = Path::new("/data/JIPipeLauncher/instances/volvox");
        assert!(any_process_inside(
            dir,
            &paths(&[
                "/data/JIPipeLauncher/instances/volvox/java/win64/zulu21/bin/java.exe"
            ])
        ));
    }

    #[test]
    fn does_not_match_a_sibling_directory_with_a_shared_name_prefix() {
        // The install swap's backup directory is the sibling "<name>-old";
        // a process running from there is NOT the managed instance. The
        // comparison must be component-wise, never a raw string prefix.
        let dir = Path::new("/data/JIPipeLauncher/instances/volvox");
        assert!(!any_process_inside(
            dir,
            &paths(&[
                "/data/JIPipeLauncher/instances/volvox-old/jipipe-windows-x64-gui.exe"
            ])
        ));
    }

    #[test]
    fn no_processes_means_not_running() {
        let dir = Path::new("/data/JIPipeLauncher/instances/volvox");
        assert!(!any_process_inside(dir, &[]));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_enumeration_finds_this_test_process_by_its_image_path() {
        // End-to-end over the real /proc enumerator: the test binary itself
        // runs from target/debug/deps, so an "instance dir" equal to that
        // directory must be reported as running.
        let exe = std::env::current_exe().unwrap();
        let dir = exe.parent().unwrap().to_path_buf();
        assert!(
            is_instance_running_in(&dir),
            "the test process itself runs from {:?}",
            dir
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_enumeration_reports_nothing_for_a_bogus_dir() {
        // A directory that cannot contain any running executable.
        assert!(!is_instance_running_in(Path::new(
            "/jipipe-launcher-test-no-such-dir"
        )));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_command_line_match_honors_path_boundaries() {
        // The ps text matcher must accept the jaunch invocation (dir + argv
        // continuation) and reject the sibling `-old` backup reference.
        let dir = Path::new("/Users/z/Application Support/JIPipeLauncher/instances/volvox");
        let inside = PathBuf::from(format!(
            "{}/jipipe-macos-arm64 --display-mode=volvox",
            dir.display()
        ));
        let sibling = PathBuf::from(format!(
            "{}-old/jipipe-macos-arm64",
            dir.display()
        ));
        assert!(any_process_inside(dir, &[inside]));
        assert!(!any_process_inside(dir, &[sibling]));
    }
}
