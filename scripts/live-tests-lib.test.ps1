#Requires -Version 7.4
# Tests for live-tests-lib.ps1, on made-up CLI trees of their own under
# test-build/ and made-up test listings.
# Run: pwsh scripts/live-tests-lib.test.ps1 (the gate runs it with the scripts group)
. "$PSScriptRoot/lib.ps1"
. "$PSScriptRoot/live-tests-lib.ps1"

$failures = 0
function Check([string]$Name, [scriptblock]$Test) {
    try {
        & $Test
        Write-Host "ok   $Name"
    } catch {
        $script:failures++
        Write-Host "FAIL ${Name}: $_" -ForegroundColor Red
    }
}
function Assert-Equal($Actual, $Expected) {
    if ($Actual -cne $Expected) { throw "expected '$Expected', got '$Actual'" }
}

$work = Join-Path $RepoRoot "test-build/live-tests-lib-tests/$([guid]::NewGuid().ToString('n'))"

# A CLI folder with an executable in each of `$Versions` and, when given,
# `state.json` and 0.19's `current` as written.
function New-Tree([string]$Name, [string]$Bin, [string[]]$Versions, [string]$State, [string]$Current) {
    $root = Join-Path $work $Name
    foreach ($v in $Versions) {
        $exe = Join-Path $root 'versions' $v $Bin
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $exe) | Out-Null
        Set-Content -LiteralPath $exe -Value 'exe'
    }
    New-Item -ItemType Directory -Force -Path $root | Out-Null
    if ($State) { Set-Content -LiteralPath (Join-Path $root 'state.json') -Value $State }
    if ($Current) { Set-Content -LiteralPath (Join-Path $root 'current') -Value $Current }
    $root
}

