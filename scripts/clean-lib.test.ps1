#Requires -Version 7.4
# What clean.ps1 would take, on made-up worktrees, a throwaway repository and a
# made-up Docker, and that removing takes exactly that.
. "$PSScriptRoot/clean-lib.ps1"

$scratch = (New-Item -ItemType Directory -Force (Join-Path $RepoRoot "test-build/clean-test-$([guid]::NewGuid().ToString('n'))")).FullName
$main = Join-Path $scratch 'main'
$other = Join-Path $scratch 'other'
$linked = Join-Path $scratch 'linked'
$linkType = if ($IsWindows) { 'Junction' } else { 'SymbolicLink' }

# Ages are counted from 20 days ahead: what is made here has a creation time of
# now, which cannot be set back everywhere, so "recent" is written in the future.
$start = [datetime]::UtcNow
$CleanNow = $start.AddDays(20)
$old = $start.AddDays(-20)
$recent = $start.AddDays(10) # 10 days old: a target goes, a leftover stays
$fresh = $CleanNow

# A file of a few bytes under $scratch, last written at $When.
function New-File([string]$Path, [datetime]$When = $old) {
    $full = Join-Path $scratch $Path
    New-Item -ItemType Directory -Force (Split-Path -Parent $full) | Out-Null
    Set-Content -LiteralPath $full -Value $Path
    (Get-Item -LiteralPath $full -Force).LastWriteTimeUtc = $When
}
function Name-Of($Finding) { [IO.Path]::GetRelativePath($scratch, $Finding.Name).Replace('\', '/') }
function Assert-There([string[]]$Paths) {
    foreach ($path in $Paths) { if (-not (Test-Path -LiteralPath (Join-Path $scratch $path))) { throw "Removed: $path" } }
}

$a, $b, $c = ('a' * 32), ('b' * 32), ('c' * 32)
$t = 'main/test-build'
# Ours, and old enough.
New-File "$t/target/CACHEDIR.TAG" $recent
New-File 'other/src-tauri/target/.rustc_info.json' $recent
New-File "$t/run.log"
New-File "$t/w13a-$a-proxy"
New-File "$t/acceptance-artifacts-$a/core-fingerprint.txt"
New-File "$t/provision-$a/library/skills/fixture/SKILL.md"
New-File "$t/shots/before/chats-4-light.png"
New-File "$t/shots/before/fit/dialog-new-chat-dark-683x400.png"
# Ours, and written of late.
New-File "$t/fresh.log" $recent
New-File "$t/shots/after/chats-4-light.png" $fresh
New-File "$t/provision-$b/old.json"
New-File "$t/provision-$b/new.json" $recent
New-File 'main/src-tauri/target/.rustc_info.json' $fresh
# No mark of cargo.
New-File 'main/src-tauri/fuzz/target/notes'
# What a person may have written, by name or among the shots.
New-File "$t/env-work.patch"
New-File "$t/wave.md"
New-File "$t/message.txt"
New-File "$t/shots/plan.md"
New-File "$t/shots/compare/notes.md"
New-File "$t/shots/by-hand/mockup.html"
New-File "$t/shots/by-hand/make.py"
New-File "$t/shots/drawn/chats-4-light.png"
New-File "$t/shots/drawn/side-by-side.png"
New-File "$t/shots/sketch.png"
# No name of ours: a clone with old files, the test build's settings.
New-File "$t/probe-clone/.git/HEAD"
New-File "$t/probe-clone/work.rs"
New-File "$t/settings.json"
New-File "$t/accounts/anthropic/one/credentials.log"
# Names of ours that must stay: a clone or a worktree inside, a link, in use.
New-File "$t/linux-cargo-$a/clone/.git/HEAD"
New-File "$t/linux-cargo-$a/clone/work.rs"
New-File "$t/notices/nc/target.json"
New-File "$t/probe-check-$a/held/check.ps1"
New-File "$t/check-text-$a/own.json"
New-File "$t/bind-$a/unreadable.json"
New-File 'elsewhere/kept.log'
New-Item -ItemType $linkType -Path (Join-Path $main "test-build/check-text-$a/out") -Target (Join-Path $scratch 'elsewhere') | Out-Null
# A worktree whose test-build/ and src-tauri/ are links: nothing through them.
New-File 'elsewhere/target/.rustc_info.json'
New-Item -ItemType Directory -Force $linked | Out-Null
New-Item -ItemType $linkType -Path (Join-Path $linked 'test-build') -Target (Join-Path $scratch 'elsewhere') | Out-Null
New-Item -ItemType $linkType -Path (Join-Path $linked 'src-tauri') -Target (Join-Path $scratch 'elsewhere') | Out-Null
New-File 'other/test-build/target/CACHEDIR.TAG' $recent
New-File 'other/test-build/target/debug/.cargo-lock' $recent

# One folder that cannot be read.
$measure = ${function:Measure-Tree}
function Measure-Tree([string]$Path) {
    if ($Path -like "*bind-$a") { throw 'Access to the path is denied.' }
    & $measure $Path
}

$worktrees = $main, $other, $linked, (Join-Path $main 'test-build/notices/nc')
# As a container's inspect prints it: JSON doubles each separator.
$script = (Join-Path $main "test-build/probe-check-$a/held/check.ps1").Replace('\', '/').Replace('/', '\\')
$held = @(ConvertTo-HeldText "{`"Source`": `"$script`"}")
$lock = [IO.File]::Open((Join-Path $other 'test-build/target/debug/.cargo-lock'), 'Open', 'ReadWrite', 'None')
try {
    $found = @(Find-Leftovers $worktrees $held)
    $taken = @($found | Where-Object Delete | ForEach-Object { Name-Of $_ } | Sort-Object)
    $expected = @("$t/acceptance-artifacts-$a", "$t/provision-$a", "$t/run.log", "$t/shots/before", "$t/target",
        "$t/w13a-$a-proxy", 'other/src-tauri/target') | Sort-Object
    if ("$taken" -cne "$expected") { throw "Expected to take $expected, takes: $taken" }
    $kept = @{}
    foreach ($finding in $found | Where-Object { -not $_.Delete }) { $kept[(Name-Of $finding)] = $finding.Why }
    foreach ($case in @(
            @("$t/env-work.patch", 'notes, text or a patch'),
            @("$t/wave.md", 'notes, text or a patch'),
            @("$t/message.txt", 'notes, text or a patch'),
            @("$t/shots/plan.md", 'not only pictures'),
            @("$t/shots/compare", 'not only pictures'),
            @("$t/shots/by-hand", 'not only pictures'),
            @("$t/shots/drawn", 'not only pictures'),
            @("$t/shots/sketch.png", 'not only pictures'),
            @("$t/probe-clone", 'no name'),
            @("$t/settings.json", 'no name'),
            @("$t/linux-cargo-$a", 'git checkout'),
            @("$t/notices", 'git checkout'),
            @("$t/probe-check-$a", 'in use'),
            @("$t/check-text-$a", 'a link'),
            @("$t/bind-$a", 'cannot be read'),
            @('main/src-tauri/fuzz/target', 'no mark of cargo'),
            @('linked/test-build', 'a link'),
            @('linked/src-tauri/target', 'through a link'),
            @('other/test-build/target', 'cargo holds'))) {
        if ($kept[$case[0]] -notmatch $case[1]) { throw "Expected $($case[0]) kept for '$($case[1])', not '$($kept[$case[0]])'" }
    }
    if ($found.Name -match 'accounts(?!-)') { throw 'Sign-ins should not even be listed' }

    # Judged again before it goes: written into since the list, or a clone in it.
    New-File "$t/acceptance-artifacts-$a/just-written.json" $fresh
    New-File "$t/provision-$a/clone/.git/HEAD"
    $left = @{}
    foreach ($finding in $found | Where-Object Delete) { $left[(Name-Of $finding)] = Remove-Finding $finding $held }
    if ($left["$t/acceptance-artifacts-$a"] -notmatch 'used since') { throw "Written since the list: $($left["$t/acceptance-artifacts-$a"])" }
    if ($left["$t/provision-$a"] -notmatch 'git checkout') { throw "A clone since the list: $($left["$t/provision-$a"])" }
    foreach ($name in $expected | Where-Object { $_ -notin "$t/acceptance-artifacts-$a", "$t/provision-$a" }) {
        if (Test-Path -LiteralPath (Join-Path $scratch $name)) { throw "Not removed: $name" }
    }
    Assert-There "$t/acceptance-artifacts-$a/core-fingerprint.txt", "$t/provision-$a/clone/.git/HEAD", "$t/env-work.patch",
        "$t/wave.md", "$t/probe-clone/work.rs", "$t/linux-cargo-$a/clone/work.rs", "$t/notices/nc/target.json",
        "$t/accounts/anthropic/one/credentials.log", "$t/shots/by-hand/make.py", 'elsewhere/kept.log', 'elsewhere/target/.rustc_info.json'
    $refused = try { Remove-Finding (New-Finding 'leftover' $main '' $null 'kept' $false) @(); $false } catch { $true }
    if (-not $refused -or -not (Test-Path -LiteralPath $main)) { throw 'A finding not marked for removal was removed' }

    # Copied in today with an old write time: it is as old as its copy.
    New-File 'copied/test-build/old.log'
    New-File "copied/test-build/image-baseline-$a/old.json"
    $CleanNow = $null
    $early = @(Find-Leftovers (Join-Path $scratch 'copied') @() | ForEach-Object { Name-Of $_ })
    if ($early) { throw "Judged by the write time alone: $early" }
    $CleanNow = $start.AddDays(20)

    # The Windows tests' temp folders: an old one goes, another's name is not looked at.
    New-File 'temp/luna-windows-tests-0000aaaa/luna-some-test-1/file'
    New-File 'temp/luna-windows-tests-0000bbbb/file' $recent
    New-File 'temp/luna-windows-tests-mine/file'
    $temps = @(Find-TestTemp @() (Join-Path $scratch 'temp') | ForEach-Object { "$($_.Delete) $(Name-Of $_)" })
    if ("$temps" -cne 'True temp/luna-windows-tests-0000aaaa False temp/luna-windows-tests-mine') {
        throw "Expected the old test temp folder taken and the unknown one named: $temps"
    }

    # A shots/ folder that cannot be read is a line, and the rest is still judged.
    New-File 'locked/test-build/shots/before/chats-4-light.png'
    New-File 'locked/test-build/run.log'
    $lines = @(& {
            function Get-ChildItem {
                if ($args -like '*shots') { throw 'Access to the path is denied.' }
                Microsoft.PowerShell.Management\Get-ChildItem @args
            }
            Find-Leftovers (Join-Path $scratch 'locked') @()
        } | ForEach-Object { "$($_.Delete) $(Name-Of $_)" } | Sort-Object)
    if ("$lines" -cne 'False locked/test-build/shots True locked/test-build/run.log') { throw "An unreadable shots/: $lines" }

    # A folder of no known kind is as old as the newest thing in it, and a large
    # one is named however new.
    New-File 'unknown/test-build/busy/old.json'
    New-File 'unknown/test-build/busy/deep/new.json' $fresh
    New-File 'unknown/test-build/still/old.json'
    $unknown = @(Find-Leftovers (Join-Path $scratch 'unknown') @() | ForEach-Object { "$($_.Delete) $(Name-Of $_)" })
    if ("$unknown" -cne 'False unknown/test-build/still') { throw "Expected only the unused unknown folder named: $unknown" }
    $unknown = @(& { $LargeUnknown = 1; Find-Leftovers (Join-Path $scratch 'unknown') @() } | ForEach-Object { Name-Of $_ } | Sort-Object)
    if ("$unknown" -cne 'unknown/test-build/busy unknown/test-build/still') { throw "A large folder in use stayed unnamed: $unknown" }

    # An environment run's record holds its folder while a volume it names exists.
    $record = @{ cleanup = @{ retainedVolumes = @('luna-env-fixture') } } | ConvertTo-Json -Depth 4
    New-File "record/test-build/provision-$a/acceptance.json"
    Set-Content -LiteralPath (Join-Path $scratch "record/test-build/provision-$a/acceptance.json") -Value $record
    function Find-Record { @(Find-Leftovers (Join-Path $scratch 'record') @()) }
    $holds = & { function docker { $global:LASTEXITCODE = 0; 'other', 'luna-env-fixture' }; Find-Record }
    if ($holds.Delete -or $holds.Why -notmatch 'still exists: luna-env-fixture') { throw "A named volume: $($holds.Why)" }
    $unasked = & { function docker { $global:LASTEXITCODE = 1 }; Find-Record }
    if ($unasked.Delete -or $unasked.Why -notmatch 'cannot say') { throw "No answer from Docker: $($unasked.Why)" }
    $gone = & { function docker { $global:LASTEXITCODE = 0; 'other', 'luna-env-fixture-2' }; Find-Record }
    if (-not $gone.Delete) { throw "Its volumes are gone: $($gone.Why)" }
    $left = & { function docker { $global:LASTEXITCODE = 0; 'luna-env-fixture' }; Remove-Finding $gone @() }
    if ($left -notmatch 'still exists') { throw "A volume back since the list: $left" }
    Assert-There "record/test-build/provision-$a/acceptance.json"
    New-File "record/test-build/provision-$a/run-ledger.json"
    $ledger = & { function docker { $global:LASTEXITCODE = 0 }; Find-Record }
    if ($ledger.Delete -or $ledger.Why -notmatch 'environment-tests.ps1 -Clean') { throw "A run's ledger: $($ledger.Why)" }

    # The tests' temp folders, by the names their sources give; no other luna* goes.
    New-Item -ItemType Directory -Force (Join-Path $scratch 'source/src/deep') | Out-Null
    Set-Content -LiteralPath (Join-Path $scratch 'source/src/deep/tests.rs') -Value @'
let a = std::env::temp_dir().join(format!("luna-settings-{}", std::process::id()));
let b = std::env::temp_dir().join(format!(
    "luna-gsync-{tag}-{}",
    std::process::id()
));
let c = std::env::temp_dir().join(format!("luna ignore parity {}", std::process::id()));
let d = std::env::temp_dir().join(format!("luna-{id}-{}.jsonl", std::process::id()));
'@
    $gone = 999999999 # no process has it
    $ours = "luna-settings-$gone", "luna-gsync-a-b-$gone", "luna ignore parity $gone"
    foreach ($name in $ours + "luna-settings-$PID" + 'luna-settings-123x', "luna-other-$gone", 'luna-snags') {
        New-File "tests-temp/$name/file"
    }
    New-File "tests-temp/luna-settings-888888888/file" $fresh
    New-File "tests-temp/luna-gsync-git-$gone/repo/.git/HEAD"
    $tests = @(Find-TestTemp @() (Join-Path $scratch 'tests-temp') (Join-Path $scratch 'source'))
    $taken = @($tests | Where-Object Delete | ForEach-Object Name | Split-Path -Leaf | Sort-Object)
    if ("$taken" -cne "$($ours | Sort-Object)") { throw "Expected to take $ours, takes: $taken" }
    $kept = @{}
    foreach ($finding in $tests | Where-Object { -not $_.Delete }) { $kept[(Split-Path -Leaf $finding.Name)] = $finding.Why }
    foreach ($case in @(
            @("luna-settings-$PID", 'a process runs'),
            @('luna-settings-888888888', 'used in the last'),
            @("luna-gsync-git-$gone", 'git checkout'),
            @('luna-settings-123x', 'no name'),
            @("luna-other-$gone", 'no name'),
            @('luna-snags', 'no name'))) {
        if ($kept[$case[0]] -notmatch $case[1]) { throw "Expected $($case[0]) kept for '$($case[1])', not '$($kept[$case[0]])'" }
    }
    # The patterns read from this repository's own tests.
    $names = @(Get-TestNames (Join-Path $RepoRoot 'src-tauri'))
    foreach ($name in 'luna-settings-1', 'luna-claude-fixture-1-2', 'luna-updater-stage-1') {
        if (-not ($names | Where-Object { $name -cmatch $_ })) { throw "No test's pattern matches $name" }
    }
    if ($names | Where-Object { 'luna-windows-tests-12345678' -cmatch $_ -or 'luna-1' -cmatch $_ }) { throw 'A pattern is too wide' }

    # Without a docker command nothing calls it.
    & { function docker { throw 'docker was called' }; $null = Get-HeldTexts $false }

    # clean.ps1 whole, in a repository made here, with no Docker to reach.
    $repo = Join-Path $scratch 'repo'
    $outer = Join-Path $scratch 'outer'
    foreach ($at in $repo, (Join-Path $outer 'copy')) {
        New-Item -ItemType Directory -Force (Join-Path $at 'scripts') | Out-Null
        foreach ($file in 'lib.ps1', 'clean-lib.ps1', 'slice-branches-lib.ps1', 'ci-wait-lib.ps1', 'clean.ps1', 'trim-target.sh') {
            Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination (Join-Path $at 'scripts')
        }
    }
    New-Item -ItemType File (Join-Path $scratch 'gitconfig') | Out-Null
    $env:GIT_CONFIG_GLOBAL = Join-Path $scratch 'gitconfig'
    git -C $repo init -q
    git -C $repo -c user.name=test -c user.email=test@example.invalid commit -q --allow-empty -m start
    git -C $outer init -q
    # A worktree with a name outside ASCII, among the shots.
    $word = -join [char[]](0x43F, 0x440, 0x43E, 0x431, 0x430)
    git -C $repo worktree add -q --detach "test-build/shots/$word"
    if ($LASTEXITCODE) { throw 'git worktree add failed' }
    New-File "repo/test-build/shots/$word/work.rs"
    New-File 'repo/test-build/shots/before/chats-4-light.png'
    New-File 'outer/copy/test-build/run.log'
    New-Item -ItemType Directory -Force (Join-Path $repo 'src-tauri/src') | Out-Null
    Set-Content -LiteralPath (Join-Path $repo 'src-tauri/src/tests.rs') -Value 'format!("luna-whole-{}", std::process::id())'
    New-File 'temp/luna-whole-999999999/file'
    $env:DOCKER_HOST = 'tcp://127.0.0.1:1'
    $env:TEMP = $env:TMP = $env:TMPDIR = Join-Path $scratch 'temp'
    # A console on an OEM code page, as Windows starts one.
    function Invoke-Clean([string]$At) {
        $run = "`$CleanNow = [datetime]::UtcNow.AddDays(20); `$LunaBuildLockName = 'Local\luna-clean-test'; " +
            "[Console]::OutputEncoding = [Text.Encoding]::GetEncoding(437); & '$At/scripts/clean.ps1' -Apply"
        pwsh -NoProfile -Command $run 2>&1 | Out-String
    }
    $said = Invoke-Clean $repo
    if ($LASTEXITCODE) { throw "clean.ps1 failed: $said" }
    Assert-There "repo/test-build/shots/$word/work.rs"
    if (Test-Path -LiteralPath (Join-Path $scratch 'temp/luna-whole-999999999')) { throw "A test's temp folder stayed: $said" }
    if (Test-Path -LiteralPath (Join-Path $repo 'test-build/shots/before')) { throw "Old shots stayed: $said" }
    # A worktree git names and the disk lacks: nothing is judged.
    Move-Item -LiteralPath (Join-Path $repo "test-build/shots/$word") -Destination (Join-Path $scratch 'moved')
    New-File 'repo/test-build/shots/later/chats-4-light.png'
    $said = Invoke-Clean $repo
    if (-not $LASTEXITCODE -or $said -notmatch 'not\s+there') { throw "Expected a stop for a missing worktree: $said" }
    Assert-There 'repo/test-build/shots/later/chats-4-light.png'
    # A copy without .git inside another repository is not that repository.
    $said = Invoke-Clean (Join-Path $outer 'copy')
    if (-not $LASTEXITCODE -or $said -notmatch 'not\s+the\s+root') { throw "Expected a stop outside a root: $said" }
    Assert-There 'outer/copy/test-build/run.log'

    # Volumes: only an old checkout copy no container has is taken.
    $copy = "luna-checkout-$a"
    $busy = "luna-checkout-$b"
    $new = "luna-checkout-$c"
    $calls = [Collections.Generic.List[string]]::new()
    function docker {
        $global:LASTEXITCODE = 0
        if ("$($args[0]) $($args[1])" -eq 'volume ls') {
            return $copy, $busy, $new, 'luna-linux-target', 'luna-env-1-home', 'luna-env-2-home', 'acme-db', 'luna-checkout-mine',
                'luna-new-cache'
        }
        if ("$($args[0])" -eq 'ps') { if ("$args" -like "*$busy*" -or "$args" -like '*luna-env-2-home') { return 'container' } else { return } }
        if ("$($args[0]) $($args[1])" -eq 'volume inspect') {
            $made = if ($args[-1] -eq $new) { [datetime]::UtcNow } else { [datetime]::UtcNow.AddDays(-20) }
            return ConvertTo-Json $made.ToString('o')
        }
        $calls.Add("$args")
    }
    $volumes = @(Find-CheckoutVolumes)
    $take = @($volumes | Where-Object Delete | ForEach-Object Name)
    if ("$take" -cne $copy) { throw "Expected only $copy taken: $take" }
    $named = @($volumes | Where-Object { -not $_.Delete } | ForEach-Object Name)
    if ("$named" -cne 'luna-env-1-home luna-new-cache') { throw "Expected the unheld environment's and the unknown volume named: $named" }
    foreach ($finding in $volumes | Where-Object Delete) { $null = Remove-Finding $finding @() }
    if ("$calls" -cne "volume rm $copy") { throw "Expected one plain volume remove: $calls" }
    Write-Output 'clean-lib tests passed'
} finally {
    $lock.Dispose()
    # The links first, so that removing the folder goes through none.
    foreach ($at in (Join-Path $main "test-build/check-text-$a/out"), (Join-Path $linked 'test-build'), (Join-Path $linked 'src-tauri')) {
        if (Test-Path -LiteralPath $at) { (Get-Item -LiteralPath $at -Force).Delete() }
    }
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
