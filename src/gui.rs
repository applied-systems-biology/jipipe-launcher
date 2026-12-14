use crate::api;
use crate::channel;
use crate::config::{self, Config};
use crate::download::{self, DownloadProgress};
use crate::instance;
use crate::launcher;
use crate::platform::LaunchMode;
use crate::running;
use crate::self_update;
use crate::theme;
use crate::widgets;
use egui::{pos2, Color32, Rect, TextureHandle};
use std::path::{Path, PathBuf};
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
    /// The launcher is updating itself (auto-update). Carries the target
    /// launcher version.
    UpdatingLauncher(String),
    /// A launcher self-update failed; the JIPipe flow continues regardless.
    UpdateFailed(String),
    /// A JIPipe update is available: the worker stopped and waits for the
    /// user's choice on the update prompt. Carries the fetched snapshot
    /// (for the download phase) and the currently installed version.
    UpdateAvailable {
        snapshot: api::SnapshotInfo,
        current: String,
    },
    /// Issue #19: an update is available, but a JIPipe process currently
    /// runs from the instance dir, so nothing may be downloaded. The
    /// worker hands over the snapshot and leaves the prompt BLOCKED; the
    /// GUI re-checks "still running?" live and unblocks on exit.
    InstanceRunning {
        snapshot: api::SnapshotInfo,
        current: String,
    },
}

#[derive(Debug, Clone)]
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
    UpdatingLauncher {
        version: String,
        downloaded: u64,
        total: u64,
        speed_bps: f64,
    },
    UpdateFailed(String),
    /// The update prompt: an update is available and the launcher waits for
    /// the user's choice (update now / skip / cancel, with the countdown
    /// running while auto-update is on).
    UpdateAvailable {
        snapshot: api::SnapshotInfo,
        current: String,
    },
}

/// Theme selection in mockup mode. `FollowSystem` mirrors what the app does
/// in normal mode; the other two let you preview a specific JIPipe style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MockupTheme {
    FollowSystem,
    Light,
    Dark,
}

/// Which launcher screen to show in mockup mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MockupState {
    Checking,
    Downloading,
    Extracting,
    Launching,
    Offline,
    UpToDate,
    Error,
    UpdatingLauncher,
    UpdateFailed,
    UpdateAvailable,
}

impl MockupState {
    const ALL: [Self; 10] = [
        Self::Checking,
        Self::Downloading,
        Self::Extracting,
        Self::Launching,
        Self::Offline,
        Self::UpToDate,
        Self::Error,
        Self::UpdatingLauncher,
        Self::UpdateFailed,
        Self::UpdateAvailable,
    ];

    /// The control-strip label. `&'static str` cannot interpolate the
    /// channel product name, so it is carried as an owned `String`.
    fn label(self) -> String {
        match self {
            Self::Checking => "Checking".to_string(),
            Self::Downloading => "Downloading".to_string(),
            Self::Extracting => "Extracting".to_string(),
            Self::Launching => "Launching".to_string(),
            Self::Offline => "Offline".to_string(),
            Self::UpToDate => "Up-to-date".to_string(),
            Self::Error => "Error".to_string(),
            Self::UpdatingLauncher => format!("Updating {}", channel::PRODUCT_NAME),
            Self::UpdateFailed => "Update failed".to_string(),
            Self::UpdateAvailable => "Update available".to_string(),
        }
    }

    /// Test-only: map a rendered [`GuiState`] back to its mockup selection
    /// (used by the round-trip test and the test constructor).
    #[cfg(test)]
    fn from_state(state: &GuiState) -> Self {
        match state {
            GuiState::Checking => Self::Checking,
            GuiState::Downloading { .. } => Self::Downloading,
            GuiState::Extracting(_) => Self::Extracting,
            GuiState::Launching(_) => Self::Launching,
            GuiState::OfflineMode(_) => Self::Offline,
            GuiState::Error(_) => Self::Error,
            GuiState::UpToDate(_) => Self::UpToDate,
            GuiState::UpdatingLauncher { .. } => Self::UpdatingLauncher,
            GuiState::UpdateFailed(_) => Self::UpdateFailed,
            GuiState::UpdateAvailable { .. } => Self::UpdateAvailable,
        }
    }

    /// Build a representative [`GuiState`] for this screen, using a fixed,
    /// realistic version/progress so the preview is deterministic.
    fn to_state(self, version: &str) -> GuiState {
        match self {
            Self::Checking => GuiState::Checking,
            Self::Downloading => GuiState::Downloading {
                version: version.to_string(),
                downloaded: 512 * 1024 * 1024,
                total: 1024 * 1024 * 1024,
                speed_bps: 15.0 * 1024.0 * 1024.0,
            },
            Self::Extracting => GuiState::Extracting(version.to_string()),
            Self::Launching => GuiState::Launching(version.to_string()),
            Self::Offline => GuiState::OfflineMode(version.to_string()),
            Self::UpToDate => GuiState::UpToDate(version.to_string()),
            Self::Error => GuiState::Error(
                format!(
                    "Cannot connect to server (connection refused). No {} installation found.\n\nPlease check your internet connection and try again.",
                    channel::PRODUCT_NAME
                )
                .to_string(),
            ),
            Self::UpdatingLauncher => GuiState::UpdatingLauncher {
                version: version.to_string(),
                downloaded: 512 * 1024 * 1024,
                total: 1024 * 1024 * 1024,
                speed_bps: 15.0 * 1024.0 * 1024.0,
            },
            Self::UpdateFailed => GuiState::UpdateFailed("checksum mismatch".to_string()),
            Self::UpdateAvailable => {
                let snapshot = api::SnapshotInfo {
                    version: version.to_string(),
                    downloads: Vec::new(),
                    release_date: None,
                    launcher_version: None,
                    changelog_url: Some("https://jipipe.hki-jena.de/changes".to_string()),
                };
                GuiState::UpdateAvailable {
                    snapshot,
                    current: "6.0.0 (snapshot 41)".to_string(),
                }
            }
        }
    }
}

/// User intent reported by [`LauncherApp::draw_body`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UserIntent {
    /// Nothing was clicked.
    None,
    /// "Retry" was clicked: restart the update-check worker.
    Retry,
    /// "Close" was clicked: close the window.
    Close,
    /// "Update" was clicked (or the countdown expired): start the update.
    StartUpdate,
    /// "Skip" was clicked: launch the installed version without updating.
    SkipUpdate,
    /// "Cancel" was clicked on the update prompt: close the launcher.
    CancelUpdate,
}

pub struct LauncherApp {
    config: Config,
    mode: LaunchMode,
    state: GuiState,
    rx: Receiver<ProgressMessage>,
    cancel_flag: Arc<AtomicBool>,
    launch_after: Option<std::time::Instant>,
    logo: HeaderLogos,
    /// Bundled JIPipe icons (light + dark); `None` if the PNGs failed to
    /// decode (rows/buttons then render without icons).
    icons: Option<theme::IconTextures>,
    /// The snapshot awaiting the user's decision on the update prompt (used
    /// to start the download and to restore the prompt after a cancel).
    pending_snapshot: Option<api::SnapshotInfo>,
    /// When the update countdown expires (`None`: not running).
    countdown_deadline: Option<std::time::Instant>,
    /// Whether the countdown may still auto-start updates in this session
    /// (`false` after the user cancelled a download — no cancel loops).
    countdown_armed: bool,
    /// Issue #19: the update prompt is blocked because JIPipe runs from the
    /// instance dir. Set by [`ProgressMessage::InstanceRunning`]; cleared by
    /// the live re-check once JIPipe has exited.
    update_blocked: bool,
    /// When the running-instance re-check last ran (`None`: never). Throttles
    /// the process scan to [`RUNNING_CHECK_INTERVAL`].
    running_checked_at: Option<std::time::Instant>,
    /// Preview mode: no update-check worker, plus in-window controls to
    /// switch states, themes and launch mode (for inspecting the UI without
    /// triggering a real download).
    mockup: bool,
    /// When set, `save_config` writes here instead of the real user settings
    /// file. Production leaves it `None`; tests set it so state-machine tests
    /// can exercise the persistence paths without touching the user's
    /// settings (same pattern as `Config::save_to`).
    config_path_override: Option<std::path::PathBuf>,
    mockup_theme: MockupTheme,
    mockup_selected: MockupState,
    mockup_version: String,
}

