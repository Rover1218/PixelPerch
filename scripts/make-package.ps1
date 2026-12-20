# Only when something in package\content changes: makes the small package
# that gives the app its identity, for notifications. Raise the version in
# package\content\AppxManifest.xml and in src\setup\identity.rs first.
#
#   powershell -ExecutionPolicy Bypass -File scripts\make-package.ps1 [-Arch arm64]
#
# Every PC with PixelPerch trusts the package's certificate. Its key is made
# here, signs this one package and is destroyed again, so nobody can ever sign
# anything else with it. The price: a new package has a new certificate, and
# everybody has to say Yes to it once more.
param(
    # The package's ProcessorArchitecture: x64 or arm64.
    [ValidateSet('x64', 'arm64')][string]$Arch = 'x64'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$kits = @('E:\Windows Kits\10\bin', 'C:\Program Files (x86)\Windows Kits\10\bin') | Where-Object { Test-Path $_ }
$bin = $kits | ForEach-Object { Get-ChildItem $_ -Directory } | Where-Object { Test-Path (Join-Path $_.FullName 'x64\makeappx.exe') } |
    Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1
if (-not $bin) { throw 'Windows SDK (makeappx.exe) not found' }
# makeappx and signtool are x64 on most PCs, but an ARM64 machine may have
# only its own.
$tools = @('x64', 'arm64', 'x86') | ForEach-Object { Join-Path $bin.FullName $_ } | Where-Object { Test-Path (Join-Path $_ 'makeappx.exe') } | Select-Object -First 1
$msix = Join-Path $root 'package\pixelperch.msix'
# makeappx packs for any architecture; the arch is only a word in the
# manifest. The content is copied with that word changed, so the original
# stays as it is.
$content = Join-Path $root 'package\content'
if ($Arch -ne 'x64') {
    $copy = Join-Path $root ".tmp\package-$Arch"
    Copy-Item -Recurse -Force $content $copy
    $xml = Join-Path $copy 'AppxManifest.xml'
    [IO.File]::WriteAllText($xml, [IO.File]::ReadAllText($xml).Replace('ProcessorArchitecture="x64"', "ProcessorArchitecture=`"$Arch`""))
    $content = $copy
}
& (Join-Path $tools 'makeappx.exe') pack /d $content /p $msix /nv /o | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'makeappx failed' }

$cert = New-SelfSignedCertificate -Type Custom -Subject 'CN=PixelPerch Dev' -KeyUsage DigitalSignature -KeyExportPolicy NonExportable -FriendlyName 'PixelPerch' `
    -NotAfter (Get-Date).AddYears(20) -CertStoreLocation Cert:\CurrentUser\My -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
try {
    & (Join-Path $tools 'signtool.exe') sign /fd SHA256 /sha1 $cert.Thumbprint /s My $msix | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'signtool failed' }
    Export-Certificate -Cert $cert -FilePath (Join-Path $root 'package\pixelperch.cer') | Out-Null
} finally {
    Remove-Item "Cert:\CurrentUser\My\$($cert.Thumbprint)" -DeleteKey
}
"Package and certificate are in package\; the key is gone."
