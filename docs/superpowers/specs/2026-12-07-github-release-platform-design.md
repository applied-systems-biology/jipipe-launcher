# GitHub as the launcher's release platform

- **Date:** 2026-12-07
- **Status:** draft for approval
- **Repos:** `jipipe-launcher` (this repo), `jipipe-cms-website`
- **GitHub remote:** https://github.com/applied-systems-biology/jipipe-launcher (recently unarchived)

## Intent and why

Today launcher releases live only on ASB GitLab: pushing tag `X.Y.Z` publishes a
generic package `jipipe-launcher`, and jipipe-cms-website advertises the newest
*tagged* package to the download pages and the launcher's self-update
(`…/-/package_files/<id>/download` URLs). Problems with the status quo:

- GitLab generic-package downloads are throttled (~2 MB/s — the same reason
  jipipe-3 moved its own downloads to GitHub).
- A release needs a manual version bump in four places (Cargo.toml, NSIS
  `APPVERSION`/`VIProductVersion`/`FileVersion`, macOS `APPVERSION`,
  Cargo.lock) before pushing a tag.
- GitHub sits unused.

Goal: copy jipipe-3's release model at launcher scale. GitLab stays the
development origin; the repo syncs to GitHub; **GitHub Releases become the
primary download platform** the CMS advertises; releases are produced by
merging to a `stable` branch; versions follow jipipe's "modified semver"
(`X.Y` from Cargo.toml, patch = pipeline IID) with MR-label-driven bumps.
jipipe's milestone gates, promotion ledgers, and evidence verification are
**not** ported — too much machinery for this project's size.

## Goals

- GitHub Releases are the primary download source the CMS serves (download
  pages + launcher self-update) for both channels (stable, volvox).
- Repo sync GitLab → GitHub: `master`, `stable`, tags.
- Release = merge `master` → `stable`. No manual version edits, no manual tags.
- Version bumps via MR labels `semver::major` / `semver::minor` /
  `semver::nobump`, auto-applied by a reconcile job.
- Every published artifact carries the exact publish version (binary, NSIS
  metadata, macOS bundle).
- GitLab generic packages remain as a mirror for stable releases (the CMS
  offers them as `mirror_url`).
- The launcher app keeps working unchanged: same CMS artifact labels; it
  already supports `url` + `mirror_url` + `sha256_url` and matches artifacts
  by label.

## Non-goals

- No milestone machinery (no `mr_gate`, no milestone checks of any kind).
- No promotion ledger / evidence verification / release controller: promotion
  is a plain MR `master` → `stable` merged by a maintainer.
- No GitHub Actions workflows: GitHub is a mirror + release host; CI keeps
  running on GitLab runners (which have the `windows`/`macos` tags).
- No change to the two-products model (stable + volvox flavors built in one
  pipeline).
- No issue/PR migration to GitHub; development stays on GitLab.
- No backfilling GitHub releases for old tags.

## Anti-goals (failure modes this design must make impossible)

- A release whose binary version ≠ published version (self-update compares
  them and would misbehave or loop).
- Version collisions: a rolling prerelease version colliding with a stable
  release version or with a legacy tag (`2.1.0` … `2.2.0`).
- An older pipeline overwriting a newer release of the same version line.
- The CMS advertising an incomplete flavor (release missing that flavor's
  assets) to self-update.

## Constraints

- CI is GitLab (asb-git.hki-jena.de) with `windows`/`macos` runner tags; base
  image `appsysbiohkijena/jipipe-launcher-ci-base` (built from `ci/Dockerfile`).
- The GitHub repo is public; unauthenticated API access is rate-limited
  (60 req/h per IP), so CMS lookups must stay cached and optionally
  token-authenticated (existing `GITHUB_TOKEN` pattern).
- Existing state: GitLab tags `2.1.0`–`2.2.0`; GitHub `master`
  (`f85bc53`, Apr 2024) is an **ancestor** of GitLab `master` (sync is a clean
  fast-forward), plus one legacy `current` release (the old Java launcher) and
  tag `current` — all left untouched.
- Secrets are masked GitLab CI/CD variables (jipipe-3 pattern).

## Approaches considered

