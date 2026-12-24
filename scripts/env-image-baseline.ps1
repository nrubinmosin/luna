#Requires -Version 7.4
param(
    [Parameter(Mandatory)][string]$Tag,
    [Parameter(Mandatory)][string]$Asset,
    [Parameter(Mandatory)][string]$PublicKey,
    [Parameter(Mandatory)][string]$Out
)
. "$PSScriptRoot/lib.ps1"
. "$PSScriptRoot/env-image-verify.ps1"
$version = Get-EnvImageVersion $Tag
$assetFile = Get-Item -LiteralPath $Asset
$keyFile = Get-Item -LiteralPath $PublicKey
if ($assetFile.PSIsContainer -or $assetFile.Length -gt 4096 -or $keyFile.PSIsContainer -or $keyFile.Length -gt 128) {
    throw 'Baseline preparation inputs exceed their allowed sizes'
}
if (Test-Path -LiteralPath $Out) { throw 'Baseline preparation output already exists' }
$stage = "test-build/image-baseline-$([guid]::NewGuid().ToString('n'))"
$directory = Join-Path $RepoRoot $stage
New-Item -ItemType Directory -Path $directory -Force | Out-Null
$descriptor = Join-Path $directory 'descriptor.json'
$key = Join-Path $directory 'key.txt'
try {
    Copy-Item -LiteralPath $assetFile.FullName -Destination $descriptor
    Copy-Item -LiteralPath $keyFile.FullName -Destination $key
    $result = Use-BuildLock {
        $image = Build-Image luna-linuxcheck linux-check.Dockerfile
        $stamp = Get-BuildStamp
        # The target volume is every checkout's (lib.ps1 Invoke-LinuxCargo): the
        # crates are built anew from this one's sources.
        Invoke-LinuxCargo 'prepare environment image baseline' $stamp $image @"
cargo clean --locked -p luna -p luna-window -p luna-docker-proxy
cargo run --locked --example prepare-environment-image -- env-v$version /app/$stage/descriptor.json /app/$stage/key.txt
"@
    }
    $json = $result -join "`n"
    $null = $json | ConvertFrom-Json
    [IO.File]::WriteAllText([IO.Path]::GetFullPath($Out), "$json`n")
} finally {
    Remove-Item -LiteralPath $descriptor, $key -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $directory
}
