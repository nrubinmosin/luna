# Dot-sourced by the image workflow and by maintainers verifying a release.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$EnvImageRepository = 'ghcr.io/nrubinmosin/env-luna'
$EnvImageSource = 'nrubinmosin/luna'
$EnvImagePlatform = 'linux/amd64'
$EnvImageMediaTypes = @('application/vnd.oci.image.manifest.v1+json', 'application/vnd.docker.distribution.manifest.v2+json')
$EnvImageAsset = 'environment-image.json'

function Get-EnvImageVersion([string]$Tag) {
    [uint32]$version = 0
    if ($Tag -cnotmatch '\Aenv-v[1-9][0-9]{0,9}\z' -or
        -not [uint32]::TryParse($Tag.Substring(5), [ref]$version)) {
        throw 'Expected an entire env-v<N> tag with a positive 32-bit image version'
    }
    $version
}

function Assert-EnvImageDigest([string]$Digest) {
    if ($Digest -cnotmatch '\Asha256:[0-9a-f]{64}\z') { throw 'Expected a canonical SHA-256 manifest digest' }
}

function Get-EnvImageDigest([string]$MetadataPath) {
    $meta = Get-Content -LiteralPath $MetadataPath -Raw | ConvertFrom-Json -AsHashtable
    $digest = $meta['containerimage.digest']
    $descriptor = $meta['containerimage.descriptor']
    if ($null -eq $descriptor) {
        throw "Buildx exported no manifest descriptor. Docker's classic image store can cause this. Enable the containerd image store (see docs/releasing.md)."
    }
    Assert-EnvImageDigest $digest
    if ($descriptor.digest -cne $digest -or $descriptor.mediaType -cnotin $EnvImageMediaTypes) {
        throw 'Buildx did not export a single platform manifest'
    }
    $digest
}

function Assert-EnvImageSubject($Statement, [string]$Digest, [string]$Repository = $EnvImageRepository) {
    Assert-EnvImageDigest $Digest
    $subject = @($Statement.subject)
    if ($Statement.predicateType -cne 'https://slsa.dev/provenance/v1' -or $subject.Count -ne 1 -or
        $subject[0].name -cne $Repository -or $subject[0].digest.sha256 -cne $Digest.Substring(7)) {
        throw 'The verified provenance has the wrong subject'
    }
}

function Assert-EnvImageAttestation(
    [string]$Repository, [string]$SourceRepo, [string]$Workflow, [string]$SourceRef, [string]$Commit, [string]$Digest
) {
    Assert-EnvImageDigest $Digest
    if ($Commit -cnotmatch '\A[0-9a-f]{40}\z') { throw 'Expected the release source commit SHA' }
    $proof = gh attestation verify "oci://$Repository@$Digest" --repo $SourceRepo `
        --signer-workflow $Workflow --source-ref $SourceRef `
        --source-digest $Commit --deny-self-hosted-runners --format json
    if ($LASTEXITCODE) { throw 'Environment image provenance verification failed' }
    $verified = $proof | ConvertFrom-Json -NoEnumerate
    if (-not $verified.Count) { throw 'No verified environment image provenance' }
    foreach ($result in $verified) { Assert-EnvImageSubject $result.verificationResult.statement $Digest $Repository }
}

function Assert-EnvImageProvenance([string]$Tag, [string]$Commit, [string]$Digest, [switch]$RequireInstallerContract) {
    $version = Get-EnvImageVersion $Tag
    Assert-EnvImageDigest $Digest
    if ($Commit -cnotmatch '\A[0-9a-f]{40}\z') { throw 'Expected the release source commit SHA' }
    $reference = "$EnvImageRepository@$Digest"
    # Inspect the registry object, not a local tag or the config image ID.
    $remote = docker buildx imagetools inspect $reference --format '{{json .Manifest}}'
    if ($LASTEXITCODE) { throw 'Could not inspect the registry manifest' }
    $descriptor = $remote | ConvertFrom-Json
    if ($descriptor.digest -cne $Digest -or $descriptor.mediaType -cnotin $EnvImageMediaTypes) {
        throw 'The registry did not return the expected platform manifest'
    }
    $config = docker buildx imagetools inspect $reference --format '{{json .Image}}'
    if ($LASTEXITCODE) { throw 'Could not inspect the registry image configuration' }
    $config = $config | ConvertFrom-Json -AsHashtable
    if ($config.os -cne 'linux' -or $config.architecture -cne 'amd64') { throw 'Wrong registry image platform' }
    if ($RequireInstallerContract) {
        $settings = $config['config']
        $labels = if ($settings -is [Collections.IDictionary]) { $settings['Labels'] }
        if ($labels -isnot [Collections.IDictionary] -or $labels['io.github.nrubinmosin.luna.installer-contract'] -cne '1') {
            throw 'Registry image does not declare installer contract 1'
        }
        $layout = if ($version -ge 4) { '3' } elseif ($version -eq 3) { '2' }
        if ($layout -and $labels['io.github.nrubinmosin.luna.layout'] -cne $layout) {
            throw "Registry image does not declare layout $layout"
        }
    }
    Assert-EnvImageAttestation $EnvImageRepository $EnvImageSource "$EnvImageSource/.github/workflows/env-image.yml" "refs/tags/$Tag" $Commit $Digest
}

function Test-EnvImageAdvance([string]$Current, [string]$Candidate) {
    $next = Get-EnvImageVersion $Candidate
    if (!$Current) { return $true }
    $next -gt (Get-EnvImageVersion $Current)
}

function Get-EnvImageReleaseArgs([string]$Tag, [string]$Asset) {
    $version = Get-EnvImageVersion $Tag
    @('release', 'create', $Tag, $Asset, '--repo', $EnvImageSource, '--verify-tag',
        '--prerelease', '--latest=false', '--title', "Luna environment image $version",
        '--notes', 'Signed Luna environment image descriptor. This is not a Luna app release.')
}

function Test-EnvImageRecipe([string]$Reference, [string]$Container) {
    docker run --rm --name $Container --pull never --platform $EnvImagePlatform --network none `
        --read-only --cap-drop ALL --entrypoint /bin/sh $Reference -ec `
        'test "$(id -u)" = 1000; for tool in git curl rg ps tini; do command -v "$tool"; done; test -x /usr/local/bin/entrypoint.sh; test -x /usr/local/bin/init-volume.sh; test -x /usr/local/bin/install-core.sh; test "$(readlink -f /var/run)" = /run; docker --version; docker buildx version; docker compose version'
    if ($LASTEXITCODE) { throw 'The environment recipe smoke test failed' }
}
