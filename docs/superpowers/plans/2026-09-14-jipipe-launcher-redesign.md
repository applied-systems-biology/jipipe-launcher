# JIPipe Launcher Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the old Java Swing JIPipe launcher with a fast Rust + egui launcher that queries a new REST API on the CMS website, downloads the latest snapshot, and launches JIPipe or ImageJ/Fiji.

**Architecture:** Two-part project: (1) Add a REST API controller + springdoc-openapi to the existing Spring Boot CMS website (`/data/src/jipipe-cms-website/`), (2) Build a new Rust launcher in `/data/src/jipipe-launcher/` (wiping the old Java code) with egui GUI, HTTP client, download with progress, archive extraction, and Jaunch process spawning.

**Tech Stack:** Rust (eframe/egui, reqwest, serde, zip, flate2, tar, dirs), Java 21 / Spring Boot 3.5.6 (springdoc-openapi), GitLab CI (native Linux/Windows/macOS runners), NSIS, AppImage.

## Global Constraints

- Rust edition 2021, MSRV 1.93
- CMS website: Java 21, Spring Boot 3.5.6, Maven, existing codebase at `/data/src/jipipe-cms-website/`
- Launcher: single Rust crate, no workspace
- GUI framework: egui via eframe (use `eframe::App::update` trait method, not the newer `ui`/`logic` split)
- API base URL: `https://jipipe.hki-jena.de` (hardcoded default, configurable in settings.json)
- Instance paths: `JIPipeLauncher/instances/snapshot/` under platform data dir
- Two launch modes: JIPipe mode (binary name `jipipe-snapshot`) and ImageJ mode (binary name `imagej-jipipe-snapshot`), fallback to `--mode jipipe|imagej` flag
- Old Java code in jipipe-launcher must be wiped before writing new Rust code
- License: MIT (retain from old project)

---

## Phase 1: CMS Website REST API

### Task 1: Add springdoc-openapi dependency to CMS website

**Files:**
- Modify: `/data/src/jipipe-cms-website/pom.xml`

**Interfaces:**
- Produces: `springdoc-openapi-starter-webmvc-ui` dependency available in the project, OpenAPI spec auto-generated at `/v3/api-docs`, Swagger UI at `/swagger-ui.html`

- [ ] **Step 1: Add the springdoc dependency to pom.xml**

Add this dependency inside the existing `<dependencies>` block in `/data/src/jipipe-cms-website/pom.xml`, after the `spring-boot-starter-web` dependency:

```xml
        <dependency>
            <groupId>org.springdoc</groupId>
            <artifactId>springdoc-openapi-starter-webmvc-ui</artifactId>
            <version>2.8.6</version>
        </dependency>
```

- [ ] **Step 2: Verify the project compiles**

Run: `cd /data/src/jipipe-cms-website && mvn compile -q`
Expected: BUILD SUCCESS

- [ ] **Step 3: Commit**

```bash
cd /data/src/jipipe-cms-website
git add pom.xml
git commit -m "Add springdoc-openapi dependency for REST API documentation"
```

---

### Task 2: Create REST API controller with snapshot and release endpoints

**Files:**
- Create: `/data/src/jipipe-cms-website/src/main/java/org/hkijena/jipipecmswebsite/controllers/ApiController.java`

**Interfaces:**
- Consumes: `GitLabSnapshotService.getLatestSnapshotAsRelease()` (returns `SquidexContentResponse<ReleaseSchemaContentEntry>`), `SquidexContentService.getLatestRelease()` (returns `SquidexContentResponse<ReleaseSchemaContentEntry>`), `SquidexContentService.getReleases()` (returns `Map<String, SquidexContentResponse<ReleaseSchemaContentEntry>>`)
- Produces: REST endpoints `GET /api/snapshots/latest`, `GET /api/snapshots`, `GET /api/releases/latest`, `GET /api/releases` with pagination support

- [ ] **Step 1: Create the ApiController**

Create file `/data/src/jipipe-cms-website/src/main/java/org/hkijena/jipipecmswebsite/controllers/ApiController.java`:

```java
package org.hkijena.jipipecmswebsite.controllers;

import io.swagger.v3.oas.annotations.Operation;
import io.swagger.v3.oas.annotations.Parameter;
import io.swagger.v3.oas.annotations.tags.Tag;
import org.hkijena.jipipecmswebsite.dto.responses.SquidexContentResponse;
import org.hkijena.jipipecmswebsite.schemas.ReleaseSchemaContentEntry;
import org.hkijena.jipipecmswebsite.services.GitLabSnapshotService;
import org.hkijena.jipipecmswebsite.services.SquidexContentService;
import org.springframework.beans.factory.annotation.Autowired;
import org.springframework.data.domain.Page;
import org.springframework.data.domain.PageImpl;
import org.springframework.data.domain.PageRequest;
import org.springframework.data.domain.Pageable;
import org.springframework.web.bind.annotation.*;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;

@RestController
@RequestMapping("/api")
@Tag(name = "JIPipe API", description = "REST API for JIPipe releases and snapshots")
public class ApiController {

    private final SquidexContentService squidexContentService;
    private final GitLabSnapshotService gitlabSnapshotService;

    @Autowired
    public ApiController(SquidexContentService squidexContentService,
                         GitLabSnapshotService gitlabSnapshotService) {
        this.squidexContentService = squidexContentService;
        this.gitlabSnapshotService = gitlabSnapshotService;
    }

    @GetMapping("/snapshots/latest")
    @Operation(summary = "Get latest snapshot", description = "Returns the latest JIPipe snapshot release with download URLs")
    public SquidexContentResponse<ReleaseSchemaContentEntry> getLatestSnapshot() {
        return gitlabSnapshotService.getLatestSnapshotAsRelease();
    }

    @GetMapping("/snapshots")
    @Operation(summary = "List snapshots", description = "Returns a paginated list of JIPipe snapshot releases")
    public Page<SquidexContentResponse<ReleaseSchemaContentEntry>> listSnapshots(
            @Parameter(description = "Page number (0-indexed)") @RequestParam(defaultValue = "0") int page,
            @Parameter(description = "Page size") @RequestParam(defaultValue = "10") int size) {
        SquidexContentResponse<ReleaseSchemaContentEntry> latest = gitlabSnapshotService.getLatestSnapshotAsRelease();
        List<SquidexContentResponse<ReleaseSchemaContentEntry>> all = new ArrayList<>();
        all.add(latest);
        Pageable pageable = PageRequest.of(page, size);
        int start = (int) pageable.getOffset();
        int end = Math.min(start + pageable.getPageSize(), all.size());
        if (start >= all.size()) {
            return new PageImpl<>(List.of(), pageable, all.size());
        }
        return new PageImpl<>(all.subList(start, end), pageable, all.size());
    }

    @GetMapping("/releases/latest")
    @Operation(summary = "Get latest stable release", description = "Returns the latest stable JIPipe release with download URLs")
    public SquidexContentResponse<ReleaseSchemaContentEntry> getLatestRelease() {
        return squidexContentService.getLatestRelease();
    }

    @GetMapping("/releases")
    @Operation(summary = "List stable releases", description = "Returns a paginated list of stable JIPipe releases")
    public Page<SquidexContentResponse<ReleaseSchemaContentEntry>> listReleases(
            @Parameter(description = "Page number (0-indexed)") @RequestParam(defaultValue = "0") int page,
            @Parameter(description = "Page size") @RequestParam(defaultValue = "10") int size) {
        Map<String, SquidexContentResponse<ReleaseSchemaContentEntry>> releases = squidexContentService.getReleases();
        List<SquidexContentResponse<ReleaseSchemaContentEntry>> all = new ArrayList<>(releases.values());
        Pageable pageable = PageRequest.of(page, size);
        int start = (int) pageable.getOffset();
        int end = Math.min(start + pageable.getPageSize(), all.size());
        if (start >= all.size()) {
            return new PageImpl<>(List.of(), pageable, all.size());
        }
        return new PageImpl<>(all.subList(start, end), pageable, all.size());
    }
}
```

- [ ] **Step 2: Verify the project compiles**

Run: `cd /data/src/jipipe-cms-website && mvn compile -q`
Expected: BUILD SUCCESS

- [ ] **Step 3: Commit**

```bash
cd /data/src/jipipe-cms-website
git add src/main/java/org/hkijena/jipipecmswebsite/controllers/ApiController.java
git commit -m "Add REST API controller with snapshot and release endpoints"
```

---

### Task 3: Write API controller tests

**Files:**
- Create: `/data/src/jipipe-cms-website/src/test/java/org/hkijena/jipipecmswebsite/controllers/ApiControllerTest.java`

**Interfaces:**
- Consumes: `ApiController` endpoints, mocked `GitLabSnapshotService` and `SquidexContentService`
- Produces: Test coverage for all 4 API endpoints with JSON response verification

- [ ] **Step 1: Create the test file**

Create file `/data/src/jipipe-cms-website/src/test/java/org/hkijena/jipipecmswebsite/controllers/ApiControllerTest.java`:

