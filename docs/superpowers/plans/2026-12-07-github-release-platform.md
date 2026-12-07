# GitHub Release Platform Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make GitHub Releases the launcher's primary download platform: jipipe-style promotion flow (`master` → `stable`), modified semver (`X.Y.IID`, bumps via MR labels), repo sync to GitHub, and a CMS that serves launcher downloads GitHub-first with GitLab fallback.

**Architecture:** GitLab CI stays the only build system. New jobs: `version_reconcile` (MR label → Cargo.toml base bump), `sync_github_repo` (one-way mirror push), `publish_github_rolling` (master → GitHub prerelease `X.Y.IID`) and `publish_github_stable` (stable → GitHub full release + GitLab package mirror + tag). The publish version is injected into binary, NSIS and macOS packaging via `LAUNCHER_PUBLISH_VERSION`. The CMS resolves launcher downloads from the GitHub repo (`applied-systems-biology/jipipe-launcher`) with the existing GitLab tagged-package logic as fallback; the launcher app itself is unchanged except for reading the injected version.

**Tech Stack:** Rust (eframe/egui launcher), GitLab CI (bash + PowerShell), Python 3 stdlib (reconciler), GitHub CLI (`gh`) in the CI base image, Spring Boot (CMS, JUnit 5 + Mockito).

**Spec:** `docs/superpowers/specs/2026-12-07-github-release-platform-design.md` (same repo)

## Global Constraints

- Publish version format: `X.Y.IID` — `X.Y` from Cargo.toml's `[package] version` (its patch digit is a placeholder, **never published**), `IID` = `CI_PIPELINE_IID`. (Spec §1)
- MR labels: exactly one of `semver::major` / `semver::minor` / `semver::nobump` (`semver::none` accepted as alias). No patch marker exists. (Spec §1)
- No milestone machinery anywhere — no `mr_gate`, no milestone checks, no promotion ledger. (Spec §Non-goals)
- Asset file names are a frozen contract (CMS suffix matching + launcher label matching depend on them): `jipipe-launcher-stable-{linux-x64.tar.gz,linux-x64.AppImage,win64.zip,win64-installer.exe,macos.zip}` and `jipipe-volvox-launcher-{…same five…}`; every asset has a `<name>.sha256` sibling. (Spec §2c/§3)
- CMS download labels are unchanged: `"Launcher installer (Windows .exe)"`, `"Launcher (Windows .zip)"`, `"Launcher (Linux .tar.gz)"`, `"Launcher (Linux .AppImage)"`, `"Launcher (macOS .zip)"` (see `GitLabSnapshotService.LAUNCHER_ARTIFACT_KINDS`). (Spec §3)
- Version env var name: `LAUNCHER_PUBLISH_VERSION`. (Spec §2f)
- GitHub repo `applied-systems-biology/jipipe-launcher`; GitLab launcher project id `260`, package name `jipipe-launcher`. (Spec §3)
- Release bot identity (reconciler commits): `JIPipe Release Bot <release-bot@noreply.hki-jena.de>` (jipipe-3 convention).
- Launcher repo tests need a channel feature: run as `cargo test --features stable`.
- Two repos: Tasks 1–7 commit in `/fastdata/src/jipipe-launcher`; Tasks 8–9 commit in `/fastdata/src/jipipe-cms-website`. Never push — local commits only.

## Review Focus

1. **Stale-created_at releases:** an idempotent re-run recreates an old release with a fresh `created_at`; "newest" must be semver-max, never API order. → Test: Task 8 `findNewestLauncherRelease_picksHighestSemverNotApiOrder`.
2. **Non-numeric legacy tags** (`current` exists on the GitHub repo): must never be selected. → Test: Task 8 `findNewestLauncherRelease_ignoresNonNumericTags`.
3. **Incomplete flavor in a release** (no assets of the requested family): CMS must not advertise an empty index; fall back to GitLab. → Test: Task 9 `githubIndex_releaseWithoutFlavorAssets_fallsBackToGitLab`.
4. **Missing/conflicting semver label** on an MR: reconciler fails closed with a clear message, never guesses. → Test: Task 5 `test_conflicting_markers_fail` / `test_missing_marker_fails`.
5. **Build without `LAUNCHER_PUBLISH_VERSION`** (local dev): binary keeps the Cargo.toml version. → Test: Task 1 `current_version_none_uses_manifest_version`.

---

### Task 1: Publish-version override in the binary (launcher repo)

**Files:**
- Modify: `build.rs`
- Modify: `src/self_update.rs:21-22`
- Test: `src/self_update.rs` (`#[cfg(test)] mod tests` at the bottom of the file)

**Interfaces:**
- Produces: `pub const fn publish_version_override(publish: Option<&'static str>, manifest: &'static str) -> &'static str` and `pub const CURRENT_VERSION: &str` (same name as today — all existing readers keep working).
- Later tasks (4, 6) set the env var `LAUNCHER_PUBLISH_VERSION` at CI build time.

- [ ] **Step 1: Write the failing tests** in `src/self_update.rs`'s `mod tests`:

```rust
#[test]
fn current_version_override_wins_when_set() {
    assert_eq!(publish_version_override(Some("2.3.41"), "2.2.0"), "2.3.41");
}

#[test]
fn current_version_none_uses_manifest_version() {
    assert_eq!(publish_version_override(None, "2.2.0"), "2.2.0");
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --features stable current_version`
Expected: FAIL — `publish_version_override` not found.

- [ ] **Step 3: Implement** — replace `src/self_update.rs:21-22`:

