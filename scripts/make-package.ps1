# Only when something in package\content changes: makes the small packages
# that give the app its identity, for notifications — one per kind of PC
# (x64: package\pixelperch.msix, ARM64: package\pixelperch-arm64.msix).
# Raise the version in package\content\AppxManifest.xml and in
# src\setup\identity.rs first.
#
#   powershell -ExecutionPolicy Bypass -File scripts\make-package.ps1
#
# Every PC with PixelPerch trusts the packages' certificate. Its key is made
# here, signs these packages and is destroyed again, so nobody can ever sign
# anything else with it. The price: new packages have a new certificate, and
# everybody has to say Yes to it once more.
param()
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$kits = @('E:\Windows Kits\10\bin', 'C:\Program Files (x86)\Windows Kits\10\bin') | Where-Object { Test-Path $_ }
$bin = $kits | ForEach-Object { Get-ChildItem $_ -Directory } | Where-Object { Get-ChildItem $_.FullName -Filter makeappx.exe -Recurse -ErrorAction SilentlyContinue | Select-Object -First 1 } |
    Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1
if (-not $bin) { throw 'Windows SDK (makeappx.exe) not found' }
# makeappx and signtool are x64 on most PCs, but an ARM64 machine may have
# only its own.
$tools = @('x64', 'arm64', 'x86') | ForEach-Object { Join-Path $bin.FullName $_ } | Where-Object { Test-Path (Join-Path $_ 'makeappx.exe') } | Select-Object -First 1
$content = Join-Path $root 'package\content'

# makeappx packs for any architecture; the arch is only a word in the
# manifest. The content is copied with that word changed, so the original
# stays as it is.
foreach ($arch in @(@{ End = ''; Name = 'x64' }, @{ End = '-arm64'; Name = 'arm64' })) {
    $msix = Join-Path $root "package\pixelperch$($arch.End).msix"
    $from = $content
    if ($arch.Name -ne 'x64') {
        $from = Join-Path $root ".tmp\package-$($arch.Name)"
        Copy-Item -Recurse -Force $content $from
        $xml = Join-Path $from 'AppxManifest.xml'
        [IO.File]::WriteAllText($xml, [IO.File]::ReadAllText($xml).Replace('ProcessorArchitecture="x64"', "ProcessorArchitecture=`"$($arch.Name)`""))
    }
    & (Join-Path $tools 'makeappx.exe') pack /d $from /p $msix /nv /o | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "makeappx ($($arch.Name)) failed" }
}
Remove-Item -Recurse -Force (Join-Path $root '.tmp\package-arm64') -ErrorAction SilentlyContinue

Import-Module PKI
$cert = New-SelfSignedCertificate -Type Custom -Subject 'CN=PixelPerch Dev' -KeyUsage DigitalSignature -KeyExportPolicy NonExportable -FriendlyName 'PixelPerch' `
    -NotAfter (Get-Date).AddYears(20) -CertStoreLocation Cert:\CurrentUser\My -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
try {
    foreach ($msix in Get-ChildItem (Join-Path $root 'package\pixelperch*.msix')) {
        & (Join-Path $tools 'signtool.exe') sign /fd SHA256 /sha1 $cert.Thumbprint /s My $msix.FullName | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "signtool ($($msix.Name)) failed" }
    }
    Export-Certificate -Cert $cert -FilePath (Join-Path $root 'package\pixelperch.cer') | Out-Null
} finally {
    Remove-Item "Cert:\CurrentUser\My\$($cert.Thumbprint)" -DeleteKey
}
"Packages and certificate are in package\; the key is gone."
