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
# This script updates shell startup files; it never publishes anything or
# modifies existing OpenCode configuration files.
#
# Usage:
#   ./install.sh [--install-dir DIR] [--skip-plugin] [--add-to-path]
#
#   --install-dir DIR   binary install directory (default: ~/.local/bin)
#   --skip-plugin       install only the cae binary
#   --add-to-path       retained for compatibility; PATH is updated by default
#                       (bash, zsh, fish and sh; restart the shell afterwards)
set -euo pipefail

PKG_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

INSTALL_DIR=""
SKIP_PLUGIN=0
while [ $# -gt 0 ]; do
    case "$1" in
        --install-dir) [ $# -ge 2 ] || { echo "--install-dir needs a directory" >&2; exit 2; }; INSTALL_DIR="$2"; shift 2 ;;
        --skip-plugin) SKIP_PLUGIN=1; shift ;;
        --add-to-path) shift ;;
        -h|--help)     sed -n '2,/^set -euo pipefail/{ /^set -euo pipefail/d; p; }' "${BASH_SOURCE[0]}"; exit 0 ;;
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
INSTALL_DIR="$(cd "$INSTALL_DIR" && pwd -P)"
cp "$BIN_SRC" "$INSTALL_DIR/cae"
chmod +x "$INSTALL_DIR/cae"
echo "binary:  $INSTALL_DIR/cae"
echo "verified: $("$INSTALL_DIR/cae" --version)"

# Persist the path even when it happens to be present in this process only.
case "$INSTALL_DIR" in
    *$'\n'*|*$'\r'*) echo "install directory must not contain a newline" >&2; exit 1 ;;
esac
escaped_dir="${INSTALL_DIR//\'/\'\\\'\'}"
entry="export PATH='$escaped_dir':\"\$PATH\""
write_path_entry() {
    local file="$1"
    mkdir -p "$(dirname "$file")"
    if [ ! -f "$file" ] || ! grep -Fxq -- "$entry" "$file"; then
        printf '\n# Added by the CAE installer\n%s\n' "$entry" >> "$file"
        echo "path:    added $INSTALL_DIR to $file"
    else
        echo "path:    $INSTALL_DIR already configured in $file"
    fi
}
case "${SHELL##*/}" in
    bash)
        write_path_entry "$HOME/.bashrc"
        if [ -f "$HOME/.bash_profile" ]; then
            write_path_entry "$HOME/.bash_profile"
        elif [ -f "$HOME/.bash_login" ]; then
            write_path_entry "$HOME/.bash_login"
        else
            write_path_entry "$HOME/.profile"
        fi ;;
    zsh) write_path_entry "${ZDOTDIR:-$HOME}/.zshrc" ;;
    fish)
        fish_dir="${INSTALL_DIR//\\/\\\\}"
        fish_dir="${fish_dir//\'/\\\'}"
        entry="set -gx PATH '$fish_dir' \$PATH"
        write_path_entry "${XDG_CONFIG_HOME:-$HOME/.config}/fish/config.fish" ;;
    sh|"") write_path_entry "$HOME/.profile" ;;
    *)
        echo "unsupported shell '${SHELL##*/}': add $INSTALL_DIR to its PATH configuration manually" >&2
        exit 1 ;;
esac
echo "         Restart your shell to use the updated PATH."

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
echo "  1. Restart your shell, and restart any running OpenCode server to load the plugin."
echo "  2. Open the project in OpenCode. Copy templates as needed without overwriting"
echo "     existing files, use /cae-init, adapt .cae/models.toml, and add tasks."
echo "  3. /cae-start   /   /cae-status   /   /cae-stop   /   /cae-halt"
echo "     Results appear in a form to dismiss; the cae CLI also works."
echo "  The plugin is idle in projects without a .cae/ directory."