```rust
/// Version of the running launcher. CI release builds set
/// `LAUNCHER_PUBLISH_VERSION` (via build.rs) to the exact published
/// version `X.Y.IID`; without it (local dev), the crate manifest version
/// is used.
pub const CURRENT_VERSION: &str =
    publish_version_override(option_env!("LAUNCHER_PUBLISH_VERSION"), env!("CARGO_PKG_VERSION"));

/// The publish-time override wins; the manifest version is the fallback.
pub const fn publish_version_override(
    publish: Option<&'static str>,
    manifest: &'static str,
) -> &'static str {
    match publish {
        Some(v) => v,
        None => manifest,
    }
}
```

In `build.rs` (after the channel guard):

```rust
// Forward the CI publish version (X.Y.IID) to the crate: self_update
// compares CURRENT_VERSION against the CMS-advertised version, so the
// binary must carry the exact published version, not the manifest
// placeholder.
println!("cargo:rerun-if-env-changed=LAUNCHER_PUBLISH_VERSION");
if let Some(v) = std::env::var_os("LAUNCHER_PUBLISH_VERSION") {
    println!("cargo:rustc-env=LAUNCHER_PUBLISH_VERSION={}", v.to_string_lossy());
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features stable current_version && cargo test --features volvox current_version`
Expected: PASS (2 tests, both features).

- [ ] **Step 5: Commit** (launcher repo)

```bash
git add build.rs src/self_update.rs
git commit -m "feat: publish version override via LAUNCHER_PUBLISH_VERSION"
```

### Task 2: Packaging accepts the publish version (launcher repo)

**Files:**
- Modify: `packaging/nsis/jipipe-launcher.nsi:63,78,83`
- Modify: `packaging/build-macos-app.sh:38`

**Interfaces:**
- Consumes: env `LAUNCHER_PUBLISH_VERSION` (set by CI, Task 4).
- Produces: installers/bundles whose embedded version equals the publish version. NSIS: `makensis -DAPPVERSION=x.y.iid`; macOS: env `LAUNCHER_PUBLISH_VERSION`.

- [ ] **Step 1: Verify the NSIS command-line-define precedence with a synthetic script** (makensis is installed locally):

Create `/tmp/ver-test.nsi`:

```nsis
!ifndef APPVERSION
!define APPVERSION "0.0.0"
!endif
Name "vtest"
OutFile "ver-test.exe"
VIProductVersion "${APPVERSION}.0"
VIAddVersionKey "ProductVersion" "${APPVERSION}"
VIAddVersionKey "FileVersion" "${APPVERSION}.0"
Section
SectionEnd
```

Run: `cd /tmp && makensis -V2 -DAPPVERSION=9.9.9 ver-test.nsi && makensis -V2 ver-test.nsi`
Expected: both compile with exit 0 (no "!define: 'APPVERSION' already defined" error); the second shows `0.0.0` as ProductVersion. If the first command errors because a command-line `-D` cannot be overridden by the `!ifndef` guard, STOP and reconsider the mechanism (e.g. `!pragma` or removing the in-script define) before proceeding.

- [ ] **Step 2: Edit `packaging/nsis/jipipe-launcher.nsi`** — replace line 63 and lines 78+83:

```nsis
; The publish version. CI release pipelines pass it via -DAPPVERSION=X.Y.IID
; (see .gitlab-ci.yml); the 0.0.0 default is only for local manual builds.
!ifndef APPVERSION
!define APPVERSION "0.0.0"
!endif
```

and `VIProductVersion "${APPVERSION}.0"` / `VIAddVersionKey "FileVersion" "${APPVERSION}.0"` (the IID is numeric, so the four-part Windows form stays valid).

- [ ] **Step 3: Edit `packaging/build-macos-app.sh:38`** — `APPVERSION="2.2.0"` becomes:

```bash
# The publish version. CI sets LAUNCHER_PUBLISH_VERSION (X.Y.IID);
# 0.0.0 is only for local manual builds.
APPVERSION="${LAUNCHER_PUBLISH_VERSION:-0.0.0}"
```

(The AppImage build embeds no version — verified, no change needed.)

- [ ] **Step 4: Verify** — re-run the Step 1 makensis commands; both still compile. Run `bash -n packaging/build-macos-app.sh` (syntax check, exit 0).

- [ ] **Step 5: Commit** (launcher repo)

```bash
git add packaging/nsis/jipipe-launcher.nsi packaging/build-macos-app.sh
git commit -m "feat: packaging version comes from LAUNCHER_PUBLISH_VERSION (NSIS -DAPPVERSION)"
```

### Task 3: The publish-version helper script (launcher repo)

**Files:**
- Create: `ci/publish_version.sh`
- Test: local runs (steps below)

**Interfaces:**
- Produces: stdout `X.Y.IID` — `X.Y` from the first `version = "…"` line under `[package]` in `Cargo.toml` (patch digit dropped), `.` + `CI_PIPELINE_IID` (default `0` outside CI). Consumed by Tasks 4 and 6.

- [ ] **Step 1: Create `ci/publish_version.sh`** (executable):

```bash
#!/bin/bash
# The modified-semver publish version X.Y.IID (design:
# docs/superpowers/specs/2026-12-07-github-release-platform-design.md, §1):
# X.Y from Cargo.toml's [package] version - its patch digit is a placeholder
# CI never publishes - and IID from CI_PIPELINE_IID (0 outside CI).
set -e
CARGO_VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"
if [ -z "$CARGO_VERSION" ]; then
    echo "publish_version: no version = line found in Cargo.toml" >&2
    exit 1
fi
echo "${CARGO_VERSION%.*}.${CI_PIPELINE_IID:-0}"
```

- [ ] **Step 2: Verify**

Run: `chmod +x ci/publish_version.sh && bash ci/publish_version.sh && CI_PIPELINE_IID=41 bash ci/publish_version.sh`
Expected: `2.2.0` then `2.2.41` (Cargo.toml is at 2.2.0 today).