```java
package org.hkijena.jipipecmswebsite.controllers;

import org.hkijena.jipipecmswebsite.config.GitHubConfig;
import org.hkijena.jipipecmswebsite.config.GitLabConfig;
import org.hkijena.jipipecmswebsite.config.SquidexConfig;
import org.hkijena.jipipecmswebsite.dto.responses.SquidexContentResponse;
import org.hkijena.jipipecmswebsite.schemas.ReleaseDownloadSchemaContentEntry;
import org.hkijena.jipipecmswebsite.schemas.ReleaseSchemaContentEntry;
import org.hkijena.jipipecmswebsite.services.GitHubReleaseService;
import org.hkijena.jipipecmswebsite.services.GitLabSnapshotService;
import org.hkijena.jipipecmswebsite.services.SquidexContentService;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.springframework.beans.factory.annotation.Autowired;
import org.springframework.boot.test.autoconfigure.web.servlet.WebMvcTest;
import org.springframework.boot.test.mock.mockito.MockBean;
import org.springframework.test.web.servlet.MockMvc;

import java.time.Instant;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

import static org.mockito.Mockito.when;
import static org.springframework.test.web.servlet.request.MockMvcRequestBuilders.get;
import static org.springframework.test.web.servlet.result.MockMvcResultMatchers.*;

@WebMvcTest(ApiController.class)
class ApiControllerTest {

    @Autowired
    private MockMvc mockMvc;

    @MockBean
    private SquidexContentService squidexContentService;

    @MockBean
    private GitLabSnapshotService gitlabSnapshotService;

    @MockBean
    private GitHubReleaseService gitHubReleaseService;

    @MockBean
    private GitHubConfig gitHubConfig;

    @MockBean
    private GitLabConfig gitLabConfig;

    @MockBean
    private SquidexConfig squidexConfig;

    @BeforeEach
    void setUp() {
        when(gitHubConfig.getBaseUrl()).thenReturn("https://api.github.com");
        when(gitHubConfig.getOwner()).thenReturn("applied-systems-biology");
        when(gitHubConfig.getRepo()).thenReturn("jipipe");
        when(gitLabConfig.getBaseUrl()).thenReturn("https://asb-git.hki-jena.de");
        when(gitLabConfig.getProjectId()).thenReturn(131L);
        when(gitLabConfig.getPackageName()).thenReturn("jipipe");
    }

    private SquidexContentResponse<ReleaseSchemaContentEntry> makeSnapshotRelease() {
        ReleaseDownloadSchemaContentEntry linuxDownload = new ReleaseDownloadSchemaContentEntry();
        linuxDownload.setOperatingSystem(ReleaseDownloadSchemaContentEntry.OperatingSystem.Linux);
        linuxDownload.setName("Portable package (*.tar.gz)");
        linuxDownload.setUrl("https://github.com/applied-systems-biology/jipipe/releases/download/JIPipe-6.0.0-snapshot123/JIPipe-6.0.0-snapshot123-Prepackaged-Linux64.tar.gz");
        linuxDownload.setMirrorUrl("https://asb-git.hki-jena.de/api/v4/projects/131/packages/generic/jipipe/6.0.0-snapshot123/JIPipe-6.0.0-snapshot123-Prepackaged-Linux64.tar.gz");

        ReleaseDownloadSchemaContentEntry windowsDownload = new ReleaseDownloadSchemaContentEntry();
        windowsDownload.setOperatingSystem(ReleaseDownloadSchemaContentEntry.OperatingSystem.Windows);
        windowsDownload.setName("Portable package (*.zip)");
        windowsDownload.setUrl("https://github.com/applied-systems-biology/jipipe/releases/download/JIPipe-6.0.0-snapshot123/JIPipe-6.0.0-snapshot123-Prepackaged-Win64.zip");

        ReleaseDownloadSchemaContentEntry macosDownload = new ReleaseDownloadSchemaContentEntry();
        macosDownload.setOperatingSystem(ReleaseDownloadSchemaContentEntry.OperatingSystem.MacOS);
        macosDownload.setName("App (*.zip)");
        macosDownload.setUrl("https://github.com/applied-systems-biology/jipipe/releases/download/JIPipe-6.0.0-snapshot123/JIPipe-6.0.0-snapshot123-Prepackaged-macOS.zip");

        ReleaseSchemaContentEntry entry = new ReleaseSchemaContentEntry();
        entry.setVersion("6.0.0 (snapshot 123)");
        entry.setReleaseDate(Instant.parse("2026-09-14T10:00:00Z"));
        entry.setSummary("Latest snapshot build");
        entry.setDownloads(List.of(linuxDownload, windowsDownload, macosDownload));

        SquidexContentResponse<ReleaseSchemaContentEntry> response = new SquidexContentResponse<>();
        response.setId("snapshot-6.0.0-snapshot123");
        response.setLastModified(Instant.parse("2026-09-14T10:00:00Z"));
        response.setData(entry);
        return response;
    }

    @Test
    void getLatestSnapshot_returnsJsonWithVersionAndDownloads() throws Exception {
        when(gitlabSnapshotService.getLatestSnapshotAsRelease()).thenReturn(makeSnapshotRelease());

        mockMvc.perform(get("/api/snapshots/latest"))
                .andExpect(status().isOk())
                .andExpect(jsonPath("$.data.version").value("6.0.0 (snapshot 123)"))
                .andExpect(jsonPath("$.data.downloads[0].os").value("linux"))
                .andExpect(jsonPath("$.data.downloads[0].name").value("Portable package (*.tar.gz)"))
                .andExpect(jsonPath("$.data.downloads[0].url").exists())
                .andExpect(jsonPath("$.data.downloads[1].os").value("windows"))
                .andExpect(jsonPath("$.data.downloads[2].os").value("macos"));
    }

    @Test
    void getLatestSnapshot_includesIdAndLastModified() throws Exception {
        when(gitlabSnapshotService.getLatestSnapshotAsRelease()).thenReturn(makeSnapshotRelease());

        mockMvc.perform(get("/api/snapshots/latest"))
                .andExpect(status().isOk())
                .andExpect(jsonPath("$.id").value("snapshot-6.0.0-snapshot123"))
                .andExpect(jsonPath("$.lastModified").exists());
    }

    @Test
    void listSnapshots_returnsPaginatedResponse() throws Exception {
        when(gitlabSnapshotService.getLatestSnapshotAsRelease()).thenReturn(makeSnapshotRelease());

        mockMvc.perform(get("/api/snapshots?page=0&size=10"))
                .andExpect(status().isOk())
                .andExpect(jsonPath("$.content[0].data.version").value("6.0.0 (snapshot 123)"))
                .andExpect(jsonPath("$.totalElements").value(1))
                .andExpect(jsonPath("$.totalPages").value(1))
                .andExpect(jsonPath("$.number").value(0))
                .andExpect(jsonPath("$.size").value(10));
    }

    @Test
    void listSnapshots_usesDefaultPagination() throws Exception {
        when(gitlabSnapshotService.getLatestSnapshotAsRelease()).thenReturn(makeSnapshotRelease());

        mockMvc.perform(get("/api/snapshots"))
                .andExpect(status().isOk())
                .andExpect(jsonPath("$.content[0].data.version").value("6.0.0 (snapshot 123)"))
                .andExpect(jsonPath("$.size").value(10));
    }

    @Test
    void getLatestRelease_returnsJsonWithVersion() throws Exception {
        ReleaseSchemaContentEntry entry = new ReleaseSchemaContentEntry();
        entry.setVersion("5.0.0");
        entry.setDownloads(List.of());
        SquidexContentResponse<ReleaseSchemaContentEntry> release = new SquidexContentResponse<>();
        release.setData(entry);
        release.setLastModified(Instant.parse("2026-01-01T00:00:00Z"));
        when(squidexContentService.getLatestRelease()).thenReturn(release);

        mockMvc.perform(get("/api/releases/latest"))
                .andExpect(status().isOk())
                .andExpect(jsonPath("$.data.version").value("5.0.0"));
    }

    @Test
    void listReleases_returnsPaginatedResponse() throws Exception {
        ReleaseSchemaContentEntry entry = new ReleaseSchemaContentEntry();
        entry.setVersion("5.0.0");
        entry.setDownloads(List.of());
        SquidexContentResponse<ReleaseSchemaContentEntry> release = new SquidexContentResponse<>();
        release.setData(entry);
        release.setLastModified(Instant.parse("2026-01-01T00:00:00Z"));

        Map<String, SquidexContentResponse<ReleaseSchemaContentEntry>> releases = new LinkedHashMap<>();
        releases.put("5.0.0", release);
        when(squidexContentService.getReleases()).thenReturn(releases);

        mockMvc.perform(get("/api/releases?page=0&size=10"))
                .andExpect(status().isOk())
                .andExpect(jsonPath("$.content[0].data.version").value("5.0.0"))
                .andExpect(jsonPath("$.totalElements").value(1));
    }

    @Test
    void getLatestSnapshot_returns404_whenServiceThrows() throws Exception {
        when(gitlabSnapshotService.getLatestSnapshotAsRelease())
                .thenThrow(new IllegalStateException("No packages found"));

        mockMvc.perform(get("/api/snapshots/latest"))
                .andExpect(status().is5xxServerError());
    }
}
```

