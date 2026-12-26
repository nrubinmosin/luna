# What clean.ps1 finds and removes, apart from it so tests can point it at
# made-up repositories, folders and volumes. Each finding says what it is,
# how big, when it was last used, why, and whether -Apply takes it.
#
# Build leftovers must be recognized by kind. Slice branches need evidence of
# landing. Other entries in the places looked at are only named.
. "$PSScriptRoot/lib.ps1"
. "$PSScriptRoot/slice-branches-lib.ps1"

# Cargo targets not built for this long go whole; the other kinds live twice as
# long.
$TargetUnused = [timespan]::FromDays(7)
$LeftoverUnused = [timespan]::FromDays(14)

# The cargo targets of a worktree, by where the scripts build them.
$TargetPlaces = 'test-build/target', 'test-build/fake-cli-release-target', 'src-tauri/target', 'src-tauri/fuzz/target'

# What a script writes in test-build/, by the exact name it gives it. A new
# script's scratch is only named until its pattern is here.
$hex = '[0-9a-f]{32}'
$GeneratedFolders = "provision-$hex", 'provision-artifacts', "bind-$hex", "acceptance-artifacts-$hex", "image-baseline-$hex",
    'environment-test', "fake-cli-$hex", "w13a2?-$hex-work", 'probe-signin', "probe-check-$hex",
    "(check-text|linux-cargo|clean-test|slice-test|repair-test|windows-filter)-$hex", 'trim-target-[A-Za-z0-9]{6}', 'test-accounts-selftest-[0-9a-f]{8}',
    '(check-changes|live-tests-lib|notices-lib|release-lib|supply-chain)-tests', 'notices', 'live-tests', 'windows-tests',
    'windows-tests-package'
$GeneratedFiles = '.*\.log', "w13a2?-$hex-proxy", "windows-tests-$hex\.json"
# What a person writes: notes, set-aside work. Never removed by name.
$Written = '\.(md|txt|patch)$'
# A picture as gpui-shots.ps1 names it (the window crate's shots.rs). People put
# other things in shots/ by hand: a set holding any is theirs.
$Shot = '^[a-z0-9_-]+-(light|dark)(-\d+x\d+)?(@\d+)?\.png$'
# A folder of no known kind this large is named however new it is.
$LargeUnknown = 1GB

function New-Finding([string]$Kind, [string]$Name, [string]$Size, $Used, [string]$Why, [bool]$Delete, $Judged = $null) {
    [pscustomobject]@{ Kind = $Kind; Name = $Name; Size = $Size; Used = $Used; Why = $Why; Delete = $Delete; Judged = $Judged }
}

function Format-Size([long]$Bytes) {
    if ($Bytes -ge 1GB) { '{0:n1} GB' -f ($Bytes / 1GB) } else { '{0:n0} MB' -f ($Bytes / 1MB) }
}

# The time ages are counted from; a test sets $CleanNow ahead.
function Get-CleanNow { (Get-Variable CleanNow -ValueOnly -ErrorAction SilentlyContinue) ?? [datetime]::UtcNow }

function Test-Link([IO.FileSystemInfo]$Item) { [bool]($Item.Attributes -band [IO.FileAttributes]::ReparsePoint) }

# The later of creation and last write: a file copied in keeps its old write time.
function Get-Touched([IO.FileSystemInfo]$Item) {
    if ($Item.CreationTimeUtc -gt $Item.LastWriteTimeUtc) { $Item.CreationTimeUtc } else { $Item.LastWriteTimeUtc }
}