- [ ] **Step 3: Commit** (launcher repo)

```bash
git add ci/publish_version.sh
git commit -m "feat: ci/publish_version.sh computes the X.Y.IID publish version"
```

### Task 4: Wire the publish version through the pipeline (launcher repo)

**Files:**
- Modify: `.gitlab-ci.yml` — `build:linux`, `build:windows`, `build:macos` scripts; `package:linux/windows/macos` and `publish:linux/windows/macos` `only:` lists; `publish:linux/macos` bash version resolution; `publish:windows` PowerShell version resolution.

**Interfaces:**
- Consumes: `ci/publish_version.sh` (Task 3), `LAUNCHER_PUBLISH_VERSION` (Task 1), `-DAPPVERSION` (Task 2).
- Produces: `PUBLISH_VERSION`/`$version` in publish jobs: tag → tag name; `stable` → `X.Y.IID`; otherwise `snapshot<IID>` (unchanged).

- [ ] **Step 1: Export the version in every build job.** As the first script line of `build:linux` and `build:macos` add `- export LAUNCHER_PUBLISH_VERSION="$(bash ci/publish_version.sh)"`; in `build:windows` add as first script lines (PowerShell mirror of `ci/publish_version.sh` — Windows runners have no bash):

```yaml
    - |
      # PowerShell mirror of ci/publish_version.sh (no bash on the runner).
      $cargoVersion = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"$').Matches[0].Groups[1].Value
      $env:LAUNCHER_PUBLISH_VERSION = $cargoVersion.Substring(0, $cargoVersion.LastIndexOf('.')) + ".$env:CI_PIPELINE_IID"
```

- [ ] **Step 2: Add `stable` to the `only:` lists** of `package:linux`, `package:windows`, `package:macos`, `publish:linux`, `publish:windows`, `publish:macos` — each becomes `only: [tags, master, stable]`. (`build:*` jobs have no `only:` and keep running everywhere; `launcher_ci_base_image` keeps its rules — stable pipelines never rebuild the shared image.)

- [ ] **Step 2b: Export the version in the packaging jobs too** (separate CI jobs, separate shells — the build-job export does not carry over): as the first script line of `package:linux` and `package:macos` add the same `- export LAUNCHER_PUBLISH_VERSION="$(bash ci/publish_version.sh)"`; in `package:windows` add the same PowerShell mirror as Step 1. Then pass the version into the NSIS invocations in `package:windows`: both `makensis` commands gain `-DAPPVERSION=$publishVersion` (the PowerShell variable from the mirror snippet) as their first `-D` argument — Task 2's `!ifndef` guard consumes it, `VIProductVersion`/`FileVersion` follow automatically. (`build-macos-app.sh` in `package:macos` reads the exported env directly; `build-appimage.sh` embeds no version.)

- [ ] **Step 3: Branch-aware version in `publish:linux` and `publish:macos`.** Replace `- VERSION="${CI_COMMIT_TAG:-snapshot${CI_PIPELINE_IID}}"` with:

```yaml
    - |
      # tag → the tag itself (legacy manual flow); stable → the publish
      # version X.Y.IID; otherwise the snapshot mirror naming (never
      # advertised for self-update).
      if [ -n "$CI_COMMIT_TAG" ]; then
        VERSION="$CI_COMMIT_TAG"
      elif [ "$CI_COMMIT_BRANCH" = "stable" ]; then
        VERSION="$(bash ci/publish_version.sh)"
      else
        VERSION="snapshot${CI_PIPELINE_IID}"
      fi
```

- [ ] **Step 4: Same in `publish:windows`.** Replace the `$version = if ($env:CI_COMMIT_TAG) …` line with (keeping the existing comment about `$env:VERSION`):

```yaml
      $cargoVersion = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"$').Matches[0].Groups[1].Value
      $publishVersion = $cargoVersion.Substring(0, $cargoVersion.LastIndexOf('.')) + ".$env:CI_PIPELINE_IID"
      $version = if ($env:CI_COMMIT_TAG) { $env:CI_COMMIT_TAG } elseif ($env:CI_COMMIT_BRANCH -eq "stable") { $publishVersion } else { "snapshot$env:CI_PIPELINE_IID" }
```

- [ ] **Step 5: Verify** — `python3 -c "import yaml; yaml.safe_load(open('.gitlab-ci.yml')); print('yaml ok')"` prints `yaml ok`; `git grep -n "only:" .gitlab-ci.yml` shows `stable` in all six package/publish jobs.

- [ ] **Step 6: Commit** (launcher repo)

```bash
git add .gitlab-ci.yml
git commit -m "feat: stable-branch publishes and X.Y.IID publish version wiring"
```

### Task 5: The version reconciler (launcher repo)

**Files:**
- Create: `ci/reconcile.py`
- Create: `ci/test_reconcile.py`
- Modify: `.gitlab-ci.yml` (new `version_reconcile` job)

**Interfaces:**
- Consumes: MR labels (GitLab API `GET /projects/:id/merge_requests/:iid`, token `VERSION_RECONCILE_TOKEN`), `Cargo.toml` `[package] version`, the root package entry in `Cargo.lock`.
- Produces: CLI `python3 ci/reconcile.py --source-branch B --target-branch master --mr-iid N --project-id P --gitlab-url U [--labels a,b] [--repo .]`; exit `0` = pass/skip, exit `1` = reconciled-and-pushed (intentional: the push retriggers the pipeline) or failed-closed. Pushes via `VERSION_RECONCILE_TOKEN` (masked, **non-protected**, Developer role, `api` + `write_repository`).
- Reference mechanics: `/fastdata/src/jipipe-3/release/reconcile.py` + `release/semver.py` (copy the semantics below — do not import).

