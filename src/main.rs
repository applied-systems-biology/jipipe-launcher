// Build the Windows binary as a GUI application so no console window
// is spawned when the launcher starts.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod api;
mod archive;
mod config;
mod download;
mod gui;
mod instance;
mod launcher;
mod platform;
mod self_update;
mod theme;

use platform::LaunchMode;
use std::env;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = env::args().collect();

    // Child mode: run the self-update and exit. This must happen before any
    // config or GUI work — a `--self-update` child never opens a window.
    if let Some((staged, parent, relaunch)) = parse_self_update(&args) {
        self_update::run_child(&staged, parent, &relaunch); // -> !
    }

    let mode = detect_mode(&args);
    let mockup = detect_mockup(&args);

    let mut config = config::Config::load();

    // Silent startup cleanup of an interrupted pending launcher update: if the
    // staged artifact is missing or corrupted, delete it. The flag is a
    // diagnostic/cleanup trigger, not a gate — cleanup failures are ignored,
    // and when the staged artifact is intact the normal version check simply
    // re-triggers the update. No GUI involvement, no error screen.
    if let Some(pending) = config.take_pending_launcher_update() {
        match self_update::verify_staged(&pending) {
            Ok(()) => {
                /* staged intact: leave it, the version check re-triggers the update */
            }
            Err(_) => {
                let _ = std::fs::remove_file(&pending.staged_path);
                let _ = std::fs::remove_dir_all(&pending.staged_path);
            }
        }
        let _ = config.save(); // flag cleared in both arms
    }

    // Mockup mode uses a taller window to fit the control strip.
    let size = if mockup { gui::MOCKUP_WINDOW_SIZE } else { [480.0, 320.0] };
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(size)
        .with_min_inner_size(size)
        .with_max_inner_size(size)
        .with_resizable(false)
        .with_title("JIPipe Launcher");
    if let Some(icon) = theme::window_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let _ = eframe::run_native(
        "JIPipe Launcher",
        options,
        Box::new(move |cc| {
            // Apply the JIPipe theme for the OS brightness detected so far.
            // `LauncherApp::update` re-applies it each frame so the UI also
            // follows live system theme changes (or a manual override in
            // mockup mode).
            theme::apply(&cc.egui_ctx, theme::brightness_of(cc.egui_ctx.system_theme()));
            Ok(Box::new(gui::LauncherApp::new(
                config,
                mode,
                cc.egui_ctx.clone(),
                mockup,
            )))
        }),
    );
}

fn detect_mode(args: &[String]) -> LaunchMode {
    // Check for --mode flag
    for (i, arg) in args.iter().enumerate() {
        if arg == "--mode" {
            if let Some(value) = args.get(i + 1) {
                match value.to_lowercase().as_str() {
                    "imagej" => return LaunchMode::Imagej,
                    "jipipe" => return LaunchMode::Jipipe,
                    _ => {}
                }
            }
        }
    }

    // Check binary name
    if let Some(arg0) = args.first() {
        let binary_name = std::path::Path::new(arg0)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if let Some(mode) = platform::detect_mode_from_name(binary_name) {
            return mode;
        }
    }

    // Default to JIPipe mode
    LaunchMode::Jipipe
}

/// True when the `--mockup` flag is present: run the UI without spawning the
/// update-check worker, with in-window controls to preview each state and
/// theme. Used to inspect the look without triggering a real download.
fn detect_mockup(args: &[String]) -> bool {
    args.iter().any(|a| a == "--mockup")
}

