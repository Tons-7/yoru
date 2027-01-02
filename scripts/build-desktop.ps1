[CmdletBinding()]
param(
    [string]$Out,
    [string]$Version,
    [string]$TargetDir
)

$ErrorActionPreference = 'Continue'
$root = Split-Path $PSScriptRoot -Parent
$app = Join-Path $root 'desktop'

function Fail($message) {
    Write-Host $message -ForegroundColor Red
    exit 1
}

if ($Version -and $Version -notmatch '^\d{4}\.\d{2}\.\d{2}(\.\d+)?$') { Fail "version $Version is not yyyy.MM.dd or yyyy.MM.dd.N" }
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { Fail 'cargo is missing: install Rust from https://rustup.rs' }
if (-not $TargetDir) { $TargetDir = Join-Path $app 'target' }
if (-not $Out) { $Out = Join-Path $root 'yoru-desktop.exe' }
$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)

Write-Host '==> desktop app' -ForegroundColor Cyan
$was = @{ CARGO_TARGET_DIR = $env:CARGO_TARGET_DIR; YORU_APP_VERSION = $env:YORU_APP_VERSION }
$env:CARGO_TARGET_DIR = $TargetDir
$env:YORU_APP_VERSION = $Version
Push-Location $app
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { Fail 'cargo build failed' }
} finally {
    Pop-Location
    foreach ($name in $was.Keys) {
        if ($null -eq $was[$name]) { Remove-Item "Env:$name" -ErrorAction SilentlyContinue } else { Set-Item "Env:$name" $was[$name] }
    }
}

$built = Join-Path $TargetDir 'release\yoru-desktop.exe'
if (-not (Test-Path $built)) { Fail "yoru-desktop.exe not found at $built" }
$inside = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($built))
if ($inside.IndexOf('VCRUNTIME140', [StringComparison]::OrdinalIgnoreCase) -ge 0) { Fail 'the app needs the Visual C++ runtime, which many PCs lack; desktop/.cargo/config.toml should build it in' }
if ($Version) {
    $told = (& $built --version | Out-String).Trim()
    if ($told -ne $Version) { Fail "the app says it is version '$told', not $Version" }
}
Copy-Item $built $Out -Force
$size = [math]::Round((Get-Item $Out).Length / 1MB, 1)
Write-Host "built $Out ($size MB)" -ForegroundColor Green
