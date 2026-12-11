#!/bin/sh
# CAE project version update (POSIX sh - runs on Linux, macOS and git-bash).
#
# The project version scheme is calendar-versioned semver:
#
#     YYYY.M.D+build-<N>
#
# where M and D are NOT zero-padded (so the date part stays valid semver,
# e.g. 2026.6.5), and <N> is a monotonically increasing build number. The
# authoritative record lives in the VERSION file at the repo root.
#
# This script refreshes the version:
#
#   1. VERSION                      - full version (date + bumped build number)
#   2. Cargo.toml [workspace.package] - the date part (semver-valid, what
#                                      cargo reports and crates.io would take)
#   3. Cargo.lock                   - the three workspace member entries
#   4. plugins/opencode/package.json + package-lock.json - via `npm version`
#
# It is called by the packaging scripts (every build) and by the git
# pre-commit hook installed via scripts/install-hooks.sh / .ps1 (every
# check-in). Run it manually any time.
set -eu

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

# --- current build number (default 0 -> first update writes build-1) --------
n=0
if [ -f VERSION ]; then
    n="$(sed -n 's/.*+build-\([0-9][0-9]*\).*/\1/p' VERSION | head -1)"
    [ -n "$n" ] || n=0
fi
n=$((n + 1))

# --- UTC date, not zero-padded (valid semver) -------------------------------
y="$(date -u +%Y)"
m="$(date -u +%m | sed 's/^0//')"
d="$(date -u +%d | sed 's/^0//')"
date_part="$y.$m.$d"
new_version="$date_part+build-$n"

# --- 1. VERSION --------------------------------------------------------------
printf '%s\n' "$new_version" > VERSION

# --- 2. Cargo.toml [workspace.package] version = date part ------------------
sed '/\[workspace\.package\]/,/^\[/{s/^version = "[^"]*"/version = "'"$date_part"'"/}' \
    Cargo.toml > Cargo.toml.tmp && mv Cargo.toml.tmp Cargo.toml

# --- 3. Cargo.lock workspace member entries ----------------------------------
for member in cae-core cae-protocol cae-cli; do
    sed "/name = \"$member\"/{n;s/^version = \"[^\"]*\"/version = \"$date_part\"/}" \
        Cargo.lock > Cargo.lock.tmp && mv Cargo.lock.tmp Cargo.lock
done

# --- 4. plugin package.json + package-lock.json -------------------------------
(
    cd plugins/opencode
    npm version "$date_part" --no-git-tag-version --allow-same-version > /dev/null
)

echo "version: $new_version (date part $date_part written to Cargo.toml/Cargo.lock/plugin)"