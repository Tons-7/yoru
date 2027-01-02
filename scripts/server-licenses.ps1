[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Out,
    [Parameter(Mandatory)][ValidatePattern('^[a-z0-9]+/[a-z0-9]+$')][string]$Target
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$web = Join-Path $root 'web'
$utf8 = New-Object System.Text.UTF8Encoding $false
$line = '-' * 70

$withoutText = @{
    'github.com/yeqown/reedsolomon' = 'MIT, Copyright (c) 2026 yeqown, https://github.com/yeqown/reedsolomon'
    'abslink'                       = 'Apache-2.0, by ThaUnknown, https://github.com/ThaUnknown/abslink'
    'lfa-ponyfill'                  = 'MIT, by ThaUnknown, https://github.com/ThaUnknown/lfa-ponyfill'
    'throughput'                    = 'MIT, by ThaUnknown, https://github.com/ThaUnknown/throughput'
}
$mit = @'
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
'@

function Read-Notice($file) {
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "$file is missing" }
    $text = ([IO.File]::ReadAllText($file) -replace "`r`n", "`n").Trim()
    if (-not $text) { throw "$file is empty" }
    $text
}

function Find-Notices($folder) {
    @(Get-ChildItem -LiteralPath $folder -File | Where-Object {
            $_.Name -match '^(LICEN[SC]E|COPYING|COPYRIGHT|NOTICE|UNLICEN[SC]E|PATENTS)' -and $_.Extension -notmatch '^\.(go|js|ts)$'
        } | Sort-Object Name | ForEach-Object { $_.FullName })
}

$texts = [ordered]@{}
$bare = New-Object System.Collections.Generic.List[string]

function Add-Notices($name, $version, $files) {
    $label = "$name $version"
    $files = @($files | Where-Object { $_ })
    if (-not ($files | Where-Object { (Split-Path $_ -Leaf) -match '^(LICEN[SC]E|COPYING|UNLICEN[SC]E)' })) {
        if (-not $withoutText.ContainsKey($name)) { throw "$label has no license file; look its license up and name it in scripts/server-licenses.ps1" }
        $bare.Add("$label, $($withoutText[$name])")
    }
    foreach ($file in $files) {
        $text = Read-Notice $file
        if (-not $texts.Contains($text)) { $texts[$text] = New-Object System.Collections.Generic.List[string] }
        if (-not $texts[$text].Contains($label)) { $texts[$text].Add($label) }
    }
}

function Get-Modules {
    $goos, $goarch = $Target -split '/'
    $wanted = @{ GOOS = $goos; GOARCH = $goarch; GOPROXY = 'off'; CGO_ENABLED = $(if ($goos -eq 'android') { '1' } else { '0' }) }
    $was = @{}
    foreach ($name in $wanted.Keys) {
        $was[$name] = [Environment]::GetEnvironmentVariable($name)
        [Environment]::SetEnvironmentVariable($name, $wanted[$name])
    }
    try {
        $format = '{{if .Module}}{{if not .Module.Main}}{{.Module.Path}}|{{.Module.Version}}|{{.Module.Dir}}|{{.Dir}}{{end}}{{end}}'
        $told = go -C $root list -deps -f $format ./cmd/yoru
        if ($LASTEXITCODE -ne 0) { throw "go list failed for $Target; get the modules first with: go mod download" }
    } finally {
        foreach ($name in $was.Keys) { [Environment]::SetEnvironmentVariable($name, $was[$name]) }
    }
    $modules = [ordered]@{}
    foreach ($entry in $told | Where-Object { $_ } | Sort-Object -Unique) {
        $path, $version, $top, $folder = $entry -split '\|'
        if (-not $top) { throw "$path $version is not in the module cache; get it with: go mod download" }
        if (-not $modules.Contains($path)) { $modules[$path] = @{ Version = $version; Files = New-Object System.Collections.Generic.List[string] } }
        while ($true) {
            foreach ($file in Find-Notices $folder) {
                if (-not $modules[$path].Files.Contains($file)) { $modules[$path].Files.Add($file) }
            }
            if ($folder.Length -le $top.Length) { break }
            $folder = Split-Path $folder -Parent
        }
    }
    if (-not $modules.Count) { throw 'go list named no modules' }
    $modules
}

