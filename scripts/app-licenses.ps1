[CmdletBinding()]
param([Parameter(Mandatory)][string]$Out, [string]$Target = 'x86_64-pc-windows-msvc')

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$app = Join-Path $root 'desktop'
$phone = $Target -like '*android*'
$utf8 = New-Object System.Text.UTF8Encoding $false

function Read-Notice($file) {
    ([IO.File]::ReadAllText($file) -replace "`r`n", "`n").Trim()
}

Push-Location $(if ($phone) { Join-Path $root 'phone' } else { $app })
try {
    [Console]::OutputEncoding = $utf8
    $told = cargo metadata --format-version 1 --locked --offline --filter-platform $Target
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
} finally {
    Pop-Location
}
$all = $told | ConvertFrom-Json
$used = @{}
$all.resolve.nodes | ForEach-Object { $used[$_.id] = $true }
$packages = $all.packages | Where-Object { ($_.source -or $_.name -in 'gpui-fast-linux', 'taffy') -and $used[$_.id] } | Sort-Object name, version

$texts = [ordered]@{}
$bare = @()
foreach ($package in $packages) {
    $folder = Split-Path $package.manifest_path -Parent
    $label = "$($package.name) $($package.version)"
    $files = @(Get-ChildItem $folder -File | Where-Object { $_.Name -match '^(LICEN[SC]E|COPYING|NOTICE|UNLICENSE)' } | Sort-Object Name)
    if (-not $files) {
        $where = if ($package.repository) { " $($package.repository)" } else { '' }
        $bare += "$label, $($package.license)$where"
        continue
    }
    foreach ($file in $files) {
        $text = Read-Notice $file.FullName
        if (-not $text) { continue }
        if (-not $texts.Contains($text)) { $texts[$text] = New-Object System.Collections.Generic.List[string] }
        if (-not $texts[$text].Contains($label)) { $texts[$text].Add($label) }
    }
}

$line = '-' * 70
$parts = New-Object System.Collections.Generic.List[string]
$parts.Add("Software inside the Yoru $(if ($phone) { 'app for Android' } else { 'desktop app' })`n`nLICENSE.md covers Yoru itself. These parts keep their own licenses.")
foreach ($own in @(
        @('FreeType', 'desktop/native/vendor/freetype/FTL.TXT'),
        @('FriBidi (LGPL-2.1-or-later)', 'desktop/native/vendor/fribidi/COPYING'),
        @('HarfBuzz', 'desktop/native/vendor/harfbuzz/COPYING'),
        @('libass', 'desktop/native/vendor/libass/COPYING'),
        @('Anime4K', 'desktop/src/video/sharp.license.txt'),
        @('Inter', 'desktop/assets/fonts/inter-license.txt'),
        @('Outfit', 'desktop/assets/fonts/outfit-license.txt'),
        @('Lucide icons', 'desktop/assets/icons/license.txt'))) {
    $file = Join-Path $root $own[1]
    if (-not (Test-Path $file)) { throw "$($own[0]): $file is missing" }
    $parts.Add("$($own[0])`n`n$(Read-Notice $file)")
}
if ($Target -notlike '*windows*') {
    $engine = 'NOTICE', 'LICENSE' | ForEach-Object { Read-Notice (Join-Path $app "vendor\flyhigh\$_") }
    $parts.Add("FlyHigh Engine, smooth motion`n`n$($engine -join "`n`n")")
}
$fetched = @'
Parts Yoru downloads when you ask for them

They are not in this download. Each comes from its own makers, under its own license.

FFmpeg libraries, used by Yoru's player
    LGPL-2.1-or-later. Yoru loads them as separate files; put your own build of
    the same version in the bin folder to replace them.
    License text: https://www.gnu.org/licenses/old-licenses/lgpl-2.1.txt
    Source: https://ffmpeg.org/download.html
    Build: https://github.com/BtbN/FFmpeg-Builds

FlyHigh Engine, smooth motion
    Apache License 2.0; its model is under CC BY-NC 4.0.
    License texts: https://www.apache.org/licenses/LICENSE-2.0
    and https://creativecommons.org/licenses/by-nc/4.0/legalcode
    Source: https://github.com/Tons-7/flyhigh-engine
'@
if ($phone) {
    $parts.Add((@(
                "FFmpeg libraries, used by Yoru's player", ''
                'LGPL-2.1-or-later. Its license is in FFmpeg.txt, and how it was made is in "FFmpeg source.txt".') -join "`n"))
} elseif ($Target -like '*windows*') {
    $parts.Add("Microsoft Visual C++ Runtime (vcruntime140.dll)`n`nCopyright Microsoft Corporation. Passed on unchanged, as the Visual Studio license allows.")
    $parts.Add("Microsoft Edge WebView2 loader`n`n$(Read-Notice (Join-Path $PSScriptRoot 'webview2-license.txt'))")
    $parts.Add($fetched.Replace("`r`n", "`n"))
} else {
    $parts.Add((@(
                "FlyHigh's model, which Yoru downloads when you ask for smooth motion", ''
                'It is not in this download. CC BY-NC 4.0, by getflyhigh.'
                'License text: https://creativecommons.org/licenses/by-nc/4.0/legalcode'
                'Source: https://github.com/Tons-7/flyhigh-engine') -join "`n"))
}
$parts.Add((@(
            'Rust standard library', ''
            'MIT OR Apache-2.0. Copyright (c) The Rust Project Contributors.'
            'License texts: https://github.com/rust-lang/rust/blob/main/LICENSE-MIT'
            'and https://www.apache.org/licenses/LICENSE-2.0'
            'Source: https://github.com/rust-lang/rust') -join "`n"))
foreach ($entry in $texts.GetEnumerator()) { $parts.Add("$($entry.Value -join ', ')`n`n$($entry.Key)") }
if ($bare) { $parts.Add("Rust packages that name their license without a copy of its text`n`n$($bare -join "`n")") }

$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
[IO.File]::WriteAllText($Out, (($parts -join "`n`n$line`n`n") + "`n"), $utf8)
Write-Host "wrote $Out ($(@($packages).Count) packages, $($bare.Count) without a text)" -ForegroundColor Green
