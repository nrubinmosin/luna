#Requires -Version 7.4
. "$PSScriptRoot/clean-lib.ps1"

$scratch = Join-Path $RepoRoot "test-build/slice-test-$([guid]::NewGuid().ToString('N'))"
$checkout = Join-Path $scratch 'checkout'
$remotePath = Join-Path $scratch 'upstream.git'
$message = Join-Path $scratch 'message.txt'
$realGit = (Get-Command git -CommandType Application | Select-Object -First 1).Source
$fixtureRepo = 'quillfern/wren'
$fixtureUrl = "https://github.com/$fixtureRepo.git"
$pullsOnGitHub = [Collections.Generic.List[string]]::new()
$ciState = @{ Conclusion = 'success'; Sha = ''; Branch = '' }
$inject = @{ Reject = $false }

function git {
    # Keep Git's remote on disk. Only the URL used to identify the GitHub repo
    # is faked, and the mock rejects any unexpected command that uses that URL.
    if ($args -contains $fixtureUrl) { throw 'a command tried to contact GitHub' }
    if (($args -join ' ') -match ' remote get-url (?:--push --all )?origin$') {
        $global:LASTEXITCODE = 0
        return $fixtureUrl
    }
    if ($inject.Reject -and ($args -join ' ') -match ' push .+refs/heads/iteration/') {
        $global:LASTEXITCODE = 1
        return
    }
    $incoming = @($input)
    if ($incoming) { $incoming | & $realGit @args } else { & $realGit @args }
}

function gh {
    $global:LASTEXITCODE = 0
    if ($args[0] -eq 'run' -and $args[1] -eq 'list') {
        return ConvertTo-Json -AsArray @{
            workflowName = 'CI'; status = 'completed'; conclusion = $ciState.Conclusion; databaseId = 1
            headSha = $ciState.Sha; headBranch = $ciState.Branch; url = 'https://example.invalid/ci/1'
        }
    }
    if ($args[0] -eq 'api' -and $args -contains "repos/$fixtureRepo/pulls?state=open&per_page=100") {
        foreach ($branch in $pullsOnGitHub) { "$fixtureRepo`t$branch" }
        "elsewhere/wren`tslice/stale"
        return
    }
    throw "unexpected gh: $args"
}

function G([string[]]$GitArgs) { Invoke-SliceGit $checkout $GitArgs }
function Assert-Equal($Actual, $Expected) {
    if ($Actual -cne $Expected) { throw "Expected '$Expected', got '$Actual'" }
}
function Assert-Throws([scriptblock]$Run, [string]$Pattern) {
    try { & $Run; $got = '' } catch { $got = $_.Exception.Message }
    if ($got -notmatch $Pattern) { throw "Expected error matching '$Pattern', got '$got'" }
}
function Save-File([string]$Name, [string]$Text) {
    Set-Content -LiteralPath (Join-Path $checkout $Name) -Value $Text
    G @('add', '--', $Name)
}
function Landing { & "$PSScriptRoot/land-slice.ps1" $ciState.Branch $message @args }
function Set-Slice([string]$Name) {
    $ciState.Branch = $Name
    $ciState.Sha = G @('rev-parse', "refs/heads/$Name")
}

