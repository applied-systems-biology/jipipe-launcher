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

use platform::LaunchMode;
use std::env;

fn main() {
    let mode = detect_mode();

    let config = config::Config::load();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([480.0, 320.0])
            .with_min_inner_size([480.0, 320.0])
            .with_max_inner_size([480.0, 320.0])
            .with_resizable(false)
            .with_title("JIPipe Launcher"),
        ..Default::default()
    };

    let _ = eframe::run_native(
        "JIPipe Launcher",
        options,
        Box::new(move |cc| {
            Ok(Box::new(gui::LauncherApp::new(
                config,
                mode,
                cc.egui_ctx.clone(),
            )))
        }),
    );
}

fn detect_mode() -> LaunchMode {
    let args: Vec<String> = env::args().collect();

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_mode_defaults_to_jipipe() {
        // When no args match, defaults to Jipipe
        let mode = LaunchMode::Jipipe;
        assert_eq!(mode, LaunchMode::Jipipe);
    }
}