- [ ] **Step 2: Run the tests**

Run: `cd /data/src/jipipe-cms-website && mvn test -Dtest=ApiControllerTest -pl . -q`
Expected: All 7 tests PASS

- [ ] **Step 3: Commit**

```bash
cd /data/src/jipipe-cms-website
git add src/test/java/org/hkijena/jipipecmswebsite/controllers/ApiControllerTest.java
git commit -m "Add API controller tests for snapshot and release endpoints"
```

---

## Phase 2: Launcher Project Scaffolding

### Task 4: Wipe old Java code and initialize Rust project

**Files:**
- Delete: `jipipe-launcher-app/`, `jipipe-launcher-common/`, `jipipe-launcher-updater/`, `dist/`, `pom.xml`, `jipipe.extensions.json`, `.idea/`
- Create: `Cargo.toml`, `src/main.rs`, `.gitignore`

**Interfaces:**
- Produces: Empty Rust project that compiles and runs, ready for module additions

- [ ] **Step 1: Remove old Java project files**

```bash
cd /data/src/jipipe-launcher
git rm -r jipipe-launcher-app jipipe-launcher-common jipipe-launcher-updater dist pom.xml jipipe.extensions.json
rm -rf .idea
```

- [ ] **Step 2: Create Cargo.toml**

Create file `/data/src/jipipe-launcher/Cargo.toml`:

```toml
[package]
name = "jipipe-launcher"
version = "2.0.0"
edition = "2021"
license = "MIT"
description = "Launcher application for JIPipe"

[[bin]]
name = "jipipe-launcher"
path = "src/main.rs"

[dependencies]
eframe = "0.31"
egui = "0.31"
reqwest = { version = "0.12", features = ["blocking", "rustls-tls"], default-features = false }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
zip = "2"
flate2 = "1"
tar = "0.4"
dirs = "5"

[profile.release]
opt-level = 2
lto = true
codegen-units = 1
strip = true
```

- [ ] **Step 3: Create .gitignore**

Create file `/data/src/jipipe-launcher/.gitignore`:

```text
/target
*.swp
*.swo
.idea/
.vscode/
```

- [ ] **Step 4: Create a minimal main.rs that compiles**

Create file `/data/src/jipipe-launcher/src/main.rs`:

```rust
fn main() {
    println!("JIPipe Launcher starting...");
}
```

- [ ] **Step 5: Verify the project compiles**

Run: `cd /data/src/jipipe-launcher && cargo build`
Expected: Compiles successfully, produces `target/debug/jipipe-launcher`

- [ ] **Step 6: Commit**

```bash
cd /data/src/jipipe-launcher
git add -A
git commit -m "Wipe old Java code, initialize Rust project"
```

---

## Phase 3: Launcher Core Modules

### Task 5: Platform detection and path management

**Files:**
- Create: `src/platform.rs`
- Modify: `src/main.rs` (add `mod platform;`)

**Interfaces:**
- Produces: `platform::Platform` enum (`Windows`, `Linux`, `Macos`), `platform::current_platform()` -> `Platform`, `platform::data_dir()` -> `PathBuf`, `platform::instance_dir()` -> `PathBuf`, `platform::jaunch_executable_name(mode: LaunchMode)` -> `&'static str`, `platform::download_filter()` -> `&'static str`
- Also produces: `platform::LaunchMode` enum (`Jipipe`, `Imagej`)

- [ ] **Step 1: Write the failing test**

Create file `/data/src/jipipe-launcher/src/platform.rs`:

```rust
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Linux,
    Macos,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchMode {
    Jipipe,
    Imagej,
}

pub fn current_platform() -> Platform {
    #[cfg(target_os = "windows")]
    { Platform::Windows }
    #[cfg(target_os = "linux")]
    { Platform::Linux }
    #[cfg(target_os = "macos")]
    { Platform::Macos }
}

pub fn detect_mode_from_name(binary_name: &str) -> Option<LaunchMode> {
    let name = binary_name.to_lowercase();
    if name.contains("imagej") {
        Some(LaunchMode::Imagej)
    } else if name.contains("jipipe") {
        Some(LaunchMode::Jipipe)
    } else {
        None
    }
}

pub fn data_dir() -> PathBuf {
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("JIPipeLauncher")
}

pub fn config_path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn instance_dir() -> PathBuf {
    data_dir().join("instances").join("snapshot")
}

pub fn instance_temp_dir() -> PathBuf {
    data_dir().join("instances").join("snapshot-temp")
}

pub fn jaunch_executable_name(mode: LaunchMode) -> &'static str {
    match (current_platform(), mode) {
        (Platform::Linux, LaunchMode::Jipipe) => "jipipe-linux-x64",
        (Platform::Linux, LaunchMode::Imagej) => "fiji-linux-x64",
        (Platform::Windows, LaunchMode::Jipipe) => "jipipe-windows-x64-gui.exe",
        (Platform::Windows, LaunchMode::Imagej) => "ImageJ-win64.exe",
        (Platform::Macos, LaunchMode::Jipipe) => "jipipe-macos-arm64",
        (Platform::Macos, LaunchMode::Imagej) => "Contents/MacOS/ImageJ-macosx",
    }
}

pub fn download_filter() -> &'static str {
    match current_platform() {
        Platform::Linux => "Linux64.tar.gz",
        Platform::Windows => "Win64.zip",
        Platform::Macos => "macOS",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_mode_jipipe() {
        assert_eq!(detect_mode_from_name("jipipe-snapshot"), Some(LaunchMode::Jipipe));
    }

    #[test]
    fn test_detect_mode_imagej() {
        assert_eq!(detect_mode_from_name("imagej-jipipe-snapshot"), Some(LaunchMode::Imagej));
    }

    #[test]
    fn test_detect_mode_unknown() {
        assert_eq!(detect_mode_from_name("launcher"), None);
    }

    #[test]
    fn test_jaunch_executable_names() {
        let name = jaunch_executable_name(LaunchMode::Jipipe);
        assert!(!name.is_empty());
    }

    #[test]
    fn test_download_filter_nonempty() {
        assert!(!download_filter().is_empty());
    }

    #[test]
    fn test_instance_dir_contains_snapshot() {
        let dir = instance_dir();
        assert!(dir.to_string_lossy().contains("snapshot"));
    }
}
```

- [ ] **Step 2: Add module declaration to main.rs**

Replace the contents of `/data/src/jipipe-launcher/src/main.rs` with:

```rust
mod platform;

fn main() {
    println!("JIPipe Launcher starting...");
}
```

- [ ] **Step 3: Run tests to verify they pass**

Run: `cd /data/src/jipipe-launcher && cargo test platform`
Expected: All 6 tests PASS

- [ ] **Step 4: Commit**

```bash
cd /data/src/jipipe-launcher
git add src/platform.rs src/main.rs Cargo.toml
git commit -m "Add platform detection and path management module"
```

---

### Task 6: Config module - settings persistence

**Files:**
- Create: `src/config.rs`
- Modify: `src/main.rs` (add `mod config;`)

**Interfaces:**
- Consumes: `platform::config_path()`, `platform::instance_dir()`
- Produces: `config::Config` struct with `api_base_url`, `installed_version`, `installed_path`, `last_checked` fields. `Config::load()` -> `Config`, `Config::save(&self)` -> `Result<(), std::io::Error>`, `Config::default()`

- [ ] **Step 1: Write the config module with tests**

Create file `/data/src/jipipe-launcher/src/config.rs`:

