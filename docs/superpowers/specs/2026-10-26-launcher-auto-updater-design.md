# JIPipe Launcher Auto-Updater (Self-Update)

**Date:** 2026-10-26
**Status:** Approved (pending spec review)
**Authors:** Ruman Gerst
**Work item:** [RGerst/jipipe-launcher#1](https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/work_items/1)

## Purpose

The launcher's target user base is unlikely to update software themselves. The
launcher must update **itself** automatically, the same way it already updates
JIPipe: on launch, check for a new version, download it, replace the running
binary, and continue — with no user interaction required.

The 2026-09-14 redesign spec listed "self-update of the launcher itself" under
*Out of scope (for now)*. This spec takes that item into scope.

## Background

### Current state (jipipe-launcher)

- On every launch the worker in `src/gui.rs` (`spawn_worker`) fetches
  `GET {api_base_url}/api/snapshots/latest`, compares
  `installed_version` from `settings.json` against the JIPipe snapshot version,
  downloads/extracts the JIPipe snapshot into
  `data_dir()/instances/snapshot` (atomic rename swap, `src/instance.rs`), and
  launches JIPipe/ImageJ.
- The launcher's **own version is not known at runtime** beyond the compile-time
  `CARGO_PKG_VERSION` (currently `2.0.0`). Nothing is written to disk, so the
  launcher cannot tell which launcher version is installed.
- Install forms per OS (built and published by `.gitlab-ci.yml` on tags and
  master):
  - **Windows:** NSIS installer to `%LOCALAPPDATA%\JIPipeLauncher` (writes
    `HKCU\Software\HKIJena\JIPipeLauncher\InstallLocation` registry value) and
    a portable `jipipe-launcher-win64.zip`.
  - **Linux:** `jipipe-launcher-linux-x64.AppImage` and
    `jipipe-launcher-linux-x64.tar.gz` (single binary).
  - **macOS:** `jipipe-launcher-macos.zip` containing
    `JIPipe Launcher.app/Contents/MacOS/jipipe-launcher`.
- CI publishes all artifacts as GitLab generic packages
  (`packages/generic/jipipe-launcher/<version>/<file>`), where `<version>` is
  the git tag or `snapshot<CI_PIPELINE_IID>` for master builds.

### Current state (jipipe-cms-website)

- `GitLabSnapshotService.getLatestSnapshotAsRelease()` already appends the
  newest launcher package files to `GET /api/snapshots/latest`
  (`appendLauncherDownloads`). **Verified live** (2026-10-26): the endpoint
  returns entries named `Launcher (Linux .AppImage)`,
  `Launcher installer (Windows .exe)`, `Launcher (Windows .zip)`,
  `Launcher (Linux .tar.gz)`, `Launcher (macOS .zip)`, all with `os=misc`,
  public download URLs
  (`https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/<id>/download`
  — no auth required, verified `200` unauthenticated).
- **Gap 1:** the "newest" package is selected by creation date
  (`pkgs.getFirst()`), which is a *master snapshot* package, not a tagged
  release. The launcher must not self-update onto master snapshots.
- **Gap 2:** launcher downloads carry no version and no integrity hash. The
  launcher cannot decide whether an update is available or verify what it
  downloads.

## Approved decisions

These were decided with the author on 2026-10-26 and are binding for this work:

1. **Fully automatic.** On launch, before the JIPipe check: download + stage a
   newer launcher, restart into it automatically, then continue the normal
   JIPipe flow. No restart prompt, no opt-in button. A single
   "Updating launcher…" screen is shown.
2. **Tags only.** The launcher only ever self-updates to *tagged* launcher
   versions (e.g. `2.1.0`). Master snapshot packages are ignored. The CMS
   endpoint is responsible for filtering.
3. **Code signing deferred.** The launcher remains unsigned for this release.
   Known consequence: Windows SmartScreen and macOS Gatekeeper will prompt on
   each newly self-updated version. A follow-up work item for
   Authenticode/Apple Developer ID signing + notarization is to be created.
4. **Extend the existing CMS endpoint.** No new endpoint, no direct GitLab API
   access from the launcher (the GitLab generic-package REST API requires a
   token — verified `401` unauthenticated — so shipping one with the app is
   off the table). The CMS tags launcher downloads with version + hash.

## Requirements

### Functional

1. On launch, the launcher fetches the update index (same
   `/api/snapshots/latest` call as the JIPipe check) and compares the
   launcher's installed version (embedded `CARGO_PKG_VERSION`) against the
   tagged launcher version from the index.
2. If a newer version exists, the launcher downloads the platform-appropriate
   update artifact, verifies its SHA-256, and replaces the running binary.
3. After replacement, the launcher restarts itself with the original launch
   arguments (including `--mode`) and continues the JIPipe snapshot flow
   unimpeded. The user's original action (launching JIPipe) is never lost.
4. If the install location is not writable by the current user, the
   self-update is skipped **silently** and the JIPipe flow proceeds.
5. Any self-update failure (network, checksum, replace) is surfaced on a
   **transient** "Launcher update failed" screen while the JIPipe flow
   continues unblocked in the same launch — the next JIPipe-progress message
   replaces the failure screen automatically (no user interaction; a failed
   *launcher* update must never lock the user out of JIPipe). The update is
   retried on the next launch.
6. A failed or interrupted replace (e.g. power loss) is detected on the next
   launch via a pending-update flag in `settings.json`: a corrupt or missing
   staged artifact is deleted and the flag cleared; a repeated failure is
   reported via the transient screen of requirement 5. The flag is a
   diagnostic and cleanup trigger, never a gate.
7. The update index must only contain tagged launcher versions. If no tagged
   launcher version exists, the launcher self-update path is dormant (no
   entries in the index) and the JIPipe flow is unaffected.

### Non-functional

1. Cross-platform: Windows x64, Linux x64 (AppImage + tar.gz forms), macOS
   (app bundle).
2. One additional HTTP call at most for the update check (reuses the existing
   snapshot fetch).
3. Self-update works without administrator/root privileges when the install
   location is user-writable (the normal case for all current install forms).
4. No new runtime dependencies on the user's machine (no installers required
   for the self-update itself; the NSIS installer remains for fresh
   installs/uninstalls only).