# A file or folder as a whole, never through a link: its size, when anything in
# it was last made or written, and whether it holds a link, a git checkout or a
# file that is no shot of ours. Throws where a folder cannot be read.
function Measure-Tree([string]$Path) {
    $top = Get-Item -LiteralPath $Path -Force
    $found = [pscustomobject]@{ Bytes = 0L; Used = (Get-Touched $top); Link = (Test-Link $top); Git = $false; Other = $false }
    if ($found.Link) { return $found }
    if (-not $top.PSIsContainer) {
        $found.Bytes = $top.Length
        $found.Other = $top.Name -notmatch $Shot
    } else {
        $every = [IO.EnumerationOptions]@{ AttributesToSkip = 0; IgnoreInaccessible = $false }
        $pending = [Collections.Generic.Stack[IO.DirectoryInfo]]::new()
        $pending.Push($top)
        while ($pending.Count) {
            foreach ($entry in $pending.Pop().EnumerateFileSystemInfos('*', $every)) {
                if ($entry.Name -eq '.git') { $found.Git = $true }
                if (Test-Link $entry) { $found.Link = $true; continue }
                $touched = Get-Touched $entry
                if ($touched -gt $found.Used) { $found.Used = $touched }
                if ($entry -is [IO.DirectoryInfo]) { $pending.Push($entry); continue }
                $found.Bytes += $entry.Length
                if ($entry.Name -notmatch $Shot) { $found.Other = $true }
            }
        }
    }
    # Linux tells .NET no creation time; its status change time, which a copy
    # cannot set back either, stands for it.
    if ($IsLinux) {
        $changed = find $Path -printf '%C@\n' | ForEach-Object { [double]$_ } | Measure-Object -Maximum
        if ($LASTEXITCODE) { throw "find could not read all of $Path" }
        $at = [datetime]::UnixEpoch.AddSeconds($changed.Maximum)
        if ($at -gt $found.Used) { $found.Used = $at }
    }
    $found
}