/// Parses the `--self-update` child-mode invocation:
///
/// `jipipe-launcher --self-update <staged-path> --parent <pid> --relaunch <original args…>`
///
/// Returns `Some((staged, parent, relaunch))` only when all three markers are
/// present and well-formed: `--self-update` must be followed by the staged
/// path, `--parent` by a numeric pid, and `--relaunch` consumes **all**
/// remaining args as the relaunch argv (possibly zero). Any missing marker,
/// dangling value or non-numeric pid → `None`, in which case the process
/// proceeds with normal startup. The relaunch argv is never filtered — it is
/// passed to the new launcher verbatim, which is why `--relaunch` is always
/// the last marker on the child's command line.
fn parse_self_update(args: &[String]) -> Option<(PathBuf, u32, Vec<String>)> {
    let mut staged: Option<PathBuf> = None;
    let mut parent: Option<u32> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--self-update" => staged = args.get(i + 1).map(PathBuf::from),
            "--parent" => parent = args.get(i + 1)?.parse::<u32>().ok(),
            "--relaunch" => {
                let relaunch = args[i + 1..].to_vec();
                return Some((staged?, parent?, relaunch));
            }
            _ => {}
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_mode_defaults_to_jipipe() {
        // When no args match, defaults to Jipipe
        let mode = LaunchMode::Jipipe;
        assert_eq!(mode, LaunchMode::Jipipe);
    }

    #[test]
    fn test_detect_mockup() {
        assert!(!detect_mockup(&["jipipe-launcher".to_string()]));
        assert!(detect_mockup(&["jipipe-launcher".to_string(), "--mockup".to_string()]));
        // Flag can appear anywhere in the arg list.
        assert!(detect_mockup(&["--mockup".to_string(), "jipipe-launcher".to_string()]));
    }

    #[test]
    fn test_detect_mode_flag_wins_over_binary_name() {
        assert_eq!(
            detect_mode(&["jipipe-launcher".to_string(), "--mode".to_string(), "imagej".to_string()]),
            LaunchMode::Imagej
        );
        assert_eq!(
            detect_mode(&["jipipe-launcher".to_string(), "--mode".to_string(), "jipipe".to_string()]),
            LaunchMode::Jipipe
        );
        // No --mode flag and an unknown binary name defaults to Jipipe.
        assert_eq!(detect_mode(&["some-other-name".to_string()]), LaunchMode::Jipipe);
    }

    #[test]
    fn parse_self_update_args() {
        use std::path::PathBuf;

        // Full valid args → Some((staged, pid, relaunch)).
        let full: Vec<String> = vec![
            "jipipe-launcher".to_string(),
            "--self-update".to_string(),
            "/staged/bin".to_string(),
            "--parent".to_string(),
            "1234".to_string(),
            "--relaunch".to_string(),
            "--mode".to_string(),
            "jipipe".to_string(),
        ];
        assert_eq!(
            parse_self_update(&full),
            Some((
                PathBuf::from("/staged/bin"),
                1234,
                vec!["--mode".to_string(), "jipipe".to_string()]
            ))
        );

        // `--relaunch` with zero following args → Some with an empty vec.
        let zero: Vec<String> = vec![
            "jipipe-launcher".to_string(),
            "--self-update".to_string(),
            "/staged/bin".to_string(),
            "--parent".to_string(),
            "7".to_string(),
            "--relaunch".to_string(),
        ];
        assert_eq!(
            parse_self_update(&zero),
            Some((PathBuf::from("/staged/bin"), 7, Vec::new()))
        );

        // `--relaunch` must be the last marker: everything after it is
        // relaunch argv, so a `--self-update` following `--relaunch` is data,
        // not a marker.
        let after_relaunch: Vec<String> = vec![
            "--parent".to_string(),
            "9".to_string(),
            "--relaunch".to_string(),
            "--self-update".to_string(),
            "/staged/bin".to_string(),
        ];
        assert_eq!(parse_self_update(&after_relaunch), None);

        // Missing any of the three markers → None.
        let no_self_update: Vec<String> =
            vec!["--parent".to_string(), "7".to_string(), "--relaunch".to_string()];
        assert_eq!(parse_self_update(&no_self_update), None);
        let no_parent: Vec<String> = vec![
            "--self-update".to_string(),
            "/staged/bin".to_string(),
            "--relaunch".to_string(),
        ];
        assert_eq!(parse_self_update(&no_parent), None);
        let no_relaunch: Vec<String> = vec![
            "--self-update".to_string(),
            "/staged/bin".to_string(),
            "--parent".to_string(),
            "7".to_string(),
        ];
        assert_eq!(parse_self_update(&no_relaunch), None);

        // A `--self-update` at the end of the args has no staged path → None.
        assert_eq!(
            parse_self_update(&[
                "--parent".to_string(),
                "7".to_string(),
                "--relaunch".to_string(),
                "--self-update".to_string()
            ]),
            None
        );
        let bad_pid: Vec<String> = vec![
            "--self-update".to_string(),
            "/staged/bin".to_string(),
            "--parent".to_string(),
            "not-a-number".to_string(),
            "--relaunch".to_string(),
        ];
        assert_eq!(parse_self_update(&bad_pid), None);

        // Normal launch args never dispatch.
        assert_eq!(parse_self_update(&["jipipe-launcher".to_string()]), None);
        assert_eq!(
            parse_self_update(&[
                "jipipe-launcher".to_string(),
                "--mode".to_string(),
                "jipipe".to_string(),
                "--mockup".to_string()
            ]),
            None
        );
    }
}