### Out of scope

- Code signing / notarization (follow-up work item; see decision 3).
- Stable (non-snapshot) JIPipe channel for the launcher itself.
- Updating the NSIS installer binary in place (the installer is only ever
  run for fresh installs; a stale installer in `%LOCALAPPDATA%` is harmless —
  it installs the launcher exe it ships, which will self-update on next run).
- The `DisplayVersion` registry value written by the NSIS installer becomes
  stale after self-updates (cosmetic, pre-existing: the `.nsi` hardcodes
  `APPVERSION "2.0.0"` today). Tracked as known limitation, not fixed here.
- Linux arm64 / aarch64 and other architectures (matches current CI, which
  only builds x64).

## Architecture

### Overall flow

```
User launches JIPipe Snapshot
        │
        ▼
fetch /api/snapshots/latest          (single call, shared with JIPipe check)
        │
        ├── launcher version in index > own version?
        │        NO  ────────────────────────────────┐
        │        YES                                 │
        │        ▼                                    │
        │   resolve update target (per OS/form)      │
        │   target writable on this filesystem?      │
        │        NO → skip silently                  │
        │        ▼                                    │
        │   UI: "Updating launcher to X…"            │
        │   download + verify sha256 + stage         │
        │        ▼                                    │
        │   write pending flag to settings.json      │
        │   spawn child: <staged new binary>         │
        │     --self-update --target <original path> │
        │     --staging <staging root>               │
        │     --parent <pid> --relaunch <orig args>  │
        │   exit                                       │
        ▼                                              ▼
child (runs as the NEW binary from its staged copy):
      wait for parent to die
      → OS-specific replace (child's image → original target)
      → (macOS) remove the staging dir
      → spawn new launcher (the now-in-place original path)
        with original --mode
      → exit
        │
        ▼
new launcher runs the normal JIPipe check flow (as if freshly launched)
```

### Per-OS mechanism

**The child process is the staged (new) binary, not a second instance of the
old one.** (Final-review C2: spawning `current_exe()` made the child a second
lock-holder of the very file it had to replace — `MoveFileEx` over one's own
running image fails on Windows, and the AppImage child exec raced the parent's
FUSE unmount.) The parent downloads + verifies + stages the update, writes the
pending flag, then spawns the *staged* binary with
`--self-update --target <original path> --staging <root> --parent <pid>
--relaunch <orig args>` and exits. The child (already running the new code)
waits for the parent to die, replaces the original target with its own image,
and relaunches the original path with the original args.

