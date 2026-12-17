#Requires -Version 7.4
param(
    [Parameter(Mandatory)][string]$Out,
    [string]$MinLuna = (Get-Content "$PSScriptRoot/../docker/env-luna/min-luna.txt" -Raw).Trim(),
    [string]$OpenSsl = 'openssl',
    [switch]$RecipeOnly
)
. "$PSScriptRoot/env-image-verify.ps1"
$nonce = [guid]::NewGuid().ToString('n')
$name = "env-image-$nonce-luna-test"
$tag = "env-luna:$name"
$work = New-Item -ItemType Directory -Path (Join-Path $Out $name)
$metadata = Join-Path $work.FullName 'metadata.json'
$manifest = Join-Path $work.FullName $EnvImageAsset
$sbom = Join-Path $work.FullName 'environment-image.spdx.json'
$badContext = Join-Path $work.FullName 'bad-snapshot'
$recipeFiles = @('Dockerfile', 'entrypoint.sh', 'init-volume.sh', 'install-core.sh', 'install-tools.sh', 'inrelease.sha256')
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
    Test-EnvImageRecipe $tag $name $work.FullName
    & "$PSScriptRoot/env-image-manifest.ps1" -Tag env-v1 -Digest $digest -MinLuna $MinLuna -Out $manifest -Throwaway -OpenSsl $OpenSsl
    if (!$RecipeOnly) {
        & "$PSScriptRoot/env-image-sbom.ps1" -Reference $tag -Out $sbom
        # This public OCI fixture was attested by its own release workflow.
        # Use the same Sigstore and subject checks as signing, but never run
        # the fixture image or give its issuer access to the release key.
        Assert-EnvImageAttestation 'ghcr.io/tekmora/diallak' 'tekmora/diallak' `
            'tekmora/diallak/.github/workflows/release-image.yml' 'refs/tags/v0.1.1' `
            '2470b87c680300a986e44d7557473482925f38b3' 'sha256:65aacd457c9df4cd331c7ad356e9410ee241e188b36feb9d76b2b26eb2fa4e01'
        Write-Output 'Verified independent OCI build provenance with gh'

        # An authentic signed index from a different snapshot is not the
        # pinned one. Simulate that mismatch against the real APT build.
        New-Item -ItemType Directory -Path $badContext | Out-Null
        $recipe = "$PSScriptRoot/../docker/env-luna"
        foreach ($file in $recipeFiles) {
            Copy-Item -LiteralPath (Join-Path $recipe $file) -Destination $badContext
        }
        $pins = Join-Path $badContext 'inrelease.sha256'
        $pinned = Get-Content -LiteralPath $pins -Raw
        [IO.File]::WriteAllText($pins, ($pinned -creplace '\A[0-9a-f]{64}', ('0' * 64)))
        $badBuild = docker buildx build --platform $EnvImagePlatform --provenance=false --sbom=false --progress plain $badContext 2>&1
        if ($LASTEXITCODE -eq 0 -or ($badBuild -join "`n") -cnotmatch 'trixie_InRelease: FAILED') {
            $badBuild | Out-Host
            throw 'The build did not reject the mismatched signed Debian index'
        }
        Write-Output 'Rejected the mismatched signed Debian index before installing packages'
    }
    Write-Output "Dry run verified local manifest $EnvImageRepository@$digest; nothing published or attested"
} finally {
    if ($id) {
        $observed = docker image inspect --format '{{.Id}}' $tag
        if ($LASTEXITCODE -eq 0 -and $observed -ceq $id) {
            docker image rm $id
            if ($LASTEXITCODE) { Write-Warning "Left Docker image $tag ($id)" }
        } else { Write-Warning "Did not remove unconfirmed Docker image $tag ($id)" }
    }
    Remove-Item -LiteralPath $metadata, $manifest, $sbom -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $badContext) {
        foreach ($file in $recipeFiles) {
            Remove-Item -LiteralPath (Join-Path $badContext $file) -ErrorAction SilentlyContinue
        }
        Remove-Item -LiteralPath $badContext
    }
    Remove-Item -LiteralPath $work.FullName
}
