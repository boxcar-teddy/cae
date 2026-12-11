#Requires -Version 5.1
<#
.SYNOPSIS
    Build a CAE release: version refresh, tests, package - SEMVER in every
    release file.

.DESCRIPTION
    One-command release build (Windows). It delegates to scripts/package.ps1
    (which refreshes the project version, optionally runs the test suites,
    builds the release binary and assembles dist/cae-<SEMVER>-<platform>/ +
    .zip + .sha256), then ENFORCES the SEMVER requirement on the finished
    release:

      1. the artifact name carries the full version (YYYY.M.D+build-<N>)
      2. the package contains VERSION and it matches the repo VERSION
      3. RELEASE-NOTES.txt carries the full version
      4. the packaged binary reports the date part of the version
         (cargo cannot carry build metadata in CARGO_PKG_VERSION)

    and prints a release summary.

    This script PREPARES, never publishes: no cargo publish, no npm publish,
    no git tag, no release creation, no push. Publication requires explicit
    project authorization (standing rule).

.PARAMETER SkipTests
    Skip the test suites (cargo test --workspace; plugin typecheck + npm
    test). Not recommended for a release.

.PARAMETER SkipBuild
    Reuse the existing target/release binary instead of rebuilding.

.EXAMPLE
    pwsh scripts/release.ps1
#>
[CmdletBinding()]
param(
    [switch]$SkipTests,
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

# --- build + package (refreshes the version; tests unless skipped) -----------
$pkgSplat = @{}
if (-not $SkipTests) { $pkgSplat["WithTests"] = $true }
if ($SkipBuild) { $pkgSplat["SkipBuild"] = $true }
& (Join-Path $PSScriptRoot "package.ps1") @pkgSplat

# --- the version this release was built at ------------------------------------
$VersionFull = (Get-Content "VERSION" -Raw).Trim()
$DatePart = $VersionFull.Split("+")[0]
$Platform = "windows-x86_64"
if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { $Platform = "windows-aarch64" }
$PkgDir = Join-Path "dist" "cae-$VersionFull-$Platform"
$Archive = "$PkgDir.zip"
if (-not (Test-Path $Archive)) { throw "release artifact not found: $Archive" }

# --- SEMVER enforcement: every release file must carry the version ------------
$problems = @()
if ((Split-Path $Archive -Leaf) -notlike "*$VersionFull*") {
    $problems += "artifact name does not contain the full version '$VersionFull'"
}
$pkgVersionFile = Join-Path $PkgDir "VERSION"
if (-not (Test-Path $pkgVersionFile)) {
    $problems += "VERSION file missing from the package"
} elseif ((Get-Content $pkgVersionFile -Raw).Trim() -ne $VersionFull) {
    $problems += "VERSION inside the package does not match '$VersionFull'"
}
$notesPath = Join-Path $PkgDir "RELEASE-NOTES.txt"
if (-not (Test-Path $notesPath)) {
    $problems += "RELEASE-NOTES.txt missing from the package"
} elseif (-not ((Get-Content $notesPath -Raw).Contains($VersionFull))) {
    $problems += "RELEASE-NOTES.txt does not contain '$VersionFull'"
}
$binPath = Join-Path $PkgDir "bin\cae.exe"
if (-not (Test-Path $binPath)) {
    $problems += "bin/cae.exe missing from the package"
} else {
    $binVersion = (& $binPath --version).Trim()
    if ($binVersion -ne "cae $DatePart") {
        $problems += "packaged binary reports '$binVersion', expected 'cae $DatePart'"
    }
}
if ($problems.Count -gt 0) {
    foreach ($p in $problems) { Write-Host "PROBLEM: $p" }
    throw "release SEMVER verification failed ($($problems.Count) problem(s))"
}

# --- summary --------------------------------------------------------------------
$Hash = (Get-FileHash $Archive -Algorithm SHA256).Hash.ToLower()
Write-Host ""
Write-Host "=== CAE release prepared (NOT published) ==="
Write-Host "version:  $VersionFull"
Write-Host "artifact: $Archive"
Write-Host "sha256:   $Hash"
Write-Host "verified: artifact name, VERSION file, RELEASE-NOTES.txt and the"
Write-Host "          packaged binary all carry the version"
Write-Host "Publication (publish/tag/push) requires explicit authorization -"
Write-Host "nothing was published by this script."