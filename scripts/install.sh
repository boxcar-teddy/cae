#!/usr/bin/env bash
# Install CAE from a release package: the cae binary and the OpenCode plugin.
#
# Run this from an unpacked release package (it installs the files that sit
# next to this script):
#
#   * copies bin/cae to an install directory (default: ~/.local/bin)
#   * installs the OpenCode plugin (opencode-plugin/ in the package)
#     GLOBALLY - into the OpenCode config directory's plugins folder
#     (~/.config/opencode/plugins/cae; $XDG_CONFIG_HOME honored when set)
#     - so it is active for EVERY project - and runs npm install there
#     (needs Node.js >= 20 and npm on PATH)
#
# CAE is intentionally installed globally only: one install, every project.
# The plugin is idle in projects without a .cae/ directory (the controller
# stays per-project). After installing, restart any running OpenCode server
# so it loads the plugin.
#
# This script only adds files to your machine; it never publishes anything
# and never modifies existing OpenCode configuration files (it only adds the
# plugin directory).
#
# Usage:
#   ./install.sh [--install-dir DIR] [--skip-plugin] [--add-to-path]
#
#   --install-dir DIR   binary install directory (default: ~/.local/bin)
#   --skip-plugin       install only the cae binary
#   --add-to-path       add the install directory to PATH via ~/.profile
#                       (off by default - otherwise instructions are printed)
set -euo pipefail

PKG_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

INSTALL_DIR=""
SKIP_PLUGIN=0
ADD_TO_PATH=0
while [ $# -gt 0 ]; do
    case "$1" in
        --install-dir) [ $# -ge 2 ] || { echo "--install-dir needs a directory" >&2; exit 2; }; INSTALL_DIR="$2"; shift 2 ;;
        --skip-plugin) SKIP_PLUGIN=1; shift ;;
        --add-to-path) ADD_TO_PATH=1; shift ;;
        -h|--help)     sed -n '2,31p' "${BASH_SOURCE[0]}"; exit 0 ;;
        *)             echo "unknown argument: $1 (see --help)" >&2; exit 2 ;;
    esac
done

BIN_SRC="$PKG_ROOT/bin/cae"
[ -f "$BIN_SRC" ] || {
    echo "bin/cae not found next to install.sh - run this script from an unpacked release package" >&2
    exit 1
}
chmod +x "$BIN_SRC" 2>/dev/null || true
VERSION="$("$BIN_SRC" --version)"
echo "Installing CAE ($VERSION) from $PKG_ROOT"

# --- binary ---------------------------------------------------------------------
[ -n "$INSTALL_DIR" ] || INSTALL_DIR="$HOME/.local/bin"
mkdir -p "$INSTALL_DIR"
cp "$BIN_SRC" "$INSTALL_DIR/cae"
chmod +x "$INSTALL_DIR/cae"
echo "binary:  $INSTALL_DIR/cae"
echo "verified: $("$INSTALL_DIR/cae" --version)"

case ":$PATH:" in
    *":$INSTALL_DIR:"*)
        echo "path:    $INSTALL_DIR is on PATH" ;;
    *)
        if [ "$ADD_TO_PATH" = "1" ]; then
            if ! grep -Fq "$INSTALL_DIR" "$HOME/.profile" 2>/dev/null; then
                printf '\n# Added by the CAE installer\nexport PATH="%s:$PATH"\n' "$INSTALL_DIR" >> "$HOME/.profile"
                echo "path:    added to ~/.profile (applies to new shells)"
            else
                echo "path:    $INSTALL_DIR already referenced in ~/.profile"
            fi
        else
            echo "note:    $INSTALL_DIR is not on your PATH - add it (or re-run with --add-to-path)"
            echo "         or invoke the binary by full path."
        fi ;;
esac

# --- OpenCode plugin (GLOBAL - one install, every project) ---------------------------
if [ "$SKIP_PLUGIN" != "1" ]; then
    PLUG_SRC="$PKG_ROOT/opencode-plugin"
    [ -d "$PLUG_SRC" ] || { echo "opencode-plugin/ not found next to install.sh" >&2; exit 1; }

    command -v node >/dev/null 2>&1 || {
        echo "node not found on PATH - install Node.js >= 20 (https://nodejs.org), or re-run with --skip-plugin" >&2
        exit 1
    }
    NODE_VERSION="$(node --version)"
    NODE_MAJOR="$(printf '%s' "$NODE_VERSION" | sed 's/^v\([0-9]*\).*/\1/')"
    [ "$NODE_MAJOR" -ge 20 ] 2>/dev/null || {
        echo "Node.js >= 20 required for the plugin (found $NODE_VERSION)" >&2
        exit 1
    }
    command -v npm >/dev/null 2>&1 || {
        echo "npm not found on PATH - install it (ships with Node.js), or re-run with --skip-plugin" >&2
        exit 1
    }

    CFG_ROOT="${XDG_CONFIG_HOME:-$HOME/.config}"
    PLUG_DST="$CFG_ROOT/opencode/plugins/cae"
    echo "plugin:  $PLUG_DST (global - every project)"
    if [ -d "$PLUG_DST" ]; then
        echo "         replacing the existing installation"
        rm -rf "$PLUG_DST"
    fi
    mkdir -p "$(dirname "$PLUG_DST")"
    cp -R "$PLUG_SRC" "$PLUG_DST"
    (cd "$PLUG_DST" && npm install --no-audit --no-fund > /dev/null)
    echo "         npm install done"
fi

# --- next steps ------------------------------------------------------------------------------
echo ""
echo "Done. Next steps:"
echo "  1. Restart any running OpenCode server so it loads the plugin."
echo "  2. In a CAE project: copy the package's templates/*.md to the project root,"
echo "     then run: cae init   (adapt .cae/models.toml - see docs/models.md)"
echo "  3. cae start   /   cae status   /   cae stop   /   cae halt"
echo "  The plugin is idle in projects without a .cae/ directory."