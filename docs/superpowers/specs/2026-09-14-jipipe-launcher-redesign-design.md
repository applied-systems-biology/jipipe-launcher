# JIPipe Launcher Redesign

**Date:** 2026-09-14
**Status:** Approved (pending spec review)
**Authors:** Ruman Gerst

## Purpose

Redesign the JIPipe launcher from scratch as a Rust application. The old Java 8 Swing launcher is being replaced with a fast, modern, native launcher that downloads the latest JIPipe snapshot from the CMS website's new REST API and launches JIPipe or ImageJ/Fiji with minimal user interaction.

## Background

The existing JIPipe ecosystem consists of three repositories:

1. **jipipe-launcher** (this repo): Currently a Java 8 Swing app with instance management (download, install, version-switch, launch, duplicate, import). Being replaced entirely.

2. **jipipe-cms-website** (`/data/src/jipipe-cms-website/`): Spring Boot 3 (Java 21, Thymeleaf) SSR website. Currently has NO REST API. Has services that fetch snapshot data from GitHub prereleases (primary) with GitLab package registry (fallback). Has DTOs for `GitHubRelease`, `GitLabPackage`, `ReleaseSchemaContentEntry` with downloads.

3. **jipipe-distribution-files** (`/data/src/jipipe-distribution-files/`): Build scripts producing `JIPipe-{version}{dbranch}-Prepackaged-{Platform}.{ext}` packages using Jaunch native launchers. Linux gets tar.gz + `.desktop` creation script, Windows gets zip + NSIS exe, macOS gets app zip.

JIPipe packages include Jaunch native launchers (`jipipe-linux-x64`, `jipipe-windows-x64-gui.exe`, `jipipe-macos-arm64`, etc.) and a `jipipe.toml` config that launches JIPipe via `org.scijava.launcher.ClassLauncher` with `org.hkijena.jipipe.launcher.JIPipeLauncher`. Fiji/ImageJ can also be launched via `fiji-linux-x64` or `ImageJ-win64.exe`.

## Requirements

### Functional

1. The launcher queries the CMS website REST API for the latest snapshot version and download URLs.
2. If a newer snapshot is available, the launcher downloads the platform-appropriate package and extracts it to a managed instances directory.
3. The launcher then launches JIPipe (or ImageJ/Fiji) via the Jaunch executable inside the extracted instance directory and exits.
4. If the API is unreachable, the launcher falls back to the latest installed instance. If no instance is installed, it shows an error telling the user to check their internet connection.
5. The launcher operates in two modes determined by binary name: "JIPipe Snapshot" mode (launches JIPipe) and "ImageJ (JIPipe Snapshot)" mode (launches ImageJ/Fiji).
6. The launcher manages a single snapshot instance (replacing with the newest on each update). The architecture should allow future extension to multiple instances.

### Non-functional

1. Written in Rust with egui (eframe) for the GUI. No external runtime dependencies (no Java, no Python required to run the launcher itself).
2. Cross-platform: Windows, Linux, macOS.
3. CI builds via GitLab CI with native runners per platform.
4. Distribution formats match JIPipe's own packaging: Windows (NSIS installer + portable zip), Linux (tar.gz + AppImage), macOS (app zip).
5. Fast startup and minimal resource usage.

## Out of scope (for now)

- Stable release support (architecture allows future addition)
- Multiple instance management (architecture allows future extension)
- Version switching, importing, duplicating
- Self-update of the launcher itself
- Python launch mode

## CMS Website REST API

### Changes to jipipe-cms-website

Add `springdoc-openapi-starter-webmvc-ui` Maven dependency to auto-generate an OpenAPI 3 spec at `/v3/api-docs` and Swagger UI at `/swagger-ui.html`.

Add a new `@RestController` at `/api/` that exposes the existing snapshot and release data as JSON.

### Endpoints

