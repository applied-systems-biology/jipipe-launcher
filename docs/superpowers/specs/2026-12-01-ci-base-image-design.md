# CI base image for the Linux jobs — design (work item #7)

## Intent and why

Every Linux CI pipeline pays two avoidable taxes (`#7`):

1. `build:linux` apt-installs the GTK/WebKit dev stack from Debian mirrors on
   **every run** (hundreds of MB, minutes, and it breaks whenever the archive
   side shifts — jipipe-3 recorded repeated archive.ubuntu.com outages, the
   latest on 2026-11-30).
2. `package:linux` downloads **appimagetool from GitHub's unpinned
   `continuous` tag** on every run — a silent upstream change ships straight
   into the AppImage pipeline.

Goal: pre-bake everything the Linux jobs need into **one Docker image**, built
and pushed by CI itself, following the proven jipipe-3 pattern
(`jipipe_ci_base_image` + `ci/Dockerfile`, one base for everything, no job
installs packages at runtime).

## Goals

- `ci/Dockerfile` in this repo: `FROM rust:1.93-slim` (Debian 13 trixie) +
  the union of the former `before_script` package lists + **appimagetool
  baked in and pinned by SHA-256** (upstream ships only a rolling
  `continuous` build; the checksum pin makes upstream drift a deliberate
  bump).
- Image published to Docker Hub: `appsysbiohkijena/jipipe-launcher-ci-base:latest`
  (separate image from jipipe's `jipipe-ci-base` — different contents).
- `.gitlab-ci.yml`: `default: image:` = the base image; `build:linux`,
  `package:linux`, `publish:linux` drop their `image:`/`before_script`.
  Windows/macOS stay on their shell runners (shell executors ignore
  `image:`).
- `launcher_ci_base_image` job in stage `.pre`, mirroring
  `jipipe_ci_base_image`: `docker:24` + `docker:24-dind` over TCP
  (`DOCKER_HOST: tcp://docker:2375`, global `DOCKER_TLS_CERTDIR: ""`),
  builds + pushes when `ci/Dockerfile` changes on master; **manual with
  `allow_failure` on feature branches** (the Docker Hub token is protected
  and only visible on master).
- `packaging/build-appimage.sh` uses the baked `appimagetool` from `PATH`,
  keeping the download as fallback for local (non-CI) runs.

## Non-goals

- No changes to the Windows/macOS jobs or runners.
- No GitLab container-registry images (house pattern is Docker Hub).
- No scheduled security rebuilds — image rebuilds are deliberate
  (`ci/Dockerfile` changes); YAGNI until wanted.
- No apt mirror rewrite for Debian (`deb.debian.org` is CDN-backed, unlike
  the Ubuntu archive outages that forced jipipe-3's netcologne switch).

## Constraints

- CI variables (project-level, set by the owner): `DOCKER_HUB_USERNAME`,
  `DOCKER_HUB_TOKEN` — both **Protected + Masked**; token = Docker Hub
  personal access token with Read & Write on the image repo.
- Base image tag stays `rust:1.93-slim` — the exact tag `build:linux` runs
  today, so the toolchain does not move as a side effect.
- Package list verified present on trixie (libfuse2 survived the t64
  transition): libgtk-3-dev, libwebkit2gtk-4.1-dev,
  libayatana-appindicator3-dev, librsvg2-dev, ca-certificates, curl, fuse,
  libfuse2, file.
- appimagetool pin (2026-12-01): SHA-256
  `e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03`.

## Approaches considered

1. **One build image only** — leaves the unpinned GitHub download alive.
2. **Two images (build / package)** — rejected: the package job gains
   nothing that justifies maintaining two Dockerfiles; drift risk.
3. **One image for all Linux jobs** (chosen) — the jipipe-3 house pattern;
   the packaging job carries the rust toolchain unused, accepted there for
   the same uniformity.
