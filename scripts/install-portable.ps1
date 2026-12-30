<#
.SYNOPSIS
Installs the portable PixelPerch build on a Windows PC (zero external runtime dependencies).

.DESCRIPTION
Copies pixelperch.exe (and optional data\ folder with existing config/calendars/plugins)
into %LOCALAPPDATA%\PixelPerch, creates a Start Menu shortcut, registers Windows autostart
(unless -NoAutostart is passed), and launches PixelPerch.

.EXAMPLE
powershell -ExecutionPolicy Bypass -File .\install-portable.ps1
powershell -ExecutionPolicy Bypass -File .\install-portable.ps1 -NoAutostart
#>
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "PixelPerch"),
    [switch]$NoAutostart,
    [switch]$NoLaunch
)

$ErrorActionPreference = "Stop"

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$exeCandidates = @(
    (Join-Path $scriptDir "pixelperch.exe"),
    (Join-Path $scriptDir "..\dist-portable\pixelperch.exe"),
    (Join-Path $scriptDir "..\target\release\pixelperch.exe")
)
$sourceExe = $exeCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $sourceExe) {
    throw "pixelperch.exe not found next to this script or in dist-portable\."
}
$sourceDir = Split-Path -Parent $sourceExe

Write-Host "Installing PixelPerch from $sourceExe -> $InstallDir"

# Stop existing instance if running from target folder
Get-Process pixelperch -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 400

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Copy-Item -Force $sourceExe (Join-Path $InstallDir "pixelperch.exe")

# Copy portable data\ (config.toml, extensions\, wallpapers\, calendars.json) if present and not already on target
$srcData = Join-Path $sourceDir "data"
$dstData = Join-Path $InstallDir "data"
if (Test-Path $srcData) {
    if (-not (Test-Path $dstData)) {
        Copy-Item -Recurse -Force $srcData $dstData
        Write-Host "Copied portable data\ (config, plugins, calendars)."
    } else {
        Write-Host "Existing data\ kept in $dstData (not overwritten)."
    }
}

$targetExe = Join-Path $InstallDir "pixelperch.exe"

# Start Menu shortcut
$startMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$lnkPath = Join-Path $startMenu "PixelPerch.lnk"
$wsh = New-Object -ComObject WScript.Shell
$sc = $wsh.CreateShortcut($lnkPath)
$sc.TargetPath = $targetExe
$sc.WorkingDirectory = $InstallDir
$sc.IconLocation = "$targetExe,0"
$sc.Save()
Write-Host "Created Start Menu shortcut: $lnkPath"

# Autostart in HKCU Run
if (-not $NoAutostart) {
    $runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
    Set-ItemProperty -Path $runKey -Name "PixelPerch" -Value "`"$targetExe`""
    Write-Host "Registered Windows autostart."
}

if (-not $NoLaunch) {
    Start-Process -FilePath $targetExe -WorkingDirectory $InstallDir
    Write-Host "PixelPerch launched."
}