impl LauncherApp {
    pub fn new(config: Config, mode: LaunchMode, ctx: egui::Context, mockup: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));

        let logo = HeaderLogos::load(&ctx);
        let icons = theme::IconTextures::load(&ctx);

        // In mockup mode we deliberately do NOT spawn the worker, so no
        // network call happens and the UI stays on a chosen static state.
        if !mockup {
            spawn_worker(tx, ctx, config.clone(), cancel_flag.clone());
        }

        Self {
            config,
            mode,
            state: GuiState::Checking,
            rx,
            cancel_flag,
            launch_after: None,
            logo,
            icons,
            pending_snapshot: None,
            countdown_deadline: None,
            countdown_armed: true,
            update_blocked: false,
            running_checked_at: None,
            mockup,
            config_path_override: None,
            mockup_theme: MockupTheme::FollowSystem,
            mockup_selected: MockupState::Checking,
            mockup_version: "6.0.0-snapshot42".to_string(),
        }
    }

    /// Construct an app without spawning the update-check worker. Used by
    /// tests to render each state in isolation (no network, no side effects).
    /// The bundled icons are loaded so render tests can assert on the drawn
    /// icon textures; the logo stays `None` (per-state renders don't need it
    /// and the header wordmark carries the identity).
    #[cfg(test)]
    fn new_for_testing(state: GuiState) -> Self {
        let icons = theme::IconTextures::load(&egui::Context::default());
        Self::new_with_channel_for_testing(state, icons).0
    }

    /// Like [`Self::new_for_testing`], but also returns a live [`Sender`]
    /// feeding the app's receiver, so tests can drive the state machine
    /// through [`Self::poll_messages`]. `icons` is injectable — pass `None`
    /// for the label-only fallback. The logo loads like in production (the
    /// header lockup renders in every state).
    #[cfg(test)]
    fn new_with_channel_for_testing(
        state: GuiState,
        icons: Option<theme::IconTextures>,
    ) -> (Self, Sender<ProgressMessage>) {
        let (tx, rx) = mpsc::channel();
        let logo = HeaderLogos::load(&egui::Context::default());
        let app = Self {
            config: Config::default(),
            mode: LaunchMode::Jipipe,
            state: state.clone(),
            rx,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            launch_after: None,
            logo,
            icons,
            pending_snapshot: None,
            countdown_deadline: None,
            countdown_armed: true,
            update_blocked: false,
            running_checked_at: None,
            mockup: false,
            config_path_override: None,
            mockup_theme: MockupTheme::FollowSystem,
            mockup_selected: MockupState::from_state(&state),
            mockup_version: "6.0.0-snapshot42".to_string(),
        };
        (app, tx)
    }

    /// Render the launcher's centered content into `ui` for the given state
    /// and JIPipe brightness.
    ///
    /// Pure-ish: it only mutates `self` via the cancel flag (a lightweight
    /// atomic) and returns the user intent for the caller to act on. Keeping
    /// the retry/close side effects out of here lets tests (and mockup mode)
    /// render any state headlessly.
    fn draw_body(
        &mut self,
        ui: &mut egui::Ui,
        state: &GuiState,
        brightness: theme::Brightness,
    ) -> UserIntent {
        let mut intent = UserIntent::None;

        ui.vertical(|ui| {
            self.draw_header(ui, brightness);

            // The state content occupies the band below the header, down to
            // the window bottom (bottom-pinned bars/button rows add their
            // own margin). Note: `Ui::cursor()` is open-ended in vertical
            // layouts (its max.y is infinite), so the finite remaining rect
            // must come from `available_rect_before_wrap()`.
            let avail = ui.available_rect_before_wrap();
            let band = egui::Rect::from_min_max(avail.min, egui::pos2(avail.max.x, avail.max.y));
            intent = ui
                .allocate_new_ui(egui::UiBuilder::new().max_rect(band), |ui| {
                    // Fixed upper-middle placement (mockup proportions): the
                    // content flows below the header, horizontally centered.
                    // (`centered_and_justified` cannot be used here: it
                    // main-justifies every widget and only allows one.)
                    ui.add_space(64.0);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                        self.draw_content(ui, state, brightness)
                    })
                    .inner
                })
                .inner;
        });

        intent
    }

    /// Header chrome: the bundled JIPipe lockup (the wordmark is baked into
    /// the PNG), tone-matched to the theme. Centered horizontally with a top
    /// padding (user feedback). The wordmark is never retyped as UI text —
    /// the asset is the only source of the lockup.
    fn draw_header(&self, ui: &mut egui::Ui, brightness: theme::Brightness) {
        if let Some(logo) = self.logo.get(brightness) {
            ui.add_space(HEADER_TOP_PADDING);
            // Native aspect at a fixed 100 px height (the light and dark
            // renditions differ slightly in proportions). Centered on the
            // main axis by computed offset (`horizontal_centered` only
            // centers the cross axis in a row, so it cannot be used).
            let native = logo.size_vec2();
            let h = 100.0;
            // Integer width so the centered rect can sit on the pixel grid.
            let w = (h * native.x / native.y).round();
            let avail = ui.available_width();
            let x_off = ((avail - w) / 2.0).max(0.0);
            let cursor = ui.cursor().min;
            let rect = widgets::pixel_snapped(Rect::from_min_size(
                pos2(cursor.x + x_off, cursor.y),
                egui::vec2(w, h),
            ));
            // Painted via `painter.image` (like the icons) rather than the
            // Image widget: the handle is already decoded in memory, and the
            // widget's texture-loader path would defer/pend the first draw.
            ui.allocate_rect(rect, egui::Sense::hover());
            ui.painter().image(
                logo.id(),
                rect,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }

    /// The per-state content, centered within the body band.
    ///
    /// Pure-ish: it only mutates `self` via the cancel flag (a lightweight
    /// atomic) and returns the user intent for the caller to act on. Keeping
    /// the retry/close side effects out of here lets tests (and mockup mode)
    /// render any state headlessly.
    fn draw_content(
        &mut self,
        ui: &mut egui::Ui,
        state: &GuiState,
        brightness: theme::Brightness,
    ) -> UserIntent {
        let palette = brightness.palette();

        match state {
                GuiState::Checking => {
                    ui.heading(format!(
                        "Checking for the latest {} build...",
                        channel::PRODUCT_NAME
                    ));
                    ui.add_space(10.0);
                    ui.spinner();
                    UserIntent::None
                }
                GuiState::Downloading {
                    version,
                    downloaded,
                    total,
                    speed_bps,
                } => {
                    // Image-3 layout: heading + transfer stats centered, the
                    // progress bar pinned to the bottom next to Cancel.
                    ui.heading(format!("Downloading {} {}", channel::PRODUCT_NAME, version));
                    ui.add_space(12.0);
                    if *total > 0 {
                        let frac = (*downloaded as f32 / *total as f32).clamp(0.0, 1.0);
                        ui.label(format!(
                            "{} of {}",
                            format_bytes(*downloaded),
                            format_bytes(*total)
                        ));
                        if *speed_bps >= 1.0 {
                            let remaining = (*total as f64 - *downloaded as f64).max(0.0);
                            let eta_secs = remaining / *speed_bps;
                            ui.add_space(4.0);
                            ui.label(format!(
                                "{}  ·  {} remaining",
                                format_speed(*speed_bps),
                                format_duration(eta_secs)
                            ));
                        }
                        self.progress_bar_bottom(ui, brightness, Some(frac), true);
                    } else {
                        if *speed_bps >= 1.0 {
                            ui.label(format_speed(*speed_bps));
                        }
                        // Unknown total: animate so the bar visibly moves.
                        self.progress_bar_bottom(ui, brightness, None, true);
                    }
                    UserIntent::None
                }
                GuiState::UpdatingLauncher {
                    version,
                    downloaded,
                    total,
                    speed_bps,
                } => {
                    // Launcher self-update: like Downloading but fully
                    // automatic — no Cancel button (Global Constraint 1).
                    ui.heading(format!("Updating {} to {}…", channel::PRODUCT_NAME, version));
                    ui.add_space(12.0);
                    if *total > 0 {
                        let frac = (*downloaded as f32 / *total as f32).clamp(0.0, 1.0);
                        ui.label(format!(
                            "{} of {}",
                            format_bytes(*downloaded),
                            format_bytes(*total)
                        ));
                        if *speed_bps >= 1.0 {
                            let remaining = (*total as f64 - *downloaded as f64).max(0.0);
                            let eta_secs = remaining / *speed_bps;
                            ui.add_space(4.0);
                            ui.label(format!(
                                "{}  ·  {} remaining",
                                format_speed(*speed_bps),
                                format_duration(eta_secs)
                            ));
                        }
                        self.progress_bar_bottom(ui, brightness, Some(frac), false);
                    } else {
                        if *speed_bps >= 1.0 {
                            ui.label(format_speed(*speed_bps));
                        }
                        self.progress_bar_bottom(ui, brightness, Some(0.5), true);
                    }
                    UserIntent::None
                }
                GuiState::Extracting(version) => {
                    ui.heading(format!("Installing {} {}...", channel::PRODUCT_NAME, version));
                    ui.add_space(12.0);
                    // Indeterminate: the extractor reports no progress.
                    self.progress_bar_bottom(ui, brightness, Some(0.5), true);
                    UserIntent::None
                }
                GuiState::Launching(version) => {
                    ui.heading(format!("Launching {} {}...", channel::PRODUCT_NAME, version));
                    UserIntent::None
                }
                GuiState::OfflineMode(version) => {
                    ui.heading("Offline mode");
                    ui.add_space(10.0);
                    ui.label(format!("Launching installed version {}", version));
                    UserIntent::None
                }
                GuiState::UpToDate(version) => {
                    ui.heading(format!("{} {} is up to date.", channel::PRODUCT_NAME, version));
                    ui.add_space(10.0);
                    ui.label("Launching...");
                    UserIntent::None
                }
                GuiState::Error(msg) => {
                    ui.label(
                        egui::RichText::new("Error")
                            .color(palette.danger)
                            .strong(),
                    );
                    ui.add_space(10.0);
                    ui.label(msg);
                    ui.add_space(20.0);
                    // JIPipe-styled buttons (16 px icons, secondary style).
                    let icons = self
                        .icons
                        .as_ref()
                        .map(|i| i.set(brightness, theme::IconSize::Button));
                    let icon_retry = icons.map(|_| widgets::Icon::Reload);
                    let icon_close = icons.map(|_| widgets::Icon::Close);
                    let retry = widgets::button(
                        ui,
                        icon_retry,
                        "Retry",
                        widgets::ButtonStyle::Secondary,
                        icons,
                        true,
                    )
                    .clicked();
                    let close = widgets::button(
                        ui,
                        icon_close,
                        "Close",
                        widgets::ButtonStyle::Secondary,
                        icons,
                        true,
                    )
                    .clicked();
                    if retry {
                        UserIntent::Retry
                    } else if close {
                        UserIntent::Close
                    } else {
                        UserIntent::None
                    }
                }
                GuiState::UpdateFailed(msg) => {
                    // Transient: the JIPipe flow's next message replaces this
                    // screen, so there is no button to dismiss it.
                    ui.label(
                        egui::RichText::new(format!("{} update failed", channel::PRODUCT_NAME))
                            .color(palette.danger)
                            .strong(),
                    );
                    ui.add_space(10.0);
                    ui.label(msg);
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new(format!("Continuing with {}…", channel::PRODUCT_NAME))
                            .color(palette.muted)
                            .small(),
                    );
                    UserIntent::None
                }
                GuiState::UpdateAvailable { snapshot, current } => {
                    self.draw_update_prompt(ui, snapshot, current, brightness)
                }
            }
    }

    /// The progress bar pinned to the bottom of the body band (user feedback,
    /// work item #6 second round: the bar belongs at the bottom, not the
    /// center). `frac = None` renders an animated indeterminate bar.
    /// `cancel = true` adds the Cancel button to the left of the bar
    /// (downloading the JIPipe snapshot; the launcher self-update and the
    /// extractor have no cancel).
    fn progress_bar_bottom(
        &mut self,
        ui: &mut egui::Ui,
        brightness: theme::Brightness,
        frac: Option<f32>,
        cancel: bool,
    ) {
        let palette = brightness.palette();
        let icons = self
            .icons
            .as_ref()
            .map(|i| i.set(brightness, theme::IconSize::Button));
        let icon_close = icons.map(|_| widgets::Icon::Close);
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if cancel
                    && widgets::button(
                        ui,
                        icon_close,
                        "Cancel",
                        widgets::ButtonStyle::Secondary,
                        icons,
                        true,
                    )
                    .clicked()
                {
                    self.cancel_flag.store(true, Ordering::Relaxed);
                }
                if cancel {
                    ui.add_space(8.0);
                }
                let bar = match frac {
                    Some(f) => egui::ProgressBar::new(f)
                        .fill(palette.progress_fill)
                        .text(format!("{:.1}%", f * 100.0)),
                    None => egui::ProgressBar::new(0.5)
                        .animate(true)
                        .fill(palette.progress_fill),
                };
                ui.add_sized([ui.available_width(), 18.0], bar);
            });
        });
    }

    /// One icon + text row of the update prompt.
    fn prompt_info_row(
        ui: &mut egui::Ui,
        icon: widgets::Icon,
        text: &str,
        icons: Option<&theme::IconSet>,
    ) {
        ui.horizontal(|ui| {
            if let Some(icons) = icons {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                // Pixel-grid: fractional row stacking would smear the icon.
                let rect = widgets::pixel_snapped(rect);
                ui.painter().image(
                    icons.get(icon).id(),
                    rect,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                ui.add_space(2.0);
            }
            ui.label(text);
        });
    }

    /// The "A new update is available" prompt: version info rows, an
    /// auto-update checkbox and the Cancel / Skip / Update button row.
    ///
    /// Arming: the countdown starts on the first render of the prompt (while
    /// auto-update is on and not session-disarmed) — this covers both the
    /// real flow and mockup mode uniformly.
    fn draw_update_prompt(
        &mut self,
        ui: &mut egui::Ui,
        snapshot: &api::SnapshotInfo,
        current: &str,
        brightness: theme::Brightness,
    ) -> UserIntent {
        // A lost settings.json can leave the current version blank while the
        // instance dir still exists — never render a trailing blank.
        let current = if current.is_empty() { "unknown" } else { current };

        // Issue #19: the countdown only arms when the prompt is unblocked —
        // a running JIPipe must never trigger the auto-update. (The
        // `deadline.is_none()` guard stays at the call site: re-arming on
        // every frame would push a running countdown forward forever.)
        if self.countdown_deadline.is_none()
            && countdown_should_arm(
                self.config.auto_update,
                self.countdown_armed,
                self.update_blocked,
            )
        {
            self.countdown_deadline =
                Some(std::time::Instant::now() + std::time::Duration::from_secs(COUNTDOWN_SECS));
        }

        let mut intent = UserIntent::None;

        // Info rows sit left-aligned in a centered column (mockup layout).
        // Info rows draw the 24 px icon set; buttons the 16 px set — each
        // drawn 1:1, never scaled.
        let row_icons = self
            .icons
            .as_ref()
            .map(|i| i.set(brightness, theme::IconSize::List));
        let avail = ui.available_rect_before_wrap();
        let col_w = 420.0_f32.min(avail.width());
        let col = egui::Rect::from_min_max(
            egui::pos2(avail.center().x - col_w / 2.0, avail.min.y),
            egui::pos2(avail.center().x + col_w / 2.0, avail.max.y),
        );
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(col), |ui| {
            ui.heading("A new update is available");
            ui.add_space(18.0);

            Self::prompt_info_row(
                ui,
                widgets::Icon::Info,
                &format!("The current version is {} {}", channel::PRODUCT_NAME, current),
                row_icons,
            );
            ui.add_space(6.0);
            Self::prompt_info_row(
                ui,
                widgets::Icon::DownloadCircle,
                &format!(
                    "You can update to {} {}",
                    channel::PRODUCT_NAME, snapshot.version
                ),
                row_icons,
            );
            ui.add_space(6.0);
            if let Some(url) = &snapshot.changelog_url {
                // Preparation for work item #3: rendered only once the CMS
                // ships the URL. Tight word spacing between the label and
                // the link (a trailing label space would stack with the
                // widget spacing into a visible padding gap).
                ui.horizontal(|ui| {
                    if let Some(icons) = row_icons {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                        let rect = widgets::pixel_snapped(rect);
                        ui.painter().image(
                            icons.get(widgets::Icon::Search).id(),
                            rect,
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label("Read more about the update");
                    ui.hyperlink_to("here", url);
                });
            }
            if self.update_blocked {
                // Issue #19: the update cannot run while JIPipe is open.
                // Say so (a silently disabled button is a Support ticket);
                // rendering keeps re-checking, so the notice clears by
                // itself once JIPipe is closed.
                ui.add_space(6.0);
                Self::prompt_info_row(
                    ui,
                    widgets::Icon::Info,
                    &format!(
                        "{} is currently running. Close it to install the update.",
                        channel::PRODUCT_NAME
                    ),
                    row_icons,
                );
            }
            ui.add_space(10.0);

            let mut checked = self.config.auto_update;
            let checkbox_label = format!("Automatically update {}", channel::PRODUCT_NAME);
            let response = widgets::checkbox(ui, &mut checked, &checkbox_label);
            if response.changed() {
                self.config.auto_update = checked;
                if !self.mockup {
                    let _ = self.config.save();
                }
                if checked {
                    if countdown_should_arm(
                        self.config.auto_update,
                        self.countdown_armed,
                        self.update_blocked,
                    ) {
                        self.countdown_deadline = Some(
                            std::time::Instant::now()
                                + std::time::Duration::from_secs(COUNTDOWN_SECS),
                        );
                    }
                } else {
                    self.countdown_deadline = None;
                }
            }
        });

        // Button row pinned to the bottom of the body band (mockup layout):
        // Cancel on the far left, Skip + Update on the right.
        let icons = self.icons.as_ref().map(|i| i.set(brightness, theme::IconSize::Button));
        // Icons are only drawn when the bundled PNGs loaded; `button` skips
        // the glyph otherwise (label-only buttons).
        let icon_cancel = icons.map(|_| widgets::Icon::Close);
        let icon_update = icons.map(|_| widgets::Icon::DownloadCircle);
        let icon_skip = icons.map(|_| widgets::Icon::Gear);
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(12.0);
            let update_label = match countdown_remaining(
                self.countdown_deadline,
                std::time::Instant::now(),
            ) {
                Some(n) => format!("Update ({n}s)"),
                None => "Update".to_string(),
            };
            // Issue #19: while a JIPipe process runs from the instance dir,
            // the update must not start — the button is disabled and the
            // prompt carries the notice instead.
            let update_enabled = update_button_enabled(self.update_blocked);
            ui.horizontal(|ui| {
                if widgets::button(
                    ui,
                    icon_cancel,
                    "Cancel",
                    widgets::ButtonStyle::Secondary,
                    icons,
                    true,
                )
                .clicked()
                {
                    intent = UserIntent::CancelUpdate;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::button(
                        ui,
                        icon_update,
                        &update_label,
                        widgets::ButtonStyle::Primary,
                        icons,
                        update_enabled,
                    )
                    .clicked()
                    {
                        intent = UserIntent::StartUpdate;
                    }
                    if widgets::button(
                        ui,
                        icon_skip,
                        "Skip",
                        widgets::ButtonStyle::Secondary,
                        icons,
                        true,
                    )
                    .clicked()
                    {
                        intent = UserIntent::SkipUpdate;
                    }
                });
            });
        });

        intent
    }

    /// Persist the config, honoring the test-only path override (never
    /// touches the real user settings from a test).
    fn save_config(&self) {
        match &self.config_path_override {
            Some(path) => {
                let _ = self.config.save_to(path);
            }
            None => {
                let _ = self.config.save();
            }
        }
    }

    /// Leave the update prompt by launching the installed version (Skip).
    ///
    /// Takes an explicit instance directory so tests can exercise the real
    /// code paths against an empty dir (no real JIPipe is ever spawned — the
    /// launch fails with "Executable not found").
    ///
    /// Returns `true` when the launch succeeded (the caller closes the
    /// window). Always clears the countdown: a Retry after a failed launch
    /// must re-arm a fresh 5 s window, never auto-start the update the user
    /// just skipped.
    fn skip_update_in(&mut self, instance_dir: &Path) -> bool {
        let version = self
            .config
            .installed_version
            .clone()
            .unwrap_or_else(|| "unknown".to_string());
        self.state = GuiState::Launching(version.clone());
        self.countdown_deadline = None;
        match launcher::launch_in(instance_dir, self.mode) {
            Err(e) => {
                self.state = GuiState::Error(format!("Failed to launch: {}", e));
                false
            }
            Ok(()) => {
                // installed_version is unchanged by a skip — never write a
                // made-up version (e.g. "unknown") into the config.
                self.config.installed_path = Some(instance::get_instance_dir());
                self.config.last_checked = Some(now_iso8601());
                self.save_config();
                true
            }
        }
    }

    /// Re-arm the event-loop wake-ups for time-driven state transitions
    /// (the update countdown and the auto-launch delay).
    ///
    /// This must happen on EVERY pass, not once: a `request_repaint_after`
    /// made in a pass where egui already owes a delay-0 settle repaint (a
    /// worker message just woke the loop) is absorbed by egui without
    /// arming a timer, and the settle pass then clears the pending delay.
    /// Without a re-arm the loop sleeps with no timer at all, and the
    /// countdown / auto-launch only progress on the next input event
    /// (observed as "Launching..." staying on screen until the mouse
    /// moves).
    fn arm_timed_wakeups(&self, ctx: &egui::Context) {
        if let Some(deadline) = self.countdown_deadline {
            // Second-boundary wake: enough for the countdown label to tick.
            let frac = deadline.saturating_duration_since(std::time::Instant::now());
            ctx.request_repaint_after(
                std::time::Duration::from_nanos(frac.subsec_nanos() as u64)
                    .max(std::time::Duration::from_millis(1)),
            );
        }
        if let Some(deadline) = self.launch_after {
            // Wake exactly at the deadline — unlike the countdown label,
            // the auto-launch must not wait for the next whole second.
            let frac = deadline.saturating_duration_since(std::time::Instant::now());
            ctx.request_repaint_after(frac.max(std::time::Duration::from_millis(1)));
        }
    }

    /// Restart the update-check worker after a failed run.
    fn retry(&mut self, ctx: &egui::Context) {
        self.cancel_flag.store(true, Ordering::Relaxed);
        self.countdown_deadline = None;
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

    /// The JIPipe brightness to render with, honoring the mockup theme
    /// override (in normal mode the system theme always decides).
    fn effective_brightness(&self, system_theme: Option<egui::Theme>) -> theme::Brightness {
        if self.mockup {
            return match self.mockup_theme {
                MockupTheme::FollowSystem => theme::brightness_of(system_theme),
                MockupTheme::Light => theme::Brightness::Light,
                MockupTheme::Dark => theme::Brightness::Dark,
            };
        }
        theme::brightness_of(system_theme)
    }

    /// Render the mockup control strip (state / theme / mode selectors +
    /// close). Returns true when "Close" was clicked.
    fn draw_mockup_controls(&mut self, ui: &mut egui::Ui, brightness: theme::Brightness) -> bool {
        let palette = brightness.palette();
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.set_min_width(ui.available_width());

            ui.label(
                egui::RichText::new("MOCKUP").small().strong().color(palette.muted),
            );
            ui.separator();

            ui.label(egui::RichText::new("State").small().color(palette.muted));
            for s in MockupState::ALL {
                if ui
                    .selectable_label(s == self.mockup_selected, s.label())
                    .clicked()
                {
                    self.mockup_selected = s;
                }
            }
            ui.separator();

            ui.label(egui::RichText::new("Theme").small().color(palette.muted));
            if ui
                .selectable_label(self.mockup_theme == MockupTheme::FollowSystem, "System")
                .clicked()
            {
                self.mockup_theme = MockupTheme::FollowSystem;
            }
            if ui
                .selectable_label(self.mockup_theme == MockupTheme::Light, "Light")
                .clicked()
            {
                self.mockup_theme = MockupTheme::Light;
            }
            if ui
                .selectable_label(self.mockup_theme == MockupTheme::Dark, "Dark")
                .clicked()
            {
                self.mockup_theme = MockupTheme::Dark;
            }
            ui.separator();

            ui.label(egui::RichText::new("Mode").small().color(palette.muted));
            let is_jipipe = matches!(self.mode, LaunchMode::Jipipe);
            // "JIPipe" here is the LAUNCH MODE name (JIPipe mode vs plain
            // ImageJ mode), not the product name: it stays the same under
            // both channels. Do NOT replace it with channel::PRODUCT_NAME.
            if ui.selectable_label(is_jipipe, "JIPipe").clicked() {
                self.mode = LaunchMode::Jipipe;
            }
            if ui.selectable_label(!is_jipipe, "ImageJ").clicked() {
                self.mode = LaunchMode::Imagej;
            }

            // Push the close button to the far right.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = ui.small_button("Close").clicked();
            });
        });
        close
    }

    /// Render the whole mockup window: control strip + the selected state.
    /// Applies the effective theme so theme changes reflect immediately.
    fn render_mockup(&mut self, ctx: &egui::Context) {
        let brightness = self.effective_brightness(ctx.system_theme());
        theme::apply(ctx, brightness);

        // Escape also closes the preview window.
        let escape = ctx.input(|input| {
            input.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        ..
                    }
                )
            })
        });

        let close_requested = egui::TopBottomPanel::bottom("mockup_controls")
            .exact_height(MOCKUP_STRIP_HEIGHT)
            .show(ctx, |ui| self.draw_mockup_controls(ui, brightness))
            .inner;

        let shown = self.mockup_selected.to_state(&self.mockup_version);
        let _ = egui::CentralPanel::default().show(ctx, |ui| {
            self.draw_body(ui, &shown, brightness);
        });

        if close_requested || escape {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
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
                    } else if let GuiState::UpdatingLauncher { version, .. } = &self.state {
                        self.state = GuiState::UpdatingLauncher {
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
                    // A cancelled download returns to the prompt (if the
                    // update is still pending) with the countdown disarmed
                    // for this session — cancelling must not auto-restart
                    // the same download.
                    if let Some(snapshot) = self.pending_snapshot.clone() {
                        let current = self
                            .config
                            .installed_version
                            .clone()
                            .unwrap_or_default();
                        self.countdown_armed = false;
                        self.countdown_deadline = None;
                        self.state = GuiState::UpdateAvailable { snapshot, current };
                    } else {
                        self.state = GuiState::Error("Download cancelled".to_string());
                    }
                }
                ProgressMessage::UpdatingLauncher(version) => {
                    self.state = GuiState::UpdatingLauncher {
                        version: version.clone(),
                        downloaded: 0,
                        total: 0,
                        speed_bps: 0.0,
                    };
                }
                ProgressMessage::UpdateFailed(msg) => {
                    self.state = GuiState::UpdateFailed(msg.clone());
                }
                ProgressMessage::UpdateAvailable { snapshot, current } => {
                    self.pending_snapshot = Some(snapshot.clone());
                    self.update_blocked = false;
                    self.state = GuiState::UpdateAvailable {
                        snapshot: snapshot.clone(),
                        current: current.clone(),
                    };
                }
                ProgressMessage::InstanceRunning { snapshot, current } => {
                    self.pending_snapshot = Some(snapshot.clone());
                    self.update_blocked = true;
                    self.countdown_deadline = None;
                    self.state = GuiState::UpdateAvailable {
                        snapshot: snapshot.clone(),
                        current: current.clone(),
                    };
                }
            }
            ctx.request_repaint();
        }
    }
}

