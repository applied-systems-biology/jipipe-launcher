# JIPipe Launcher CI base image - one base for every Linux CI job
# (build:linux, package:linux, publish:linux).
#
# Built and pushed by the `launcher_ci_base_image` job in .gitlab-ci.yml when
# this file changes on master (manual on feature branches), so no job
# installs packages at runtime. Modeled after jipipe's ci/Dockerfile
# (one base for everything CI).
#
# When changing this file, bump anything version-pinned below deliberately:
# the appimagetool and gh downloads are pinned by SHA-256 checksum because
# a silent upstream change must not enter the image unnoticed (appimagetool
# upstream publishes only a rolling "continuous" build).

FROM rust:1.93-slim

# Union of the package lists of the former job-specific before_scripts
# (build:linux: the GTK/WebKit dev stack; package:linux: curl/fuse/file).
# git: the sync_github_repo job pushes branches and tags from inside the
# container (the runner's own git only does the checkout).
# rust:1.93-slim is Debian 13 (trixie); libfuse2 still exists there.
# deb.debian.org is CDN-backed, so no apt mirror rewrite is needed (unlike
# jipipe's Ubuntu-based image - see the archive.ubuntu.com outage notes
# there).
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev \
        librsvg2-dev ca-certificates curl fuse libfuse2 file \
        git \
    && rm -rf /var/lib/apt/lists/*

# appimagetool for the AppImage packaging (packaging/build-appimage.sh).
# Runs with APPIMAGE_EXTRACT_AND_RUN=1, so no FUSE is needed at runtime.
# Pinned by checksum: upstream ships only a rolling "continuous" build.
RUN curl -fsSL -o /usr/local/bin/appimagetool \
        https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage \
    && echo "e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03  /usr/local/bin/appimagetool" \
        | sha256sum -c - \
    && chmod +x /usr/local/bin/appimagetool

# gh CLI for the publish_github_* jobs (release creation, asset upload and
# verification, the release-list ordering guard). Pinned by checksum like
# appimagetool above.
RUN curl -fsSL -o /tmp/gh.tgz \
        https://github.com/cli/cli/releases/download/v2.106.1/gh_2.106.1_linux_amd64.tar.gz \
    && echo "1bbab1a7006c882dcfb729ea48dd592958b0a681b38da26692018f941955266d  /tmp/gh.tgz" \
        | sha256sum -c - \
    && tar xzf /tmp/gh.tgz -C /usr/local --strip 1 \
    && rm -f /tmp/gh.tgz