$oldConfig = $env:GIT_CONFIG_GLOBAL
$oldDate = $env:GIT_COMMITTER_DATE
New-Item -ItemType Directory -Force $checkout | Out-Null
try {
    $env:GIT_CONFIG_GLOBAL = (New-Item -ItemType File (Join-Path $scratch 'gitconfig')).FullName
    $env:GIT_COMMITTER_DATE = $null
    G @('init', '-q', '--template=', '-b', 'master')
    G @('init', '-q', '--template=', '--bare', $remotePath)
    G @('config', 'user.name', 'Fixture')
    G @('config', 'user.email', 'fixture@example.invalid')
    G @('remote', 'add', 'origin', $remotePath)
    Save-File 'shared.txt' 'base'
    G @('commit', '-qm', 'Start the fixture')
    $base = G @('rev-parse', 'HEAD')
    G @('branch', 'iteration/demo')
    G @('switch', '-qc', 'slice/packed')
    Save-File 'shared.txt' 'packed'
    G @('commit', '-qm', 'Pack the shared file')
    Save-File 'one.txt' 'one'
    G @('commit', '-qm', 'Pack another file')
    Set-Slice 'slice/packed'
    $packed = $ciState.Sha
    G @('push', '-q', 'origin', 'master', 'iteration/demo', 'slice/packed')
    $held = Join-Path $scratch 'held'
    G @('switch', '-q', 'iteration/demo')
    G @('worktree', 'add', '-q', $held, 'slice/packed')
    Set-Content -LiteralPath $message -Value "Pack the fixture`n`nThe two commits belong together."

    Push-Location -LiteralPath $checkout
    try {
        & "$PSScriptRoot/land-slice.ps1" $ciState.Branch $message -WhatIf
        Assert-Equal (G @('rev-parse', 'HEAD')) $base
        $ciState.Conclusion = 'failure'
        Assert-Throws { Landing } 'CI must have succeeded'
        $ciState.Conclusion = 'success'
        $ciState.Sha = $base
        Assert-Throws { Landing } 'CI must have succeeded'
        $ciState.Sha = $packed
        $good = Get-Content -LiteralPath $message -Raw
        Set-Content -LiteralPath $message -Value 'fix: Use a type prefix'
        Assert-Throws { Landing } 'commit message check failed'
        Set-Content -LiteralPath $message -Value $good -NoNewline
        New-Item -ItemType File (Join-Path $checkout 'stray') | Out-Null
        Assert-Throws { Landing } 'worktree must be clean'
        Remove-Item -LiteralPath (Join-Path $checkout 'stray')
        $inject.Reject = $true
        Assert-Throws { Landing } 'failed'
        $inject.Reject = $false
        Assert-Equal (G @('rev-parse', 'HEAD')) $base
        Assert-Equal (G @('status', '--porcelain')) $null
        Assert-Equal (Get-RemoteHeads $checkout @('refs/heads/slice/packed'))['refs/heads/slice/packed'] $packed

        Landing
        $landed = G @('rev-parse', 'HEAD')
        Assert-Equal (G @('show', '-s', '--format=%P', $landed)) $base
        Assert-Equal (G @('diff', '--name-only', $landed, $packed)) $null
        $heads = Get-RemoteHeads $checkout @('refs/heads/iteration/demo', 'refs/heads/slice/*')
        Assert-Equal $heads['refs/heads/iteration/demo'] $landed
        if ($heads.ContainsKey('refs/heads/slice/packed')) { throw 'the published slice was not deleted' }
        Assert-Equal (G @('rev-parse', 'refs/heads/slice/packed')) $packed

        G @('switch', '-qc', 'slice/conflict', $base)
        Save-File 'shared.txt' 'conflict'
        G @('commit', '-qm', 'Change the same file')
        Set-Slice 'slice/conflict'
        G @('push', '-q', 'origin', 'slice/conflict')
        G @('switch', '-q', 'iteration/demo')
        Assert-Throws { Landing } 'git merge failed'
        Assert-Equal (G @('rev-parse', 'HEAD')) $landed
        Assert-Equal (G @('status', '--porcelain')) $null
        Assert-Equal (Get-Content -LiteralPath (Join-Path $checkout 'shared.txt')) 'packed'
        Assert-Equal (Get-RemoteHeads $checkout @('refs/heads/slice/conflict'))['refs/heads/slice/conflict'] $ciState.Sha
    } finally { Pop-Location }

    G @('switch', '-q', 'master')
    G @('merge', '-q', '--ff-only', 'iteration/demo')
    G @('push', '-q', 'origin', 'master')
    # Non-ancestor content proof, a remote-only tip, and exemptions.
    foreach ($branch in 'squashed', 'remote-only', 'open', 'held', 'lease') {
        G @('branch', "slice/$branch", $packed)
        G @('push', '-q', 'origin', "slice/$branch")
    }
    G @('worktree', 'remove', $held)
    G @('worktree', 'add', '-q', $held, 'slice/held')
    G @('branch', '-D', 'slice/remote-only') | Out-Null
    G @('branch', 'release/demo', $packed)
    G @('branch', 'environment-image-channel', $packed)
    $pullsOnGitHub.Add('slice/open')
    G @('switch', '-qc', 'slice/stale', $base)
    Save-File 'one.txt' 'unlanded'
    $env:GIT_COMMITTER_DATE = '2000-01-02T03:04:05Z'
    G @('commit', '-qm', 'Keep the unlanded file')
    $env:GIT_COMMITTER_DATE = $null
    $staleTip = G @('rev-parse', 'HEAD')
    G @('push', '-q', 'origin', 'slice/stale')
    G @('switch', '-q', 'master')

    $found = @(Find-SliceBranches $checkout)
    $names = @($found | Where-Object Delete | ForEach-Object Name | Sort-Object)
    Assert-Equal ($names -join ',') 'origin/slice/lease,origin/slice/remote-only,origin/slice/squashed,slice/lease,slice/packed,slice/squashed'
    Assert-Equal ($found | Where-Object Name -CEQ 'origin/slice/stale').Used.Year 2000
    foreach ($name in 'slice/open', 'origin/slice/open', 'slice/held', 'origin/slice/held', 'slice/stale', 'origin/slice/stale') {
        Assert-Equal ($found | Where-Object Name -CEQ $name).Delete $false
    }
    if ($found.Name -match 'release/|^iteration/|environment-image-channel|master$') { throw 'a protected ref was listed' }
    $pullsOnGitHub.Add('slice/squashed')
    Remove-SliceFindings $checkout @($found | Where-Object { $_.Delete -and $_.Name -cnotlike '*lease' })
    $heads = Get-RemoteHeads $checkout @('refs/heads/slice/*')
    if ($heads.ContainsKey('refs/heads/slice/remote-only') -or -not $heads.ContainsKey('refs/heads/slice/squashed')) {
        throw 'cleanup did not respect the updated pull request list'
    }
    Assert-Equal (G @('for-each-ref', '--format=%(refname)', 'refs/heads/slice/packed')) $null

    G @('push', '-q', '--force', 'origin', "${staleTip}:refs/heads/slice/lease")
    Assert-Throws { Remove-SliceFindings $checkout @($found | Where-Object Name -CEQ 'origin/slice/lease') } 'failed'
    Assert-Equal (Get-RemoteHeads $checkout @('refs/heads/slice/lease'))['refs/heads/slice/lease'] $staleTip
    G @('branch', '-f', 'slice/lease', $staleTip)
    Remove-SliceFindings $checkout @($found | Where-Object Name -CEQ 'slice/lease')
    Assert-Equal (G @('rev-parse', 'refs/heads/slice/lease')) $staleTip

    # The scheduled check only reports old heads without a same-repo PR.
    $testScripts = (New-Item -ItemType Directory (Join-Path $checkout 'scripts')).FullName
    foreach ($file in 'check-stale-slices.ps1', 'slice-branches-lib.ps1', 'ci-wait-lib.ps1') {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination $testScripts
    }
    G @('push', '-q', 'origin', "${staleTip}:refs/heads/slice/old-pr")
    function Invoke-RestMethod {
        [pscustomobject]@{ head = @{ repo = @{ full_name = $fixtureRepo }; ref = 'slice/old-pr' } }
        [pscustomobject]@{ head = @{ repo = @{ full_name = 'elsewhere/wren' }; ref = 'slice/stale' } }
    }
    $headsBefore = (Get-RemoteHeads $checkout @('refs/heads/slice/*')).Count
    Assert-Throws { & "$testScripts/check-stale-slices.ps1" -Repo $fixtureRepo } '2 slice branches'
    Assert-Equal (Get-RemoteHeads $checkout @('refs/heads/slice/*')).Count $headsBefore
    Write-Output 'slice branch tests passed'
} finally {
    $env:GIT_CONFIG_GLOBAL = $oldConfig
    $env:GIT_COMMITTER_DATE = $oldDate
    if (-not ([IO.Path]::GetFullPath($scratch).StartsWith((Join-Path $RepoRoot 'test-build/slice-test-'), [StringComparison]::Ordinal))) {
        throw "refusing to remove unexpected scratch path $scratch"
    }
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