**A. Promotion model (chosen).** Master pushes publish rolling prereleases
`X.Y.IID`; MRs to master carry a `semver::*` label; a reconcile bot bumps the
Cargo.toml base. Releasing = MR `master` → `stable`; the stable pipeline
publishes a full GitHub release + GitLab package `X.Y.IID` and tags it.
Matches jipipe-3; releases are reproducible from CI; bumps are automated.
Cost: the most CI machinery of the options (reconcile job, stable publishing,
GitHub sync).

**B. Tag-driven mirror (rejected).** Keep manual Cargo.toml bumps + tag pushes;
CI mirrors tags to GitHub releases; `stable` is just where tags get cut. Less
machinery, but the error-prone four-file manual bump stays, and "modified
semver" never materializes. Rejected because the user explicitly asked for the
jipipe-style bumps.

## Design

### 1. Versioning — modified semver

- `Cargo.toml` `version = "X.Y.Z"`: `X.Y` is the **release base**; `Z` is a
  placeholder that CI never publishes as-is.
- **Publish version** = `X.Y.IID` where `IID` = `CI_PIPELINE_IID` of the
  publishing pipeline (jipipe-3's scheme). The IID is a project-wide
  monotonically increasing counter, so master and stable pipelines can never
  produce the same version, and versions within an `X.Y` line sort correctly.
- **Rolling channel** (master): GitHub **prerelease** `X.Y.IID`.
- **Stable channel** (stable): GitHub **full release** `X.Y.IID`, plus the
  GitLab generic package `X.Y.IID` (mirror) and a git tag on both forges.
- Bumps: MR labels `semver::major` | `semver::minor` | `semver::nobump`. No
  patch marker — the IID owns the patch position. Missing or conflicting
  markers fail the reconcile job with a clear message.
- **First release under this scheme:** the first promotion MR carries
  `semver::minor` → base becomes `2.3` → first stable release `2.3.<IID>`.
  This separates cleanly from the tag-era `2.2.0` and needs no bootstrap
  special case.
- **Stable semantics:** every promotion merge to `stable` produces a new patch
  release (`X.Y.IID` with the new pipeline's IID) — the patch position is a
  build counter, so hotfixes re-release within the base (`2.3.41` →
  `2.3.45`). A re-run of the *same* pipeline keeps its IID and republishes
  identical content (idempotent delete-and-recreate). No guard blocks a
  second release per base; that is the model.
- Compatibility: the launcher's `version_is_newer` compares exactly three
  numeric parts. Pipeline IIDs are plain decimal integers without padding and
  bounded far below `u32`, so `X.Y.IID` always parses and orders correctly.

### 2. jipipe-launcher CI (GitLab)

New/changed jobs in `.gitlab-ci.yml` (all artifacts flow through the existing
`build:*` / `package:*` jobs unchanged):

**Pipeline scope:** `build:*` run on every branch (unchanged). `package:*`,
the GitLab `publish:*` jobs, `sync_github_repo`, `publish_github_rolling`
(master pushes) and `publish_github_stable` (stable pushes) run on master and
stable. The base-image job keeps its existing rules — it rebuilds only when
the pipeline's branch *is* the default branch (master), so stable pipelines
never touch the shared CI image. GitLab `master` is the single source of truth
for the version base: the GitHub mirror is strictly one-way (nothing ever
writes to GitHub), so the reconciler always reads `origin/master` on GitLab
and the two forges' Cargo.toml bases cannot diverge.

**a) `version_reconcile`** (MR pipelines targeting `master`): reads the MR's
labels via the GitLab API, computes the required base = master's Cargo.toml
`X.Y` advanced by the marker's bump, and — when the MR branch's Cargo.toml
base differs — commits the corrected version line as the release bot and
pushes. The job then exits non-zero on purpose ("version reconciled,
rerunning"); the push-triggered pipeline is the MR's new head pipeline and
reaches the fixpoint. Mechanics copied from jipipe-3's
`release/reconcile.py`, adapted to Cargo.toml. Implemented as a small
stdlib-only Python script in this repo (e.g. `ci/reconcile.py`); the job
image is `python:3.12-slim` (jipipe-3's choice) or the base image gains
python3 — builder's call.

- Skips: non-master targets and the `master` → `stable` promotion MR.
- Push/fetch credential: masked, **non-protected** project access token
  `VERSION_RECONCILE_TOKEN` (Developer role, `api` + `write_repository`
  scopes). Non-protected because protected variables do not reach MR
  pipelines.

**b) `sync_github_repo`** (master and stable pushes): full clone
(`GIT_DEPTH: 0`); `git push --force github HEAD:master` (from master
pipelines) / `HEAD:stable` (from stable pipelines) and `git push --force
--tags github`, authenticated as `GH_TOKEN` (fine-grained PAT with
Contents read/write on `applied-systems-biology/jipipe-launcher`). No LFS in
this repo. `--force` is jipipe-3's defense-in-depth; normally these are
fast-forwards.

**c) `publish_github_rolling`** (master pushes): computes
`X.Y.IID` from the master Cargo.toml base + pipeline IID and runs
`gh release create X.Y.IID --prerelease --target <sha>` with every packaged
asset (both flavors + `.sha256` sidecars). `needs:` = `sync_github_repo`
(master) + all three `package:*` jobs — `gh release create --target` requires
the commit to exist on GitHub first. The job generates the `<asset>.sha256`
sidecars inline right before upload, with file names identical to the GitLab
package files (the CMS sha256-sibling matcher and the launcher's checksum
verification depend on the exact names). Idempotent delete-and-recreate for
re-runs (jipipe-3 pattern). Ordering guard: when a newer prerelease of the
same `X.Y` line already exists, this older pipeline exits successfully
without publishing.

**d) `publish_github_stable`** (stable pushes): same asset set and sidecar
generation, `gh release create X.Y.IID --target <sha>` (full release),
idempotent delete-and-recreate. `needs:` = `sync_github_repo` (stable) + all
three `package:*` jobs. The GitHub tag is created by
`gh release create`; the same tag is created on GitLab via the REST API
(`PACKAGE_UPLOAD_TOKEN` has `api` scope) so both forges carry it.

