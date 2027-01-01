param(
    [ValidateSet('arm64', 'x86_64')]
    [string[]]$For = @('arm64'),
    [switch]$Film,
    [switch]$Ship,
    [ValidatePattern('^\d{4}\.\d{1,2}\.\d{1,2}(\.\d)?$')]
    [string]$Version = '2026.1.1',
    [string]$Ffmpeg = (Join-Path $PSScriptRoot 'target/ffmpeg'),
    [switch]$KeepServer,
    [string]$Sdk = 'D:/android-sdk',
    [string]$Ndk = 'D:/android-sdk/ndk/30.0.16248370'
)

$ErrorActionPreference = 'Stop'

$phone = $PSScriptRoot
$yoru = Split-Path $phone -Parent
$target = Join-Path $phone 'target'
$stage = Join-Path $target "apk-$($For -join '-')"
$tools = Join-Path $Sdk 'build-tools/37.0.0'
$android = Join-Path $Sdk 'platforms/android-37.2/android.jar'
$llvm = "$Ndk/toolchains/llvm/prebuilt/windows-x86_64" -replace '\\', '/'
$readelf = Join-Path $llvm 'bin/llvm-readelf.exe'
$key = if ($Ship) { $env:YORU_ANDROID_KEY } else { Join-Path $target 'debug.keystore' }
if ($Ship -and -not ($key -and (Test-Path $key) -and $env:YORU_ANDROID_KEY_PASS)) {
    throw 'A release needs YORU_ANDROID_KEY (the key file) and YORU_ANDROID_KEY_PASS.'
}
if ($Ship -and $Film) { throw 'The film test app is never a release.' }
$apk = Join-Path $target ($(if ($For -contains 'arm64') { 'yoru-phone.apk' } else { 'yoru-emulator.apk' }))
$processors = @{
    arm64  = @{ Go = 'arm64'; Rust = 'aarch64-linux-android'; Folder = 'arm64-v8a' }
    x86_64 = @{ Go = 'amd64'; Rust = 'x86_64-linux-android'; Folder = 'x86_64' }
}
$systemLibraries = 'libc.so', 'libm.so', 'libdl.so', 'liblog.so', 'libandroid.so', 'libmediandk.so', 'libaaudio.so',
    'libnativewindow.so', 'libvulkan.so', 'libEGL.so', 'libGLESv2.so', 'libGLESv3.so', 'libz.so', 'libOpenSLES.so',
    'libjnigraphics.so', 'libsync.so'

function Invoke-Tool([string]$Program, [string[]]$Arguments) {
    $ErrorActionPreference = 'Continue'
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$(Split-Path $Program -Leaf) failed with $LASTEXITCODE" }
}

function New-Folder([string]$Path) {
    New-Item -ItemType Directory -Force $Path | Out-Null
    $Path
}

function Get-Server([string]$Name) { Join-Path $target "server/$Name/libyoru.so" }

function Get-Ffmpeg([string]$Name) { Join-Path $Ffmpeg $Name }

function Build-Server([string]$Name) {
    $server = Get-Server $Name
    New-Folder (Split-Path $server -Parent) | Out-Null
    $clang = "--target=$($processors[$Name].Rust)31"
    $wanted = @{
        CGO_ENABLED = '1'; GOOS = 'android'; GOARCH = $processors[$Name].Go; GOFLAGS = ''; GOPROXY = 'off'
        CC = "$llvm/bin/clang.exe $clang"; CXX = "$llvm/bin/clang++.exe $clang"
    }
    $before = @{}
    foreach ($setting in $wanted.Keys) {
        $before[$setting] = [Environment]::GetEnvironmentVariable($setting)
        [Environment]::SetEnvironmentVariable($setting, $wanted[$setting])
    }
    $ldflags = '-s -w'
    if ($Ship) { $ldflags += " -X yoru/internal/update.Version=$Version" }
    $arguments = @('build', '-trimpath', '-ldflags', $ldflags, '-o', $server)
    if ($Name -eq 'x86_64') {
        $added = @{ Replace = @{ (Join-Path $yoru 'cmd/yoru/emulator_calls.go') = (Join-Path $phone 'emulator/calls.go') } }
        $overlay = Join-Path $target 'server/overlay.json'
        [IO.File]::WriteAllText($overlay, ($added | ConvertTo-Json))
        $arguments += '-overlay', $overlay
    }
    Push-Location $yoru
    try {
        Invoke-Tool 'go' ($arguments + './cmd/yoru')
    } finally {
        foreach ($setting in $before.Keys) { [Environment]::SetEnvironmentVariable($setting, $before[$setting]) }
        Pop-Location
    }
}

function Build-Library([string]$Name) {
    $before = $env:YORU_FFMPEG
    $arguments = 'build', '--release', '--offline', '--target', $processors[$Name].Rust
    $folder = Get-Ffmpeg $Name
    if (-not (Test-Path (Join-Path $folder 'lib'))) { throw "FFmpeg for $Name is missing. Make it with ffmpeg.sh." }
    if ($Film) { $arguments += '--no-default-features', '--features', 'film' }
    $named = $env:YORU_APP_VERSION
    $env:YORU_FFMPEG = $folder
    if ($Ship) { $env:YORU_APP_VERSION = $Version }
    Push-Location $phone
    try { Invoke-Tool 'cargo' $arguments } finally {
        $env:YORU_FFMPEG = $before
        $env:YORU_APP_VERSION = $named
        Pop-Location
    }
}

function Get-Needed([string]$File) {
    & $readelf -d $File | ForEach-Object { if ($_ -match 'NEEDED.*\[(.+)\]') { $Matches[1] } }
}