- [ ] **Step 1: Write the failing tests** in `ci/test_reconcile.py`. Structure: `sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))`, `import reconcile`. Helper builds a temp git repo (`git init -q`, `git -c user.name=t -c user.email=t@t commit` allowed) with a `Cargo.toml` and minimal `Cargo.lock` at a given version. Tests (each asserts exit codes / repo state via `reconcile.reconcile(repo, source, target, labels, master_ref=…, push_url=None)` return values):

  - `test_nobump_marker_passes_when_base_matches`: master `2.2.0`, branch `2.2.0`, label `semver::nobump` → `("pass", _)`.
  - `test_minor_marker_reconciles_and_touches_version_lines_only`: master `2.2.0`, branch `2.2.0`, label `semver::minor` → `("reconciled", _)`; branch Cargo.toml now `2.3.0`, Cargo.lock root entry `2.3.0`; `git diff master..HEAD` contains only `version =` lines (plus the `name = "jipipe-launcher"` context line); commit author is `JIPipe Release Bot`.
  - `test_major_marker_resets_minor`: master `2.2.0`, branch `2.2.0`, label `semver::major` → Cargo.toml becomes `3.0.0`.
  - `test_conflicting_markers_fail`: labels `semver::minor` + `semver::major` → `reconcile.ReconcileError` raised.
  - `test_missing_marker_fails`: labels `[]` → `ReconcileError` mentioning `semver::`.
  - `test_nontarget_branch_skipped`: target `stable` → `("skipped", _)`.
  - `test_base_already_advanced_passes`: master `2.2.0`, branch `2.3.0`, label `semver::minor` → `("pass", _)`.
  - `test_advance_xy_semantics`: `reconcile.advance_xy("2.2", "major") == "3.0"`, `advance_xy("2.2", "minor") == "2.3"`, `advance_xy("2.2", "none") == "2.2"`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `python3 ci/test_reconcile.py`
Expected: FAIL — `ImportError: cannot import name 'reconcile'` (module missing).

- [ ] **Step 3: Implement `ci/reconcile.py`** — port of jipipe-3's `release/reconcile.py` to Cargo, stdlib-only:

  - `MARKER_TO_BUMP = {"semver::major": "major", "semver::minor": "minor", "semver::nobump": "none", "semver::none": "none"}`.
  - `advance_xy(xy, bump)`: `major` → `f"{int(major)+1}.0"`, `minor` → `f"{major}.{int(minor)+1}"`, `none` → unchanged (copy jipipe-3 `semver.py`).
  - `read_cargo_version_of_ref(repo, ref)`: `git show {ref}:Cargo.toml`, first `^version = "(.*)"$` match.
  - `read_cargo_version(repo)`: same from the working tree's `Cargo.toml`.
  - `base_xy(version)`: regex `^(\d+)\.(\d+)\.` → `"x.y"`.
  - `normalized_version(old_version, new_xy)`: `f"{new_xy}.0"` (the placeholder patch resets to 0).
  - `apply(repo, requirement)`: rewrite the version line in `Cargo.toml` and the root entry in `Cargo.lock` (regex pair `(?m)^name = "jipipe-launcher"\nversion = "[^"]*"` → same with new version; error if not found); assert the staged diff touches only `version = ` lines (`git diff --unified=0 --staged`, allow `name = "jipipe-launcher"` as context); commit as `JIPipe Release Bot <release-bot@noreply.hki-jena.de>` with message `chore: bump base version to {xy} (semver {bump})` + body `Reconciled by the release controller: master is at {master_xy}, the MR carries {marker}. The version z stays the publication pipeline's IID.`
  - `plan(repo, master_ref, labels)` / `reconcile(repo, source_branch, target_branch, labels, master_ref="origin/master", push_url=None)`: same control flow as jipipe-3 (skip non-master targets; `plan` → `pass` when branch base already equals `advance_xy(master_xy, bump)`; else `apply` + push `HEAD:refs/heads/{source_branch}` when `push_url` given).
  - `main(argv)`: argparse exactly with the flags from the job invocation; when `--labels` absent fetch them via `GET {gitlab-url}/projects/{project-id}/merge_requests/{mr-iid}` with `PRIVATE-TOKEN: VERSION_RECONCILE_TOKEN`; build `push_url` by inserting `reconciler:{token}@` into `https://` `CI_REPOSITORY_URL`; return `1` on reconciled (with `VERSION_RECONCILE_TOKEN` missing → fail with the jipipe-3 "cannot be pushed" message), `1` on `ReconcileError` prefixed `version_reconcile: FAIL:`, `0` on pass/skip.

- [ ] **Step 4: Run tests to verify they pass**

Run: `python3 ci/test_reconcile.py -v`
Expected: all 8 tests PASS.

