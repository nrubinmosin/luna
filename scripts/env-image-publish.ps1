#Requires -Version 7.4
param([Parameter(Mandatory)][string]$Tag, [Parameter(Mandatory)][string]$Asset)
. "$PSScriptRoot/env-image-verify.ps1"
$null = Get-EnvImageVersion $Tag
$branch = 'environment-image-channel'
$path = "repos/$EnvImageSource/contents/env-image.txt"

$argsForRelease = Get-EnvImageReleaseArgs $Tag $Asset
gh @argsForRelease
if ($LASTEXITCODE) { throw 'Cannot publish the numbered descriptor; existing releases are never replaced' }

# Require the initialized pointer. A read or auth failure must not look like
# an empty channel. The blob SHA prevents a stale read from overwriting a
# concurrent writer even outside the workflow's serialized publication job.
$entry = gh api "${path}?ref=$branch"
if ($LASTEXITCODE) { throw 'Cannot read the environment image channel pointer' }
$entry = $entry | ConvertFrom-Json
if ($entry.type -cne 'file' -or $entry.sha -cnotmatch '\A[0-9a-f]{40}\z' -or $entry.size -gt 32 -or $entry.encoding -cne 'base64') {
    throw 'Invalid environment image channel pointer'
}
$current = [Text.Encoding]::ASCII.GetString([Convert]::FromBase64String($entry.content)).TrimEnd("`n")
if (!(Test-EnvImageAdvance $current $Tag)) {
    Write-Output "Published $Tag without moving the environment image channel back from $current"
    return
}

$payload = @{
    message = "Advance the environment image channel to $Tag"
    branch = $branch
    sha = $entry.sha
    content = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$Tag`n"))
} | ConvertTo-Json -Compress
$payload | gh api --method PUT $path --input - --silent
if ($LASTEXITCODE) { throw 'The numbered release exists, but the channel was not advanced. See docs/releasing.md.' }