The staged file is the actual update artifact named by the index. One
child-process design, three OS-specific apply steps (all move/replace the
**child's own staged image → the original target**):

| | Child runs as | Original target | Replace operation | Elevation |
|---|---|---|---|---|
| **Windows** (installed *and* portable — one code path) | extracted `jipipe-launcher-win64.exe` from `jipipe-launcher-win64.zip` (in the staging dir) | the original exe (passed as `--target`) | `MoveFileEx` child-image → target with `MOVEFILE_REPLACE_EXISTING`. The parent is dead (child waited for it) and the child runs from the staging copy, so the target is unlocked; the child keeps its staged inode until relaunch. | None: `%LOCALAPPDATA%` is user-writable; portable form is wherever the user placed it — writability pre-flight applies. |
| **Linux, AppImage form** | the staged `.AppImage` file (in the staging dir) | **`$APPIMAGE` environment variable** (set by the AppImage runtime). `current_exe()` inside an AppImage is the read-only `/tmp/.mount_*/…` squashfs path and must not be used as the target. | Copy child-image to `<target>.updatetmp` on the same filesystem, `chmod 0755`, `rename()` over the target (atomic). The child no longer execs from the squashfs mount, so there is no FUSE-unmount race. | None for home-dir installs; a root-installed AppImage (e.g. `/usr/local/bin`) fails the writability pre-flight → silent skip. |
| **Linux, tar.gz form** | the staged extracted `jipipe-launcher-linux-x64` binary | the original binary (`--target`) | same as AppImage form | same |
| **macOS** | the staged bundle's inner binary `…/JIPipe Launcher.app/Contents/MacOS/jipipe-launcher` (in the staging dir) | the original bundle root (passed as `--target`; the parent computes it as three parents up from *its own* `current_exe`) | Extract zip to a staging dir, then rename the old bundle aside and the new one into place. The staging dir must live in the **same parent directory** as the bundle (e.g. `<Applications>/.jipipe-launcher-update-<version>/`) so both `rename()` calls are same-filesystem and atomic; `/tmp`→`/Applications` renames can cross devices and fail. The **child** removes the staging dir after a successful apply (no orphan). Strip the `com.apple.quarantine` extended attribute from the new bundle (via the `xattr` crate) so Gatekeeper does not re-prompt more than the known unsigned-app limitation requires; the parent also strips it from the staged bundle before spawning the child (best-effort, removes one prompt per update). | Bundles in `/Applications` are admin-group-writable; the writability pre-flight covers other locations. |

Form detection (injected for testability, resolved at runtime):

- Linux: `APPIMAGE` env var present → AppImage form; else tar.gz/binary form.
- Windows: installed form is detectable via the
  `HKCU\Software\HKIJena\JIPipeLauncher\InstallLocation` registry key written
  by the NSIS installer; but since the replace mechanism is identical, form
  detection is not required to choose behavior — it only selects the artifact
  (both forms receive the same `.exe`).
- macOS: single form (bundle).

**Why `MoveFileEx` instead of re-running the NSIS installer silently
(`/S`)** (judgment call, approved): one code path for installed and portable
forms, no dependency on NSIS silent-mode component-state behavior, no version
synchronization between `.nsi` and the self-update code. Cost: the
"Apps & Features" `DisplayVersion` goes stale after self-updates (accepted,
see Out of scope).

**Why the child waits for the parent** (required on Windows, harmless
elsewhere): the parent process holds the original exe file open; `MoveFileEx`
over a locked exe fails. The child also runs from the staged copy, so waiting
for the parent guarantees the *target* is unlocked even though the child's own
image is a different file. Parent polling: `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`
+ `GetExitCodeProcess` on Windows; `kill(pid, 0)` (`libc`, target-gated) on
Unix.

### Update index: CMS + CI changes

**jipipe-launcher CI** (`.gitlab-ci.yml`, all three `publish:*` jobs):

- Upload a `<file>.sha256` sibling for every artifact (SHA-256 of the file,
  hex, one line). The package-file download URLs are public, so the hash file
  is fetchable by the launcher without any token.
- No other CI change. Tagged pipelines already produce
  `packages/generic/jipipe-launcher/<tag>/…`.

**jipipe-cms-website** (`GitLabSnapshotService`):

- `getLatestLauncherDownloads()` selects the **latest tagged** launcher
  package (package `version` not starting with `snapshot`) instead of
  `pkgs.getFirst()`. If no tagged package exists: log a warning and append no
  launcher downloads (graceful; the feature stays dormant).
- Schema additions (both optional, so existing consumers are unaffected):
  - `ReleaseSchemaContentEntry.launcherVersion: String?` — the tagged
    launcher version (e.g. `"2.1.0"`).
  - `ReleaseDownloadSchemaContentEntry.sha256Url: String?` — public URL of
    the `<file>.sha256` package-file download, paired by file name.
- The website's download table ignores the new fields (unknown JSON fields
  are not rendered).