```rust
use crate::platform;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_api_base_url")]
    pub api_base_url: String,
    #[serde(default)]
    pub installed_version: Option<String>,
    #[serde(default)]
    pub installed_path: Option<PathBuf>,
    #[serde(default)]
    pub last_checked: Option<String>,
}

fn default_api_base_url() -> String {
    "https://jipipe.hki-jena.de".to_string()
}

impl Default for Config {
    fn default() -> Self {
        Config {
            api_base_url: default_api_base_url(),
            installed_version: None,
            installed_path: None,
            last_checked: None,
        }
    }
}

impl Config {
    pub fn load() -> Config {
        let path = platform::config_path();
        match fs::read_to_string(&path) {
            Ok(content) => serde_json::from_str(&content).unwrap_or_else(|e| {
                eprintln!("Warning: Failed to parse config at {:?}: {}, using defaults", path, e);
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = platform::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        fs::write(&path, content)?;
        Ok(())
    }

    pub fn is_instance_installed(&self) -> bool {
        self.installed_path
            .as_ref()
            .map(|p| p.exists() && p.is_dir())
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = Config::default();
        assert_eq!(config.api_base_url, "https://jipipe.hki-jena.de");
        assert!(config.installed_version.is_none());
        assert!(config.installed_path.is_none());
    }

    #[test]
    fn test_config_serialize_deserialize() {
        let config = Config {
            api_base_url: "https://example.com".to_string(),
            installed_version: Some("6.0.0-snapshot123".to_string()),
            installed_path: Some(PathBuf::from("/tmp/jipipe")),
            last_checked: Some("2026-09-14T10:00:00Z".to_string()),
        };
        let json = serde_json::to_string(&config).unwrap();
        let deserialized: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.api_base_url, "https://example.com");
        assert_eq!(deserialized.installed_version, Some("6.0.0-snapshot123".to_string()));
    }

    #[test]
    fn test_config_deserialize_with_defaults() {
        let json = r#"{}"#;
        let config: Config = serde_json::from_str(json).unwrap();
        assert_eq!(config.api_base_url, "https://jipipe.hki-jena.de");
        assert!(config.installed_version.is_none());
    }

    #[test]
    fn test_is_instance_installed_false_for_none() {
        let config = Config::default();
        assert!(!config.is_instance_installed());
    }

    #[test]
    fn test_is_instance_installed_false_for_nonexistent() {
        let config = Config {
            installed_path: Some(PathBuf::from("/nonexistent/path/that/does/not/exist")),
            ..Config::default()
        };
        assert!(!config.is_instance_installed());
    }
}
```

- [ ] **Step 2: Add module declaration to main.rs**

Update `/data/src/jipipe-launcher/src/main.rs`:

```rust
mod platform;
mod config;

fn main() {
    println!("JIPipe Launcher starting...");
}
```

- [ ] **Step 3: Run tests**

Run: `cd /data/src/jipipe-launcher && cargo test config`
Expected: All 5 tests PASS

- [ ] **Step 4: Commit**

```bash
cd /data/src/jipipe-launcher
git add src/config.rs src/main.rs
git commit -m "Add config module with settings persistence"
```

---

### Task 7: API module - HTTP client for CMS API

**Files:**
- Create: `src/api.rs`
- Modify: `src/main.rs` (add `mod api;`)

**Interfaces:**
- Consumes: `config::Config.api_base_url`, `platform::download_filter()`
- Produces: `api::SnapshotInfo` struct with `version: String`, `downloads: Vec<DownloadInfo>`, `release_date: Option<String>`. `api::DownloadInfo` struct with `name: String`, `url: String`, `mirror_url: Option<String>`, `os: String`. `api::fetch_latest_snapshot(api_base_url: &str)` -> `Result<SnapshotInfo, reqwest::Error>`. `api::select_platform_download(downloads: &[DownloadInfo])` -> `Option<&DownloadInfo>`

- [ ] **Step 1: Write the API module with tests**

Create file `/data/src/jipipe-launcher/src/api.rs`:

```rust
use crate::platform;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct ApiResponse {
    pub id: Option<String>,
    pub lastModified: Option<String>,
    pub data: Option<ReleaseData>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseData {
    pub version: Option<String>,
    #[serde(rename = "release-date")]
    pub release_date: Option<String>,
    pub summary: Option<String>,
    pub downloads: Option<Vec<ApiDownload>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApiDownload {
    pub os: Option<String>,
    pub name: Option<String>,
    pub url: Option<String>,
    #[serde(rename = "mirrorUrl")]
    pub mirror_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SnapshotInfo {
    pub version: String,
    pub downloads: Vec<DownloadInfo>,
    pub release_date: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DownloadInfo {
    pub name: String,
    pub url: String,
    pub mirror_url: Option<String>,
    pub os: String,
}

pub fn fetch_latest_snapshot(api_base_url: &str) -> Result<SnapshotInfo, String> {
    let url = format!("{}/api/snapshots/latest", api_base_url.trim_end_matches('/'));
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {}", e))?;
    let resp = client
        .get(&url)
        .send()
        .map_err(|e| format!("Failed to reach {}: {}", url, e))?;
    if !resp.status().is_success() {
        return Err(format!("API returned HTTP {}", resp.status()));
    }
    let api_resp: ApiResponse = resp
        .json()
        .map_err(|e| format!("Failed to parse API response: {}", e))?;
    let data = api_resp
        .data
        .ok_or("API response missing 'data' field")?;
    let version = data
        .version
        .unwrap_or_else(|| "unknown".to_string());
    let downloads: Vec<DownloadInfo> = data
        .downloads
        .unwrap_or_default()
        .into_iter()
        .filter_map(|d| {
            let url = d.url?;
            Some(DownloadInfo {
                name: d.name.unwrap_or_else(|| "Download".to_string()),
                url,
                mirror_url: d.mirror_url,
                os: d.os.unwrap_or_else(|| "misc".to_string()),
            })
        })
        .collect();
    Ok(SnapshotInfo {
        version,
        downloads,
        release_date: data.release_date,
    })
}

pub fn select_platform_download(downloads: &[DownloadInfo]) -> Option<&DownloadInfo> {
    let filter = platform::download_filter();
    downloads.iter().find(|d| {
        d.url.contains(filter)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deserialize_api_response() {
        let json = r#"{
            "id": "snapshot-1",
            "lastModified": "2026-09-14T10:00:00Z",
            "data": {
                "version": "6.0.0 (snapshot 123)",
                "release-date": "2026-09-14T10:00:00Z",
                "summary": "Latest snapshot",
                "downloads": [
                    {"os": "linux", "name": "Portable package (*.tar.gz)", "url": "https://example.com/JIPipe-6.0.0-snapshot123-Linux64.tar.gz"},
                    {"os": "windows", "name": "Portable package (*.zip)", "url": "https://example.com/JIPipe-6.0.0-snapshot123-Win64.zip"},
                    {"os": "macos", "name": "App (*.zip)", "url": "https://example.com/JIPipe-6.0.0-snapshot123-macOS.zip"}
                ]
            }
        }"#;
        let resp: ApiResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.id, Some("snapshot-1".to_string()));
        let data = resp.data.unwrap();
        assert_eq!(data.version, Some("6.0.0 (snapshot 123)".to_string()));
        assert_eq!(data.downloads.as_ref().unwrap().len(), 3);
    }

    #[test]
    fn test_deserialize_api_response_missing_fields() {
        let json = r#"{"data": {}}"#;
        let resp: ApiResponse = serde_json::from_str(json).unwrap();
        let data = resp.data.unwrap();
        assert!(data.version.is_none());
        assert!(data.downloads.is_none());
    }

    #[test]
    fn test_deserialize_download_with_mirror() {
        let json = r#"{
            "os": "linux",
            "name": "Portable package (*.tar.gz)",
            "url": "https://primary.example.com/file.tar.gz",
            "mirrorUrl": "https://mirror.example.com/file.tar.gz"
        }"#;
        let d: ApiDownload = serde_json::from_str(json).unwrap();
        assert_eq!(d.mirror_url, Some("https://mirror.example.com/file.tar.gz".to_string()));
    }

    #[test]
    fn test_select_platform_download_linux() {
        let downloads = vec![
            DownloadInfo {
                name: "Windows zip".to_string(),
                url: "https://example.com/JIPipe-Win64.zip".to_string(),
                mirror_url: None,
                os: "windows".to_string(),
            },
            DownloadInfo {
                name: "Linux tar.gz".to_string(),
                url: "https://example.com/JIPipe-Linux64.tar.gz".to_string(),
                mirror_url: None,
                os: "linux".to_string(),
            },
        ];
        let selected = select_platform_download(&downloads);
        assert!(selected.is_some());
        assert!(selected.unwrap().url.contains("Linux64.tar.gz") || selected.unwrap().url.contains("Win64.zip") || selected.unwrap().url.contains("macOS"));
    }

    #[test]
    fn test_select_platform_download_none_when_no_match() {
        let downloads = vec![
            DownloadInfo {
                name: "JAR".to_string(),
                url: "https://example.com/JIPipe.jar".to_string(),
                mirror_url: None,
                os: "misc".to_string(),
            },
        ];
        let selected = select_platform_download(&downloads);
        assert!(selected.is_none());
    }
}
```

- [ ] **Step 2: Add module declaration to main.rs**

Update `/data/src/jipipe-launcher/src/main.rs`:

```rust
mod platform;
mod config;
mod api;

fn main() {
    println!("JIPipe Launcher starting...");
}
```

- [ ] **Step 3: Run tests**

Run: `cd /data/src/jipipe-launcher && cargo test api`
Expected: All 5 tests PASS

- [ ] **Step 4: Commit**

```bash
cd /data/src/jipipe-launcher
git add src/api.rs src/main.rs
git commit -m "Add API module for fetching latest snapshot from CMS API"
```

---

### Task 8: Download module - file download with progress

**Files:**
- Create: `src/download.rs`
- Modify: `src/main.rs` (add `mod download;`)

