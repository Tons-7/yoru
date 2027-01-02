[CmdletBinding()]
param(
    [string]$Version,
    [string]$OutDir,
    [switch]$Publish,
    [string]$Notes,
    [string]$NotesFile,
    [string]$SigningKey,
    [string]$Native
)

$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot -Parent
if (-not $Version) { $Version = Get-Date -Format 'yyyy.MM.dd' }
if ($Version -notmatch '^\d{4}\.\d{2}\.\d{2}(\.\d+)?$') { throw "version $Version is not yyyy.MM.dd or yyyy.MM.dd.N" }
if ($Publish) {
    $latest = (gh release view --repo Tons-7/yoru --json tagName -q .tagName) -replace '^v', ''
    if ($latest -and [version]$Version -le [version]$latest) { throw "version $Version is not newer than the latest release $latest" }
    if (git -C $root status --porcelain -- cmd internal web desktop phone scripts go.mod go.sum LICENSE.md) { throw 'there are uncommitted changes; commit and push them before publishing' }
    git -C $root fetch --quiet origin main
    if ($LASTEXITCODE -ne 0) { throw 'git fetch origin main failed' }
    $commit = git -C $root rev-parse HEAD
    if ($commit -ne (git -C $root rev-parse origin/main)) { throw 'HEAD is not origin/main; push or pull before publishing' }
}
if (-not $OutDir) { $OutDir = Join-Path $root 'dist' }
if (-not $SigningKey) {
    $SigningKey = Join-Path $env:LOCALAPPDATA 'yoru-release\update-signing.key'
    if (-not (Test-Path $SigningKey)) { $SigningKey = Join-Path $env:LOCALAPPDATA 'kuro-release\update-signing.key' }
}
if (-not (Test-Path $SigningKey)) { throw "release key not found at $SigningKey; every installed copy refuses an unsigned release" }

$natives = [ordered]@{
    'darwin/arm64' = 'Yoru-native-mac-arm64.zip'
    'darwin/amd64' = 'Yoru-native-mac-amd64.zip'
    'linux/amd64'  = 'yoru-native-linux-x86_64.tar.gz'
}
$phoneApp = 'yoru-phone.apk'
if (-not $Native) { $Native = Join-Path $root 'dist\native' }
foreach ($name in @($natives.Values) + $phoneApp) {
    $package = Join-Path $Native $name
    if (-not (Test-Path $package)) { throw "$name is not in $Native; the Mac and Linux apps come from the Native app run on GitHub, the phone app from phone/build.ps1 -Ship -Version $Version" }
    if (-not $Publish) { continue }
    if (-not (Test-Path "$package.commit")) { throw "$name has no $name.commit beside it, so nothing says which code it was built from" }
    $from, $made = [IO.File]::ReadAllText("$package.commit").Trim() -split ' '
    if ($made -ne $Version) { throw "$name was built as $made, not as $Version" }
    git -C $root diff --quiet $from HEAD -- cmd internal web desktop phone go.mod go.sum LICENSE.md scripts/THIRD-PARTY.txt scripts/app-licenses.ps1 scripts/server-licenses.ps1
    if ($LASTEXITCODE -ne 0) { throw "$name was built from $from, which is not the code being published; build it again" }
}

& (Join-Path $PSScriptRoot 'check-phone.ps1') -Apk (Join-Path $Native $phoneApp) -Version $Version

function Write-Step($message) { Write-Host "==> $message" -ForegroundColor Cyan }
function Write-Note($message) { Write-Host "    $message" -ForegroundColor DarkGray }

