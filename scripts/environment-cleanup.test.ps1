#Requires -Version 7.4
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/environment-cleanup.ps1"
. "$PSScriptRoot/environment-acceptance.ps1"

function Must-Refuse([scriptblock]$Run, [string]$Message) {
    try { & $Run } catch {
        if ($_.Exception.Message -like "*$Message*") { return }
        throw
    }
    throw "Expected refusal matching $Message"
}

# Real processes under the core's name: the run's own ends, another run's
# lives, and what the run starts never holds the output of the run's caller,
# who still gets its errors.
if ($IsWindows) {
    & {
        $test = Join-Path (Split-Path $PSScriptRoot) "test-build/cleanup-test-$([guid]::NewGuid().ToString('n'))"
        $folders = 'own/core/build', 'other/core/build' | ForEach-Object { (New-Item -ItemType Directory -Path (Join-Path $test $_)).FullName }
        $processes = @()
        $caller = $null
        try {
            foreach ($folder in $folders) {
                $copy = Join-Path $folder 'rm-luna-test-core.exe'
                Copy-Item -LiteralPath "$env:SystemRoot\System32\ping.exe" -Destination $copy
                $processes += Start-Process $copy '-n 120 127.0.0.1' -PassThru -WindowStyle Hidden
            }
            $stage = (Resolve-Path (Join-Path $test 'own')).Path
            Stop-FailedNativeFixture
            if (!$processes[0].WaitForExit(5000)) { throw 'The core of a failed run was left running' }
            if ($processes[1].HasExited) { throw 'The core of another run was ended' }

            $run = Join-Path $test 'run.ps1'
            [IO.File]::WriteAllText($run, @'
param($Cleanup, $Exe)
. $Cleanup
$start = [Diagnostics.ProcessStartInfo]::new($Exe, '-n 120 127.0.0.1')
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$p = Start-WithoutOurOutput $start
# The same start again, as after a Quit.
$again = Start-WithoutOurOutput $start
$again.Kill()
$failing = [Diagnostics.ProcessStartInfo]::new($env:ComSpec, '/c echo early failure 1>&2')
$failing.UseShellExecute = $false
(Start-WithoutOurOutput $failing).WaitForExit()
[Console]::Out.WriteLine("started $($p.Id)")
'@)
            $start = [Diagnostics.ProcessStartInfo]::new((Get-Process -Id $PID).Path)
            foreach ($arg in '-NoProfile', '-File', $run, "$PSScriptRoot/environment-cleanup.ps1", (Join-Path $folders[0] 'rm-luna-test-core.exe')) {
                $start.ArgumentList.Add($arg)
            }
            $start.UseShellExecute = $false
            $start.RedirectStandardOutput = $start.RedirectStandardError = $true
            $caller = [Diagnostics.Process]::Start($start)
            $said = $caller.StandardOutput.ReadToEndAsync()
            $errors = $caller.StandardError.ReadToEndAsync()
            if (![Threading.Tasks.Task]::WaitAll(@($said, $errors), 30000)) { throw 'The output of the caller stayed open' }
            if ($errors.Result -notmatch 'early failure') { throw "What a start says on stderr was lost: $($errors.Result)" }
            if ($said.Result -notmatch 'started \d+' -or @(Native-FixtureCores).Count -ne 1) { throw "Nothing was left running to check: $($said.Result)" }
        } finally {
            if ($caller) { $caller.Dispose() }
            foreach ($own in 'own', 'other') {
                $stage = Join-Path (Resolve-Path $test).Path $own
                Stop-FailedNativeFixture
            }
            $processes | ForEach-Object Dispose
            Remove-Item -LiteralPath $test -Recurse
        }
    }
}

function Driver($Command) {
    if ($Command -cne 'stop-native-idle') { throw 'Cleanup asked for an unsealed stop' }
    if ($nativeReply -is [string]) { throw $nativeReply }
    @{ stopped = $nativeReply }
}
function Native-FixtureCores { if ($nativePresent) { @{ ProcessId = 1234 } } }
$nativePresent = $false
$nativeReply = $true
Stop-NativeFixture
$nativeReply = 'busy core'
Must-Refuse { Stop-NativeFixture } 'busy core'
$nativeReply = 'unreadable discovery'
Must-Refuse { Stop-NativeFixture } 'unreadable discovery'
$nativeReply = $true
$nativePresent = $true
Must-Refuse { Stop-NativeFixture } 'No verified idle stop'

# The core's refusal right after a failure is asked again, no other answer.
& {
    function Stop-NativeFixture { $script:tries++; if ($tries -le $refusals) { throw $answer } }
    $answer = 'Provision test driver failed: fixture core 1234 refused the idle stop: busy'
    $refusals = 2
    $script:tries = 0
    Stop-NativeFixtureWithin 30 1
    if ($tries -ne 3) { throw "Not asked until it agreed: $tries" }
    $refusals = [int]::MaxValue
    Must-Refuse { Stop-NativeFixtureWithin 0 1 } 'refused the idle stop'
    foreach ($answer in 'cannot prove fixture core 1234 is idle and of this build', 'No verified idle stop of the staged native core') {
        $script:tries = 0
        Must-Refuse { Stop-NativeFixtureWithin 30 1 } $answer
        if ($tries -ne 1) { throw "Asked again: $answer" }
    }
}

# The run's own end: what stays fails a run that passed, and is kept for the
# next one to look at.
function Record-Acceptance($Name, $Value = $true) { $recorded[$Name] = $Value }
function Clear-Run([string]$Folder, [switch]$Apply, [switch]$Idle) {
    if ($Folder -cne $stage -or !$Apply) { throw 'Cleanup did not clear its own run' }
    $asked.Add([bool]$Idle)
    $stays
}
function Save-RunLedger($Folder, $Ledger) { $saved.Add($Ledger.ended) }
$SignedInHold = 'signed in'
$stage = $PSScriptRoot
$evidence = @{ backend = 'fixture'; kernel = 'fixture' }
$recorded = @{}
$asked = [Collections.Generic.List[bool]]::new()
$saved = [Collections.Generic.List[bool]]::new()
$cleanup = [Collections.Generic.List[string]]::new()
$runLedger = @{ ended = $false }
$Case = 'EndToEnd'
$stays = @()
Invoke-FixtureCleanup 3>$null
if ($saved.Count -or $recorded.cleanup.left.Count) { throw 'A clean end left a word' }
$stays = @('a volume left: No matching creation stamp')
Must-Refuse { Invoke-FixtureCleanup 3>$null } 'No matching creation stamp'
if (!$saved[0] -or $recorded.cleanup.left[0] -cne $stays[0]) { throw 'What stays was not written down' }
$cleanup.Clear()
$Case = 'ProviderProbe'
$stays = @('a volume left: signed in')
$guest = @{ State = @{ Running = $true } }
$registry = $PSCommandPath
function Checkpoint { @{ image_id = 'image'; record = @{ id = 'probe'; containerId = 'guest' } } }
function Assert-Container { $guest }
function Driver($Command) {
    if ($Command[0] -ceq 'status') { return @{ welcome = @{ sessions = $sessions } } }
    if ($Command[0] -cne 'stop-idle') { throw 'Cleanup asked for an unsealed stop' }
    $guest.State.Running = $false
}
$sessions = 1
Must-Refuse { Invoke-FixtureCleanup 3>$null } 'active sessions'
$cleanup.Clear()
$sessions = 0
Invoke-FixtureCleanup 3>$null
$stays = @('a volume left: No matching creation stamp; signed in')
Must-Refuse { Invoke-FixtureCleanup 3>$null } 'No matching creation stamp; signed in'
$cleanup.Clear()
if ("$asked" -cne 'False False False True True') { throw "Only a guest stopped idle gives up a probe's things: $asked" }

function Until($What, [scriptblock]$Ready) { if (!(& $Ready)) { throw "Timed out waiting for $What" } }
& {
    . "$PSScriptRoot/environment-probe.ps1"
    $name = 'fixture'
    $entry = @{ record = @{ id = 'disposable' } }
    $live = @(@{ provider = 'claude'; id = 'first' }, @{ provider = 'codex'; id = 'second' })
    $commands = [Collections.Generic.List[string]]::new()
    $seated = 'Some("first"), Some("second")'
    function Get-ProbeReply($Command, $Pattern) {
        if ($Command -eq 'dump') {
            if ("drive: board 1 layout 2 seats [$seated] peek None keyboard terminal" -notmatch $Pattern) { throw 'Unexpected board query' }
            return $Matches[1]
        }
        '2'
    }
    function Drive([string[]]$Lines) { $commands.AddRange($Lines) }
    function Expect-Drive($Command, $Pattern) { $commands.Add("$Command $Pattern") }
    function Observe($Request) {
        if ($Request.id -cne $expected) { throw 'Wrong probe session' }
        @{ prompt = $true; mcp = $true; screen = $true }
    }
    foreach ($row in $live) {
        $commands.Clear()
        $expected = $row.id
        Invoke-ProbeTurn $row
        if (($commands -join ',') -notmatch 'luna_session_list') { throw 'Missing MCP request' }
    }
    function Observe { @{ prompt = $true; mcp = $false } }
    Must-Refuse { Invoke-ProbeTurn $live[0] } 'authenticated Luna MCP result'
    function Observe { @{ id = 'unrelated' } }
    $commands.Clear()
    Must-Refuse { Stop-InterruptedProbe } 'Incomplete probe chat identities'
    if ($commands.Count -ne 1 -or $commands[0] -cne 'panel none') { throw 'Input reached an unverified session' }
    function Observe { @{ id = 'login:claude:acceptance-claude' } }
    function Driver { @{ welcome = @{ sessions = 0 } } }
    Stop-InterruptedProbe
    if (!$commands.Contains('delete 0') -or !$commands.Contains('yes')) { throw 'Interrupted login left an account' }
    & {
        function Get-ProbeReply { $reply }
        $reply = 'overflow'
        Must-Refuse { Invoke-ProbeLogin claude } 'exceeded the probe limit'
        $reply = 'dropped'
        Must-Refuse { Invoke-ProbeLogin submit } 'dropped the reply'
    }
    $root = '/fixture'
    function Observe($Request) {
        if ($Request.op -ceq 'list') { return $survivors }
        $commands.Add("$($Request.op) $($Request.id)")
        @{ prompt = $true; exited = $true }
    }
    $live[0].account = "$root/.luna/accounts/anthropic/acceptance-claude"
    $live[1].account = "$root/.luna/accounts/openai/acceptance-codex"
    foreach ($row in $live) { $row.cwd = "$root/projects" }
    foreach ($row in $live) {
        $survivors = @($row)
        $seated = if ($row.provider -ceq 'claude') { 'Some("first"), None' } else { 'Some("first"), Some("second")' }
        $commands.Clear()
        Stop-InterruptedProbe
        $pane = if ($row.provider -ceq 'claude') { 1 } else { 2 }
        if (!$commands.Contains("arm $($row.id)") -or !$commands.Contains("focus $pane") -or
            ($commands -join ',') -notmatch 'text /exit,keys enter,inspect .*delete 0,.*yes,.*delete 0,.*yes') {
            throw "Failed to clean up a lone $($row.provider) chat and both accounts"
        }
    }
    $seated = 'Some("unrelated"), None'
    $commands.Clear()
    Must-Refuse { Stop-InterruptedProbe } 'verified guest chat has no pane'
    if ($commands.Contains('text /exit')) { throw 'Input reached a different pane' }
    $survivors = @($live[0], $live[0])
    Must-Refuse { Stop-InterruptedProbe } 'Incomplete probe chat identities'
    $survivors = @($live[0], $live[1].Clone())
    $survivors[1].account = $live[0].account
    $commands.Clear()
    Must-Refuse { Stop-InterruptedProbe } 'Incomplete probe chat identities'
    if ($commands.Contains('text /exit') -or $commands.Contains('delete 0')) { throw 'Cleanup trusted a different account' }
    & {
        $RepoRoot = Split-Path -Parent $PSScriptRoot
        function New-ProbeDirectory {}
        function Invoke-Switch { if ($failRun) { throw 'Original error' } }
        function Remove-ProbeDirectory { throw 'Cleanup error' }
        $failRun = $true
        Must-Refuse { Invoke-BackgroundProbe } 'Original error'
        $failRun = $false
        Must-Refuse { Invoke-BackgroundProbe } 'Cleanup error'
    }
    if ($IsWindows) {
        . "$PSScriptRoot/lib.ps1"
        . "$PSScriptRoot/release-lib.ps1"
        $RepoRoot = Join-Path $RepoRoot "test-build/probe-check-$([guid]::NewGuid().ToString('n'))"
        $build = New-Item -ItemType Directory -Force (Join-Path $RepoRoot 'test-build')
        $handoff = Join-Path $RepoRoot 'test-build/probe-signin'
        & {
            $handoff = $build.FullName
            Must-Refuse { Remove-ProbeDirectory } 'Unexpected probe directory'
        }
        New-ProbeDirectory
        try {
            if (!(Get-Acl -LiteralPath $handoff).AreAccessRulesProtected) { throw 'Expected a private directory' }
            $reply = Join-Path $handoff 'in.txt'
            $pending = @{}
            if (Test-ProbeReplyReady $reply $pending) { throw 'Accepted an absent file' }
            [IO.File]::WriteAllText($reply, 'part')
            if (Test-ProbeReplyReady $reply $pending) { throw 'Accepted a first write' }
            [IO.File]::AppendAllText($reply, ' two')
            if (Test-ProbeReplyReady $reply $pending) { throw 'Accepted a changing file' }
            if (!(Test-ProbeReplyReady $reply $pending)) { throw 'Ignored a stable file' }
            [IO.File]::WriteAllText((Join-Path $handoff 'out.txt'), 'fixture')
            $extra = New-Item -ItemType Directory -Path (Join-Path $handoff 'editor')
            [IO.File]::WriteAllText((Join-Path $extra 'temp'), 'fixture')
        } finally { Remove-ProbeDirectory }
        if (Test-Path -LiteralPath $handoff) { throw 'The handoff survived cleanup' }
        [IO.Directory]::Delete($build.FullName)
        [IO.Directory]::Delete($RepoRoot)
    }
}
Write-Host 'Environment cleanup and background probe tests passed'