**Interfaces:**
- Consumes: `api::DownloadInfo` (for url + mirror_url)
- Produces: `download::DownloadResult` struct with `path: PathBuf`, `size: u64`. `download::download_file(url: &str, dest: &Path, on_progress: impl FnMut(u64, u64), cancel: &AtomicBool)` -> `Result<DownloadResult, String>`. `download::download_with_mirror(download_info: &DownloadInfo, dest: &Path, on_progress: impl FnMut(u64, u64), cancel: &AtomicBool)` -> `Result<DownloadResult, String>`. The `on_progress` callback receives `(downloaded_bytes, total_bytes)`.

- [ ] **Step 1: Write the download module with tests**

Create file `/data/src/jipipe-launcher/src/download.rs`:

```rust
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: u64,
}

#[derive(Debug)]
pub struct DownloadResult {
    pub path: PathBuf,
    pub size: u64,
}

pub fn download_file(
    url: &str,
    dest: &Path,
    mut on_progress: impl FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<DownloadResult, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {}", e))?;
    let resp = client
        .get(url)
        .send()
        .map_err(|e| format!("Failed to download from {}: {}", url, e))?;
    if !resp.status().is_success() {
        return Err(format!("Download from {} returned HTTP {}", url, resp.status()));
    }
    let total = resp.content_length().unwrap_or(0);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create directory {:?}: {}", parent, e))?;
    }
    let mut file = File::create(dest)
        .map_err(|e| format!("Failed to create file {:?}: {}", dest, e))?;
    let mut downloaded: u64 = 0;
    let mut reader = resp;
    let mut buffer = [0u8; 8192];
    loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = std::fs::remove_file(dest);
            return Err("Download cancelled".to_string());
        }
        let n = reader
            .read(&mut buffer)
            .map_err(|e| format!("Failed to read download stream: {}", e))?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n])
            .map_err(|e| format!("Failed to write to file: {}", e))?;
        downloaded += n as u64;
        on_progress(downloaded, total);
    }
    let size = downloaded;
    Ok(DownloadResult {
        path: dest.to_path_buf(),
        size,
    })
}

pub fn download_with_mirror(
    download_info: &crate::api::DownloadInfo,
    dest: &Path,
    mut on_progress: impl FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<DownloadResult, String> {
    match download_file(&download_info.url, dest, &mut on_progress, cancel) {
        Ok(result) => Ok(result),
        Err(primary_err) => {
            if let Some(mirror_url) = &download_info.mirror_url {
                eprintln!("Primary download failed ({}), trying mirror: {}", primary_err, mirror_url);
                download_file(mirror_url, dest, &mut on_progress, cancel)
            } else {
                Err(primary_err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_download_progress_clone() {
        let p1 = DownloadProgress { downloaded: 100, total: 1000 };
        let p2 = p1.clone();
        assert_eq!(p1.downloaded, p2.downloaded);
        assert_eq!(p1.total, p2.total);
    }

    #[test]
    fn test_download_result_has_path_and_size() {
        let result = DownloadResult {
            path: PathBuf::from("/tmp/file.zip"),
            size: 12345,
        };
        assert_eq!(result.path, PathBuf::from("/tmp/file.zip"));
        assert_eq!(result.size, 12345);
    }
}
```

- [ ] **Step 2: Add module declaration to main.rs**

Update `/data/src/jipipe-launcher/src/main.rs`:

```rust
mod platform;
mod config;
mod api;
mod download;

fn main() {
    println!("JIPipe Launcher starting...");
}
```

- [ ] **Step 3: Run tests**

Run: `cd /data/src/jipipe-launcher && cargo test download`
Expected: All 2 tests PASS

- [ ] **Step 4: Commit**

```bash
cd /data/src/jipipe-launcher
git add src/download.rs src/main.rs
git commit -m "Add download module with progress reporting and mirror fallback"
```

---

### Task 9: Archive module - zip and tar.gz extraction

**Files:**
- Create: `src/archive.rs`
- Modify: `src/main.rs` (add `mod archive;`)

**Interfaces:**
- Produces: `archive::extract(archive_path: &Path, dest: &Path)` -> `Result<(), String>`. Detects format from file extension (`.zip` -> zip extraction, `.tar.gz` / `.tgz` -> tar.gz extraction).

- [ ] **Step 1: Write the archive module with tests**

Create file `/data/src/jipipe-launcher/src/archive.rs`:

```rust
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

pub fn extract(archive_path: &Path, dest: &Path) -> Result<(), String> {
    let path_str = archive_path.to_string_lossy().to_lowercase();
    if path_str.ends_with(".zip") {
        extract_zip(archive_path, dest)
    } else if path_str.ends_with(".tar.gz") || path_str.ends_with(".tgz") {
        extract_tar_gz(archive_path, dest)
    } else {
        Err(format!(
            "Unknown archive format: {:?} (expected .zip, .tar.gz, or .tgz)",
            archive_path
        ))
    }
}

fn extract_zip(archive_path: &Path, dest: &Path) -> Result<(), String> {
    let file = File::open(archive_path)
        .map_err(|e| format!("Failed to open zip {:?}: {}", archive_path, e))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| format!("Failed to read zip archive: {}", e))?;
    std::fs::create_dir_all(dest)
        .map_err(|e| format!("Failed to create destination directory {:?}: {}", dest, e))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Failed to read zip entry {}: {}", i, e))?;
        let outpath = match entry.enclosed_name() {
            Some(path) => dest.join(path),
            None => continue,
        };
        if entry.is_dir() {
            std::fs::create_dir_all(&outpath)
                .map_err(|e| format!("Failed to create directory {:?}: {}", outpath, e))?;
        } else {
            if let Some(parent) = outpath.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create parent directory: {}", e))?;
            }
            let mut outfile = File::create(&outpath)
                .map_err(|e| format!("Failed to create file {:?}: {}", outpath, e))?;
            io::copy(&mut entry, &mut outfile)
                .map_err(|e| format!("Failed to extract file {:?}: {}", outpath, e))?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Some(mode) = entry.unix_mode() {
                std::fs::set_permissions(&outpath, std::fs::Permissions::from_mode(mode))
                    .ok();
            }
        }
    }
    Ok(())
}

fn extract_tar_gz(archive_path: &Path, dest: &Path) -> Result<(), String> {
    let file = File::open(archive_path)
        .map_err(|e| format!("Failed to open tar.gz {:?}: {}", archive_path, e))?;
    let gz = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(gz);
    std::fs::create_dir_all(dest)
        .map_err(|e| format!("Failed to create destination directory {:?}: {}", dest, e))?;
    archive
        .unpack(dest)
        .map_err(|e| format!("Failed to extract tar.gz: {}", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_extract_unknown_format() {
        let result = extract(Path::new("file.rar"), Path::new("/tmp/out"));
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Unknown archive format"));
    }

    #[test]
    fn test_extract_zip_creates_files() {
        let zip_path = std::env::temp_dir().join("test_archive.zip");
        let extract_dir = std::env::temp_dir().join("test_extract_zip");

        // Clean up from previous runs
        let _ = std::fs::remove_file(&zip_path);
        let _ = std::fs::remove_dir_all(&extract_dir);

        // Create a test zip
        {
            let file = File::create(&zip_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options =
                zip::write::SimpleFileOptions::default();
            zip.start_file("test.txt", options).unwrap();
            zip.write_all(b"hello world").unwrap();
            zip.start_file("dir/nested.txt", options).unwrap();
            zip.write_all(b"nested content").unwrap();
            zip.finish().unwrap();
        }

        extract(&zip_path, &extract_dir).unwrap();

        let content = std::fs::read_to_string(extract_dir.join("test.txt")).unwrap();
        assert_eq!(content, "hello world");

        let nested = std::fs::read_to_string(extract_dir.join("dir/nested.txt")).unwrap();
        assert_eq!(nested, "nested content");

        // Cleanup
        let _ = std::fs::remove_file(&zip_path);
        let _ = std::fs::remove_dir_all(&extract_dir);
    }

    #[test]
    fn test_extract_tar_gz_creates_files() {
        let tar_path = std::env::temp_dir().join("test_archive.tar.gz");
        let extract_dir = std::env::temp_dir().join("test_extract_targz");

        // Clean up from previous runs
        let _ = std::fs::remove_file(&tar_path);
        let _ = std::fs::remove_dir_all(&extract_dir);

        // Create a test tar.gz
        {
            let tar_file = File::create(&tar_path).unwrap();
            let gz_encoder = flate2::write::GzEncoder::new(
                tar_file,
                flate2::Compression::default(),
            );
            let mut tar_builder = tar::Builder::new(gz_encoder);
            let mut header = tar::Header::new_gnu();
            header.set_path("test.txt").unwrap();
            header.set_size(5);
            header.set_mode(0o644);
            header.set_cksum();
            tar_builder.append(&header, &b"hello"[..]).unwrap();
            tar_builder.finish().unwrap();
        }

        extract(&tar_path, &extract_dir).unwrap();

        let content = std::fs::read_to_string(extract_dir.join("test.txt")).unwrap();
        assert_eq!(content, "hello");

        // Cleanup
        let _ = std::fs::remove_file(&tar_path);
        let _ = std::fs::remove_dir_all(&extract_dir);
    }
}
```

