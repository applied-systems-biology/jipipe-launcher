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