| Endpoint | Method | Returns |
|----------|--------|---------|
| `GET /api/snapshots/latest` | GET | Latest snapshot as `SquidexContentResponse<ReleaseSchemaContentEntry>` JSON |
| `GET /api/snapshots?page=0&size=10` | GET | Paginated list of all snapshots |
| `GET /api/releases/latest` | GET | Latest stable release from Squidex CMS |
| `GET /api/releases?page=0&size=10` | GET | Paginated list of all stable releases |

Pagination parameters: `page` (0-indexed), `size` (items per page, default 10). Response includes `content` array, `totalElements`, `totalPages`, `number`, `size`.

### Data model

The existing `SquidexContentResponse<ReleaseSchemaContentEntry>` is serialized to JSON directly. Each release contains a `downloads` list of `ReleaseDownloadSchemaContentEntry` with `os` (enum: `Windows`, `Linux`, `MacOS`, `Misc`), `name`, `url`, and `mirrorUrl`.

### Example response (`GET /api/snapshots/latest`)

```json
{
  "id": "snapshot-6.0.0-snapshot123",
  "lastModified": "2026-09-14T10:00:00Z",
  "data": {
    "version": "6.0.0 (snapshot 123)",
    "releaseDate": "2026-09-14T10:00:00Z",
    "summary": "Latest snapshot build",
    "content": null,
    "downloads": [
      {"os": "Linux", "name": "Portable package (*.tar.gz)", "url": "https://...", "mirrorUrl": "https://..."},
      {"os": "Windows", "name": "Portable package (*.zip)", "url": "https://...", "mirrorUrl": "https://..."},
      {"os": "Windows", "name": "Installer (*.exe)", "url": "https://...", "mirrorUrl": "https://..."},
      {"os": "macOS", "name": "App (*.zip)", "url": "https://...", "mirrorUrl": "https://..."}
    ]
  }
}
```

### Implementation

No new services needed. The controller delegates to:
- `GitLabSnapshotService.getLatestSnapshotAsRelease()` for snapshot data (already has GitHub primary -> GitLab fallback logic with Caffeine cache, 5-minute TTL)
- `SquidexContentService` methods for stable release data
- Existing `GitHubReleaseService` for listing multiple snapshots

### Configuration

No changes to `application.properties`. The API uses the same GitHub/GitLab/Squidex configuration already present. The springdoc dependency auto-configures the OpenAPI endpoints.

## Launcher Architecture

### Project structure (single Rust crate)

```
jipipe-launcher/
├── Cargo.toml
├── src/
│   ├── main.rs              # Entry point, arg parsing, mode detection
│   ├── api.rs               # HTTP client for CMS API (fetch latest snapshot)
│   ├── config.rs            # Settings persistence (JSON), install paths
│   ├── download.rs          # Download with progress, mirror fallback
│   ├── archive.rs           # Extract zip/tar.gz
│   ├── instance.rs          # Installed instance management
│   ├── launcher.rs          # Spawn Jaunch executable
│   ├── gui.rs               # egui window: brand, progress, messages
│   └── platform.rs          # OS detection, paths, executable names
├── packaging/
│   ├── nsis/                # Windows NSIS installer template
│   ├── appimage/            # Linux AppImage template
│   ├── macos/               # macOS app bundle template
│   └── build-packages.sh    # CI packaging script
├── .gitlab-ci.yml           # CI pipeline
└── assets/
    ├── icon.ico
    ├── icon.svg
    └── splash.png
```

### Threading model

The launcher uses two threads:
- **Main thread:** Runs the egui event loop, renders the GUI, handles user input.
- **Worker thread:** Performs network requests (API call, download), archive extraction, and instance swap. Reports progress back to the main thread via an `mpsc::channel`.

The main thread polls the channel receiver on each frame (egui repaints at ~60fps). Channel messages include: `CheckingForUpdates`, `DownloadProgress { downloaded, total }`, `Extracting`, `Done(SnapshotInfo)`, `Error(LauncherError)`, `Cancelled`.

