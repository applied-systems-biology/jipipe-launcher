use crate::api;
use crate::config::Config;
use crate::download::{self, DownloadProgress};
use crate::instance;
use crate::launcher;
use crate::platform::LaunchMode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

#[derive(Debug)]
pub enum ProgressMessage {
    CheckingForUpdates,
    UpToDate(String),
    Downloading(String),
    DownloadProgress(DownloadProgress),
    Extracting(String),
    Done(String),
    OfflineMode(String),
    Error(String),
    Cancelled,
}

#[derive(Debug)]
enum GuiState {
    Checking,
    Downloading {
        version: String,
        downloaded: u64,
        total: u64,
        speed_bps: f64,
    },
    Extracting(String),
    Launching(String),
    OfflineMode(String),
    Error(String),
    UpToDate(String),
}

pub struct LauncherApp {
    config: Config,
    mode: LaunchMode,
    state: GuiState,
    rx: Receiver<ProgressMessage>,
    cancel_flag: Arc<AtomicBool>,
    launch_after: Option<std::time::Instant>,
}

impl LauncherApp {
    pub fn new(config: Config, mode: LaunchMode, ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));

        spawn_worker(tx, ctx, config.clone(), cancel_flag.clone());

        Self {
            config,
            mode,
            state: GuiState::Checking,
            rx,
            cancel_flag,
            launch_after: None,
        }
    }

    fn poll_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match &msg {
                ProgressMessage::CheckingForUpdates => {
                    self.state = GuiState::Checking;
                }
                ProgressMessage::UpToDate(version) => {
                    self.state = GuiState::UpToDate(version.clone());
                    self.launch_after =
                        Some(std::time::Instant::now() + std::time::Duration::from_millis(1500));
                    ctx.request_repaint_after(std::time::Duration::from_millis(1500));
                }
                ProgressMessage::Downloading(version) => {
                    self.state = GuiState::Downloading {
                        version: version.clone(),
                        downloaded: 0,
                        total: 0,
                        speed_bps: 0.0,
                    };
                }
                ProgressMessage::DownloadProgress(p) => {
                    if let GuiState::Downloading { version, .. } = &self.state {
                        self.state = GuiState::Downloading {
                            version: version.clone(),
                            downloaded: p.downloaded,
                            total: p.total,
                            speed_bps: p.speed_bps,
                        };
                    } else {
                        self.state = GuiState::Downloading {
                            version: String::new(),
                            downloaded: p.downloaded,
                            total: p.total,
                            speed_bps: p.speed_bps,
                        };
                    }
                }
                ProgressMessage::Extracting(version) => {
                    self.state = GuiState::Extracting(version.clone());
                }
                ProgressMessage::Done(version) => {
                    self.state = GuiState::Launching(version.clone());
                    if let Err(e) = launcher::launch(self.mode) {
                        self.state = GuiState::Error(format!("Failed to launch: {}", e));
                    } else {
                        self.config.installed_version = Some(version.clone());
                        self.config.installed_path = Some(instance::get_instance_dir());
                        self.config.last_checked = Some(now_iso8601());
                        let _ = self.config.save();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                ProgressMessage::OfflineMode(version) => {
                    self.state = GuiState::OfflineMode(version.clone());
                    if let Err(e) = launcher::launch(self.mode) {
                        self.state = GuiState::Error(format!("Failed to launch: {}", e));
                    } else {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                ProgressMessage::Error(e) => {
                    self.state = GuiState::Error(e.clone());
                }
                ProgressMessage::Cancelled => {
                    self.state = GuiState::Error("Download cancelled".to_string());
                }
            }
            ctx.request_repaint();
        }
    }
}

impl eframe::App for LauncherApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_messages(ctx);

        if let Some(deadline) = self.launch_after {
            if std::time::Instant::now() >= deadline {
                self.launch_after = None;
                if let GuiState::UpToDate(version) = &self.state {
                    let version = version.clone();
                    self.state = GuiState::Launching(version.clone());
                    if let Err(e) = launcher::launch(self.mode) {
                        self.state = GuiState::Error(format!("Failed to launch: {}", e));
                    } else {
                        self.config.installed_version = Some(version);
                        self.config.installed_path = Some(instance::get_instance_dir());
                        self.config.last_checked = Some(now_iso8601());
                        let _ = self.config.save();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(40.0);

                ui.heading("JIPipe Launcher");
                ui.add_space(20.0);

                match &self.state {
                    GuiState::Checking => {
                        ui.label("Checking for latest snapshot...");
                        ui.add_space(10.0);
                        ui.spinner();
                    }
                    GuiState::Downloading {
                        version,
                        downloaded,
                        total,
                        speed_bps,
                    } => {
                        ui.label(format!("Downloading JIPipe {}", version));
                        ui.add_space(10.0);
                        if *total > 0 {
                            let frac = (*downloaded as f32 / *total as f32).clamp(0.0, 1.0);
                            ui.add(
                                egui::ProgressBar::new(frac).text(format!("{:.1}%", frac * 100.0)),
                            );
                            ui.label(format!(
                                "{} of {}",
                                format_bytes(*downloaded),
                                format_bytes(*total)
                            ));
                            if *speed_bps >= 1.0 {
                                let remaining = (*total as f64 - *downloaded as f64).max(0.0);
                                let eta_secs = remaining / *speed_bps;
                                ui.label(format!(
                                    "{}  ·  {} remaining",
                                    format_speed(*speed_bps),
                                    format_duration(eta_secs)
                                ));
                            }
                        } else {
                            // Unknown total: animate so the bar visibly moves.
                            ui.add(
                                egui::ProgressBar::new(0.5)
                                    .animate(true)
                                    .text(format_bytes(*downloaded)),
                            );
                            if *speed_bps >= 1.0 {
                                ui.label(format_speed(*speed_bps));
                            }
                        }
                        ui.add_space(10.0);
                        if ui.button("Cancel").clicked() {
                            self.cancel_flag.store(true, Ordering::Relaxed);
                        }
                    }
                    GuiState::Extracting(version) => {
                        ui.label(format!("Installing JIPipe {}...", version));
                        ui.add_space(10.0);
                        ui.add(egui::ProgressBar::new(0.5).animate(true));
                    }
                    GuiState::Launching(version) => {
                        ui.label(format!("Launching JIPipe {}...", version));
                    }
                    GuiState::OfflineMode(version) => {
                        ui.label("Offline mode");
                        ui.add_space(10.0);
                        ui.label(format!("Launching installed version {}", version));
                    }
                    GuiState::UpToDate(version) => {
                        ui.label(format!("JIPipe {} is up to date.", version));
                        ui.add_space(10.0);
                        ui.label("Launching...");
                    }
                    GuiState::Error(msg) => {
                        ui.label(
                            egui::RichText::new("Error")
                                .color(egui::Color32::RED)
                                .strong(),
                        );
                        ui.add_space(10.0);
                        ui.label(msg);
                        ui.add_space(20.0);
                        if ui.button("Retry").clicked() {
                            self.cancel_flag.store(true, Ordering::Relaxed);
                            let (tx, rx) = mpsc::channel();
                            self.rx = rx;
                            self.cancel_flag = Arc::new(AtomicBool::new(false));
                            spawn_worker(
                                tx,
                                ctx.clone(),
                                self.config.clone(),
                                self.cancel_flag.clone(),
                            );
                            self.state = GuiState::Checking;
                        }
                        if ui.button("Close").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                }

                ui.add_space(20.0);

                let mode_text = match self.mode {
                    LaunchMode::Jipipe => "Mode: JIPipe",
                    LaunchMode::Imagej => "Mode: ImageJ/Fiji",
                };
                ui.label(
                    egui::RichText::new(mode_text)
                        .color(egui::Color32::GRAY)
                        .small(),
                );
            });
        });
    }
}