impl eframe::App for LauncherApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.mockup {
            // Preview mode: no worker, no launch — just render the selected
            // state with the chosen theme and the control strip.
            self.render_mockup(ctx);
            return;
        }

        self.poll_messages(ctx);

        // Issue #19: while the prompt is blocked by a running JIPipe,
        // re-check live (throttled) and unblock as soon as JIPipe exits —
        // the user then gets the normal (auto-update) prompt back without
        // restarting the launcher.
        if self.update_blocked && matches!(self.state, GuiState::UpdateAvailable { .. }) {
            let now = std::time::Instant::now();
            if running_check_due(self.running_checked_at, now) {
                self.running_checked_at = Some(now);
                if clear_running_block(self.update_blocked, !running::is_instance_running()) {
                    self.update_blocked = false;
                    ctx.request_repaint();
                }
            }
        }

        // Countdown expiry: when the prompt is up and the deadline passed,
        // start the update as if the user had clicked Update.
        let countdown_fired = matches!(self.state, GuiState::UpdateAvailable { .. })
            && countdown_remaining(self.countdown_deadline, std::time::Instant::now()) == Some(0);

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
                        // This pass was timer-triggered, so egui owes no
                        // settle repaint: request one, because the Close
                        // command is only observed (close_requested) on the
                        // pass after it is recorded. Without this the window
                        // stays on "Launching..." until an input event even
                        // though JIPipe is already starting.
                        ctx.request_repaint();
                    }
                }
            }
        }

        // Re-apply the JIPipe theme so the UI follows live system theme
        // changes (egui-winit updates `system_theme` on an OS theme switch).
        theme::apply(ctx, theme::brightness_of(ctx.system_theme()));

        let state = self.state.clone();
        let brightness = theme::brightness_of(ctx.system_theme());
        let intent = egui::CentralPanel::default()
            .show(ctx, |ui| self.draw_body(ui, &state, brightness))
            .inner;

        let intent = resolve_intent(intent, countdown_fired);

        // Keep time-driven UI alive: re-arm the countdown and auto-launch
        // wake-ups every pass (a one-shot delayed repaint is not enough —
        // see arm_timed_wakeups).
        self.arm_timed_wakeups(ctx);

        match intent {
            UserIntent::Retry => self.retry(ctx),
            UserIntent::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            UserIntent::StartUpdate => {
                self.countdown_deadline = None;
                if let Some(snapshot) = self.pending_snapshot.clone() {
                    // Fresh channel + cancel flag: the old worker (check
                    // phase) is done; the old flag may still be set from a
                    // cancelled run.
                    let (tx, rx) = mpsc::channel();
                    self.rx = rx;
                    self.cancel_flag = Arc::new(AtomicBool::new(false));
                    let version = snapshot.version.clone();
                    self.state = GuiState::Downloading {
                        version,
                        downloaded: 0,
                        total: 0,
                        speed_bps: 0.0,
                    };
                    let current = self.config.installed_version.clone().unwrap_or_default();
                    spawn_download_worker(tx, ctx.clone(), snapshot, self.cancel_flag.clone(), current);
                }
            }
            UserIntent::SkipUpdate => {
                // Remember the skipped version: the prompt never re-appears
                // for it (work item #5), then launch the installed version.
                if let Some(snapshot) = self.pending_snapshot.clone() {
                    if !self.config.skipped_versions.contains(&snapshot.version) {
                        self.config.skipped_versions.push(snapshot.version);
                        self.save_config();
                    }
                }
                // Launch the installed version without updating.
                if self.skip_update_in(&instance::get_instance_dir()) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            UserIntent::CancelUpdate => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            UserIntent::None => {}
        }
    }
}