# A path as text that can be looked for in another: forward slashes, one at a
# time (JSON doubles them), and a Docker Desktop mount source turned back into
# this machine's path.
function ConvertTo-HeldText([string]$Text) {
    $Text = $Text.Replace('\', '/') -replace '/{2,}', '/' -replace '(/run/desktop/mnt/host|/host_mnt)/([a-z])/', '$2:/'
    if ($IsWindows) { $Text.ToLowerInvariant() } else { $Text }
}

# What running processes and containers name: their executables, command lines
# and mounted folders.
function Get-HeldTexts([bool]$Docker = $true) {
    $texts = @(if ($IsWindows) {
            Get-CimInstance Win32_Process | ForEach-Object { $_.ExecutablePath; $_.CommandLine }
        } else {
            Get-Process | ForEach-Object { $_.Path; $_.CommandLine }
        })
    if ($Docker) {
        $containers = @(docker ps -q 2>$null)
        if ($containers) { $texts += @(docker inspect --format '{{range .Mounts}}{{println .Source}}{{end}}' @containers 2>$null) }
        $global:LASTEXITCODE = 0
    }
    @($texts | Where-Object { $_ } | ForEach-Object { ConvertTo-HeldText $_ })
}

function Test-Held([string]$Path, [string[]]$Held) {
    $pattern = [regex]::Escape((ConvertTo-HeldText $Path).TrimEnd('/')) + '($|[/\s":;,''])'
    [bool]($Held -match $pattern)
}

# Whether cargo holds a lock in a target: it keeps the file open while it does.
function Test-CargoLocked([string]$Target) {
    foreach ($lock in Get-ChildItem -LiteralPath $Target -Filter .cargo-lock -Recurse -Depth 3 -Force -File) {
        try { [IO.File]::Open($lock.FullName, 'Open', 'Read', 'None').Dispose() } catch [IO.IOException] { return $true }
    }
    $false
}

# Whether a folder on the way from $Root down to $Path is a link.
function Test-ThroughLink([string]$Root, [string]$Path) {
    $at = $Root
    foreach ($part in [IO.Path]::GetRelativePath($Root, $Path) -split '[\\/]') {
        $at = Join-Path $at $part
        if (Test-Link (Get-Item -LiteralPath $at -Force)) { return $true }
    }
    $false
}

# Why a folder with environment-tests.ps1's ledger or record stays: what the run
# left is found by them, so it goes only once that has.
function Get-RecordHold([string]$Folder) {
    if (Test-Path -LiteralPath (Join-Path $Folder 'run-ledger.json')) {
        return 'its run left something: ./scripts/environment-tests.ps1 -Clean lists it'
    }
    $record = Join-Path $Folder 'acceptance.json'
    if (-not (Test-Path -LiteralPath $record)) { return }
    try { $volumes = @(docker volume ls --format '{{.Name}}' 2>$null); $asked = -not $LASTEXITCODE }
    catch { $asked = $false }
    $global:LASTEXITCODE = 0
    if (-not $asked) { return 'holds acceptance.json, and Docker cannot say whether the volumes it names are gone' }
    $text = Get-Content -LiteralPath $record -Raw
    $left = @($volumes | Where-Object { "$text".Contains("`"$_`"") })
    if ($left) { "its acceptance.json names a volume that still exists: $($left[0])" }
}

# Judges one thing of a known kind: nothing while it is in use of late (with
# ListYoung it is named instead), else a finding that says whether it goes. $Judged holds what it was judged by, so
# that the same is asked again right before it is removed.
function Get-Judged([hashtable]$Judged, [string[]]$Held) {
    $kind, $path = $Judged.Kind, $Judged.Path
    try {
        if (Test-ThroughLink $Judged.Root $path) { return New-Finding $kind $path '' $null 'kept: reached through a link' $false }
        $tree = Measure-Tree $path
        $young = (Get-CleanNow) - $tree.Used -lt $Judged.Unused
        if ($young -and -not $Judged.ListYoung) { return }
        $record = if ($kind -eq 'leftover') { Get-RecordHold $path }
        $inside = (ConvertTo-HeldText $path).TrimEnd('/') + '/'
        $keep = if ($young) { "used in the last $($Judged.Unused.Days) days" }
        elseif ($tree.Link) { 'a link, or holds one' }
        elseif ($tree.Git -or ($Judged.Worktrees | Where-Object { ((ConvertTo-HeldText $_).TrimEnd('/') + '/').StartsWith($inside) })) {
            'holds a git checkout'
        } elseif ($tree.Other -and $Judged.ByHand) { 'not only pictures our scripts write' }
        elseif (Test-Held $path $Held) { 'in use: a running process or container names it' }
        elseif ($null -ne $Judged.Id -and (Get-Process -Id $Judged.Id -ErrorAction SilentlyContinue)) {
            'a process runs under the id it is named for'
        } elseif ($record) { $record }
        elseif ($kind -eq 'target') {
            # Cargo's own marks. A folder made before cargo came to it (the
            # scripts make src-tauri/target) has no CACHEDIR.TAG.
            if (-not (@('CACHEDIR.TAG', '.rustc_info.json') | Where-Object { Test-Path -LiteralPath (Join-Path $path $_) })) {
                if (-not $tree.Bytes) { return }
                'no mark of cargo in it'
            } elseif (Test-CargoLocked $path) { 'in use: cargo holds its lock' }
        }
        New-Finding $kind $path (Format-Size $tree.Bytes) $tree.Used $(if ($keep) { "kept: $keep" } else { $Judged.Why }) (-not $keep) $Judged
    } catch {
        New-Finding $kind $path '' $null "kept: cannot be read: $($_.Exception.Message)" $false
    }
}

# What stays because nothing here is known to make it, named once it is as old as
# a leftover, or large whatever its age. A folder is as old as the newest thing
# in it.
function Get-Named([IO.FileSystemInfo]$Item) {
    try { $tree = Measure-Tree $Item.FullName }
    catch { return New-Finding 'leftover' $Item.FullName '' $null "kept: cannot be read: $($_.Exception.Message)" $false }
    if ((Get-CleanNow) - $tree.Used -lt $LeftoverUnused -and $tree.Bytes -lt $LargeUnknown) { return }
    $why = if (-not $Item.PSIsContainer -and $Item.Name -match $Written) { 'notes, text or a patch' } else { 'no name our scripts or tests give' }
    New-Finding 'leftover' $Item.FullName (Format-Size $tree.Bytes) $tree.Used "kept: $why" $false
}

# The cargo targets and test-build/ leftovers of these worktrees.
function Find-Leftovers([string[]]$Worktrees, [string[]]$Held) {
    $days = "of ours, unused for $($LeftoverUnused.Days) days"
    foreach ($root in $Worktrees) {
        foreach ($relative in $TargetPlaces) {
            $path = Join-Path $root $relative
            if (-not (Test-Path -LiteralPath $path)) { continue }
            Get-Judged @{ Kind = 'target'; Root = $root; Path = $path; Unused = $TargetUnused; Worktrees = $Worktrees
                Why = "a cargo target not built in $($TargetUnused.Days) days" } $Held
        }
        $testBuild = Join-Path $root 'test-build'
        if (-not (Test-Path -LiteralPath $testBuild)) { continue }
        try {
            if (Test-Link (Get-Item -LiteralPath $testBuild -Force)) {
                New-Finding 'leftover' $testBuild '' $null 'kept: test-build is a link' $false
                continue
            }
            $items = @(Get-ChildItem -LiteralPath $testBuild -Force)
        } catch {
            New-Finding 'leftover' $testBuild '' $null "kept: cannot be read: $($_.Exception.Message)" $false
            continue
        }
        foreach ($item in $items) {
            $name = $item.Name
            # accounts holds sign-ins; the targets are judged above.
            if ($name -eq 'accounts' -or "test-build/$name" -in $TargetPlaces) { continue }
            $judged = @{ Kind = 'leftover'; Root = $root; Path = $item.FullName; Unused = $LeftoverUnused; Worktrees = $Worktrees }
            if ($name -eq 'shots' -and $item.PSIsContainer -and -not (Test-Link $item)) {
                # Each set of shots has its own age.
                try { $sets = @(Get-ChildItem -LiteralPath $item.FullName -Force) }
                catch {
                    New-Finding 'leftover' $item.FullName '' $null "kept: cannot be read: $($_.Exception.Message)" $false
                    continue
                }
                foreach ($one in $sets) {
                    $set = $judged.Clone()
                    $set.Path, $set.Why, $set.ByHand = $one.FullName, "shots $days", $true
                    Get-Judged $set $Held
                }
                continue
            }
            $patterns = if ($item.PSIsContainer) { $GeneratedFolders } else { $GeneratedFiles }
            if ($patterns | Where-Object { $name -match "^($_)$" }) {
                $judged.Why = "a $(if ($item.PSIsContainer) { 'folder' } else { 'file' }) $days"
                Get-Judged $judged $Held
            } else {
                Get-Named $item
            }
        }
    }
}

# The names the tests give their folders in temp, luna-<name>-<process id>, as
# patterns read from the format! that makes each, so that no list kept here
# falls behind the tests. The first {} is the id; a {tag} is a word of a test's.
function Get-TestNames([string]$Source) {
    $made = 'format!\(\s*"(luna[- ][a-z][^"\\]*)"\s*,\s*std::process::id\(\)'
    $files = 'src', 'crates', 'tests' | ForEach-Object { Join-Path $Source $_ } | Where-Object { Test-Path -LiteralPath $_ } |
        ForEach-Object { Get-ChildItem -LiteralPath $_ -Filter *.rs -Recurse -File }
    @(foreach ($file in $files) {
            foreach ($match in [regex]::Matches([IO.File]::ReadAllText($file.FullName), $made)) {
                $name = [regex]::Escape($match.Groups[1].Value)
                $at = $name.IndexOf('\{}')
                if ($at -lt 0) { continue }
                '^' + ($name.Remove($at, 3).Insert($at, '(?<id>\d+)') -replace '\\\{\w+}', '[\w-]+') + '$'
            }
        }) | Sort-Object -Unique
}

# What the tests left directly in temp: the folder of a Windows test run that
# failed or was cut off (windows-tests.ps1; the next run of its checkout empties
# it, and a checkout that is gone has no next run), and the tests' own, named for
# their process. Any other luna* there is only named.
function Find-TestTemp([string[]]$Held, [string]$Temp = [IO.Path]::GetTempPath(), [string]$Source = (Join-Path $RepoRoot 'src-tauri')) {
    $names = @(Get-TestNames $Source)
    try { $items = @(Get-ChildItem -LiteralPath $Temp -Filter 'luna*' -Force) }
    catch { return New-Finding 'leftover' $Temp '' $null "kept: cannot be read: $($_.Exception.Message)" $false }
    foreach ($item in $items) {
        $judged = @{ Kind = 'leftover'; Root = $Temp; Path = $item.FullName; Unused = $LeftoverUnused; Worktrees = @() }
        $own = $names | Where-Object { $item.PSIsContainer -and $item.Name -cmatch $_ } | Select-Object -First 1
        if ($item.PSIsContainer -and $item.Name -cmatch '^luna-windows-tests-[0-9a-f]{8}$') {
            $judged.Why = "a test run's temp folder unused for $($LeftoverUnused.Days) days"
        } elseif ($own -and $item.Name -cmatch $own -and $null -ne ($Matches.id -as [int])) {
            $judged.Id, $judged.ListYoung = [int]$Matches.id, $true
            $judged.Why = "a test's temp folder unused for $($LeftoverUnused.Days) days"
        } else {
            Get-Named $item
            continue
        }
        Get-Judged $judged $Held
    }
}

function Test-SamePath([string]$One, [string]$Other) {
    $a, $b = ($One, $Other | ForEach-Object { [IO.Path]::GetFullPath($_).TrimEnd('\', '/') })
    if ($IsWindows) { $a -eq $b } else { $a -ceq $b }
}

# The worktrees of the repository whose root is $Root. Anything git says that
# does not fit the disk stops the run: what is protected would be unknown.
function Get-CleanWorktrees([string]$Root) {
    $was = [Console]::OutputEncoding
    try {
        # git writes paths as UTF-8, whatever the console's code page.
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
        $top = git -C $Root rev-parse --show-toplevel
        # A copy without .git inside another repository would be judged as that one.
        if ($LASTEXITCODE -or -not (Test-SamePath $top $Root)) { throw "$Root is not the root of a git checkout: nothing is judged" }
        $lines = @(git -C $Root worktree list --porcelain)
        if ($LASTEXITCODE) { throw 'git worktree list failed: nothing is judged' }
    } finally {
        [Console]::OutputEncoding = $was
    }
    foreach ($line in $lines | Where-Object { $_ -like 'worktree *' }) {
        $path = [IO.Path]::GetFullPath($line.Substring(9))
        if (-not (Test-Path -LiteralPath $path)) {
            throw "git names a worktree at $path, which is not there (git worktree prune): nothing is judged"
        }
        $path
    }
}

# Raw diff keys use Git's quoted path and the exact mode and object at that path.
# For removal, also require a historical removal of that specific preimage.
function Get-SliceFileVersions([string[]]$Raw) {
    foreach ($line in $Raw) {
        if (-not $line) { continue }
        if ($line -cnotmatch '^:(\d{6}) (\d{6}) ([0-9a-f]+) ([0-9a-f]+) [AMDT]\t(.+)$') {
            throw 'unexpected Git raw diff record'
        }
        if ($Matches[2] -eq '000000') { "delete $($Matches[1]) $($Matches[3]) $($Matches[5])" }
        else { "$($Matches[2]) $($Matches[4]) $($Matches[5])" }
    }
}

function Find-SliceBranches([string]$Root) {
    $local = @(Get-LocalSlices $Root)
    $remote = $null
    $master = $repo = $hold = $null
    $pulls = @()
    $dates = @{}
    try {
        if ('origin' -cnotin @(Invoke-SliceGit $Root @('remote'))) { throw 'no origin remote' }
        $remote = Get-RemoteHeads $Root @('refs/heads/master', 'refs/heads/slice/*')
        $master = $remote['refs/heads/master']
        $remote.Remove('refs/heads/master') | Out-Null
        if (-not $local -and -not $remote.Count) { return }
        $dates = Get-RemoteTipDates $Root (@($remote.Values) + @($master) | Where-Object { $_ } | Select-Object -Unique)
        if (-not $master) { throw 'origin has no master branch' }
        $repo = Get-SliceOrigin $Root
        $pulls = @(Get-OpenPullHeads $repo)
    } catch { $hold = $_.Exception.Message }

    $worktrees = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    foreach ($item in $local) { if ($item.Worktree) { $worktrees.Add($item.Ref, $item.Worktree) } }
    $items = @($local) + @(if ($remote) {
        foreach ($ref in $remote.Keys) {
            [pscustomobject]@{ Ref = $ref; Sha = $remote[$ref]; Date = $dates[$remote[$ref]]; Symbolic = $null; Remote = $true }
        }
    })
    if (-not $remote -and $hold) { New-Finding 'branch' 'origin/slice/*' '' $null "kept: $hold" $false }
    $verdicts = @{}
    $history = $null
    $rawOptions = '--raw', '--no-abbrev', '--no-renames', '--no-ext-diff', '--no-color', '--no-relative'
    foreach ($item in $items) {
        $branch = $item.Ref.Substring('refs/heads/'.Length)
        $name = if ($item.Remote) { "origin/$branch" } else { $branch }
        $used = if ($item.Date) { [datetimeoffset]::FromUnixTimeSeconds([long]$item.Date).UtcDateTime }
        $why = if ($worktrees.ContainsKey($item.Ref)) { "kept: checked out in $($worktrees[$item.Ref])" }
        elseif ($item.Ref -cin $pulls) { 'kept: has an open pull request' }
        elseif ($item.Symbolic) { 'kept: symbolic ref' }
        elseif ($hold) { "kept: $hold" }
        else {
            if (-not $verdicts.ContainsKey($item.Sha)) {
                $verdicts[$item.Sha] = try {
                    $bases = @(Invoke-SliceGit $Root @('merge-base', '--all', $master, $item.Sha))
                    if ($item.Sha -cin $bases) { 'its tip is in origin/master history' }
                    elseif ($bases.Count -eq 1) {
                        if ($null -eq $history) {
                            $index = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
                            $raw = Invoke-SliceGit $Root (@('-c', 'core.quotePath=true', 'log', '--format=', '--root', '--diff-merges=first-parent') + $rawOptions + $master)
                            foreach ($version in Get-SliceFileVersions $raw) { $null = $index.Add($version) }
                            $history = $index
                        }
                        $raw = Invoke-SliceGit $Root (@('-c', 'core.quotePath=true', 'diff') + $rawOptions + @($bases[0], $item.Sha, '--'))
                        $versions = @(Get-SliceFileVersions $raw)
                        if ($versions -and -not ($versions | Where-Object { -not $history.Contains($_) })) {
                            'all changed file versions occur in origin/master history'
                        }
                    }
                } catch { "kept: proof could not be completed: $($_.Exception.Message)" }
            }
            $verdicts[$item.Sha] ?? 'kept: landing has not been proven'
        }
        $judged = @{ Ref = $item.Ref; Sha = $item.Sha; Remote = $item.Remote; Master = $master; Repo = $repo }
        New-Finding 'branch' $name '' $used $why ($why -cnotlike 'kept:*') $judged
    }
}

function Remove-SliceFindings([string]$Root, $Findings) {
    if (-not $Findings) { return }
    $repo = Get-SliceOrigin $Root
    $heads = Get-RemoteHeads $Root @('refs/heads/master')
    $pulls = @(Get-OpenPullHeads $repo)
    $failures = [Collections.Generic.List[string]]::new()
    foreach ($finding in $Findings) {
        $item = $finding.Judged
        if (-not $finding.Delete -or $item.Ref -cnotlike 'refs/heads/slice/*') { throw "refusing to delete $($finding.Name)" }
        $local = Get-LocalSlices $Root | Where-Object Ref -CEQ $item.Ref
        $keep = if ($repo -ne $item.Repo -or $heads['refs/heads/master'] -cne $item.Master) { 'origin or its master tip changed since the proof' }
        elseif ($item.Ref -cin $pulls) { 'now has an open pull request' }
        elseif ($local -and $local.Worktree) { "checked out in $($local.Worktree)" }
        if (-not $keep) {
            try {
                if ($item.Remote) { Remove-RemoteSlice $Root $item.Ref $item.Sha }
                else { $keep = Remove-LocalSlice $Root $item.Ref $item.Sha }
            } catch {
                $failures.Add($finding.Name)
                Write-Host "not removed $($finding.Name): $_"
                continue
            }
        }
        if ($keep) { Write-Host "left $($finding.Name): $keep" }
        else { Write-Host "removed $($finding.Name) at $($item.Sha)" }
    }
    if ($failures.Count) { throw "branch cleanup failed for $($failures -join ', ')" }
}

# The named volumes of Luna's builds. Only the checkout copies and the Linux
# target are ever touched; an environment's (luna-env-*) that no container has,
# and any other luna-* volume, is only named; anyone else's is not this script's.
$KnownVolumes = 'luna-linux-target', 'luna-linux-cargo-registry', 'luna-cargo-registry', 'luna-xwin-cache', 'luna-fuzz-target'

# Checkout copies a check left behind: no container, and older than any copy
# still waiting for its run to start.
function Find-CheckoutVolumes([string]$Pattern = '^luna-checkout-[0-9a-f]{32}$') {
    foreach ($name in @(docker volume ls --format '{{.Name}}')) {
        if ($name -cmatch '^luna-env-') {
            if (-not (docker ps -a -q --filter "volume=$name")) {
                New-Finding 'volume' $name '' $null "kept: an environment's volume no container has" $false
            }
            continue
        }
        if ($name -cnotmatch $Pattern) {
            if ($name -cmatch '^luna-' -and $name -cnotmatch '^luna-checkout-' -and $name -cnotin $KnownVolumes) {
                New-Finding 'volume' $name '' $null 'kept: not a volume this script knows' $false
            }
            continue
        }
        if (docker ps -a -q --filter "volume=$name") { continue }
        $made = [datetimeoffset]::new((docker volume inspect --format '{{json .CreatedAt}}' $name | ConvertFrom-Json))
        if ([datetimeoffset]::UtcNow - $made -lt [timespan]::FromHours(1)) { continue }
        New-Finding 'volume' $name '' $made.UtcDateTime 'a checkout copy no container has' $true
    }
}

# The newest Linux check image here, to run trim-target.sh in; none is built.
function Get-TrimImage {
    $tag = @(docker image ls luna-linuxcheck --format '{{.Tag}}')[0]
    if ($tag) { "luna-linuxcheck:$tag" }
}

function Invoke-Trim([string]$Volume, [string]$Image, [string]$Mount, [string]$Script) {
    Invoke-Checked "trimming $Volume" {
        docker run --rm --network none -v "${Volume}:/target$Mount" -v "$(Join-Path $PSScriptRoot 'trim-target.sh'):/trim-target.sh:ro" `
            $Image bash -c (ConvertTo-BashScript $Script)
    }
}

# What the Linux target volume holds past its size (trim-target.sh).
function Find-TargetExcess([string]$Volume = 'luna-linux-target', [int]$MaxMiB = $LinuxTargetMaxMiB) {
    if ($Volume -cnotin @(docker volume ls --format '{{.Name}}')) { return }
    $image = Get-TrimImage
    if (-not $image) { return New-Finding 'volume' $Volume '' $null 'kept: not measured, there is no luna-linuxcheck image' $false }
    if (docker ps -q --filter "volume=$Volume") { return New-Finding 'volume' $Volume '' $null 'kept: in use by a container' $false }
    $units = @(Invoke-Trim $Volume $image ':ro' "bash /trim-target.sh /target $MaxMiB --list" | Where-Object { $_ -match "^\d+`t" })
    if (-not $units) { return }
    $sum = 0L
    $latest = 0L
    foreach ($unit in $units) {
        $mib, $used, $null = $unit -split "`t"
        $sum += [long]$mib
        $latest = [Math]::Max($latest, [long]$used)
    }
    New-Finding 'volume' $Volume (Format-Size ($sum * 1MB)) ([datetimeoffset]::FromUnixTimeSeconds($latest).UtcDateTime) `
        "over $([Math]::Round($MaxMiB / 1024, 1)) GB: its $($units.Count) units unused the longest" $true
}

# Removes one finding marked Delete, after judging it again: returns why where it
# now stays. A volume's trim waits for the lock the builds in it take.
function Remove-Finding($Finding, [string[]]$Held, [int]$MaxMiB = $LinuxTargetMaxMiB) {
    if (-not $Finding.Delete) { throw "$($Finding.Name) is not to be removed" }
    if ($Finding.Kind -ne 'volume') {
        $now = Get-Judged $Finding.Judged $Held
        if (-not $now) { return 'used since it was listed' }
        if (-not $now.Delete) { return $now.Why -replace '^kept: ' }
        Remove-Item -LiteralPath $Finding.Name -Recurse -Force
    } elseif ($Finding.Name -cmatch '^luna-checkout-') {
        # Without -f, so Docker refuses one a container took meanwhile.
        Invoke-Checked "removing $($Finding.Name)" { docker volume rm $Finding.Name | Out-Null }
    } else {
        Invoke-Trim $Finding.Name (Get-TrimImage) '' "exec 9>/target/.linux-check.lock; flock 9; bash /trim-target.sh /target $MaxMiB"
    }
}