function Get-WebPackages {
    if (-not (Test-Path (Join-Path $web 'node_modules'))) { throw 'web/node_modules is missing; get it with: pnpm install --frozen-lockfile' }
    $encoding = [Console]::OutputEncoding
    Push-Location $web
    try {
        [Console]::OutputEncoding = $utf8
        $told = pnpm licenses list --prod --json
        if ($LASTEXITCODE -ne 0) { throw 'pnpm licenses list failed' }
    } finally {
        [Console]::OutputEncoding = $encoding
        Pop-Location
    }
    $groups = ($told -join "`n") | ConvertFrom-Json
    foreach ($group in $groups.PSObject.Properties) {
        foreach ($package in $group.Value) {
            foreach ($folder in $package.paths) {
                if (-not (Test-Path -LiteralPath $folder)) { throw "$($package.name) is not in $folder; get it with: pnpm install --frozen-lockfile" }
                $about = [IO.File]::ReadAllText((Join-Path $folder 'package.json')) | ConvertFrom-Json
                [pscustomobject]@{ Name = $about.name; Version = $about.version; Folder = $folder }
            }
        }
    }
    $styles = Join-Path $web 'node_modules/tailwindcss'
    $about = [IO.File]::ReadAllText((Join-Path $styles 'package.json')) | ConvertFrom-Json
    [pscustomobject]@{ Name = $about.name; Version = $about.version; Folder = $styles }
}

$parts = New-Object System.Collections.Generic.List[string]
$engine = Read-Notice (Join-Path $root 'internal/bt/LICENSE')
$parts.Add("$(Read-Notice (Join-Path $PSScriptRoot 'THIRD-PARTY.txt'))`n`n$engine")

$modules = Get-Modules
foreach ($path in $modules.Keys) { Add-Notices $path $modules[$path].Version $modules[$path].Files }

$replaced = 'rvfc-polyfill'
if (-not [IO.File]::ReadAllText((Join-Path $web 'vite.config.ts')).Contains("'$replaced': fileURLToPath")) { throw "web/vite.config.ts no longer replaces $replaced, which is GPL-3.0 and can't be shipped" }
$packages = @(Get-WebPackages | Where-Object { $_.Name -ne $replaced } | Sort-Object Name, Version -Unique)
$shared = @($packages | Where-Object { ([IO.File]::ReadAllText((Join-Path $_.Folder 'package.json')) | ConvertFrom-Json).license -match '^(A|L)?GPL' } | Where-Object { $_.Name -ne 'jassub' })
if ($shared.Count) { throw "$($shared.Name -join ', ') can't be shipped with Yoru's license" }
$direct = ([IO.File]::ReadAllText((Join-Path $web 'package.json')) | ConvertFrom-Json).dependencies.PSObject.Properties.Name
foreach ($name in $direct) {
    if (@($packages | ForEach-Object { $_.Name }) -notcontains $name) { throw "$name is in web/package.json but pnpm did not list it" }
}
foreach ($package in $packages) { Add-Notices $package.Name $package.Version (Find-Notices $package.Folder) }

$goroot = go -C $root env GOROOT
if ($LASTEXITCODE -ne 0) { throw 'go env failed' }
$parts.Add("Go`n`n$(Read-Notice (Join-Path $goroot 'LICENSE'))")
foreach ($entry in $texts.GetEnumerator()) { $parts.Add("$($entry.Value -join ', ')`n`n$($entry.Key)") }
foreach ($inside in @(
        @('libass', 'libass/COPYING'),
        @('FreeType', 'freetype/FTL.TXT'),
        @('FriBidi (LGPL-2.1-or-later)', 'fribidi/COPYING'),
        @('HarfBuzz', 'harfbuzz/COPYING'))) {
    $parts.Add("$($inside[0]), inside JASSUB`n`n$(Read-Notice (Join-Path $root "desktop/native/vendor/$($inside[1])"))")
}
if ($bare.Count) {
    $parts.Add("Packages that name their license without a copy of its text`n`n$($bare -join "`n")`n`nThe MIT License:`n`n$($mit -replace "`r`n", "`n")")
}

$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
[IO.File]::WriteAllText($Out, (($parts -join "`n`n$line`n`n") + "`n"), $utf8)
Write-Host "wrote $Out ($($modules.Count) Go modules, $($packages.Count) web packages, $($bare.Count) without a text)" -ForegroundColor Green