- `.sha256` package files: `launcherName()` already returns `null` for
  unrecognized file names, so they are not appended as downloads — they are
  only *paired* with the matching artifact.

Example index fragment after the change (within
`GET /api/snapshots/latest` → `data`):

```json
{
  "launcherVersion": "2.1.0",
  "downloads": [
    { "os": "windows", "name": "Launcher installer (Windows .exe)",
      "url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1400/download" },
    { "os": "misc", "name": "Launcher (Windows .zip)",
      "url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1401/download",
      "sha256Url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1404/download" },
    { "os": "misc", "name": "Launcher (Linux .AppImage)",
      "url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1402/download",
      "sha256Url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1405/download" },
    { "os": "misc", "name": "Launcher (Linux .tar.gz)",
      "url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1403/download",
      "sha256Url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1406/download" },
    { "os": "misc", "name": "Launcher (macOS .zip)",
      "url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1407/download",
      "sha256Url": "https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/package_files/1408/download" }
  ]
}
```

(Installer `.exe` entries carry no `sha256Url` because the self-update path
does not use them.)

### Launcher code changes (jipipe-launcher)

- **`src/api.rs`** — parse the two new optional fields:
  `ReleaseData.launcher_version: Option<String>` and
  `ApiDownload.sha256_url: Option<String>` (surfaced on `DownloadInfo`).
  `Option` fields keep old CMS responses parseable.
- **`src/self_update.rs`** (new module):
  - Version comparison: strict semver (major.minor.patch); unparseable or
    equal/lower → no update.
  - `UpdatePlan` selection: (OS × form) matrix from § per-OS mechanism —
    artifact choice, target path, apply strategy. Form detection is injected
    (closure/enum) for unit tests.
  - Writability pre-flight: create, write 1 byte, delete a temp file next to
    the target; on failure → `UpdatePlan::skip`.
  - Download + SHA-256 verification (reuses `download::download_file`
    plumbing; adds a `sha256` hash-stream verify).
  - `--self-update` child implementation: the child **is the staged (new)
    binary** (see § per-OS mechanism); wait for parent PID, apply the replace
    (child image → `--target`), **clear the pending flag** after a successful
    replace (the parent wrote it before exiting; clearing after the replace
    means a child crash mid-apply leaves the flag set for the next launch's
    cleanup + version-check retry), remove the staging dir (macOS; best-effort
    elsewhere), relaunch `--target --<orig args>`, exit 0; if the replace
    itself fails, *re-set* the pending flag and exit non-zero.
- **`src/main.rs`** — before any GUI setup: if `--self-update` is present,
  run the child path and process-exit (no window is ever created in this
  mode).
