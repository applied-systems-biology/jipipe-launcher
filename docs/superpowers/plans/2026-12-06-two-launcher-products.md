# Two Launcher Products (stable + volvox) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build two compile-time channel products from the launcher crate - `JIPipe` (stable) and `JIPipe Volvox` (rolling) - that install side by side and poll their own CMS channel endpoint.

**Architecture:** A new `src/channel.rs` module selects every channel-dependent constant via cargo features (`--features stable` / `--features volvox`); two `[[bin]]` targets with `required-features` produce differently named binaries, and `build.rs` fails any build that selects zero or both channels. All channel consumers (platform dirs, API path, launch args, theme assets, packaging, CI) read from that one module. The update dialog already exists from earlier work items; this plan adds per-version skip persistence.

**Tech Stack:** Rust (eframe/egui), cargo features, NSIS (makensis `/D` defines), AppImage, macOS app bundle scripting, GitLab CI.

**Spec:** work item [#5 (jipipe-launcher)](https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/work_items/5), design `docs/superpowers/specs/2026-12-04-release-strategy-design.md` (jipipe repo) sections 3.3 and 5.

## Global Constraints

- **Maintainer decision (2026-12-06, supersedes the work item's example pairing):** the volvox launcher INHERITS the legacy namespace - data dir `JIPipeLauncher`, instance dir `instances/snapshot`, Windows install dir `$LocalAppData\JIPipeLauncher` with exe `jipipe-launcher-win64.exe`, registry key `HKIJena\JIPipeLauncher`, macOS bundle `JIPipe Launcher.app`. No migration code. The stable product is new: data dir `JIPipeLauncherStable`, instance `instances/stable`, install `$LocalAppData\JIPipeLauncherStable`, registry `HKIJena\JIPipeLauncherStable`, bundle `JIPipe Stable Launcher.app`.
- **Artifact families** (published file names): stable = `jipipe-launcher-stable-*`; volvox = `jipipe-volvox-launcher-*`. One tagged package version carries both families (maintainer decision); the CMS channel split (separate CMS MR, must deploy **before** the first two-flavor tag) maps both families to the legacy `Launcher (…)` labels and serves each channel its own flavor.
- Channel constants (exact values): PRODUCT_NAME `JIPipe`/`JIPipe Volvox`; CMS path `/api/channels/stable/latest`/`/api/channels/volvox/latest`; JIPipe launch argument `--display-mode=stable`/`--display-mode=volvox`.
- The default (no-feature) build MUST fail; building with BOTH features MUST fail.
- Versions are plain `x.y.z` (z = CI pipeline IID); `self_update::version_is_newer` already compares these numerically - do not add marker stripping.
- No em/en dashes anywhere (repo rule). Volvox assets are already bundled in `packaging/logos/` (`jipipe-v3-volvox-svg.png`, `jipipe-v3-volvox-svg-dark.png`, `jipipe-512-v3-volvox.png`).

## Review Focus

- **Legacy-dir regression:** a wrong volvox `DATA_DIR_NAME`/`INSTANCE_DIR_NAME` silently orphans every existing install after the handover → pinned by the volvox-gated channel tests asserting the exact legacy strings (Task 1).
- **Cross-product contamination:** the stable launcher must never read or write `JIPipeLauncher`/`instances/snapshot` → pinned by the stable-gated test asserting its dirs differ from the legacy names (Task 1).
- **Skipped version re-prompt:** a skipped version must never re-appear until a newer one is published → pinned by `should_prompt_update` tests (Task 7).
- **ImageJ must not receive the display-mode argument** (fiji is channel-agnostic) → pinned by the `launch_args` test (Task 4).
- **Ambiguous artifacts:** `cargo build` without features (or with both) shipping an unnamed-channel binary → enforced by the `build.rs` guard; CI and README document the per-feature invocations (Task 1).

---

### Task 1: Channel selection skeleton (features, bins, channel.rs, build.rs, volvox .ico)

**Files:**
- Modify: `Cargo.toml`
- Create: `src/channel.rs`
- Modify: `src/main.rs` (add `mod channel;`)
- Modify: `build.rs`
- Create: `packaging/nsis/icons/jipipe-volvox.ico` (generated)
- Modify: `README.md` (build section)

**Interfaces:**
- Produces (all later tasks consume): `channel::PRODUCT_NAME`, `channel::WINDOW_TITLE`, `channel::DATA_DIR_NAME`, `channel::INSTANCE_DIR_NAME`, `channel::CMS_LATEST_PATH`, `channel::DISPLAY_MODE_ARG`, `channel::IS_VOLVOX` (`bool`).

- [ ] **Step 1: Generate the volvox Windows icon** (ImageMagick is available):

```bash
cd /fastdata/src/jipipe-launcher
magick packaging/logos/jipipe-512-v3-volvox.png -define icon:auto-resize=16,24,32,48,64,128,256 packaging/nsis/icons/jipipe-volvox.ico
```

- [ ] **Step 2: Write the channel pin tests (they fail to compile - red)**

In `src/channel.rs`, two cfg-gated test modules; exact assertions:

```rust
#[cfg(all(test, feature = "stable", not(feature = "volvox")))]
mod stable_channel_tests {
    use super::*;
    #[test]
    fn stable_channel_constants_are_pinned() {
        assert_eq!(PRODUCT_NAME, "JIPipe");
        assert_eq!(DATA_DIR_NAME, "JIPipeLauncherStable");
        assert_eq!(INSTANCE_DIR_NAME, "stable");
        assert_eq!(CMS_LATEST_PATH, "/api/channels/stable/latest");
        assert_eq!(DISPLAY_MODE_ARG, "--display-mode=stable");
        assert!(!IS_VOLVOX);
        // separation from the legacy volvox namespace (Review Focus 2)
        assert_ne!(DATA_DIR_NAME, "JIPipeLauncher");
        assert_ne!(INSTANCE_DIR_NAME, "snapshot");
    }
}

#[cfg(all(test, feature = "volvox", not(feature = "stable")))]
mod volvox_channel_tests {
    use super::*;
    #[test]
    fn volvox_channel_inherits_the_legacy_namespace() {
        assert_eq!(PRODUCT_NAME, "JIPipe Volvox");
        assert_eq!(DATA_DIR_NAME, "JIPipeLauncher");     // legacy dir (Review Focus 1)
        assert_eq!(INSTANCE_DIR_NAME, "snapshot");        // legacy instance dir
        assert_eq!(CMS_LATEST_PATH, "/api/channels/volvox/latest");
        assert_eq!(DISPLAY_MODE_ARG, "--display-mode=volvox");
        assert!(IS_VOLVOX);
    }
}
```

- [ ] **Step 3: Implement `channel.rs`** - `#[cfg(feature = "volvox")]` / `#[cfg(not(feature = "volvox"))]` const pairs for the six constants plus `WINDOW_TITLE` (`"JIPipe Launcher"` / `"JIPipe Volvox Launcher"`). Both-features ambiguity is handled by `build.rs`, not here.

- [ ] **Step 4: `Cargo.toml`** - add `[features] stable = []`, `volvox = []` (no default); split the existing `[[bin]]` into two targets from the same `src/main.rs`: `name = "jipipe-launcher"`, `required-features = ["stable"]` and `name = "jipipe-volvox-launcher"`, `required-features = ["volvox"]`.

- [ ] **Step 5: `build.rs` guard + per-channel exe icon** - read `CARGO_FEATURE_STABLE`/`CARGO_FEATURE_VOLVOX`; `(true, true)` → `panic!("Ambiguous channel: build with --features stable OR --features volvox, not both")`; `(false, false)` → `panic!("No channel selected: build with --features stable or --features volvox")`. Pass the matching icon to `winres` (`packaging/nsis/icons/jipipe-volvox.ico` for volvox, the current `jipipe.ico` otherwise), keeping the existing best-effort error handling.

- [ ] **Step 6: Verify all four build/test invocations**

Run:
```bash
cargo build --features stable && cargo build --features volvox   # → target/release/jipipe-launcher and jipipe-volvox-launcher
cargo test --features stable && cargo test --features volvox      # → green, includes the pin tests
cargo build                                                        # → MUST FAIL (no channel)
cargo build --features "stable,volvox"                             # → MUST FAIL (ambiguous)
```

- [ ] **Step 7: README build section** - replace the plain `cargo build` instructions with the per-channel invocations and the failure semantics of the default build.

- [ ] **Step 8: Commit** - `feat(#5): compile-time channel selection (stable / volvox)`

### Task 2: Platform dirs from the channel

**Files:**
- Modify: `src/platform.rs:36-51` (`data_dir`, `config_path` unchanged, `instance_dir`, `instance_temp_dir`)

**Interfaces:** Consumes `channel::{DATA_DIR_NAME, INSTANCE_DIR_NAME}`. Produces the same `pub fn` signatures as today.

- [ ] **Step 1: Update the existing test** `test_instance_dir_contains_snapshot` → assert the instance dir contains `channel::INSTANCE_DIR_NAME` (rename to `test_instance_dir_is_channel_scoped`), and add `test_data_dir_is_channel_scoped` asserting `data_dir()` ends with `channel::DATA_DIR_NAME`.
- [ ] **Step 2:** `data_dir()` joins `channel::DATA_DIR_NAME`; `instance_dir()` joins `instances/{channel::INSTANCE_DIR_NAME}`; `instance_temp_dir()` joins `instances/{channel::INSTANCE_DIR_NAME}-temp`.
- [ ] **Step 3:** `cargo test --features stable && cargo test --features volvox` → green.
- [ ] **Step 4: Commit** - `feat(#5): channel-scoped data and instance directories`

### Task 3: CMS endpoint from the channel

**Files:**
- Modify: `src/api.rs:92-93` (`fetch_latest_snapshot`)

**Interfaces:** Consumes `channel::CMS_LATEST_PATH`.

- [ ] **Step 1: Test first** - add `latest_endpoint_url_builds_the_channel_path`: a small `pub fn latest_endpoint_url(api_base_url: &str) -> String` (trim trailing `/`, append `channel::CMS_LATEST_PATH`), asserted to end with `/api/channels/stable/latest` (stable-gated) and `/api/channels/volvox/latest` (volvox-gated). Run → compile error (red).
- [ ] **Step 2:** Implement `latest_endpoint_url`; `fetch_latest_snapshot` calls it instead of hardcoding `/api/snapshots/latest`.
- [ ] **Step 3:** `cargo test --features stable && cargo test --features volvox` → green.
- [ ] **Step 4: Commit** - `feat(#5): poll the channel's CMS endpoint`

### Task 4: Pass the display-mode argument to JIPipe

**Files:**
- Modify: `src/launcher.rs:21-52` (`launch_in`)

**Interfaces:** Consumes `channel::DISPLAY_MODE_ARG`.

- [ ] **Step 1: Test first** - extract `fn launch_args(mode: LaunchMode) -> Vec<String>`; test: `Jipipe` mode returns exactly `vec![channel::DISPLAY_MODE_ARG]` (stable/volvox value per feature), `Imagej` mode returns an empty vec (fiji is channel-agnostic). Run → red.
- [ ] **Step 2:** `launch_in` spawns with `.args(launch_args(mode))` after the executable path.
- [ ] **Step 3:** `cargo test --features stable && cargo test --features volvox` → green.
- [ ] **Step 4: Commit** - `feat(#5): pass the channel display-mode to JIPipe`

### Task 5: Product identity in the UI (title, logos, icons, copy)

**Files:**
- Modify: `src/theme.rs` (`load_header_logo`, `window_icon`, remove `PRODUCT_NAME` and its re-exports)
- Modify: `src/main.rs:63,74` (window title / app id → `channel::WINDOW_TITLE`)
- Modify: `src/gui.rs` (3 `theme::PRODUCT_NAME` sites → `channel::PRODUCT_NAME`; snapshot copy sweep)
- Create: `packaging/appimage/jipipe-volvox-launcher.png`, `packaging/appimage/jipipe-launcher-stable.png` (generated, used by Task 9)

**Interfaces:** Consumes `channel::{PRODUCT_NAME, IS_VOLVOX}`.

- [ ] **Step 1:** `load_header_logo`: volvox → `HEADER_LOGO_VOLVOX_LIGHT_PNG`/`_DARK_PNG`, stable → the current logos. `window_icon()`: volvox → `VOLVOX_WINDOW_ICON_PNG`, stable → `WINDOW_ICON_PNG`. Both branch on `channel::IS_VOLVOX` (all four assets are already `include_bytes!`d; the `#[allow(dead_code)]` attributes come off).
- [ ] **Step 2:** Remove `theme::PRODUCT_NAME`; update the three `gui.rs` call sites to `channel::PRODUCT_NAME`.
- [ ] **Step 3: Copy sweep** - user-visible snapshot wording becomes channel wording: `"Checking for latest snapshot..."` → `format!("Checking for the latest {} build...", channel::PRODUCT_NAME)`; the offline error `"No JIPipe snapshot is installed."` → `format!("No {} installation found.", channel::PRODUCT_NAME)`. Grep `src/gui.rs` for remaining `snapshot`/`Snapshot` user-visible strings and convert the display copy the same way (config keys, internal identifiers, and the mockup preview strings stay).
- [ ] **Step 4:** Generate the AppImage icons: `magick packaging/logos/jipipe-512-v3-volvox.png -resize 256x256 packaging/appimage/jipipe-volvox-launcher.png` and the same from `packaging/logos/jipipe-512-v3.png` → `jipipe-launcher-stable.png`.
- [ ] **Step 5:** `cargo test --features stable && cargo test --features volvox` → green (the `volvox_logos_are_bundled_for_work_item_3` test keeps passing).
- [ ] **Step 6: Commit** - `feat(#5): channel product identity in the UI`

### Task 6: Skipped versions in the config

**Files:**
- Modify: `src/config.rs`

**Interfaces:** Produces `Config.skipped_versions: Vec<String>` (serde default, absent key → empty).

- [ ] **Step 1: Tests first** - `skipped_versions_default_empty_for_old_configs` (`{}` → empty vec), `skipped_versions_round_trip` (set two versions, serialize, reload, equal).
- [ ] **Step 2:** Add the field with `#[serde(default)]`.
- [ ] **Step 3:** `cargo test --features stable` → green; **Commit** - `feat(#5): remember skipped update versions`

### Task 7: Skip-this-version in the update flow

**Files:**
- Modify: `src/gui.rs` (`should_prompt_update` at 1496, `spawn_worker` call site 1438, `UserIntent::SkipUpdate` handler at 1207)

**Interfaces:** Consumes `Config.skipped_versions`. Produces `should_prompt_update(installed: Option<&str>, latest: &str, instance_installed: bool, skipped: &[String]) -> bool`.

- [ ] **Step 1: Tests first** (unit, on the free fn): a skipped `latest` → `false` even when everything else says prompt; a skipped OLD version with a NEWER `latest` → `true`; empty skip list unchanged. Run → red.
- [ ] **Step 2:** `should_prompt_update` returns false when `skipped.contains(&latest.to_string())`; `spawn_worker` passes `&config.skipped_versions`.
- [ ] **Step 3:** The `UserIntent::SkipUpdate` handler pushes `snapshot.version` into `config.skipped_versions` (dedup, save via `save_config()`) before the existing `skip_update_in` launch.
- [ ] **Step 4:** `cargo test --features stable && cargo test --features volvox` → green.
- [ ] **Step 5: Commit** - `feat(#5): skip persists per version`

### Task 8: NSIS installer per channel

**Files:**
- Modify: `packaging/nsis/jipipe-launcher.nsi`

**Interfaces:** Consumes makensis `/D` defines. Defaults (no `/D`) keep today's exact output (stable behavior must not change until CI passes the flags).

- [ ] **Step 1:** Parametrize via `!ifndef`-guarded defines: `EXENAME` (default `jipipe-launcher-win64.exe`), `APPVERSION` stays, and for volvox CI passes: `APPNAME="JIPipe Volvox Launcher"`, `EXENAME="jipipe-launcher-win64.exe"` (**legacy installed name** - the volvox installer upgrades the legacy install dir in place), `INSTALLDIR="$LocalAppData\JIPipeLauncher"`, reg keys unchanged (`HKIJena\JIPipeLauncher`), `DISPLAYNAME="JIPipe Volvox Launcher"`, `ICON="jipipe-volvox.ico"`, shortcut labels `JIPipe Volvox.lnk` / `ImageJ (JIPipe Volvox).lnk` plus deletion of the legacy `JIPipe Snapshot.lnk` shortcuts. Stable CI passes: `APPNAME="JIPipe Stable Launcher"`, `EXENAME="jipipe-launcher-stable-win64.exe"`, `INSTALLDIR="$LocalAppData\JIPipeLauncherStable"`, reg keys `HKIJena\JIPipeLauncherStable` / uninstall id `JIPipeLauncherStable`, shortcuts `JIPipe.lnk` / `ImageJ (JIPipe).lnk`, icon `jipipe.ico`.
- [ ] **Step 2:** Local smoke check (makensis is in the CI image; locally only if installed): `makensis -V2 packaging/nsis/jipipe-launcher.nsi` with the defaults still produces `jipipe-launcher-win64-installer.exe`. (Full both-channel runs happen in Task 10's CI.)
- [ ] **Step 3: Commit** - `feat(#5): NSIS installer per channel`

### Task 9: AppImage + macOS bundle per channel

**Files:**
- Modify: `packaging/build-appimage.sh` (channel as `$1`: `stable` | `volvox`)
- Create: `packaging/appimage/jipipe-launcher-stable.desktop`, `packaging/appimage/jipipe-volvox-launcher.desktop`
- Modify: `packaging/build-macos-app.sh` (channel as `$1`)

**Interfaces:** Consumes the Task 5 icon PNGs and the Task 1 `.ico`.

- [ ] **Step 1:** `build-appimage.sh` selects binary name (`jipipe-launcher-stable-linux-x64` / `jipipe-volvox-launcher-linux-x64`), desktop file, icon png, and output AppImage name per channel; both desktop files use their own `Name=` (`JIPipe Stable Launcher` / `JIPipe Volvox Launcher`), `Exec=`, `Icon=`.
- [ ] **Step 2:** `build-macos-app.sh` per channel: bundle `JIPipe Stable Launcher.app` (`CFBundleIdentifier org.hkijena.jipipe.launcher.stable`, exe `jipipe-launcher-stable`, icon the JIPipe mark) vs `JIPipe Launcher.app` (volvox, **legacy bundle name and id** `org.hkijena.jipipe.launcher`, volvox icon); output `jipipe-launcher-stable-macos.zip` / `jipipe-volvox-launcher-macos.zip`. Helper-script labels follow the product (`JIPipe`/`JIPipe Volvox`).
- [ ] **Step 3:** `bash -n` both scripts; dry-run the stable AppImage path locally if `appimagetool` is present (otherwise CI covers it).
- [ ] **Step 4: Commit** - `feat(#5): AppImage and macOS packaging per channel`

### Task 10: CI builds both flavors; version bump

**Files:**
- Modify: `.gitlab-ci.yml` (build/package/publish stages)
- Modify: `Cargo.toml`, `packaging/nsis/jipipe-launcher.nsi`, `packaging/build-macos-app.sh` (version literals)
- Modify: `README.md` (final check)

**Interfaces:** Consumes all prior tasks' artifacts and script parameters.

- [ ] **Step 1:** Each build job compiles twice (stable then volvox) and copies both binaries to their artifact names (`jipipe-launcher-stable-<os>` / `jipipe-volvox-launcher-<os>`; Windows `…-win64.exe`, macOS `…-macos`).
- [ ] **Step 2:** Package jobs: linux tars both + runs `build-appimage.sh stable` and `build-appimage.sh volvox`; windows zips both + runs makensis twice (`/D` sets from Task 8); macos runs `build-macos-app.sh` twice.
- [ ] **Step 3:** Publish jobs loop over **all ten** artifacts (both families) uploading each with its `.sha256` sidecar into the same package version (`${CI_COMMIT_TAG:-snapshot${CI_PIPELINE_IID}}` unchanged).
- [ ] **Step 4:** Bump the version to `2.2.0` (Cargo.toml, NSIS `APPVERSION`/`VIProductVersion`, macOS `CFBundleVersion`).
- [ ] **Step 5:** Local full verification: `cargo build --features stable && cargo build --features volvox && cargo test --features stable && cargo test --features volvox`; `cargo build` must fail.
- [ ] **Step 6:** Push the branch; watch the MR pipeline (all three OS runners green). **Commit** - `feat(#5): build and publish both launcher flavors (2.2.0)`

## Out of scope (tracked follow-ups)

- **CMS launcher-index channel split** (jipipe-cms-website): map both artifact families to the `Launcher (…)` labels, serve each channel endpoint only its flavor, set `launcherVersion` per channel. MUST deploy before the first two-flavor tag so the 2.1.3 handover finds volvox artifacts under the legacy labels. New CMS work item referencing this one.
- JIPipe `--display-mode` consumption (jipipe #1372): the launcher passes the arg; JIPipe ignores it until then.
