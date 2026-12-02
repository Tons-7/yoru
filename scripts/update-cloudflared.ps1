param([string]$Version)

$ErrorActionPreference = 'Stop'
$repo = 'cloudflare/cloudflared'
$sources = Join-Path (Split-Path $PSScriptRoot -Parent) 'internal/deps/sources.go'

if (-not $Version) {
  $Version = gh release view -R $repo --json tagName --jq .tagName
  if ($LASTEXITCODE -ne 0 -or -not $Version) { throw "could not read the latest release of $repo" }
}

$digests = @{}
$rows = gh release view $Version -R $repo --json assets --jq '.assets[] | [.name, .digest] | @tsv'
if ($LASTEXITCODE -ne 0) { throw "$repo has no release $Version" }
foreach ($row in $rows) {
  $name, $digest = $row -split "`t"
  if ($digest -match '^sha256:([0-9a-f]{64})$') { $digests[$name] = $Matches[1] }
}

$text = [IO.File]::ReadAllText($sources)
$pinned = [regex]'\{"(cloudflared-[^"]+)", "[0-9a-f]{64}"\}'
$names = $pinned.Matches($text) | ForEach-Object { $_.Groups[1].Value } | Sort-Object -Unique
if (-not $names) { throw "no pinned cloudflared builds in $sources" }
foreach ($name in $names) {
  if (-not $digests[$name]) { throw "$repo $Version lists $name without a digest, or not at all" }
  $text = [regex]::Replace($text, '\{"' + [regex]::Escape($name) + '", "[0-9a-f]{64}"\}', "{`"$name`", `"$($digests[$name])`"}")
}
$versionAt = [regex]'(CloudflaredVersion = ")[^"]*(")'
if (-not $versionAt.IsMatch($text)) { throw "CloudflaredVersion not found in $sources" }
$text = $versionAt.Replace($text, "`${1}$Version`${2}", 1)
[IO.File]::WriteAllText($sources, $text)

"cloudflared pinned to $Version ($($names.Count) builds)."
"Next: go test ./internal/deps/ ./internal/server/, then open a room."
