. "$PSScriptRoot/ci-wait-lib.ps1"

function Invoke-SliceGit([string]$Root, [string[]]$GitArgs) {
    $previousEncoding = [Console]::OutputEncoding
    try {
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
        $result = git --no-replace-objects -C $Root @GitArgs
        if ($LASTEXITCODE) { throw "git $($GitArgs[0]) failed (exit $LASTEXITCODE)" }
        $result
    } finally { [Console]::OutputEncoding = $previousEncoding }
}

function Get-SliceOrigin([string]$Root) {
    $url = Invoke-SliceGit $Root @('remote', 'get-url', 'origin')
    $pushUrls = @(Invoke-SliceGit $Root @('remote', 'get-url', '--push', '--all', 'origin'))
    $repo = Get-RepoFromUrl $url
    if (-not $repo) { throw 'origin must point to a GitHub repository' }
    if ($pushUrls.Count -ne 1 -or (Get-RepoFromUrl $pushUrls[0]) -ne $repo) {
        throw 'origin must have one push URL for the same GitHub repository as its fetch URL'
    }
    $repo
}

function Get-RemoteHeads([string]$Root, [string[]]$Patterns) {
    $heads = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    foreach ($line in Invoke-SliceGit $Root (@('ls-remote', '--heads', 'origin') + $Patterns)) {
        $sha, $ref = $line -split "`t", 2
        $heads.Add($ref, $sha)
    }
    return ,$heads
}

function Get-RemoteTipDates([string]$Root, [string[]]$Tips) {
    $dates = @{}
    if ($Tips) {
        $objects = @($Tips | git --no-replace-objects -C $Root cat-file --batch-check)
        if ($LASTEXITCODE) { throw 'git cat-file could not check the remote branch objects' }
        $missing = @($objects | Where-Object { $_ -match ' missing$' } | ForEach-Object { ($_ -split ' ')[0] })
        if ($missing) {
            # Read objects for the advertised tips without moving any refs.
            $missing | git -C $Root fetch --quiet --no-tags --no-write-fetch-head --no-auto-maintenance --refmap= --stdin origin
            if ($LASTEXITCODE) { throw 'could not fetch remote branch objects' }
        }
        $times = @($Tips | git --no-replace-objects -C $Root log --no-walk --format='%H %ct' --stdin)
        if ($LASTEXITCODE) { throw 'git log could not read remote tip dates' }
        foreach ($line in $times) { $tip, $time = $line -split ' ', 2; $dates[$tip] = $time }
        foreach ($tip in $Tips) { if (-not $dates.ContainsKey($tip)) { throw "Git returned no commit date for $tip" } }
    }
    return $dates
}

function Get-LocalSlices([string]$Root) {
    foreach ($line in Invoke-SliceGit $Root @('for-each-ref', '--format=%(refname)%09%(objectname)%09%(committerdate:unix)%09%(symref)%09%(worktreepath)', 'refs/heads/slice/')) {
        $ref, $sha, $date, $symbolic, $worktree = $line -split "`t", 5
        [pscustomobject]@{ Ref = $ref; Sha = $sha; Date = $date; Symbolic = $symbolic; Worktree = $worktree; Remote = $false }
    }
}

function Get-OpenPullHeads([string]$Repo) {
    $result = Invoke-Gh @('api', '--paginate', "repos/$Repo/pulls?state=open&per_page=100", '--jq',
        '.[] | select(.head.repo != null) | [.head.repo.full_name, .head.ref] | @tsv')
    if ($result.Code) { throw "could not read open pull requests: $($result.Out -join ' ')" }
    foreach ($line in $result.Out) {
        $headRepo, $head = $line -split "`t", 2
        if (-not $head) { throw 'unexpected open pull request response' }
        if ($headRepo -eq $Repo) { "refs/heads/$head" }
    }
}

function Remove-RemoteSlice([string]$Root, [string]$Ref, [string]$Sha) {
    if ($Ref -cnotlike 'refs/heads/slice/*') { throw "refusing to delete $Ref" }
    Invoke-SliceGit $Root @('-c', 'remote.origin.mirror=false', 'push', '--no-follow-tags', '--recurse-submodules=no',
        "--force-with-lease=${Ref}:$Sha", 'origin', ":$Ref") | Out-Host
}

function Remove-LocalSlice([string]$Root, [string]$Ref, [string]$Sha) {
    if ($Ref -cnotlike 'refs/heads/slice/*') { throw "refusing to delete $Ref" }
    $local = Get-LocalSlices $Root | Where-Object Ref -CEQ $Ref
    if (-not $local) { return 'the local branch is already gone' }
    if ($local.Worktree) { return "checked out in $($local.Worktree)" }
    if ($local.Symbolic -or $local.Sha -cne $Sha) { return 'the local ref changed' }
    Invoke-SliceGit $Root @('update-ref', '--no-deref', '-d', $Ref, $Sha) | Out-Null
}
