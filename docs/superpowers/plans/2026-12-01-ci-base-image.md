# CI base image implementation plan (work item #7)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One Docker base image for every Linux CI job, CI-built and pushed to Docker Hub, killing per-run apt installs and the unpinned appimagetool download.

**Architecture:** `ci/Dockerfile` (rust:1.93-slim + GTK/WebKit dev stack + checksum-pinned appimagetool) is built/pushed by a `.pre`-stage job when it changes on master; `.gitlab-ci.yml` sets it as the `default:` image and strips the Linux jobs' runtime installs. Pattern copied from jipipe-3's `jipipe_ci_base_image`.

**Tech Stack:** Docker (dind over TCP), GitLab CI, bash.

**Spec:** `docs/superpowers/specs/2026-12-01-ci-base-image-design.md`

## Global Constraints

- Image name verbatim: `appsysbiohkijena/jipipe-launcher-ci-base:latest`
- Base image verbatim: `FROM rust:1.93-slim` (Debian 13 trixie)
- appimagetool SHA-256 pin verbatim: `e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03`
- dind wiring verbatim: `DOCKER_HOST: tcp://docker:2375`, global `DOCKER_TLS_CERTDIR: ""`
- Windows/macOS job blocks must not change
- No new runtime package installs in any Linux job

## Review Focus

- Missing `DOCKER_HUB_*` vars on master → `docker login` fails with a clear auth error; expected: actionable failure (no silent skip). Verified by reading the job script; cannot be tested headlessly.
- appimagetool `continuous` checksum drift → image build fails at `sha256sum -c -`; expected: deliberate pin bump. Pinned by Task 1's build verification.
- Docker Hub anonymous pull rate limits on shared runners → expected: jobs pass as with jipipe-3; not engineered around (YAGNI, spec non-goal).
- `rust:1.93-slim` floating within 1.93 → apt layer must still resolve; pinned by Task 1's build (fresh pull) and by the job's rebuild-on-change.
- Shell-runner jobs (windows/macos) accidentally pulling the default image → expected: no effect on shell executors. Pinned by Task 2's diff check.

---

### Task 1: `ci/Dockerfile`

**Files:**
- Create: `ci/Dockerfile`

**Interfaces:**
- Consumes: nothing (leaf asset)
- Produces: image `appsysbiohkijena/jipipe-launcher-ci-base:latest` with `appimagetool` on `PATH` (used by Task 2's job and Task 3's script)

- [ ] **Step 1: Write the Dockerfile**

Header comments in the jipipe-3 house style (why + deliberate-bump note). `FROM rust:1.93-slim`; one `RUN` apt layer installing exactly the spec's package list with `--no-install-recommends`; one `RUN` downloading appimagetool to `/usr/local/bin` with the `sha256sum -c -` pin and `chmod +x`.

- [ ] **Step 2: Build the image locally**

Run: `docker build -t jipipe-launcher-ci-base:test -f ci/Dockerfile .`
Expected: success (base tag resolves on a fresh pull, apt layer resolves on trixie, checksum passes).

- [ ] **Step 3: Verify the baked tool runs**

Run: `docker run --rm -e APPIMAGE_EXTRACT_AND_RUN=1 jipipe-launcher-ci-base:test appimagetool --version`
Expected: prints a version line, no FUSE error.

- [ ] **Step 4: Commit**

```bash
git add ci/Dockerfile
git commit -m "Add CI base image Dockerfile (work item #7)"
```

### Task 2: wire the image into `.gitlab-ci.yml`

**Files:**
- Modify: `.gitlab-ci.yml` (variables block; after it a `default:` block + `launcher_ci_base_image` job; `build:linux` lines 12–14, `package:linux` lines 61–65, `publish:linux` lines 118–122)

**Interfaces:**
- Consumes: `ci/Dockerfile` from Task 1
- Produces: every Linux job running on `appsysbiohkijena/jipipe-launcher-ci-base:latest` with zero runtime package installs

- [ ] **Step 1: Edit `.gitlab-ci.yml`**

Add `DOCKER_TLS_CERTDIR: ""` to the global `variables:`; add the `default:` image block + `launcher_ci_base_image` job (script and `rules` copied from jipipe-3's `jipipe_ci_base_image`, image name swapped, same dind comments); delete `image:` + `before_script:` from `build:linux`, `package:linux`, `publish:linux`. Windows/macOS blocks untouched.

- [ ] **Step 2: Verify YAML + no runtime installs left**

Run: `python3 -c "import yaml; yaml.safe_load(open('.gitlab-ci.yml'))"`
Expected: silent success.
Run: `grep -n "apt-get\|apk add" .gitlab-ci.yml`
Expected: no matches.

- [ ] **Step 3: Verify windows/macos untouched**

Run: `git diff .gitlab-ci.yml`
Expected: diff touches only the variables block, the new blocks, and the three Linux jobs.

- [ ] **Step 4: Commit**

```bash
git add .gitlab-ci.yml
git commit -m "Run all Linux CI jobs on the base image (work item #7)"
```

### Task 3: `build-appimage.sh` uses the baked appimagetool

**Files:**
- Modify: `packaging/build-appimage.sh:21-33`

**Interfaces:**
- Consumes: `appimagetool` on `PATH` (Task 1's image)
- Produces: unchanged AppImage output; download only when `appimagetool` is absent from both `PATH` and the workspace (local runs)

- [ ] **Step 1: Edit the tool selection**

`APPIMAGETOOL=appimagetool` when `command -v` finds it; otherwise fall back to the existing download-into-workspace path and use `./appimagetool`. Keep `APPIMAGE_EXTRACT_AND_RUN=1` and `ARCH=x86_64` exports; invocation line becomes `"$APPIMAGETOOL" "$APPDIR" ...`.

- [ ] **Step 2: Verify syntax + PATH precedence**

Run: `bash -n packaging/build-appimage.sh`
Expected: silent.
Run with a stub on `PATH` printing `STUB` and an empty workdir; expect `STUB` and **no** `Downloading appimagetool` line. Re-run without the stub; expect the download branch message.

- [ ] **Step 3: Commit**

```bash
git add packaging/build-appimage.sh
git commit -m "Use the CI image's baked appimagetool in build-appimage.sh (work item #7)"
```
