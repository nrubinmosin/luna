#Requires -Version 7.4
[CmdletBinding(DefaultParameterSetName = 'Release')]
param(
    [Parameter(Mandatory)][string]$Tag,
    [Parameter(Mandatory)][string]$Digest,
    [Parameter(Mandatory)][string]$MinLuna,
    [Parameter(Mandatory)][string]$Out,
    [Parameter(Mandatory, ParameterSetName = 'Release')][string]$Commit,
    [Parameter(Mandatory, ParameterSetName = 'Fixture')][switch]$Throwaway,
    [Parameter(ParameterSetName = 'Fixture')][string]$FixturePublicKey,
    [string]$OpenSsl = 'openssl'
)
. "$PSScriptRoot/env-image-verify.ps1"
$version = Get-EnvImageVersion $Tag
Assert-EnvImageDigest $Digest
if ($MinLuna -cnotmatch '\A(0|[1-9][0-9]{0,8})(\.(0|[1-9][0-9]{0,8})){2}\z') {
    throw 'The minimum Luna version must be a stable semver'
}
if (!$Throwaway) {
    # Neither the registry client nor gh receives the image key.
    $pem = $env:LUNA_ENV_IMAGE_SIGNING_PEM
    Remove-Item Env:LUNA_ENV_IMAGE_SIGNING_PEM -ErrorAction SilentlyContinue
    if (!$pem -or !$env:LUNA_ENV_IMAGE_PUBLIC_KEY) {
        throw 'The protected env-release key and public key have not been set up'
    }
    Assert-EnvImageProvenance $Tag $Commit $Digest -RequireInstallerContract
}

$payload = [Text.Encoding]::UTF8.GetBytes(([ordered]@{
    schema = 1
    purpose = 'environment-image'
    version = $version
    repository = $EnvImageRepository
    platform = $EnvImagePlatform
    digest = $Digest
    installer_contract = 1
    min_luna = $MinLuna
    signed_at = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
} | ConvertTo-Json -Compress))
$signed = [Text.Encoding]::ASCII.GetBytes("Luna environment-image v1`n") + $payload
$work = New-Item -ItemType Directory -Path (Join-Path (Split-Path -Parent ([IO.Path]::GetFullPath($Out))) ([guid]::NewGuid()))
try {
    $key = Join-Path $work.FullName 'throwaway.pem'
    $public = Join-Path $work.FullName 'public.der'
    $message = Join-Path $work.FullName 'message'
    $signature = Join-Path $work.FullName 'signature'
    [IO.File]::WriteAllBytes($message, [byte[]]$signed)
    if ($Throwaway) {
        & $OpenSsl genpkey -algorithm ED25519 -out $key
        if ($LASTEXITCODE) { throw 'Could not generate the throwaway image signing key' }
        & $OpenSsl pkey -in $key -pubout -outform DER -out $public
        if ($LASTEXITCODE) { throw 'Could not derive the throwaway image public key' }
        & $OpenSsl pkeyutl -sign -inkey $key -rawin -in $message -out $signature
        if ($LASTEXITCODE) { throw 'Could not sign the throwaway image descriptor' }
    } else {
        # The production PEM is passed on stdin only. With -rawin OpenSSL
        # takes the message from a file, and reads only the key from stdin.
        $rawPublic = [Convert]::FromBase64String($env:LUNA_ENV_IMAGE_PUBLIC_KEY)
        if ($rawPublic.Length -ne 32) { throw 'Expected a raw Ed25519 public key' }
        [IO.File]::WriteAllBytes($public, [byte[]]([Convert]::FromHexString('302A300506032B6570032100') + $rawPublic))
        $pem | & $OpenSsl pkeyutl -sign -inkey /dev/stdin -rawin -in $message -out $signature
        if ($LASTEXITCODE) { throw 'Could not sign the environment image descriptor' }
    }
    & $OpenSsl pkeyutl -verify -pubin -keyform DER -inkey $public -rawin -in $message -sigfile $signature
    if ($LASTEXITCODE) { throw 'The environment image signature did not verify against the expected public key' }
    $sig = [IO.File]::ReadAllBytes($signature)
    if ($sig.Length -ne 64) { throw 'Expected an Ed25519 signature' }
    if ($FixturePublicKey) {
        $der = [IO.File]::ReadAllBytes($public)
        [IO.File]::WriteAllText($FixturePublicKey, [Convert]::ToBase64String($der[12..43]))
    }
    @{
        payload = [Convert]::ToBase64String($payload)
        signature = [Convert]::ToBase64String($sig)
    } | ConvertTo-Json -Compress | Set-Content -LiteralPath $Out -Encoding utf8NoBOM
} finally {
    # Only the four files we created, inside a fresh directory beside the output.
    Remove-Item -LiteralPath $key, $public, $message, $signature -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $work.FullName
}