**e) GitLab package publishing** (existing `publish:linux/windows/macos`):
version resolution changes from `${CI_COMMIT_TAG:-snapshot$IID}` to:
- stable pipeline → `X.Y.IID` (the mirror the CMS offers),
- master pipeline → `snapshot$IID` (unchanged; deliberately *not* advertised:
  the existing CMS logic ignores `snapshot*` packages for self-update, which
  keeps a master package from ever reaching the stable channel),
- legacy tags keep working via the `CI_COMMIT_TAG` path but are no longer
  part of the release flow.
The upload + download-back checksum verification logic stays exactly as is.

**f) Version injection** — one `PUBLISH_VERSION` (= `X.Y.IID`) computed per
pipeline and exported to every packaging step:
- **Binary:** `cargo build` runs with `LAUNCHER_PUBLISH_VERSION` set;
  `build.rs` forwards it via `cargo:rustc-env`, and
  `self_update::CURRENT_VERSION` prefers it over `CARGO_PKG_VERSION`
  (const fallback keeps local dev builds at the Cargo.toml version).
- **NSIS:** `makensis -DAPPVERSION=$PUBLISH_VERSION`; the `.nsi` wraps
  `APPVERSION` in the same `!ifndef … !endif` guard style its other defines
  already use, and `VIProductVersion`/`FileVersion` become `"${APPVERSION}.0"`
  (IID is numeric, so the four-part form stays valid).
- **macOS:** `build-macos-app.sh` takes `APPVERSION` from the environment
  (current hardcoded value becomes the default for local builds).
- **AppImage:** builder verifies whether a version is embedded anywhere and
  wires the env through if so (no consumer found today).

### 3. jipipe-cms-website

- **Config:** `github.launcher-owner=applied-systems-biology`,
  `github.launcher-repo=jipipe-launcher`; authentication reuses the existing
  `github.token`.
- **GitHubReleaseService:** parameterize owner/repo per lookup (today the
  jipipe repo is hardcoded from config) and expose "newest prerelease" and
  "newest full release" lookups for an arbitrary repo, returning the raw
  release (tag, assets with `browser_download_url`, published timestamp).
- **`GitLabSnapshotService.appendLauncherDownloads`** becomes flavor-aware,
  GitHub-first, with the existing GitLab tagged-package logic as fallback:
  - `STABLE` flavor: newest **full** release → pick `jipipe-launcher-stable-*`
    assets → fallback: GitLab tagged package (existing code path).
  - `VOLVOX` flavor: newest **prerelease** → newest **full** release →
    fallback: GitLab tagged package. (Volvox is the rolling product; until the
    first prerelease exists it keeps receiving the tagged-package launcher —
    exactly today's behavior. No family flip: every GitLab package and GitHub
    release contains *both* families' files, so the fallback serves
    volvox-family files from the newest tagged/stable build, matching the
    suffix matcher — same as today.)
