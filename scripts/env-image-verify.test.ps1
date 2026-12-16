#Requires -Version 7.4
. "$PSScriptRoot/env-image-verify.ps1"

function Expect-Error([scriptblock]$Action, [string]$Message) {
    try { & $Action | Out-Null } catch {
        if ($_.Exception.Message -like "*$Message*") { return }
        throw
    }
    throw "Expected refusal: $Message"
}

if ((Get-EnvImageVersion 'env-v17') -ne 17 -or (Get-EnvImageVersion 'env-v4294967295') -ne [uint32]::MaxValue) {
    throw 'Valid image version parsed incorrectly'
}
foreach ($tag in @('env-v0', 'env-v01', 'Env-v2', 'env-v4294967296', 'env-v-3', "env-v2`n", 'xenv-v1', 'env-v1.2', 'v1')) {
    Expect-Error { Get-EnvImageVersion $tag } 'positive 32-bit'
}
$digest = 'sha256:' + 'a' * 64
$meta = @{
    'containerimage.digest' = $digest
    'containerimage.descriptor' = @{ digest = $digest; mediaType = $EnvImageMediaTypes[0] }
    'containerimage.config.digest' = 'sha256:' + 'b' * 64
}
$temp = New-TemporaryFile
try {
    $meta | ConvertTo-Json | Set-Content -LiteralPath $temp
    if ((Get-EnvImageDigest $temp) -cne $digest) { throw 'Extracted the wrong Buildx digest' }
    $meta['containerimage.descriptor'].mediaType = 'application/vnd.oci.image.index.v1+json'
    $meta | ConvertTo-Json | Set-Content -LiteralPath $temp
    Expect-Error { Get-EnvImageDigest $temp } 'single platform manifest'
    $meta['containerimage.digest'] = 'latest'
    $meta | ConvertTo-Json | Set-Content -LiteralPath $temp
    Expect-Error { Get-EnvImageDigest $temp } 'canonical SHA-256'
    $meta['containerimage.digest'] = $meta['containerimage.config.digest']
    $meta.Remove('containerimage.descriptor')
    $meta | ConvertTo-Json | Set-Content -LiteralPath $temp
    Expect-Error { Get-EnvImageDigest $temp } 'classic image store*enable the containerd image store*docs/releasing.md'
} finally { Remove-Item -LiteralPath $temp }

$statement = @{ predicateType = 'https://slsa.dev/provenance/v1'; subject = @(@{
    name = $EnvImageRepository; digest = @{ sha256 = $digest.Substring(7) }
}) }
Assert-EnvImageSubject $statement $digest
Expect-Error { Assert-EnvImageSubject $statement ('sha256:' + 'b' * 64) } 'wrong subject'
$statement.subject[0].name = 'ghcr.io/another/env-luna'
Expect-Error { Assert-EnvImageSubject $statement $digest } 'wrong subject'

$registryConfig = @{ os = 'linux'; architecture = 'amd64'; config = @{ Labels = @{} } }
function docker {
    $global:LASTEXITCODE = 0
    if ($args[-1] -ceq '{{json .Manifest}}') {
        return (@{ digest = $digest; mediaType = $EnvImageMediaTypes[0] } | ConvertTo-Json)
    }
    if ($args[-1] -ceq '{{json .Image}}') { return ($registryConfig | ConvertTo-Json -Depth 4) }
    throw 'Unexpected Docker operation'
}
function Assert-EnvImageAttestation { }
Expect-Error { Assert-EnvImageProvenance 'env-v1' ('f' * 40) $digest -RequireInstallerContract } 'installer contract 1'
$registryConfig.config.Labels['io.github.nrubinmosin.luna.installer-contract'] = '1'
Assert-EnvImageProvenance 'env-v1' ('f' * 40) $digest -RequireInstallerContract

Expect-Error { Assert-EnvImageProvenance 'env-v3' ('f' * 40) $digest -RequireInstallerContract } 'layout 2'
$registryConfig.config.Labels['io.github.nrubinmosin.luna.layout'] = '2'
Assert-EnvImageProvenance 'env-v3' ('f' * 40) $digest -RequireInstallerContract
Expect-Error { Assert-EnvImageProvenance 'env-v4' ('f' * 40) $digest -RequireInstallerContract } 'layout 3'
$registryConfig.config.Labels['io.github.nrubinmosin.luna.layout'] = '3'
Assert-EnvImageProvenance 'env-v4' ('f' * 40) $digest -RequireInstallerContract

# Exercise publication itself with three out-of-order completions and the
# same compare-and-replace contract as the Contents API.
$channel = @{ Tag = 'env-v9'; Sha = 'a' * 40; Releases = @{}; History = [Collections.Generic.List[string]]::new() }
function gh {
    process {
        $global:LASTEXITCODE = 0
        if ($args[0] -ceq 'release' -and $args[1] -ceq 'create') {
            if ($channel.Releases.ContainsKey($args[2])) { throw 'A numbered release was overwritten' }
            $channel.Releases[$args[2]] = $args[3]
        } elseif ($args[0] -ceq 'api' -and $args[1] -clike '*?ref=environment-image-channel') {
            @{
                type = 'file'; size = 8; encoding = 'base64'; sha = $channel.Sha
                content = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$($channel.Tag)`n"))
            } | ConvertTo-Json
        } elseif ($args[0] -ceq 'api' -and $args[1] -ceq '--method' -and $args[2] -ceq 'PUT') {
            $update = $_ | ConvertFrom-Json
            if ($update.sha -cne $channel.Sha -or $update.branch -cne 'environment-image-channel') { throw 'Lost the channel compare-and-replace' }
            $next = [Text.Encoding]::ASCII.GetString([Convert]::FromBase64String($update.content)).TrimEnd("`n")
            if (!$channel.Releases.ContainsKey($next)) { throw 'The pointer moved before its asset existed' }
            $channel.Tag = $next
            $channel.History.Add($next)
            $channel.Sha = ('0' * 39) + $channel.History.Count
        } else { throw 'Unexpected gh operation' }
    }
}
foreach ($tag in @('env-v11', 'env-v12', 'env-v10')) {
    & "$PSScriptRoot/env-image-publish.ps1" -Tag $tag -Asset "./$tag/environment-image.json" | Out-Null
}
if ($channel.Tag -cne 'env-v12' -or ($channel.History -join ',') -cne 'env-v11,env-v12' -or
    $channel.Releases.Count -ne 3 -or $channel.Releases['env-v10'] -cne './env-v10/environment-image.json') {
    throw 'Out-of-order completion lost an immutable asset or regressed the channel'
}
$workflow = Get-Content "$PSScriptRoot/../.github/workflows/env-image.yml" -Raw
if ($workflow -cnotmatch 'group: environment-image-channel\r?\n\s+queue: max') { throw 'Publisher drops pending runs' }
if ($workflow -cnotmatch '(?s)\n  sign:.*?\n\s+ref: \$\{\{ needs\.verify\.outputs\.commit \}\}\s*\n') {
    throw 'The signer does not check out the exact reviewed commit'
}
$command = Get-EnvImageReleaseArgs 'env-v11' './environment-image.json'
$updater = Get-Content "$PSScriptRoot/../src-tauri/updater.json" -Raw
if ('--latest=false' -cnotin $command -or '--prerelease' -cnotin $command -or '--latest' -cin $command -or
    $updater -cnotmatch '/releases/latest/download/latest\.json') {
    throw 'An environment image release could interfere with the app-latest channel'
}
'Environment image release script tests passed'
