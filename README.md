# JIPipe Launcher

Launcher application for JIPipe.

https://www.jipipe.org/

Zoltán Cseresnyés, Ruman Gerst, Marc Thilo Figge

Research Group Applied Systems Biology - Head: Prof. Dr. Marc Thilo Figge
https://www.leibniz-hki.de/en/applied-systems-biology.html
HKI-Center for Systems Biology of Infection
Leibniz Institute for Natural Product Research and Infection Biology - Hans Knöll Institute (HKI)
Adolf-Reichwein-Straße 23, 07745 Jena, Germany

The project code is licensed under MIT.
See the LICENSE file provided with the code for the full license.

## Overview

The JIPipe Launcher is a native desktop application written in Rust that
ships as two channel products (work item #5): **JIPipe** (stable channel)
and **JIPipe Volvox** (rolling channel). Both are built from this crate with
the channel fixed at compile time; each product:

1. Queries the JIPipe CMS website REST API for its channel's latest version
   (`/api/channels/stable/latest` / `/api/channels/volvox/latest`)
2. Asks before updating: when a newer JIPipe version is available (and one is
   already installed), it shows an update prompt with the current and available
   versions, a changelog link (when the CMS provides one), an
   "Automatically update JIPipe" checkbox, and a Skip button that remembers
   the offered version (the prompt never re-appears for it; a newer version
   prompts again). With auto-update on (the default),
   the update starts after a 5-second countdown that can be cancelled;
   unchecking the box disables the countdown until the update is started
   manually. The very first install (nothing installed yet) runs without the
   prompt
3. Downloads and extracts the platform-appropriate JIPipe package
4. Launches JIPipe (or ImageJ/Fiji) via the Jaunch executable

The launcher also updates itself automatically in the background (small
download + replace; it never blocks the JIPipe flow).

The UI follows JIPipe's desktop design language (light/dark, following the
system theme).

The launcher operates in two modes:
- **JIPipe mode** (default): launches JIPipe (with this product's channel display mode)
- **ImageJ mode**: launches ImageJ/Fiji

Mode is determined by the binary name or the `--mode jipipe|imagej` command-line flag.

## Building

### Prerequisites

- Rust 1.93+ (https://rustup.rs/)
- Platform-specific GUI dependencies (Linux: GTK3, WebKit2GTK, etc.)

### Build

The launcher builds two channel products from the same crate (work item #5);
the channel is selected at compile time and a build without one fails:

```bash
# JIPipe (stable channel) -> target/release/jipipe-launcher
cargo build --release --features stable

# JIPipe Volvox (rolling channel) -> target/release/jipipe-volvox-launcher
cargo build --release --features volvox

# Tests must also name a channel:
cargo test --features stable
cargo test --features volvox
```

A build with no channel feature, or with both, fails in `build.rs` - a
release can never ship an ambiguous binary. `src/lib.rs` exists only so
that no-feature builds reach that failure instead of silently building
nothing; do not put code there.

## Configuration

The launcher stores its configuration at (channel-scoped, work item #5):

- **JIPipe Volvox:** `%APPDATA%\JIPipeLauncher\settings.json` (Windows),
  `~/.local/share/JIPipeLauncher/settings.json` (Linux),
  `~/Library/Application Support/JIPipeLauncher/settings.json` (macOS) -
  the legacy directory, inherited from the snapshot launcher
- **JIPipe (stable):** the same locations under
  `JIPipeLauncherStable`

## CI/CD

GitLab CI builds both channel products (work item #5) and publishes them to
the GitLab generic package registry.

### Pipeline stages

1. **build**: `cargo build --release --features stable` and `cargo build --release --features volvox` on Linux (Docker), Windows, and macOS runners
2. **package**: create platform archives per channel (tar.gz, zip, AppImage, NSIS installer, macOS app bundle)
3. **publish**: upload all packages to the GitLab generic package registry

Build jobs run on every push. Package and publish jobs run only on `master` and tags.

### Published packages

Packages are published under the package name `jipipe-launcher` in the GitLab
generic package registry. The version is `snapshot{IID}` for master pushes, or
the tag name for tag pushes. One release carries BOTH channels' flavors:

| Channel | Platform | Files |
|---------|----------|-------|
| stable | Linux | `jipipe-launcher-stable-linux-x64.tar.gz`, `jipipe-launcher-stable-linux-x64.AppImage` |
| stable | Windows | `jipipe-launcher-stable-win64.zip`, `jipipe-launcher-stable-win64-installer.exe` |
| stable | macOS | `jipipe-launcher-stable-macos.zip` |
| volvox | Linux | `jipipe-volvox-launcher-linux-x64.tar.gz`, `jipipe-volvox-launcher-linux-x64.AppImage` |
| volvox | Windows | `jipipe-volvox-launcher-win64.zip`, `jipipe-volvox-launcher-win64-installer.exe` |
| volvox | macOS | `jipipe-volvox-launcher-macos.zip` |

The volvox product installs under the legacy layout (install dir
`JIPipeLauncher`, exe `jipipe-launcher-win64.exe`), so its installer upgrades
an existing snapshot-launcher install in place; the stable product installs
under `JIPipeLauncherStable`. Both can coexist on one machine.

### Required CI/CD variables

| Variable | Scope | Description |
|----------|-------|-------------|
| `PACKAGE_UPLOAD_TOKEN` | Masked CI/CD variable | GitLab project access token with `api` scope. Used to authenticate package registry uploads via the `PRIVATE-TOKEN` header. Create one under **Settings > Access Tokens** in the GitLab project, then add it under **Settings > CI/CD > Variables** as a masked variable. |

### Runner prerequisites

All tools must be pre-installed on the runners (no `before_script` installation):

**Linux (Docker):**
- Rust 1.93+ (`rust:1.93-slim` image)
- `libgtk-3-dev`, `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev` (GUI deps)

**Windows:**
- Rust toolchain (`cargo` on PATH)
- Visual Studio Build Tools + Windows SDK
- NSIS (`makensis` on PATH)

**macOS:**
- Rust toolchain (`cargo` on PATH)
- Xcode Command Line Tools
