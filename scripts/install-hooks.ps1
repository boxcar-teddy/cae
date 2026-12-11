# Installs the CAE git pre-commit hook, which refreshes the project version
# (VERSION + Cargo.toml + Cargo.lock + plugin package) on every check-in and
# stages the updated files into the commit.
#
# Git hooks are per-clone and are not transferred by clone/fetch - every
# working copy of the repo must run this once (install-hooks.ps1 on Windows,
# install-hooks.sh elsewhere). Escape hatch for a single commit:
# `git commit --no-verify` (not recommended - the check-in then skips the
# version refresh).

[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
if (-not (Test-Path (Join-Path $root ".git"))) { throw "not a git repository: $root" }

$hook = Join-Path $root ".git\hooks\pre-commit"
$content = @'
#!/bin/sh
# CAE: refresh the project version on every check-in (see scripts/README.md).
# Installed by scripts/install-hooks.ps1 / scripts/install-hooks.sh.
set -e
root="$(git rev-parse --show-toplevel)"
sh "$root/scripts/update-version.sh"
git add VERSION Cargo.toml Cargo.lock plugins/opencode/package.json plugins/opencode/package-lock.json
'@

$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($hook, (($content -replace "`r`n", "`n") + "`n"), $utf8NoBom)
Write-Host "installed pre-commit hook: $hook"