- **`src/gui.rs`** — in `spawn_worker`, before the JIPipe branch:
  - self-update check using the already-fetched index;
  - new `GuiState::UpdatingLauncher { version, downloaded, total, speed_bps }`
    rendering the same progress bar as `Downloading` (heading
    "Updating launcher to {version}…");
  - on success: stage complete → persist pending flag → spawn the staged
    (new) binary as the `--self-update` child → `std::process::exit(0)`.
  - transient-failure screen: when the self-update branch fails, show a
    `GuiState::UpdateFailed { version, message }` screen (heading
    "Launcher update failed", the error message, and the note "Continuing
    with JIPipe…"); the worker continues the JIPipe flow in the same thread,
    so the next JIPipe message replaces this state automatically — no button,
    no user interaction (spec requirement 5).
  - pending-flag recovery (deterministic rule; the flag is a diagnostic and
    cleanup trigger, not a gate): at startup, if `settings.json` carries
    `pending_launcher_update`: staged file missing or checksum mismatch →
    delete the staged artifact (best-effort) and clear the flag (a repeated
    failure is then reported via the transient screen of requirement 5 on the
    next launch, which is fine: the previous attempt's failure already
    surfaced); staged file intact → clear the flag and continue normally: the
    self-update check re-triggers on its own because the installed version is
    still older.
- **`src/config.rs`** — add `pending_launcher_update: Option<PendingLauncherUpdate>`
  (`{ version: String, staged_path: PathBuf, sha256: String }`) to
  `Config`, with `Default` compatibility for existing files.
- **Mockup** (`src/gui.rs`) — `MockupState` gains `UpdatingLauncher` and
  `UpdateFailed`; `ALL`, `label()`, `to_state()`, `from_state()` extend; the
  label-uniqueness and round-trip tests adapt (state count 7 → 9).
- **New dependencies (all target-gated):**
  - `sha2` (all targets)
  - `windows-sys` (windows; minimal feature set: process + `MoveFileEx`)
  - `libc` (unix; `kill` for parent polling)
  - `xattr` (macos; quarantine strip)

### Failure modes → behavior

| Failure | Behavior |
|---|---|
| API unreachable | Self-update check cannot run (shares the fetch) → existing `OfflineMode`/`Error` flow, unchanged. |
| No `launcherVersion` / no matching artifact in index | Skip silently; JIPipe flow proceeds. |
| Own version unparseable by semver | Treat as "no update available"; skip silently. |
| Target not writable (read-only location, admin-owned, mounted RO) | Skip silently; retried on every launch. |
| Checksum mismatch (download or staged file) | Transient "Launcher update failed: checksum mismatch" screen, automatically replaced by the continuing JIPipe flow; update retried on next launch. |
| Download fails (network mid-transfer) | Transient "Launcher update failed" screen, replaced by the continuing JIPipe flow; retried next launch. |
| Child killed / power loss mid-replace | Pending flag cleared by the child only once the replace succeeds (restored on replace failure); staged file intact → next launch re-triggers the update normally; corrupt/missing staged file → deleted and flag cleared at startup. |
| Replace fails (e.g. second launcher instance holds the exe on Windows) | Child restores the pending flag and exits non-zero; next launch: flag found, staged file intact → flag cleared, update re-triggered by the normal version check. |
| Unsigned replaced binary | Windows SmartScreen / macOS Gatekeeper prompt on the *restarted* launcher (and on JIPipe only for genuinely new JIPipe versions). Accepted; see decision 3 and the signing follow-up. |

## Testing

**Unit (Rust, `cargo test`):**

- Version comparison (newer, equal, older, pre-release strings, garbage).
- `UpdatePlan` selection: table-driven over (OS, form, index fragment) —
  including "no tagged version → skip", "writability failure → skip",
  "AppImage target from `$APPIMAGE`".
- SHA-256 verify: correct hash passes, corrupted file fails.
- Writability pre-flight: temp dir writable; `read-only` dir (via `chmod 0o555`
  on Unix, where the test user is not root) reports not-writable.
- `settings.json` round-trip with and without `pending_launcher_update`
  (backward compatibility with files written by 2.0.0).

**Headless GUI (existing `render_shapes` harness):**

- `UpdatingLauncher` state paints the progress bar with JIPipe colors (same
  assertions as `Downloading`).
- `UpdateFailed` state shows the danger-colored heading and a single Continue
  button.
- Mockup round-trip includes `UpdatingLauncher` and `UpdateFailed` (count 9).

**CMS (Java, `mvn test`):**

- `launcherName` pairing: `.sha256` files pair with their artifact and are
  not appended as downloads.
- Tagged-package selection: given a mix of `snapshot*` and tagged packages,
  the latest *tagged* one wins; all-snapshot → empty list + warning.

**Manual E2E per OS:**

- Build `2.0.0` binary + tag `2.1.0` (first self-updatable version) via CI →
  install `2.0.0`, run, observe: "Updating launcher to 2.1.0…" → restart →
  JIPipe flow completes. Repeat per OS/form on the native CI runners.
- Negative: kill the child mid-replace → next launch re-runs the update
  normally (staged file intact) or cleans up a corrupt staging dir; the JIPipe
  flow is never blocked.
- Negative: run from a read-only location → silent skip, JIPipe flow
  unaffected.

## Rollout

Order matters so no released launcher ever talks to an index it cannot
understand, and the index never contains a version the running launcher
cannot verify:

1. **CMS**: schema fields + tagged filter, deployed to
   `jipipe.hki-jena.de`. Existing 2.0.0 launchers ignore the new fields.
2. **jipipe-launcher CI**: SHA-256 siblings in `publish:*`.
3. **Tag `2.1.0`** — the first launcher release containing the self-update
   code. From this point the index carries `launcherVersion: "2.1.0"` and
   every *subsequent* tagged release self-updates launchers in the field.
   Existing 2.0.0 installations (which predate the feature) receive 2.1.0 via
   the website's existing launcher download list, i.e. one manual update.
4. **Create the signing follow-up work item** (Authenticode + Developer ID +
   notarization, CI secrets, per-OS prompt analysis).

## Known limitations (accepted)

- Per-update SmartScreen/Gatekeeper prompts until signing (decision 3).
- Stale `DisplayVersion` in Windows "Apps & Features" after self-update.
- Self-update to a location requiring elevation is skipped silently rather
  than prompting for credentials (target users: no UAC dance; admin-installed
  copies update on next install or manually).
- A second concurrently running launcher instance blocks the Windows replace
  (reported via the pending-flag error screen on next launch).

## Amendments (work item #9, 2026-12-02): Windows lock resilience + failure rescue

Field evidence (a user launcher stuck 2.1.1 → 2.1.3 across nine update
attempts, the staged exe vanishing from the folder recorded in
settings.json) exposed two holes in this design, both in the post-handoff
phase where the parent has already exited:

1. **A failed apply left the user with nothing.** The failure table says
   "child restores the pending flag and exits non-zero" — but the transient
   failure screen of requirement 5 lives in the *parent*, which is gone by
   then. A locked target file (antivirus, a second launcher instance) or a
   child killed right after spawn (quarantine) meant the window closed and
   nothing ever launched: the user's original JIPipe launch was lost.
2. **The failure was invisible, unbounded and undiagnosable.** The child's
   stderr is nulled (and a Windows GUI build has no console), so the nine
   attempts left no trace; the pending flag re-triggered the update on
   every launch, re-downloading 3 MB into the same lock each time; every
   failed attempt littered the staging base with a never-cleaned directory.

Amendments (launcher only; the CMS/CI parts of this spec are unaffected):

- **Whoever survives, launches JIPipe.** The `--self-update` child, on any
  failure after the handoff (apply failure, or a failed relaunch of the new
  binary), waits out the parent's exit and then starts the installed JIPipe
  snapshot directly (`launcher::launch_in`, mode parsed from the original
  argv). It deliberately does **not** relaunch the old launcher: parents in
  the field predate the cooldown below and would instantly re-attempt the
  failed update — an endless download/fail/window-flash loop. Conversely,
  the parent now watches the freshly spawned child for 2 s
  (`CHILD_EARLY_EXIT_WAIT`): a child that dies inside that window cannot
  have started its apply (it waits for the parent first), so the parent
  stays alive, shows the transient failure screen and continues the JIPipe
  flow itself. The child skips its own rescue while the parent is alive,
  so JIPipe is never started twice.
- **The Windows replace is copy-then-rename with retries.** The child
  copies the staged exe to a `<target>.updating-<pid>` sibling of the
  target — a copy only reads the child's own (possibly locked) image and
  may cross volume boundaries where a move of a running executable is
  copy+delete and fails — and then `MoveFileExW`s the sibling over the
  target with inter-attempt delays summing to ~10 s, riding out transient
  locks. The final rename always stays on the target's filesystem because
  the sibling sits next to the target. Stale siblings are removed before
  the copy; a copy left behind by a killed child is removed by the next
  attempt.
- **Apply failures cool the update down.** The child records
  `launcher_update_retry_after` (now + 1 h) in settings.json after a failed
  apply and clears it after a successful one. The parent's update decision
  skips silently while the cooldown is active (Global Constraint 6). The
  pending flag remains what it was: a diagnostic and cleanup trigger,
  never a gate.
- **Self-update attempts are logged** to `self-update.log` next to
  settings.json (one timestamped line per attempt/step, best-effort,
  truncated at 256 KiB), by parent and child both.
- **Staging leftovers are swept**: `download_and_stage` removes staging
  directories with the updater's name prefix that are older than 24 h
  (the current attempt's root excepted).

Known-limitations update: a second concurrently running launcher instance
still blocks the Windows replace — short overlaps are now ridden out by
the retry delays, a long-lived second instance fails the update after the
retry window and cools the update down for an hour instead of re-failing
on every launch. A child killed inside the parent's 2 s watch window while
the parent also died exactly then (kill -9 race) remains unrescuable;
accepted.
