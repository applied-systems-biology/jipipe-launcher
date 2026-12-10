# Product Rename + Fleet Fixes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rename the launcher products to "JIPipe"/"JIPipe Volvox" across all user-visible surfaces without breaking the deployed fleet's self-update, and fix the volvox instance directory naming (work items #12 and #14 in RGerst/jipipe-launcher).

**Architecture:** Four MRs in dependency order: (1) a CMS widening that recognizes both old and new launcher asset file families; (2) a launcher "bridge" release that makes the macOS updater bundle-name-agnostic with rename-on-apply, plus the #14 instance-dir migration; (3) the launcher rename release that changes all user-visible names (merge-hold: 14 days after the bridge release publishes); (4) nothing else - the CMS ships before the rename and the fleet crosses the bridge via its normal auto-update.

**Tech Stack:** Rust 1.93+ (eframe/egui launcher, cargo features `stable`/`volvox`), Java 21 Spring Boot (jipipe-cms-website), Bash packaging scripts, NSIS, GitLab CI.

**Spec:** `docs/superpowers/specs/2026-12-10-product-rename-design.md` (this repo, committed in the bridge MR).

## Global Constraints

- Every MR carries exactly one `semver::nobump` label (all three repos use the label-only reconciler; jipipe repo MRs additionally need an open milestone - use "Stable rollup 2026-12" or the closest open one; the CMS repo follows its own gate if any).
- Branch naming: `<issue-id>-<name-in-kebab-case>` from the repo default branch. Launcher default branch is `main`; CMS default branch - check on arrival (`git remote show origin`).
- No git worktrees in the jipipe repo; the launcher work happens in the main checkouts under `/Users/admin_asb/src/`.
- Do not touch historical docs (`docs/superpowers/plans/*`, older `specs/*`): they are records of past decisions, not live docs. Only the README package table and the new design doc change.
- Executable file names on disk and inside archives never change (`jipipe-launcher`, `jipipe-launcher-stable`, `jipipe-launcher-win64.exe`, `jipipe-launcher-stable-win64.exe`, `jipipe-launcher-linux-x64`, `jipipe-launcher-stable-linux-x64`). They are update-compatibility anchors.
- The CMS internal artifact labels ("Launcher (macOS .zip)" etc.) never change; only the file-family matching widens.
- Rename MR merge-hold: it must not merge earlier than 14 days after the bridge release's GitHub prerelease publishes. Note the date on the MR description; no tooling.
- No em dashes or en dashes in code, comments, or user-facing strings (project rule).
- Test policy: non-trivial logic only; no UI-structure tests. The pinned channel-constant tests and the update-flow tests in `src/gui.rs` are exception-carrying: move their expected strings, don't delete them.
- Every launcher MR: `cargo test --features stable` and `cargo test --features volvox` both pass. The macOS packaging script is verified on the maintainer's Mac (arm64, Xcode CLT) for every MR that touches it.

## Review Focus