- **"Newest" selection:** the newest full release is the highest `X.Y.IID` by
  semver among non-prereleases (ties broken by creation date), never raw API
  listing order; the newest prerelease analogously among prereleases.
- **Asset mapping** reuses `launcherName()` suffix matching — the CMS labels
  ("Launcher installer (Windows .exe)" …) are unchanged, so the launcher's
  label matching keeps working. `url` = GitHub `browser_download_url`;
  `sha256Url` = the `.sha256` sibling asset; `mirror_url` = GitLab
  package-file URL for stable releases (the GitLab package version matches).
  Rolling prereleases get **no** GitLab mirror (master keeps publishing
  `snapshot<IID>` packages there; translating that naming is not worth it —
  GitHub-only).
- `launcherVersion` = release tag (`X.Y.IID`).
- **Caching:** the launcher lookups run inside the already-`@Cacheable`
  channel methods (`latest_volvox_release` / `latest_stable_release`), so they
  inherit that caching; no separate launcher cache is needed (a plan
  resolution of the builder check — one lookup per flavor per cache TTL).
- **Tests:** unit tests for flavor resolution and both fallback chains
  (mocked `RestTemplate`, as the existing tests do).

### 4. Rollout / migration

1. Create the CI/CD variables (masked): `GH_TOKEN` (fine-grained PAT,
   Contents RW on the launcher repo), `VERSION_RECONCILE_TOKEN` (project
   access token, Developer role, `api` + `write_repository`, non-protected).
2. Merge the CI changes; create + protect the `stable` branch
   (maintainers-only merges) on GitLab.
3. First promotion MR `master` → `stable` labeled `semver::minor` →
   first stable release `2.3.<IID>` on GitHub (+ GitLab package mirror).
4. Deploy the CMS (GitHub-first, GitLab fallback — safe to deploy at any
   point; before step 3 the fallback simply keeps serving `2.2.0`).
5. Old GitLab tags sync to GitHub as plain tags without releases; the legacy
   `current` release stays untouched; the tag-era flow (`Cargo.toml` +
   packaging manual bumps, push tag) is retired and the README release
   section rewritten.

Verification steps (final-review recommendation):

- First master push after rollout produces a rolling prerelease `X.Y.IID`
  on GitHub; dry-run the reconciler once against a real MR with a
  deliberately stale base before trusting auto-bump (it is the one headline
  feature with no end-to-end evidence yet).
- First promotion produces the full release + GitLab tag + **exactly one**
  pipeline (the `workflow:` rules must have skipped the API-created tag
  pipeline — confirm no duplicate package files appear in the GitLab
  package). NOTE (learned on the first promotion, 2026-12-08): the
  API-created tag's pipeline carries `source=push`, not `api`, so the
  guard keys on the tag NAME (numeric semver `X.Y.IID` → never), not the
  source; the first promotion violated this and ran pipeline #60 (full
  duplicate rebuild + duplicate package files) before the fix.

## Operational notes

- The CMS's GitHub API traffic: one `/repos/…/releases` listing per channel
  per cache TTL (5 min), token-authenticated — comfortably inside rate limits.
- `gh` CLI availability in the CI base image: jipipe-3 uses `gh`; alternatively
  the GitHub REST API via curl is acceptable. Builder's call.
- GitLab "protected variables do not reach MR pipelines" is the reason
  `VERSION_RECONCILE_TOKEN` must stay non-protected (jipipe-3 lesson).

## What's left to the builder

- Exact reconciler implementation details (Cargo.toml version-line parsing,
  bot commit identity/message, exit-code contract) — follow jipipe-3's
  `release/reconcile.py`.
- `gh` vs raw REST for release creation; job naming; YAML factoring.
- Verify NSIS `-DAPPVERSION` precedence against the `!ifndef` guard with one
  local `makensis` run before relying on it.
- Whether AppImage embeds a version (wire it if so).
- CMS cache names and test scaffolding details.
