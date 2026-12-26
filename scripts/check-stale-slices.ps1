#Requires -Version 7.4
# Used by the weekly workflow for this public repository.
[CmdletBinding()]
param([string]$Repo = $env:GITHUB_REPOSITORY)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
. "$PSScriptRoot/slice-branches-lib.ps1"

if ($Repo -cnotmatch '^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$') { throw 'supply -Repo as owner/repository' }
$root = Split-Path -Parent $PSScriptRoot
$heads = Get-RemoteHeads $root @('refs/heads/slice/*')
if (-not $heads.Count) { return }
$dates = Get-RemoteTipDates $root ($heads.Values | Select-Object -Unique)
$cutoff = [datetimeoffset]::UtcNow.AddDays(-14).ToUnixTimeSeconds()
$old = @($heads.Keys | Where-Object { [long]$dates[$heads[$_]] -le $cutoff } | Sort-Object -CaseSensitive)
if (-not $old) { return }

# The public endpoint needs no token. The workflow token only reads contents.
$pages = Invoke-RestMethod "https://api.github.com/repos/$Repo/pulls?state=open&per_page=100" -FollowRelLink -MaximumFollowRelLink 1000
$pulls = foreach ($page in $pages) {
    foreach ($pr in $page) {
        if ($pr.head.repo.full_name -eq $Repo) { "refs/heads/$($pr.head.ref)" }
    }
}
$stale = @($old | Where-Object { $_ -cnotin $pulls })
foreach ($ref in $stale) {
    $when = [datetimeoffset]::FromUnixTimeSeconds([long]$dates[$heads[$ref]])
    Write-Host "$($ref.Substring('refs/heads/'.Length))  $($when.ToString('yyyy-MM-dd'))  $($heads[$ref])"
}
if ($stale) { throw "$($stale.Count) slice branches have had no commit for 14 days and have no open pull request" }
