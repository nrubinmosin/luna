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

function Save-EnvImageTestNode([string]$Path) {
    # This second release is a fixture for mise, outside the image being tested.
    $version = 'v22.24.0'
    $archive = "node-$version-linux-x64.tar.xz"
    Invoke-WebRequest "https://nodejs.org/dist/$version/$archive" -OutFile $Path -ConnectionTimeoutSeconds 30 -OperationTimeoutSeconds 120
    if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ine 'd97f6cf3dcda8aac8401ffc168b0e6b6debb387a10816752e40e4bc88de33fa2') {
        throw 'The Node version fixture has an unexpected SHA-256'
    }
    $version
}

function Test-EnvImageRecipe([string]$Reference, [string]$Container, [string]$Scratch) {
    $volumes = @()
    $id = $null
    $fixture = Join-Path $PSScriptRoot 'env-image-tools.test.sh'
    $node = Join-Path $Scratch "$Container-node.tar.xz"
    $common = @('--pull', 'never', '--platform', $EnvImagePlatform, '--network', 'none',
        '--read-only', '--cap-drop', 'ALL', '--security-opt', 'no-new-privileges=true', '--cpus', '4')
    try {
        $selectedVersion = Save-EnvImageTestNode $node
        foreach ($suffix in 'home', 'projects') {
            # Use Docker's generated names so cleanup cannot hit another run.
            $volume = docker volume create
            if ($LASTEXITCODE -or $volume -cnotmatch '^[a-f0-9]{64}$') { throw 'Could not create a recipe test volume' }
            $volumes += $volume
        }
        docker run --rm @common --user 0:0 --cap-add CHOWN --cap-add DAC_OVERRIDE `
            --mount "type=volume,source=$($volumes[0]),target=/luna-seed,volume-nocopy" `
            --mount "type=volume,source=$($volumes[1]),target=/luna-work,volume-nocopy" `
            --entrypoint /usr/local/bin/init-volume.sh $Reference
        if ($LASTEXITCODE) { throw 'Could not initialize the recipe test volumes' }

        # Recreate the container with the same home and project volumes as Update does.
        foreach ($phase in 'install', 'persisted') {
            $id = docker container create --name $Container @common --tmpfs /tmp:exec --workdir /home/agent/projects `
                --mount "type=volume,source=$($volumes[0]),target=/home/agent,volume-nocopy" `
                --mount "type=volume,source=$($volumes[1]),target=/home/agent/projects,volume-nocopy" `
                --mount "type=bind,source=$fixture,target=/tools-test.sh,readonly" `
                --mount "type=bind,source=$node,target=/tools-node.tar.xz,readonly" $Reference
            if ($LASTEXITCODE -or $id -cnotmatch '^[a-f0-9]{64}$') { throw 'Could not create the recipe test container' }
            docker container start $id | Out-Null
            if ($LASTEXITCODE) { throw 'Could not start the recipe test container' }
            docker exec -u agent $id /bin/sh /tools-test.sh $phase /tools-node.tar.xz
            if ($LASTEXITCODE) { throw "The environment tool test failed ($phase)" }
            foreach ($mode in '-c', '-lc', '-ic', '-lic') {
                docker exec -u agent $id /bin/bash $mode 'exec /bin/sh /tools-test.sh path'
                if ($LASTEXITCODE) { throw "The environment PATH test failed (bash $mode)" }
            }
            $bundled = docker exec -u agent $id /opt/node/bin/node --version
            if ($LASTEXITCODE -or $bundled -ceq $selectedVersion) { throw 'Expected two distinct Node versions' }
            $outside = docker exec -u agent $id node --version
            if ($LASTEXITCODE -or $outside -cne $bundled) { throw 'Direct exec did not use bundled Node outside the project' }
            $inside = docker exec -u agent -w /home/agent/projects/luna-tools-node $id node --version
            if ($LASTEXITCODE -or $inside -cne $selectedVersion) { throw 'Direct exec did not use the project Node version' }
            docker container rm -f $id | Out-Null
            if ($LASTEXITCODE) { throw 'Could not remove the recipe test container' }
            $id = $null
        }
    } finally {
        if ($id -cmatch '^[a-f0-9]{64}$') { docker container rm -f $id | Out-Null }
        foreach ($volume in $volumes) { docker volume rm $volume | Out-Null }
        Remove-Item -LiteralPath $node -ErrorAction SilentlyContinue
    }
}
