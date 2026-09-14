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

The JIPipe Launcher is a native desktop application written in Rust that:

1. Queries the JIPipe CMS website REST API for the latest snapshot version
2. Downloads and extracts the platform-appropriate JIPipe package
3. Launches JIPipe (or ImageJ/Fiji) via the Jaunch executable

The launcher operates in two modes:
- **JIPipe mode** (default): Launches JIPipe
- **ImageJ mode**: Launches ImageJ/Fiji

Mode is determined by the binary name or the `--mode jipipe|imagej` command-line flag.

## Building

### Prerequisites

- Rust 1.93+ (https://rustup.rs/)
- Platform-specific GUI dependencies (Linux: GTK3, WebKit2GTK, etc.)

### Build

```bash
cargo build --release
```

The binary will be at `target/release/jipipe-launcher` (Linux/macOS) or `target\release\jipipe-launcher.exe` (Windows).

## Configuration

The launcher stores its configuration at:

- **Windows:** `%APPDATA%\JIPipeLauncher\settings.json`
- **Linux:** `~/.local/share/JIPipeLauncher/settings.json`
- **macOS:** `~/Library/Application Support/JIPipeLauncher/settings.json`

## CI/CD

GitLab CI builds platform-specific packages:

- **Linux:** tar.gz + AppImage
- **Windows:** zip + NSIS installer
- **macOS:** app zip