function Copy-Libraries([string]$Name, [string]$Folder) {
    $rust = $processors[$Name].Rust
    Copy-Item (Get-Server $Name), (Join-Path $target "$rust/release/libyoruphone.so") $Folder
    Copy-Item (Join-Path (Get-Ffmpeg $Name) 'lib/*.so') $Folder
    if (Get-ChildItem $Folder | ForEach-Object { Get-Needed $_.FullName } | Where-Object { $_ -eq 'libc++_shared.so' }) {
        Copy-Item (Join-Path $llvm "sysroot/usr/lib/$rust/libc++_shared.so") $Folder
    }
}

function Test-Libraries([string]$Folder) {
    $files = Get-ChildItem $Folder
    foreach ($file in $files) {
        foreach ($need in Get-Needed $file.FullName) {
            if ($systemLibraries -notcontains $need -and $files.Name -notcontains $need) {
                throw "$($file.Name) needs $need, which is not in the app."
            }
        }
        & $readelf -Wl $file.FullName | Where-Object { $_ -match '^\s*LOAD' } | ForEach-Object {
            $align = [Convert]::ToInt64(($_.Trim() -split '\s+')[-1], 16)
            if ($align -lt 0x4000) { throw "$($file.Name) is not aligned to 16 KB." }
        }
    }
}

function Build-Resources {
    $aapt = Join-Path $tools 'aapt2.exe'
    $resources = Join-Path $stage 'resources.zip'
    Invoke-Tool $aapt @('compile', '--dir', (Join-Path $phone 'res'), '-o', $resources)
    $year, $month, $day, $again = $Version.Split('.') | ForEach-Object { [int]$_ }
    $code = (($year * 100 + $month) * 100 + $day) * 10 + [int]$again
    $link = @('link', '-I', $android, '--manifest', (Join-Path $phone 'AndroidManifest.xml'),
        '--version-name', $Version, '--version-code', $code,
        '--java', (New-Folder (Join-Path $stage 'java')), '-o', (Join-Path $stage 'loose.apk'))
    if (-not $Ship) { $link += '--debug-mode' }
    Invoke-Tool $aapt ($link + $resources)
}

function Build-Classes {
    $classes = New-Folder (Join-Path $stage 'classes')
    $folders = (Join-Path $phone 'java'), (Join-Path $stage 'java')
    $sources = Get-ChildItem $folders -Recurse -Filter *.java | ForEach-Object FullName
    Invoke-Tool 'javac' (@('--release', '17', '-encoding', 'UTF-8', '-Xlint:all,-options', '-Werror',
            '-classpath', $android, '-d', $classes) + $sources)
    $jar = Join-Path $stage 'classes.jar'
    Invoke-Tool 'jar' @('--create', '--file', $jar, '-C', $classes, '.')
    Invoke-Tool (Join-Path $tools 'd8.bat') @('--release', '--min-api', '31', '--lib', $android,
        '--output', $pack, $jar)
}

function Build-Package {
    $assets = New-Folder (Join-Path $pack 'assets')
    $fonts = Join-Path $yoru 'desktop/assets/fonts'
    $licenses = New-Folder (Join-Path $assets 'licenses')
    Copy-Item (Join-Path $fonts '*.ttf') (New-Folder (Join-Path $assets 'fonts'))
    Copy-Item (Join-Path $fonts '*.txt') $licenses
    Copy-Item (Join-Path (Get-Ffmpeg $For[0]) 'licenses/*') $licenses

    $loose = Join-Path $stage 'loose.apk'
    $aligned = Join-Path $stage 'aligned.apk'
    Invoke-Tool 'jar' @('--update', '--file', $loose, '--no-manifest', '-C', $pack, '.')
    Invoke-Tool (Join-Path $tools 'zipalign.exe') @('-P', '16', '-f', '4', $loose, $aligned)

    if (-not $Ship -and -not (Test-Path $key)) {
        Invoke-Tool 'keytool' @('-genkeypair', '-keystore', $key, '-storepass', 'yoru-debug', '-alias', 'yoru',
            '-keyalg', 'RSA', '-keysize', '2048', '-validity', '10000', '-dname', 'CN=Yoru debug')
    }
    $pass = if ($Ship) { 'env:YORU_ANDROID_KEY_PASS' } else { 'pass:yoru-debug' }
    Invoke-Tool (Join-Path $tools 'apksigner.bat') @('sign', '--ks', $key, '--ks-pass', $pass,
        '--v4-signing-enabled', 'false', '--out', $apk, $aligned)
}

function Test-Package {
    $names = & jar --list --file $apk
    $wrong = $names | Where-Object { $_.Contains('\') }
    if ($wrong) { throw "The app has file names with a backslash: $($wrong -join ', ')" }
    $needed = @('classes.dex', 'assets/fonts/inter-latin.ttf')
    foreach ($name in $For) {
        $folder = $processors[$name].Folder
        $needed += "lib/$folder/libyoru.so", "lib/$folder/libyoruphone.so"
    }
    foreach ($name in $needed) {
        if ($names -notcontains $name) { throw "The app has no $name." }
    }
    Invoke-Tool (Join-Path $tools 'zipalign.exe') @('-c', '-P', '16', '4', $apk)
    Invoke-Tool (Join-Path $tools 'apksigner.bat') @('verify', '--min-sdk-version', '31', $apk)
}

if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
$pack = New-Folder (Join-Path $stage 'pack')

foreach ($name in $For) {
    if (-not ($KeepServer -and (Test-Path (Get-Server $name)))) { Build-Server $name }
    Build-Library $name
    $libraries = New-Folder (Join-Path $pack "lib/$($processors[$name].Folder)")
    Copy-Libraries $name $libraries
    Test-Libraries $libraries
}
Build-Resources
Build-Classes
Build-Package
Test-Package
Write-Output "$apk $([math]::Round((Get-Item $apk).Length / 1MB, 1)) MB"