try {
    Check 'state.json names the folder, not the version' {
        # A version fetched again beside an unrecorded one gets a suffixed folder.
        $state = '{ "current": { "dir": "2.1.0~1", "version": "2.1.0" }, "previous": { "dir": "2.0.0", "version": "2.0.0" } }'
        $root = New-Tree 'claude-suffixed' 'claude.exe' '2.0.0', '2.1.0~1' $state
        Assert-Equal (Get-ManagedCli $root 'claude.exe') (Join-Path $root 'versions' '2.1.0~1' 'claude.exe')
    }
    Check 'a nested executable, as Codex has' {
        $root = New-Tree 'codex' 'bin/codex.exe' '0.50.0' '{ "current": { "dir": "0.50.0", "version": "0.50.0" } }'
        Assert-Equal (Get-ManagedCli $root 'bin/codex.exe') (Join-Path $root 'versions' '0.50.0' 'bin/codex.exe')
    }
    Check 'state.json wins over a current left beside it' {
        $root = New-Tree 'both' 'claude.exe' '1.0.0', '2.0.0' '{ "current": { "dir": "2.0.0", "version": "2.0.0" } }' '1.0.0'
        Assert-Equal (Get-ManagedCli $root 'claude.exe') (Join-Path $root 'versions' '2.0.0' 'claude.exe')
    }
    Check "0.19's current, before the tree migrates" {
        $root = New-Tree 'legacy' 'claude.exe' '1.0.0' -Current '1.0.0'
        Assert-Equal (Get-ManagedCli $root 'claude.exe') (Join-Path $root 'versions' '1.0.0' 'claude.exe')
    }
    Check 'nothing current yet' {
        $root = New-Tree 'empty-record' 'claude.exe' '1.0.0' '{ "bad": { "1.0.0": { "why": "x", "by": "probe" } } }'
        Assert-Equal (Get-ManagedCli $root 'claude.exe') $null
    }
    Check 'no tree at all' {
        Assert-Equal (Get-ManagedCli (Join-Path $work 'absent') 'claude.exe') $null
    }
    Check 'a record that does not parse names nothing' {
        $root = New-Tree 'garbled' 'claude.exe' '1.0.0' '{ "current": ' '1.0.0'
        Assert-Equal (Get-ManagedCli $root 'claude.exe' 3>$null) $null
    }
    Check 'a folder named but gone' {
        $root = New-Tree 'gone' 'claude.exe' '1.0.0' '{ "current": { "dir": "2.0.0", "version": "2.0.0" } }'
        Assert-Equal (Get-ManagedCli $root 'claude.exe') $null
    }
    Check 'a name that is not a plain folder name' {
        # Each would reach the executable of the tree beside it.
        New-Tree 'outside' 'claude.exe' '1.0.0' | Out-Null
        $i = 0
        foreach ($dir in '..', '../../outside/versions/1.0.0', '..\\..\\outside\\versions\\1.0.0') {
            $root = New-Tree "escape-$(($i++))" 'claude.exe' @() "{ ""current"": { ""dir"": ""$dir"", ""version"": ""1.0.0"" } }"
            Assert-Equal (Get-ManagedCli $root 'claude.exe') $null
        }
    }
    # What a test executable prints of the live tests when not asked to run them.
    $printed = @(
        'running 7 tests'
        'test live::chat_reports_a_failed_turn ... ok'
        'test live::claude_a_turn ... ignored, live: signed in'
        'test live::claude_the_renewal ... ignored, live: signed in; renews its token, only with -Renew'
        'test live::codex_a_turn ... ignored, live: signed in'
        'test live::codex_a_hook ... ignored, live: no sign-in; a throwaway Codex account'
        'test live::probe_client ... ignored, live: a child process of the live endpoint test'
        'test live::the_core_endpoint ... ignored, live: no sign-in; the Codex CLI, no account'
        'test result: ok. 1 passed; 0 failed; 6 ignored; 0 measured; 9 filtered out; finished in 0.10s'
    )
    $tests = @(Get-LiveTests $printed)
    $cli = @{ claude = 'claude.exe'; codex = 'codex.exe' }
    function Split-Run([hashtable]$SignedIn, [hashtable]$Cli, [bool]$Renew) {
        $out = @($tests | ForEach-Object { Get-LiveLeftOut $_ $SignedIn $Cli $Renew })
        @{
            Run      = @($tests.Name | Where-Object { $_ -notin $out.Name }) -replace '^live::' -join ' '
            Left     = @($out.Name) -replace '^live::' -join ' '
            Partial  = [bool]@($out | Where-Object { -not $_.Optional })
            Whys     = @($out.Why)
        }
    }
    Check 'the live tests are read with what each needs' {
        Assert-Equal ($tests.Name -replace '^live::' -join ' ') 'claude_a_turn claude_the_renewal codex_a_turn codex_a_hook the_core_endpoint'
        Assert-Equal ($tests.Provider -join ' ') 'claude claude codex codex codex'
        Assert-Equal (($tests | Where-Object { -not $_.SignIn }).Name -replace '^live::' -join ' ') 'codex_a_hook the_core_endpoint'
    }
    Check 'a listing that does not add up stops the run' {
        $short = @($printed | Where-Object { $_ -notmatch 'codex_a_hook' })
        $said = try { Get-LiveTests $short | Out-Null } catch { "$_" }
        if ($said -notmatch 'left out unsaid') { throw "read as: $said" }
        $said = try { Get-LiveTests 'test live::codex_a_turn ... ignored, live: signed in' | Out-Null } catch { "$_" }
        if ($said -notmatch 'no count') { throw "read as: $said" }
    }
    Check 'a test that does not say whether it needs a sign-in stops the run' {
        $said = try { Get-LiveTests 'test live::codex_new ... ignored, live: needs a lot' } catch { "$_" }
        if ($said -notmatch 'does not say') { throw "read as: $said" }
        $said = try { Get-LiveTests 'test live::codex_new ... ignored' } catch { "$_" }
        if ($said -notmatch 'does not say') { throw "read as: $said" }
    }
    Check 'both signed in is a full run without the renewal' {
        $split = Split-Run @{ claude = $true; codex = $true } $cli $false
        Assert-Equal $split.Left 'claude_the_renewal'
        Assert-Equal $split.Partial $false
        Assert-Equal (Split-Run @{ claude = $true; codex = $true } $cli $true).Left ''
    }
    Check 'no account leaves out what needs a sign-in, and is not a full run' {
        $split = Split-Run @{} $cli $true
        Assert-Equal $split.Run 'codex_a_hook the_core_endpoint'
        Assert-Equal $split.Left 'claude_a_turn claude_the_renewal codex_a_turn'
        Assert-Equal $split.Partial $true
    }
    Check "one provider's account takes the other's that need no sign-in" {
        $split = Split-Run @{ claude = $true } $cli $false
        Assert-Equal $split.Run 'claude_a_turn codex_a_hook the_core_endpoint'
        Assert-Equal $split.Partial $true
        if ($split.Whys -notcontains 'no signed-in Codex account (-CodexAccount)') { throw "why: $($split.Whys)" }
    }
    Check 'no CLI leaves its tests out' {
        $split = Split-Run @{ claude = $true } @{ claude = 'claude.exe' } $true
        Assert-Equal $split.Run 'claude_a_turn claude_the_renewal'
        if ($split.Whys -notcontains 'no Codex CLI found') { throw "why: $($split.Whys)" }
    }
    Check 'the endpoint of an account with no sign-in refuses each request' {
        $endpoint = Start-RefusingEndpoint
        try {
            foreach ($i in 1, 2) {
                $said = Invoke-WebRequest "$($endpoint.Url)/responses" -Method Post -Body ('x' * 100000) -SkipHttpErrorCheck -NoProxy -TimeoutSec 20
                Assert-Equal $said.StatusCode 400
            }
        } finally {
            Stop-RefusingEndpoint $endpoint
        }
    }
    Check 'a second run of a checkout is told so, until the first ends' {
        $path = Join-Path $work 'lock' 'live-tests.lock'
        $first = Lock-LiveRun $path
        try {
            $said = try { (Lock-LiveRun $path).Dispose() } catch { "$_" }
            if ($said -notmatch 'another live run') { throw "said: $said" }
        } finally {
            $first.Dispose()
        }
        Assert-Equal (Test-Path -LiteralPath $path) $false
        (Lock-LiveRun $path).Dispose()
    }

    # An auth.json that holds a login, made up.
    $login = '{ "tokens": { "access_token": "made-up", "refresh_token": "made-up" } }'
    Check "the script's own account is made with its marker, again over a stopped run's" {
        $own = Join-Path $work 'own' 'live-signed-out'
        New-OwnAccount 'openai' $own
        Set-Content -LiteralPath (Join-Path $own 'config.toml') -Value 'left over'
        New-OwnAccount 'openai' $own
        Assert-Equal ((Get-ChildItem -LiteralPath $own -Force).Name -join ' ') '.live-tests-account'
        Remove-OwnAccount 'openai' $own
        Assert-Equal (Test-Path -LiteralPath $own) $false
    }
    Check 'a folder without the marker is neither emptied nor removed' {
        $theirs = Join-Path $work 'unmarked' 'live-signed-out'
        New-Item -ItemType Directory -Force $theirs | Out-Null
        Set-Content -LiteralPath (Join-Path $theirs 'config.toml') -Value 'theirs'
        $said = try { New-OwnAccount 'openai' $theirs } catch { "$_" }
        if ($said -notmatch 'left alone') { throw "said: $said" }
        Remove-OwnAccount 'openai' $theirs 3>$null
        Assert-Equal (Test-Path -LiteralPath (Join-Path $theirs 'config.toml')) $true
    }
    Check 'a sign-in made in it keeps it' {
        $own = Join-Path $work 'signed-since' 'live-signed-out'
        New-OwnAccount 'openai' $own
        $auth = Join-Path $own 'auth.json'
        Set-Content -LiteralPath $auth -Value $login
        Remove-OwnAccount 'openai' $own 3>$null
        Assert-Equal (Test-Path -LiteralPath $auth) $true
        $said = try { New-OwnAccount 'openai' $own } catch { "$_" }
        if ($said -notmatch 'signed in') { throw "said: $said" }
    }
    Check 'a sign-in that cannot be read counts as one, none at all does not' {
        $at = Join-Path $work 'held'
        New-Item -ItemType Directory -Force $at | Out-Null
        Assert-Equal (Test-AccountSignedIn 'openai' $at) $false
        Assert-Equal (Test-AccountSignedIn 'openai' (Join-Path $at 'absent')) $false
        $auth = Join-Path $at 'auth.json'
        Set-Content -LiteralPath $auth -Value '{}'
        Assert-Equal (Test-AccountSignedIn 'openai' $at) $false
        $held = [IO.File]::Open($auth, 'Open', 'ReadWrite', 'None')
        try { Assert-Equal (Test-AccountSignedIn 'openai' $at) $true } finally { $held.Dispose() }
    }
    Check 'what a junction in the account leads to stays' {
        $own = Join-Path $work 'linked-own' 'live-signed-out'
        New-OwnAccount 'openai' $own
        $target = Join-Path $work 'linked-target'
        New-Item -ItemType Directory -Force $target | Out-Null
        Set-Content -LiteralPath (Join-Path $target 'kept.txt') -Value 'kept'
        New-Item -ItemType ($IsWindows ? 'Junction' : 'SymbolicLink') -Path (Join-Path $own 'way-out') -Target $target | Out-Null
        Remove-OwnAccount 'openai' $own
        Assert-Equal (Test-Path -LiteralPath $own) $false
        Assert-Equal (Test-Path -LiteralPath (Join-Path $target 'kept.txt')) $true
    }
    Check 'an emptied variable is unset, and given back as it was' {
        $env:LUNA_LIVE_LIB_WAS = 'before'
        $saved = Set-EnvVars @{ LUNA_LIVE_LIB_WAS = ''; LUNA_LIVE_LIB_NEW = 'set' }
        try {
            Assert-Equal (Test-Path Env:LUNA_LIVE_LIB_WAS) $false
            Assert-Equal $env:LUNA_LIVE_LIB_NEW 'set'
        } finally {
            $null = Set-EnvVars $saved
        }
        Assert-Equal $env:LUNA_LIVE_LIB_WAS 'before'
        Assert-Equal (Test-Path Env:LUNA_LIVE_LIB_NEW) $false
        Remove-Item Env:LUNA_LIVE_LIB_WAS
    }
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}

if ($failures) {
    Write-Host "$failures test(s) failed" -ForegroundColor Red
    exit 1
}
Write-Host 'live-tests-lib tests passed' -ForegroundColor Green