- [ ] **Step 5: Add the CI job** to `.gitlab-ci.yml` (after `version_reconcile`'s place in stage `build`; exact rules — promotion MRs are excluded because their source branch is `master`):

```yaml
# Per-MR version reconciliation (design §2a, jipipe-3 pattern): the bump
# comes ONLY from the MR's semver::* label; a missing or conflicting label
# fails the job. After a reconciliation the job exits non-zero on purpose:
# the push retriggers the pipeline and the rerun reaches the fixpoint. The
# push credential is the masked, NON-protected Developer-role project
# access token in VERSION_RECONCILE_TOKEN (protected variables do not
# reach MR pipelines).
version_reconcile:
  stage: build
  image: python:3.12-slim
  interruptible: true
  # NO retry: a retry would re-commit the same correction on the old head
  # and push a non-fast-forward. The push-triggered pipeline is the rerun.
  variables:
    GIT_DEPTH: 0
  rules:
    - if: '$CI_PIPELINE_SOURCE == "merge_request_event" && $CI_MERGE_REQUEST_TARGET_BRANCH_NAME == "master" && $CI_MERGE_REQUEST_SOURCE_BRANCH_NAME == "master"'
      when: never
    - if: '$CI_PIPELINE_SOURCE == "merge_request_event" && $CI_MERGE_REQUEST_TARGET_BRANCH_NAME == "master"'
  script:
    - apt-get update -qq && apt-get install -y -qq git > /dev/null
    - git config --global --add safe.directory "$CI_PROJECT_DIR"
    - git fetch -q origin master
    - python3 ci/reconcile.py
      --source-branch "$CI_MERGE_REQUEST_SOURCE_BRANCH_NAME"
      --target-branch "$CI_MERGE_REQUEST_TARGET_BRANCH_NAME"
      --mr-iid "$CI_MERGE_REQUEST_IID"
      --project-id "$CI_PROJECT_ID"
      --gitlab-url "$CI_API_V4_URL"
```

- [ ] **Step 6: Verify** — `python3 -c "import yaml; yaml.safe_load(open('.gitlab-ci.yml')); print('yaml ok')"`.

- [ ] **Step 7: Commit** (launcher repo)

```bash
git add ci/reconcile.py ci/test_reconcile.py .gitlab-ci.yml
git commit -m "feat: semver::* MR-label version reconciler (ci/reconcile.py + version_reconcile job)"
```

### Task 6: GitHub sync + release publishing jobs (launcher repo)

**Files:**
- Modify: `ci/Dockerfile` (add `gh`)
- Modify: `.gitlab-ci.yml` (new jobs `sync_github_repo`, `publish_github_rolling`, `publish_github_stable`)

**Interfaces:**
- Consumes: `ci/publish_version.sh` (Task 3), packaged artifacts of `package:*` jobs (exact names in the Global Constraints).
- Produces: GitHub releases `X.Y.IID` (prerelease on master, full on stable) with all ten assets + `.sha256` sidecars; git mirror of `master`, `stable` and tags; GitLab tag `X.Y.IID` on stable releases.
- Secrets: `GH_TOKEN` (masked; GitHub fine-grained PAT, Contents read/write on the launcher repo), `PACKAGE_UPLOAD_TOKEN` (already exists, `api` scope — also used for the GitLab tag API call).

- [ ] **Step 1: Add `gh` to `ci/Dockerfile`** — copy jipipe-3's pinned-static-tarball pattern (`/fastdata/src/jipipe-3/ci/Dockerfile` lines ~57-60, `gh_…_linux_amd64.tar.gz` → `/usr/local/bin/gh`): pin a current gh release and embed its sha256 (`curl -fsSL -o /tmp/gh.tgz <url> && echo "<sha256>  /tmp/gh.tgz" | sha256sum -c -` — compute the checksum at execution time and write it into the file). Comment: needed by the `publish_github_*` jobs.

- [ ] **Step 2: Add `sync_github_repo`:**

```yaml
sync_github_repo:
  stage: publish
  # One-way mirror: GitLab master is the single source of truth; nothing
  # ever writes to GitHub except this push.
  variables:
    # Full clone: a shallow client cannot push master to a remote that
    # does not share its ancestry (jipipe-3 lesson).
    GIT_DEPTH: "0"
  script:
    - |
      if [ -z "$GH_TOKEN" ]; then
        echo "GH_TOKEN is not set."
        echo "Create a masked CI/CD variable containing a GitHub fine-grained PAT with 'Contents: Read and write' on applied-systems-biology/jipipe-launcher."
        exit 1
      fi
    - git config user.name "JIPipe Launcher CI"
    - git config user.email "ci@jipipe.hki-jena.de"
    - git remote add github "https://x-access-token:${GH_TOKEN}@github.com/applied-systems-biology/jipipe-launcher.git"
    - |
      # GitLab CI checks out a detached HEAD; push the checked-out commit
      # to the branch the pipeline ran on. --force is defense in depth
      # (jipipe-3 pattern); normally these are fast-forwards.
      if [ "$CI_COMMIT_BRANCH" = "stable" ]; then
        git push --force github HEAD:stable
      else
        git push --force github HEAD:master
      fi
    - git push --force --tags github
    - echo "Synced $CI_COMMIT_BRANCH and tags to GitHub"
  rules:
    - if: $CI_COMMIT_BRANCH == "master"
    - if: $CI_COMMIT_BRANCH == "stable"
```

- [ ] **Step 3: Add `publish_github_rolling`:**

```yaml
publish_github_rolling:
  stage: publish
  needs:
    - job: sync_github_repo
    - job: "package:linux"
      artifacts: true
    - job: "package:windows"
      artifacts: true
    - job: "package:macos"
      artifacts: true
  script:
    - VERSION="$(bash ci/publish_version.sh)"
    - |
      # Ordering guard: an older master pipeline must never overwrite a
      # newer rolling prerelease of the same X.Y line (jipipe-3 pattern).
      XY="${VERSION%.*}"
      MY_IID="${VERSION##*.}"
      NEWEST_PUBLISHED_IID="$(
        gh release list --repo applied-systems-biology/jipipe-launcher --limit 100 \
          --json tagName --jq '.[].tagName' 2>/dev/null \
          | grep "^${XY}\.[0-9]*$" | grep -o "[0-9]*$" | sort -n | tail -n 1 || true
      )"
      if [ -n "$NEWEST_PUBLISHED_IID" ] && [ "$NEWEST_PUBLISHED_IID" -gt "$MY_IID" ]; then
        echo "A newer rolling prerelease ($XY.$NEWEST_PUBLISHED_IID) already exists; skipping."
        exit 0
      fi
    - |
      # Idempotent re-runs: delete-and-recreate the same version.
      if gh release view "$VERSION" --repo applied-systems-biology/jipipe-launcher >/dev/null 2>&1; then
        echo "Existing release $VERSION found; deleting before recreate"
        gh release delete "$VERSION" --repo applied-systems-biology/jipipe-launcher --yes
      fi
    - |
      # The frozen asset contract (design Global Constraints); every asset
      # gets a <name>.sha256 sidecar with exactly this name - the CMS
      # sha256-sibling matcher depends on it.
      FILES="jipipe-launcher-stable-linux-x64.tar.gz jipipe-launcher-stable-linux-x64.AppImage jipipe-volvox-launcher-linux-x64.tar.gz jipipe-volvox-launcher-linux-x64.AppImage jipipe-launcher-stable-win64.zip jipipe-launcher-stable-win64-installer.exe jipipe-volvox-launcher-win64.zip jipipe-volvox-launcher-win64-installer.exe jipipe-launcher-stable-macos.zip jipipe-volvox-launcher-macos.zip"
      for f in $FILES; do
        test -f "$f" || { echo "Missing packaged artifact: $f"; exit 1; }
        sha256_of() {
          if command -v sha256sum > /dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
          else shasum -a 256 "$1" | cut -d' ' -f1; fi
        }
        sha256_of "$f" > "$f.sha256"
      done
    - |
      test -n "${GH_TOKEN:-}" || { echo "GH_TOKEN is not set."; exit 1; }
      gh release create "$VERSION" \
        --repo applied-systems-biology/jipipe-launcher \
        --prerelease \
        --target "$CI_COMMIT_SHA" \
        --title "JIPipe Launcher $VERSION (rolling)" \
        --notes "Rolling build $VERSION of the JIPipe launchers (both channels' flavors). Stable releases are published from the stable branch."
      for f in $FILES; do
        gh release upload "$VERSION" "$f" "$f.sha256" --repo applied-systems-biology/jipipe-launcher
      done
    - |
      # Verify every expected asset is present.
      FOUND="$(gh release view "$VERSION" --repo applied-systems-biology/jipipe-launcher --json assets --jq '.assets[].name' | sort)"
      for f in $FILES; do
        echo "$FOUND" | grep -qx "$f" || { echo "Missing GitHub asset: $f"; exit 1; }
        echo "$FOUND" | grep -qx "$f.sha256" || { echo "Missing GitHub asset: $f.sha256"; exit 1; }
      done
      echo "Done. Rolling prerelease: https://github.com/applied-systems-biology/jipipe-launcher/releases/tag/$VERSION"
  rules:
    - if: $CI_COMMIT_BRANCH == "master"
```

- [ ] **Step 4: Add `publish_github_stable`** — copy `publish_github_rolling` with these differences: `rules: [- if: $CI_COMMIT_BRANCH == "stable"]`; no ordering guard (stable moves only via promotion merges); full release (no `--prerelease`), title `"JIPipe Launcher $VERSION (stable)"`, notes `"JIPipe Launcher $VERSION stable release."`; and after the asset verification add the GitLab tag so both forges carry `X.Y.IID`:

```yaml
    - |
      # Tag the release on GitLab too (PACKAGE_UPLOAD_TOKEN has api scope).
      code=$(curl --silent --output /dev/null --write-out '%{http_code}' \
        --header "PRIVATE-TOKEN: $PACKAGE_UPLOAD_TOKEN" \
        --request POST \
        --data "tag_name=$VERSION&ref=$CI_COMMIT_SHA" \
        "$CI_API_V4_URL/projects/$CI_PROJECT_ID/repository/tags")
      case "$code" in
        201) echo "GitLab tag $VERSION created" ;;
        409|400) echo "GitLab tag $VERSION already exists; leaving it untouched" ;;
        *) echo "GitLab tag creation failed (HTTP $code)"; exit 1 ;;
      esac
```

- [ ] **Step 5: Verify** — `python3 -c "import yaml; yaml.safe_load(open('.gitlab-ci.yml')); print('yaml ok')"`; `grep -c "publish_github" .gitlab-ci.yml` ≥ 2 job definitions.

- [ ] **Step 6: Commit** (launcher repo)

```bash
git add ci/Dockerfile .gitlab-ci.yml
git commit -m "feat: GitHub mirror sync + rolling/stable release publishing jobs"
```

### Task 7: README release-flow documentation (launcher repo)

**Files:**
- Modify: `README.md` (sections "Pipeline stages" ~line 96, "Published packages" ~line 105, "Required CI/CD variables" ~line 145, "Runner prerequisites" ~line 153)

- [ ] **Step 1: Update the README:**

  - "Pipeline stages": publish stage now uploads to the GitLab generic package registry **and** creates GitHub Releases; package/publish run on `master`, `stable` and tags; the `version_reconcile` job runs on MR pipelines targeting master.
  - New "Release flow" subsection stating: releases are produced by merging `master` → `stable` (a maintainer MR; the reconciler carries the version); versions are `X.Y.IID` from Cargo.toml base + pipeline IID; MRs carry one `semver::major`/`semver::minor`/`semver::nobump` label; master pushes publish rolling prereleases `X.Y.IID` on GitHub; stable pushes publish the full release + GitLab package mirror + tag; GitHub is the primary download source (the CMS advertises it), GitLab packages remain the stable-channel mirror; no manual version edits and no manual tags.
  - "Published packages": version row becomes "`snapshot{IID}` for master pushes, `X.Y.IID` for stable pushes, tag name for legacy tag pushes", plus a sentence that GitHub Releases (https://github.com/applied-systems-biology/jipipe-launcher/releases) are the primary download platform.
  - "Required CI/CD variables" table: add `GH_TOKEN` (masked; GitHub fine-grained PAT with Contents read/write on `applied-systems-biology/jipipe-launcher`) and `VERSION_RECONCILE_TOKEN` (masked, **non-protected**; project access token, Developer role, `api` + `write_repository` scopes; non-protected because protected variables do not reach MR pipelines).
  - "Runner prerequisites / Linux (Docker)": the base image now also contains the GitHub CLI (`gh`).

- [ ] **Step 2: Verify** — read the diff; every removed statement about "push a tag to release" is either replaced by the promotion flow or explicitly marked legacy.

- [ ] **Step 3: Commit** (launcher repo)

```bash
git add README.md
git commit -m "docs: GitHub-first release flow (stable branch, modified semver)"
```

### Task 8: CMS — launcher repo config + raw GitHub release lookup (CMS repo)

**Files:**
- Modify: `/fastdata/src/jipipe-cms-website/src/main/java/org/hkijena/jipipecmswebsite/config/GitHubConfig.java`
- Modify: `/fastdata/src/jipipe-cms-website/src/main/resources/application.properties:17-20`
- Modify: `/fastdata/src/jipipe-cms-website/src/main/java/org/hkijena/jipipecmswebsite/services/GitHubReleaseService.java`
- Test: `/fastdata/src/jipipe-cms-website/src/test/java/org/hkijena/jipipecmswebsite/services/GitHubReleaseServiceTest.java`

**Interfaces:**
- Consumes: existing `GitHubRelease`/`GitHubReleaseAsset` DTOs, `restTemplate` mock style of the existing test.
- Produces: `GitHubConfig.getLauncherOwner()` / `getLauncherRepo()` (lombok, fields `launcherOwner`, `launcherRepo`); `public GitHubRelease findNewestLauncherRelease(boolean wantPrerelease)` — lists `GET {baseUrl}/repos/{launcherOwner}/{launcherRepo}/releases?per_page=100`, filters by the prerelease flag, **selects the highest `X.Y.Z` by semver** (patch may be any integer; tie-break by `publishedAt`; tags without three numeric parts — e.g. `current` — are ignored), throws `IllegalStateException` when nothing matches. The jipipe methods (`findNewestPrerelease`, `findNewestStableRelease`) keep their first-in-API-order semantics — do not touch them.

- [ ] **Step 1: Write the failing tests** in `GitHubReleaseServiceTest` (reuse the `release(...)`/`asset(...)` helpers; set `gitHubConfig.setLauncherOwner("applied-systems-biology")`, `setLauncherRepo("jipipe-launcher")` in `setUp`):

  - `findNewestLauncherRelease_picksHighestSemverNotApiOrder`: stub the exchange for URL containing `/repos/applied-systems-biology/jipipe-launcher/releases` returning releases `["2.3.7" full created 2026-12-06, "2.3.41" full created 2026-12-01]`; `findNewestLauncherRelease(false)` → tag `2.3.41`.
  - `findNewestLauncherRelease_ignoresNonNumericTags`: releases `["current" full, "2.2.41" full]` → tag `2.2.41`.
  - `findNewestLauncherRelease_prefiltersByPrereleaseFlag`: releases `["2.2.50" prerelease, "2.2.41" full]`; `wantPrerelease=true` → `2.2.50`; `wantPrerelease=false` → `2.2.41`.
  - `findNewestLauncherRelease_tieBreaksByPublishedAt`: two full releases both `2.3.41` (recreated later) → the later `publishedAt` wins.
  - `findNewestLauncherRelease_throwsWhenNothingMatches`: only a prerelease in the list, `wantPrerelease=false` → `IllegalStateException`.

- [ ] **Step 2: Run tests to verify they fail**

Run (CMS repo): `./mvnw -q test -Dtest=GitHubReleaseServiceTest` (or `mvn test -Dtest=GitHubReleaseServiceTest` if the wrapper is unavailable)
Expected: COMPILATION ERROR — `findNewestLauncherRelease` / launcher setters missing.

- [ ] **Step 3: Implement.** `GitHubConfig`: fields `private String launcherOwner;` / `private String launcherRepo;` (lombok `@Getter/@Setter` as the class already does). `application.properties`: `github.launcher-owner=applied-systems-biology`, `github.launcher-repo=jipipe-launcher`. `GitHubReleaseService`:

```java
/** The newest release of the LAUNCHER repo by semver, never by API order:
 * an idempotent re-run recreates an old release with a fresh created_at,
 * which would otherwise surface a stale version. Tags without three
 * numeric parts (the legacy "current") are ignored. */
public GitHubRelease findNewestLauncherRelease(boolean wantPrerelease) { … }
private static long[] parseVersion(String tag) { … }  // null unless X.Y.Z all-numeric
```

Listing URL: `…/repos/{launcherOwner}/{launcherRepo}/releases?per_page=100` via the existing `buildEntity()`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `./mvnw -q test -Dtest=GitHubReleaseServiceTest`
Expected: PASS (new tests + all pre-existing tests).

- [ ] **Step 5: Commit** (CMS repo)

```bash
git add src/main/java/org/hkijena/jipipecmswebsite/config/GitHubConfig.java src/main/resources/application.properties src/main/java/org/hkijena/jipipecmswebsite/services/GitHubReleaseService.java src/test/java/org/hkijena/jipipecmswebsite/services/GitHubReleaseServiceTest.java
git commit -m "feat: GitHub release lookup for the launcher repo (semver-max selection)"
```

### Task 9: CMS — GitHub-first launcher download index (CMS repo)

**Files:**
- Modify: `/fastdata/src/jipipe-cms-website/src/main/java/org/hkijena/jipipecmswebsite/services/GitLabSnapshotService.java` (`getLatestLauncherIndex`, new private helpers)
- Test: `/fastdata/src/jipipe-cms-website/src/test/java/org/hkijena/jipipecmswebsite/services/GitLabSnapshotServiceTest.java`

**Interfaces:**
- Consumes: `findNewestLauncherRelease(boolean)` (Task 8), existing `launcherName(fileName, flavor)`, existing `packageFileUrl(long)`, `gitLabPackageService.listPackages(...)/listPackageFiles(...)`.
- Produces: `getLatestLauncherIndex(LauncherFlavor)` — same public signature — now GitHub-first; `LauncherIndex` record unchanged; `appendLauncherDownloads` unchanged.

- [ ] **Step 1: Write the failing tests** in `GitLabSnapshotServiceTest` (the service already mocks `GitHubReleaseService` — stub `findNewestLauncherRelease`; keep the existing `mockLatestTaggedAndSnapshotLauncherPackages` helper for fallback cases; GitHub release helpers mirroring the DTOs: tag, prerelease flag, assets with `name` + `browserDownloadUrl`):

  - `stableIndex_githubReleaseWinsWithSha256AndMirror`: stub `findNewestLauncherRelease(false)` → full release `2.3.41` with assets `jipipe-launcher-stable-win64-installer.exe` (+ `.sha256` sibling) and `jipipe-volvox-launcher-macos.zip`; mock the GitLab package `2.3.41` (id 300) containing the installer file (id 1243) → index version `2.3.41`; exactly ONE download (the installer; volvox asset filtered out); `url` = the GitHub `browserDownloadUrl` of the installer asset; `sha256Url` = the GitHub `.sha256` sibling asset's `browserDownloadUrl` (GitHub-side, not a GitLab URL); `mirrorUrl` = `…/-/package_files/1243/download` (the GitLab mirror file id).
  - `volvoxIndex_prefersPrerelease_withoutMirror`: `findNewestLauncherRelease(true)` → prerelease `2.2.50` with `jipipe-volvox-launcher-win64.zip` (+ `.sha256`); `findNewestLauncherRelease(false)` → full `2.2.41`; no GitLab package mocks (verify `listPackages` never called for the mirror) → index version `2.2.50`, `mirrorUrl` null.
  - `githubIndex_releaseWithoutFlavorAssets_fallsBackToGitLab`: `findNewestLauncherRelease(false)` returns a release whose assets match NO stable-family suffix → falls through to the GitLab path (`mockLatestTaggedAndSnapshotLauncherPackages` + package files) → index version `2.1.0`.
  - `githubIndex_lookupFailure_fallsBackToGitLab`: `findNewestLauncherRelease` throws → GitLab fallback → version `2.1.0`.
  - `stableIndex_noGithubRelease_fallsBackToGitLab`: both stubs throw → GitLab fallback → version `2.1.0`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `./mvnw -q test -Dtest=GitLabSnapshotServiceTest`
Expected: FAIL — behavior is still GitLab-only (GitHub stubs unused; Mockito strict-stubs may also flag unnecessary stubbing).

- [ ] **Step 3: Implement** in `GitLabSnapshotService`:

  - Rename nothing; make `getLatestLauncherIndex(flavor)` delegate: `try { return latestLauncherIndexFromGitHub(flavor); } catch (Exception e) { log.info("GitHub launcher release lookup failed; falling back to the GitLab package registry", e); return latestLauncherIndexFromGitLab(flavor); }` where `latestLauncherIndexFromGitLab` is the current body, unchanged.
  - `latestLauncherIndexFromGitHub(flavor)`: for `STABLE` → `findNewestLauncherRelease(false)`; for `VOLVOX` → try `findNewestLauncherRelease(true)`, and on exception try `findNewestLauncherRelease(false)` (the throw chain ends in the GitLab fallback). Build downloads from assets where `launcherName(asset.getName(), flavor) != null`; `url` = `asset.getBrowserDownloadUrl()`; `sha256Url` = the sibling asset named `<name>.sha256`'s `browserDownloadUrl` (null when absent); `mirrorUrl` = the GitLab package-file URL for `STABLE` flavor only — best-effort `try { listPackages(launcherProjectId, launcherPackageName, "generic", 10) → package with version == release tag → listPackageFiles(id, 50) → packageFileUrl(file id per asset name) } catch (Exception e) { log.warn(…); leave null }`; `VOLVOX` gets no mirror. If `downloads` is empty → throw `IllegalStateException` (drives the fallback — an incomplete flavor is never advertised). Version = `release.getTagName()`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `./mvnw -q test`
Expected: the full CMS test suite passes.

- [ ] **Step 5: Commit** (CMS repo)

```bash
git add src/main/java/org/hkijena/jipipecmswebsite/services/GitLabSnapshotService.java src/test/java/org/hkijena/jipipecmswebsite/services/GitLabSnapshotServiceTest.java
git commit -m "feat: launcher downloads resolve GitHub-first with GitLab fallback"
```

---

## Rollout (manual, after Tasks 1–9)

1. Create masked CI/CD variables in the GitLab launcher project: `GH_TOKEN` (fine-grained PAT, Contents read/write on `applied-systems-biology/jipipe-launcher`) and `VERSION_RECONCILE_TOKEN` (project access token, Developer role, `api` + `write_repository`, **non-protected**).
2. Create + protect the `stable` branch on GitLab (maintainers-only merges).
3. First promotion MR `master` → `stable` labeled `semver::minor` → first stable release `2.3.<IID>` on GitHub (+ GitLab package mirror + tag).
4. Deploy the CMS (safe at any point: GitHub-first with GitLab fallback keeps serving `2.2.0` until the first GitHub release exists).
5. Verify on https://github.com/applied-systems-biology/jipipe-launcher/releases and via the CMS `/api/channels/{stable,volvox}/latest` endpoints.
