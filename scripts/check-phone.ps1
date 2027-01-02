[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Apk,
    [Parameter(Mandatory)][string]$Version,
    [string]$Sdk = 'D:/android-sdk'
)

$ErrorActionPreference = 'Stop'

$trusted = '44463aa7563de9c8b7c825c86e64a801ed099339b4840c2fb58f6442aaf53eec'
$tools = Join-Path $Sdk 'build-tools/37.0.0'
foreach ($tool in 'apksigner.bat', 'aapt2.exe') {
    if (-not (Test-Path (Join-Path $tools $tool))) { throw "$tool is not in $tools; the phone app can't be checked without the Android SDK" }
}

$signed = & (Join-Path $tools 'apksigner.bat') verify --min-sdk-version 31 --print-certs $Apk | Out-String
if ($LASTEXITCODE -ne 0) { throw "$Apk has no valid signature" }
$keys = @([regex]::Matches($signed, 'certificate SHA-256 digest: ([0-9a-f]{64})') | ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique)
if ($keys.Count -ne 1 -or $keys[0] -ne $trusted) { throw "$Apk is signed with another key; phones that have Yoru would refuse it. Build it with phone/build.ps1 -Ship" }

$told = & (Join-Path $tools 'aapt2.exe') dump badging $Apk | Out-String
if ($LASTEXITCODE -ne 0) { throw "$Apk can't be read" }
$name = [regex]::Match($told, "versionName='([^']+)'").Groups[1].Value
if ($name -ne $Version) { throw "$Apk is version '$name', not $Version" }
if ($told -match 'application-debuggable') { throw "$Apk is a test build" }
if ($told -notmatch "native-code: 'arm64-v8a'\s") { throw "$Apk is not for arm64 phones only" }
Write-Host "    signed with Yoru's key, version $name" -ForegroundColor DarkGray
