#Requires -Version 7.4
param(
    [Parameter(Mandatory)][string]$Out,
    [string]$MinLuna = (Get-Content "$PSScriptRoot/../docker/env-luna/min-luna.txt" -Raw).Trim(),
    [string]$OpenSsl = 'openssl'
)
. "$PSScriptRoot/env-image-verify.ps1"
$nonce = [guid]::NewGuid().ToString('n')
$name = "env-image-$nonce-luna-test"
$tag = "env-luna:$name"
$work = New-Item -ItemType Directory -Path (Join-Path $Out $name)
$metadata = Join-Path $work.FullName 'metadata.json'
$manifest = Join-Path $work.FullName $EnvImageAsset
$id = $null
try {
    $build = @('buildx', 'build', '--platform', $EnvImagePlatform, '--provenance=false', '--sbom=false', '--load',
        '--label', "org.opencontainers.image.source=https://github.com/$EnvImageSource",
        '--label', "io.github.nrubinmosin.luna.image-dry-run=$nonce", '--metadata-file', $metadata,
        '--tag', $tag, "$PSScriptRoot/../docker/env-luna")
    docker @build
    if ($LASTEXITCODE) { throw 'The environment image dry-run build failed' }
    $local = docker image inspect --format '{{json .}}' $tag | ConvertFrom-Json -AsHashtable
    if ($LASTEXITCODE -or $local.Config.Labels['io.github.nrubinmosin.luna.image-dry-run'] -cne $nonce) {
        throw 'Docker loaded an unexpected image during the dry run'
    }
    Assert-EnvImageDigest $local.Id
    $id = $local.Id
    $digest = Get-EnvImageDigest $metadata
    if ($local.Os -cne 'linux' -or $local.Architecture -cne 'amd64' -or
        ($local.Contains('Descriptor') -and $local.Descriptor.digest -cne $digest)) {
        throw 'The attestation subject is not the loaded platform manifest'
    }
    Test-EnvImageRecipe $tag $name
    Assert-EnvImageSubject @{
        predicateType = 'https://slsa.dev/provenance/v1'
        subject = @(@{ name = $EnvImageRepository; digest = @{ sha256 = $digest.Substring(7) } })
    } $digest
    & "$PSScriptRoot/env-image-manifest.ps1" -Tag env-v1 -Digest $digest -MinLuna $MinLuna -Out $manifest -Throwaway -OpenSsl $OpenSsl
    Write-Output "Dry run verified manifest subject $EnvImageRepository@$digest; nothing published or attested"
} finally {
    if ($id) {
        $observed = docker image inspect --format '{{.Id}}' $tag
        if ($LASTEXITCODE -eq 0 -and $observed -ceq $id) {
            docker image rm $id
            if ($LASTEXITCODE) { Write-Warning "Left Docker image $tag ($id)" }
        } else { Write-Warning "Did not remove unconfirmed Docker image $tag ($id)" }
    }
    Remove-Item -LiteralPath $metadata, $manifest -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $work.FullName
}