/// Window size used in normal mode (taller than the old 480x320 so the
/// update prompt fits: header, info rows, checkbox and button row).
pub const WINDOW_SIZE: [f32; 2] = [520.0, 420.0];
/// Window size used in mockup mode (the normal window plus the height of
/// the control strip).
pub const MOCKUP_WINDOW_SIZE: [f32; 2] = [WINDOW_SIZE[0], WINDOW_SIZE[1] + MOCKUP_STRIP_HEIGHT];
/// Height of the mockup control strip.
pub const MOCKUP_STRIP_HEIGHT: f32 = 44.0;
/// Top padding above the header lockup (user feedback: the header needs
/// breathing room below the window top).
pub const HEADER_TOP_PADDING: f32 = 24.0;

/// The bundled header lockups (the wordmark is baked into the PNGs), one
/// texture per theme tone — the light and dark renditions differ slightly
/// in proportions, so each is drawn at its own native aspect.
struct HeaderLogos {
    light: Option<TextureHandle>,
    dark: Option<TextureHandle>,
}

impl HeaderLogos {
    /// Decode and upload both tone renditions. A tone that fails to decode
    /// stays `None` (the header then omits the lockup).
    fn load(ctx: &egui::Context) -> Self {
        let upload = |name: &str, result| match result {
            Ok(img) => Some(ctx.load_texture(name, img, egui::TextureOptions::LINEAR)),
            Err(_) => None,
        };
        Self {
            light: upload(
                "jipipe-logo-light",
                theme::load_header_logo(theme::Brightness::Light),
            ),
            dark: upload(
                "jipipe-logo-dark",
                theme::load_header_logo(theme::Brightness::Dark),
            ),
        }
    }

    /// The lockup matching the theme tone.
    fn get(&self, brightness: theme::Brightness) -> Option<&TextureHandle> {
        match brightness {
            theme::Brightness::Light => self.light.as_ref(),
            theme::Brightness::Dark => self.dark.as_ref(),
        }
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

/// Runs the whole launcher self-update check block, guarding it against
/// panics (final review M5).
///
/// Spec requirement 5: a launcher-update failure — *including a bug that
/// panics inside the update code* — must never freeze the "Updating
/// launcher…" screen or block the JIPipe flow. Any panic is converted into
/// the transient [`ProgressMessage::UpdateFailed`] screen, after which the
/// worker continues the JIPipe flow in the same thread.
fn run_self_update_check_guarded(
    tx: &Sender<ProgressMessage>,
    ctx: &egui::Context,
    f: impl FnOnce(&Sender<ProgressMessage>, &egui::Context),
) {
    use std::panic::{catch_unwind, AssertUnwindSafe};

    match catch_unwind(AssertUnwindSafe(|| f(tx, ctx))) {
        Ok(()) => {}
        Err(_) => send_progress(
            tx,
            ctx,
            ProgressMessage::UpdateFailed(format!(
                "{} update failed: internal error",
                channel::PRODUCT_NAME
            )),
        ),
    }
}

/// The launcher version the update poll identifies itself with: always
/// the running build's published version (work item #18 - the CMS serves
/// the newest release the requesting client can apply). The parameter is
/// always sent; there is no opt-out. Pulled out of `spawn_worker` (which
/// runs inside a thread + network flow) so the wiring is unit-testable.
fn poll_launcher_version() -> &'static str {
    self_update::CURRENT_VERSION
}

fn spawn_worker(
    tx: Sender<ProgressMessage>,
    ctx: egui::Context,
    config: Config,
    cancel_flag: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        send_progress(&tx, &ctx, ProgressMessage::CheckingForUpdates);

        match api::fetch_latest_snapshot(&config.api_base_url, poll_launcher_version()) {
            Ok(snapshot) => {
                // Launcher self-update check (reuses this same API response).
                // On any failure — including a panic, which
                // `run_self_update_check_guarded` converts into the transient
                // screen (final review M5) — send the transient UpdateFailed
                // message and CONTINUE with the JIPipe flow below in this same
                // thread: a launcher-update failure never blocks the launch
                // (spec requirement 5). The JIPipe flow's first message
                // replaces the UpdateFailed screen.
                // The guard closure only borrows: the JIPipe flow below keeps
                // using the originals.
                run_self_update_check_guarded(&tx, &ctx, |tx, ctx| {
                    let form = self_update::detect_form();
                    let current_exe = std::env::current_exe().unwrap_or_default();
                    let appimage = std::env::var_os("APPIMAGE").map(std::path::PathBuf::from);
                    let plan =
                        match self_update::select_plan(
                            &snapshot,
                            form,
                            &current_exe,
                            appimage.as_deref(),
                        ) {
                            self_update::UpdateAction::Proceed(plan) => plan,
                            _ => return,
                        };
                    // A recent apply failure cools the update down: the apply
                    // runs after this process exited, so its failure is
                    // invisible to the user and an instant retry would churn
                    // a fresh download into the same locked target. Silent
                    // skip (Global Constraint 6); retried once the cooldown
                    // expires (work item #9).
                    if self_update::in_cooldown_at(&config, self_update::now_unix()) {
                        self_update::append_self_update_log(
                            "parent: self-update skipped (retry cooldown)",
                        );
                        return;
                    }
                    send_progress(
                        tx,
                        ctx,
                        ProgressMessage::UpdatingLauncher(plan.version.clone()),
                    );
                    let update_failed = match self_update::download_and_stage(
                        &plan,
                        |downloaded, total, speed_bps| {
                            send_progress(
                                tx,
                                ctx,
                                ProgressMessage::DownloadProgress(DownloadProgress {
                                    downloaded,
                                    total,
                                    speed_bps,
                                }),
                            );
                        },
                        &cancel_flag,
                    ) {
                        Ok(staged) => {
                            let mut cfg = config.clone();
                            cfg.set_pending_launcher_update(config::PendingLauncherUpdate {
                                version: staged.plan.version.clone(),
                                staged_path: staged.staged_path.clone(),
                                sha256: staged.sha256.clone(),
                            });
                            let _ = cfg.save();

                            // The child IS the staged (new) binary (final
                            // review C2): spawning `current_exe()` would make
                            // it a second lock-holder of the very file it has
                            // to replace (Windows) and race the FUSE unmount
                            // (AppImage).
                            let form = staged.plan.form;
                            let staging = self_update::staging_root(&staged.plan, form);
                            let child_image = self_update::staged_child_image(form, &staging);

                            // Unix: a freshly extracted/downloaded file may
                            // lack +x — the parent must make it spawnable.
                            #[cfg(unix)]
                            {
                                use std::os::unix::fs::PermissionsExt;
                                let _ = std::fs::set_permissions(
                                    &child_image,
                                    std::fs::Permissions::from_mode(0o755),
                                );
                            }

                            // macOS: best-effort strip the quarantine flag
                            // from the staged bundle and its inner binary —
                            // removes one Gatekeeper prompt per update. The
                            // inner binary is this channel's exe name (the
                            // hardcoded `jipipe-launcher` was wrong for the
                            // stable channel).
                            #[cfg(target_os = "macos")]
                            {
                                if form == self_update::InstallForm::MacosBundle {
                                    let bundle = self_update::staged_source(form, &staging);
                                    let _ = xattr::remove(&bundle, "com.apple.quarantine");
                                    let _ = xattr::remove(
                                        &bundle
                                            .join("Contents/MacOS")
                                            .join(channel::MACOS_EXE_NAME),
                                        "com.apple.quarantine",
                                    );
                                }
                            }

                            let target = staged.plan.target.clone();
                            let relaunch_args: Vec<String> = std::env::args().skip(1).collect();
                            match std::process::Command::new(&child_image)
                                .arg("--self-update")
                                .arg("--target")
                                .arg(&target)
                                .arg("--staging")
                                .arg(&staging)
                                .arg("--parent")
                                .arg(std::process::id().to_string())
                                .arg("--relaunch")
                                .args(&relaunch_args)
                                .stdin(std::process::Stdio::null())
                                .stdout(std::process::Stdio::null())
                                .stderr(std::process::Stdio::null())
                                .spawn()
                            {
                                Ok(mut child) => {
                                    self_update::append_self_update_log(&format!(
                                        "parent: handed the update to the --self-update child (pid {})",
                                        child.id()
                                    ));
                                    match self_update::wait_child_early_exit(
                                        &mut child,
                                        self_update::CHILD_EARLY_EXIT_WAIT,
                                    ) {
                                        // Still running (the normal case): the
                                        // child takes over — it replaces the
                                        // target once this process is gone and
                                        // relaunches; its rescue path covers
                                        // later failures. Exit so the target
                                        // file is unlocked.
                                        None => std::process::exit(0),
                                        // The child finished successfully
                                        // within the watch window.
                                        Some(status) if status.success() => std::process::exit(0),
                                        // The child died before it could wait
                                        // for this process — most plausibly
                                        // killed by antivirus right after
                                        // spawn. Stay alive: show the failure
                                        // and continue the JIPipe flow below
                                        // (the child is past its own rescue —
                                        // it only launches the snapshot once
                                        // this process is gone — so nothing
                                        // is started twice). The update
                                        // retries on a future launch.
                                        Some(status) => {
                                            self_update::append_self_update_log(&format!(
                                                "parent: --self-update child exited early: {}",
                                                status
                                            ));
                                            Some(format!(
                                                "{} update exited before completing ({}). \
                                                 JIPipe will start anyway; the update is \
                                                 retried on the next launch.",
                                                channel::PRODUCT_NAME, status
                                            ))
                                        }
                                    }
                                }
                                Err(e) => {
                                    self_update::append_self_update_log(&format!(
                                        "parent: failed to spawn the --self-update child: {}",
                                        e
                                    ));
                                    Some(format!("Failed to start {} update: {}", channel::PRODUCT_NAME, e))
                                }
                            }
                        }
                        Err(e) => Some(format!("{} update failed: {}", channel::PRODUCT_NAME, e)),
                    };
                    if let Some(err) = update_failed {
                        send_progress(tx, ctx, ProgressMessage::UpdateFailed(err));
                    }
                });

                let instance_installed = instance::is_instance_installed();
                match decide_after_check(
                    config.installed_version.as_deref(),
                    &snapshot.version,
                    instance_installed,
                    &config.skipped_versions,
                ) {
                    AfterCheck::UpToDate(shown) => {
                        send_progress(&tx, &ctx, ProgressMessage::UpToDate(shown));
                        return;
                    }
                    AfterCheck::Prompt => {
                        // Update available and an instance exists: hand the
                        // decision to the update prompt and stop. The GUI
                        // starts the download phase (spawn_download_worker)
                        // on demand.
                        send_progress(
                            &tx,
                            &ctx,
                            ProgressMessage::UpdateAvailable {
                                snapshot,
                                current: config.installed_version.clone().unwrap_or_default(),
                            },
                        );
                        return;
                    }
                    AfterCheck::Install => {
                        // First run (nothing installed yet): install without
                        // asking.
                        download_worker_body(
                            &tx,
                            &ctx,
                            &snapshot,
                            &cancel_flag,
                            &config.installed_version.clone().unwrap_or_default(),
                        );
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
                            "Cannot connect to server ({}). No {} installation found.\n\nPlease check your internet connection and try again.",
                            api_err,
                            channel::PRODUCT_NAME
                        )),
                    );
                }
            }
        }
    });
}

/// The temp file the JIPipe archive downloads into. Channel-scoped (the
/// data dir name) so the two launcher products downloading in parallel
/// never write the same file, and version-scoped so repeat downloads of
/// different versions never collide.
fn archive_download_path(version: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "{}-{}.{}",
        channel::DATA_DIR_NAME,
        version.replace(' ', "-"),
        if cfg!(target_os = "linux") {
            "tar.gz"
        } else {
            "zip"
        }
    ))
}

/// True when the fetched version differs from the installed one (a missing
/// installed version counts as different). The single version-compare rule
/// for the JIPipe update flow; `should_prompt_update` builds on it.
fn version_differs(installed: Option<&str>, latest: &str) -> bool {
    installed.map(|v| v != latest).unwrap_or(true)
}

/// True when the launcher must ask the user before updating: the fetched
/// version differs from the installed one, an instance is actually
/// installed (a first run auto-installs without a prompt), and the fetched
/// version was not skipped by the user earlier (a skipped version never
/// re-prompts).
fn should_prompt_update(
    installed: Option<&str>,
    latest: &str,
    instance_installed: bool,
    skipped: &[String],
) -> bool {
    version_differs(installed, latest)
        && instance_installed
        && !skipped.iter().any(|v| v == latest)
}

/// What the check worker does with the fetched release after the launcher
/// self-update block.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AfterCheck {
    /// Hand the decision to the update prompt.
    Prompt,
    /// Nothing to do: launch/keep the installed version. Carries the
    /// version the UI reports (the INSTALLED one when the offered version
    /// was skipped - never advertise a version the user declined).
    UpToDate(String),
    /// First run (nothing installed): install without asking.
    Install,
}

