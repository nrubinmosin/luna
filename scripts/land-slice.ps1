#Requires -Version 7.4
# Squashes one CI-tested slice into the current iteration branch.
[CmdletBinding(SupportsShouldProcess, ConfirmImpact = 'Medium')]
param(
    [Parameter(Mandatory, Position = 0)] [string]$Slice,
    [Parameter(Mandatory, Position = 1)] [string]$MessageFile
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
. "$PSScriptRoot/slice-branches-lib.ps1"

function Assert-CleanIteration([string]$Root, [string]$Ref, [string]$Sha) {
    if ((Invoke-SliceGit $Root @('symbolic-ref', 'HEAD')) -cne $Ref -or
        (Invoke-SliceGit $Root @('rev-parse', 'HEAD')) -cne $Sha) { throw 'HEAD changed during preflight' }
    if (Invoke-SliceGit $Root @('status', '--porcelain', '--untracked-files=all', '--ignore-submodules=none')) {
        throw 'the iteration worktree must be clean'
    }
    foreach ($state in 'MERGE_HEAD', 'CHERRY_PICK_HEAD', 'REVERT_HEAD', 'rebase-merge', 'rebase-apply', 'sequencer', 'BISECT_START') {
        $path = Invoke-SliceGit $Root @('rev-parse', '--path-format=absolute', '--git-path', $state)
        if (Test-Path -LiteralPath $path) { throw "a Git operation is in progress ($state)" }
    }
}

if ($Slice -cnotlike 'slice/*') { throw 'the slice must be named slice/*' }
$root = Invoke-SliceGit (Get-Location).Path @('rev-parse', '--show-toplevel')
$iteration = Invoke-SliceGit $root @('symbolic-ref', 'HEAD')
if ($iteration -cnotlike 'refs/heads/iteration/*') { throw 'check out an iteration/* branch first' }
$start = Invoke-SliceGit $root @('rev-parse', 'HEAD')
Assert-CleanIteration $root $iteration $start
$sliceRef = "refs/heads/$Slice"
$null = Invoke-SliceGit $root @('check-ref-format', $sliceRef)
$local = Get-LocalSlices $root | Where-Object Ref -CEQ $sliceRef
if (-not $local -or $local.Symbolic) { throw "no local branch $Slice" }
$sha = $local.Sha
$repo = Get-SliceOrigin $root
$heads = Get-RemoteHeads $root @($iteration, $sliceRef)
if ($heads[$iteration] -cne $start) { throw 'the iteration branch must equal its tip on origin' }
if ($heads[$sliceRef] -cne $sha) { throw 'the local slice must equal its tip on origin' }

$message = Get-Item -LiteralPath $MessageFile
if ($message.PSIsContainer -or [string]::IsNullOrWhiteSpace((Get-Content -LiteralPath $message.FullName -Raw))) {
    throw 'supply a nonempty commit message file'
}
$shell = (Get-Command sh -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if (-not $shell -and $IsWindows) {
    $gitRoot = Join-Path (Invoke-SliceGit $root @('--exec-path')) '../../..' -Resolve
    $shell = Join-Path $gitRoot 'bin/sh.exe'
}
if (-not $shell -or -not (Test-Path -LiteralPath $shell -PathType Leaf)) { throw 'checking the message needs sh (included with Git for Windows)' }
& $shell "$PSScriptRoot/check-commit-msg.sh" --message $message.FullName
if ($LASTEXITCODE) { throw 'commit message check failed' }

$ci = Invoke-Gh @('run', 'list', '-R', $repo, '--branch', $Slice, '--workflow', 'ci.yml', '--limit', '50',
    '--json', 'databaseId,headSha,headBranch,status,conclusion,workflowName,url')
if ($ci.Code) { throw "could not read CI: $($ci.Out -join ' ')" }
$run = Select-CiRun @(($ci.Out -join "`n") | ConvertFrom-Json) $sha
if (-not $run -or $run.headBranch -cne $Slice -or $run.status -ne 'completed' -or $run.conclusion -ne 'success') {
    throw "CI must have succeeded on $Slice at $sha"
}

Write-Host "Slice $Slice at $sha (CI: $($run.url))"
if ($local.Worktree) { Write-Host "Local $Slice is checked out in $($local.Worktree)" }
$iterationName = $iteration.Substring('refs/heads/'.Length)
if (-not $PSCmdlet.ShouldProcess($iterationName, "Squash $Slice, push to origin, then delete the landed branch on origin and if free locally")) { return }

Assert-CleanIteration $root $iteration $start
if ((Invoke-SliceGit $root @('rev-parse', '--verify', $sliceRef)) -cne $sha) { throw 'the local slice moved during preflight' }
$commit = $null
$pushing = $false
try {
    Invoke-SliceGit $root @('merge', '--squash', '--no-overwrite-ignore', $sha) | Out-Host
    Invoke-SliceGit $root @('commit', '--cleanup=verbatim', '-F', $message.FullName) | Out-Host
    $commit = Invoke-SliceGit $root @('rev-parse', 'HEAD')
    Assert-CleanIteration $root $iteration $commit
    if ((Invoke-SliceGit $root @('show', '-s', '--format=%P', $commit)) -cne $start) { throw 'the squash did not create one commit on the starting tip' }
    Push-Location -LiteralPath $root
    try {
        & $shell "$PSScriptRoot/check-commit-msg.sh" --branch $iterationName --range "$start..$commit"
        if ($LASTEXITCODE) { throw 'the resulting commit message did not pass the check' }
    } finally { Pop-Location }
    $heads = Get-RemoteHeads $root @($sliceRef)
    if ($heads[$sliceRef] -cne $sha) { throw 'the remote slice moved before the iteration push' }
    $pushing = $true
    Invoke-SliceGit $root @('-c', 'remote.origin.mirror=false', 'push', '--no-follow-tags', '--recurse-submodules=no',
        "--force-with-lease=${iteration}:$start", 'origin', "${commit}:$iteration") | Out-Host
} catch {
    $failure = $_
    $pushUnknown = $false
    if ($pushing) {
        $published = $false
        try { $published = (Get-RemoteHeads $root @($iteration))[$iteration] -ceq $commit }
        catch { $pushUnknown = $true }
        if ($published) { throw "Push reported an error but origin has $iterationName at $commit. Its slice remains for cleanup. $failure" }
    }
    if ((Invoke-SliceGit $root @('symbolic-ref', 'HEAD')) -cne $iteration -or
        (Invoke-SliceGit $root @('rev-parse', 'HEAD')) -cnotin @($start, $commit)) {
        throw "Landing failed and HEAD moved independently. Check the worktree before resetting to $start. $failure"
    }
    Invoke-SliceGit $root @('reset', '--hard', $start) | Out-Host
    if ($pushUnknown) { throw "Push failed and origin could not confirm its tip. Check $iterationName for $commit before retrying. $failure" }
    throw $failure
}

# Once published, cleanup must not roll back the landed commit.
try { Remove-RemoteSlice $root $sliceRef $sha } catch {
    throw "Landed $Slice on $iterationName at $commit, but its remote branch was not deleted. $($_.Exception.Message)"
}
$kept = Remove-LocalSlice $root $sliceRef $sha
if ($kept) { Write-Host "Local $Slice stays: $kept" }
Write-Host "Landed $Slice on $iterationName at $commit"
