# CAE project version update.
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
# pre-commit hook installed via scripts/install-hooks.ps1 / .sh (every
# check-in). Run it manually any time.

[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

# --- current build number (default 0 -> first update writes build-1) --------
$n = 0
$versionFile = Join-Path $root "VERSION"
if (Test-Path $versionFile) {
    $current = (Get-Content $versionFile -Raw).Trim()
    if ($current -match '\+build-(\d+)') { $n = [int]$Matches[1] }
}
$n += 1

# --- UTC date, not zero-padded (valid semver) -------------------------------
$culture = [System.Globalization.CultureInfo]::InvariantCulture
$datePart = (Get-Date).ToUniversalTime().ToString("yyyy.M.d", $culture)
$newVersion = "$datePart+build-$n"

# --- 1. VERSION (LF, no BOM) ------------------------------------------------
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($versionFile, "$newVersion`n", $utf8NoBom)

# --- 2. Cargo.toml [workspace.package] version = date part ------------------
$cargoPath = Join-Path $root "Cargo.toml"
$cargo = [System.IO.File]::ReadAllText($cargoPath)
$cargoPattern = '(?s)(\[workspace\.package\][^\[]*?version = )"[^"]*"'
$cargoMatches = [regex]::Matches($cargo, $cargoPattern)
if ($cargoMatches.Count -ne 1) {
    throw "Cargo.toml: expected exactly one [workspace.package] version line, found $($cargoMatches.Count)"
}
$newCargo = [regex]::Replace($cargo, $cargoPattern, {
    param($m) $m.Groups[1].Value + '"' + $datePart + '"'
})
if ($newCargo -notmatch '(?m)^version = "\d{4}\.\d{1,2}\.\d{1,2}"\r?$') {
    throw "Cargo.toml: version line does not look like a clean semver date after update"
}
[System.IO.File]::WriteAllText($cargoPath, $newCargo, $utf8NoBom)

# --- 3. Cargo.lock workspace member entries ---------------------------------
$lockPath = Join-Path $root "Cargo.lock"
$lock = [System.IO.File]::ReadAllText($lockPath)
foreach ($member in @("cae-core", "cae-protocol", "cae-cli")) {
    $pattern = '(name = "' + $member + '"\r?\n)version = "[^"]+"'
    $lock = [regex]::Replace($lock, $pattern, {
        param($m) $m.Groups[1].Value + 'version = "' + $datePart + '"'
    })
}
[System.IO.File]::WriteAllText($lockPath, $lock, $utf8NoBom)

# --- 4. plugin package.json + package-lock.json -----------------------------
Push-Location (Join-Path $root "plugins\opencode")
try {
    npm version $datePart --no-git-tag-version --allow-same-version | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "npm version failed (exit $LASTEXITCODE)" }
}
finally { Pop-Location }

Write-Host "version: $newVersion (date part $datePart written to Cargo.toml/Cargo.lock/plugin)"