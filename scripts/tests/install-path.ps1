param(
    [string]$Binary = (Join-Path $PSScriptRoot "..\..\target\release\cae.exe")
)

$ErrorActionPreference = "Stop"
if (-not (Test-Path -LiteralPath $Binary)) {
    throw "Build the release binary or pass -Binary before running this test."
}

Add-Type @"
public static class CaeTestEnvironment {
    public static string UserPath = @"C:\existing";
    public static string GetEnvironmentVariable(string name, string target) {
        return UserPath;
    }
    public static void SetEnvironmentVariable(string name, string value, string target) {
        UserPath = value;
    }
}
"@

$temp = Join-Path ([System.IO.Path]::GetTempPath()) ("cae-install-test-" + [guid]::NewGuid())
try {
    $package = Join-Path $temp "package"
    $bin = Join-Path $package "bin"
    $install = Join-Path $temp "install dir"
    New-Item -ItemType Directory -Path $bin -Force | Out-Null
    Copy-Item -LiteralPath $Binary -Destination (Join-Path $bin "cae.exe")
    $source = Get-Content -LiteralPath (Join-Path $PSScriptRoot "..\install.ps1") -Raw
    $source = $source.Replace('[Environment]::', '[CaeTestEnvironment]::')
    $script = Join-Path $package "install.ps1"
    Set-Content -LiteralPath $script -Value $source -Encoding UTF8

    $output = & $script -InstallDir $install -SkipPlugin 6>&1 | Out-String
    if ([CaeTestEnvironment]::UserPath -ne "C:\existing;$install") {
        throw "Installer did not append the install directory to user PATH."
    }
    if ($output -notmatch 'Restart your shell') {
        throw "Installer did not instruct the user to restart the shell."
    }
    & $script -InstallDir $install -SkipPlugin -AddToPath 6>&1 | Out-Null
    if ([CaeTestEnvironment]::UserPath -ne "C:\existing;$install") {
        throw "Repeated installation duplicated the user PATH entry."
    }
    [CaeTestEnvironment]::UserPath = "C:\existing;$install\"
    & $script -InstallDir $install -SkipPlugin 6>&1 | Out-Null
    if ([CaeTestEnvironment]::UserPath -ne "C:\existing;$install\") {
        throw "Installer duplicated an entry with a trailing separator."
    }
    Write-Output "PowerShell installer PATH tests passed"
} finally {
    if (Test-Path -LiteralPath $temp) {
        Remove-Item -LiteralPath $temp -Recurse -Force
    }
}