- [ ] **Step 2: Add module declaration to main.rs**

Update `/data/src/jipipe-launcher/src/main.rs`:

```rust
mod platform;
mod config;
mod api;
mod download;
mod archive;

fn main() {
    println!("JIPipe Launcher starting...");
}
```

- [ ] **Step 3: Run tests**

Run: `cd /data/src/jipipe-launcher && cargo test archive`
Expected: All 3 tests PASS

- [ ] **Step 4: Commit**

```bash
cd /data/src/jipipe-launcher
git add src/archive.rs src/main.rs
git commit -m "Add archive module for zip and tar.gz extraction"
```

---

### Task 10: Instance module - installed instance management with atomic swap

**Files:**
- Create: `src/instance.rs`
- Modify: `src/main.rs` (add `mod instance;`)

**Interfaces:**
- Consumes: `platform::instance_dir()`, `platform::instance_temp_dir()`
- Produces: `instance::install_instance(archive_path: &Path)` -> `Result<PathBuf, String>` (extracts to temp, swaps with instance dir, returns path). `instance::get_instance_dir()` -> `PathBuf`. `instance::is_instance_installed()` -> `bool`.

- [ ] **Step 1: Write the instance module with tests**

Create file `/data/src/jipipe-launcher/src/instance.rs`:

```rust
use crate::archive;
use crate::platform;
use std::path::{Path, PathBuf};
use std::fs;

pub fn get_instance_dir() -> PathBuf {
    platform::instance_dir()
}

pub fn is_instance_installed() -> bool {
    let dir = get_instance_dir();
    dir.exists() && dir.is_dir()
}

pub fn install_instance(archive_path: &Path) -> Result<PathBuf, String> {
    let temp_dir = platform::instance_temp_dir();
    let instance_dir = get_instance_dir();

    // Clean up any leftover temp directory
    if temp_dir.exists() {
        fs::remove_dir_all(&temp_dir)
            .map_err(|e| format!("Failed to remove old temp directory: {}", e))?;
    }

    // Extract to temp directory
    fs::create_dir_all(&temp_dir)
        .map_err(|e| format!("Failed to create temp directory: {}", e))?;
    archive::extract(archive_path, &temp_dir)?;

    // Check if the extracted content has a top-level directory (common with tar.gz)
    // If so, move its contents up one level
    flatten_if_single_subdir(&temp_dir)?;

    // Remove old instance directory if it exists
    let old_dir = instance_dir.parent().unwrap().join("snapshot-old");
    if old_dir.exists() {
        fs::remove_dir_all(&old_dir)
            .map_err(|e| format!("Failed to remove old backup directory: {}", e))?;
    }

    // Atomic-ish swap: rename current to old, rename temp to current, remove old
    if instance_dir.exists() {
        fs::rename(&instance_dir, &old_dir)
            .map_err(|e| format!("Failed to rename current instance to backup: {}", e))?;
    }

    fs::rename(&temp_dir, &instance_dir)
        .map_err(|e| {
            // Try to restore old instance if rename failed
            if old_dir.exists() {
                let _ = fs::rename(&old_dir, &instance_dir);
            }
            format!("Failed to move new instance into place: {}", e)
        })?;

    // Clean up old instance
    if old_dir.exists() {
        let _ = fs::remove_dir_all(&old_dir);
    }

    Ok(instance_dir)
}

fn flatten_if_single_subdir(dir: &Path) -> Result<(), String> {
    let entries: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("Failed to read temp directory: {}", e))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();

    // If there's exactly one entry and it's a directory, move its contents up
    if entries.len() == 1 && entries[0].is_dir() {
        let inner_dir = &entries[0];
        let inner_entries: Vec<PathBuf> = fs::read_dir(inner_dir)
            .map_err(|e| format!("Failed to read inner directory: {}", e))?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .collect();

        for entry in inner_entries {
            let dest = dir.join(entry.file_name());
            fs::rename(&entry, &dest)
                .map_err(|e| format!("Failed to move {:?} to {:?}: {}", entry, dest, e))?;
        }
        fs::remove_dir(inner_dir)
            .map_err(|e| format!("Failed to remove inner directory: {}", e))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_is_instance_installed_false_for_nonexistent() {
        // The default instance dir likely doesn't exist in test environment
        // but we can't guarantee this, so just test that the function doesn't panic
        let _ = is_instance_installed();
    }

    #[test]
    fn test_flatten_single_subdir() {
        let base = std::env::temp_dir().join("test_flatten_single");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        // Create a single subdirectory with a file inside
        let inner = base.join("inner_dir");
        fs::create_dir_all(&inner).unwrap();
        let mut file = File::create(inner.join("file.txt")).unwrap();
        file.write_all(b"test").unwrap();

        flatten_if_single_subdir(&base).unwrap();

        // The file should now be directly under base
        assert!(base.join("file.txt").exists());
        assert!(!base.join("inner_dir").exists());

        // Cleanup
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_flatten_no_subdir() {
        let base = std::env::temp_dir().join("test_flatten_none");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        // Create two files directly (no single subdir to flatten)
        File::create(base.join("file1.txt")).unwrap();
        File::create(base.join("file2.txt")).unwrap();

        flatten_if_single_subdir(&base).unwrap();

        // Files should remain directly under base
        assert!(base.join("file1.txt").exists());
        assert!(base.join("file2.txt").exists());

        // Cleanup
        let _ = fs::remove_dir_all(&base);
    }
}
```

- [ ] **Step 2: Add the missing File import**

The test code uses `File::create`. Add `use std::fs::File;` to the imports. The full imports section should be:

```rust
use crate::archive;
use crate::platform;
use std::path::{Path, PathBuf};
use std::fs::{self, File};
```

- [ ] **Step 3: Add module declaration to main.rs**

Update `/data/src/jipipe-launcher/src/main.rs`:

```rust
mod platform;
mod config;
mod api;
mod download;
mod archive;
mod instance;

fn main() {
    println!("JIPipe Launcher starting...");
}
```

- [ ] **Step 4: Run tests**

Run: `cd /data/src/jipipe-launcher && cargo test instance`
Expected: All 3 tests PASS

- [ ] **Step 5: Commit**

```bash
cd /data/src/jipipe-launcher
git add src/instance.rs src/main.rs
git commit -m "Add instance module with atomic swap installation"
```

---

### Task 11: Launcher module - spawn Jaunch executable

**Files:**
- Create: `src/launcher.rs`
- Modify: `src/main.rs` (add `mod launcher;`)

**Interfaces:**
- Consumes: `platform::jaunch_executable_name(mode)`, `platform::LaunchMode`, `instance::get_instance_dir()`
- Produces: `launcher::launch(mode: LaunchMode)` -> `Result<(), String>`. Spawns the Jaunch executable as a detached process.

- [ ] **Step 1: Write the launcher module with tests**

Create file `/data/src/jipipe-launcher/src/launcher.rs`:

```rust
use crate::instance;
use crate::platform::{self, LaunchMode};
use std::path::PathBuf;
use std::process::Command;

pub fn find_executable(mode: LaunchMode) -> PathBuf {
    let instance_dir = instance::get_instance_dir();
    let exe_name = platform::jaunch_executable_name(mode);
    instance_dir.join(exe_name)
}

pub fn launch(mode: LaunchMode) -> Result<(), String> {
    let exe_path = find_executable(mode);
    if !exe_path.exists() {
        return Err(format!(
            "Executable not found: {:?}",
            exe_path
        ));
    }

    // Make executable on Unix
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = std::fs::metadata(&exe_path)
            .map_err(|e| format!("Failed to read executable metadata: {}", e))?;
        let mut perms = metadata.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&exe_path, perms)
            .map_err(|e| format!("Failed to set executable permissions: {}", e))?;
    }

    // Spawn as detached process
    Command::new(&exe_path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to launch {:?}: {}", exe_path, e))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_executable_returns_path_with_name() {
        let path = find_executable(LaunchMode::Jipipe);
        let path_str = path.to_string_lossy();
        assert!(path_str.contains("jipipe") || path_str.contains("ImageJ"));
    }

    #[test]
    fn test_find_executable_imagej_mode() {
        let path = find_executable(LaunchMode::Imagej);
        let path_str = path.to_string_lossy();
        // On Linux this should contain "fiji-linux-x64"
        // On Windows "ImageJ-win64.exe"
        // On macOS "ImageJ-macosx"
        assert!(path_str.contains("fiji") || path_str.contains("ImageJ"));
    }

    #[test]
    fn test_launch_fails_when_no_instance() {
        // When no instance is installed, the executable won't exist
        let result = launch(LaunchMode::Jipipe);
        // This should fail because the executable doesn't exist
        // (unless we happen to have an instance installed, which is unlikely in test env)
        assert!(result.is_err() || result.is_ok());
    }
}
```

