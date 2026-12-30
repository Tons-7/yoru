param(
    [switch]$Film,
    [string]$Ffmpeg = $env:YORU_FFMPEG,
    [switch]$KeepServer,
    [string]$Sdk = 'D:/android-sdk',
    [string]$Ndk = 'D:/android-sdk/ndk/30.0.16248370'
)

$ErrorActionPreference = 'Stop'
(Get-Process -Id $PID).PriorityClass = 'BelowNormal'

$phone = $PSScriptRoot
$yoru = Split-Path $phone -Parent
$target = Join-Path $phone 'target'
$stage = Join-Path $target 'apk'
$tools = Join-Path $Sdk 'build-tools/36.1.0'
$android = Join-Path $Sdk 'platforms/android-36/android.jar'
$llvm = Join-Path $Ndk 'toolchains/llvm/prebuilt/windows-x86_64'
$readelf = Join-Path $llvm 'bin/llvm-readelf.exe'
$server = Join-Path $target 'server/libyoru.so'
$library = Join-Path $target 'aarch64-linux-android/release/libyoruphone.so'
$key = Join-Path $target 'debug.keystore'
$apk = Join-Path $target 'yoru-phone.apk'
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

function Build-Server {
    New-Folder (Split-Path $server -Parent) | Out-Null
    $before = $env:CGO_ENABLED, $env:GOOS, $env:GOARCH, $env:GOFLAGS, $env:GOPROXY
    Push-Location $yoru
    try {
        $env:CGO_ENABLED, $env:GOOS, $env:GOARCH, $env:GOFLAGS, $env:GOPROXY = '0', 'android', 'arm64', '-p=6', 'off'
        Invoke-Tool 'go' @('build', '-trimpath', '-ldflags', '-s -w', '-o', $server, './cmd/yoru')
    } finally {
        $env:CGO_ENABLED, $env:GOOS, $env:GOARCH, $env:GOFLAGS, $env:GOPROXY = $before
        Pop-Location
    }
}

function Build-Library {
    $before = $env:YORU_FFMPEG
    $arguments = 'build', '--release', '--offline', '-j', '6'
    if ($Film) {
        if (-not $Ffmpeg) { throw 'The film feature needs -Ffmpeg with the Android build of FFmpeg.' }
        $env:YORU_FFMPEG = $Ffmpeg
        $arguments += '--features', 'film'
    }
    Push-Location $phone
    try { Invoke-Tool 'cargo' $arguments } finally {
        $env:YORU_FFMPEG = $before
        Pop-Location
    }
}

function Get-Needed([string]$File) {
    & $readelf -d $File | ForEach-Object { if ($_ -match 'NEEDED.*\[(.+)\]') { $Matches[1] } }
}

function Copy-Libraries([string]$Folder) {
    Copy-Item $server, $library $Folder
    if ($Film) { Copy-Item (Join-Path $Ffmpeg 'lib/*.so') $Folder }
    if (Get-ChildItem $Folder | ForEach-Object { Get-Needed $_.FullName } | Where-Object { $_ -eq 'libc++_shared.so' }) {
        Copy-Item (Join-Path $llvm 'sysroot/usr/lib/aarch64-linux-android/libc++_shared.so') $Folder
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

function Build-Classes {
    $classes = New-Folder (Join-Path $stage 'classes')
    $sources = Get-ChildItem (Join-Path $phone 'java') -Recurse -Filter *.java | ForEach-Object FullName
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
    Copy-Item (Join-Path $fonts '*.ttf') (New-Folder (Join-Path $assets 'fonts'))
    Copy-Item (Join-Path $fonts '*.txt') (New-Folder (Join-Path $assets 'licenses'))

    $aapt = Join-Path $tools 'aapt2.exe'
    $resources = Join-Path $stage 'resources.zip'
    $loose = Join-Path $stage 'loose.apk'
    $aligned = Join-Path $stage 'aligned.apk'
    Invoke-Tool $aapt @('compile', '--dir', (Join-Path $phone 'res'), '-o', $resources)
    Invoke-Tool $aapt @('link', '-I', $android, '--manifest', (Join-Path $phone 'AndroidManifest.xml'),
        '-o', $loose, $resources)
    Invoke-Tool 'jar' @('--update', '--file', $loose, '--no-manifest', '--no-compress', '-C', $pack, '.')
    Invoke-Tool (Join-Path $tools 'zipalign.exe') @('-P', '16', '-f', '4', $loose, $aligned)

    if (-not (Test-Path $key)) {
        Invoke-Tool 'keytool' @('-genkeypair', '-keystore', $key, '-storepass', 'yoru-debug', '-alias', 'yoru',
            '-keyalg', 'RSA', '-keysize', '2048', '-validity', '10000', '-dname', 'CN=Yoru debug')
    }
    Invoke-Tool (Join-Path $tools 'apksigner.bat') @('sign', '--ks', $key, '--ks-pass', 'pass:yoru-debug',
        '--v4-signing-enabled', 'false', '--out', $apk, $aligned)
}

function Test-Package {
    $names = & jar --list --file $apk
    $wrong = $names | Where-Object { $_.Contains('\') }
    if ($wrong) { throw "The app has file names with a backslash: $($wrong -join ', ')" }
    foreach ($name in 'classes.dex', 'assets/fonts/inter-latin.ttf', 'lib/arm64-v8a/libyoru.so',
        'lib/arm64-v8a/libyoruphone.so') {
        if ($names -notcontains $name) { throw "The app has no $name." }
    }
    Invoke-Tool (Join-Path $tools 'zipalign.exe') @('-c', '-P', '16', '4', $apk)
    Invoke-Tool (Join-Path $tools 'apksigner.bat') @('verify', '--min-sdk-version', '31', $apk)
}

if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
$pack = New-Folder (Join-Path $stage 'pack')
$libraries = New-Folder (Join-Path $pack 'lib/arm64-v8a')

if (-not ($KeepServer -and (Test-Path $server))) { Build-Server }
Build-Library
Copy-Libraries $libraries
Test-Libraries $libraries
Build-Classes
Build-Package
Test-Package
Write-Output "$apk $([math]::Round((Get-Item $apk).Length / 1MB, 1)) MB"