The worker thread is spawned when the launcher starts. The Cancel button in the GUI sends a cancel signal (via a shared `Arc<AtomicBool>`) that the download loop checks between chunk reads.

### Module responsibilities

- **`main.rs`**: Parse command-line arguments (`--mode jipipe|imagej`), detect mode from binary name, initialize the GUI, drive the state machine.
- **`api.rs`**: HTTP client that calls `GET /api/snapshots/latest` on the CMS website. Returns a `SnapshotInfo` struct with version, download URLs (filtered by OS), and release date. Uses `reqwest` with a short timeout (10 seconds) for the API check.
- **`config.rs`**: Loads and saves `settings.json` from the platform-specific data directory. Stores API base URL, installed version, installed path, and last-checked timestamp.
- **`download.rs`**: Downloads a file from a URL with progress reporting. If the primary URL fails, tries the mirror URL. Downloads to a temp file first, then moves to the final location.
- **`archive.rs`**: Extracts `.zip` (Windows/macOS) and `.tar.gz` (Linux) archives to a target directory. Uses `zip` crate for ZIP and `flate2`+`tar` for tar.gz.
- **`instance.rs`**: Manages the installed instance directory. Tracks installed version, finds the instance directory, and supports atomic replacement (extract to temp, then swap). Designed with a trait/interface that can be extended to multiple instances in the future.
- **`launcher.rs`**: Spawns the Jaunch executable inside the instance directory with the correct arguments. JIPipe mode spawns `jipipe-{platform}` executable. ImageJ mode spawns `fiji-{platform}` or `ImageJ-{platform}` executable.
- **`gui.rs`**: egui (eframe) window with JIPipe branding. Shows different states: checking, downloading (with progress bar), extracting, launching, offline, error. 480x320 non-resizable centered window.
- **`platform.rs`**: Detects the current OS, provides platform-specific paths (data directory, instance directory), and maps OS to the correct Jaunch executable name and download URL filter.

### Startup flow

1. Determine mode from binary name or `--mode` flag (`jipipe` or `imagej`)
2. Load config (settings JSON from platform-specific data directory)
3. Show egui window with JIPipe branding
4. Try to reach `GET /api/snapshots/latest` at `https://jipipe.hki-jena.de`
5. **If API reachable:** Compare latest snapshot version with installed version
   - If newer available: show download progress, extract to temp directory, atomically swap with instance directory, update config
   - If up-to-date: skip to launch
6. **If API unreachable:** Check if an instance is installed locally
   - If yes: launch it (show "Offline mode" notice briefly)
   - If no: show error "Please check your internet connection" with Retry and Close buttons
7. Launch JIPipe or ImageJ/Fiji via the Jaunch executable inside the instance directory
8. Exit the launcher

### Config file

Stored as `JIPipeLauncher/settings.json` in the platform-specific data directory:

```json
{
  "api_base_url": "https://jipipe.hki-jena.de",
  "installed_version": "6.0.0-snapshot123",
  "installed_path": "/home/user/.local/share/JIPipeLauncher/instances/snapshot",
  "last_checked": "2026-09-14T10:00:00Z"
}
```

### Instance storage

Platform-specific data directories:

| Platform | Data directory | Instance directory |
|----------|---------------|-------------------|
| Windows | `%APPDATA%\JIPipeLauncher` | `%APPDATA%\JIPipeLauncher\instances\snapshot` |
| Linux | `~/.local/share/JIPipeLauncher` | `~/.local/share/JIPipeLauncher\instances\snapshot` |
| macOS | `~/Library/Application Support/JIPipeLauncher` | `~/Library/Application Support/JIPipeLauncher/instances/snapshot` |

The downloaded tar.gz/zip is extracted to `instances/snapshot-temp/`, then atomically swapped with `instances/snapshot/` (old directory renamed to `snapshot-old`, temp renamed to `snapshot`, old directory deleted). This ensures the previous instance remains intact if extraction fails.

### Mode handling

