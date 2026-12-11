#Requires -Version 7.4
# This recorder is a native child process. Nothing here opens the Docker socket.
param([switch]$Recorder)

if ($Recorder) {
    ConvertTo-Json -Compress -InputObject @($args)
    exit
}

$guardArgs = @('fixture-host', '--guard-fixture-flag')
$ps = Join-Path $PSHOME 'pwsh'
if ($IsWindows) { $ps += '.exe' }
$json = & $ps -NoProfile -File $PSCommandPath -Recorder run --hostname @guardArgs fixture-image
if ($LASTEXITCODE) { throw "Native recorder failed with exit code $LASTEXITCODE" }
$recorded = ConvertFrom-Json -InputObject $json -NoEnumerate
$expected = @('run', '--hostname', 'fixture-host', '--guard-fixture-flag', 'fixture-image')
if (($recorded -join '|') -cne ($expected -join '|')) {
    throw "Splat did not produce the native argv the guard fixture checks: $json"
}
Write-Output 'PowerShell splat expands to multiple native Docker-shaped arguments'
