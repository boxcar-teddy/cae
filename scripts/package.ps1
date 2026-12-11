#Requires -Version 5.1
<#
.SYNOPSIS
    Build and bundle CAE release artifacts (Windows).

.DESCRIPTION
    Produces dist/cae-<version>-<platform>/ plus a .zip archive and SHA256
    checksum:
      - bin/cae.exe            the release controller/CLI binary
      - opencode-plugin/       the OpenCode client plugin (source only;
                               node_modules excluded - the installer runs
                               npm install, per plugins/opencode/README.md)
      - templates/             distributable project templates
      - specification/         protocol / commands / states / client interface
      - docs/                  user guides and integration notes
      - images/                README logo asset (the packaged README
                               links it - keeping the README intact)
      - scripts/README.md      packaging / versioning / installer docs
      - install.ps1, install.sh  one-step installers: cae binary + the
                               OpenCode plugin installed GLOBALLY (the
                               OpenCode config directory's plugins folder)
      - README.md, VERSION, RELEASE-NOTES.txt

    This script PREPARES artifacts only. It never publishes: no cargo
    publish, no npm publish, no git tag, no release creation. Publication
    requires explicit project authorization.

.PARAMETER SkipBuild
    Reuse the existing target/release binary instead of rebuilding.

.PARAMETER WithTests
    Run the test suites first (cargo test --workspace; plugin typecheck +
    npm test). Recommended before packaging.

.EXAMPLE
    pwsh scripts/package.ps1 -WithTests
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [switch]$WithTests
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

# --- refresh the project version (every build bumps the build number; the
# --- VERSION file at the repo root is the authoritative record) -------------
& (Join-Path $PSScriptRoot "update-version.ps1")
$VersionFull = (Get-Content "VERSION" -Raw).Trim()

# --- versions and identity -------------------------------------------------
$cargoToml = Get-Content "Cargo.toml" -Raw
if ($cargoToml -match '(?s)\[workspace\.package\].*?version\s*=\s*"([^"]+)"') {
    $Version = $Matches[1]
} else {
    throw "cannot read workspace version from Cargo.toml"
}
$PluginVersion = (Get-Content "plugins/opencode/package.json" -Raw | ConvertFrom-Json).version
$Commit = "unknown"
try { $Commit = (git rev-parse --short HEAD).Trim() } catch { }
$Platform = "windows-x86_64"
if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { $Platform = "windows-aarch64" }

$DistDir = Join-Path $RepoRoot "dist"
$PkgDir = Join-Path $DistDir "cae-$VersionFull-$Platform"
$Archive = "$PkgDir.zip"

Write-Host "CAE $VersionFull (plugin $PluginVersion, commit $Commit) -> $Platform"

# --- optional tests ----------------------------------------------------------
if ($WithTests) {
    Write-Host "== cargo test --workspace =="
    cargo test --workspace
    if ($LASTEXITCODE -ne 0) { throw "workspace tests failed" }
    Write-Host "== plugin typecheck + tests =="
    Push-Location "plugins/opencode"
    try {
        npm run typecheck
        if ($LASTEXITCODE -ne 0) { throw "plugin typecheck failed" }
        npm test
        if ($LASTEXITCODE -ne 0) { throw "plugin tests failed" }
    } finally { Pop-Location }
}

# --- build -------------------------------------------------------------------
if (-not $SkipBuild) {
    Write-Host "== cargo build --release --locked =="
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw "release build failed" }
}
$Bin = "target/release/cae.exe"
if (-not (Test-Path $Bin)) {
    throw "release binary not found at $Bin - build first (drop -SkipBuild)"
}

# --- assemble the package ----------------------------------------------------
if (Test-Path $PkgDir) { Remove-Item $PkgDir -Recurse -Force }
New-Item -ItemType Directory -Path $PkgDir | Out-Null

New-Item -ItemType Directory -Path (Join-Path $PkgDir "bin") | Out-Null
Copy-Item $Bin (Join-Path $PkgDir "bin\cae.exe")

$PlugDest = Join-Path $PkgDir "opencode-plugin"
New-Item -ItemType Directory -Path $PlugDest | Out-Null
Copy-Item "plugins/opencode/src" $PlugDest -Recurse
Copy-Item "plugins/opencode/tests" $PlugDest -Recurse
foreach ($f in @("package.json", "package-lock.json", "tsconfig.json", "README.md")) {
    if (Test-Path (Join-Path "plugins/opencode" $f)) {
        Copy-Item (Join-Path "plugins/opencode" $f) $PlugDest
    }
}

Copy-Item "templates" $PkgDir -Recurse
Copy-Item "specification" $PkgDir -Recurse
Copy-Item "docs" $PkgDir -Recurse
Copy-Item "images" $PkgDir -Recurse
New-Item -ItemType Directory -Path (Join-Path $PkgDir "scripts") | Out-Null
Copy-Item "scripts\README.md" (Join-Path $PkgDir "scripts")
Copy-Item "README.md" $PkgDir
Copy-Item "VERSION" $PkgDir
Copy-Item "scripts\install.ps1" $PkgDir
Copy-Item "scripts\install.sh" $PkgDir

$BinHash = (Get-FileHash (Join-Path $PkgDir "bin\cae.exe") -Algorithm SHA256).Hash.ToLower()
$Notes = @"
CAE $VersionFull - $Platform
Built:   $(Get-Date -Format "yyyy-MM-dd HH:mm:ss zzz")
Commit:  $Commit
Plugin:  cae-opencode $PluginVersion (source bundle; install.ps1 /
         install.sh install it GLOBALLY and run npm install for it)
Binary:  bin/cae.exe
SHA256:  $BinHash

STATUS: PREPARED, NOT PUBLISHED. No package, tag or release has been
created or published by this script; publication requires explicit
authorization.

Quick start (see README.md and docs/installation.md):
  1. Run the installer from this directory:
       powershell -ExecutionPolicy Bypass -File install.ps1
     It installs the cae binary AND the OpenCode plugin GLOBALLY (the
     OpenCode config directory's plugins folder - active for every
     project), then runs npm install for the plugin. Options:
     -InstallDir DIR, -SkipPlugin (see the script header).
  2. Restart your shell for PATH and any running OpenCode server for the plugin.
  3. Open the project in OpenCode. Copy templates/*.md as needed (do not
     overwrite existing project files), run /cae-init, adapt .cae/models.toml,
     and add unchecked work to TASKS.md (docs/opencode-integration.md).
  4. In the desired session: /cae-start, /cae-status, /cae-stop, /cae-halt.
     Other commands include /cae-models, /cae-switch <alias>,
     /cae-cancel-switch, /cae-clients, /cae-logs, and /cae-doctor.
     Results appear in a form to dismiss. The cae CLI is also available.
"@
Set-Content -Path (Join-Path $PkgDir "RELEASE-NOTES.txt") -Value $Notes -Encoding UTF8

# --- archive + checksum ------------------------------------------------------
if (Test-Path $Archive) { Remove-Item $Archive -Force }
if (Test-Path "$Archive.sha256") { Remove-Item "$Archive.sha256" -Force }
Compress-Archive -Path (Join-Path $PkgDir "*") -DestinationPath $Archive
$Hash = (Get-FileHash $Archive -Algorithm SHA256).Hash.ToLower()
Set-Content -Path "$Archive.sha256" -Value "$Hash  $(Split-Path -Leaf $Archive)" -Encoding UTF8

Write-Host ""
Write-Host "artifact: $Archive"
Write-Host "sha256:   $Hash"
Write-Host "NOT PUBLISHED - publication requires explicit authorization."