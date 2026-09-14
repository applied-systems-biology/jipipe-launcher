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
    Downloading,
    DownloadProgress(DownloadProgress),
    Extracting,
    Done(String),
    OfflineMode(String),
    Error(String),
    Cancelled,
}

#[derive(Debug)]
enum GuiState {
    Checking,
    Downloading {
        downloaded: u64,
        total: u64,
    },
    Extracting,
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
    pub fn new(config: Config, mode: LaunchMode) -> Self {
        let (tx, rx) = mpsc::channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));

        spawn_worker(tx, config.clone(), cancel_flag.clone());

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
                    self.launch_after = Some(
                        std::time::Instant::now()
                            + std::time::Duration::from_millis(1500),
                    );
                    ctx.request_repaint_after(std::time::Duration::from_millis(1500));
                }
                ProgressMessage::Downloading => {
                    self.state = GuiState::Downloading {
                        downloaded: 0,
                        total: 0,
                    };
                }
                ProgressMessage::DownloadProgress(p) => {
                    self.state = GuiState::Downloading {
                        downloaded: p.downloaded,
                        total: p.total,
                    };
                }
                ProgressMessage::Extracting => {
                    self.state = GuiState::Extracting;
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
                    GuiState::Downloading { downloaded, total } => {
                        ui.label("Downloading JIPipe snapshot");
                        ui.add_space(10.0);
                        if *total > 0 {
                            let frac = *downloaded as f32 / *total as f32;
                            ui.add(egui::ProgressBar::new(frac));
                            ui.label(format!(
                                "{} / {}",
                                format_bytes(*downloaded),
                                format_bytes(*total)
                            ));
                        } else {
                            ui.add(egui::ProgressBar::new(0.0));
                            ui.label(format_bytes(*downloaded));
                        }
                        ui.add_space(10.0);
                        if ui.button("Cancel").clicked() {
                            self.cancel_flag.store(true, Ordering::Relaxed);
                        }
                    }
                    GuiState::Extracting => {
                        ui.label("Installing...");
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

fn spawn_worker(
    tx: Sender<ProgressMessage>,
    config: Config,
    cancel_flag: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let _ = tx.send(ProgressMessage::CheckingForUpdates);

        match api::fetch_latest_snapshot(&config.api_base_url) {
            Ok(snapshot) => {
                let needs_update = config
                    .installed_version
                    .as_ref()
                    .map(|v| v != &snapshot.version)
                    .unwrap_or(true);

                if !needs_update && instance::is_instance_installed() {
                    let _ = tx.send(ProgressMessage::UpToDate(snapshot.version));
                    return;
                }

                let download_info = match api::select_platform_download(&snapshot.downloads) {
                    Some(d) => d.clone(),
                    None => {
                        let _ = tx.send(ProgressMessage::Error(
                            "No compatible download found for your platform".to_string(),
                        ));
                        return;
                    }
                };

                let _ = tx.send(ProgressMessage::Downloading);
                let archive_path = std::env::temp_dir().join(format!(
                    "jipipe-snapshot-{}.{}",
                    snapshot.version.replace(' ', "-"),
                    if cfg!(target_os = "linux") { "tar.gz" } else { "zip" }
                ));

                match download::download_with_mirror(
                    &download_info,
                    &archive_path,
                    |downloaded, total| {
                        let _ = tx.send(ProgressMessage::DownloadProgress(
                            DownloadProgress { downloaded, total },
                        ));
                    },
                    &cancel_flag,
                ) {
                    Ok(_result) => {
                        let _ = tx.send(ProgressMessage::Extracting);
                        match instance::install_instance(&archive_path) {
                            Ok(_path) => {
                                let _ = std::fs::remove_file(&archive_path);
                                let _ = tx.send(ProgressMessage::Done(snapshot.version));
                            }
                            Err(e) => {
                                let _ = std::fs::remove_file(&archive_path);
                                let _ = tx.send(ProgressMessage::Error(format!(
                                    "Installation failed: {}",
                                    e
                                )));
                            }
                        }
                    }
                    Err(e) => {
                        if cancel_flag.load(Ordering::Relaxed) {
                            let _ = tx.send(ProgressMessage::Cancelled);
                        } else {
                            let _ = tx.send(ProgressMessage::Error(format!(
                                "Download failed: {}",
                                e
                            )));
                        }
                    }
                }
            }
            Err(api_err) => {
                if instance::is_instance_installed() {
                    let version = config
                        .installed_version
                        .unwrap_or_else(|| "unknown".to_string());
                    let _ = tx.send(ProgressMessage::OfflineMode(version));
                } else {
                    let _ = tx.send(ProgressMessage::Error(format!(
                        "Cannot connect to server ({}). No JIPipe snapshot is installed.\n\nPlease check your internet connection and try again.",
                        api_err
                    )));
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