/// The single post-check decision rule. A skipped version with an
/// installed instance is UpToDate (the installed version): it must not
/// re-prompt and must never silently install.
fn decide_after_check(
    installed: Option<&str>,
    latest: &str,
    instance_installed: bool,
    skipped: &[String],
) -> AfterCheck {
    let skipped_latest = skipped.iter().any(|v| v == latest);
    if instance_installed && (skipped_latest || !version_differs(installed, latest)) {
        let shown = if skipped_latest {
            installed.unwrap_or(latest).to_string()
        } else {
            latest.to_string()
        };
        return AfterCheck::UpToDate(shown);
    }
    if should_prompt_update(installed, latest, instance_installed, skipped) {
        return AfterCheck::Prompt;
    }
    AfterCheck::Install
}

/// The JIPipe download → extract → install phase, as a worker-thread body.
///
/// Runs inline (first run, from the check worker) or on its own thread
/// ([`spawn_download_worker`], started by the update prompt).
fn download_worker_body(
    tx: &Sender<ProgressMessage>,
    ctx: &egui::Context,
    snapshot: &api::SnapshotInfo,
    cancel_flag: &Arc<AtomicBool>,
    current: &str,
) {
    // Issue #19: never download or install while a JIPipe process runs from
    // the instance directory — on Windows its file locks would break the
    // install swap, and replacing the files under a working instance is
    // wrong on every platform. Notify instead: the prompt stays up, blocked,
    // until JIPipe has exited.
    if running::is_instance_running() {
        send_progress(
            tx,
            ctx,
            ProgressMessage::InstanceRunning {
                snapshot: snapshot.clone(),
                current: current.to_string(),
            },
        );
        return;
    }

    let download_info = match api::select_platform_download(&snapshot.downloads) {
        Some(d) => d.clone(),
        None => {
            send_progress(
                tx,
                ctx,
                ProgressMessage::Error(
                    "No compatible download found for your platform".to_string(),
                ),
            );
            return;
        }
    };

    send_progress(tx, ctx, ProgressMessage::Downloading(snapshot.version.clone()));
    let archive_path = archive_download_path(&snapshot.version);

    match download::download_with_mirror(
        &download_info,
        &archive_path,
        |downloaded, total, speed_bps| {
            send_progress(
                tx,
                ctx,
                ProgressMessage::DownloadProgress(DownloadProgress {
                    downloaded,
                    total,
                    speed_bps,
                }),
            );
        },
        cancel_flag,
    ) {
        Ok(_result) => {
            send_progress(tx, ctx, ProgressMessage::Extracting(snapshot.version.clone()));
            match instance::install_instance(&archive_path) {
                Ok(_path) => {
                    let _ = std::fs::remove_file(&archive_path);
                    send_progress(tx, ctx, ProgressMessage::Done(snapshot.version.clone()));
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&archive_path);
                    send_progress(
                        tx,
                        ctx,
                        ProgressMessage::Error(format!("Installation failed: {}", e)),
                    );
                }
            }
        }
        Err(e) => {
            if cancel_flag.load(Ordering::Relaxed) {
                send_progress(tx, ctx, ProgressMessage::Cancelled);
            } else {
                send_progress(
                    tx,
                    ctx,
                    ProgressMessage::Error(format!("Download failed: {}", e)),
                );
            }
        }
    }
}

/// Start the JIPipe download phase on its own worker thread (update prompt).
fn spawn_download_worker(
    tx: Sender<ProgressMessage>,
    ctx: egui::Context,
    snapshot: api::SnapshotInfo,
    cancel_flag: Arc<AtomicBool>,
    current: String,
) {
    std::thread::spawn(move || {
        download_worker_body(&tx, &ctx, &snapshot, &cancel_flag, &current)
    });
}

/// Length of the update countdown in seconds (the "Update (Ns)" window).
pub const COUNTDOWN_SECS: u64 = 5;

/// Interval between "is JIPipe still running?" re-checks while the update
/// prompt is blocked (issue #19). A process scan per frame would be a
/// syscall storm; one per second recovers within a blink of closing JIPipe.
pub const RUNNING_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// The single countdown-arming rule (issue #19): the auto-update countdown
/// only arms when the setting is on, the session has not disarmed it — and
/// no running JIPipe blocks the update. (Whether a deadline is already set
/// is checked at the call site: arming must not push a running countdown
/// forward.)
fn countdown_should_arm(auto_update: bool, session_armed: bool, update_blocked: bool) -> bool {
    auto_update && session_armed && !update_blocked
}

/// The Update button is enabled unless a running JIPipe blocks the update.
fn update_button_enabled(update_blocked: bool) -> bool {
    !update_blocked
}

/// Whether the throttled running-instance re-check is due now (`None`:
/// never checked — check immediately).
fn running_check_due(
    last: Option<std::time::Instant>,
    now: std::time::Instant,
) -> bool {
    last.map_or(true, |l| now.duration_since(l) >= RUNNING_CHECK_INTERVAL)
}

/// The live recovery rule (issue #19): a blocked update prompt unblocks
/// exactly when JIPipe has exited.
fn clear_running_block(blocked: bool, instance_exited: bool) -> bool {
    blocked && instance_exited
}

/// Merge the frame's drawn intent with the countdown expiry: the auto-fire
/// only applies when the user clicked nothing this frame — an explicit
/// Cancel/Skip click in the expiry frame must win.
fn resolve_intent(drawn: UserIntent, countdown_fired: bool) -> UserIntent {
    if countdown_fired && drawn == UserIntent::None {
        UserIntent::StartUpdate
    } else {
        drawn
    }
}

