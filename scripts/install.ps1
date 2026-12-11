#Requires -Version 5.1
<#
.SYNOPSIS
    Install CAE from a release package: the cae binary and the OpenCode plugin.

.DESCRIPTION
    Run this from an unpacked release package (it installs the files that sit
    next to this script):

      * copies bin/cae.exe to an install directory (default:
        %LOCALAPPDATA%\cae\bin)
      * installs the OpenCode plugin (opencode-plugin/ in the package)
        GLOBALLY - into the OpenCode config directory's plugins folder
        (~/.config/opencode/plugins/cae on Windows; $XDG_CONFIG_HOME is
        honored when set) - so it is active for EVERY project, and runs
        npm install there (needs Node.js >= 20 and npm on PATH)

    CAE is intentionally installed globally only: one install, every
    project. The plugin is idle in projects without a .cae/ directory (the
    controller stays per-project). After installing, restart any running
    OpenCode server so it loads the plugin.

    This script only adds files to your machine; it never publishes anything
    and never modifies existing OpenCode configuration files (it only adds
    the plugin directory).

.PARAMETER InstallDir
    Binary install directory (default: $env:LOCALAPPDATA\cae\bin).

.PARAMETER SkipPlugin
    Install only the cae binary.

.PARAMETER AddToPath
    Add the binary install directory to the user PATH (persists across
    shells; off by default - otherwise instructions are printed instead).

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File install.ps1
    powershell -ExecutionPolicy Bypass -File install.ps1 -SkipPlugin
#>
[CmdletBinding()]
param(
    [string]$InstallDir,
    [switch]$SkipPlugin,
    [switch]$AddToPath
)

$ErrorActionPreference = "Stop"
$PkgRoot = $PSScriptRoot
$BinSrc = Join-Path $PkgRoot "bin\cae.exe"
if (-not (Test-Path $BinSrc)) {
    throw "bin\cae.exe not found next to install.ps1 - run this script from an unpacked release package"
}
$Version = (& $BinSrc --version).Trim()
Write-Host "Installing CAE ($Version) from $PkgRoot"

# --- binary -------------------------------------------------------------------
if (-not $InstallDir) { $InstallDir = Join-Path $env:LOCALAPPDATA "cae\bin" }
New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
$BinDst = Join-Path $InstallDir "cae.exe"
Copy-Item $BinSrc $BinDst -Force
Write-Host "binary:  $BinDst"
Write-Host "verified: $((& $BinDst --version).Trim())"

# --- PATH guidance -------------------------------------------------------------
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
$userParts = @($userPath -split ";" | Where-Object { $_ })
if ($AddToPath) {
    if ($userParts -notcontains $InstallDir) {
        [Environment]::SetEnvironmentVariable("Path", (($userParts + $InstallDir) -join ";"), "User")
        Write-Host "path:    added $InstallDir to the user PATH (applies to new shells)"
    } else {
        Write-Host "path:    $InstallDir already present in the user PATH"
    }
} elseif (($userParts -contains $InstallDir) -or (@($env:Path -split ";") -contains $InstallDir)) {
    Write-Host "path:    $InstallDir is on PATH"
} else {
    Write-Host "note:    $InstallDir is not on your PATH - add it (or re-run with -AddToPath)"
    Write-Host "         or invoke the binary by full path."
}

# --- OpenCode plugin (GLOBAL - one install, every project) -----------------------
if (-not $SkipPlugin) {
    $PlugSrc = Join-Path $PkgRoot "opencode-plugin"
    if (-not (Test-Path $PlugSrc)) { throw "opencode-plugin\ not found next to install.ps1" }

    if (-not (Get-Command node -ErrorAction SilentlyContinue)) {
        throw "node not found on PATH - install Node.js >= 20 (https://nodejs.org), or re-run with -SkipPlugin"
    }
    $nodeVersion = (node --version).Trim()
    $nodeMajor = [int]($nodeVersion -replace "^v(\d+).*", '$1')
    if ($nodeMajor -lt 20) { throw "Node.js >= 20 required for the plugin (found $nodeVersion)" }
    if (-not (Get-Command npm -ErrorAction SilentlyContinue)) {
        throw "npm not found on PATH - install it (ships with Node.js), or re-run with -SkipPlugin"
    }

    $cfgRoot = if ($env:XDG_CONFIG_HOME) { $env:XDG_CONFIG_HOME } else { Join-Path $env:USERPROFILE ".config" }
    $PlugDst = Join-Path (Join-Path $cfgRoot "opencode\plugins") "cae"
    Write-Host "plugin:  $PlugDst (global - every project)"
    if (Test-Path $PlugDst) {
        Write-Host "         replacing the existing installation"
        try {
            Remove-Item $PlugDst -Recurse -Force -ErrorAction Stop
        } catch {
            cmd /c "rd /s /q `"$PlugDst`"" 2>$null | Out-Null
            if (Test-Path $PlugDst) { throw "could not replace the existing plugin directory: $PlugDst" }
        }
    }
    New-Item -ItemType Directory -Path (Split-Path $PlugDst -Parent) -Force | Out-Null
    Copy-Item $PlugSrc $PlugDst -Recurse
    Push-Location $PlugDst
    try {
        npm install --no-audit --no-fund 2>&1 | Select-Object -Last 1
        if ($LASTEXITCODE -ne 0) { throw "npm install failed in $PlugDst" }
    } finally { Pop-Location }
    Write-Host "         npm install done"
}

# --- next steps ------------------------------------------------------------------
Write-Host ""
Write-Host "Done. Next steps:"
Write-Host "  1. Restart any running OpenCode server so it loads the plugin."
Write-Host "  2. In a CAE project: copy the package's templates\*.md to the project root,"
Write-Host "     then run: cae init   (adapt .cae\models.toml - see docs\models.md)"
Write-Host "  3. cae start   /   cae status   /   cae stop   /   cae halt"
Write-Host "  The plugin is idle in projects without a .cae\ directory."