1. **A pre-bridge launcher downloading a post-rename macOS zip** - the bridge's glob must find exactly the one `*.app` in the extract dir regardless of name, and the apply must land it under the staged name; zero or multiple `*.app` entries must fail with a clear error, not a silent no-op (pinned in Task B1/B3 tests).
2. **Two launcher products updating in parallel on one machine** - the staging root already embeds version+pid (untouched); the rename must not make stable and volvox writes collide (they live under different install paths by design; pinned by the channel separation test, Task A2).
3. **A skipped-update user meeting the rename release** - their update fails visibly with the "update failed" screen and the fallback launch; nothing corrupts their install (existing rescue path, exercised by Task B3's failure-undo test).
4. **Volvox fleet crossing the #14 migration while stable coexists** - the migration only touches `<volvox data dir>/instances/snapshot`; the stable data dir is a different root (pinned in Task A2's test).
5. **CMS serving a package that contains ONLY new-family assets** (post-rename release) - stable and volvox flavors each see their family and nothing else; a mixed old+new release (impossible today but possible in a retry) must not duplicate labels (pinned in Task C1's tests).

---

### Task A1: CMS recognizes the new launcher asset families (jipipe-cms-website)

**Repo:** `/Users/admin_asb/src/jipipe-cms-website` (cloned). Branch: `12-launcher-artifact-families` from the repo's default branch.

**Files:**
- Modify: `src/main/java/org/hkijena/jipipecmswebsite/services/GitLabSnapshotService.java:328` (method `launcherName`)
- Test: `src/test/java/org/hkijena/jipipecmswebsite/services/GitLabSnapshotServiceTest.java`

**Interfaces:**
- Consumes: existing `LauncherFlavor` enum (STABLE, VOLVOX), existing `LAUNCHER_ARTIFACT_KINDS` table (suffix -> label) at `GitLabSnapshotService.java:316-323`.
- Produces: `launcherName(fileName, flavor)` accepting new families: stable `jipipe-stable-<suffix>`, volvox `jipipe-volvox-<suffix>`; old families (`jipipe-launcher-stable-<suffix>`, `jipipe-volvox-launcher-<suffix>`, legacy `jipipe-launcher-<suffix>`) unchanged. Labels returned are byte-identical to today's.

- [ ] **Step 1: Write the failing tests**

Add to `GitLabSnapshotServiceTest` (follow the existing test style, e.g. `volvoxChannel_servesOnlyTheVolvoxFlavor_ofATwoFlavorPackage`; if those tests mock package files by name, build the mock file lists with the new family names):

```java
@Test
void stableFlavor_acceptsTheNewJipipeStableFamily() {
    // e.g. a mock package file named "jipipe-stable-macos.zip" must yield
    // the label "Launcher (macOS .zip)" for the STABLE flavor and null for VOLVOX
}

@Test
void volvoxFlavor_acceptsTheNewJipipeVolvoxFamily() {
    // "jipipe-volvox-macos.zip" -> "Launcher (macOS .zip)" for VOLVOX, null for STABLE
}

@Test
void oldFamilies_stillRecognized() {
    // "jipipe-launcher-stable-macos.zip" (STABLE), "jipipe-volvox-launcher-macos.zip"
    // (VOLVOX) and "jipipe-launcher-macos.zip" (VOLVOX-only legacy) keep their
    // exact current labels; "jipipe-stable-macos.zip" must NOT be served by VOLVOX
}
```

If `launcherName` is private (it is), drive the tests through the same seam the existing tests use (mock `GitLabPackageService` responses) rather than exposing the method.

- [ ] **Step 2: Run tests to verify they fail**

Run: `mvn test -Dtest=GitLabSnapshotServiceTest`
Expected: the three new tests fail (new family files not recognized / served).

- [ ] **Step 3: Implement**

In `launcherName` (GitLabSnapshotService.java:328), add the two new family checks next to the existing three booleans and fold them into the flavor switch:

```java
boolean newStableFamily = fileName.endsWith("jipipe-stable-" + suffix);
boolean newVolvoxFamily = fileName.endsWith("jipipe-volvox-" + suffix);
// ...
return switch (flavor) {
    case STABLE -> (stableFamily || newStableFamily) ? kind[1] : null;
    case VOLVOX -> (volvoxFamily || newVolvoxFamily || legacyFamily) ? kind[1] : null;
};
```

Update the method's doc comment: the label set stays the contract; the family prefixes now include the post-rename names (work item 12).

- [ ] **Step 4: Run tests to verify they pass**

Run: `mvn test -Dtest=GitLabSnapshotServiceTest`
Expected: PASS (all old + new tests).

- [ ] **Step 5: Commit and open the MR**

```bash
git add -A
git commit -m "fix(#12): recognize the post-rename launcher asset families"
git push -u origin 12-launcher-artifact-families
```

Open the MR with label `semver::nobump`, description linking RGerst/jipipe-launcher#12, and a note that this must deploy before the launcher rename release publishes (backward compatible; safe any time).

---

### Task B1: macOS updater finds the staged bundle by glob (launcher bridge)

**Repo:** `/Users/admin_asb/src/jipipe-launcher`. Branch: `12-rename-bridge` from `main` (also carries #14, see Task A2).

**Files:**
- Modify: `src/self_update.rs:332-359` (`staged_source`, `staged_child_image`)
- Test: same file, `mod tests`

**Interfaces:**
- Consumes: `staging` root layout (`staging/extract/<bundle>.app` after zip extraction), `channel::MACOS_BUNDLE_NAME`, `channel::MACOS_EXE_NAME`.
- Produces:
  - `fn single_app_bundle(dir: &Path) -> Option<PathBuf>` - the one `*.app` entry of `dir`, `None` when zero or several. `pub(crate)`.
  - `staged_source(MacosBundle, staging)` returns `extract/<that bundle>` (falls back to `extract/<MACOS_BUNDLE_NAME>` when the glob finds zero or several - the old behavior, so a genuinely broken archive still errors at apply time with the existing message).
  - `staged_child_image(MacosBundle, staging)` returns `staged_source/Contents/MacOS/<MACOS_EXE_NAME>` when a bundle is found, else the current constant-based path.
  - These two remain the ONLY change to artifact discovery: Windows/Linux paths and `staging_root` are untouched.

- [ ] **Step 1: Write the failing tests**

In `self_update.rs` tests (macOS-only where they create dirs):

```rust
#[test]
fn single_app_bundle_finds_the_only_bundle() {
    // temp dir with "JIPipe.app/" (a directory) -> Some(<dir>/JIPipe.app)
    // a file named "JIPipe.app" that is NOT a directory must not count
}

#[test]
fn single_app_bundle_rejects_zero_and_multiple() {
    // empty dir -> None; two .app dirs -> None
}

#[test]
fn staged_source_macos_uses_the_found_bundle_regardless_of_name() {
    // extract dir containing "JIPipe.app" while channel::MACOS_BUNDLE_NAME
    // (bridge era) is "JIPipe Launcher.app" -> staged_source == extract/JIPipe.app
}

#[test]
fn staged_child_image_macos_uses_found_bundle_inner_binary() {
    // same setup -> extract/JIPipe.app/Contents/MacOS/<MACOS_EXE_NAME>
}
```

Update the existing `staged_source_and_child_image_per_form` test: its macOS assertions must go through the new indirection (they compare against constant paths; keep them by asserting the fallback when the extract dir is absent, and add the found-bundle assertions above).

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --features stable --lib self_update` and `cargo test --features volvox --lib self_update`
Expected: the new tests fail (`single_app_bundle` does not exist).

- [ ] **Step 3: Implement `single_app_bundle` and the indirection**

`single_app_bundle`: read `dir` once; collect entries whose file_name ends in `.app` AND `path.is_dir()`; return `Some` only for exactly one.

Rewire the two match arms as specified in Interfaces. Keep the fallback branch computing exactly the paths the code computes today (so the no-bundle behavior is byte-identical).

- [ ] **Step 4: Run tests to verify they pass**

Run: both `cargo test --features <channel> --lib self_update` invocations
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/self_update.rs
git commit -m "fix(#12): locate the staged macOS bundle by name (bridge for the product rename)"
```

---

### Task B2: Rename-on-apply for the macOS bundle (launcher bridge)

**Files:**
- Modify: `src/self_update.rs:1093-1139` (`apply_macos_bundle`), `src/self_update.rs:1150-1198` (`perform_update`), `src/gui.rs:1425` (hardcoded inner exe join)
- Test: `src/self_update.rs` tests

**Interfaces:**
- Consumes: Task B1's discovery (the child's `source` is the found staged bundle).
- Produces:
  - `fn apply_macos_bundle(staged: &Path, target: &Path) -> Result<PathBuf, String>` - now returns the path of the bundle actually in place. Final path = `target.parent().join(staged.file_name())` (renames the install when the names differ; identical to today when they match).
  - The `apply` dispatcher's macOS arm returns `() -> Result<PathBuf, String>` only for the bundle form: change `apply` to `fn apply(form, staged, target) -> Result<Option<PathBuf>, String>` where `Some(final_bundle)` is returned ONLY by the macOS branch and `None` by the others (windows/unix keep their `()` bodies; the `None` keeps callers honest that "the target path is still the installed path" on those platforms).
  - `perform_update` final line, macOS arm: `Some(final_bundle) => Ok(final_bundle.join("Contents/MacOS").join(channel::MACOS_EXE_NAME))`, other forms unchanged (`target.to_path_buf()`).
  - `gui.rs:1425` (parent's quarantine strip of the staged inner binary): `Contents/MacOS/jipipe-launcher` becomes `Contents/MacOS` + `channel::MACOS_EXE_NAME` (this line is wrong for the stable channel today).

**Apply algorithm (rename-on-apply), keeping the current safety properties:**

1. `final = target.parent().join(staged.file_name())`; `old = target.parent().join(format!(".{}.old", target.file_name()))`.
2. Remove leftover `old`.
3. `rename(target -> old)` (target must exist; if it does not and `final` does not either, this is an error - a bundle was supposed to be installed here).
4. `rename(staged -> final)`; on failure `rename(old -> target)` to undo step 3 and return the error.
5. Remove `old`.
6. Strip `com.apple.quarantine` from `final` and `final/Contents/MacOS/<MACOS_EXE_NAME>` (both best-effort as today).

- [ ] **Step 1: Write the failing tests** (macOS-gated, `#[cfg(target_os = "macos")]`, temp dirs mirroring the real layout):

```rust
#[test]
fn apply_macos_bundle_renames_when_names_differ() {
    // target "JIPipe Launcher.app" exists; staged extract contains "JIPipe.app"
    // -> Ok(final "JIPipe.app"); "JIPipe Launcher.app" is gone; no ".old" left
}

#[test]
fn apply_macos_bundle_same_name_keeps_target_path() {
    // staged name == target name -> Ok(target path); behavior identical to today
}

#[test]
fn apply_macos_bundle_undoes_when_final_move_fails() {
    // make the second rename fail (e.g. pre-create final as a non-empty dir)
    // -> Err; the original bundle is back at target
}
```

Also update the existing `perform_update` tests that assert the returned inner-binary path: the macOS assertion (if any; if there is none, add one gated test) must assert `final_bundle/Contents/MacOS/<MACOS_EXE_NAME>` - and that `<MACOS_EXE_NAME>` is the CHANNEL's exe name (the bug this also fixes for stable).

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --features volvox --lib self_update` (macOS host)
Expected: the new tests fail (signature/behavior).

- [ ] **Step 3: Implement** as specified above. Update the doc comments on `apply_macos_bundle` and `perform_update` to state the rename-on-apply contract and that the returned path is the relaunched binary (the design doc's Decisions section records the maintainer decision on the one-time Dock/alias dangle).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features stable` and `cargo test --features volvox` (full suites; the `gui.rs:1425` change touches a test-pinned region - move the expected string if any test asserts the literal).
Expected: PASS on both features.

- [ ] **Step 5: Commit**

```bash
git add src/self_update.rs src/gui.rs
git commit -m "fix(#12): apply the macOS update under the staged bundle name (rename-on-apply)"
```

---

### Task A2: Volvox instance directory "snapshot" -> "volvox" with migration (launcher #14, ships in the bridge MR)

**Files:**
- Modify: `src/channel.rs:38-42` (`INSTANCE_DIR_NAME`), `src/instance.rs` (`install_instance` backup name), `src/main.rs` (startup call), `README.md:81-91`
- Test: `src/channel.rs` pin tests, `src/instance.rs` tests

**Interfaces:**
- Consumes: `platform::instance_dir()` (already joins `channel::INSTANCE_DIR_NAME`), `platform::instance_temp_dir()` (already derived).
- Produces:
  - `INSTANCE_DIR_NAME` = `"volvox"` (volvox feature); stable stays `"stable"`.
  - The install swap is extracted from `install_instance` into a `pub(crate) fn swap_instance_dirs(instance_dir: &Path) -> Result<(), String>` that does exactly what the current inline block does (remove leftover backup, rename current->backup, rename temp->current with restore-on-failure, remove backup) EXCEPT the backup name is derived: `parent.join(format!("{}-old", instance_dir.file_name().ok_or...))`. `install_instance` then calls it with `get_instance_dir()`. The old literal `"snapshot-old"` must no longer appear in the file.
  - `pub fn migrate_legacy_instance_dir(instance_dir: &Path)` in `instance.rs` - if `instance_dir.parent().join("snapshot")` exists and `instance_dir` does not, `fs::rename` it into place; returns `Result<(), String>`. Called once in `main.rs` right after `config::Config::load()` and only under `#[cfg(feature = "volvox")]`; a failure is logged with `eprintln!` and does not abort startup (the normal "no instance installed" path then applies).

- [ ] **Step 1: Write the failing tests**

```rust
// channel.rs pin tests (volvox):
assert_eq!(INSTANCE_DIR_NAME, "volvox");
// stable pin tests: keep assert_ne!(INSTANCE_DIR_NAME, "snapshot") and add
assert_eq!(INSTANCE_DIR_NAME, "stable");

// instance.rs:
#[test]
fn migrate_legacy_moves_snapshot_into_volvox() {
    // temp root/instances/snapshot/{file} -> migrate(root/instances/volvox)
    // -> file at root/instances/volvox/file, snapshot gone
}

#[test]
fn migrate_legacy_is_a_noop_when_target_exists() {
    // both dirs exist with distinct files -> nothing is merged or removed
}

#[test]
fn install_backup_name_derives_from_instance_dir() {
    // drive install_instance's swap path with a temp instance dir named
    // "volvox" and assert the backup dir created during the swap is
    // "volvox-old" (extract the swap into the testable helper if needed)
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --features volvox --lib instance channel` (and stable)
Expected: pin test `snapshot` -> `volvox` fails; migration tests: function missing.

- [ ] **Step 3: Implement** as specified. Wire `main.rs`: after `Config::load()`, `#[cfg(feature = "volvox")] let _ = instance::migrate_legacy_instance_dir(&instance::get_instance_dir());`. README: the volvox bullet's "instance" path wording (the README today documents the data dir only - add the instance dir line: `instances/volvox`, noting legacy `instances/snapshot` is migrated on startup).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features stable` and `cargo test --features volvox`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "fix(#14): name the volvox instance directory 'volvox' and migrate 'snapshot' on startup"
```

---

### Task B3: Bridge MR - open, publish, record the dwell anchor

**Files:** none (process task).

- [ ] **Step 1: Full local verification**

Run: `cargo test --features stable && cargo test --features volvox`
Run the macOS packaging end-to-end on the maintainer's Mac (both channels) exactly as before (Task from the 1480 session): build, run `packaging/build-macos-app.sh stable` and `volvox`, `codesign --verify` the produced bundles (must say "valid on disk, satisfies its Designated Requirement"), confirm the zip contents layout. The bridge release still packages the OLD bundle names - verify the zip contains `JIPipe Stable Launcher.app` / `JIPipe Launcher.app`.

- [ ] **Step 2: Open the MR**

Branch `12-rename-bridge` to `main`, label `semver::nobump`, title `fix(#12,#14): updater bridge for the product rename`. Description: links work items #12 and #14, summarizes the three code changes (B1 glob, B2 rename-on-apply + inner-exe derivation, A2 instance migration), and states that merging publishes the bridge release whose publish date anchors the rename MR's 14-day hold.

- [ ] **Step 3: On merge + green master pipeline, record the date**

Note the GitHub prerelease version (e.g. 2.3.7x) and its publish UTC date in a comment on work item #12 and in the rename MR description (Task D7). The CMS MR (Task A1) should already be deployed or in flight; if not, it may still merge - it is backward compatible - but it must DEPLOY before Task D7's artifacts publish.

---

### Task D1: Channel constants and window title (rename release)

**Repo:** `/Users/admin_asb/src/jipipe-launcher`. Branch: `12-rename` from `main` (cut after the bridge MR merges; rebase if the bridge added to master in the meantime).

**Files:**
- Modify: `src/channel.rs:14-24` (`PRODUCT_NAME` doc stays; `WINDOW_TITLE`), `src/channel.rs:86-90` (`MACOS_BUNDLE_NAME`)
- Test: `src/channel.rs` pin tests (both features)

**Interfaces:**
- Consumes: nothing new.
- Produces (pinned values, used by Tasks D2/D5):
  - `WINDOW_TITLE` = `"JIPipe"` (stable) / `"JIPipe Volvox"` (volvox).
  - `MACOS_BUNDLE_NAME` = `"JIPipe.app"` (stable) / `"JIPipe Volvox.app"` (volvox).
  - `PRODUCT_NAME` unchanged (already correct). All other constants unchanged.

- [ ] **Step 1: Write the failing pin-test changes first** - update the two `*_channel_tests` blocks to assert the new `WINDOW_TITLE` and `MACOS_BUNDLE_NAME` values; run to see them fail.
- [ ] **Step 2: Implement** the constant changes; update the doc comments (the macOS bundle name comment must state the rename and that the bridge-era updater finds the bundle by glob).
- [ ] **Step 3: Run** `cargo test --features stable` and `cargo test --features volvox`; PASS.
- [ ] **Step 4: Commit** `fix(#12): channel constants carry the product names (rename release)`.

---

### Task D2: macOS packaging uses the product names

**Files:**
- Modify: `packaging/build-macos-app.sh:14-35` (the channel case block)

**Interfaces:**
- Consumes: Task D1's `MACOS_BUNDLE_NAME` (the script's `BUNDLE_DIR` must keep matching the constant - the constant is the zip-internal contract the updater's fallback reads).
- Produces:
  - `APP_NAME` = `"JIPipe"` (stable) / `"JIPipe Volvox"` (volvox) - this drives `BUNDLE_DIR="${APP_NAME}.app"` and `CFBundleName`.
  - `BUNDLE_ID` = `"org.hkijena.jipipe"` (stable) / `"org.hkijena.jipipe.volvox"` (volvox).
  - `OUT` = `"jipipe-stable-macos.zip"` (stable) / `"jipipe-volvox-macos.zip"` (volvox).
  - `INPUT`, `EXE`, `ICON`, `PRODUCT_LABEL` (the helper script names in Resources) unchanged. The ad-hoc signing block (from #1480) unchanged.

- [ ] **Step 1: Build locally and verify** (maintainer's Mac): `cargo build --release --features stable`, copy `target/release/jipipe-launcher` to `jipipe-launcher-stable-macos`, run the script, `unzip` the new zip, assert: bundle dir is `JIPipe.app`, `CFBundleName`/`CFBundleIdentifier` are the new values, `codesign --verify` says "valid on disk", helper `Contents/Resources/JIPipe` points at `../MacOS/jipipe-launcher-stable`. Repeat for volvox (`JIPipe Volvox.app`, `org.hkijena.jipipe.volvox`, `jipipe-volvox-macos.zip`).
- [ ] **Step 2: Commit** `fix(#12): macOS bundles ship as JIPipe.app / JIPipe Volvox.app`.

---

### Task D3: Linux packaging uses the product names

**Files:**
- Modify: `packaging/build-appimage.sh` (OUT names + the desktop file copy), `packaging/appimage/jipipe-launcher-stable.desktop`, `packaging/appimage/jipipe-volvox-launcher.desktop`

**Interfaces:**
- Produces:
  - AppImage OUT: `jipipe-stable-linux-x64.AppImage` / `jipipe-volvox-linux-x64.AppImage`.
  - Desktop `Name=`: `JIPipe` / `JIPipe Volvox`; `Comment=`: `Stable releases of JIPipe` / `Rolling releases of JIPipe (Volvox)`; `Exec=`/`Icon=` unchanged (they reference the inner binary names, which stay).
  - NOTE for the executor: `build-appimage.sh` copies the desktop file into the AppDir as a fixed file name and the AppRun may reference it - check `build-appimage.sh` lines 40-60 and keep the internal AppDir name logic consistent with whatever the script already does (the desktop file name INSIDE the AppDir is not user-visible; only `Name=`/`Comment=`/OUT change).

- [ ] **Step 1: Implement** the three file changes.
- [ ] **Step 2: Verify** - the AppImage build needs `appimagetool` (the script downloads it); on this Mac (arm64) the x86_64 AppImage tool may not run: verify the script's edits by eye + `bash -n`, and let the Linux CI job build the actual AppImage. Check the CI job's artifact list (next task) is the real gate.
- [ ] **Step 3: Commit** `fix(#12): Linux menu entries and AppImage names carry the product names`.

---

### Task D4: Windows installer and portable names

**Files:**
- Modify: `packaging/nsis/jipipe-launcher.nsi:147-151` (legacy shortcut cleanup), `.gitlab-ci.yml:199-218` (package:windows), `.gitlab-ci.yml:70-131` (build jobs' artifact names are INTERNAL - leave them), `.gitlab-ci.yml` publish jobs' `FILES` lists and `gh release create --title` lines

**Interfaces:**
- Produces (the exact CI values):
  - `package:windows`: portable zips `jipipe-stable-win64.zip` / `jipipe-volvox-win64.zip` (Compress-Archive destinations; the SOURCE exe names stay - they are the installed exe names); makensis `OUTFILEBASE` = `jipipe-stable-win64-installer` / `jipipe-volvox-win64-installer`; `APPNAME` = `JIPipe` / `JIPipe Volvox`; `APPDESCRIPTION` = `Stable releases of JIPipe` / `Rolling releases of JIPipe (Volvox)`; the stable invocation gains `-DREMOVELEGACYSTABLESHORTCUTS`; the volvox invocation keeps `-DREMOVELEGACYSNAPSHOTSHORTCUTS`.
  - NSIS: under `REMOVELEGACYSNAPSHOTSHORTCUTS` add `Delete "$SMPROGRAMS\JIPipe\Uninstall JIPipe Volvox Launcher.lnk"` and the desktop twin if a desktop shortcut is created with that name (check the script: desktop gets only PRODUCTSHORTCUT/IMAGEJSHORTCUT, so Start-menu only); new block `!ifdef REMOVELEGACYSTABLESHORTCUTS` deletes `"$SMPROGRAMS\JIPipe\Uninstall JIPipe Stable Launcher.lnk"`.
  - `publish_github_rolling` / `publish_github_stable`: `FILES=` becomes the new names: `jipipe-stable-linux-x64.tar.gz jipipe-stable-linux-x64.AppImage jipipe-volvox-linux-x64.tar.gz jipipe-volvox-linux-x64.AppImage jipipe-stable-win64.zip jipipe-stable-win64-installer.exe jipipe-volvox-win64.zip jipipe-volvox-win64-installer.exe jipipe-stable-macos.zip jipipe-volvox-macos.zip`; release titles `JIPipe $VERSION (rolling)` / `JIPipe $VERSION (stable)`.
  - `package:linux` job: tar.gz destinations `jipipe-stable-linux-x64.tar.gz` / `jipipe-volvox-linux-x64.tar.gz` (inner binary names unchanged), artifact paths updated to match.
  - `package:macos` job: artifact paths `jipipe-stable-macos.zip` / `jipipe-volvox-macos.zip`.
  - The GitLab generic-package publish jobs (`publish:linux/windows/macos`): their per-file upload loops read the file list from the same artifacts - check each (around lines 349-560) and update any hardcoded OLD names (e.g. a `FILES` or loop over specific file names) so the NEW names upload; the `.sha256` sidecar naming convention is unchanged.

**Exact .gitlab-ci.yml locations to change (verified against the current file; line numbers drift, the content is the anchor):**
- `package:linux`: tar destinations (currently `jipipe-launcher-stable-linux-x64.tar.gz` etc.), AppImage artifact paths, job artifact paths.
- `package:windows`: both `Compress-Archive -DestinationPath` values, both `OUTFILEBASE=` defines and both `move` lines, job artifact paths.
- `package:macos`: job artifact paths (`jipipe-launcher-stable-macos.zip` / `jipipe-volvox-launcher-macos.zip`).
- `publish:linux`: the per-file loop list and the job artifact paths (all four files + `.sha256` sidecars).
- `publish:windows`: the `foreach ($f in @(...))` list and the job artifact paths (four files + sidecars).
- `publish:macos`: the loop list and artifact paths (two files + sidecars).
- `publish_github_rolling`: the `FILES=` list and the `gh release create --title` ("JIPipe Launcher $VERSION (rolling)" -> "JIPipe $VERSION (rolling)").
- `publish_github_stable`: same two (the title "JIPipe Launcher $VERSION (stable)" -> "JIPipe $VERSION (stable)").
- The GitLab generic-package VERSION computation and the `.sha256` sibling convention stay byte-identical.
- UNCHANGED (internal names, not published assets): every build job's `cp`/`copy` target (they name the CI work files after the EXE, which stays), the `copy <exe> packaging\nsis\...` staging lines, and every `EXENAME=` value.

- [ ] **Step 1: Implement** the CI + NSIS changes. Acceptance check: `grep -n "jipipe-launcher-stable-\|jipipe-volvox-launcher-" .gitlab-ci.yml` after the change shows ONLY the build jobs' internal `cp`/`copy` targets, artifact paths of the build jobs, and the NSIS staging copies - and ZERO occurrences in any package/publish job's destinations, loops, or FILES lists.
- [ ] **Step 2: Commit** `fix(#12): installer names, portable archives and release assets carry the product names`.

---

### Task D5: GUI copy says JIPipe / JIPipe Volvox

**Files:**
- Modify: `src/gui.rs` lines ~119, ~464, ~1483-1500 and the two test-pinned strings (~2867, ~3114)

**Interfaces:**
- Produces the user-facing strings (all dynamic via `channel::PRODUCT_NAME` so both channels read correctly):
  - status label: `"Updating launcher"` -> `format!("Updating {}", channel::PRODUCT_NAME)` (check the mapping's type: if it is a `&str` constant, make it a `String`/lazy value or precompute per channel - follow what the surrounding code allows).
  - heading: `format!("Updating launcher to {}…", version)` -> `format!("Updating {} to {}…", channel::PRODUCT_NAME, version)`.
  - failure strings: `"Launcher update failed"` -> `format!("{} update failed", channel::PRODUCT_NAME)`; `"Launcher update exited before completing ({}). ..."` -> `format!("{} update exited before completing ({}). ...", channel::PRODUCT_NAME, status)`; `"Failed to start launcher update: {}"` -> `format!("Failed to start {} update: {}", channel::PRODUCT_NAME, e)`.
  - The mockup-section color test (~2867) and the UpdateFailed state test (~3114) pin the volvox/stable-appropriate strings; update the assertions to the new dynamic values (they are per-feature builds, so each asserts its channel's product name).

- [ ] **Step 1: Update the two pinned test assertions first** (they define the contract), run to see failures.
- [ ] **Step 2: Implement** the string changes.
- [ ] **Step 3: Run** `cargo test --features stable` and `cargo test --features volvox`; PASS.
- [ ] **Step 4: Commit** `fix(#12): update-flow copy uses the product names`.

---

### Task D6: README package table

**Files:**
- Modify: `README.md:133-153` (the "Published packages" table)

- [ ] **Step 1:** Rewrite the table rows to the new asset names and note the one-time macOS bundle rename (existing installs update to the new bundle name; Dock tiles need re-dragging) in one sentence under the table.
- [ ] **Step 2: Commit** `docs(#12): publish table carries the renamed packages`.

---

### Task D7: Rename MR - open with the dwell hold, publish, validate

**Files:** none (process task).

- [ ] **Step 1: Full local verification** - `cargo test` both features; macOS packaging for both channels (as in D2 step 1) asserting the NEW bundle names; `bash -n .gitlab-ci.yml`? (not bash - it is YAML: `python3 -c "import yaml,sys; yaml.safe_load(open('.gitlab-ci.yml'))"`).
- [ ] **Step 2: Open the MR** `12-rename` -> `main`, label `semver::nobump`, title `fix(#12): rename the products to JIPipe and JIPipe Volvox`. Description: links #12, lists the user-visible changes, and carries the dwell note verbatim: "DO NOT MERGE before <bridge release publish date> + 14 days (bridge release: <version>, published <date>). The CMS family-widening (Task A1 MR) must be deployed first."
- [ ] **Step 3: On merge + green master pipeline:** validate the published rolling release exactly as the 1480 session did - download `jipipe-stable-macos.zip` and `jipipe-volvox-macos.zip` from the new GitHub prerelease; `codesign --verify` both bundles; check the CMS endpoint `https://jipipe.hki-jena.de/api/channels/stable/latest` and `/api/channels/volvox/latest` list the NEW asset names with the OLD labels; confirm the old launchers (2.3.7x bridge) still match via label (spot-check: the label strings in the JSON are byte-identical to before).
- [ ] **Step 4: Comment the validation results on work items #12 and #14** (both can then be closed by the maintainer).