function New-Zip($zip, [hashtable]$entries) {
    $dir = Join-Path $staging ([Guid]::NewGuid().ToString('N').Substring(0, 8))
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    foreach ($name in $entries.Keys) { Copy-Item $entries[$name] (Join-Path $dir $name) }
    Remove-Item $zip -ErrorAction SilentlyContinue
    Compress-Archive -Path (Join-Path $dir '*') -DestinationPath $zip
    Write-Note ("{0} ({1:N1} MB)" -f (Split-Path $zip -Leaf), ((Get-Item $zip).Length / 1MB))
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$staging = Join-Path ([IO.Path]::GetTempPath()) ("yoru-package-" + [Guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Force -Path $staging | Out-Null
$exe = Join-Path $staging 'yoru.exe'
$desktop = Join-Path $staging 'yoru-desktop.exe'

$readme = @"
Yoru $Version

Extract this zip to a folder of its own first. Run yoru.exe from there, never
from inside the zip: Windows would put it in a temporary folder and throw away
the programs and episodes it downloads.

yoru.exe opens its own window. On first run a setup guide offers what Yoru uses:
- Yoru's player, 85 MB. The app needs it to play episodes.
- ffmpeg, 72 MB (440 MB unpacked), for phones, TVs, previews and finding openings.
  An ffmpeg already on PATH is used.
- The rest is optional.
The torrent engine is built in. Programs and episodes live beside yoru.exe.

Yoru ships with no torrent sites. Add yours on the setup screen, or later
under Settings -> Downloads -> Release sites.

Windows will warn that the app is unsigned. More info -> Run anyway.

Your watch history, library and settings are kept in:
    %LOCALAPPDATA%\yoru
To keep everything in this folder instead, pick a folder under Setup ->
Where things go.

Updates: Yoru checks for a new version on launch and every 6 hours, downloads
it by itself, and installs it when you press Restart to update. Only yoru.exe,
yoru-desktop.exe and vcruntime140.dll are replaced; the downloaded programs, the
episode cache and your settings stay. To update by hand, replace those three, never
the whole folder.

To remove Yoru, turn off starting at sign-in in Settings, and the Start menu entry
in the setup guide, choose Exit Yoru, then delete this folder, %LOCALAPPDATA%\yoru,
%LOCALAPPDATA%\yoru-desktop and the inbound rules whose names start with Yoru in
Windows Defender Firewall. Two small registry keys stay and do nothing on their own;
to delete them too, remove HKEY_CURRENT_USER\Software\Classes\yoru and
HKEY_CURRENT_USER\Software\Classes\AppUserModelId\Yoru.Desktop.

Connecting AniList is one step, in the setup guide or Settings -> Accounts.
"@

$unixReadme = @"
Yoru $Version

This is Yoru for Linux on ARM. Extract this zip to a folder of its own and run
yoru from there:
    ./yoru

Yoru opens in its own window when Chrome, Edge, Brave or Chromium is installed,
otherwise in your default browser. Closing its own window stops Yoru, unless
Settings -> This computer keeps it running; closing a browser tab doesn't. To get
back to it, run yoru again or go to http://localhost:4321. Exit Yoru in the
profile menu also stops it.

To remove Yoru, turn off starting at sign-in in Settings, choose Exit Yoru, then
delete this folder and ~/.yoru.

Yoru offers to download ffmpeg on first run. An ffmpeg already on PATH is used as
is. mpv, for playing outside the browser, comes from your package manager.

Yoru ships with no torrent sites. Add yours on the setup screen, or later
under Settings -> Downloads -> Release sites.

Your watch history, library and settings are kept in ~/.yoru. To keep
everything in this folder instead, pick a folder under Setup -> Where things go.

Updates: Yoru checks for a new version on launch and every 6 hours, downloads
it by itself, and installs it when you press Restart to update. Only the yoru
program is replaced; the downloaded programs, the episode cache and your
settings stay. To update by hand, replace the yoru file, never the whole folder.

Connecting AniList is one step, in the setup guide or Settings -> Accounts.
"@

$pinned = [regex]::Match([IO.File]::ReadAllText((Join-Path $root 'internal\deps\sources.go')), 'CloudflaredVersion = "([^"]+)"').Groups[1].Value
$newest = gh release view --repo cloudflare/cloudflared --json tagName --jq .tagName
if ($newest -and $newest -ne $pinned) { Write-Warning "cloudflared is pinned to $pinned and $newest is out; scripts/update-cloudflared.ps1 moves it" }

try {
    Write-Step "build $Version"
    & (Join-Path $PSScriptRoot 'build.ps1') -Version $Version -Target 'windows/amd64' -Out $exe
    if ($LASTEXITCODE -ne 0) { throw 'build failed' }
    if (-not (Test-Path $exe)) { throw "yoru.exe not found at $exe" }
    & (Join-Path $PSScriptRoot 'build-desktop.ps1') -Version $Version -Out $desktop
    if ($LASTEXITCODE -ne 0) { throw 'building the desktop app failed' }
    if (-not (Test-Path $desktop)) { throw "yoru-desktop.exe not found at $desktop" }
    $appLicenses = Join-Path $staging 'THIRD-PARTY-APP.txt'
    & (Join-Path $PSScriptRoot 'app-licenses.ps1') -Out $appLicenses

    $readmeFile = Join-Path $staging 'README.txt'
    Set-Content -Path $readmeFile -Value $readme -Encoding utf8
    $unixReadmeFile = Join-Path $staging 'README-unix.txt'
    [IO.File]::WriteAllText($unixReadmeFile, ($unixReadme -replace "`r`n", "`n") + "`n")
    $license = Join-Path $root 'LICENSE.md'
    $thirdParty = Join-Path $staging 'THIRD-PARTY.txt'
    & (Join-Path $PSScriptRoot 'server-licenses.ps1') -Out $thirdParty -Target 'windows/amd64'
    $armThirdParty = Join-Path $staging 'THIRD-PARTY-arm64.txt'
    & (Join-Path $PSScriptRoot 'server-licenses.ps1') -Out $armThirdParty -Target 'linux/arm64'

    $studios = @($env:ProgramFiles, ${env:ProgramFiles(x86)}) | ForEach-Object { "$_\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT\vcruntime140.dll" }
    $runtime = Get-ChildItem $studios -ErrorAction SilentlyContinue | Sort-Object { [Version]$_.VersionInfo.ProductVersion } | Select-Object -Last 1 -ExpandProperty FullName
    if (-not $runtime) { throw 'vcruntime140.dll not found; it comes with the Visual Studio build tools' }
    $signed = Get-AuthenticodeSignature $runtime
    if ($signed.Status -ne 'Valid' -or $signed.SignerCertificate.Subject -notlike '*O=Microsoft Corporation*') {
        throw "$runtime is not signed by Microsoft"
    }

    Write-Step 'full'
    $fullZip = Join-Path $OutDir "yoru-$Version.zip"
    New-Zip $fullZip @{ 'yoru.exe' = $exe; 'yoru-desktop.exe' = $desktop; 'vcruntime140.dll' = $runtime; 'README.txt' = $readmeFile; 'LICENSE.md' = $license; 'THIRD-PARTY.txt' = $thirdParty; 'THIRD-PARTY-APP.txt' = $appLicenses }

    $tools = Join-Path $staging 'tools'
    New-Item -ItemType Directory -Force -Path $tools | Out-Null
    foreach ($tool in 'unixzip', 'mover') {
        go -C $root build -o (Join-Path $tools "$tool.exe") "./scripts/$tool"
        if ($LASTEXITCODE -ne 0) { throw "building $tool failed" }
    }

    function New-Mover($package, $target, $zip) {
        & (Join-Path $tools 'mover.exe') -root $root -package $package -version $Version -target $target -out $zip
        if ($LASTEXITCODE -ne 0) { throw "the update for $target failed" }
        Write-Note ("{0} ({1:N1} MB)" -f (Split-Path $zip -Leaf), ((Get-Item $zip).Length / 1MB))
    }

    Write-Step 'the update for older copies'
    $updateZip = Join-Path $OutDir "yoru-$Version-update.zip"
    New-Mover $fullZip 'windows/amd64' $updateZip
    $platformZips = @()
    $appZips = @()
    foreach ($platform in $natives.Keys) {
        $package = Join-Path $OutDir $natives[$platform]
        $from = Join-Path $Native $natives[$platform]
        if ((Resolve-Path $from).Path -ne $package) { Copy-Item $from $package -Force }
        $appZips += $package
        $zip = Join-Path $OutDir "yoru-$Version-$($platform -replace '/', '-').zip"
        New-Mover $package $platform $zip
        $platformZips += $zip
    }

    Write-Step 'linux/arm64'
    $bin = Join-Path $staging 'yoru-linux-arm64'
    & (Join-Path $PSScriptRoot 'build.ps1') -SkipWeb -Target 'linux/arm64' -Version $Version -Out $bin
    if ($LASTEXITCODE -ne 0) { throw 'build for linux/arm64 failed' }
    $zip = Join-Path $OutDir "yoru-$Version-linux-arm64.zip"
    & (Join-Path $tools 'unixzip.exe') -out $zip -exec yoru "yoru=$bin" "README.txt=$unixReadmeFile" "LICENSE.md=$license" "THIRD-PARTY.txt=$armThirdParty"
    if ($LASTEXITCODE -ne 0) { throw 'zip for linux/arm64 failed' }
    Write-Note ("{0} ({1:N1} MB)" -f (Split-Path $zip -Leaf), ((Get-Item $zip).Length / 1MB))
    $platformZips += $zip

    Write-Step 'phone'
    $phone = Join-Path $OutDir $phoneApp
    $from = Join-Path $Native $phoneApp
    if ((Resolve-Path $from).Path -ne $phone) { Copy-Item $from $phone -Force }
    Write-Note ("{0} ({1:N1} MB)" -f $phoneApp, ((Get-Item $phone).Length / 1MB))

    Write-Step 'mac install script'
    $installer = Join-Path $OutDir 'install-mac.sh'
    $script = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'install-mac.sh')) -replace "`r`n", "`n" -replace '__VERSION__', $Version
    [IO.File]::WriteAllText($installer, $script)
    Write-Note (Split-Path $installer -Leaf)

    Write-Step 'checksums'
    $sums = Join-Path $OutDir 'SHA256SUMS.txt'
    $lines = foreach ($zip in @($fullZip, $updateZip) + $platformZips + $appZips + @($installer, $phone)) {
        "{0}  {1}" -f (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower(), (Split-Path $zip -Leaf)
    }
    [IO.File]::WriteAllText($sums, ($lines -join "`n") + "`n")
    Write-Note (Split-Path $sums -Leaf)

    Write-Step 'sign'
    $sig = "$sums.sig"
    $updateGo = Get-Content (Join-Path $root 'internal\update\update.go') -Raw
    $trusted = [regex]::Match($updateGo, 'signingKeyHex = "([0-9a-f]{64})"').Groups[1].Value
    if (-not $trusted) { throw 'signingKeyHex not found in internal/update/update.go' }
    go -C $root run ./scripts/signsums -key $SigningKey -sums $sums -out $sig -trust $trusted
    if ($LASTEXITCODE -ne 0) { throw 'signing failed' }
} finally {
    Remove-Item -Recurse -Force $staging -ErrorAction SilentlyContinue
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
Write-Host ''
$allowed = @('yoru.exe', 'yoru-desktop.exe', 'vcruntime140.dll', 'yoru', 'README.txt', 'LICENSE.md', 'THIRD-PARTY.txt', 'THIRD-PARTY-APP.txt')
foreach ($zip in @($fullZip, $updateZip) + $platformZips) {
    Write-Host "  $(Split-Path $zip -Leaf)" -ForegroundColor Green
    $archive = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        foreach ($entry in $archive.Entries) {
            Write-Host "      $($entry.FullName)" -ForegroundColor DarkGray
            if ($allowed -notcontains $entry.FullName) { throw "$(Split-Path $zip -Leaf) holds $($entry.FullName), which must not ship" }
        }
    } finally {
        $archive.Dispose()
    }
}

Write-Host ''
Write-Host "out: $OutDir" -ForegroundColor DarkGray

if ($Publish) {
    Write-Step "publish v$Version"
    if (-not $Notes) { $Notes = "Yoru $Version" }
    $notesArgs = if ($NotesFile) { @('--notes-file', (Resolve-Path $NotesFile).Path) } else { @('--notes', $Notes) }
    gh release create "v$Version" $fullZip $updateZip @platformZips @appZips $phone $installer $sums $sig `
        --repo Tons-7/yoru --target $commit --title "Yoru $Version" @notesArgs
    if ($LASTEXITCODE -ne 0) { throw 'gh release create failed' }
    Write-Host "published https://github.com/Tons-7/yoru/releases/tag/v$Version" -ForegroundColor Green
}
