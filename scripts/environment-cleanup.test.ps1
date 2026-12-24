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

function Assert-Engine {}
function Remove-AcceptanceWorkload { throw 'invalid workload receipt' }
function Checkpoint { throw 'invalid checkpoint' }
function Record-Acceptance($Name, $Value = $true) { $recorded[$Name] = $Value }
function Docker-Checked([string[]]$Arguments, [int]$Seconds, [switch]$AllowFailure) {
    $script:calls.Add(($Arguments -join ' '))
    switch ($Arguments[0..1] -join ' ') {
        'container inspect' {
            @{ Id = $registryContainer; Image = $registryImage; Mounts = @(); Config = @{ Labels = @{ $testLabel = $nonce } }; Name = "/$registryName" } |
                ConvertTo-Json -Depth 4 -Compress
        }
        'container rm' {}
        'image inspect' {
            @{ Code = 0; Out = (@{ Id = $Arguments[-1]; Config = @{ Labels = @{ $testLabel = $nonce } } } | ConvertTo-Json -Depth 4 -Compress) }
        }
        'image rm' {}
        'image ls' { if ($Arguments[-1] -ceq "reference=$registryTag") { "sha256:$('c' * 64)" } }
        'volume ls' {
            if ($Arguments[-1] -ceq "name=^$foreign$") { throw 'foreign volume query failed' }
            $volume
        }
        default { throw "Unexpected Docker command: $Arguments" }
    }
}

$Case = 'EndToEnd'
$stage = $PSScriptRoot
$registry = $PSCommandPath # Exists, but the mocked checkpoint is broken.
$registryName = 'registry-test'
$registryTag = 'env-image-fixture:registry-test'
$registryContainer = 'b' * 64
$registryImage = "sha256:$('c' * 64)"
$imageId = "sha256:$('d' * 64)"
$image = 'env-luna:provision-test'
$Sidecar = $false
$volume = 'p-test'
$foreign = 'foreign-test'
$suffix = '-luna-test'
$nonce = 'a' * 32
$testLabel = 'fixture-label'
$partialId = $updateImageId = $updateTag = $fixtureTag = $null
$evidence = @{ composeProject = 'acceptance-test' }
$recorded = @{}
$calls = [Collections.Generic.List[string]]::new()
$cleanup = [Collections.Generic.List[string]]::new()
$retainedVolumes = [Collections.Generic.List[string]]::new()
$retainedImages = [Collections.Generic.List[string]]::new()

& {
    Set-StrictMode -Version Latest
    $evidence = [ordered]@{ assertions = [ordered]@{}; backend = 'fixture'; kernel = 'fixture' }
    # An early failure has neither a Compose project nor a creation receipt.
    Must-Refuse { Invoke-FixtureCleanup } 'invalid checkpoint'
    if ($calls -cnotcontains "container rm -f $registryContainer" -or ($cleanup -join ' ') -match 'Compose|engine:') {
        throw 'Missing Compose evidence blocked independent cleanup'
    }
    $calls.Clear()
    $cleanup.Clear()
    $retainedVolumes.Clear()
    Must-Refuse { Remove-ManagementFixtures } 'invalid checkpoint'
    $evidence.assertions.confirmedRemoval = $true
    Remove-ManagementFixtures
}

Must-Refuse { Invoke-FixtureCleanup } 'invalid checkpoint'
foreach ($expected in "container rm -f $registryContainer", "image rm --no-prune $registryImage", "image rm --no-prune $imageId") {
    if ($calls -cnotcontains $expected) { throw "Fault prevented independent cleanup: $expected" }
}
if ($recorded.cleanup.retainedVolumes -cnotcontains $volume -or ($recorded.cleanup.failures -join ' ') -notmatch 'foreign volume query failed') {
    throw 'Volume inventory did not survive independent cleanup failures'
}

$registryImage = $registryContainer = $null
$calls.Clear()
$cleanup.Clear()
Must-Refuse { Invoke-FixtureCleanup } 'tag retained'
if ($recorded.cleanup.retainedImages -cnotcontains $registryTag -or ($calls | Where-Object { $_ -like "image rm*$registryTag*" })) {
    throw 'Registry tag without an image ID was not inventoried safely'
}

function Until($What, [scriptblock]$Ready) { if (!(& $Ready)) { throw "Timed out waiting for $What" } }
& {
    Set-StrictMode -Version Latest
    $owner = 'owner'
    $flavor = 'flavor'
    $roleLabel = 'role'
    $cleanup = [Collections.Generic.List[string]]::new()
    $retainedVolumes = [Collections.Generic.List[string]]::new()
    $proxy = '3' * 64
    $bridge = '4' * 64
    $resource = "luna-env-$nonce"
    $removed = [Collections.Generic.List[string]]::new()
    function Assert-RemovalReceipt($Expected, $Seen) {
        if ($Expected -cne $Seen) { throw 'Unclaimed object' }
    }
    function Assert-Container($Receipt, $EnvId, $Role, $Image) {
        if ($Receipt -cne $proxy -or $EnvId -cne $nonce -or $Role -cne $which -or $Image -cne $imageId) { throw 'Wrong proxy' }
        @{ Name = "/$resource-proxy$suffix" }
    }
    function Docker-Checked([string[]]$Arguments) {
        switch ($Arguments[0..1] -join ' ') {
            'container ls' { $proxy }
            'network ls' { $bridge }
            'network inspect' {
                @{ Id = $bridge; Name = "$resource-bridge$suffix"; Driver = 'bridge'
                   Labels = @{ owner = $nonce; flavor = 'test'; role = 'bridge' } } | ConvertTo-Json -Compress
            }
            'network rm' { $removed.Add($Arguments[-1]) }
            'container rm' { $removed.Add($Arguments[-1]) }
            'volume ls' { $Arguments[-1] }
            default { throw "Unexpected cleanup command: $Arguments" }
        }
    }
    Remove-FixtureSidecar @{}
    foreach ($which in 'proxy', 'install', 'unclaimed') {
        $retainedVolumes.Clear()
        $removed.Clear()
        $p = @{ id = $proxy; installer = $which -ceq 'install'; image = $imageId }
        if ($which -ceq 'unclaimed') { $p.id = $null }
        Remove-FixtureSidecar @{ record = @{ id = $nonce }; sidecar = @{ process = $p; network = $bridge } }
        if ($retainedVolumes.Count -ne 3 -or !$removed.Contains($bridge) -or $removed.Contains($proxy) -ne ($which -cne 'unclaimed')) {
            throw "Incorrect $which cleanup inventory: $cleanup"
        }
    }
    if ($cleanup.Count -ne 1 -or $cleanup[0] -notlike "*$proxy*Unclaimed object*") { throw 'Unclaimed sidecar missing from evidence' }
}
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