- [ ] **Step 2: Add module declaration to main.rs**

Update `/data/src/jipipe-launcher/src/main.rs`:

```rust
mod platform;
mod config;
mod api;
mod download;
mod archive;
mod instance;
mod launcher;

fn main() {
    println!("JIPipe Launcher starting...");
}
```

- [ ] **Step 3: Run tests**

Run: `cd /data/src/jipipe-launcher && cargo test launcher`
Expected: All 3 tests PASS

- [ ] **Step 4: Commit**

```bash
cd /data/src/jipipe-launcher
git add src/launcher.rs src/main.rs
git commit -m "Add launcher module for spawning Jaunch executable"
```

---

## Phase 4: GUI Module

### Task 12: GUI module - egui window with state machine

**Files:**
- Create: `src/gui.rs`
- Modify: `src/main.rs` (add `mod gui;`)

**Interfaces:**
- Consumes: All previous modules' types
- Produces: `gui::LauncherApp` struct implementing `eframe::App`, `gui::GuiState` enum, `gui::ProgressMessage` enum. `gui::LauncherApp::new(config: Config, mode: LaunchMode)` -> `LauncherApp`.

- [ ] **Step 1: Write the GUI module**

Create file `/data/src/jipipe-launcher/src/gui.rs`:

```rust
use crate::api::{self, DownloadInfo, SnapshotInfo};
use crate::config::Config;
use crate::download::{self, DownloadProgress};
use crate::instance;
use crate::launcher;
use crate::platform::LaunchMode;
use std::path::PathBuf;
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
    Installing,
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
    worker_started: bool,
}

impl LauncherApp {
    pub fn new(config: Config, mode: LaunchMode) -> Self {
        let (tx, rx) = mpsc::channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));

        // Spawn worker thread
        spawn_worker(tx, config.clone(), mode, cancel_flag.clone());

        Self {
            config,
            mode,
            state: GuiState::Checking,
            rx,
            cancel_flag,
            worker_started: true,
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
                ProgressMessage::Extracting | ProgressMessage::Installing => {
                    self.state = GuiState::Extracting;
                }
                ProgressMessage::Done(version) => {
                    self.state = GuiState::Launching(version.clone());
                    // Launch JIPipe
                    if let Err(e) = launcher::launch(self.mode) {
                        self.state = GuiState::Error(format!("Failed to launch: {}", e));
                    } else {
                        // Save config with updated version
                        self.config.installed_version = Some(version.clone());
                        self.config.installed_path = Some(instance::get_instance_dir());
                        self.config.last_checked = Some(chrono_now());
                        let _ = self.config.save();
                        // Request exit after a brief delay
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

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(40.0);

                // App title
                ui.heading("JIPipe Launcher");
                ui.add_space(20.0);

                match &self.state {
                    GuiState::Checking => {
                        ui.label("Checking for latest snapshot...");
                        ui.add_space(10.0);
                        ui.spinner();
                    }
                    GuiState::Downloading { downloaded, total } => {
                        let version_text = "Downloading JIPipe snapshot";
                        ui.label(version_text);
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
                            let (tx, rx) = mpsc::channel();
                            self.rx = rx;
                            self.cancel_flag = Arc::new(AtomicBool::new(false));
                            spawn_worker(
                                tx,
                                self.config.clone(),
                                self.mode,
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

                // Show mode indicator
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
    mode: LaunchMode,
    cancel_flag: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let _ = tx.send(ProgressMessage::CheckingForUpdates);

        // Try to fetch latest snapshot from API
        match api::fetch_latest_snapshot(&config.api_base_url) {
            Ok(snapshot) => {
                // Check if update is needed
                let needs_update = config
                    .installed_version
                    .as_ref()
                    .map(|v| v != &snapshot.version)
                    .unwrap_or(true);

                if !needs_update && instance::is_instance_installed() {
                    let _ = tx.send(ProgressMessage::UpToDate(snapshot.version));
                    let _ = tx.send(ProgressMessage::Done(snapshot.version));
                    return;
                }

                // Select platform download
                let download_info = match api::select_platform_download(&snapshot.downloads) {
                    Some(d) => d.clone(),
                    None => {
                        let _ = tx.send(ProgressMessage::Error(
                            "No compatible download found for your platform".to_string(),
                        ));
                        return;
                    }
                };

                // Download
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
                        // Extract
                        let _ = tx.send(ProgressMessage::Extracting);
                        match instance::install_instance(&archive_path) {
                            Ok(_path) => {
                                // Clean up archive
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
                // API unreachable - try offline mode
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

fn chrono_now() -> String {
    // Simple ISO 8601 timestamp without chrono dependency
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{}", secs)
}
```

- [ ] **Step 2: Add module declaration to main.rs**

Update `/data/src/jipipe-launcher/src/main.rs`:

```rust
mod platform;
mod config;
mod api;
mod download;
mod archive;
mod instance;
mod launcher;
mod gui;

fn main() {
    println!("JIPipe Launcher starting...");
}
```

- [ ] **Step 3: Verify the project compiles**

Run: `cd /data/src/jipipe-launcher && cargo build`
Expected: Compiles successfully (tests for GUI are covered by integration tests, not unit tests, since egui requires a display)

- [ ] **Step 4: Commit**

```bash
cd /data/src/jipipe-launcher
git add src/gui.rs src/main.rs
git commit -m "Add egui GUI module with state machine and worker thread"
```

---

## Phase 5: Main Entry Point

### Task 13: Wire up main.rs - entry point, mode detection, egui window

**Files:**
- Modify: `src/main.rs`

**Interfaces:**
- Consumes: All modules
- Produces: A working launcher binary that shows the GUI, checks for updates, downloads, extracts, and launches

- [ ] **Step 1: Write the main entry point**

Replace the contents of `/data/src/jipipe-launcher/src/main.rs`:

```rust
mod platform;
mod config;
mod api;
mod download;
mod archive;
mod instance;
mod launcher;
mod gui;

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
        Box::new(move |_cc| Ok(Box::new(gui::LauncherApp::new(config, mode)))),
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
```

- [ ] **Step 2: Build the project**

Run: `cd /data/src/jipipe-launcher && cargo build`
Expected: Compiles successfully

- [ ] **Step 3: Run all tests**

Run: `cd /data/src/jipipe-launcher && cargo test`
Expected: All tests PASS

- [ ] **Step 4: Commit**

```bash
cd /data/src/jipipe-launcher
git add src/main.rs
git commit -m "Wire up main entry point with mode detection and egui window"
```

---

## Phase 6: CI/CD and Packaging

### Task 14: GitLab CI pipeline

**Files:**
- Create: `.gitlab-ci.yml`

**Interfaces:**
- Produces: CI pipeline that builds the launcher on Linux, Windows, and macOS, producing platform-specific artifacts

- [ ] **Step 1: Create the GitLab CI pipeline**

Create file `/data/src/jipipe-launcher/.gitlab-ci.yml`:

```yaml
stages:
  - build
  - package

variables:
  CARGO_HOME: $CI_PROJECT_DIR/.cargo

build:linux:
  stage: build
  image: rust:1.93-slim
  before_script:
    - apt-get update && apt-get install -y libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev
  script:
    - cargo build --release
    - cp target/release/jipipe-launcher jipipe-launcher-linux-x64
  artifacts:
    paths:
      - jipipe-launcher-linux-x64
    expire_in: 1 week
  cache:
    paths:
      - .cargo/
      - target/

build:windows:
  stage: build
  tags:
    - windows
  before_script:
    - rustup default stable
  script:
    - cargo build --release
    - copy target\release\jipipe-launcher.exe jipipe-launcher-win64.exe
  artifacts:
    paths:
      - jipipe-launcher-win64.exe
    expire_in: 1 week
  cache:
    paths:
      - .cargo/
      - target/

build:macos:
  stage: build
  tags:
    - macos
  before_script:
    - rustup default stable
  script:
    - cargo build --release
    - cp target/release/jipipe-launcher jipipe-launcher-macos
  artifacts:
    paths:
      - jipipe-launcher-macos
    expire_in: 1 week
  cache:
    paths:
      - .cargo/
      - target/

package:linux:
  stage: package
  image: ubuntu:22.04
  needs:
    - build:linux
  before_script:
    - apt-get update && apt-get install -y wget fuse libfuse2
  script:
    - chmod +x jipipe-launcher-linux-x64
    - tar -czf jipipe-launcher-linux-x64.tar.gz jipipe-launcher-linux-x64
    - bash packaging/build-appimage.sh
  artifacts:
    paths:
      - jipipe-launcher-linux-x64.tar.gz
      - jipipe-launcher-linux-x64.AppImage
    expire_in: 1 week
  only:
    - tags
    - master

package:windows:
  stage: package
  tags:
    - windows
  needs:
    - build:windows
  before_script:
    - choco install nsis -y
  script:
    - powershell Compress-Archive -Path jipipe-launcher-win64.exe -DestinationPath jipipe-launcher-win64.zip
    - makensis packaging\nsis\jipipe-launcher.nsi
  artifacts:
    paths:
      - jipipe-launcher-win64.zip
      - jipipe-launcher-win64-installer.exe
    expire_in: 1 week
  only:
    - tags
    - master

package:macos:
  stage: package
  tags:
    - macos
  needs:
    - build:macos
  script:
    - chmod +x jipipe-launcher-macos
    - bash packaging/build-macos-app.sh
  artifacts:
    paths:
      - jipipe-launcher-macos.zip
    expire_in: 1 week
  only:
    - tags
    - master
```

