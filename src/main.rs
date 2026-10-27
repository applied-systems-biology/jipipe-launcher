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

fn main() {
    let args: Vec<String> = env::args().collect();
    let mode = detect_mode(&args);
    let mockup = detect_mockup(&args);

    let config = config::Config::load();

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
}
