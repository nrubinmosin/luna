#Requires -Version 7.4
# What Assert-ToolchainPins refuses in the environment image's recipe, on a
# copy of the files it reads.
. "$PSScriptRoot/lib.ps1"

$source = $RepoRoot
$RepoRoot = Join-Path $source "test-build/toolchain-pins-$([guid]::NewGuid().ToString('n'))"
$recipe = 'docker/env-luna/Dockerfile'
$client = 'scripts/docker-proxy-build-test.ps1'
$files = @('src-tauri/rust-toolchain.toml', 'src-tauri/Cargo.toml', $recipe, $client) +
    @(Get-ChildItem (Join-Path $source 'docker') -Filter *.Dockerfile | ForEach-Object { "docker/$($_.Name)" })

function Assert-Refused([string]$File, [string]$Pattern, [string]$Replacement, [string]$Message) {
    $path = Join-Path $RepoRoot $File
    $text = Get-Content -LiteralPath $path -Raw
    $changed = $text -creplace $Pattern, $Replacement
    if ($changed -ceq $text) { throw "Nothing in $File matches $Pattern" }
    Set-Content -LiteralPath $path -Value $changed -NoNewline
    try {
        $said = try { Assert-ToolchainPins 6>$null; '' } catch { "$_" }
        if (-not $said.Contains($Message)) { throw "Expected a refusal with '$Message', got '$said'" }
    } finally {
        Set-Content -LiteralPath $path -Value $text -NoNewline
    }
}

try {
    foreach ($file in $files) {
        $copy = Join-Path $RepoRoot $file
        New-Item -ItemType Directory -Force (Split-Path -Parent $copy) | Out-Null
        Copy-Item -LiteralPath (Join-Path $source $file) -Destination $copy
    }
    Assert-ToolchainPins 6>$null
    foreach ($stage in 'AS tls', 'AS plugins') {
        Assert-Refused $recipe "@sha256:[0-9a-f]{64} $stage" " $stage" 'with no @sha256: digest'
    }
    Assert-Refused $recipe '(?m)^(FROM debian:\S+?)@sha256:[0-9a-f]{64}' '$1' 'with no @sha256: digest'
    Assert-Refused $recipe '[0-9a-f]{64} AS plugins' "$('0' * 64) AS plugins" 'is not the plugins image'
    Assert-Refused $client "(?m)^(\`$client = 'docker:)" '${1}1-' 'is not the plugins image'
} finally {
    Remove-Item -LiteralPath $RepoRoot -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Output 'toolchain pin tests passed'
