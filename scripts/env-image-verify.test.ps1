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
} finally { Remove-Item -LiteralPath $temp }

$statement = @{ predicateType = 'https://slsa.dev/provenance/v1'; subject = @(@{
    name = $EnvImageRepository; digest = @{ sha256 = $digest.Substring(7) }
}) }
Assert-EnvImageSubject $statement $digest
Expect-Error { Assert-EnvImageSubject $statement ('sha256:' + 'b' * 64) } 'wrong subject'
$statement.subject[0].name = 'ghcr.io/another/env-luna'
Expect-Error { Assert-EnvImageSubject $statement $digest } 'wrong subject'

# The earlier tag finishes after the newer run has advanced the pointer.
$channel = 'env-v9'
foreach ($finished in @('env-v11', 'env-v10', 'env-v11')) {
    if (Test-EnvImageAdvance $channel $finished) { $channel = $finished }
}
if ($channel -cne 'env-v11' -or !(Test-EnvImageAdvance '' 'env-v1')) { throw 'The channel regressed or did not bootstrap' }
$ghCalls = [Collections.Generic.List[string]]::new()
function gh {
    $ghCalls.Add(($args -join ' '))
    $global:LASTEXITCODE = 0
    @{
        type = 'file'; size = 8; encoding = 'base64'; sha = 'a' * 40
        content = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$channel`n"))
    } | ConvertTo-Json
}
& "$PSScriptRoot/env-image-publish.ps1" -Tag env-v10 -Asset './environment-image.json' | Out-Null
if ($ghCalls.Count -ne 1 -or $ghCalls[0] -cnotmatch '^api .*\?ref=environment-image-channel$') {
    throw 'The stale publish path did more than read the current channel'
}
$command = Get-EnvImageReleaseArgs 'env-v11' './environment-image.json'
$updater = Get-Content "$PSScriptRoot/../src-tauri/updater.json" -Raw
if ('--latest=false' -cnotin $command -or '--prerelease' -cnotin $command -or '--latest' -cin $command -or
    $updater -cnotmatch '/releases/latest/download/latest\.json') {
    throw 'An environment image release could interfere with the app-latest channel'
}
'Environment image release script tests passed'
