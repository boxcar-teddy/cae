#!/usr/bin/env bash
# Build a CAE release: version refresh, tests, package - SEMVER in every
# release file.
#
# One-command release build (Linux / macOS). It delegates to
# scripts/package.sh (which refreshes the project version, optionally runs
# the test suites, builds the release binary and assembles
# dist/cae-<SEMVER>-<platform>/ + .tar.gz + .sha256), then ENFORCES the
# SEMVER requirement on the finished release:
#
#   1. the artifact name carries the full version (YYYY.M.D+build-<N>)
#   2. the package contains VERSION and it matches the repo VERSION
#   3. RELEASE-NOTES.txt carries the full version
#   4. the packaged binary reports the date part of the version
#      (cargo cannot carry build metadata in CARGO_PKG_VERSION)
#
# and prints a release summary.
#
# This script PREPARES, never publishes: no cargo publish, no npm publish,
# no git tag, no release creation, no push. Publication requires explicit
# project authorization (standing rule).
#
# Usage:
#   scripts/release.sh [--skip-tests] [--skip-build]
#
#   --skip-tests   skip cargo test --workspace + plugin typecheck/test
#                  (not recommended for a release)
#   --skip-build   reuse the existing target/release binary
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(dirname "$SCRIPT_DIR")"
cd "$REPO_ROOT"

SKIP_TESTS=0
SKIP_BUILD=0
for arg in "$@"; do
    case "$arg" in
        --skip-tests) SKIP_TESTS=1 ;;
        --skip-build) SKIP_BUILD=1 ;;
        *) echo "unknown argument: $arg" >&2; exit 2 ;;
    esac
done

# --- build + package (refreshes the version; tests unless skipped) -----------
pkg_args=()
if [ "$SKIP_TESTS" != "1" ]; then pkg_args+=(--with-tests); fi
if [ "$SKIP_BUILD" = "1" ]; then pkg_args+=(--skip-build); fi
bash "$SCRIPT_DIR/package.sh" ${pkg_args+"${pkg_args[@]}"}

# --- the version this release was built at ------------------------------------
VERSION_FULL="$(cat VERSION)"
DATE_PART="${VERSION_FULL%%+*}"
OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
case "$OS" in
    linux)  OS=linux ;;
    darwin) OS=macos ;;
    *)      echo "unsupported OS: $OS" >&2; exit 1 ;;
esac
ARCH="$(uname -m)"
case "$ARCH" in
    x86_64)          ARCH=x86_64 ;;
    aarch64|arm64)   ARCH=aarch64 ;;
    *)               echo "unsupported arch: $ARCH" >&2; exit 1 ;;
esac
PLATFORM="$OS-$ARCH"
PKG="dist/cae-$VERSION_FULL-$PLATFORM"
ARCHIVE="$PKG.tar.gz"
[ -f "$ARCHIVE" ] || { echo "release artifact not found: $ARCHIVE" >&2; exit 1; }

# --- SEMVER enforcement: every release file must carry the version ------------
problems=0
note_problem() { echo "PROBLEM: $1" >&2; problems=$((problems + 1)); }

case "$(basename "$ARCHIVE")" in
    *"$VERSION_FULL"*) ;;
    *) note_problem "artifact name does not contain the full version '$VERSION_FULL'" ;;
esac

if [ ! -f "$PKG/VERSION" ]; then
    note_problem "VERSION file missing from the package"
elif [ "$(cat "$PKG/VERSION")" != "$VERSION_FULL" ]; then
    note_problem "VERSION inside the package does not match '$VERSION_FULL'"
fi

if [ ! -f "$PKG/RELEASE-NOTES.txt" ]; then
    note_problem "RELEASE-NOTES.txt missing from the package"
elif ! grep -qF "$VERSION_FULL" "$PKG/RELEASE-NOTES.txt"; then
    note_problem "RELEASE-NOTES.txt does not contain '$VERSION_FULL'"
fi

if [ ! -x "$PKG/bin/cae" ]; then
    note_problem "bin/cae missing from the package"
else
    bin_version="$("$PKG/bin/cae" --version)"
    if [ "$bin_version" != "cae $DATE_PART" ]; then
        note_problem "packaged binary reports '$bin_version', expected 'cae $DATE_PART'"
    fi
fi

if [ "$problems" -gt 0 ]; then
    echo "release SEMVER verification failed ($problems problem(s))" >&2
    exit 1
fi

# --- summary --------------------------------------------------------------------
if command -v sha256sum >/dev/null 2>&1; then
    HASH="$(sha256sum "$ARCHIVE" | cut -d' ' -f1)"
else
    HASH="$(shasum -a 256 "$ARCHIVE" | cut -d' ' -f1)"
fi
echo ""
echo "=== CAE release prepared (NOT published) ==="
echo "version:  $VERSION_FULL"
echo "artifact: $ARCHIVE"
echo "sha256:   $HASH"
echo "verified: artifact name, VERSION file, RELEASE-NOTES.txt and the"
echo "          packaged binary all carry the version"
echo "Publication (publish/tag/push) requires explicit authorization -"
echo "nothing was published by this script."