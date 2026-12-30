<#
.SYNOPSIS
Deterministic single-command verification gate for humans and zero-credit / local agents.
Runs the full test suite (and optional --release build) via dev-cargo.ps1 and prints a compact summary.
#>
param(
    [switch]$Release
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path $PSScriptRoot -Parent
$devCargo = Join-Path $PSScriptRoot "dev-cargo.ps1"

Write-Output "=== [1/2] Running full test suite ==="
$testOut = & powershell -NoProfile -ExecutionPolicy Bypass -File $devCargo test --quiet 2>&1
$testExit = $LASTEXITCODE
$summaryLine = ($testOut | Select-String -Pattern "test result:" | Select-Object -Last 1)
if ($testExit -ne 0) {
    $testOut | Select-Object -Last 40 | ForEach-Object { Write-Output $_ }
    Write-Error "Tests failed (exit $testExit)."
    exit $testExit
}
Write-Output ($summaryLine.Line)

if ($Release) {
    Write-Output "=== [2/2] Building release binary ==="
    & powershell -NoProfile -ExecutionPolicy Bypass -File $devCargo build --release
    if ($LASTEXITCODE -ne 0) {
        Write-Error "Release build failed (exit $LASTEXITCODE)."
        exit $LASTEXITCODE
    }
    $exe = Join-Path $repoRoot "target\release\pixelperch.exe"
    if (Test-Path $exe) {
        $mb = [math]::Round((Get-Item $exe).Length / 1MB, 2)
        Write-Output "release binary: $exe ($mb MB)"
    }
}
exit 0