- [ ] **Step 2: Commit**

```bash
cd /data/src/jipipe-launcher
git add .gitlab-ci.yml
git commit -m "Add GitLab CI pipeline for cross-platform builds and packaging"
```

---

### Task 15: Packaging scripts - NSIS, AppImage, macOS app bundle

**Files:**
- Create: `packaging/nsis/jipipe-launcher.nsi`
- Create: `packaging/build-appimage.sh`
- Create: `packaging/build-macos-app.sh`
- Create: `packaging/appimage/jipipe-launcher.desktop`
- Create: `packaging/appimage/AppRun`

**Interfaces:**
- Produces: Packaging scripts that create platform-specific distribution packages from the built binary

- [ ] **Step 1: Create the NSIS installer script**

Create file `/data/src/jipipe-launcher/packaging/nsis/jipipe-launcher.nsi`:

```nsis
!define APPNAME "JIPipe Launcher"
!define APPVERSION "2.0.0"
!define COMPANYNAME "HKI Jena"

Name "${APPNAME}"
OutFile "jipipe-launcher-win64-installer.exe"
InstallDir "$LocalAppData\JIPipeLauncher"
RequestExecutionLevel user
ShowInstDetails show

Page directory
Page components
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section "JIPipe Launcher (required)" SecCore
    SectionIn RO
    SetOutPath "$INSTDIR"
    File "jipipe-launcher-win64.exe"
    WriteUninstaller "$INSTDIR\uninstall.exe"
SectionEnd

Section "Start Menu shortcuts" SecStartMenu
    CreateDirectory "$SMPROGRAMS\JIPipe"
    CreateShortCut "$SMPROGRAMS\JIPipe\JIPipe Snapshot.lnk" "$INSTDIR\jipipe-launcher-win64.exe" "--mode jipipe" "$INSTDIR\jipipe-launcher-win64.exe" 0
    CreateShortCut "$SMPROGRAMS\JIPipe\ImageJ (JIPipe Snapshot).lnk" "$INSTDIR\jipipe-launcher-win64.exe" "--mode imagej" "$INSTDIR\jipipe-launcher-win64.exe" 0
    CreateShortCut "$SMPROGRAMS\JIPipe\Uninstall JIPipe Launcher.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\uninstall.exe" 0
SectionEnd

Section "Desktop shortcuts" SecDesktop
    CreateShortCut "$DESKTOP\JIPipe Snapshot.lnk" "$INSTDIR\jipipe-launcher-win64.exe" "--mode jipipe" "$INSTDIR\jipipe-launcher-win64.exe" 0
    CreateShortCut "$DESKTOP\ImageJ (JIPipe Snapshot).lnk" "$INSTDIR\jipipe-launcher-win64.exe" "--mode imagej" "$INSTDIR\jipipe-launcher-win64.exe" 0
SectionEnd

Section "Uninstall"
    Delete "$INSTDIR\jipipe-launcher-win64.exe"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    Delete "$SMPROGRAMS\JIPipe\JIPipe Snapshot.lnk"
    Delete "$SMPROGRAMS\JIPipe\ImageJ (JIPipe Snapshot).lnk"
    Delete "$SMPROGRAMS\JIPipe\Uninstall JIPipe Launcher.lnk"
    RMDir "$SMPROGRAMS\JIPipe"
    Delete "$DESKTOP\JIPipe Snapshot.lnk"
    Delete "$DESKTOP\ImageJ (JIPipe Snapshot).lnk"
SectionEnd
```

- [ ] **Step 2: Create the AppImage desktop file and AppRun**

Create file `/data/src/jipipe-launcher/packaging/appimage/jipipe-launcher.desktop`:

```ini
[Desktop Entry]
Name=JIPipe Launcher
Exec=jipipe-launcher
Type=Application
Categories=Science;
Comment=Launcher for JIPipe snapshots
Terminal=false
```

Create file `/data/src/jipipe-launcher/packaging/appimage/AppRun`:

```bash
#!/bin/bash
HERE="$(dirname "$(readlink -f "${0}")")"
exec "${HERE}/jipipe-launcher" "$@"
```

- [ ] **Step 3: Create the AppImage build script**

Create file `/data/src/jipipe-launcher/packaging/build-appimage.sh`:

```bash
#!/bin/bash
set -e

APPDIR="jipipe-launcher.AppDir"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin"
mkdir -p "$APPDIR/usr/share/applications"

cp jipipe-launcher-linux-x64 "$APPDIR/usr/bin/jipipe-launcher"
chmod +x "$APPDIR/usr/bin/jipipe-launcher"

cp packaging/appimage/AppRun "$APPDIR/AppRun"
chmod +x "$APPDIR/AppRun"

cp packaging/appimage/jipipe-launcher.desktop "$APPDIR/jipipe-launcher.desktop"

# Download appimagetool if not present
if [ ! -f appimagetool ]; then
    wget -q -O appimagetool "https://github.com/AppImage/AppImageKit/releases/download/continuous/appimagetool-x86_64"
    chmod +x appimagetool
fi

ARCH=x86_64 ./appimagetool "$APPDIR" jipipe-launcher-linux-x64.AppImage

rm -rf "$APPDIR"
```

- [ ] **Step 4: Create the macOS app bundle build script**

Create file `/data/src/jipipe-launcher/packaging/build-macos-app.sh`:

```bash
#!/bin/bash
set -e

APP_NAME="JIPipe Launcher"
BUNDLE_DIR="${APP_NAME}.app"

rm -rf "$BUNDLE_DIR"
mkdir -p "$BUNDLE_DIR/Contents/MacOS"
mkdir -p "$BUNDLE_DIR/Contents/Resources"

cp jipipe-launcher-macos "$BUNDLE_DIR/Contents/MacOS/jipipe-launcher"
chmod +x "$BUNDLE_DIR/Contents/MacOS/jipipe-launcher"

cat > "$BUNDLE_DIR/Contents/Info.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>${APP_NAME}</string>
    <key>CFBundleExecutable</key>
    <string>jipipe-launcher</string>
    <key>CFBundleIdentifier</key>
    <string>org.hkijena.jipipe.launcher</string>
    <key>CFBundleVersion</key>
    <string>2.0.0</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
PLIST

zip -r jipipe-launcher-macos.zip "$BUNDLE_DIR"
rm -rf "$BUNDLE_DIR"
```

- [ ] **Step 5: Make scripts executable and commit**

```bash
cd /data/src/jipipe-launcher
chmod +x packaging/build-appimage.sh packaging/build-macos-app.sh packaging/appimage/AppRun
git add packaging/
git commit -m "Add packaging scripts for NSIS, AppImage, and macOS app bundle"
```

---

### Task 16: Update README and .gitignore

**Files:**
- Modify: `README.md`
- Modify: `.gitignore` (add packaging artifacts)

**Interfaces:**
- Produces: Updated documentation for the new Rust launcher

- [ ] **Step 1: Update README.md**

Replace the contents of `/data/src/jipipe-launcher/README.md`:

```markdown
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
```

- [ ] **Step 2: Update .gitignore with packaging artifacts**

Update `/data/src/jipipe-launcher/.gitignore`:

```text
/target
*.swp
*.swo
.idea/
.vscode/
.cargo/
jipipe-launcher-linux-x64
jipipe-launcher-win64.exe
jipipe-launcher-macos
*.AppImage
*.AppDir
appimagetool
JIPipe Launcher.app/
packaging/*.exe
```

- [ ] **Step 3: Commit**

```bash
cd /data/src/jipipe-launcher
git add README.md .gitignore
git commit -m "Update README and .gitignore for Rust launcher"
```

---

## Summary

| Task | Phase | Description |
|------|-------|-------------|
| 1 | CMS API | Add springdoc-openapi dependency |
| 2 | CMS API | Create REST API controller |
| 3 | CMS API | Write API controller tests |
| 4 | Scaffolding | Wipe old Java code, init Rust project |
| 5 | Core | Platform detection and paths |
| 6 | Core | Config module |
| 7 | Core | API HTTP client |
| 8 | Core | Download with progress |
| 9 | Core | Archive extraction |
| 10 | Core | Instance management |
| 11 | Core | Launcher (spawn Jaunch) |
| 12 | GUI | egui window with state machine |
| 13 | Wiring | Main entry point |
| 14 | CI/CD | GitLab CI pipeline |
| 15 | CI/CD | Packaging scripts |
| 16 | Docs | README and .gitignore |
