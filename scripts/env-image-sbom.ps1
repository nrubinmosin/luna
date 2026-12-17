#Requires -Version 7.4
param(
    [Parameter(Mandatory)][string]$Reference,
    [Parameter(Mandatory)][string]$Out
)
. "$PSScriptRoot/env-image-verify.ps1"

# Scan an archive of the tested local image. The scanner gets no Docker
# socket, credentials, or network access.
$scanner = 'anchore/syft:v1.58.0@sha256:e96d72ce7bc45d33395174ad37c1569433ec07e8aa162c2f36f94f51a8b2f42f'
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
$archive = Join-Path (Split-Path -Parent $output) "env-image-$([guid]::NewGuid().ToString('n')).tar"
try {
    docker image save --output $archive $Reference
    if ($LASTEXITCODE) { throw 'Could not export the environment image for SBOM scanning' }
    # Docker writes the archive for its owner alone. The scanner's root has no
    # capabilities, so on Linux it can read only what everyone may.
    if (!$IsWindows) { [IO.File]::SetUnixFileMode($archive, 'UserRead,UserWrite,GroupRead,OtherRead') }
    $scan = docker run --rm --platform $EnvImagePlatform --network none --read-only --cap-drop ALL `
        --security-opt no-new-privileges=true --cpus 4 --mount "type=bind,source=$archive,target=/image.tar,readonly" `
        --mount type=volume,target=/tmp -e XDG_CACHE_HOME=/tmp/cache -e SYFT_CHECK_FOR_APP_UPDATE=false `
        -e SYFT_FILE_METADATA_SELECTION=none `
        $scanner scan docker-archive:/image.tar -o spdx-json
    if ($LASTEXITCODE) { throw 'Could not scan the environment image for the SBOM' }
    $sbom = $scan | ConvertFrom-Json -AsHashtable
    $image = @($sbom.relationships | Where-Object relationshipType -CEQ 'DESCRIBES' | Select-Object -ExpandProperty relatedSpdxElement)
    if ($sbom.spdxVersion -cne 'SPDX-2.3' -or $image.Count -ne 1 -or !$sbom.packages.Count) {
        throw 'The environment image scan returned an incomplete SPDX document'
    }

    $versions = docker run --rm --pull never --platform $EnvImagePlatform --network none --read-only `
        --cap-drop ALL --security-opt no-new-privileges=true --entrypoint /usr/bin/cat `
        $Reference /usr/local/share/doc/luna-env/tool-versions.tsv
    if ($LASTEXITCODE -or !$versions) { throw 'Could not read the pinned tool versions' }
    foreach ($line in $versions) {
        $name, $version = $line -csplit "`t"
        if ($name -cnotmatch '^[a-z][a-z0-9-]*$' -or $version -cnotmatch '^[0-9]+\.[0-9]+\.[0-9]+$') {
            throw 'Invalid pinned tool inventory'
        }
        if ($sbom.packages | Where-Object { $_.name -ceq $name -and $_.versionInfo -ceq $version }) { continue }
        $id = "SPDXRef-LunaTool-$name"
        $sbom.packages += @{
            name = $name
            SPDXID = $id
            versionInfo = $version
            downloadLocation = 'NOASSERTION'
            filesAnalyzed = $false
            licenseConcluded = 'NOASSERTION'
            licenseDeclared = 'NOASSERTION'
            copyrightText = 'NOASSERTION'
            comment = 'Pinned upstream artifact in docker/env-luna/install-tools.sh'
        }
        $sbom.relationships += @{
            spdxElementId = $image[0]
            relationshipType = 'CONTAINS'
            relatedSpdxElement = $id
        }
    }
    $sbom | ConvertTo-Json -Depth 30 -Compress | Set-Content -LiteralPath $output -Encoding utf8NoBOM
    if ((Get-Item -LiteralPath $output).Length -gt 16MB) {
        throw 'The SPDX SBOM exceeds the GitHub attestation size limit'
    }
} finally {
    Remove-Item -LiteralPath $archive -ErrorAction SilentlyContinue
}
