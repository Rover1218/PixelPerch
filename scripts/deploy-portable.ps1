<#
.SYNOPSIS
Builds the compiled WASM plugins (uuid, coin-flip) and deploys a ready-to-run
portable PixelPerch bundle in dist-portable\ with all Switchblade plugins applied.
#>
$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path $PSScriptRoot -Parent
$env:PATH = "G:\DevCache\cargo\bin;$env:PATH"

# 1. Rebuild real WASM plugins
foreach ($p in @("uuid", "coin-flip")) {
    $dir = Join-Path $repoRoot "plugins\$p"
    Push-Location $dir
    try {
        & cargo build --release --target wasm32-unknown-unknown
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        $wasm = Get-ChildItem "target\wasm32-unknown-unknown\release\*.wasm" | Select-Object -First 1
        Copy-Item $wasm.FullName (Join-Path $dir "plugin.wasm") -Force
    } finally {
        Pop-Location
    }
}

# 2. Populate dist-portable\ with exe + all Switchblade plugins
$dist = Join-Path $repoRoot "dist-portable"
$extRoot = Join-Path $dist "data\extensions"
New-Item -ItemType Directory -Force -Path $extRoot | Out-Null

$releaseExe = Join-Path $repoRoot "target\release\pixelperch.exe"
if (Test-Path $releaseExe) {
    Copy-Item $releaseExe (Join-Path $dist "pixelperch.exe") -Force
}

foreach ($slug in @("uuid", "coin-flip", "hackernews", "github")) {
    $src = Join-Path $repoRoot "plugins\$slug"
    $dst = Join-Path $extRoot $slug
    New-Item -ItemType Directory -Force -Path $dst | Out-Null
    Copy-Item (Join-Path $src "switchblade.toml") (Join-Path $dst "switchblade.toml") -Force
    $wasmFile = Join-Path $src "plugin.wasm"
    if (Test-Path $wasmFile) {
        Copy-Item $wasmFile (Join-Path $dst "plugin.wasm") -Force
    }
}

Write-Output "Deployed portable PixelPerch + 4 Switchblade plugins to: $dist"
Get-ChildItem $extRoot -Recurse -File | Select-Object FullName, Length | Format-Table -AutoSize