/// Send a progress message to the UI thread and wake it up.
///
/// egui's event loop sleeps when there is no user input; messages sent
/// from this worker thread are only processed on the next repaint, so
/// every send must be accompanied by [`egui::Context::request_repaint`].
fn send_progress(tx: &Sender<ProgressMessage>, ctx: &egui::Context, msg: ProgressMessage) {
    let _ = tx.send(msg);
    ctx.request_repaint();
}

fn spawn_worker(
    tx: Sender<ProgressMessage>,
    ctx: egui::Context,
    config: Config,
    cancel_flag: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        send_progress(&tx, &ctx, ProgressMessage::CheckingForUpdates);

        match api::fetch_latest_snapshot(&config.api_base_url) {
            Ok(snapshot) => {
                let needs_update = config
                    .installed_version
                    .as_ref()
                    .map(|v| v != &snapshot.version)
                    .unwrap_or(true);

                if !needs_update && instance::is_instance_installed() {
                    send_progress(&tx, &ctx, ProgressMessage::UpToDate(snapshot.version));
                    return;
                }

                let download_info = match api::select_platform_download(&snapshot.downloads) {
                    Some(d) => d.clone(),
                    None => {
                        send_progress(
                            &tx,
                            &ctx,
                            ProgressMessage::Error(
                                "No compatible download found for your platform".to_string(),
                            ),
                        );
                        return;
                    }
                };

                send_progress(
                    &tx,
                    &ctx,
                    ProgressMessage::Downloading(snapshot.version.clone()),
                );
                let archive_path = std::env::temp_dir().join(format!(
                    "jipipe-snapshot-{}.{}",
                    snapshot.version.replace(' ', "-"),
                    if cfg!(target_os = "linux") {
                        "tar.gz"
                    } else {
                        "zip"
                    }
                ));

                match download::download_with_mirror(
                    &download_info,
                    &archive_path,
                    |downloaded, total, speed_bps| {
                        send_progress(
                            &tx,
                            &ctx,
                            ProgressMessage::DownloadProgress(DownloadProgress {
                                downloaded,
                                total,
                                speed_bps,
                            }),
                        );
                    },
                    &cancel_flag,
                ) {
                    Ok(_result) => {
                        send_progress(
                            &tx,
                            &ctx,
                            ProgressMessage::Extracting(snapshot.version.clone()),
                        );
                        match instance::install_instance(&archive_path) {
                            Ok(_path) => {
                                let _ = std::fs::remove_file(&archive_path);
                                send_progress(&tx, &ctx, ProgressMessage::Done(snapshot.version));
                            }
                            Err(e) => {
                                let _ = std::fs::remove_file(&archive_path);
                                send_progress(
                                    &tx,
                                    &ctx,
                                    ProgressMessage::Error(format!("Installation failed: {}", e)),
                                );
                            }
                        }
                    }
                    Err(e) => {
                        if cancel_flag.load(Ordering::Relaxed) {
                            send_progress(&tx, &ctx, ProgressMessage::Cancelled);
                        } else {
                            send_progress(
                                &tx,
                                &ctx,
                                ProgressMessage::Error(format!("Download failed: {}", e)),
                            );
                        }
                    }
                }
            }
            Err(api_err) => {
                if instance::is_instance_installed() {
                    let version = config
                        .installed_version
                        .unwrap_or_else(|| "unknown".to_string());
                    send_progress(&tx, &ctx, ProgressMessage::OfflineMode(version));
                } else {
                    send_progress(
                        &tx,
                        &ctx,
                        ProgressMessage::Error(format!(
                            "Cannot connect to server ({}). No JIPipe snapshot is installed.\n\nPlease check your internet connection and try again.",
                            api_err
                        )),
                    );
                }
            }
        }
    });
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