/// Seconds until the update countdown expires (`None`: not running).
/// Rounds up (1.5 s left → 2), so the button never shows a stale "0s" while
/// time remains.
fn countdown_remaining(
    deadline: Option<std::time::Instant>,
    now: std::time::Instant,
) -> Option<u64> {
    deadline.map(|d| {
        let remaining = d.saturating_duration_since(now);
        remaining.as_secs_f64().ceil() as u64
    })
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
    fn update_poll_identifies_the_running_build_version() {
        // Work item #18: the update poll must carry the RUNNING build's
        // version (never a placeholder or an empty string) so the CMS can
        // walk stale clients up the compatibility chain. `spawn_worker`
        // feeds exactly this value to `api::fetch_latest_snapshot`.
        let version = poll_launcher_version();
        assert_eq!(version, self_update::CURRENT_VERSION);
        assert!(!version.is_empty());
        // Release builds publish `X.Y.IID`; without the build-time
        // override the manifest version is the fallback. Either way the
        // value must be a dotted numeric version the CMS can parse
        // (unparseable versions are treated as absent there, which would
        // silently un-identify the poll).
        let manifest = env!("CARGO_PKG_VERSION");
        assert!(
            version.matches('.').count() >= 2 || version == manifest,
            "poll version {version:?} is neither the manifest version \
             {manifest:?} nor a dotted X.Y(.Z) version"
        );
        assert!(
            version.split('.').all(|part| part.parse::<u32>().is_ok()),
            "poll version {version:?} has a non-numeric component"
        );
    }

    #[test]
    fn countdown_remaining_counts_down_and_expires() {
        let now = std::time::Instant::now();
        assert_eq!(countdown_remaining(None, now), None);
        assert_eq!(
            countdown_remaining(Some(now + std::time::Duration::from_millis(1500)), now),
            Some(2)
        );
        assert_eq!(countdown_remaining(Some(now), now), Some(0));
        assert_eq!(
            countdown_remaining(Some(now - std::time::Duration::from_secs(3)), now),
            Some(0)
        );
    }

    #[test]
    fn render_prompt_shows_heading_versions_and_controls() {
        let shapes = render_shapes(
            MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)"),
            egui::Theme::Light,
        );
        let needles: Vec<String> = vec![
            "A new update is available".to_string(),
            format!("The current version is {}", channel::PRODUCT_NAME),
            format!("You can update to {}", channel::PRODUCT_NAME),
            format!("Automatically update {}", channel::PRODUCT_NAME),
            "Update (5s)".to_string(),
            "Skip".to_string(),
            "Cancel".to_string(),
        ];
        for needle in &needles {
            assert!(
                all_text(&shapes).iter().any(|t| t.contains(needle.as_str())),
                "missing: {needle} in {:?}",
                all_text(&shapes)
            );
        }
    }

    #[test]
    fn render_prompt_shows_changelog_row_only_with_url() {
        // MockupState::UpdateAvailable carries changelog_url: Some(...) → the
        // row (and its "here" hyperlink) render:
        let shapes = render_shapes(
            MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)"),
            egui::Theme::Light,
        );
        assert!(
            all_text(&shapes)
                .iter()
                .any(|t| t.contains("Read more about the update"))
        );
        assert!(all_text(&shapes).iter().any(|t| t == "here"));
        // The same state with changelog_url: None (old CMS) renders neither:
        let GuiState::UpdateAvailable { mut snapshot, current } =
            MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)")
        else {
            panic!("expected UpdateAvailable state")
        };
        snapshot.changelog_url = None;
        let shapes = render_shapes(
            GuiState::UpdateAvailable { snapshot, current },
            egui::Theme::Light,
        );
        assert!(
            !all_text(&shapes)
                .iter()
                .any(|t| t.contains("Read more about the update")),
            "texts: {:?}",
            all_text(&shapes)
        );
    }

    #[test]
    fn render_prompt_update_button_paints_primary_fill() {
        let shapes = render_shapes(
            MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)"),
            egui::Theme::Light,
        );
        assert!(rect_fills(&shapes).contains(&theme::LIGHT.primary_fill));
    }

    #[test]
    fn prompt_arms_countdown_on_first_render_when_auto_update_is_on() {
        // Entering the prompt (fresh app, auto_update defaults true, armed)
        // must start the 5 s countdown so the button reads "Update (5s)".
        let (mut app, _tx) = LauncherApp::new_with_channel_for_testing(
            MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)"),
            None,
        );
        assert!(app.countdown_deadline.is_none(), "not armed before render");
        let ctx = egui::Context::default();
        // Render through `ctx.run` like `render_shapes`: egui requires a
        // running pass before any layout call.
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(WINDOW_SIZE[0], WINDOW_SIZE[1]),
        ));
        ctx.run(input, |ctx| {
            let state = app.state.clone();
            let _ = egui::CentralPanel::default().show(ctx, |ui| {
                app.draw_body(ui, &state, theme::Brightness::Light);
            });
        });
        assert!(app.countdown_deadline.is_some(), "armed on first render");
        // A second render must NOT re-arm (deadline unchanged).
        let deadline = app.countdown_deadline;
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(WINDOW_SIZE[0], WINDOW_SIZE[1]),
        ));
        ctx.run(input, |ctx| {
            let state = app.state.clone();
            let _ = egui::CentralPanel::default().show(ctx, |ui| {
                app.draw_body(ui, &state, theme::Brightness::Light);
            });
        });
        assert_eq!(app.countdown_deadline, deadline, "no re-arm on re-render");
    }

    #[test]
    fn prompt_does_not_arm_countdown_when_auto_update_is_disabled() {
        let (mut app, _tx) = LauncherApp::new_with_channel_for_testing(
            MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)"),
            None,
        );
        app.config.auto_update = false;
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(WINDOW_SIZE[0], WINDOW_SIZE[1]),
        ));
        ctx.run(input, |ctx| {
            let state = app.state.clone();
            let _ = egui::CentralPanel::default().show(ctx, |ui| {
                app.draw_body(ui, &state, theme::Brightness::Light);
            });
        });
        assert!(app.countdown_deadline.is_none());
    }

    #[test]
    fn archive_download_path_is_channel_scoped() {
        let path = archive_download_path("6.1.2402");
        let name = path.file_name().unwrap().to_string_lossy();
        assert!(
            name.starts_with(channel::DATA_DIR_NAME),
            "the download temp file must carry the channel name: {name}"
        );
        assert!(name.contains("6.1.2402"));
        let other = archive_download_path("6.1.2403");
        assert_ne!(path, other, "different versions never collide");
    }

    #[test]
    fn should_prompt_update_truth_table() {
        let no_skips: Vec<String> = Vec::new();
        assert!(should_prompt_update(
            Some("6.0.0 (snapshot 1)"),
            "6.0.0 (snapshot 2)",
            true,
            &no_skips
        ));
        // Up to date:
        assert!(!should_prompt_update(
            Some("6.0.0 (snapshot 2)"),
            "6.0.0 (snapshot 2)",
            true,
            &no_skips
        ));
        // First run: auto-install, no prompt:
        assert!(!should_prompt_update(None, "6.0.0 (snapshot 2)", false, &no_skips));
        // Config version set but instance dir gone: no prompt, auto-install path:
        assert!(!should_prompt_update(
            Some("6.0.0 (snapshot 1)"),
            "6.0.0 (snapshot 2)",
            false,
            &no_skips
        ));
    }

    #[test]
    fn should_prompt_update_honors_skipped_versions() {
        // A skipped version never re-prompts, even when everything else
        // says prompt (work item #5: the dialog does not reappear).
        let skipped = vec!["6.1.2402".to_string()];
        assert!(!should_prompt_update(
            Some("6.1.2400"),
            "6.1.2402",
            true,
            &skipped
        ));
        // A skipped OLD version does not suppress a NEWER one:
        assert!(should_prompt_update(
            Some("6.1.2400"),
            "6.1.2403",
            true,
            &skipped
        ));
    }

    #[test]
    fn decide_after_check_launches_installed_when_latest_was_skipped() {
        // A skipped version must neither prompt NOR silently install: the
        // installed instance simply launches (and the reported version is
        // the installed one, not the skipped offering).
        let skipped = vec!["6.1.2402".to_string()];
        assert_eq!(
            decide_after_check(Some("6.1.2400"), "6.1.2402", true, &skipped),
            AfterCheck::UpToDate("6.1.2400".to_string())
        );
        // ... also with auto-update disabled and nothing installed changes
        // nothing about the rule (the skip only matters with an instance).
        assert_eq!(
            decide_after_check(Some("6.1.2400"), "6.1.2402", true, &[]),
            AfterCheck::Prompt
        );
        // A NEWER version than the skipped one prompts again:
        assert_eq!(
            decide_after_check(Some("6.1.2400"), "6.1.2403", true, &skipped),
            AfterCheck::Prompt
        );
        // Up to date (no skip involved): UpToDate with the fetched version.
        assert_eq!(
            decide_after_check(Some("6.1.2403"), "6.1.2403", true, &skipped),
            AfterCheck::UpToDate("6.1.2403".to_string())
        );
        // First run: install without asking.
        assert_eq!(
            decide_after_check(None, "6.1.2402", false, &skipped),
            AfterCheck::Install
        );
    }

    #[test]
    fn cancelled_download_returns_to_prompt_without_countdown() {
        let (mut app, tx) = LauncherApp::new_with_channel_for_testing(GuiState::Checking, None);
        let ctx = egui::Context::default();
        let snapshot = MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)");
        let GuiState::UpdateAvailable { snapshot, .. } = snapshot else {
            panic!()
        };
        tx.send(ProgressMessage::UpdateAvailable {
            snapshot,
            current: "6.0.0 (snapshot 41)".into(),
        })
        .unwrap();
        app.poll_messages(&ctx);
        // Arming happens on the first render of the prompt (Task 6 ruling).
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(WINDOW_SIZE[0], WINDOW_SIZE[1]),
        ));
        ctx.run(input, |ctx| {
            let state = app.state.clone();
            let _ = egui::CentralPanel::default().show(ctx, |ui| {
                app.draw_body(ui, &state, theme::Brightness::Light);
            });
        });
        assert!(
            app.countdown_deadline.is_some(),
            "armed while auto_update defaults true"
        );
        tx.send(ProgressMessage::Cancelled).unwrap();
        app.poll_messages(&ctx);
        assert!(matches!(app.state, GuiState::UpdateAvailable { .. }));
        assert!(
            !app.countdown_armed && app.countdown_deadline.is_none(),
            "no re-arm after cancel"
        );
        // And a re-render must NOT re-arm the countdown after the cancel.
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(WINDOW_SIZE[0], WINDOW_SIZE[1]),
        ));
        ctx.run(input, |ctx| {
            let state = app.state.clone();
            let _ = egui::CentralPanel::default().show(ctx, |ui| {
                app.draw_body(ui, &state, theme::Brightness::Light);
            });
        });
        assert!(app.countdown_deadline.is_none(), "stays disarmed");
    }

    #[test]
    fn instance_running_message_shows_the_blocked_prompt() {
        // Issue #19: when the worker finds JIPipe already running, it must
        // NOT download anything — it hands over a blocked prompt instead:
        // the update prompt shows, but is marked blocked (Update disabled,
        // countdown never armed) and keeps the snapshot so Skip/Cancel work.
        let (mut app, tx) = LauncherApp::new_with_channel_for_testing(GuiState::Checking, None);
        let ctx = egui::Context::default();
        let snapshot = MockupState::UpdateAvailable.to_state("7.3.3212");
        let GuiState::UpdateAvailable { snapshot, .. } = snapshot else {
            panic!()
        };
        tx.send(ProgressMessage::InstanceRunning {
            snapshot,
            current: "6.1.2403".into(),
        })
        .unwrap();
        app.poll_messages(&ctx);
        assert!(matches!(app.state, GuiState::UpdateAvailable { .. }));
        assert!(
            app.update_blocked,
            "the prompt must be marked blocked while JIPipe runs"
        );
        assert!(
            app.pending_snapshot.is_some(),
            "the snapshot is kept so Skip/Cancel keep working"
        );
        // Rendering the blocked prompt must never arm the auto-update
        // countdown: the countdown would silently start a download.
        render_once(&mut app, &ctx);
        assert!(
            app.countdown_deadline.is_none(),
            "auto-update must not fire while JIPipe runs"
        );
    }

    #[test]
    fn blocked_prompt_shows_the_running_notice() {
        // The blocked prompt must TELL the user why the update is
        // unavailable instead of silently disabling the button.
        let (mut app, tx) = LauncherApp::new_with_channel_for_testing(GuiState::Checking, None);
        let ctx = egui::Context::default();
        let snapshot = MockupState::UpdateAvailable.to_state("7.3.3212");
        let GuiState::UpdateAvailable { snapshot, .. } = snapshot else {
            panic!()
        };
        tx.send(ProgressMessage::InstanceRunning {
            snapshot,
            current: "6.1.2403".into(),
        })
        .unwrap();
        app.poll_messages(&ctx);
        let shapes = render_once(&mut app, &ctx);
        let texts = all_galley_texts(&shapes);
        assert!(
            texts.iter().any(|t| t.contains("currently running")),
            "the blocked prompt must say that {} is running, got: {:?}",
            channel::PRODUCT_NAME,
            texts
        );
    }

    #[test]
    fn countdown_should_arm_requires_an_unblocked_prompt() {
        // The single arming rule: auto-update countdown only when the
        // setting is on, the session has not disarmed it — and no JIPipe
        // process is blocking the update (issue #19).
        assert!(countdown_should_arm(true, true, false));
        assert!(
            !countdown_should_arm(true, true, true),
            "a running JIPipe must block the auto-update countdown"
        );
        assert!(!countdown_should_arm(false, true, false));
        assert!(!countdown_should_arm(true, false, false));
        assert!(!countdown_should_arm(false, false, true));
    }

    #[test]
    fn update_button_enabled_reflects_the_running_block() {
        assert!(
            !update_button_enabled(true),
            "Update must be disabled while JIPipe runs"
        );
        assert!(update_button_enabled(false));
    }

    #[test]
    fn running_check_due_throttles_the_live_recheck() {
        // While blocked, the launcher re-checks "is JIPipe still running?"
        // at a fixed interval (never per frame — the scan costs a syscall
        // storm otherwise), and the very first check runs immediately.
        let t0 = std::time::Instant::now();
        assert!(running_check_due(None, t0), "first check is immediate");
        assert!(
            !running_check_due(Some(t0), t0 + RUNNING_CHECK_INTERVAL - std::time::Duration::from_millis(1)),
            "throttled before the interval elapsed"
        );
        assert!(
            running_check_due(Some(t0), t0 + RUNNING_CHECK_INTERVAL),
            "due once the interval elapsed"
        );
    }

    #[test]
    fn clear_running_block_requires_jipipe_to_have_exited() {
        // The live recovery: the block clears exactly when the prompt is
        // blocked AND no JIPipe process runs anymore.
        assert!(clear_running_block(true, true), "JIPipe exited: unblock");
        assert!(!clear_running_block(true, false), "still running: stay blocked");
        assert!(!clear_running_block(false, false), "not blocked: nothing to clear");
    }

    #[test]
    fn resolve_intent_prefers_explicit_click_over_countdown_expiry() {
        // The countdown may expire in the exact frame the user clicks
        // Cancel/Skip (~16 ms window at the 0 s boundary). The explicit
        // intent must win — the auto-fire only applies when the user
        // clicked nothing.
        assert_eq!(
            resolve_intent(UserIntent::CancelUpdate, true),
            UserIntent::CancelUpdate
        );
        assert_eq!(
            resolve_intent(UserIntent::SkipUpdate, true),
            UserIntent::SkipUpdate
        );
        assert_eq!(
            resolve_intent(UserIntent::None, true),
            UserIntent::StartUpdate
        );
        assert_eq!(resolve_intent(UserIntent::None, false), UserIntent::None);
        assert_eq!(
            resolve_intent(UserIntent::Retry, false),
            UserIntent::Retry
        );
    }

    #[test]
    fn skip_update_clears_the_countdown_and_reports_failure_without_instance() {
        // Skip (even when the launch fails — the plausible reason someone
        // skips) must clear the countdown: a Retry then re-arms a FRESH 5 s
        // window instead of instantly auto-starting the skipped update.
        let (mut app, _tx) = LauncherApp::new_with_channel_for_testing(
            MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)"),
            None,
        );
        app.countdown_deadline =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
        app.config.installed_version = Some("6.0.0 (snapshot 41)".to_string());
        let empty = std::env::temp_dir().join(format!(
            "jipipe-launcher-test-skip-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&empty).unwrap();
        let launched = app.skip_update_in(&empty);
        let _ = std::fs::remove_dir_all(&empty);
        assert!(!launched, "an empty instance dir cannot launch");
        assert!(
            matches!(app.state, GuiState::Error(_)),
            "launch failure must surface as the Error screen"
        );
        assert!(
            app.countdown_deadline.is_none(),
            "leaving the prompt must clear the countdown"
        );
    }

    #[cfg(unix)]
    #[test]
    fn skip_update_success_does_not_invent_an_installed_version() {
        use std::os::unix::fs::PermissionsExt;
        // Success path with a fake executable (a shell script that exits
        // immediately): Skip must persist last_checked but must NOT write a
        // made-up version into installed_version (the blank-version edge).
        //
        // Fully hermetic: the fake install lives in a temp dir (named after
        // the real jaunch executable for this platform) and the config is
        // saved to a temp file via `config_path_override` — the real user
        // instance dir and settings.json are never touched. (An earlier
        // draft of this test used `instance::get_instance_dir()` directly —
        // that deleted the real installed snapshot. Never point tests at the
        // real data dir.)
        let (mut app, _tx) = LauncherApp::new_with_channel_for_testing(
            MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)"),
            None,
        );
        assert!(app.config.installed_version.is_none());

        let dir = std::env::temp_dir().join(format!(
            "jipipe-launcher-test-skip-ok-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(crate::platform::jaunch_executable_name(LaunchMode::Jipipe));
        // The macOS executable name is a nested package path; create the
        // intermediate directories the real install layout has.
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();

        let settings = std::env::temp_dir().join(format!(
            "jipipe-launcher-test-skip-ok-settings-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        app.config_path_override = Some(settings.clone());

        let launched = app.skip_update_in(&dir);
        assert!(launched, "the fake executable must spawn");
        let _ = std::fs::remove_dir_all(&dir);

        let saved = Config::load_from(&settings);
        let _ = std::fs::remove_file(&settings);
        assert!(
            saved.installed_version.is_none(),
            "Skip must not invent an installed version (got {:?})",
            saved.installed_version
        );
        assert!(saved.last_checked.is_some(), "last_checked is stamped");
    }

    #[test]
    fn render_prompt_shows_unknown_for_a_blank_current_version() {
        // Corrupted settings with the instance dir intact can leave the
        // current version blank; the row must not read "… is JIPipe " with a
        // trailing blank.
        let snapshot = api::SnapshotInfo {
            version: "6.0.0 (snapshot 42)".to_string(),
            downloads: Vec::new(),
            release_date: None,
            launcher_version: None,
            changelog_url: None,
        };
        let shapes = render_shapes(
            GuiState::UpdateAvailable {
                snapshot,
                current: String::new(),
            },
            egui::Theme::Light,
        );
        assert!(
            all_text(&shapes)
                .iter()
                .any(|t| {
                    t.contains(&format!(
                        "The current version is {} unknown",
                        channel::PRODUCT_NAME
                    ))
                }),
            "texts: {:?}",
            all_text(&shapes)
        );
    }

    #[test]
    fn probe_render_texts() {
        let ctx = egui::Context::default();
        ctx.set_theme(egui::Theme::Light);
        let brightness = theme::brightness_of(Some(egui::Theme::Light));
        theme::apply(&ctx, brightness);
        let mut app = LauncherApp::new_for_testing(GuiState::Downloading {
            version: "6.0.0-snapshot42".into(),
            downloaded: 512 * 1024 * 1024,
            total: 1024 * 1024 * 1024,
            speed_bps: 15.0 * 1024.0 * 1024.0,
        });
        let shown = app.state.clone();
        let mut input = egui::RawInput::default();
        input.system_theme = Some(egui::Theme::Light);
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(WINDOW_SIZE[0], WINDOW_SIZE[1]),
        ));
        let full = ctx.run(input, |ctx| {
            let _ = egui::CentralPanel::default().show(ctx, |ui| {
                app.draw_body(ui, &shown, brightness);
            });
        });
        for (i, cs) in full.shapes.iter().enumerate() {
            match &cs.shape {
                egui::Shape::Text(t) => eprintln!(
                    "SHAPE{i} TEXT pos={:?} clip={:?} text={:?}",
                    t.pos,
                    cs.clip_rect,
                    t.galley.text()
                ),
                egui::Shape::Rect(r) => {
                    eprintln!("SHAPE{i} RECT fill={:?} rect={:?}", r.fill, r.rect)
                }
                _ => {}
            }
        }
    }

    /// Rect sizes of every drawn icon/logo (a textured mesh quad or a
    /// textured path — egui's Image widget paints rounded textures as
    /// paths) — used to assert icons are drawn at their native sizes, never
    /// scaled.
    fn image_rect_sizes(shapes: &[egui::epaint::ClippedShape]) -> Vec<(f32, f32)> {
        shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                // Icons are drawn via `Painter::image` → a textured quad mesh.
                egui::Shape::Mesh(mesh) if !mesh.vertices.is_empty() => {
                    let r = mesh.calc_bounds();
                    Some((r.width(), r.height()))
                }
                // The Image widget paints rounded textures as paths.
                egui::Shape::Path(p) => {
                    let r = p.visual_bounding_rect();
                    Some((r.width(), r.height()))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn render_prompt_uses_24px_row_icons_and_16px_button_icons() {
        let shapes = render_shapes(
            MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)"),
            egui::Theme::Light,
        );
        let sizes = image_rect_sizes(&shapes);
        // Info rows draw the 24 px set (info, download, search)…
        let rows = sizes.iter().filter(|s| *s == &(24.0, 24.0)).count();
        assert!(rows >= 3, "expected >=3 24px row icons, got {sizes:?}");
        // …and the button row the 16 px set (cancel, skip, update).
        let buttons = sizes.iter().filter(|s| *s == &(16.0, 16.0)).count();
        assert!(buttons >= 3, "expected >=3 16px button icons, got {sizes:?}");
        // Nothing is scaled to an in-between size (the ~352x100 header
        // lockup is the only other legitimate image).
        let logo_w = 100.0 * 1024.0 / 291.0;
        assert!(
            sizes
                .iter()
                .all(|s| *s == (16.0, 16.0)
                    || *s == (24.0, 24.0)
                    || ((s.0 - logo_w).abs() < 0.5 && (s.1 - 100.0).abs() < 0.5)),
            "icons must be drawn 1:1, got {sizes:?}"
        );
    }

    #[test]
    fn render_error_screen_uses_jipipe_buttons() {
        let shapes = render_shapes(
            GuiState::Error("Something went wrong".to_string()),
            egui::Theme::Light,
        );
        // The Retry/Close buttons draw their 16 px icons (reload, close-tab).
        let sizes = image_rect_sizes(&shapes);
        assert!(
            sizes.iter().filter(|s| *s == &(16.0, 16.0)).count() >= 2,
            "both error buttons must carry unscaled 16px icons, got {sizes:?}"
        );
        assert!(all_text(&shapes).iter().any(|t| t == "Retry"));
        assert!(all_text(&shapes).iter().any(|t| t == "Close"));
    }

    #[test]
    fn downloading_progress_bar_pins_to_bottom_with_cancel() {
        let shapes = render_shapes(
            GuiState::Downloading {
                version: "6.0.0-snapshot42".to_string(),
                downloaded: 512 * 1024 * 1024,
                total: 1024 * 1024 * 1024,
                speed_bps: 15.0 * 1024.0 * 1024.0,
            },
            egui::Theme::Light,
        );
        // The periwinkle bar sits at the bottom of the window (above the
        // mode footer), not in the centered content block.
        let bar_bottom = shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if r.fill == theme::LIGHT.progress_fill => {
                    Some(r.rect.max.y)
                }
                _ => None,
            })
            .fold(0.0_f32, f32::max);
        assert!(
            bar_bottom >= WINDOW_SIZE[1] as f32 - 80.0,
            "the progress bar must be pinned near the window bottom (bar bottom: {bar_bottom})"
        );
        assert!(text_section_color(&shapes, "Cancel").is_some());
        assert!(all_text(&shapes).iter().any(|t| t == "50.0%"));
    }

    /// Texture id of the header lockup (the only drawn image ~100 px tall).
    fn logo_texture_id(shapes: &[egui::epaint::ClippedShape]) -> Option<egui::TextureId> {
        shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Mesh(m) if m.calc_bounds().height() >= 90.0 => Some(m.texture_id),
                _ => None,
            })
            .next()
    }

    /// Bounding rect of the header lockup (the only drawn image ~100 px tall).
    fn logo_rect(shapes: &[egui::epaint::ClippedShape]) -> Option<egui::Rect> {
        shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Mesh(m) if m.calc_bounds().height() >= 90.0 => Some(m.calc_bounds()),
                _ => None,
            })
            .next()
    }

    #[test]
    fn header_draws_only_the_bundled_lockup() {
        let shapes = render_shapes(GuiState::Checking, egui::Theme::Light);
        // The bundled lockup carries the wordmark — the code must NOT retype
        // it (a self-drawn "JIPipe" label next to the mark was exactly the
        // fake lockup this replaces).
        assert!(
            !all_text(&shapes).iter().any(|t| t == "JIPipe"),
            "the header must not draw the wordmark as text (texts: {:?})",
            all_text(&shapes)
        );
        // The lockup is drawn at its native aspect (1024x291 light asset) at
        // a 100 px height — not squeezed into a square.
        let logo = logo_rect(&shapes).expect("the header lockup must render");
        let expected_w = 100.0 * 1024.0 / 291.0;
        assert!(
            (logo.height() - 100.0).abs() < 0.5
                && (logo.width() - expected_w).abs() < 0.5,
            "the lockup must be drawn ~{expected_w:.1}x100 (got {logo:?})"
        );
        // Horizontally centered in the window (user feedback), with the
        // defined top padding below the panel margin.
        let center = logo.center().x;
        assert!(
            (center - WINDOW_SIZE[0] / 2.0).abs() < 0.5,
            "the lockup must be centered (center x: {center})"
        );
        assert!(
            (logo.min.y - (8.0 + HEADER_TOP_PADDING)).abs() < 0.5,
            "the lockup must sit HEADER_TOP_PADDING below the top margin (min y: {})",
            logo.min.y
        );
    }

    #[test]
    fn header_logo_texture_switches_with_theme() {
        let light = logo_texture_id(&render_shapes(GuiState::Checking, egui::Theme::Light));
        let dark = logo_texture_id(&render_shapes(GuiState::Checking, egui::Theme::Dark));
        // The light and dark renditions are distinct assets.
        assert!(light.is_some() && dark.is_some(), "both tones must render the lockup");
        assert_ne!(light, dark, "dark theme must use the dark lockup rendition");
    }

    #[test]
    fn changelog_link_sits_tight_after_the_label() {
        let shapes = render_shapes(
            MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)"),
            egui::Theme::Light,
        );
        // The label must not carry a trailing space (it stacked with the
        // widget spacing into a visible padding gap before "here").
        assert!(
            !all_text(&shapes).iter().any(|t| t.ends_with("update ")),
            "the changelog label must not end with a space (texts: {:?})",
            all_text(&shapes)
        );
        // And the word gap to the link stays a normal space width (≤ 8 px).
        let label_end = shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Text(t) if t.galley.text() == "Read more about the update" => {
                    Some(t.pos.x + t.galley.rect.width())
                }
                _ => None,
            })
            .next()
            .expect("changelog label must render");
        let here_start = shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Text(t) if t.galley.text() == "here" => Some(t.pos.x),
                _ => None,
            })
            .next()
            .expect("'here' link must render");
        let gap = here_start - label_end;
        assert!(
            (0.0..=8.0).contains(&gap),
            "the gap between the label and 'here' must be a word space, got {gap:.1}px"
        );
    }

    #[test]
    fn drawn_images_are_pixel_aligned() {
        // Fractional-position meshes are LINEAR-sampled and smear (the
        // "weird antialiasing" the user flagged on button icons); every
        // hand-drawn image must sit on whole pixels.
        for shapes in [
            render_shapes(
                MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)"),
                egui::Theme::Light,
            ),
            render_shapes(GuiState::Checking, egui::Theme::Light),
        ] {
            let images: Vec<egui::Rect> = shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::Shape::Mesh(m) if !m.vertices.is_empty() => Some(m.calc_bounds()),
                    _ => None,
                })
                .collect();
            assert!(!images.is_empty(), "images must render");
            for r in &images {
                assert!(
                    r.min.x.fract().abs() < 1e-3
                        && r.min.y.fract().abs() < 1e-3,
                    "image drawn at fractional position {r:?} — snap it to the pixel grid"
                );
            }
        }
    }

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
            let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        }

        let n = wakeups.load(std::sync::atomic::Ordering::SeqCst);
        assert!(
            n >= 5,
            "each message must wake the event loop again after a pass (wakeups: {} of 5)",
            n
        );
    }

    #[test]
    fn launch_after_rearms_event_loop_wakeup_after_settle_pass() {
        // Regression for "Launcher says 'Launching...' forever until an
        // input event": the request_repaint_after(1.5 s) made when
        // UpToDate arrives lands in a pass where egui already owes a
        // delay-0 settle repaint (the worker message's wake-up), so egui
        // absorbs it WITHOUT arming a timer; the settle pass then resets
        // the pending delay to none. Unless the launch delay is re-armed
        // every pass, the event loop sleeps with no timer and the
        // auto-launch only fires on the next input event (mouse move).
        let ctx = egui::Context::default();

        // Delayed wake-ups (delay > 0) are the ones that give a sleeping
        // event loop a future timer; delay-0 wake-ups (message wakes,
        // settle repaints) never keep the loop alive by themselves.
        let delayed_wakeups = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let all_delays =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::<std::time::Duration>::new()));
        {
            let delayed_wakeups = delayed_wakeups.clone();
            let all_delays = all_delays.clone();
            ctx.set_request_repaint_callback(move |info| {
                all_delays.lock().unwrap().push(info.delay);
                if info.delay > std::time::Duration::ZERO {
                    delayed_wakeups.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            });
        }

        let (mut app, tx) = LauncherApp::new_with_channel_for_testing(GuiState::Checking, None);

        // The worker reports up-to-date: poll_messages sets launch_after
        // and asks for a delayed repaint — inside the settle-race pass.
        send_progress(&tx, &ctx, ProgressMessage::UpToDate("6.0.0".into()));

        // Model the eframe loop: every delay-0 wake-up a pass produces
        // (egui's settle repaints, including the one a per-message
        // request_repaint owes) runs one more pass; when a pass produces
        // none, the loop goes to sleep armed only with the timer the last
        // pass requested. The launch delay must survive this drain.
        for _ in 0..10 {
            let slice_start = all_delays.lock().unwrap().len();
            let _ = ctx.run(egui::RawInput::default(), |c| {
                app.poll_messages(c);
                app.arm_timed_wakeups(c);
            });
            let fired_this_pass = all_delays.lock().unwrap()[slice_start..].to_vec();
            let settle_promised = fired_this_pass.iter().any(|d| *d == std::time::Duration::ZERO);
            if !settle_promised {
                break;
            }
        }

        let n = delayed_wakeups.load(std::sync::atomic::Ordering::SeqCst);
        assert!(
            n >= 1,
            "after the settle pass the loop must hold a timer for the \
             launch delay (delayed wake-ups: {n})"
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

    // ---------------------------------------------------------------------
    // Render tests: prove the UI actually paints with JIPipe colors, not
    // egui's defaults. `draw_body` is exercised headlessly through
    // `Context::run`, whose `FullOutput.shapes` carry the painted colors.
    // ---------------------------------------------------------------------

    /// Render one frame of the app's current state (test harness): the same
    /// draw path the real window uses, at the launcher's fixed window size.
    /// Unlike [`Self::render_shapes`] this drives an EXISTING app, so
    /// message-driven fields (update block, countdown) participate.
    fn render_once(
        app: &mut LauncherApp,
        ctx: &egui::Context,
    ) -> Vec<egui::epaint::ClippedShape> {
        let brightness = theme::Brightness::Light;
        theme::apply(ctx, brightness);
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(WINDOW_SIZE[0], WINDOW_SIZE[1]),
        ));
        ctx.run(input, |ctx| {
            let state = app.state.clone();
            let _ = egui::CentralPanel::default().show(ctx, |ui| {
                app.draw_body(ui, &state, brightness)
            });
        })
        .shapes
    }

    /// Every galley text drawn in `shapes` (test harness for content
    /// assertions on the rendered screen).
    fn all_galley_texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
        shapes
            .iter()
            .filter_map(|cs| {
                if let egui::Shape::Text(t) = &cs.shape {
                    Some(t.galley.text().to_string())
                } else {
                    None
                }
            })
            .collect()
    }

    fn render_shapes(state: GuiState, system_theme: egui::Theme) -> Vec<egui::epaint::ClippedShape> {
        let ctx = egui::Context::default();
        // `Context` keeps separate light/dark style buckets; pin the active
        // bucket to the requested theme so `theme::apply` lands there (in the
        // real app eframe already tracks the system theme this way).
        ctx.set_theme(system_theme);
        let brightness = theme::brightness_of(Some(system_theme));
        theme::apply(&ctx, brightness);
        let mut app = LauncherApp::new_for_testing(state.clone());
        let shown = state.clone();
        let mut input = egui::RawInput::default();
        input.system_theme = Some(system_theme);
        // Match the launcher's fixed window size so the centered widgets are
        // within the visible area (mirrors the real window).
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(WINDOW_SIZE[0], WINDOW_SIZE[1]),
        ));
        let full = ctx.run(input, |ctx| {
            let _ = egui::CentralPanel::default().show(ctx, |ui| {
                app.draw_body(ui, &shown, brightness)
            });
        });
        full.shapes
    }

    /// Color of the first text section whose galley text contains `needle`.
    fn text_section_color(shapes: &[egui::epaint::ClippedShape], needle: &str) -> Option<egui::Color32> {
        for cs in shapes {
            if let egui::Shape::Text(t) = &cs.shape {
                if t.galley.text().contains(needle) {
                    return t.galley.job.sections.first().map(|s| s.format.color);
                }
            }
        }
        None
    }

    /// Font size of the first text section whose galley text is exactly `text`.
    fn text_section_font_size(shapes: &[egui::epaint::ClippedShape], text: &str) -> Option<f32> {
        for cs in shapes {
            if let egui::Shape::Text(t) = &cs.shape {
                if t.galley.text() == text {
                    return t.galley.job.sections.first().map(|s| s.format.font_id.size);
                }
            }
        }
        None
    }

    fn rect_fills(shapes: &[egui::epaint::ClippedShape]) -> Vec<egui::Color32> {
        shapes
            .iter()
            .filter_map(|cs| {
                if let egui::Shape::Rect(r) = &cs.shape {
                    Some(r.fill)
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn render_error_state_uses_jipipe_danger() {
        let shapes = render_shapes(
            GuiState::Error("Something went wrong".to_string()),
            egui::Theme::Light,
        );
        // The "Error" heading uses JIPipe's danger color, not egui's stock red.
        assert_eq!(
            text_section_color(&shapes, "Error"),
            Some(theme::LIGHT.danger),
            "the 'Error' heading must use the JIPipe danger color"
        );
        // No mode footer: the launcher ships compile-time-switched variants
        // (work item #3), so a runtime "Mode: …" label makes no sense.
        assert!(
            text_section_color(&shapes, "Mode: JIPipe").is_none()
                && text_section_color(&shapes, "Mode: ImageJ/Fiji").is_none(),
            "the mode footer must be gone"
        );
    }

    #[test]
    fn render_downloading_state_paints_progress_bar_with_primary() {
        let shapes = render_shapes(
            GuiState::Downloading {
                version: "6.0.0-snapshot1".to_string(),
                downloaded: 5,
                total: 10,
                speed_bps: 0.0,
            },
            egui::Theme::Light,
        );
        let fills = rect_fills(&shapes);
        assert!(
            fills.contains(&theme::LIGHT.progress_fill),
            "the progress bar must be filled with the JIPipe primary color (painted fills: {fills:?})"
        );
        assert!(
            fills.contains(&theme::LIGHT.extreme_bg),
            "the progress bar track must use the JIPipe extreme bg color (painted fills: {fills:?})"
        );
    }

    #[test]
    fn render_updating_launcher_paints_progress_bar() {
        let shapes = render_shapes(
            GuiState::UpdatingLauncher {
                version: "0.2.0".to_string(),
                downloaded: 5,
                total: 10,
                speed_bps: 0.0,
            },
            egui::Theme::Light,
        );
        let fills = rect_fills(&shapes);
        assert!(
            fills.contains(&theme::LIGHT.progress_fill),
            "the progress bar must be filled with the JIPipe primary color (painted fills: {fills:?})"
        );
        assert!(
            fills.contains(&theme::LIGHT.extreme_bg),
            "the progress bar track must use the JIPipe extreme bg color (painted fills: {fills:?})"
        );
        // The heading names the product and the launcher target version.
        assert!(
            text_section_color(&shapes, &format!("Updating {} to", channel::PRODUCT_NAME)).is_some(),
            "the heading must read 'Updating {} to …' (texts: {:?})",
            channel::PRODUCT_NAME,
            all_text(&shapes)
        );
    }

    #[test]
    fn render_update_failed_shows_danger_heading() {
        let shapes = render_shapes(
            GuiState::UpdateFailed("checksum mismatch".to_string()),
            egui::Theme::Light,
        );
        // The heading uses JIPipe's danger color, not egui's stock red.
        let heading = format!("{} update failed", channel::PRODUCT_NAME);
        assert_eq!(
            text_section_color(&shapes, &heading),
            Some(theme::LIGHT.danger),
            "the '{heading}' heading must use the JIPipe danger color"
        );
        // The muted note tells the user the JIPipe flow continues.
        assert!(
            text_section_color(&shapes, "Continuing with JIPipe").is_some(),
            "the 'Continuing with' note must be present (texts: {:?})",
            all_text(&shapes)
        );
    }

    #[test]
    fn render_follows_dark_system_theme() {
        let shapes = render_shapes(
            GuiState::Downloading {
                version: "6.0.0-snapshot1".to_string(),
                downloaded: 5,
                total: 10,
                speed_bps: 0.0,
            },
            egui::Theme::Dark,
        );
        let fills = rect_fills(&shapes);
        // Same brand periwinkle fill in both styles…
        assert!(fills.contains(&theme::DARK.progress_fill));
        // …but the dark track color.
        assert!(fills.contains(&theme::DARK.extreme_bg));
    }

    // ---------------------------------------------------------------------
    // Mockup mode tests: state mapping, deterministic preview data, theme
    // selection, and a headless render of the control strip + body.
    // ---------------------------------------------------------------------

    #[test]
    fn mockup_state_maps_round_trip() {
        for s in MockupState::ALL {
            let state = s.to_state("6.0.0-snapshot42");
            assert_eq!(
                MockupState::from_state(&state),
                s,
                "to_state/from_state must round-trip for {s:?}"
            );
        }
    }

    #[test]
    fn mockup_state_labels_are_unique() {
        let mut labels: Vec<String> = MockupState::ALL.iter().map(|s| s.label()).collect();
        let total = labels.len();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), total, "each mockup state needs a distinct label");
        assert_eq!(MockupState::ALL.len(), 10);
        assert!(MockupState::ALL.contains(&MockupState::UpdateAvailable));
    }

    #[test]
    fn mockup_download_state_is_a_deterministic_partial_progress() {
        let d = MockupState::Downloading.to_state("6.0.0-snapshot42");
        let GuiState::Downloading {
            version,
            downloaded,
            total,
            speed_bps,
        } = d
        else {
            panic!("expected Downloading state");
        };
        assert_eq!(version, "6.0.0-snapshot42");
        assert!(total > 0 && downloaded > 0 && downloaded < total, "partial progress");
        assert!(speed_bps > 0.0, "a speed makes the ETA line render");
    }

    #[test]
    fn mockup_error_state_uses_the_realistic_offline_message() {
        let e = MockupState::Error.to_state("6.0.0-snapshot42");
        let GuiState::Error(msg) = e else {
            panic!("expected Error state");
        };
        assert!(msg.contains("internet connection"), "message: {msg}");
    }

    #[test]
    fn mockup_theme_selection_overrides_system_theme() {
        let mut app = LauncherApp::new_for_testing(GuiState::Checking);
        app.mockup = true;

        app.mockup_theme = MockupTheme::Light;
        assert_eq!(
            app.effective_brightness(Some(egui::Theme::Dark)),
            theme::Brightness::Light,
            "an explicit Light selection must override a dark system theme"
        );

        app.mockup_theme = MockupTheme::Dark;
        assert_eq!(
            app.effective_brightness(Some(egui::Theme::Light)),
            theme::Brightness::Dark,
            "an explicit Dark selection must override a light system theme"
        );

        app.mockup_theme = MockupTheme::FollowSystem;
        assert_eq!(
            app.effective_brightness(Some(egui::Theme::Dark)),
            theme::Brightness::Dark
        );
        assert_eq!(
            app.effective_brightness(None),
            theme::Brightness::Light,
            "unknown system theme defaults to light"
        );

        // Outside mockup mode the system theme always wins.
        app.mockup = false;
        assert_eq!(
            app.effective_brightness(Some(egui::Theme::Dark)),
            theme::Brightness::Dark
        );
    }

    /// Render mockup mode (control strip + body) headlessly and return the
    /// painted shapes. Exercises the same production `render_mockup` path
    /// that `update` uses in mockup mode.
    fn render_mockup_shapes(
        state: MockupState,
        theme_choice: MockupTheme,
        system_theme: egui::Theme,
    ) -> Vec<egui::epaint::ClippedShape> {
        let ctx = egui::Context::default();
        ctx.set_theme(system_theme);
        let mut app = LauncherApp::new_for_testing(state.to_state("6.0.0-snapshot42"));
        app.mockup = true;
        app.mockup_selected = state;
        app.mockup_theme = theme_choice;
        theme::apply(&ctx, app.effective_brightness(Some(system_theme)));
        let mut input = egui::RawInput::default();
        input.system_theme = Some(system_theme);
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(MOCKUP_WINDOW_SIZE[0], MOCKUP_WINDOW_SIZE[1]),
        ));
        let full = ctx.run(input, |ctx| {
            app.render_mockup(ctx);
        });
        full.shapes
    }


    #[test]
    fn render_mockup_shows_control_strip_and_selected_state() {
        let shapes = render_mockup_shapes(
            MockupState::Downloading,
            MockupTheme::Light,
            egui::Theme::Light,
        );
        // All seven state labels are available in the control strip…
        for s in MockupState::ALL {
            let label = s.label();
            assert!(
                text_section_color(&shapes, &label).is_some(),
                "control strip must offer the state '{label}' (labels: {:?})",
                all_text(&shapes)
            );
        }
        // …and the selected state's body content is rendered.
        assert!(text_section_color(&shapes, "Downloading JIPipe").is_some());
        assert!(text_section_color(&shapes, "Cancel").is_some());
    }

    #[test]
    fn render_mockup_dark_selection_paints_dark_palette() {
        // System theme is light, but the mockup controls force Dark.
        let shapes = render_mockup_shapes(
            MockupState::Downloading,
            MockupTheme::Dark,
            egui::Theme::Light,
        );
        let fills = rect_fills(&shapes);
        assert!(
            fills.contains(&theme::DARK.extreme_bg),
            "dark selection must paint the dark progress-bar track (fills: {fills:?})"
        );
    }

    fn all_text(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
        shapes
            .iter()
            .filter_map(|cs| {
                if let egui::Shape::Text(t) = &cs.shape {
                    Some(t.galley.text().to_string())
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn render_chrome_uses_heading_sizes() {
        let shapes = render_shapes(GuiState::Checking, egui::Theme::Light);
        let checking = format!(
            "Checking for the latest {} build...",
            channel::PRODUCT_NAME
        );
        assert_eq!(
            text_section_font_size(&shapes, &checking),
            Some(theme::FONT_HUGE),
            "state headings must use JIPipe's huge (16pt) font size"
        );
    }

    #[test]
    fn update_failed_state_is_replaced_by_jipipe_flow() {
        let (mut app, tx) = LauncherApp::new_with_channel_for_testing(GuiState::Checking, None);
        let ctx = egui::Context::default();
        tx.send(ProgressMessage::UpdateFailed("checksum mismatch".into()))
            .unwrap();
        app.poll_messages(&ctx);
        assert!(matches!(app.state, GuiState::UpdateFailed(_)));
        // The JIPipe flow's first message (any of UpToDate/Downloading/OfflineMode)
        // replaces the failure screen:
        tx.send(ProgressMessage::UpToDate("6.0.0 (snapshot 1)".into()))
            .unwrap();
        app.poll_messages(&ctx);
        assert!(matches!(app.state, GuiState::UpToDate(_)));
    }

    /// M5: a panic inside the self-update check block must surface as the
    /// transient UpdateFailed screen and must NOT propagate — the worker
    /// continues the JIPipe flow after the guard returns.
    #[test]
    fn guarded_self_update_panic_yields_update_failed_and_continues() {
        let (tx, rx) = mpsc::channel();
        let ctx = egui::Context::default();

        // The closure panics — exactly what a bug in the update code would
        // do. If the guard let the panic propagate, this test would panic
        // and fail right here.
        run_self_update_check_guarded(&tx, &ctx, |_, _| panic!("boom inside self-update"));

        // The UI state machine must show the transient internal-error screen.
        let (mut app, _tx2) = LauncherApp::new_with_channel_for_testing(GuiState::Checking, None);
        app.rx = rx;
        app.poll_messages(&ctx);
        assert!(
            matches!(&app.state, GuiState::UpdateFailed(m) if *m == format!("{} update failed: internal error", channel::PRODUCT_NAME)),
            "the panic must be shown on the UpdateFailed screen, got: {:?}",
            app.state
        );

        // A non-panicking block passes through silently (no message).
        let (tx3, rx3) = mpsc::channel();
        run_self_update_check_guarded(&tx3, &ctx, |_, _| {});
        assert!(rx3.try_recv().is_err(), "no message for a clean block");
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