- Binary name `jipipe-snapshot` (or symlink/renamed copy) -> JIPipe mode
- Binary name `imagej-jipipe-snapshot` -> ImageJ mode
- Fallback: `--mode jipipe` or `--mode imagej` CLI flag
- Default (if name doesn't match): JIPipe mode

### Launch command

- **JIPipe mode:** Spawn `<instance_dir>/jipipe-linux-x64` (Linux), `<instance_dir>/jipipe-windows-x64-gui.exe` (Windows), `<instance_dir>/jipipe-macos-arm64` (macOS ARM64)
- **ImageJ mode:** Spawn `<instance_dir>/fiji-linux-x64` (Linux), `<instance_dir>/ImageJ-win64.exe` (Windows), `<instance_dir>/Contents/MacOS/ImageJ-macosx` (macOS)

The launcher spawns the Jaunch executable as a detached process and exits immediately.

## GUI Design (egui)

A single small window (480x320 pixels), non-resizable, centered, with the JIPipe icon in the title bar. No menu bar.

### States

1. **Checking for updates:** Shows JIPipe logo, "Checking for latest snapshot..." text, and a progress spinner.
2. **Downloading:** Shows JIPipe logo, version string, progress bar with percentage and byte count (e.g., "12.3 MB / 27.1 MB"), and a Cancel button.
3. **Extracting:** Shows JIPipe logo, "Installing..." text, and an indeterminate progress bar.
4. **Launching:** Shows JIPipe logo, "Launching JIPipe..." text briefly, then the launcher exits.
5. **Offline mode:** Shows JIPipe logo, "Offline mode" header, "Launching installed version {version}" text, then launches and exits.
6. **Error (no internet, no instance):** Shows JIPipe logo, error message "Cannot connect to server. No JIPipe snapshot is installed. Please check your internet connection and try again.", with Retry and Close buttons.
7. **Error (download failed):** Shows JIPipe logo, error message with details, with Retry and Close buttons.
8. **Up to date:** Shows JIPipe logo, "JIPipe {version} is up to date." briefly, then launches and exits.

The window does not ask for close confirmation except during download (Cancel button aborts the download). Once JIPipe launches, the launcher exits immediately.

## CI/CD and Packaging

### GitLab CI pipeline (`.gitlab-ci.yml`)

Three platform jobs running in parallel:

| Job | Runner | Produces |
|-----|--------|----------|
| `build-linux` | Linux Docker | `jipipe-launcher-linux-x64.tar.gz` + `jipipe-launcher-linux-x64.AppImage` |
| `build-windows` | Windows | `jipipe-launcher-win64.zip` + `jipipe-launcher-win64-installer.exe` (NSIS) |
| `build-macos` | macOS | `jipipe-launcher-macos.zip` (app bundle) |

### Build steps per platform

1. `cargo build --release` produces the native binary
2. Copy binary + assets into packaging template
3. Platform-specific packaging:
   - **Linux:** Create tar.gz containing the binary and a `create-application-launcher.sh` script; build AppImage using `appimagetool` with a `.desktop` file and AppRun script
   - **Windows:** Create portable zip containing the binary; run `makensis` with an NSIS script that installs the binary, creates Start Menu shortcuts for both "JIPipe Snapshot" and "ImageJ (JIPipe Snapshot)", and optional desktop icons
   - **macOS:** Create `.app` bundle with `Info.plist`, icon, and two helper scripts/symlinks for the two modes

### NSIS installer behavior

- Per-user install to `$LocalAppData\JIPipeLauncher`
- Creates two Start Menu shortcuts: "JIPipe Snapshot" (launches with JIPipe mode) and "ImageJ (JIPipe Snapshot)" (launches with ImageJ mode)
- Optional desktop icons (checkbox, checked by default)
- Uninstaller that removes the binary, shortcuts, and config
- No admin rights required (`RequestExecutionLevel user`)

### AppImage behavior

- Single AppImage file that runs the launcher
- Desktop integration via AppImage's built-in `.desktop` support
- The AppImage runs in JIPipe mode by default; ImageJ mode is available via `--mode imagej` flag or a wrapper script

### macOS app bundle

- `JIPipe Launcher.app` bundle
- Contains the launcher binary
- Two helper scripts/aliases: "JIPipe Snapshot" and "ImageJ (JIPipe Snapshot)" that invoke the binary with the appropriate `--mode` flag

### Version detection

The launcher binary version is set from Cargo.toml's `version` field. Git tags (e.g., `v1.0.0`) trigger release CI builds that attach the packaged artifacts to the GitLab release.

## Dependencies

### Rust dependencies (Cargo.toml)

| Crate | Purpose |
|-------|---------|
| `eframe` / `egui` | GUI framework (main thread) |
| `reqwest` (blocking, rustls) | HTTP client for API calls and file downloads (run on worker thread) |
| `serde` / `serde_json` | JSON serialization for API responses and config file |
| `zip` | Extract .zip archives (Windows/macOS packages) |
| `flate2` + `tar` | Extract .tar.gz archives (Linux packages) |
| `dirs` | Platform-specific data directories |
| `std::sync::mpsc` | Channel for progress reporting from worker thread to GUI thread |

### CMS website dependencies

| Dependency | Purpose |
|-----------|---------|
| `springdoc-openapi-starter-webmvc-ui` | Auto-generate OpenAPI 3 spec and Swagger UI |

## Error Handling

### Strategy

Use `Result<T, LauncherError>` throughout. `LauncherError` is an enum:

```rust
enum LauncherError {
    Network(String),        // Cannot reach API server
    Api(String),            // API returned error or malformed response
    Download(String),       // Download failed (both primary and mirror)
    Extraction(String),     // Archive extraction failed
    Config(String),         // Config file read/write error
    Launch(String),         // Failed to spawn Jaunch executable
    NoInstanceInstalled,    // No local instance and no network
}
```

### Error recovery

- **Network errors during API query:** Fall back to installed instance. If none installed, show error with Retry button.
- **Download errors:** Try mirror URL. If mirror also fails, show error with Retry button. Previous instance remains intact.
- **Extraction errors:** Show error. Previous instance remains intact (atomic swap strategy).
- **Launch errors:** Show error with details. The instance is installed but the Jaunch executable could not be started.
- **Config errors:** Use default config values, log a warning. Non-fatal.

### Download strategy

1. Get download URL from API response, filtered by OS:
   - Linux: prefer `*Linux64.tar.gz`
   - Windows: prefer `*Win64.zip` (portable, not the installer - the launcher extracts the package, not runs an installer)
   - macOS: prefer `*macOS*.zip`
2. Download to a temp file with progress reporting
3. If primary URL fails, try mirror URL
4. On success, extract to `instances/snapshot-temp/`
5. Atomically swap: rename `instances/snapshot` to `instances/snapshot-old`, rename `instances/snapshot-temp` to `instances/snapshot`, delete `instances/snapshot-old`
6. Clean up temp files
7. Update config with new version and path

## Testing

### Unit tests

- `api.rs`: Mock HTTP server, test JSON parsing, test version comparison
- `config.rs`: Test load/save round-trip, test default values
- `archive.rs`: Test extraction of sample zip and tar.gz files
- `instance.rs`: Test atomic swap logic, test version tracking
- `platform.rs`: Test OS detection (mocked), test path generation

### Integration tests

- Full flow: mock API -> download mock package -> extract -> verify instance -> verify launch command
- Offline flow: no API -> detect installed instance -> verify launch command
- Error flow: no API, no instance -> verify error state

### CMS website tests

- New `ApiControllerTest` (`@WebMvcTest`) testing all endpoints with mocked services
- Verify JSON response structure matches the expected schema
- Verify pagination parameters work correctly
- Verify OpenAPI spec is generated (springdoc auto-configuration)
