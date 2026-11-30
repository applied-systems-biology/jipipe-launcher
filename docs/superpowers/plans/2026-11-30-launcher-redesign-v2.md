# Launcher Redesign v2 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the launcher's silent JIPipe auto-update with a JIPipe-styled "A new update is available" prompt (cancellable 5 s countdown, auto-update checkbox, changelog-link prep), restyled around the figcraft-library-jipipe design language.

**Architecture:** Shared window chrome (logo + wordmark header, mode footer) rendered for every state; a new `UpdateAvailable` GUI state shown instead of silently downloading (first-run still auto-installs); the download phase is extracted from the check worker into `spawn_download_worker` so the GUI can start it on demand. Small JIPipe widgets (primary/secondary button, checkbox, painted icons) live in a new `src/widgets.rs`; palette additions live in `src/theme.rs`.

**Tech Stack:** Rust, egui/eframe 0.31 (painted widgets, no new crates), serde.

**Spec:** `docs/superpowers/specs/2026-11-30-launcher-redesign-v2-design.md`

## Global Constraints

- No new dependencies (icons/checkbox/button are painted with egui primitives).
- Window grows to a fixed, non-resizable **520×420** (`WINDOW_SIZE`); mockup window 520×464. Window title stays "JIPipe Launcher".
- `auto_update` defaults to **true** when the config key is absent (existing installs keep auto-updating).
- Countdown is **5 seconds**, only while the checkbox is on and not session-disarmed; disarmed for the session after a download cancel.
- The launcher **self-update flow is untouched** (silent, panic-guarded, transient `UpdateFailed`, pending-flag recovery; #1 spec stays binding).
- First run (no instance installed) never prompts — auto-installs as today.
- Exact copy: heading `"A new update is available"`; rows `"The current version is JIPipe {v}"`, `"You can update to JIPipe {v}"`, `"Read more about the update "` + hyperlink `"here"`; checkbox `"Automatically update JIPipe"`; button labels `"Cancel"`, `"Skip"`, `"Update (Ns)"` (e.g. `Update (5s)`). "JIPipe" comes from `theme::PRODUCT_NAME` everywhere.
- Design tokens: window `#ebecf0`/`#26282b`; secondary button white/`#1a1b1d` + `border/default` stroke; primary button fill `#c4d6fb`/`#212837`, text black/white, border in fill color, hover/pressed = `darker()` (×0.7); link `#67a5e0`/`#3459a3`; radius 5; fonts 16/12/11 (+ wordmark 30).

## Review Focus

1. **Old config files without `auto_update`** must deserialize to `true` (auto-update preserved until opt-out) — pinned by `config_without_auto_update_key_defaults_to_true` (Task 3).
2. **Cancelled download must not re-arm the countdown** (no auto-restart loop) — pinned by `cancelled_download_returns_to_prompt_without_countdown` (Task 7).
3. **CMS responses without `changelogUrl`** must keep parsing and hide the changelog row — pinned by `test_changelog_url_absent` (Task 2) + `render_prompt_hides_changelog_row_without_url` (Task 6).
4. **First run must never prompt** — pinned by `should_prompt_update_truth_table` (Task 7).
5. **Self-update regression guard** — `guarded_self_update_panic_yields_update_failed_and_continues` and `render_update_failed_shows_danger_heading` must keep passing unchanged (Tasks 5–7 run the full suite).

---

### Task 1: Design-language extensions in `theme.rs`

**Files:**
- Modify: `src/theme.rs`

**Interfaces:**
- Produces (used by Tasks 4–6):
  - `pub const PRODUCT_NAME: &str = "JIPipe";`
  - `pub const PRODUCT_VARIANT: Option<&str> = None;`
  - `pub const FONT_WORDMARK: f32 = 30.0;`
  - `Palette` gains fields: `primary_fill: Color32`, `primary_text: Color32`, `brand_blue: Color32`
  - `pub fn darker(color: Color32) -> Color32` — Java `Color.darker()` (each channel `((v as f32 * 0.7).trunc()) as u8`)

- [ ] **Step 1: Write the failing tests** in `theme.rs` tests module

```rust
#[test]
fn darker_matches_java_color_darker() {
    // LIGHT primary #c4d6fb → #8995af ; DARK primary #212837 → #171c26
    assert_eq!(darker(Color32::from_rgb(0xC4, 0xD6, 0xFB)), Color32::from_rgb(0x89, 0x95, 0xAF));
    assert_eq!(darker(Color32::from_rgb(0x21, 0x28, 0x37)), Color32::from_rgb(0x17, 0x1C, 0x26));
    assert_eq!(darker(Color32::BLACK), Color32::BLACK);
}

#[test]
fn palettes_carry_primary_and_brand_tokens() {
    // figcraft-library-jipipe: parameter-action/highlighted, text by luminance, brand/blue
    assert_eq!(LIGHT.primary_fill, Color32::from_rgb(0xC4, 0xD6, 0xFB));
    assert_eq!(LIGHT.primary_text, Color32::BLACK);
    assert_eq!(DARK.primary_fill, Color32::from_rgb(0x21, 0x28, 0x37));
    assert_eq!(DARK.primary_text, Color32::WHITE);
    assert_eq!(LIGHT.brand_blue, Color32::from_rgb(0x65, 0xA4, 0xE3));
    assert_eq!(DARK.brand_blue, LIGHT.brand_blue);
}
```

Also extend the existing `light_palette_matches_jipipe_light_defaults` / `dark_palette_matches_shipped_jipipe_dark_json` assertions with the three new fields.

- [ ] **Step 2: Run** `cargo test --quiet theme::` — expect FAIL (missing fields/const/fn)
- [ ] **Step 3: Implement** — add the three `Palette` fields with the values above (update both palette consts and every palette-literal in tests), `PRODUCT_NAME`/`PRODUCT_VARIANT`/`FONT_WORDMARK` consts, and `darker()`.
- [ ] **Step 4: Run** `cargo test --quiet` — expect PASS (all 101+ tests)
- [ ] **Step 5: Commit** `git add src/theme.rs && git commit -m "Add primary/brand tokens, darker(), product-name consts to theme"`

### Task 2: `changelogUrl` API field

**Files:**
- Modify: `src/api.rs`

**Interfaces:**
- Produces: `ReleaseData.changelog_url: Option<String>` (serde `"changelogUrl"`, `default`), surfaced as `SnapshotInfo.changelog_url: Option<String>` by `normalize`.

- [ ] **Step 1: Write the failing tests** in `api.rs` tests module

```rust
#[test]
fn test_changelog_url_parses_when_present() {
    let json = r#"{"data": {"version": "6.0.0", "changelogUrl": "https://jipipe.hki-jena.de/changes/6.1.0"}}"#;
    let resp: ApiResponse = serde_json::from_str(json).unwrap();
    assert_eq!(resp.data.unwrap().changelog_url.as_deref(), Some("https://jipipe.hki-jena.de/changes/6.1.0"));
}

#[test]
fn test_changelog_url_absent_keeps_parsing() {
    // Old CMS responses have no changelogUrl at all.
    let json = r#"{"data": {"version": "6.0.0"}}"#;
    let resp: ApiResponse = serde_json::from_str(json).unwrap();
    assert!(resp.data.unwrap().changelog_url.is_none());
}

#[test]
fn normalize_surfaces_changelog_url() {
    let info = normalize(ReleaseData {
        version: Some("6.0.0".into()),
        changelog_url: Some("https://example.com/changes".into()),
        ..Default::default()
    });
    assert_eq!(info.changelog_url.as_deref(), Some("https://example.com/changes"));
}
```

(`ReleaseData` needs `#[derive(Default)]` — all fields are `Option` — or construct it fully in the test.)

- [ ] **Step 2: Run** `cargo test --quiet api::` — expect FAIL
- [ ] **Step 3: Implement** the field on `ReleaseData` and `SnapshotInfo`, set it in `normalize` (move `data.changelog_url` through).
- [ ] **Step 4: Run** `cargo test --quiet` — PASS
- [ ] **Step 5: Commit** `git commit -am "Add optional changelogUrl to the snapshot API (prep for #3)"`

### Task 3: `auto_update` config flag

**Files:**
- Modify: `src/config.rs`

**Interfaces:**
- Produces: `Config.auto_update: bool`, `#[serde(default = "default_auto_update")]` with `fn default_auto_update() -> bool { true }`; `Config::default()` sets it `true`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn config_without_auto_update_key_defaults_to_true() {
    // Files written by 2.1.1 have no such key: auto-update must stay on.
    let config: Config = serde_json::from_str(r#"{"api_base_url":"https://jipipe.hki-jena.de"}"#).unwrap();
    assert!(config.auto_update);
}

#[test]
fn auto_update_false_round_trips() {
    let mut config = Config::default();
    config.auto_update = false;
    let json = serde_json::to_string(&config).unwrap();
    assert!(!serde_json::from_str::<Config>(&json).unwrap().auto_update);
}
```

- [ ] **Step 2: Run** `cargo test --quiet config::` — FAIL
- [ ] **Step 3: Implement** the field + default fn; add it to `Default`.
- [ ] **Step 4: Run** `cargo test --quiet` — PASS
- [ ] **Step 5: Commit** `git commit -am "Add auto_update config flag (default on)"`

### Task 4: JIPipe widgets (`src/widgets.rs`)

**Files:**
- Create: `src/widgets.rs`
- Modify: `src/main.rs` (add `mod widgets;`)

**Interfaces:**
- Consumes: `theme::{Palette, Brightness, BUTTON_CORNER_RADIUS, darker}`.
- Produces (used by Task 5–6):
  - `pub enum Icon { Info, DownloadCircle, Search, Close, Gear }` with `pub fn paint(self, painter: &egui::Painter, rect: egui::Rect, color: egui::Color32)` — stroke-based line art (1.5 px): `Info` = circle + dot + stem; `DownloadCircle` = circle + down arrow; `Search` = magnifier (circle + handle); `Close` = two crossed lines; `Gear` = circle + 8 radial stubs + center dot.
  - `pub enum ButtonStyle { Secondary, Primary }`
  - `pub fn button(ui: &mut egui::Ui, icon: Option<Icon>, label: &str, style: ButtonStyle) -> egui::Response` — height 26, horizontal padding 12, icon 13 px + 6 gap, corner radius `BUTTON_CORNER_RADIUS`; Secondary: fill `palette.button_background`, stroke `palette.border`, text `palette.text`, icon `palette.muted`; Primary: fill `palette.primary_fill`, stroke same color, text `palette.primary_text`, icon `primary_text`; hover/active fill = `darker(fill)`.
  - `pub fn checkbox(ui: &mut egui::Ui, checked: &mut bool, label: &str) -> egui::Response` — 16 px box, radius 4; checked: fill `palette.brand_blue`, white 2 px check mark; unchecked: `palette.panel_background` fill + `palette.border` stroke; label in body style `palette.text`; the whole row (box + label) is one click target toggling `checked`. Do NOT use `egui::CheckBox` — in egui 0.31 it ignores `selection.bg_fill` when checked (verified: `widgets/checkbox.rs` uses plain `style.interact`).

- [ ] **Step 1: Write the failing tests** (in `widgets.rs` `#[cfg(test)]`, headless render via `Context::run` like `gui.rs`'s harness)

```rust
fn widget_shapes(brightness: theme::Brightness, draw: impl FnOnce(&mut egui::Ui)) -> Vec<egui::epaint::ClippedShape> {
    let ctx = egui::Context::default();
    theme::apply(&ctx, brightness);
    let mut input = egui::RawInput::default();
    input.screen_rect = Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0)));
    ctx.run(input, |ctx| { egui::CentralPanel::default().show(ctx, |ui| draw(ui)); }).shapes
}

fn rect_fills(shapes: &[egui::epaint::ClippedShape]) -> Vec<egui::Color32> { /* same helper as gui.rs tests */ }
fn all_text(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> { /* same helper as gui.rs tests */ }

#[test]
fn primary_button_paints_highlighted_fill() {
    let shapes = widget_shapes(theme::Brightness::Light, |ui| {
        button(ui, Some(Icon::DownloadCircle), "Update (5s)", ButtonStyle::Primary);
    });
    let p = theme::LIGHT;
    assert!(rect_fills(&shapes).contains(&p.primary_fill), "primary fill missing in {fills:?}", fills = rect_fills(&shapes));
    assert!(all_text(&shapes).iter().any(|t| t.contains("Update (5s)")));
}

#[test]
fn secondary_button_paints_white_fill_and_border() {
    let shapes = widget_shapes(theme::Brightness::Light, |ui| {
        button(ui, Some(Icon::Close), "Cancel", ButtonStyle::Secondary);
    });
    assert!(rect_fills(&shapes).contains(&theme::LIGHT.button_background));
    assert!(all_text(&shapes).iter().any(|t| t.contains("Cancel")));
}

#[test]
fn checked_checkbox_paints_brand_blue_with_white_check() {
    let mut checked = true;
    let shapes = widget_shapes(theme::Brightness::Light, |ui| {
        checkbox(ui, &mut checked, "Automatically update JIPipe");
    });
    assert!(rect_fills(&shapes).contains(&theme::LIGHT.brand_blue), "checked box must be brand blue");
    assert!(all_text(&shapes).iter().any(|t| t.contains("Automatically update JIPipe")));
}

#[test]
fn checkbox_click_toggles() {
    use std::cell::RefCell;
    use std::rc::Rc;

    let ctx = egui::Context::default();
    theme::apply(&ctx, theme::Brightness::Light);
    let mut checked = false;
    let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
    let rect_cell = Rc::new(RefCell::new(egui::Rect::NOTHING));
    let rc = rect_cell.clone();

    // Pass 1: place the widget at the panel's top-left and record its rect
    // (`Context::run`'s closure returns (), so capture through a RefCell).
    let mut input = egui::RawInput::default();
    input.screen_rect = Some(screen);
    ctx.run(input, move |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            *rc.borrow_mut() = checkbox(ui, &mut checked, "Automatically update JIPipe").rect;
        });
    });
    let rect = rect_cell.borrow().to_owned();
    assert!(!checked);

    // Passes 2+3: press and release inside the widget → click → toggle.
    let press = egui::RawInput {
        screen_rect: Some(screen),
        events: vec![egui::Event::PointerButton {
            pos: rect.center(),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        }],
        ..Default::default()
    };
    ctx.run(press.clone(), move |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            checkbox(ui, &mut checked, "Automatically update JIPipe");
        });
    });
    let release = egui::RawInput {
        screen_rect: Some(screen),
        events: vec![egui::Event::PointerButton {
            pos: rect.center(),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }],
        ..Default::default()
    };
    ctx.run(release, move |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            checkbox(ui, &mut checked, "Automatically update JIPipe");
        });
    });
    assert!(checked, "clicking the checkbox must toggle it");
}
```

(The widget renders at the CentralPanel's top-left in these passes, so `rect` is deterministic; `RawInput` is `Clone`.) If synthesizing the press/release pair proves flaky in practice, fall back to testing the toggle through the returned response's `clicked()` with `ctx.run` — but try the click first.

- [ ] **Step 2: Run** `cargo test --quiet widgets::` — FAIL (module missing)
- [ ] **Step 3: Implement** `src/widgets.rs` per the Interfaces block.
- [ ] **Step 4: Run** `cargo test --quiet` — PASS
- [ ] **Step 5: Commit** `git add src/widgets.rs src/main.rs && git commit -m "Add JIPipe-styled button, checkbox and painted icons"`

### Task 5: Shared chrome (header/footer) + window resize

**Files:**
- Modify: `src/gui.rs`, `src/main.rs`

**Interfaces:**
- Consumes: `theme::{PRODUCT_NAME, PRODUCT_VARIANT, FONT_WORDMARK}`, `widgets` (not yet in body states), `theme::load_logo`.
- Produces (used by Task 6):
  - `pub const WINDOW_SIZE: [f32; 2] = [520.0, 420.0];` (`MOCKUP_WINDOW_SIZE` becomes `[520.0, 464.0]` = WINDOW_SIZE + strip 44)
  - `fn draw_header(ui: &mut egui::Ui, logo: &Option<TextureHandle>)` — horizontal: 48 px logo, then a vertical: "JIPipe" wordmark (proportional `FONT_WORDMARK`, `palette.text`), and when `PRODUCT_VARIANT` is `Some(v)` a small muted right-aligned label under it. Left-aligned block (not centered).
  - `fn draw_footer(ui: &mut egui::Ui)` — the existing `Mode: JIPipe` / `Mode: ImageJ/Fiji` line, small + muted, unchanged copy.
  - `draw_body` restructured: header top, state content centered, footer bottom (use an outer `ui.vertical(|ui| { header; remaining space via allocate_rect; footer })` or TopBottomPanel-free composition inside CentralPanel).

- [ ] **Step 1: Update the failing tests first** in `gui.rs`:
  - `render_shapes`: `input.screen_rect` uses `WINDOW_SIZE` instead of `[480.0, 320.0]`.
  - Replace `render_heading_uses_jipipe_huge_font_size` with: wordmark text "JIPipe" renders at `theme::FONT_WORDMARK`, and a state heading (e.g. "Checking for latest snapshot...") renders at `theme::FONT_HUGE`.
  - `render_mockup_shapes` rect uses the new `MOCKUP_WINDOW_SIZE`.
  - `main.rs` `let size = if mockup { gui::MOCKUP_WINDOW_SIZE } else { gui::WINDOW_SIZE };`
- [ ] **Step 2: Run** `cargo test --quiet gui::render_heading` — FAIL
- [ ] **Step 3: Implement** the consts, `draw_header`, `draw_footer`, and the `draw_body` restructure; every existing state branch keeps its copy/logic, only restyled (status lines as `ui.heading(...)` where they are headings; keep `Error`/`UpdateFailed` danger-color headings).
- [ ] **Step 4: Run** `cargo test --quiet` — PASS (all existing render tests must still pass: progress-bar fills, danger headings, muted footer, dark theme)
- [ ] **Step 5: Commit** `git commit -am "Restyle launcher chrome: JIPipe header/footer, 520x420 window"`

### Task 6: `UpdateAvailable` prompt UI + countdown

**Files:**
- Modify: `src/gui.rs`

**Interfaces:**
- Consumes: Task 1–5 items; `api::SnapshotInfo` (Debug+Clone).
- Produces (used by Task 7):
  - `GuiState::UpdateAvailable { snapshot: SnapshotInfo, current: String }`
  - `ProgressMessage::UpdateAvailable { snapshot: SnapshotInfo, current: String }`
  - `UserIntent::{StartUpdate, SkipUpdate, CancelUpdate}`
  - `LauncherApp` fields: `pending_snapshot: Option<SnapshotInfo>`, `countdown_deadline: Option<std::time::Instant>`, `countdown_armed: bool` (starts `true`)
  - `pub const COUNTDOWN_SECS: u64 = 5;`
  - `fn countdown_remaining(deadline: Option<std::time::Instant>, now: std::time::Instant) -> Option<u64>` — `None` when no deadline; otherwise `Some(n)` with `n = ceil((deadline - now).as_secs_f64())`, clamped to `0`.
  - `fn draw_update_prompt(&mut self, ui, snapshot, current, brightness) -> UserIntent` rendering, top to bottom:
    1. `ui.heading("A new update is available")`
    2. icon rows (left-aligned within a centered max-width column): `Icon::Info` + `"The current version is JIPipe {current}"`; `Icon::DownloadCircle` + `"You can update to JIPipe {latest}"`; when `snapshot.changelog_url` is `Some(url)`: `Icon::Search` + `"Read more about the update "` + `ui.hyperlink_to("here", url)`
    3. `widgets::checkbox(&mut checked, &format!("Automatically update {}", theme::PRODUCT_NAME))` — on toggle: persist `self.config.auto_update` via `self.config.save()` (ignore errors); turning it off clears `countdown_deadline`; turning it on (when `countdown_armed`) resets `countdown_deadline = now + COUNTDOWN_SECS`
    4. button row: `button(Cancel, Some(Icon::Close), Secondary)` left; right-aligned (Layout::right_to_left) `button(Update (Ns), Some(Icon::DownloadCircle), Primary)` then `button(Skip, Some(Icon::Gear), Secondary)`. `N = countdown_remaining(...)` label: with an active deadline → `format!("Update ({N}s)")`, without → `"Update"`. Clicking Update → `UserIntent::StartUpdate`; Skip → `UserIntent::SkipUpdate`; Cancel → `UserIntent::CancelUpdate`.
  - Countdown auto-start: in `update()`, when in `UpdateAvailable` and `countdown_remaining(...) == Some(0)` → treat as `StartUpdate` (the deadline fires).
  - Repaint: when a deadline is active, `ctx.request_repaint_after` the time to the next second boundary.

- [ ] **Step 1: Write the failing tests** in `gui.rs` tests:

```rust
#[test]
fn countdown_remaining_counts_down_and_expires() {
    let now = std::time::Instant::now();
    assert_eq!(countdown_remaining(None, now), None);
    assert_eq!(countdown_remaining(Some(now + std::time::Duration::from_millis(1500)), now), Some(2));
    assert_eq!(countdown_remaining(Some(now), now), Some(0));
    assert_eq!(countdown_remaining(Some(now - std::time::Duration::from_secs(3)), now), Some(0));
}

#[test]
fn mockup_state_maps_round_trip_and_count_ten() {
    // extend the existing round-trip/unique-label tests: ALL.len() == 10, includes UpdateAvailable
}

#[test]
fn render_prompt_shows_heading_versions_and_controls() {
    let snapshot = MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)");
    let shapes = render_shapes(snapshot, egui::Theme::Light);
    for needle in ["A new update is available", "The current version is JIPipe",
                   "You can update to JIPipe", "Automatically update JIPipe",
                   "Update (5s)", "Skip", "Cancel"] {
        assert!(all_text(&shapes).iter().any(|t| t.contains(needle)), "missing: {needle} in {:?}", all_text(&shapes));
    }
}

#[test]
fn render_prompt_shows_changelog_row_only_with_url() {
    // MockupState::UpdateAvailable carries changelog_url: Some(...) → row present:
    let shapes = render_shapes(MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)"), egui::Theme::Light);
    assert!(all_text(&shapes).iter().any(|t| t.contains("Read more about the update")));
    assert!(all_text(&shapes).iter().any(|t| t == "here"));
    // Build the same state with changelog_url: None (old CMS) → row absent:
    let GuiState::UpdateAvailable { mut snapshot, current } =
        MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)") else { panic!() };
    snapshot.changelog_url = None;
    let shapes = render_shapes(GuiState::UpdateAvailable { snapshot, current }, egui::Theme::Light);
    assert!(!all_text(&shapes).iter().any(|t| t.contains("Read more about the update")));
}

#[test]
fn render_prompt_update_button_paints_primary_fill() {
    let shapes = render_shapes(MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)"), egui::Theme::Light);
    assert!(rect_fills(&shapes).contains(&theme::LIGHT.primary_fill));
}
```

`MockupState::UpdateAvailable.to_state` uses current `"6.0.0 (snapshot 41)"`, latest `"6.0.0 (snapshot 42)"`, `changelog_url: Some("https://jipipe.hki-jena.de/changes")`.

- [ ] **Step 2: Run** `cargo test --quiet gui::` — FAIL
- [ ] **Step 3: Implement** the state, message, prompt rendering, checkbox persistence, countdown, intents. `poll_messages` on `UpdateAvailable` stores `pending_snapshot`, sets the state, and arms `countdown_deadline` iff `config.auto_update && countdown_armed`. Countdown arithmetic uses `countdown_remaining`; the deadline value is recomputed against `std::time::Instant::now()`.
- [ ] **Step 4: Run** `cargo test --quiet` — PASS
- [ ] **Step 5: Commit** `git commit -am "Add update-available prompt with countdown and auto-update checkbox"`

### Task 7: Worker split + intent wiring

**Files:**
- Modify: `src/gui.rs`

**Interfaces:**
- Consumes: Task 6's `UpdateAvailable` message/intents.
- Produces:
  - `fn spawn_download_worker(tx: Sender<ProgressMessage>, ctx: egui::Context, snapshot: SnapshotInfo, cancel_flag: Arc<AtomicBool>)` — thread wrapper around:
  - `fn download_worker_body(tx: &Sender<ProgressMessage>, ctx: &egui::Context, snapshot: &SnapshotInfo, cancel_flag: &Arc<AtomicBool>)` — the moved download→select-platform→Downloading→progress→Extracting→install→Done/Error/Cancelled block (copy of the current `spawn_worker` tail, verbatim behavior).
  - `fn should_prompt_update(installed: Option<&str>, latest: &str, instance_installed: bool) -> bool` — true iff `installed != Some(latest)` (version differs, including `None`) **and** `instance_installed`.
  - Intent handling in `update()`:
    - `StartUpdate` → create a fresh `Arc<AtomicBool>(false)`, assign it to `self.cancel_flag` (the previous one may still be set from a cancelled run), set `state = Downloading{version: snapshot.version, 0, 0, 0}`, and `spawn_download_worker(...)` with a clone.
    - `SkipUpdate` → same launch-and-close sequence as the `UpToDate` deadline path (`launcher::launch`; on success save `installed_version`/`installed_path`/`last_checked` + close; on failure → `Error`).
    - `CancelUpdate` → close viewport.
  - Check-worker tail: replace the silent `needs_update` branch with: if `should_prompt_update(...)` → `send_progress(UpdateAvailable { snapshot, current: installed_version.clone().unwrap_or_default() })` and return; else if `instance::is_instance_installed()` (up to date) → `UpToDate` as today; else (first run) → `download_worker_body(&tx, &ctx, &snapshot, &cancel_flag)` inline (no prompt).
  - `Cancelled` message: instead of the current `Error("Download cancelled")`, if `pending_snapshot` is `Some` → restore `UpdateAvailable` state and set `countdown_armed = false` + `countdown_deadline = None` (prompt shows a plain "Update" button); else keep the old error text.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn should_prompt_update_truth_table() {
    assert!(should_prompt_update(Some("6.0.0 (snapshot 1)"), "6.0.0 (snapshot 2)", true));
    assert!(!should_prompt_update(Some("6.0.0 (snapshot 2)"), "6.0.0 (snapshot 2)", true)); // up to date
    assert!(!should_prompt_update(None, "6.0.0 (snapshot 2)", false)); // first run: auto-install
    assert!(!should_prompt_update(Some("6.0.0 (snapshot 1)"), "6.0.0 (snapshot 2)", false)); // config/dir gone: no prompt, auto-install path
}

#[test]
fn cancelled_download_returns_to_prompt_without_countdown() {
    let (mut app, tx) = LauncherApp::new_with_channel_for_testing(GuiState::Checking);
    let ctx = egui::Context::default();
    let snapshot = MockupState::UpdateAvailable.to_state("6.0.0 (snapshot 42)");
    let GuiState::UpdateAvailable { snapshot, .. } = snapshot else { panic!() };
    tx.send(ProgressMessage::UpdateAvailable { snapshot, current: "6.0.0 (snapshot 41)".into() }).unwrap();
    app.poll_messages(&ctx);
    assert!(app.countdown_deadline.is_some(), "armed while auto_update defaults true");
    tx.send(ProgressMessage::Cancelled).unwrap();
    app.poll_messages(&ctx);
    assert!(matches!(app.state, GuiState::UpdateAvailable { .. }));
    assert!(!app.countdown_armed && app.countdown_deadline.is_none(), "no re-arm after cancel");
}

#[test]
fn update_failed_state_is_replaced_by_jipipe_flow() { /* existing test: must keep passing unchanged */ }
```

- [ ] **Step 2: Run** `cargo test --quiet gui::` — FAIL
- [ ] **Step 3: Implement** the split + wiring (move the download block out of `spawn_worker` unchanged except for the new prompt branch and Cancelled handling).
- [ ] **Step 4: Run** `cargo test --quiet` — PASS (full suite, including the self-update guard tests)
- [ ] **Step 5: Commit** `git commit -am "Route JIPipe updates through the prompt: worker split + intent wiring"`

### Task 8: Full verification + docs

**Files:**
- Modify: `README.md` (behavior wording only: auto-update → "asks before updating, 5 s countdown, can be disabled"; window/mockup flag text unchanged)

- [ ] **Step 1:** `cargo test --quiet` — all green; `cargo build --release` succeeds.
- [ ] **Step 2:** `cargo run -- --mockup` — manually eyeball every state in both themes (states strip now has 10 entries); confirm the prompt matches the mockup (header wordmark, three rows, checkbox, Cancel | Skip | Update (5s)).
- [ ] **Step 3:** Update README wording; commit `git commit -am "Update README for the update prompt"`
- [ ] **Step 4:** Run the full suite once more; report results.
