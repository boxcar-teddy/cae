#!/bin/sh
# Installs the CAE git pre-commit hook, which refreshes the project version
# (VERSION + Cargo.toml + Cargo.lock + plugin package) on every check-in and
# stages the updated files into the commit.
#
# Git hooks are per-clone and are not transferred by clone/fetch - every
# working copy of the repo must run this once (install-hooks.sh on Linux/macOS,
# install-hooks.ps1 on Windows). Escape hatch for a single commit:
# `git commit --no-verify` (not recommended - the check-in then skips the
# version refresh).
set -eu

root="$(cd "$(dirname "$0")/.." && pwd)"
[ -d "$root/.git" ] || { echo "not a git repository: $root" >&2; exit 1; }

cat > "$root/.git/hooks/pre-commit" <<'EOF'
#!/bin/sh
# CAE: refresh the project version on every check-in (see scripts/README.md).
# Installed by scripts/install-hooks.ps1 / scripts/install-hooks.sh.
set -e
root="$(git rev-parse --show-toplevel)"
sh "$root/scripts/update-version.sh"
git add VERSION Cargo.toml Cargo.lock plugins/opencode/package.json plugins/opencode/package-lock.json
EOF
chmod +x "$root/.git/hooks/pre-commit"
echo "installed pre-commit hook: $root/.git/hooks/pre-commit"