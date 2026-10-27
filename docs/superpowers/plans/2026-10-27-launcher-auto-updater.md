# Launcher Auto-Updater (Self-Update) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The JIPipe launcher updates itself fully automatically on launch — check index, download + SHA-256-verify a newer *tagged* launcher, replace the running binary per OS, restart into itself, then continue the existing JIPipe snapshot flow.

**Architecture:** One `--self-update` child-process design shared by all OSes: the parent (worker thread) resolves an `UpdatePlan` (OS × install form → artifact + target path), downloads and verifies a staged artifact, writes a pending flag to `settings.json`, spawns `self --self-update <staged> --parent <pid> --relaunch <orig args…>` and exits. The child waits for the parent to die, performs the OS-specific replace (Windows `MoveFileEx`, Unix atomic rename, macOS bundle swap + quarantine strip), and relaunches the new binary. The update index is the existing CMS endpoint `GET /api/snapshots/latest`, extended with a `launcherVersion` field and per-download `sha256Url` fields, filtered to tagged launcher packages.

**Tech Stack:** Rust (eframe/egui, reqwest, zip, new: `sha2`, target-gated `windows-sys`/`libc`/`xattr`); Spring Boot 3 (Lombok, Jackson, JUnit 5 + Mockito); GitLab CI (YAML, bash, PowerShell).

**Spec:** `docs/superpowers/specs/2026-10-26-launcher-auto-updater-design.md` (read it first; the plan argues from it). Two repos are touched: this one (`/data/src/jipipe-launcher`) and `/data/src/jipipe-cms-website` (local checkout of the CMS).

## Global Constraints

(Verbatim decisions from the spec — every task inherits these.)

1. **Fully automatic.** No restart prompt, no opt-in button. The user sees one "Updating launcher…" screen; the JIPipe flow continues unimpeded after the restart.
2. **Tags only.** The launcher self-updates only to tagged launcher versions (e.g. `2.1.0`); `snapshot*` packages are ignored. The CMS endpoint does the filtering.
3. **Code signing deferred.** The launcher stays unsigned; Windows SmartScreen and macOS Gatekeeper prompts on newly self-updated versions are accepted. Do **not** add signing in this plan.
4. **Extend the existing CMS endpoint.** No new endpoint; the launcher never calls the GitLab API directly (it requires a token — verified 401 unauthenticated).
5. **One HTTP call at most** for the update check: the self-update check reuses the `/api/snapshots/latest` fetch the JIPipe check already makes.
6. **Silent skip** when the install target is not writable (no error UI, no credential prompt); retried on every launch.
7. **SHA-256 verify before replace, always.** A launcher update without a verifiable hash must not be performed.
8. **x64 only** (matches current CI: no arm64/aarch64 artifacts exist).
9. Hash files: `<file>.sha256` sibling in the GitLab generic package, **lowercase hex digest only, one line, no filename**, UTF-8 no trailing newline requirement (verify tolerant of trailing whitespace).
10. Index JSON field names are pinned: `launcherVersion` (on `data`), `sha256Url` (on each download). Both optional in JSON; absent in responses from the old CMS.

## Review Focus

Spec-implied failure classes with no obvious test — the pinned test for each is added to the owning task.

1. **AppImage without `$APPIMAGE` set** (some runtimes/mounts): `current_exe()` points into the read-only `/tmp/.mount_*` squashfs — the plan must silently **skip**, never target the mount path. → Task 2, test `plan_skips_appimage_mount_without_appimage_var`.
2. **Artifact indexed but its `sha256Url` missing** (CMS regression or partial upload): must **skip**, never download-and-replace without a verifiable hash. → Task 2, test `plan_skips_when_sha256_url_missing`.
3. **Staged file on a different filesystem than the target** (macOS `/tmp` → `/Applications`): the macOS bundle swap would fail on cross-device `rename`. Staging must live in the bundle's parent directory. → Task 3, test `macos_staging_lives_in_bundle_parent`.
4. **Concurrent second launcher instance** (Windows exe lock): replace fails → child restores the pending flag and exits non-zero; the next launch clears the flag (staged file intact) and the normal version check re-triggers the update; the user's JIPipe launch is never blocked. → Task 5, test `perform_update_restores_pending_flag_on_apply_failure`.
5. **Package file URL 404s after indexing** (artifact deleted from GitLab): transient "Launcher update failed" screen, then the JIPipe flow continues in the same launch; the staged file is cleaned up. → Task 3, test `download_and_stage_cleans_up_on_failure`; Task 7, test `update_failed_state_is_replaced_by_jipipe_flow`.

---

### Task 1: Parse the new index fields (api.rs)

**Files:**
- Modify: `src/api.rs` (structs `ReleaseData`, `ApiDownload`, `SnapshotInfo`, `DownloadInfo`, fn `fetch_latest_snapshot`; test module)

**Interfaces:**
- Consumes: existing `api::fetch_latest_snapshot(&str) -> Result<SnapshotInfo, String>`.
- Produces:
  - `SnapshotInfo.launcher_version: Option<String>` — the tagged launcher version from `data.launcherVersion` (None when absent).
  - `DownloadInfo.sha256_url: Option<String>` — from each download's `sha256Url` (None when absent).
  - All existing fields/types unchanged; `fetch_latest_snapshot` keeps its exact signature.

- [ ] **Step 1: Write the failing tests** (in `src/api.rs` test module)

```rust
#[test]
fn test_deserialize_snapshot_with_launcher_version() {
    let json = r#"{
        "data": {
            "version": "6.0.0 (snapshot 123)",
            "launcherVersion": "2.1.0",
            "downloads": [
                {"os": "misc", "name": "Launcher (Linux .AppImage)",
                 "url": "https://example.com/a.AppImage",
                 "sha256Url": "https://example.com/a.AppImage.sha256"}
            ]
        }
    }"#;
    let resp: ApiResponse = serde_json::from_str(json).unwrap();
    assert_eq!(resp.data.as_ref().unwrap().launcher_version.as_deref(), Some("2.1.0"));
}

#[test]
fn test_download_without_sha256_url_deserializes() {
    // Old CMS responses (no sha256Url at all) must keep parsing.
    let json = r#"{"os": "misc", "name": "Launcher (macOS .zip)",
                   "url": "https://example.com/m.zip"}"#;
    let d: ApiDownload = serde_json::from_str(json).unwrap();
    assert_eq!(d.sha256_url, None);
}
```

Also extend the existing `test_deserialize_api_response` fixture: add `"launcherVersion": "2.1.0"` to the JSON and assert `resp.data.as_ref().unwrap().launcher_version == Some("2.1.0".to_string())`; add a `"sha256Url": "https://example.com/L64.tar.gz.sha256"` to the Linux download entry and assert `resp.data.as_ref().unwrap().downloads.as_ref().unwrap()[1].sha256_url == Some("https://example.com/L64.tar.gz.sha256".to_string())`. (The one-line copy into `SnapshotInfo`/`DownloadInfo` inside `fetch_latest_snapshot` is exercised by the live E2E in Task 10 and checked in review; the deserialization tests above are the unit-level pin.)

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test api 2>&1 | tail -20`
Expected: FAIL — `no field launcher_version` / `no field sha256_url` (serde unknown-field errors or compile errors).

- [ ] **Step 3: Implement**

Add to `ReleaseData`:
```rust
#[serde(rename = "launcherVersion", default)]
pub launcher_version: Option<String>,
```
Add to `ApiDownload`:
```rust
#[serde(rename = "sha256Url", default)]
pub sha256_url: Option<String>,
```
Add `pub launcher_version: Option<String>` to `SnapshotInfo` and `pub sha256_url: Option<String>` to `DownloadInfo`; copy both in `fetch_latest_snapshot` (`d.sha256_url` in the `filter_map`, `data.launcher_version` in the `Ok(SnapshotInfo { .. })`).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test api 2>&1 | tail -20`
Expected: PASS (all api tests, including the pre-existing ones).

