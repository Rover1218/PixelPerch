<#
.SYNOPSIS
Runs Cargo with MSVC x64 linker, CRT/Windows SDK libs (auto-detected from Visual Studio or G:\DevCache\xwin\splat), and Cargo bin.
Designed for both humans and zero-credit / local agents to avoid linker/PATH/SDK errors.
#>
param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$CargoArgs
)

$ErrorActionPreference = 'Stop'

# 1. Locate Cargo / Rustup bin
$cargoCandidates = @(
    $env:CARGO_HOME,
    "G:\DevCache\cargo",
    "$env:USERPROFILE\.cargo",
    "E:\Rust\cargo"
) | Where-Object { $_ } | ForEach-Object { Join-Path $_ "bin" }

foreach ($bin in $cargoCandidates) {
    if (Test-Path (Join-Path $bin "cargo.exe")) {
        if ($env:PATH -notlike "*$bin*") {
            $env:PATH = "$bin;$env:PATH"
        }
        break
    }
}

# 2. Try full Visual Studio vcvars64.bat first if present
$haveEnv = $false
if (Get-Command link.exe -ErrorAction SilentlyContinue) {
    if ($env:LIB -and ($env:LIB -like "*um*")) {
        $haveEnv = $true
    }
}

if (-not $haveEnv) {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $vsInstall = $null
    if (Test-Path $vswhere) {
        $vsInstall = (& $vswhere -latest -products * -property installationPath 2>$null | Select-Object -First 1)
    }
    $vcvars = $null
    if ($vsInstall) {
        $cand = Join-Path $vsInstall "VC\Auxiliary\Build\vcvars64.bat"
        if (Test-Path $cand) { $vcvars = $cand }
    }
    if ($vcvars) {
        $envLines = cmd.exe /d /c "call `"$vcvars`" >nul 2>&1 && set"
        foreach ($line in $envLines) {
            $idx = $line.IndexOf('=')
            if ($idx -gt 0) {
                $k = $line.Substring(0, $idx)
                $v = $line.Substring($idx + 1)
                if ($k -in @('PATH', 'Path', 'LIB', 'INCLUDE', 'LIBPATH', 'WindowsSdkDir', 'WindowsSDKVersion', 'VCToolsInstallDir')) {
                    [System.Environment]::SetEnvironmentVariable($k, $v, 'Process')
                }
            }
        }
        $haveEnv = $true
    }
}

# 3. Fallback: VS link.exe + xwin splat CRT/Windows SDK (works without admin/full VS C++ workload)
if (-not $haveEnv) {
    $msvcLinkDirs = @()
    foreach ($vsRoot in @("C:\Program Files\Microsoft Visual Studio\18\Community", "C:\Program Files\Microsoft Visual Studio\2022\Community", "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools")) {
        $toolsRoot = Join-Path $vsRoot "VC\Tools\MSVC"
        if (Test-Path $toolsRoot) {
            $latest = Get-ChildItem $toolsRoot -Directory | Sort-Object Name -Descending | Select-Object -First 1
            if ($latest) {
                $hostBin = Join-Path $latest.FullName "bin\Hostx64\x64"
                if (Test-Path (Join-Path $hostBin "link.exe")) {
                    $msvcLinkDirs += $hostBin
                }
            }
        }
    }
    foreach ($d in $msvcLinkDirs) {
        if ($env:PATH -notlike "*$d*") { $env:PATH = "$d;$env:PATH" }
    }

    $xwin = if ($env:XWIN_SPLAT) { $env:XWIN_SPLAT } else { "G:\DevCache\xwin\splat" }
    if (Test-Path (Join-Path $xwin "crt\lib\x64")) {
        $libs = @(
            (Join-Path $xwin "crt\lib\x64"),
            (Join-Path $xwin "sdk\lib\ucrt\x64"),
            (Join-Path $xwin "sdk\lib\um\x64")
        )
        $incs = @(
            (Join-Path $xwin "crt\include"),
            (Join-Path $xwin "sdk\include\ucrt"),
            (Join-Path $xwin "sdk\include\um"),
            (Join-Path $xwin "sdk\include\shared")
        )
        $env:LIB = ($libs -join ";") + $(if ($env:LIB) { ";$($env:LIB)" } else { "" })
        $env:INCLUDE = ($incs -join ";") + $(if ($env:INCLUDE) { ";$($env:INCLUDE)" } else { "" })
        if ($env:RUSTFLAGS -notlike "*IGNORE:4099*") {
            # Preserve .cargo/config.toml's +crt-static flag when setting RUSTFLAGS
            $crt = if ($env:RUSTFLAGS -notlike "*crt-static*") { "-C target-feature=+crt-static " } else { "" }
            $env:RUSTFLAGS = "$($env:RUSTFLAGS) ${crt}-C link-arg=/IGNORE:4099".Trim()
        }
    }
    $rcTools = Join-Path (Split-Path $xwin -Parent) "tools\bin"
    if (-not (Get-Command rc.exe -ErrorAction SilentlyContinue) -and (Test-Path $rcTools)) {
        $rcExe = Get-ChildItem $rcTools -Recurse -Filter "rc.exe" -ErrorAction SilentlyContinue | Where-Object { $_.DirectoryName -like "*\x64" } | Select-Object -First 1
        if ($rcExe) {
            $env:PATH = "$($rcExe.DirectoryName);$env:PATH"
            $env:RC = $rcExe.FullName
        }
    }
}

# Re-ensure Cargo bin is first on PATH
foreach ($bin in $cargoCandidates) {
    if (Test-Path (Join-Path $bin "cargo.exe")) {
        $env:PATH = "$bin;$env:PATH"
        break
    }
}

Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    & cargo @CargoArgs
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
