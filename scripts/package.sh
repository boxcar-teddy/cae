#!/usr/bin/env bash
# Build and bundle CAE release artifacts (Linux / macOS).
#
# Produces dist/cae-<version>-<platform>/ plus a .tar.gz archive and SHA256
# checksum:
#   - bin/cae              the release controller/CLI binary
#   - opencode-plugin/     the OpenCode client plugin (source only;
#                          node_modules excluded - the installer runs
#                          npm install, per plugins/opencode/README.md)
#   - templates/           distributable project templates
#   - specification/       protocol / commands / states / client interface
#   - docs/                user guides and integration notes
#   - images/              README logo asset (the packaged README links it)
#   - scripts/README.md    packaging / versioning / installer docs
#   - install.ps1, install.sh  one-step installers (binary + GLOBAL plugin)
#   - README.md, VERSION, RELEASE-NOTES.txt
#
# This script PREPARES artifacts only. It never publishes: no cargo
# publish, no npm publish, no git tag, no release creation. Publication
# requires explicit project authorization.
#
# Usage:
#   scripts/package.sh [--skip-build] [--with-tests]
#
#   --skip-build   reuse the existing target/release binary
#   --with-tests   run cargo test --workspace + plugin typecheck/test first

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(dirname "$SCRIPT_DIR")"
cd "$REPO_ROOT"

SKIP_BUILD=0
WITH_TESTS=0
for arg in "$@"; do
    case "$arg" in
        --skip-build) SKIP_BUILD=1 ;;
        --with-tests) WITH_TESTS=1 ;;
        *) echo "unknown argument: $arg" >&2; exit 2 ;;
    esac
done

# --- refresh the project version (every build bumps the build number; the
# --- VERSION file at the repo root is the authoritative record) -------------
sh "$SCRIPT_DIR/update-version.sh"
VERSION_FULL="$(cat VERSION)"

# --- versions and identity ---------------------------------------------------
VERSION="$(sed -n '/\[workspace\.package\]/,/^\[/s/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)"
[ -n "$VERSION" ] || { echo "cannot read workspace version from Cargo.toml" >&2; exit 1; }
PLUGIN_VERSION="$(sed -n 's/.*"version": "\([^"]*\)".*/\1/p' plugins/opencode/package.json | head -1)"
COMMIT="$(git rev-parse --short HEAD 2>/dev/null || echo unknown)"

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

DIST="$REPO_ROOT/dist"
PKG="$DIST/cae-$VERSION_FULL-$PLATFORM"
ARCHIVE="$PKG.tar.gz"

echo "CAE $VERSION_FULL (plugin $PLUGIN_VERSION, commit $COMMIT) -> $PLATFORM"

# --- optional tests ------------------------------------------------------------
if [ "$WITH_TESTS" = "1" ]; then
    echo "== cargo test --workspace =="
    cargo test --workspace
    echo "== plugin typecheck + tests =="
    (cd plugins/opencode && npm run typecheck && npm test)
fi

# --- build ---------------------------------------------------------------------
if [ "$SKIP_BUILD" != "1" ]; then
    echo "== cargo build --release --locked =="
    cargo build --release --locked
fi
BIN="target/release/cae"
[ -f "$BIN" ] || { echo "release binary not found at $BIN - build first (drop --skip-build)" >&2; exit 1; }

# --- assemble the package ------------------------------------------------------
rm -rf "$PKG"
mkdir -p "$PKG/bin"
cp "$BIN" "$PKG/bin/cae"
chmod +x "$PKG/bin/cae"

mkdir -p "$PKG/opencode-plugin"
cp -R plugins/opencode/src plugins/opencode/tests "$PKG/opencode-plugin/"
for f in package.json package-lock.json tsconfig.json README.md; do
    [ -f "plugins/opencode/$f" ] && cp "plugins/opencode/$f" "$PKG/opencode-plugin/"
done

cp -R templates specification docs images "$PKG/"
mkdir -p "$PKG/scripts"
cp scripts/README.md "$PKG/scripts/"
cp README.md VERSION "$PKG/"
cp scripts/install.ps1 scripts/install.sh "$PKG/"
chmod +x "$PKG/install.sh" 2>/dev/null || true

BIN_HASH="$(sha256sum "$PKG/bin/cae" 2>/dev/null | cut -d' ' -f1 || shasum -a 256 "$PKG/bin/cae" | cut -d' ' -f1)"
BUILT_AT="$(date -u '+%Y-%m-%d %H:%M:%S UTC')"
cat > "$PKG/RELEASE-NOTES.txt" <<EOF
CAE $VERSION_FULL - $PLATFORM
Built:   $BUILT_AT
Commit:  $COMMIT
Plugin:  cae-opencode $PLUGIN_VERSION (source bundle; install.sh /
         install.ps1 install it GLOBALLY and run npm install for it)
Binary:  bin/cae
SHA256:  $BIN_HASH

STATUS: PREPARED, NOT PUBLISHED. No package, tag or release has been
created or published by this script; publication requires explicit
authorization.

Quick start (see README.md and docs/installation.md):
  1. Run the installer from this directory:
       ./install.sh        (chmod +x install.sh if needed)
     It installs the cae binary AND the OpenCode plugin GLOBALLY (the
     OpenCode config directory's plugins folder - active for every
     project), then runs npm install for the plugin. Options:
     --install-dir DIR, --skip-plugin (see --help).
  2. Restart your shell for PATH and any running OpenCode server for the plugin.
  3. Open the project in OpenCode. Copy templates/*.md as needed (do not
     overwrite existing project files), run /cae-init, adapt .cae/models.toml,
     and add unchecked work to TASKS.md (docs/opencode-integration.md).
  4. In the desired session: /cae-start, /cae-status, /cae-stop, /cae-halt.
     Other commands include /cae-models, /cae-switch <alias>,
     /cae-cancel-switch, /cae-clients, /cae-logs, and /cae-doctor.
     Results appear in a form to dismiss. The cae CLI is also available.
EOF

# --- archive + checksum ---------------------------------------------------------
rm -f "$ARCHIVE" "$ARCHIVE.sha256"
tar -czf "$ARCHIVE" -C "$DIST" "$(basename "$PKG")"
if command -v sha256sum >/dev/null 2>&1; then
    HASH="$(sha256sum "$ARCHIVE" | cut -d' ' -f1)"
else
    HASH="$(shasum -a 256 "$ARCHIVE" | cut -d' ' -f1)"
fi
echo "$HASH  $(basename "$ARCHIVE")" > "$ARCHIVE.sha256"

echo ""
echo "artifact: $ARCHIVE"
echo "sha256:   $HASH"
echo "NOT PUBLISHED - publication requires explicit authorization."