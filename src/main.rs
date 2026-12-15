// Build the Windows binary as a GUI application so no console window
// is spawned when the launcher starts.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod api;
mod archive;
mod channel;
mod config;
mod download;
mod gui;
mod instance;
mod launcher;
mod platform;
mod running;
mod self_update;
mod theme;
mod widgets;

use platform::LaunchMode;
use std::env;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = env::args().collect();

    // Child mode: run the self-update and exit. This must happen before any
    // config or GUI work — a `--self-update` child never opens a window.
    // The child IS the staged (new) binary; it receives the original target,
    // the staging root, the parent pid and the relaunch argv (final review
    // C2).
    if let Some(args) = parse_self_update(&args) {
        self_update::run_child(&args.target, &args.staging, args.parent, &args.relaunch); // -> !
    }

    let mode = detect_mode(&args);
    let mockup = detect_mockup(&args);

    let mut config = config::Config::load();

    // Work item #14: the volvox product renamed its managed JIPipe directory
    // from the legacy "snapshot" to "volvox". Migrate an existing install
    // once at startup, before anything reads the instance dir. A failure is
    // logged but does not abort: the launcher then takes the normal "no
    // instance installed" path, and the next install lands in the new dir.
    #[cfg(feature = "volvox")]
    if let Err(error) = instance::migrate_legacy_instance_dir(&instance::get_instance_dir()) {
        eprintln!("Failed to migrate legacy JIPipe instance directory: {}", error);
    }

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
    let size = if mockup { gui::MOCKUP_WINDOW_SIZE } else { gui::WINDOW_SIZE };
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(size)
        .with_min_inner_size(size)
        .with_max_inner_size(size)
        .with_resizable(false)
        .with_title(channel::WINDOW_TITLE);
    if let Some(icon) = theme::window_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    if let Err(error) = eframe::run_native(
        channel::WINDOW_TITLE,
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
    ) {
        report_startup_failure(&error);
    }
}

/// True when the eframe startup error is an OpenGL/graphics-context failure:
/// a missing OpenGL driver (VirtualBox without 3D acceleration, a VM/RDP
/// session, a headless X server, ...). eframe initializes a glow (OpenGL)
/// context before the first frame, and without a working OpenGL 2.0+ driver
/// `run_native` returns immediately.
fn is_gl_failure(error: &eframe::Error) -> bool {
    match error {
        eframe::Error::Glutin(_) | eframe::Error::NoGlutinConfigs(..) => true,
        eframe::Error::OpenGL(_) => true,
        _ => false,
    }
}

/// Builds the user-visible message for a startup failure. OpenGL failures
/// include the two fixes that resolve them on a VM/remote session; other
/// failures report the raw error only.
fn startup_failure_message(raw_error: &str, is_gl: bool) -> String {
    if is_gl {
        format!(
            "JIPipe Launcher could not initialize OpenGL, so the window cannot be shown.\n\n\
             This is usually caused by a missing or outdated graphics driver.\n\
             \u{2022} In a virtual machine (e.g. VirtualBox), enable 3D acceleration in the VM settings.\n\
             \u{2022} On a remote/headless session, start the launcher locally or install a software OpenGL driver.\n\
             \u{2022} Otherwise, update your graphics driver.\n\n\
             Technical details: {raw_error}"
        )
    } else {
        format!("JIPipe Launcher failed to start.\n\nTechnical details: {raw_error}")
    }
}

/// Reports a startup failure so the user actually sees it: prints to stderr
/// (visible on Linux/macOS and Windows consoles) and, on Windows — where the
/// binary is a GUI-subsystem app with no console — shows a native message box.
/// Then exits with a non-zero status instead of silently returning 0.
fn report_startup_failure(error: &eframe::Error) -> ! {
    let message = startup_failure_message(&error.to_string(), is_gl_failure(error));
    eprintln!("{}", message);
    show_error_dialog(channel::WINDOW_TITLE, &message);
    std::process::exit(1);
}

#[cfg(target_os = "windows")]
fn show_error_dialog(title: &str, message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let to_wide = |s: &str| -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    };
    let text = to_wide(message);
    let caption = to_wide(title);
    // SAFETY: both buffers are NUL-terminated UTF-16 strings that outlive the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn show_error_dialog(_title: &str, _message: &str) {}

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