- [ ] **Step 5: Commit**

```bash
git add src/api.rs
git commit -m "Parse launcherVersion and sha256Url from the snapshot index"
```

---

### Task 2: Update-plan selection core (self_update.rs)

**Files:**
- Create: `src/self_update.rs`
- Modify: `src/main.rs` (add `mod self_update;`), `Cargo.toml` (deps for later tasks — add now so builds stay green: `sha2 = "0.10"`; `[target.'cfg(windows)'.dependencies] windows-sys = { version = "0.60", features = ["Win32_Foundation", "Win32_System_ProcessStatus", "Win32_System_Threading", "Win32_System_FileApis"] }`; `[target.'cfg(unix)'.dependencies] libc = "0.2"`; `[target.'cfg(target_os = "macos")'.dependencies] xattr = "1"`)

**Interfaces:**
- Consumes: `api::SnapshotInfo`, `api::DownloadInfo` (Task 1).
- Produces (used by Tasks 3, 5, 6, 7):
  - `pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");`
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum InstallForm { Windows, LinuxAppImage, LinuxBinary, MacosBundle }`
  - `pub fn detect_form() -> InstallForm` — runtime; on Linux, `APPIMAGE` env var set → `LinuxAppImage`, else `LinuxBinary`.
  - `pub fn version_is_newer(installed: &str, available: &str) -> bool` — strict `major.minor.patch` numeric compare; unparseable either side → `false`.
  - `#[derive(Debug, Clone)] pub struct UpdatePlan { pub version: String, pub target: PathBuf, pub artifact: api::DownloadInfo }`
  - `#[derive(Debug)] pub enum UpdateAction { NoUpdate, Skip, Proceed(UpdatePlan) }`
  - `pub fn select_plan(snapshot: &api::SnapshotInfo, form: InstallForm, current_exe: &Path, appimage: Option<&Path>) -> UpdateAction`
  - `pub fn is_dir_writable(dir: &Path) -> bool`

Selection rules (pinned — implement exactly):
1. `snapshot.launcher_version` None, or `!version_is_newer(CURRENT_VERSION, v)` → `NoUpdate`.
2. Artifact chosen by **exact CMS `name` label** (case-sensitive), first match in `snapshot.downloads` — the CMS emits `…/-/package_files/<id>/download` URLs, so URL file-name suffixes never match (final-review C1):
   - `Windows` → `Launcher (Windows .zip)`
   - `LinuxAppImage` → `Launcher (Linux .AppImage)`
   - `LinuxBinary` → `Launcher (Linux .tar.gz)`
   - `MacosBundle` → `Launcher (macOS .zip)`
   No match → `NoUpdate`. A cross-repo integration test feeds realistic CMS-shaped JSON (`/download` URLs + these labels) into `select_plan`.
