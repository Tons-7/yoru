param([Parameter(Mandatory)][string]$Version)

$ErrorActionPreference = 'Stop'
$tag = if ($Version.StartsWith('v')) { $Version } else { "v$Version" }
$plain = $tag.Substring(1)
$web = "flyhigh-$tag-web.tar.gz"
$app = "flyhigh-$tag-windows-x86_64.zip"
$fork = 'Tons-7/flyhigh-engine'
$upstream = 'getflyhigh/flyhigh-engine'
$root = Split-Path $PSScriptRoot -Parent

gh repo sync $fork
if ($LASTEXITCODE -ne 0) { throw "could not sync $fork with $upstream" }

function Get-AssetSum($repo, $asset) {
  $rows = gh release view $tag -R $repo --json assets --jq '.assets[] | [.name, .digest] | @tsv'
  foreach ($row in $rows) {
    $name, $digest = $row -split "`t"
    if ($name -eq $asset) {
      if (-not $digest) { throw "$repo $tag lists $asset without a digest" }
      return ($digest -replace '^sha256:', '').ToLower()
    }
  }
  return $null
}

$dir = Join-Path ([IO.Path]::GetTempPath()) "flyhigh-$plain"
if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
New-Item -ItemType Directory -Force $dir | Out-Null

$sums = @{}
foreach ($asset in $web, $app) {
  $sum = Get-AssetSum $upstream $asset
  if (-not $sum) { throw "$upstream $tag has no $asset" }
  gh release download $tag -R $upstream -p $asset -D $dir
  if ($LASTEXITCODE -ne 0) { throw "could not download $asset" }
  $got = (Get-FileHash (Join-Path $dir $asset) -Algorithm SHA256).Hash.ToLower()
  if ($got -ne $sum) { throw "checksum mismatch in ${asset}: downloaded $got, GitHub says $sum" }
  $sums[$asset] = $sum
}

$forkTags = gh release list -R $fork --limit 1000 --json tagName --jq '.[].tagName'
if ($LASTEXITCODE -ne 0) { throw "could not list the releases of $fork" }
if ($forkTags -notcontains $tag) {
  $notes = "Unmodified copy of the $tag packages from $upstream, kept so Yoru can always fetch the version it is pinned to. Code: Apache-2.0. Model weights: CC BY-NC 4.0 (see models/WEIGHTS_LICENSE.md inside)."
  gh release create $tag -R $fork --title "$tag (unmodified)" --notes $notes (Join-Path $dir $web) (Join-Path $dir $app)
  if ($LASTEXITCODE -ne 0) { throw "could not create the $tag release on $fork" }
}
foreach ($asset in $web, $app) {
  $there = Get-AssetSum $fork $asset
  if (-not $there) {
    gh release upload $tag -R $fork (Join-Path $dir $asset)
    if ($LASTEXITCODE -ne 0) { throw "could not put $asset on $fork" }
    $there = Get-AssetSum $fork $asset
  }
  if ($there -ne $sums[$asset]) { throw "the fork's $asset differs from upstream's" }
}

& "$env:SystemRoot\System32\tar.exe" -xzf (Join-Path $dir $web) -C $dir
if ($LASTEXITCODE -ne 0) { throw "could not unpack $web" }
$types = Get-ChildItem $dir -Recurse -Filter 'flyhigh_web.d.ts' | Select-Object -First 1
if (-not $types) { throw "$web has no flyhigh_web.d.ts" }
Copy-Item $types.FullName (Join-Path $root 'web/src/player/flyhigh_web.d.ts') -Force

$sources = Join-Path $root 'internal/deps/sources.go'
$text = [IO.File]::ReadAllText($sources)
foreach ($pin in @('FlyHighVersion', $plain), @('flyhighDigest', $sums[$web]), @('motionDigest', $sums[$app])) {
  $name, $value = $pin
  $at = [regex]"($name\s*=\s*`")[^`"]*(`")"
  if (-not $at.IsMatch($text)) { throw "$name not found in $sources" }
  $text = $at.Replace($text, "`${1}$value`${2}", 1)
  if (-not $at.Match($text).Value.Contains("`"$value`"")) { throw "$name in $sources was not updated" }
}
[IO.File]::WriteAllText($sources, $text)

Remove-Item -Recurse -Force $dir
"FlyHigh pinned to $tag for the browser ($($sums[$web])) and the Windows app ($($sums[$app])), types updated."
"Next: bring desktop/vendor/flyhigh to $tag too; the Mac, Linux and Android apps use that copy."
"Then: go test ./internal/deps/ ./internal/server/, pnpm typecheck in web/, the smooth motion checks, and watch an episode in the browser and in the app."