/// Format a byte rate, e.g. `12 MB/s` or `850 KB/s`.
fn format_speed(bytes_per_sec: f64) -> String {
    if bytes_per_sec < 1024.0 {
        format!("{:.0} B/s", bytes_per_sec)
    } else if bytes_per_sec < 1024.0 * 1024.0 {
        format!("{:.0} KB/s", bytes_per_sec / 1024.0)
    } else if bytes_per_sec < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB/s", bytes_per_sec / (1024.0 * 1024.0))
    } else {
        format!("{:.1} GB/s", bytes_per_sec / (1024.0 * 1024.0 * 1024.0))
    }
}

/// Format a duration in seconds, e.g. `25s`, `2m 05s`, or `1h 30m`.
fn format_duration(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "--".to_string();
    }
    let secs = secs as u64;
    if secs < 60 {
        format!("{}s", secs)
    } else if secs < 3600 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60)
    }
}

fn now_iso8601() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (year, month, day, hour, min, sec) = unix_to_datetime(secs);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year, month, day, hour, min, sec
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_duration_seconds() {
        assert_eq!(format_duration(0.4), "0s");
        assert_eq!(format_duration(45.9), "45s");
        assert_eq!(format_duration(59.9), "59s");
    }

    #[test]
    fn test_format_duration_minutes() {
        assert_eq!(format_duration(60.0), "1m 00s");
        assert_eq!(format_duration(95.6), "1m 35s");
        assert_eq!(format_duration(3599.0), "59m 59s");
    }

    #[test]
    fn test_format_duration_hours() {
        assert_eq!(format_duration(3600.0), "1h 00m");
        assert_eq!(format_duration(7325.0), "2h 02m");
    }

    #[test]
    fn test_format_duration_invalid() {
        assert_eq!(format_duration(f64::NAN), "--");
        assert_eq!(format_duration(f64::INFINITY), "--");
        assert_eq!(format_duration(-5.0), "--");
    }

    #[test]
    fn test_format_speed() {
        assert_eq!(format_speed(900.0), "900 B/s");
        assert_eq!(format_speed(50_000.0), "49 KB/s");
        assert_eq!(format_speed(12.0 * 1024.0 * 1024.0), "12.0 MB/s");
        assert_eq!(format_speed(2.5 * 1024.0 * 1024.0 * 1024.0), "2.5 GB/s");
    }

    /// Count how often a context would wake a sleeping event loop.
    ///
    /// `egui::Context::request_repaint` is the documented way to wake the
    /// UI thread from a worker thread; without it, messages sent on a
    /// channel are only picked up on the next input event.
    fn repaint_wakeups(ctx: &egui::Context) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
        use std::sync::atomic::AtomicUsize;
        let counter = std::sync::Arc::new(AtomicUsize::new(0));
        let c = counter.clone();
        ctx.set_request_repaint_callback(move |_info| {
            c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        counter
    }

    #[test]
    fn test_send_progress_wakes_up_event_loop() {
        // Regression test for the frozen-download UI: the worker thread
        // must wake the UI thread for every message it sends, otherwise
        // the progress bar only updates when the user moves the mouse.
        let ctx = egui::Context::default();
        let wakeups = repaint_wakeups(&ctx);

        let (tx, rx) = mpsc::channel();
        send_progress(&tx, &ctx, ProgressMessage::CheckingForUpdates);
        assert!(rx.try_recv().is_ok(), "message must still be delivered");

        // The wake callback must have fired at least once: without the
        // request_repaint call the event loop stays asleep and the UI is
        // frozen until the next input event.
        let n = wakeups.load(std::sync::atomic::Ordering::SeqCst);
        assert!(
            n >= 1,
            "sending a message must wake the event loop (wakeups: {})",
            n
        );
    }

    #[test]
    fn test_send_progress_wakes_up_once_per_message() {
        // Multiple messages (e.g. the ~10 Hz download progress reports)
        // must each re-wake the loop. egui latches pending repaint
        // requests, so the guarantee only holds across passes: model the
        // event loop by running one egui pass per message, like eframe
        // does for every wake-up.
        let ctx = egui::Context::default();
        let wakeups = repaint_wakeups(&ctx);

        let (tx, _rx) = mpsc::channel();
        for i in 0..5 {
            send_progress(
                &tx.clone(),
                &ctx,
                ProgressMessage::DownloadProgress(DownloadProgress {
                    downloaded: i,
                    total: 10,
                    speed_bps: 1.0,
                }),
            );
            // The pass the wake-up caused; resets the repaint latch.
            ctx.run(egui::RawInput::default(), |_ctx| {});
        }

        let n = wakeups.load(std::sync::atomic::Ordering::SeqCst);
        assert!(
            n >= 5,
            "each message must wake the event loop again after a pass (wakeups: {} of 5)",
            n
        );
    }

    #[test]
    fn test_send_progress_delivers_message_first_then_wakes() {
        // Order check: the message is on the channel before the repaint
        // is requested, so the woken-up pass is guaranteed to observe it.
        let ctx = egui::Context::default();
        let (tx, rx) = mpsc::channel();
        let observed: std::sync::Arc<std::sync::Mutex<Vec<u64>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let obs = observed.clone();
        let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
        ctx.set_request_repaint_callback(move |_info| {
            // When the wake callback fires, the message must already be
            // receivable (it was sent before request_repaint).
            if let Ok(msg) = rx.lock().unwrap().try_recv() {
                if let ProgressMessage::DownloadProgress(p) = msg {
                    obs.lock().unwrap().push(p.downloaded);
                }
            }
        });
        send_progress(
            &tx,
            &ctx,
            ProgressMessage::DownloadProgress(DownloadProgress {
                downloaded: 42,
                total: 100,
                speed_bps: 1.0,
            }),
        );
        let seen = observed.lock().unwrap().clone();
        assert_eq!(
            seen,
            vec![42],
            "message must be on the channel before the repaint request"
        );
    }
}

fn unix_to_datetime(secs: u64) -> (u32, u32, u32, u32, u32, u32) {
    let days = (secs / 86400) as u32;
    let remainder = (secs % 86400) as u32;
    let hour = remainder / 3600;
    let min = (remainder % 3600) / 60;
    let sec = remainder % 60;

    let mut year = 1970u32;
    let mut remaining_days = days;
    loop {
        let is_leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
        let days_in_year = if is_leap { 366 } else { 365 };
        if remaining_days < days_in_year {
            break;
        }
        remaining_days -= days_in_year;
        year += 1;
    }

    let is_leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    let days_in_month = [
        31,
        if is_leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 1u32;
    for &dim in &days_in_month {
        if remaining_days < dim {
            break;
        }
        remaining_days -= dim;
        month += 1;
    }
    let day = remaining_days + 1;

    (year, month, day, hour, min, sec)
}