3. Chosen artifact's `sha256_url` is `None` → `Skip` (Review Focus #2).
4. Target resolution:
   - `Windows` / `LinuxBinary` → `current_exe`
   - `LinuxAppImage` → `appimage` (the `$APPIMAGE` value); `None` → `Skip` (Review Focus #1 — additionally: if `form == LinuxBinary` but `current_exe`'s string contains `/tmp/.mount_` (AppImage squashfs marker), return `Skip`, never proceed).
   - `MacosBundle` → `current_exe` = `…/JIPipe Launcher.app/Contents/MacOS/jipipe-launcher` → target = three `.parent()` calls up; if any parent is `None` → `Skip`.
5. Target exists-as-file (or for `MacosBundle`, as-dir), and `is_dir_writable(target.parent())` false → `Skip` (spec: silent skip, Global Constraint 6).
6. Otherwise → `Proceed(plan)`.

`is_dir_writable`: create, write 1 byte, delete a uniquely-named temp file in `dir` (`jipipe-launcher-writetest-<pid>`); any step failing → `false`.

- [ ] **Step 1: Write the failing tests** (test module in `src/self_update.rs`)

```rust
// Helper (fill in): builds an api::SnapshotInfo with launcher_version = version
// and one download per (Suffix, sha256) pair; Suffix maps to the exact URL
// file names from the selection rules, url = "https://x/<file name>",
// sha256_url = Some("https://x/<file name>.sha256") when sha256 is Some.
// Use version "99.0.0" for every test that must pass the version gate
// (it is newer than CURRENT_VERSION = "2.0.0").
fn snap(version: Option<&str>, downloads: &[(Suffix, Option<bool>)]) -> api::SnapshotInfo { ... }
enum Suffix { WinZip, AppImage, TarGz, MacZip }
```

Tests (use `std::env::temp_dir()`-based paths for `current_exe`/`appimage`; a real writable dir from `temp_dir()`, and a file created in it for "target exists"):

```rust
#[test] fn version_compare_matrix() {
    assert!(version_is_newer("2.0.0", "2.0.1"));
    assert!(version_is_newer("2.0.9", "2.1.0"));
    assert!(version_is_newer("1.9.9", "2.0.0"));
    assert!(!version_is_newer("2.1.0", "2.1.0"));
    assert!(!version_is_newer("2.2.0", "2.1.0"));
    assert!(!version_is_newer("garbage", "2.1.0"));
    assert!(!version_is_newer("2.1.0", "snapshot5"));
}

#[test] fn plan_no_update_when_index_has_no_launcher_version() {
    // form LinuxAppImage, valid current_exe/appimage files, downloads incl. AppImage with sha256,
    // but launcher_version None → NoUpdate (e.g. snap(None, &[(Suffix::AppImage, Some(true))]))
}

#[test] fn plan_no_update_when_version_not_newer() {
    // launcher_version equal to CURRENT_VERSION, and one parseable-but-lower
    // (e.g. "0.0.1") → NoUpdate in both cases
}

#[test] fn plan_proceeds_linux_appimage() {
    // launcher_version "99.0.0"; appimage = a real file in a unique temp subdir;
    // Proceed, plan.target == that file, plan.artifact.url ends "jipipe-launcher-linux-x64.AppImage"
}

#[test] fn plan_proceeds_macos_bundle_resolves_bundle_root() {
    // current_exe crafted as <tmp>/JIPipe Launcher.app/Contents/MacOS/jipipe-launcher (create dirs+file)
    // target == <tmp>/JIPipe Launcher.app (the directory)
}

#[test] fn plan_skips_when_sha256_url_missing() { /* Review Focus #2 */ }

#[test] fn plan_skips_appimage_without_appimage_var() {
    // form LinuxAppImage, appimage None → Skip
}

#[test] fn plan_skips_appimage_mount_without_appimage_var() {
    // Review Focus #1: form LinuxBinary, current_exe = <tmp>/.mount_fake/jipipe-launcher (path contains "/tmp/.mount_"), appimage Some(_) → Skip
}

#[test] fn plan_skips_when_target_dir_not_writable() {
    // Unix-only (#[cfg(unix)]): chmod 0o555 a temp dir containing the target file → Skip; restore perms in a finally-block style (cleanup in the test even on failure: use a guard struct or just re-chmod before asserts)
    // Skip the test entirely when running as root (root bypasses perms): if unsafe { libc::geteuid() } == 0 { return; }
}

#[test] fn plan_skips_macos_when_exe_outside_bundle() { /* current_exe without 3 parents → Skip */ }

#[test] fn is_dir_writable_reflects_permissions() { /* temp dir true; 0o555 dir false (#[cfg(unix)], root guard as above) */ }
```

Fill in the helper bodies so each assertion above is concrete; `exe()`/`appimg()` create the needed temp files once per test (unique subdirs to avoid cross-test interference).

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test self_update 2>&1 | tail -20`
Expected: FAIL (module doesn't exist → add `mod self_update;` to `main.rs` first, then compile errors on the undefined items).

- [ ] **Step 3: Implement** `src/self_update.rs` with exactly the pinned signatures and rules. `version_is_newer`: split on `.`, exactly 3 parts, all parseable as `u32`, tuple compare `installed < available`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test self_update 2>&1 | tail -20`
Expected: PASS.

- [ ] **Step 5: Run the full suite** (regression check)

Run: `cargo test 2>&1 | tail -10`
Expected: all green.

- [ ] **Step 6: Commit**

```bash
git add src/self_update.rs src/main.rs Cargo.toml Cargo.lock
git commit -m "Add self-update plan selection (version compare, form, target, writability)"
```

---

### Task 3: Staged download with SHA-256 verification

**Files:**
- Modify: `src/self_update.rs`

**Interfaces:**
- Consumes: `download::download_file` (`src/download.rs` — `(url, dest, on_progress, cancel) -> Result<DownloadResult, String>`), `archive::extract`, `UpdatePlan` (Task 2). **No dependency on `gui.rs`** — progress is reported through a callback, which Task 7's worker wraps with `send_progress`.
- Produces (used by Tasks 5, 7):
  - `#[derive(Debug, Clone)] pub struct StagedUpdate { pub plan: UpdatePlan, pub staged_path: PathBuf, pub sha256: String }` — `staged_path` is the file/dir ready to be applied (exe/binary/AppImage file, or the directory containing the new macOS bundle); `sha256` is the verified lowercase hex digest of the **downloaded artifact file** (the zip/AppImage/tar.gz, not the extracted content).
  - `pub fn staging_root(plan: &UpdatePlan, form: InstallForm) -> PathBuf`
  - `pub fn download_and_stage(plan: &UpdatePlan, on_progress: impl FnMut(u64, u64, f64), cancel: &std::sync::atomic::AtomicBool) -> Result<StagedUpdate, String>`
  - `pub fn verify_sha256_file(path: &Path, expected_hex: &str) -> Result<(), String>`

Staging layout (pinned):
- `Windows` / `LinuxBinary`: `std::env::temp_dir().join("jipipe-launcher-update-<version>")` dir.
- `MacosBundle`: **`plan.target.parent().join(".jipipe-launcher-update-<version>")`** — same filesystem as the bundle so the later renames can't cross devices (Review Focus #3).
- `LinuxAppImage`: same as Windows/LinuxBinary.
- Inside: download the artifact to `<root>/artifact.<ext>` (ext from URL: `.zip`/`.AppImage`/`.tar.gz`); fetch the digest from `plan.artifact.sha256_url` into `<root>/artifact.sha256` via a small plain reqwest GET (reuse the 10 s client pattern from `api.rs`); trim whitespace; `verify_sha256_file` (streaming `sha2::Digest` over the artifact, compare lowercase hex; mismatch → `Err("checksum mismatch")`).
- Then produce the apply-ready staged item:
  - `Windows`: `archive::extract` the zip to `<root>/extract`, staged_path = `<root>/extract/jipipe-launcher-win64.exe`.
  - `LinuxBinary`: `archive::extract` the tar.gz, staged_path = the extracted `jipipe-launcher-linux-x64` file (after the same single-subdir flattening `instance::install_instance` does — factor the logic inline, don't call the instance swap).
  - `MacosBundle`: `archive::extract` the zip to `<root>/extract`, staged_path = `<root>/extract` (the directory containing `JIPipe Launcher.app`).
  - `LinuxAppImage`: staged_path = the downloaded `.AppImage` file itself.
- **Cleanup contract (Review Focus #5):** on any error (download, fetch, mismatch, extract), remove `<root>` recursively (best-effort) and return `Err`.
- Progress: call `on_progress(downloaded, total, speed_bps)` straight through from `download_file`'s callback (throttling and GUI wakeup are the caller's concern; Task 7 wraps it with `send_progress`). The "Updating launcher" screen itself is Task 7's `ProgressMessage::UpdatingLauncher`, sent once by the worker before calling this function.

- [ ] **Step 1: Write the failing tests**

Local-HTTP-free tests (no network): build real files in a temp dir and call the pure parts.

```rust
#[test]
fn verify_sha256_passes_and_fails() {
    // file b"jipipe" → sha256 hex via sha2 in the test; verify_sha256_file ok;
    // wrong digest → Err containing "checksum mismatch"; missing file → Err
}

#[test]
fn staging_root_linux_is_temp_dir() {
    // form LinuxBinary → starts with std::env::temp_dir() and contains the version
}

#[test]
fn macos_staging_lives_in_bundle_parent() {
    // Review Focus #3: plan.target = <tmp>/X/JIPipe Launcher.app →
    // staging_root starts with <tmp>/X (NOT env::temp_dir() when they differ:
    // use a nested temp dir <tmp>/nesting so the two differ)
}

#[test]
fn download_and_stage_cleans_up_on_failure() {
    // Review Focus #5: plan with artifact url "http://127.0.0.1:1/none.zip" (connection refused)
    // → Err; staging root removed (assert !exists)
}
```

(`download_and_stage` no longer needs a `tx`/`ctx` — the callback is `|_, _, _| {}` in tests.)

The full happy-path staging (real download + extract) is exercised in Task 10's manual E2E; here only the failure contract + layout is pinned.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test self_update 2>&1 | tail -20`
Expected: FAIL (undefined functions).

- [ ] **Step 3: Implement** per the pinned layout/contract. For the digest fetch: small private `fn fetch_sha256_url(url: &str) -> Result<String, String>` (reqwest blocking GET, 10 s timeout, non-2xx → Err, body `trim()`ed).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test self_update 2>&1 | tail -20`
Expected: PASS (including Task 2's tests).

- [ ] **Step 5: Commit**

```bash
git add src/self_update.rs
git commit -m "Add staged launcher download with SHA-256 verification"
```

---

### Task 4: Pending-update flag in Config

**Files:**
- Modify: `src/config.rs`

**Interfaces:**
- Consumes: nothing new.
- Produces (used by Tasks 5, 6, 7):
  - `#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)] pub struct PendingLauncherUpdate { pub version: String, pub staged_path: PathBuf, pub sha256: String }`
  - `Config.pending_launcher_update: Option<PendingLauncherUpdate>` with `#[serde(default)]` (files written by 2.0.0 have no such key → `None`).
  - `impl Config { pub fn take_pending_launcher_update(&mut self) -> Option<PendingLauncherUpdate> }` (get + set None)
  - `impl Config { pub fn set_pending_launcher_update(&mut self, p: PendingLauncherUpdate) }`

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn config_without_pending_key_deserializes() {
    // r#"{"api_base_url":"https://jipipe.hki-jena.de"}"# → pending_launcher_update is None
}

#[test]
fn pending_flag_round_trips() {
    // set → to_string → from_str → equal (version, staged_path, sha256)
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test config 2>&1 | tail -20`
Expected: FAIL (no such field/methods).

- [ ] **Step 3: Implement.**

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test config 2>&1 | tail -20`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/config.rs
git commit -m "Add pending-launcher-update flag to Config"
```

---

### Task 5: The `--self-update` child (wait, apply, relaunch)

**Files:**
- Modify: `src/self_update.rs`
- Modify: `src/config.rs` (add `Config::load_from` / `Config::save_to` with explicit-path variants; `load()`/`save()` delegate to them — production behavior unchanged; needed so `with_pending_flag` tests never touch the real settings.json)

**Interfaces:**
- Consumes: `InstallForm`, `UpdatePlan`, `PendingLauncherUpdate` (Task 4), `resolve_target`-shared selection rules (Task 2).
- Produces (used by Tasks 6, 7):
  - `pub fn perform_update(staged: &Path, parent_pid: u32, form: InstallForm, plan: &UpdatePlan) -> Result<PathBuf, String>` — (1) `wait_for_parent(parent_pid, 10 s)`; (2) handle the pending flag via `with_pending_flag` (see Step 1 tests): take the flag into a local, clear + save; (3) `apply(form, staged, &plan.target)`; (4) on `Err`: re-set the pending flag from the local (or `None`), save, return `Err`; on `Ok` return the path of the new binary to relaunch:
    - `Windows` / `LinuxBinary` / `LinuxAppImage` → `plan.target`
    - `MacosBundle` → `plan.target.join("Contents/MacOS/jipipe-launcher")`
  - `pub fn resolve_target(form: InstallForm, current_exe: &Path, appimage: Option<&Path>) -> Option<PathBuf>` — the target half of the selection rules (Task 2 rule 4), shared by `select_plan` and `run_child`.
  - `pub fn relaunch(new_bin: &Path, args: &[String]) -> Result<(), String>` — detached spawn with null stdio (same pattern as `launcher::launch`), **no exit inside**; `run_child` calls it then `std::process::exit(0)`. Exists so the Ok-path relaunch is testable with a stub binary without ever spawning the real launcher.
  - `pub fn run_child(staged: &Path, parent_pid: u32, relaunch_args: &[String]) -> !` — resolves `form = detect_form()` and the target via `resolve_target` (factored out of `select_plan`, see Interfaces), with `plan = UpdatePlan { version, target, artifact }` built minimally for the apply call (version comes from the pending flag's `version`; the artifact's URL fields are not used by `apply`). Calls `perform_update`; on `Ok(new_bin)`: `relaunch(&new_bin, relaunch_args)` then `std::process::exit(0)`. On `Err`: `eprintln!`, `std::process::exit(1)` — **no GUI is ever created in child mode** (a failed replace is repaired on the next normal launch: the restored pending flag is cleared and the update re-triggered by the version check).
  - `fn with_pending_flag<R>(path: &Path, f: impl FnOnce(&mut Option<PendingLauncherUpdate>) -> Result<R, String>) -> Result<R, String>` — load config from `path`, hand the flag to `f`, always save back to `path`; `perform_update` uses it with `platform::config_path()`, tests with a temp file (never the real user config).
  - `fn wait_for_parent(pid: u32, timeout: Duration)` — Windows: `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)` + `GetExitCodeProcess` poll every 200 ms; Unix: `libc::kill(pid as i32, 0) == 0` poll. Never fails on timeout (proceed; a still-locked file makes `apply` fail via the normal error path).

Apply per form (pinned):
- `Windows`: `windows_sys::Win32::System::FileApis::MoveFileExW(staged, target, MOVEFILE_REPLACE_EXISTING)` — `Err` when non-zero. (The parent process is dead by then; if a *second* launcher instance holds the file, `MoveFileEx` fails → error path, Review Focus #4.)
- `LinuxBinary` / `LinuxAppImage`: `fs::copy(staged, <target>.updatetmp)` → `set_permissions(0o755)` → `fs::rename(<target>.updatetmp, target)`. On any step's error: best-effort remove the tmp file, return `Err`.
- `MacosBundle`: `fs::rename(plan.target, plan.target.parent().join(".JIPipe Launcher.app.old"))` (fixed name, NOT versioned — pre-clear of the stale `.old` only works with a deterministic name; a versioned name would accumulate orphans across failed updates; controller-ruled, supersedes the earlier `.jipipe-launcher-<version>.old` pin) → `fs::rename(staged.join("JIPipe Launcher.app"), plan.target)` → best-effort `fs::remove_dir_all(.old)` → strip quarantine: `let _ = xattr::remove(plan.target, "com.apple.quarantine")` and `let _ = xattr::remove(&plan.target.join("Contents/MacOS/jipipe-launcher"), "com.apple.quarantine")` (errors ignored — the attribute may not exist). If either rename fails: best-effort rename `.old` back, `Err`.

- [ ] **Step 1: Write the failing tests**

`apply` is `pub(crate)`-testable via `perform_update` with injected paths; use a **fake plan** whose target is a temp file (not the real binary).

**Test hygiene (controller ruling — binding):** no test in this task may spawn the real launcher binary or a real JIPipe process (the repo previously had a test that launched real JIPipe — fixed in `9eecf81` — do not reintroduce that class of test). Factor the post-update relaunch out of `run_child` into `pub fn relaunch(new_bin: &Path, args: &[String]) -> Result<(), String>` (detached spawn, null stdio, **no exit inside**; `run_child` calls it then `std::process::exit(0)`). The Ok-path relaunch is tested with a stub binary (e.g. `/bin/true`), never the real one. The end-to-end `run_child` path is Task 10 E2E.

```rust
fn temp_target() -> (tempfile-ish PathBuf target file, UpdatePlan pointing at it) { /* create file, plan {version: "9.9.9", target, artifact: minimal} */ }

#[test]
fn perform_update_linux_applies_new_binary() {
    // form LinuxBinary, parent_pid = a spawned `sleep 0.2` child (std::process::Command) — or pid 0 sentinel? NO: use the real spawned sleep pid so wait_for_parent exercises.
    // Pre-set the pending flag via Config file manipulation is NOT needed: perform_update reads whatever is there (None is fine — take returns None, nothing to restore).
    // staged = a temp file with different content; after Ok: target content == staged content; returned path == target.
}

#[test]
fn perform_update_restores_pending_flag_on_apply_failure() {
    // Review Focus #4: seed the real settings.json? NO — perform_update uses platform::config_path(). Instead: make apply fail deterministically:
    // target = a *directory* named like a file for LinuxBinary (fs::copy over a dir errors) → Err.
    // For the flag-restore assertion, the flag handling is factored into
    //   fn with_pending_flag<R>(path: &Path, f: impl FnOnce(&mut Option<PendingLauncherUpdate>) -> Result<R, String>) -> Result<R, String>
    // (load config FROM path → run f taking the Option → save TO path) so the
    // test drives it against a temp settings file — NEVER the real
    // platform::config_path(), which would pollute the user's settings.json.
    // perform_update calls it with platform::config_path(). `Config` gains
    //   pub fn load_from(path: &Path) -> Config   (load() delegates to it)
    //   pub fn save_to(&self, path: &Path) -> std::io::Result<()>   (save() delegates)
    // (production behavior identical). Test assertions:
    //   with_pending_flag(temp, |flag| { *flag = Some(seeded); Err("boom") }) → flag restored to seeded, temp config on disk has it.
    //   with_pending_flag(temp, |flag| { let v = flag.take(); Ok(v) }) → cleared on disk.
}

#[test]
fn resolve_target_matrix() {
    // Windows → current_exe; LinuxBinary → current_exe; LinuxAppImage → appimage value; None appimage → None;
    // MacosBundle → 3 parents up (crafted nested temp path); short path → None
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test self_update 2>&1 | tail -20`
Expected: FAIL (undefined items).

- [ ] **Step 3: Implement** `perform_update`, `run_child`, `wait_for_parent`, `resolve_target`, `with_pending_flag`, and the per-form `apply` bodies exactly as pinned. The `sleep`-pid helper for the first test: `Command::new("sleep").arg("0.2").spawn()`; on non-Unix (dev on Windows) use `timeout /t 1` — or simply use the current test process pid's *parent*… keep it simple: spawn `sleep 0.2` on Unix and document that this test is `#[cfg(unix)]`; on Windows the parent-wait path is covered by the Task 10 E2E.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test self_update 2>&1 | tail -20`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/self_update.rs src/config.rs
git commit -m "Add --self-update child: parent wait, per-OS replace, relaunch, pending-flag restore"
```

---

### Task 6: main.rs dispatch + startup recovery

**Files:**
- Modify: `src/main.rs`

**Interfaces:**
- Consumes: `self_update::{run_child, verify_staged}` (Tasks 2–5), `config::Config` (Task 4).
- Produces: child-mode CLI contract **`jipipe-launcher --self-update <staged-path> --parent <pid> --relaunch <original args…>`**. `gui::LauncherApp::new`'s signature is unchanged.
- `self_update::verify_staged(pending: &PendingLauncherUpdate) -> Result<(), String>` — `staged_path` exists and (for file targets) its SHA-256 equals `pending.sha256` **or** the staged path is the macOS extract dir (no single file to hash) → exists check only. Pin the simpler rule: if `staged_path` is a file → hash must match; if a dir → existence suffices.

- [ ] **Step 1: Write the failing tests** (in `main.rs` test module)

```rust
#[test]
fn parse_self_update_args() {
    // extract a pure fn:
    //   fn parse_self_update(args: &[String]) -> Option<(PathBuf, u32, Vec<String>)>
    // full valid args → Some((staged, pid, relaunch)); missing any of the three
    // markers → None; `--relaunch` with zero following args → Some with empty vec.
}

#[test]
fn verify_staged_accepts_matching_file_and_missing_ok_for_dir() {
    // temp file with known content: pending.sha256 correct → Ok; wrong → Err;
    // temp dir: exists → Ok; removed → Err
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test 2>&1 | grep -E "parse_self_update|verify_staged"`
Expected: FAIL.

- [ ] **Step 3: Implement in `main()`**

At the top of `main()`, before any config/GUI work:
```rust
let args: Vec<String> = env::args().collect();
if let Some((staged, parent, relaunch)) = parse_self_update(&args) {
    self_update::run_child(&staged, parent, &relaunch); // -> !
}
```

Startup recovery, after `let mut config = config::Config::load();` — **silent cleanup only, no GUI involvement** (the flag is a diagnostic/cleanup trigger, not a gate; a repeated failure surfaces via the transient screen during its own attempt):
```rust
if let Some(pending) = config.take_pending_launcher_update() {
    match self_update::verify_staged(&pending) {
        Ok(()) => { /* staged intact: leave it, the version check re-triggers the update */ }
        Err(_) => { let _ = std::fs::remove_file(&pending.staged_path);
                    let _ = std::fs::remove_dir_all(&pending.staged_path); }
    }
    let _ = config.save(); // flag cleared in both arms
}
```
`config` stays immutable after this; `LauncherApp::new` gains **no** new parameter (see Task 7).

- [ ] **Step 4: Run tests + build**

Run: `cargo test 2>&1 | tail -10 && cargo build 2>&1 | tail -3`
Expected: PASS + clean build.

- [ ] **Step 5: Commit**

```bash
git add src/main.rs src/self_update.rs
git commit -m "Handle --self-update dispatch and pending-update cleanup on startup"
```

---

### Task 7: GUI integration (states, mockup, worker branch)

**Files:**
- Modify: `src/gui.rs`

**Interfaces:**
- Consumes: `self_update::{select_plan, detect_form, download_and_stage, StagedUpdate, UpdateAction}` (Tasks 2–5), `config::PendingLauncherUpdate` (Task 4).
- Produces: `ProgressMessage::UpdatingLauncher(String)`, `ProgressMessage::UpdateFailed(String)` (the error message; the "version" is folded into the message text by the sender), `GuiState::UpdatingLauncher { version: String, downloaded: u64, total: u64, speed_bps: f64 }`, `GuiState::UpdateFailed(String)` (renders heading + message + "Continuing with JIPipe…" note; **no button** — the JIPipe flow's next message replaces this state automatically), `MockupState::UpdatingLauncher` + `MockupState::UpdateFailed` (mockup `ALL` grows 7 → 9). No change to `UserIntent` or `LauncherApp::new`.

- [ ] **Step 1: Add the state machinery (isolated, compilable on its own)**

  - `ProgressMessage::UpdatingLauncher(String)` and `ProgressMessage::UpdateFailed(String)` variants.
  - `GuiState::UpdatingLauncher { version, downloaded, total, speed_bps }`; in `draw_body`, render like `Downloading` with heading `format!("Updating launcher to {}…", version)` and **no Cancel button** (Global Constraint 1); same progress bar/speed/ETA lines.
  - `GuiState::UpdateFailed(message)`; in `draw_body`: heading `"Launcher update failed"` (JIPipe danger color, like `Error`), the message, and a muted note `"Continuing with JIPipe…"`; no buttons.
  - `poll_messages`: `UpdatingLauncher(version)` → set state; `UpdateFailed(msg)` → set state. (No further arms needed: after the worker sends `UpdateFailed`, the JIPipe flow sends its own first message — `UpToDate`, `Downloading(version)`, `OfflineMode`, or `Error` — and each of those existing arms replaces the `UpdateFailed` state, which is the mechanism that unblocks the screen.)
  - `MockupState::UpdatingLauncher`, label `"Updating launcher"`; `MockupState::UpdateFailed`, label `"Update failed"` (both unique vs the existing 7); `to_state`: `UpdatingLauncher` = same deterministic 512 MiB / 1 GiB / 15 MiB/s values as `Downloading`; `UpdateFailed` = `"checksum mismatch"`; `from_state` arms for both. Round-trip and label-uniqueness tests adapt (count 9).
  - Headless tests (existing `render_shapes` harness): `render_updating_launcher_paints_progress_bar` — assert the periwinkle fill + track colors exactly like `render_downloading_state_paints_progress_bar_with_primary`, and that the heading contains `"Updating launcher to"`; `render_update_failed_shows_danger_heading` — assert the heading `"Launcher update failed"` uses `theme::LIGHT.danger` and the note `"Continuing with JIPipe…"` is present.

- [ ] **Step 2: Run the new headless tests to verify they fail**

Run: `cargo test render_updating 2>&1 | tail -10; cargo test render_update_failed 2>&1 | tail -10`
Expected: FAIL.

- [ ] **Step 3: Implement the worker branch**

In `spawn_worker` (gui.rs), immediately after the successful `api::fetch_latest_snapshot` and **before** the JIPipe `needs_update` logic:

```rust
// Launcher self-update check (reuses this same API response). On any
// failure, send the transient UpdateFailed message and CONTINUE with the
// JIPipe flow below in this same thread — a launcher-update failure never
// blocks the launch (spec requirement 5). The JIPipe flow's first message
// replaces the UpdateFailed screen.
let form = self_update::detect_form();
let current_exe = std::env::current_exe().unwrap_or_default();
let appimage = std::env::var_os("APPIMAGE").map(std::path::PathBuf::from);
if let UpdateAction::Proceed(plan) =
    self_update::select_plan(&snapshot, form, &current_exe, appimage.as_deref())
{
    send_progress(&tx, &ctx, ProgressMessage::UpdatingLauncher(plan.version.clone()));
    let update_failed = match self_update::download_and_stage(
        &plan,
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
        Ok(staged) => {
            let mut cfg = config.clone();
            cfg.set_pending_launcher_update(config::PendingLauncherUpdate {
                version: staged.plan.version.clone(),
                staged_path: staged.staged_path.clone(),
                sha256: staged.sha256.clone(),
            });
            let _ = cfg.save();
            let relaunch_args: Vec<String> = std::env::args().skip(1).collect();
            match std::process::Command::new(std::env::current_exe().ok().unwrap_or_default())
                .arg("--self-update").arg(&staged.staged_path)
                .arg("--parent").arg(std::process::id().to_string())
                .arg("--relaunch").args(&relaunch_args)
                .spawn()
            {
                Ok(_) => std::process::exit(0),
                Err(e) => Some(format!("Failed to start launcher update: {}", e)),
            }
        }
        Err(e) => Some(format!("Launcher update failed: {}", e)),
    };
    if let Some(err) = update_failed {
        send_progress(&tx, &ctx, ProgressMessage::UpdateFailed(err));
    }
}
// …existing JIPipe flow continues unchanged…
```

(`NoUpdate` / `Skip` need no action; write the match as `if let Proceed(..)`, as shown.)

- [ ] **Step 4: Add the non-blocking regression test (Review Focus #5)**

`update_failed_state_is_replaced_by_jipipe_flow`: the state machine must replace `UpdateFailed` with the next JIPipe-flow message (that replacement is what unblocks the screen — the worker sends `UpdateFailed` and then falls into the JIPipe branch in the same thread). Test via `poll_messages` on a test app that holds a sender: add a `#[cfg(test)]` constructor `fn new_with_channel_for_testing(state: GuiState) -> (Self, Sender<ProgressMessage>)` alongside `new_for_testing` (which keeps using a dropped sender). Then:

```rust
#[test]
fn update_failed_state_is_replaced_by_jipipe_flow() {
    let (mut app, tx) = new_with_channel_for_testing(GuiState::Checking);
    let ctx = egui::Context::default();
    tx.send(ProgressMessage::UpdateFailed("checksum mismatch".into())).unwrap();
    app.poll_messages(&ctx);
    assert!(matches!(app.state, GuiState::UpdateFailed(_)));
    // The JIPipe flow's first message (any of UpToDate/Downloading/OfflineMode)
    // replaces the failure screen:
    tx.send(ProgressMessage::UpToDate("6.0.0 (snapshot 1)".into())).unwrap();
    app.poll_messages(&ctx);
    assert!(matches!(app.state, GuiState::UpToDate(_)));
}
```

- [ ] **Step 5: Run full suite + manual mockup smoke**

Run: `cargo test 2>&1 | tail -10`
Expected: all green (round-trip count 9).
Run (Linux dev box): `cargo run -- --mockup` — visually confirm "Updating launcher" and "Update failed" strip entries render correctly.

- [ ] **Step 6: Commit**

```bash
git add src/gui.rs
git commit -m "Add UpdatingLauncher/UpdateFailed GUI states; self-update never blocks the JIPipe flow"
```

---

### Task 8: CI — publish SHA-256 siblings

**Files:**
- Modify: `.gitlab-ci.yml` (all three `publish:*` jobs)

**Interfaces:**
- Consumes: existing upload loop in each publish job.
- Produces: for every uploaded artifact `<f>`, an additional package file `<f>.sha256` containing the lowercase hex SHA-256 digest, one line (Global Constraint 9).

- [ ] **Step 1: Linux** — in `publish:linux`, extend the existing `for f in …` loop body:
```bash
        sha256sum "$f" | awk '{print $1}' > "$f.sha256"
        curl --header "PRIVATE-TOKEN: $PACKAGE_UPLOAD_TOKEN" \
             --upload-file "$f.sha256" \
             --retry 3 --retry-delay 5 --retry-all-errors \
             "$CI_API_V4_URL/projects/$CI_PROJECT_ID/packages/generic/$PACKAGE_NAME/$VERSION/$f.sha256" \
             --fail-with-body
```
(Keep the existing artifact upload; add the hash upload per file. Also add the `*.sha256` files to the job's `artifacts: paths`.)

- [ ] **Step 2: macOS** — in `publish:macos`, same pattern but `shasum -a 256 "jipipe-launcher-macos.zip" | awk '{print $1}'` (macOS runner has `shasum`, not `sha256sum`); upload + artifact.

- [ ] **Step 3: Windows** — in `publish:windows` PowerShell loop:
```powershell
        $hash = (Get-FileHash $f -Algorithm SHA256).Hash.ToLower()
        Set-Content -Path "$f.sha256" -Value $hash -NoNewline
        curl.exe --header "PRIVATE-TOKEN: $env:PACKAGE_UPLOAD_TOKEN" --upload-file "$f.sha256" --retry 3 --retry-delay 5 --retry-all-errors "$url.sha256" --fail-with-body
```
(Add `*.sha256` to artifacts.)

- [ ] **Step 4: Validate YAML locally**

Run: `python3 -c "import yaml,sys; yaml.safe_load(open('.gitlab-ci.yml')); print('yaml ok')"` (or `ruby -ryaml -e "YAML.load_file('.gitlab-ci.yml')"` if python-yaml is absent)
Expected: `yaml ok`. Bash syntax: `bash -n` can't lint the inline `script` strings — rely on the next step.

- [ ] **Step 5: Commit**

```bash
git add .gitlab-ci.yml
git commit -m "Publish SHA-256 siblings for all launcher artifacts"
```

- [ ] **Step 6: Push to master and watch the pipeline**

Push this branch (or the plan's feature branch) → the `build:*`/`package:*`/`publish:linux` jobs run on master (all publish jobs have `only: [tags, master]`). Confirm the publish log shows both `Uploading jipipe-launcher-linux-x64.AppImage …` and the `.sha256` sibling, and the "Verifying uploads" step still passes.
Expected: pipeline green; new `<file>.sha256` entries exist in the `snapshot<pipeline>` package.

---

### Task 9: CMS — tagged selection, `launcherVersion`, `sha256Url` pairing

**Repo:** `/data/src/jipipe-cms-website` (separate git repo; commit there).

**Files:**
- Modify: `src/main/java/org/hkijena/jipipecmswebsite/schemas/ReleaseSchemaContentEntry.java`
- Modify: `src/main/java/org/hkijena/jipipecmswebsite/schemas/ReleaseDownloadSchemaContentEntry.java`
- Modify: `src/main/java/org/hkijena/jipipecmswebsite/services/GitLabSnapshotService.java`
- Modify: `src/test/java/org/hkijena/jipipecmswebsite/services/GitLabSnapshotServiceTest.java`

**Interfaces:**
- Consumes: `GitLabPackageService.listPackages(projectId, name, type, limit)` (newest-first), `GitLabPackageFile` (`id`, `fileName`).
- Produces: JSON on `/api/snapshots/latest`: `data.launcherVersion` (String, tagged launcher version or absent) and per-launcher-download `sha256Url` (String, package-file download URL of the `.sha256` sibling, or absent). Non-launcher downloads are untouched.

Schema (pinned):
```java
// ReleaseSchemaContentEntry
@JsonProperty("launcherVersion")
private String launcherVersion;

// ReleaseDownloadSchemaContentEntry
@JsonProperty("sha256Url")
private String sha256Url;   // Lombok @Builder picks it up; existing builder calls leave it null
```

Service (pinned): `getLatestLauncherDownloads()` becomes the tagged-aware version —
1. `listPackages(launcherProjectId, launcherPackageName, "generic", 10)` → filter `version != null && !version.startsWith("snapshot")` → first match (list is newest-first); none → `log.warn("No tagged jipipe-launcher package found; launcher self-update index disabled")` and return empty list **and leave `launcherVersion` unset**.
2. `listPackageFiles(...)` for that package.
3. Build downloads exactly as today (`launcherName` mapping, `Misc` os, package-file URL) **plus**: for each recognized artifact, if a sibling file `<fileName>.sha256` exists in the file list, set `sha256Url` to its package-file download URL (same `String.format` URL builder — factor it into a private `packageFileUrl(long id)`).
4. `appendLauncherDownloads` additionally sets `release.getData().setLauncherVersion(taggedPackage.getVersion())` — so `getLatestLauncherDownloads` must also expose the version: change its return to a small public record `LauncherIndex(String version, List<ReleaseDownloadSchemaContentEntry> downloads)` (single caller, verified — the internal call in `appendLauncherDownloads`).

- [ ] **Step 1: Rewrite/extend the failing tests** in `GitLabSnapshotServiceTest`

Update `mockLatestLauncherPackage()` to mock **two** packages — tagged `2.1.0` (older `createdAt`) and `snapshot9` (newer) — and add `.sha256` siblings for two of the four artifacts (e.g. `jipipe-launcher-macos.zip.sha256` id 1247, `jipipe-launcher-linux-x64.AppImage.sha256` id 1248):

```java
@Test
void appendsLatestTaggedLauncherDownloads_withLauncherVersionAndSha256Pairing() {
    mockLatestTaggedAndSnapshotLauncherPackages();
    when(gitHubReleaseService.getLatestPrereleaseAsRelease()).thenReturn(githubRelease());

    SquidexContentResponse<ReleaseSchemaContentEntry> release = service.getLatestSnapshotAsRelease();

    assertEquals("2.1.0", release.getData().getLauncherVersion(),
            "must advertise the tagged version, not the newer snapshot");
    // 4 launcher downloads from the TAGGED package only:
    long launcherCount = release.getData().getDownloads().stream()
            .filter(d -> d.getName().startsWith("Launcher")).count();
    assertEquals(4, launcherCount);
    ReleaseDownloadSchemaContentEntry mac = downloadNamed(release, "Launcher (macOS .zip)");
    assertEquals("https://gitlab.example.com/RGerst/jipipe-launcher/-/package_files/1247/download", mac.getSha256Url());
    ReleaseDownloadSchemaContentEntry winZip = downloadNamed(release, "Launcher (Windows .zip)");
    assertNull(winZip.getSha256Url(), "no sibling uploaded → no sha256Url");
}

@Test
void noTaggedLauncherPackage_advertisesNothing() {
    // only a snapshot* package mocked →
    assertNull(release.getData().getLauncherVersion());
    // zero Launcher downloads; JIPipe downloads intact
}
```

Keep the existing failure-path test (`launcherLookupFailure_doesNotFailSnapshotRelease`) green; update `appendsLatestLauncherDownloads_whenGitLabFallback` to the new tagged mock (its launcher assertions stay).

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd /data/src/jipipe-cms-website && mvn -q test -Dtest=GitLabSnapshotServiceTest 2>&1 | tail -25`
Expected: FAIL (no `getLauncherVersion`, snapshot package still wins).

- [ ] **Step 3: Implement** schema fields + service refactor per the pinned shape.

- [ ] **Step 4: Run the full CMS test suite**

Run: `cd /data/src/jipipe-cms-website && mvn -q test 2>&1 | tail -15`
Expected: BUILD SUCCESS, all tests green (including `ApiControllerTest`, `PagesControllerTest` — the Thymeleaf page rendering must not break from the new properties; if a template test snapshots JSON, update it in this task).

- [ ] **Step 5: Commit in the CMS repo**

```bash
cd /data/src/jipipe-cms-website
git add src/main/java/org/hkijena/jipipecmswebsite/schemas/ReleaseSchemaContentEntry.java \
        src/main/java/org/hkijena/jipipecmswebsite/schemas/ReleaseDownloadSchemaContentEntry.java \
        src/main/java/org/hkijena/jipipecmswebsite/services/GitLabSnapshotService.java \
        src/test/java/org/hkijena/jipipecmswebsite/services/GitLabSnapshotServiceTest.java
git commit -m "Advertise tagged launcher version and sha256 checksums on the snapshot index"
```

---

### Task 10: Rollout + per-OS E2E verification

No code. This task executes the spec's rollout order and proves the feature end-to-end on each OS before the first self-updatable tag ships.

- [ ] **Step 1: Deploy the CMS** — merge Task 9's branch in `jipipe-cms-website` per that repo's normal flow (its CI deploys to `jipipe.hki-jena.de`). Verify live:
  Run: `curl -s https://jipipe.hki-jena.de/api/snapshots/latest | python3 -m json.tool | grep -iE "launcher|sha256"`
  Expected: launcher entries still present (today: from the `snapshot*` package, **without** `launcherVersion` — correct, since no tagged launcher package exists yet).

- [ ] **Step 2: Merge the launcher feature branch** (Tasks 1–8) into `master`. The master pipeline (Task 8) now publishes `.sha256` siblings. Verify one live:
  Run: fetch the latest snapshot package's file list via the CMS endpoint after the pipeline, or
  `curl -s <one published .sha256 package_files URL>` and compare to `sha256sum` of the same file downloaded locally.
  Expected: digests match.

- [ ] **Step 3: Tag `2.1.0`** in `jipipe-launcher` (bump `version` in `Cargo.toml` to `2.1.0` in a small commit first — `CURRENT_VERSION` is `env!("CARGO_PKG_VERSION")`). The tag pipeline publishes the tagged package + hashes.
  Verify live: `curl -s https://jipipe.hki-jena.de/api/snapshots/latest | python3 -c "import json,sys; d=json.load(sys.stdin)['data']; print(d.get('launcherVersion')); [print(x['name'], x.get('sha256Url')) for x in d['downloads'] if x['name'].startswith('Launcher')]"`
  Expected: `2.1.0` and a `sha256Url` on every launcher artifact. From this point, launchers in the field self-update on every future tag — do Step 4's E2E (starting at (a)) immediately, before announcing the release.

- [ ] **Step 4: Per-OS E2E** (pinned procedure, two tags — 2.1.0 is the first self-updatable release, so prove the mechanism with a 2.1.0 → 2.1.1 upgrade):
  (a) tag `2.1.0`, install its artifact fresh → launches normally against the live index (`launcherVersion == own` → `NoUpdate`, no "Updating launcher" screen);
  (b) tag `2.1.1` (version bump only, no code change), re-run the 2.1.0 binary → it must self-update to 2.1.1, restart, and complete the JIPipe flow;
  (c) kill the child mid-replace (Ctrl-C the process right after "Updating launcher…" / or `kill` between parent exit and child replace) → next launch: pending flag handled silently, the update is re-triggered normally by the version check, and the JIPipe flow is never blocked.

  - **Linux (this machine):** both forms — run the tagged `jipipe-launcher-linux-x64.AppImage` and the tar.gz binary from `$HOME`; steps (a)+(b) for each; `$APPIMAGE` path exercised for the AppImage. Also verify the transient failure screen: run the 2.1.0 binary once with `api_base_url` pointed (via `settings.json`) at a URL advertising a bogus launcher version whose artifact 404s → "Launcher update failed" screen → the JIPipe flow completes in the same launch.
  - **Windows:** CI `windows` runner artifacts (portable zip form + installed form from the NSIS installer); steps (a)+(b); observe SmartScreen prompt on the restarted launcher (accepted, Global Constraint 3) and that "Apps & Features" still lists the app.
  - **macOS:** CI `macos` runner artifact; bundle in `~/Applications` (user-writable) for steps (a)+(b); verify no *new* quarantine prompt appears beyond the accepted unsigned-app behavior, and `xattr` shows no `com.apple.quarantine` on the new bundle.

- [ ] **Step 5: Negative checks** (any one OS, Linux here is fine)
  - Read-only install: `mkdir ro && cp <binary> ro/ && chmod 555 ro` → run from `ro/` → no update screen, JIPipe flow proceeds (silent skip, Global Constraint 6).
  - Second instance: run two launcher windows simultaneously → after the first completes self-update, the second's next launch handles the restored pending flag silently and re-triggers the update (Windows lock case; on Linux rename succeeds even with a running instance — document the observed behavior, don't fail the task on it).

- [ ] **Step 6: Close the loop**
  - Update the work item: note on `RGerst/jipipe-launcher#1` summarizing what shipped (tags used, E2E results per OS), and create the **signing follow-up work item** (Authenticode + Apple Developer ID + notarization, per spec decision 3) linked as `relates_to` to #1.
  - Commit any documentation touched (README "Updating" section: one paragraph — the launcher updates itself from tagged releases; manual updates via jipipe.hki-jena.de still work).

---

## Rollout dependency summary

Development order is mostly free within each repo (launcher: 1 → 2 → 3 → 5 → 6 → 7 is the dependency chain; 4 is independent; CMS: Task 9 standalone). **Ship** order is pinned by the spec: Task 9 (CMS) deployed → Task 8 (hashes) on master → first tag (`2.1.0`, Task 10). A launcher built from this branch running against the *old* CMS simply sees no `launcherVersion` and idles on the self-update path — safe to merge in any order, but only the pinned ship order activates the feature.

## Fix wave (final whole-branch review, 2026-10-27) — supersedes the task text above where they conflict

The final review (frontier model, whole branch, both repos) found two Critical cross-repo seams that per-task reviews structurally could not see (each repo's tests use a different, mutually incompatible URL shape). Rulings below are binding for the fix wave.

### C1 — select by CMS `name` label, not URL suffix

CMS launcher URLs are `…/-/package_files/<id>/download` (verified against the live API and the CMS's own tests). `url.ends_with(<file name>)` never matches → the feature is dormant forever. Select instead by the exact CMS `name` labels (stable, pinned by the CMS's `launcherName()`): `Windows → "Launcher (Windows .zip)"`, `LinuxAppImage → "Launcher (Linux .AppImage)"`, `LinuxBinary → "Launcher (Linux .tar.gz)"`, `MacosBundle → "Launcher (macOS .zip)"`. `DownloadInfo.name` is already parsed. **Add a cross-repo integration test**: realistic CMS-shaped JSON (`/download` URLs + those labels + `launcherVersion` + `sha256Url`) deserialized via `api` types, `select_plan` asserted per form — the single test that would have caught this.

### C2 (+I2, +M2) — the child is the STAGED (new) binary, not `current_exe()`

The original design spawned `self --self-update …` (a second instance of the same exe). On Windows the child's `MoveFileExW` over its own running image always fails (`ERROR_ACCESS_DENIED`) → perpetual re-download loop; on AppImage the child exec races the parent's FUSE unmount (I2); on macOS the parent-side staging dir orphaned (M2). **Redesign: the parent spawns the staged (new) binary as the child.**

- `UpdatePlan` gains `form: InstallForm` (fixes M4 — `download_and_stage`/`run_child` stop re-calling `detect_form()`).
- `perform_update` returns the **child binary path**: Windows/LinuxBinary → staged exe/binary (the file that gets moved/renamed into place); LinuxAppImage → the staged `.AppImage`; MacosBundle → `staged.extract/JIPipe Launcher.app/Contents/MacOS/jipipe-launcher`.
- CLI: `--self-update --target <original-path> --staging <staging-root> --parent <pid> --relaunch <args…>` (no positional staged path anymore; the child's `current_exe` IS the staged binary). `run_child` takes `target` and `staging_root` from args — it must NOT re-derive the target from its own `current_exe` (that would be the staged path).
- Windows: `MoveFileExW(child's current_exe → original target)` now works: the original exe is unlocked (parent dead, child runs from temp), and the child keeps running from the temp inode until relaunch. If a *second* launcher instance holds the original exe, it still fails → pending flag restore (Review Focus #4 unchanged).
- Linux/AppImage: copy+rename staged → target (unchanged); child no longer races FUSE unmount.
- macOS: bundle swap unchanged; the **child** removes the staging root after a successful apply (fixes M2).
- Parent, before spawning the child (unix): `chmod 0755` the child binary; (macos, best-effort): strip `com.apple.quarantine` from the staged bundle + inner binary — removes one Gatekeeper prompt per update.
- Tests: `perform_update` tests now pass explicit `target` (already do); add/adjust a test asserting the returned child path for each form; the relaunch stub test is unaffected.
- `parse_self_update` (Task 6) updates to the new flag set.

### I1 — CMS website-list regression window: ACCEPTED (ruled)

New CMS with no tagged package → zero launcher entries on the website download page (old CMS listed the newest snapshot package). Spec-pinned ("no entries when untagged", user-approved design). Rollout step 1→3 window is hours; permanent state lists the last tagged launcher (more correct for the non-technical audience). Alternative (list newest, advertise version only when tagged) veto-able by the user at the approval gate.

### I3 — staging root gains a pid suffix

`jipipe-launcher-update-<version>-<pid>` (and the macOS `.jipipe-launcher-update-<version>-<pid>`) so two concurrent launcher windows don't wipe each other's in-progress staging.

### M1 — spec failure-table correction

The spec row "flag already cleared by the child before the replace" is inaccurate: the code clears+save after apply and restores on failure (self-healing verified). Spec text corrected.

### M3 — CMS `listPackageFiles` headroom

Launcher-package call bumps 10 → 50 (today exactly 5 artifacts + 5 sidecars = 10 = ceiling).

### M5 — worker panic guard

Wrap the self-update check block in `std::panic::catch_unwind(AssertUnwindSafe(…))`; on panic send `UpdateFailed("internal error")` and continue the JIPipe flow (protects spec requirement 5 against future bugs).

### Deferred minor #6 — CMS log with throwable

`log.warn("JIPipe launcher package lookup failed; continuing without launcher downloads", e)` (and the GitHub-fallback catch) — pass the throwable so future bugs show a stack trace instead of silently emptying the launcher index.

