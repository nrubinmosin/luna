#Requires -Version 7.4
# Landed slices and what the builds and checks left behind. Without a switch
# it only lists; -Apply deletes.
#
#   ./scripts/clean.ps1           what would go: size, last use, why
#   ./scripts/clean.ps1 -Apply    delete it
#
# It looks at every worktree's cargo targets and test-build/, at what the tests
# left in temp, at checkout copies left in Docker volumes and at the Linux target
# volume past its size. It removes only what it knows by its
# kind to be made by the builds and checks here, and names the rest. Never
# test-build/accounts, a git checkout or a folder holding one, notes, text or
# patches by name, a set of shots holding anything else, anything in use or through a link; never `docker prune`
# (docs/development.md, "What is kept where").
param([switch]$Apply)
. "$PSScriptRoot/clean-lib.ps1"

$clean = {
    $worktrees = @(Get-CleanWorktrees $RepoRoot)
    $docker = [bool](Get-Command docker -ErrorAction SilentlyContinue)
    if ($docker) { $docker = [bool]"$(docker version --format '{{.Server.Version}}' 2>$null)" }
    $global:LASTEXITCODE = 0
    $held = Get-HeldTexts $docker
    $found = @(
        Find-SliceBranches $RepoRoot
        Find-Leftovers $worktrees $held
        Find-TestTemp $held
        if ($docker) {
            try { Find-CheckoutVolumes; Find-TargetExcess }
            catch { New-Finding 'volume' 'Docker volumes' '' $null "kept: not all looked at: $_" $false }
        } else {
            New-Finding 'volume' 'Docker volumes' '' $null 'kept: not looked at, Docker is not there or not answering' $false
        }
    )
    if (-not $found) { Write-Host 'nothing to clean'; return }
    $found | Sort-Object @{ Expression = 'Delete'; Descending = $true }, Kind, Name |
        Format-Table -Wrap -AutoSize @{ n = ''; e = { if ($_.Delete) { 'delete' } else { 'keep' } } }, Kind, Size,
            @{ n = 'Last used'; e = { if ($_.Used) { $_.Used.ToLocalTime().ToString('yyyy-MM-dd') } } }, Name, Why |
        Out-Host
    $take = @($found | Where-Object Delete)
    if (-not $Apply) {
        Write-Host "nothing was deleted; -Apply deletes the $($take.Count) marked delete"
        return
    }
    $failed = 0
    try { Remove-SliceFindings $RepoRoot @($take | Where-Object Kind -CEQ 'branch') }
    catch { $failed++; Write-Host "branch cleanup: $_" }
    foreach ($finding in $take | Where-Object Kind -CNE 'branch') {
        try {
            $stays = Remove-Finding $finding (Get-HeldTexts $docker)
            Write-Host $(if ($stays) { "left $($finding.Name): $stays" } else { "removed $($finding.Name)" })
        } catch { $failed++; Write-Host "not removed $($finding.Name): $_" }
    }
    if ($failed) { throw "$failed cleanup operations failed" }
}

# Deleting waits for a build in progress, whose targets and volumes these are.
if ($Apply) { Use-BuildLock $clean } else { & $clean }