/// The parsed `--self-update` child-mode invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SelfUpdateArgs {
    /// The original launcher path the child replaces (`--target`).
    target: PathBuf,
    /// The staging root the parent created (`--staging`); the child's own
    /// image and its replace source live under it.
    staging: PathBuf,
    /// The parent launcher's pid; the child waits for it to die before
    /// replacing (`--parent`).
    parent: u32,
    /// The original launcher argv (after the program name) to relaunch with.
    relaunch: Vec<String>,
}

/// Parses the `--self-update` child-mode invocation:
///
/// `<staged binary> --self-update --target <original path> --staging <staging root> --parent <pid> --relaunch <original args…>`
///
/// Returns `Some(SelfUpdateArgs)` only when all markers are present and
/// well-formed: `--target` and `--staging` each must be followed by a value,
/// `--parent` by a numeric pid, and `--relaunch` consumes **all** remaining
/// args as the relaunch argv (possibly zero — a marker after `--relaunch` is
/// data, not a flag). Any missing marker, dangling value or non-numeric pid →
/// `None`, in which case the process proceeds with normal startup. The
/// relaunch argv is never filtered — it is passed to the new launcher
/// verbatim, which is why `--relaunch` is always the last marker on the
/// child's command line.
fn parse_self_update(args: &[String]) -> Option<SelfUpdateArgs> {
    let mut has_self_update = false;
    let mut target: Option<PathBuf> = None;
    let mut staging: Option<PathBuf> = None;
    let mut parent: Option<u32> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--self-update" => has_self_update = true,
            "--target" => target = args.get(i + 1).map(PathBuf::from),
            "--staging" => staging = args.get(i + 1).map(PathBuf::from),
            "--parent" => parent = args.get(i + 1)?.parse::<u32>().ok(),
            "--relaunch" => {
                if !has_self_update {
                    return None;
                }
                let target = target?;
                let staging = staging?;
                let parent = parent?;
                let relaunch = args[i + 1..].to_vec();
                return Some(SelfUpdateArgs {
                    target,
                    staging,
                    parent,
                    relaunch,
                });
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
    fn startup_failure_message_for_gl_failure_is_actionable() {
        // OpenGL context creation failed (e.g. VirtualBox without 3D
        // acceleration): the message must name OpenGL and give the two
        // fixes the VM user needs (enable 3D acceleration / install a
        // graphics driver that provides OpenGL).
        let msg = startup_failure_message("failed to create an OpenGL context: boom", true);
        assert!(msg.contains("OpenGL"), "message: {msg}");
        assert!(msg.contains("3D acceleration"), "message: {msg}");
        assert!(msg.contains("graphics driver"), "message: {msg}");
        assert!(msg.contains("boom"), "raw error should be included: {msg}");
    }

    #[test]
    fn is_gl_failure_classifies_opengl_error_as_gl() {
        // The OpenGL painter error (egui_glow requires OpenGL 2.0+) is a GL
        // failure — it happens when the driver has no usable GL context.
        let error = eframe::Error::OpenGL("egui_glow requires opengl 2.0+".to_owned().into());
        assert!(is_gl_failure(&error));
    }

    #[test]
    fn is_gl_failure_classifies_app_creation_as_non_gl() {
        let error = eframe::Error::AppCreation("user code failed".into());
        assert!(!is_gl_failure(&error));
    }

    #[test]
    fn startup_failure_message_for_other_failure_has_no_gl_hint() {
        // Non-GL startup failures (e.g. winit/event loop) must still be
        // reported with the raw error but without irrelevant OpenGL advice.
        let msg = startup_failure_message("some other error", false);
        assert!(msg.contains("some other error"), "message: {msg}");
        assert!(!msg.contains("3D acceleration"), "message: {msg}");
        assert!(!msg.contains("graphics driver"), "message: {msg}");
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

        // Full valid args → Some with all fields (final review C2 shape:
        // the child IS the staged binary, so there is no positional staged
        // path — `--target` is the ORIGINAL launcher path).
        let full: Vec<String> = vec![
            "jipipe-launcher".to_string(),
            "--self-update".to_string(),
            "--target".to_string(),
            "/opt/launcher/jipipe-launcher".to_string(),
            "--staging".to_string(),
            "/tmp/jipipe-launcher-update-2.1.0-1".to_string(),
            "--parent".to_string(),
            "1234".to_string(),
            "--relaunch".to_string(),
            "--mode".to_string(),
            "jipipe".to_string(),
        ];
        assert_eq!(
            parse_self_update(&full),
            Some(SelfUpdateArgs {
                target: PathBuf::from("/opt/launcher/jipipe-launcher"),
                staging: PathBuf::from("/tmp/jipipe-launcher-update-2.1.0-1"),
                parent: 1234,
                relaunch: vec!["--mode".to_string(), "jipipe".to_string()],
            })
        );

        // `--relaunch` with zero following args → Some with an empty vec.
        let zero: Vec<String> = vec![
            "--self-update".to_string(),
            "--target".to_string(),
            "/t".to_string(),
            "--staging".to_string(),
            "/s".to_string(),
            "--parent".to_string(),
            "7".to_string(),
            "--relaunch".to_string(),
        ];
        assert_eq!(
            parse_self_update(&zero),
            Some(SelfUpdateArgs {
                target: PathBuf::from("/t"),
                staging: PathBuf::from("/s"),
                parent: 7,
                relaunch: Vec::new(),
            })
        );

        // A marker after `--relaunch` is data, not a flag: everything after
        // `--relaunch` (including another `--self-update`) is relaunch argv.
        let after_relaunch: Vec<String> = vec![
            "--self-update".to_string(),
            "--target".to_string(),
            "/t".to_string(),
            "--staging".to_string(),
            "/s".to_string(),
            "--parent".to_string(),
            "9".to_string(),
            "--relaunch".to_string(),
            "--self-update".to_string(),
            "--mode".to_string(),
            "imagej".to_string(),
        ];
        assert_eq!(
            parse_self_update(&after_relaunch),
            Some(SelfUpdateArgs {
                target: PathBuf::from("/t"),
                staging: PathBuf::from("/s"),
                parent: 9,
                relaunch: vec![
                    "--self-update".to_string(),
                    "--mode".to_string(),
                    "imagej".to_string(),
                ],
            })
        );

        // Missing any of the markers → None.
        let no_self_update: Vec<String> = vec![
            "--target".to_string(),
            "/t".to_string(),
            "--staging".to_string(),
            "/s".to_string(),
            "--parent".to_string(),
            "7".to_string(),
            "--relaunch".to_string(),
        ];
        assert_eq!(parse_self_update(&no_self_update), None);
        let no_target: Vec<String> = vec![
            "--self-update".to_string(),
            "--staging".to_string(),
            "/s".to_string(),
            "--parent".to_string(),
            "7".to_string(),
            "--relaunch".to_string(),
        ];
        assert_eq!(parse_self_update(&no_target), None);
        let no_staging: Vec<String> = vec![
            "--self-update".to_string(),
            "--target".to_string(),
            "/t".to_string(),
            "--parent".to_string(),
            "7".to_string(),
            "--relaunch".to_string(),
        ];
        assert_eq!(parse_self_update(&no_staging), None);
        let no_parent: Vec<String> = vec![
            "--self-update".to_string(),
            "--target".to_string(),
            "/t".to_string(),
            "--staging".to_string(),
            "/s".to_string(),
            "--relaunch".to_string(),
        ];
        assert_eq!(parse_self_update(&no_parent), None);
        let no_relaunch: Vec<String> = vec![
            "--self-update".to_string(),
            "--target".to_string(),
            "/t".to_string(),
            "--staging".to_string(),
            "/s".to_string(),
            "--parent".to_string(),
            "7".to_string(),
        ];
        assert_eq!(parse_self_update(&no_relaunch), None);

        // Dangling value: `--target` appears (after `--relaunch`, i.e. as
        // data) but no value ever follows the real markers → None.
        assert_eq!(
            parse_self_update(&[
                "--self-update".to_string(),
                "--staging".to_string(),
                "/s".to_string(),
                "--parent".to_string(),
                "7".to_string(),
                "--relaunch".to_string(),
                "--target".to_string()
            ]),
            None
        );
        let bad_pid: Vec<String> = vec![
            "--self-update".to_string(),
            "--target".to_string(),
            "/t".to_string(),
            "--staging".to_string(),
            "/s".to_string(),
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
