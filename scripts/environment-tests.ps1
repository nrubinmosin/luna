#Requires -Version 7.4
# The live tests of the Docker environments (docs/testing.md). A run removes
# what it made, and what an earlier run that was killed left. One that failed
# keeps its logs in its test-build/provision-* folder.
#
#   ./scripts/environment-tests.ps1 -Case Switch     one case
#   ./scripts/environment-tests.ps1 -Clean           lists what killed runs left
#   ./scripts/environment-tests.ps1 -Clean -Apply    removes it
[CmdletBinding(DefaultParameterSetName = 'Run')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Clean')][switch]$Clean,
    [Parameter(ParameterSetName = 'Clean')][switch]$Apply,
    [Parameter(Mandatory, ParameterSetName = 'Run')][ValidateSet('Provision', 'Image', 'Switch', 'Update', 'EndToEnd', 'ProviderProbe')][string]$Case,
    [switch]$Build,
    [switch]$BackgroundProbe,
    [switch]$SkipApprovalTiming,
    [switch]$ProxyAnswers,
    [string]$WindowsExe = 'test-build/rm-luna-test.exe',
    [string]$LinuxCore = 'test-build/provision-artifacts/rm-luna-test-linux-x86_64',
    [string]$OpenSsl = 'openssl'
)
. "$PSScriptRoot/lib.ps1"
. "$PSScriptRoot/release-lib.ps1"
. "$PSScriptRoot/environment-cleanup.ps1"
. "$PSScriptRoot/environment-leftovers.ps1"
# In one spelling: what follows compares it in both ways.
if (!$Clean) { $Case = Resolve-RunCase $Case }

if (-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw "$Case needs a Windows x64 host with Docker Desktop Linux"
}
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Use an ordinary Windows terminal' }
if ($Clean) {
    # No staged test build here to run Docker under, so the CLI itself, on
    # the engine Luna uses.
    function Docker-Checked([string[]]$Arguments, [int]$Seconds = 20, [switch]$AllowFailure) {
        $r = Invoke-DockerWithin (@('--host', $LeftoverHost) + $Arguments) $Seconds
        if ($AllowFailure) { return $r }
        if ($r.Code) { throw "docker $($Arguments[0]) failed ($($r.Code)): $($r.Err)" }
        $r.Out
    }
    function Assert-Engine { if ((Docker-Checked @('info', '--format', '{{.ID}}')) -cne $engine) { throw 'The Docker engine changed' } }
    $engine = Docker-Checked @('info', '--format', '{{.ID}}')
    $left = @(Invoke-RunSweep (Join-Path $RepoRoot 'test-build') -Apply:$Apply)
    foreach ($line in $left) { Write-Warning $line }
    if ($Apply -and $left) { throw 'Some of it stays; each line above says why' }
    return
}
if ($BackgroundProbe -and $Case -cne 'ProviderProbe') { throw '-BackgroundProbe requires ProviderProbe' }
if ($SkipApprovalTiming -and $Case -cne 'EndToEnd') { throw '-SkipApprovalTiming requires EndToEnd' }
if ($ProxyAnswers -and !$SkipApprovalTiming) { throw '-ProxyAnswers requires -SkipApprovalTiming' }
if ($Case -ceq 'EndToEnd' -and !$ProxyAnswers -and
    "$RepoRoot\".StartsWith([Environment]::GetFolderPath('UserProfile') + '\', [StringComparison]::OrdinalIgnoreCase)) {
    throw 'EndToEnd binds a folder of this checkout, and Luna refuses any under the user profile. Use a checkout elsewhere.'
}
$Sidecar = $true
$version = 4
if ($Build) {
    if ($Case -notin 'EndToEnd', 'ProviderProbe') { throw '-Build is for EndToEnd or ProviderProbe' }
    & "$PSScriptRoot/test-build.ps1"
    $buildOut = "test-build/acceptance-artifacts-$([guid]::NewGuid().ToString('n'))"
    & "$PSScriptRoot/build-linux-core.ps1" -Test -Out $buildOut
    $WindowsExe = 'test-build/rm-luna-test.exe'
    $LinuxCore = "$buildOut/rm-luna-test-linux-x86_64"
}
$WindowsExe = [IO.Path]::GetFullPath($WindowsExe, $RepoRoot)
$LinuxCore = [IO.Path]::GetFullPath($LinuxCore, $RepoRoot)
foreach ($file in $WindowsExe, $LinuxCore) {
    $testRoot = [IO.Path]::GetFullPath('test-build', $RepoRoot) + [IO.Path]::DirectorySeparatorChar
    if (-not $file.StartsWith($testRoot, [StringComparison]::OrdinalIgnoreCase)) { throw 'Stage both artifacts in the test-build directory' }
    Assert-PlainReleasePath $file
}
if ([Diagnostics.FileVersionInfo]::GetVersionInfo($WindowsExe).ProductName -cne 'Luna Test') {
    throw 'The Windows executable must be the Luna Test build'
}
Assert-LinuxCoreFile $LinuxCore

$nonce = [guid]::NewGuid().ToString('n')
$suffix = '-luna-test'
$parent = '/var/lib/docker/volumes/'
$maxName = 255 - '-projects-test'.Length
$name = ('p' + $nonce + ('x' * $maxName)).Substring(0, $maxName)
$volume = "$name$suffix"
$workVolume = "$name-projects-test"
$mountpoint = "$parent$volume/_data"
$collision = "foreign-$($nonce.Substring(0, 12))"
$foreign = "$collision$suffix"
$root = '/home/agent'
$image = "env-luna:provision-$nonce$suffix"
$testLabel = 'io.github.nrubinmosin.luna.provision-test'
$workloadOwner = 'io.github.nrubinmosin.luna.workload'
$composeLabel = 'luna.test.compose-run'
$owner = 'io.github.nrubinmosin.luna.environment'
$flavor = 'io.github.nrubinmosin.luna.flavor'
$roleLabel = 'io.github.nrubinmosin.luna.role'
$stage = Join-Path $RepoRoot "test-build/provision-$nonce"
Assert-PlainReleasePath $stage -AllowMissing
$bindFolder = Join-Path $RepoRoot "test-build/bind-$nonce"
$assetDir = Join-Path $stage 'environment-test'
$config = Join-Path $stage 'docker-config'
New-Item -ItemType Directory -Path $assetDir, $config | Out-Null
$exe = Join-Path $stage 'rm-luna-test.exe'
$core = Join-Path $assetDir 'luna-linux'
Copy-Item -LiteralPath $WindowsExe -Destination $exe
Copy-Item -LiteralPath $LinuxCore -Destination $core
$report = Join-Path $stage 'report.json'
$registry = Join-Path $stage 'docker-environments/registry.json'
$port = $null

if ($Case -in 'Switch', 'Update', 'EndToEnd', 'ProviderProbe') {
    # Refuse a mixed pair before building an image or creating any volumes.
    # The Linux build script writes the fingerprint beside its executable.
    $linuxFingerprintFile = Join-Path (Split-Path -Parent $LinuxCore) 'core-fingerprint.txt'
    Assert-PlainReleasePath $linuxFingerprintFile
    $linuxFingerprint = (Get-Content -LiteralPath $linuxFingerprintFile -Raw).Trim()
    Assert-CoreFingerprint $linuxFingerprint $LinuxCore
    $windowsFingerprintFile = Join-Path $stage 'windows-fingerprint.txt'
    $probe = [Diagnostics.ProcessStartInfo]::new($exe)
    $probe.UseShellExecute = $false
    $probe.CreateNoWindow = $true
    $probe.ArgumentList.Add('--core-fingerprint')
    $probe.ArgumentList.Add($windowsFingerprintFile)
    $p = [Diagnostics.Process]::Start($probe)
    try {
        # A second's work, but the first start of a new exe: a scan of it on a
        # busy machine takes several times that.
        if (-not $p.WaitForExit(60000)) { $p.Kill(); throw 'The Windows fingerprint probe timed out' }
        if ($p.ExitCode) { throw 'The Windows test executable did not report its core fingerprint' }
        $windowsFingerprint = (Get-Content -LiteralPath $windowsFingerprintFile -Raw).Trim()
        if ($windowsFingerprint -cne $linuxFingerprint) {
            throw 'The Windows and Linux test cores do not match. Build both artifacts from the same sources.'
        }
    } finally { $p.Dispose() }
}

# The test exe supervises each fixture child in a kill-on-close Windows
# job. Its bounded stream capture uses the same deadline as process exit.
function Invoke-ProvisionProcess([string]$Mode, [string[]]$Arguments, [int]$Seconds, [string]$Interrupt) {
    $packet = Join-Path $stage 'process-result.json'
    if (Test-Path -LiteralPath $packet) { Remove-Item -LiteralPath $packet }
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.WorkingDirectory = $stage
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.Environment.Clear()
    # Buildx discovery needs the system installation locations even with
    # a private Docker configuration. Keep its temporary files here.
    $start.Environment['SystemRoot'] = [Environment]::GetFolderPath('Windows')
    $start.Environment['ProgramData'] = [Environment]::GetFolderPath('CommonApplicationData')
    $start.Environment['ProgramFiles'] = [Environment]::GetFolderPath('ProgramFiles')
    $start.Environment['USERPROFILE'] = $stage
    $start.Environment['TEMP'] = $stage
    $start.Environment['TMP'] = $stage
    $start.Environment['LUNA_TEST_LINUX_CORE'] = $core
    $start.Environment['LUNA_TEST_WINDOW'] = 'background'
    if ($port) { $start.Environment['LUNA_TEST_UPDATE_REGISTRY'] = $port }
    if ($Case -cne 'ProviderProbe') { $start.Environment['LUNA_FAKE_CLI'] = '1' }
    if ($Interrupt) { $start.Environment['LUNA_TEST_PROVISION_INTERRUPT'] = $Interrupt }
    foreach ($arg in @('--environment-provision-test', $packet, 'fixture-process', "$Seconds", $Mode) + $Arguments) {
        $start.ArgumentList.Add($arg)
    }
    $p = [Diagnostics.Process]::Start($start)
    try {
        # The supervisor itself has no redirected pipes. If it dies its
        # job closes and terminates any child that still holds one.
        if (-not $p.WaitForExit(($Seconds + 5) * 1000)) {
            $p.Kill($true)
            if (-not $p.WaitForExit(3000)) { throw "Fixture supervisor did not exit after termination ($Mode)" }
            throw "Fixture supervisor timed out ($Mode)"
        }
        if ((Get-Item -LiteralPath $packet).Length -gt 8MB) { throw 'Fixture process result exceeded its limit' }
        $result = Get-Content -LiteralPath $packet -Raw | ConvertFrom-Json
        if ($p.ExitCode) { throw "Fixture process failed ($Mode): $($result.error)" }
        $result
    } finally { $p.Dispose() }
}

function Docker-Checked([string[]]$Arguments, [int]$Seconds = 20, [switch]$AllowFailure) {
    $r = Invoke-ProvisionProcess 'docker' $Arguments $Seconds
    if ($AllowFailure) { return $r }
    if ($r.Code) { throw "docker $($Arguments[0]) failed ($($r.Code)): $($r.Err)" }
    $r.Out
}

# What the creation of an environment may take. Beside other builds one was
# still going after three minutes, with nothing wrong in Luna.
$creationSeconds = 600

function Driver([string[]]$Arguments, [string]$Refused, [string]$Interrupt) {
    # Anything else that takes this long is stuck, and the cleanup waits for it.
    $limit = $Arguments[0] -cin 'create', 'create-signed' ? $creationSeconds : 180
    if (Test-Path -LiteralPath $report) { Remove-Item -LiteralPath $report }
    $r = Invoke-ProvisionProcess 'driver' $Arguments $limit $Interrupt
    Save-RunEnvironments $stage $runLedger
    $json = Get-Content -LiteralPath $report -Raw | ConvertFrom-Json
    if ($Refused) {
        if ($r.Code -ne 1 -or $json.error -notlike "*$Refused*") { throw "Expected $Refused, got $($json.error)" }
    } elseif ($r.Code) { throw "Provision test driver failed: $($json.error)" }
    $json
}

function Checkpoint {
    $entry = (Read-Shared $registry | ConvertFrom-Json -AsHashtable).entries |
        Where-Object { $_.record.name -ceq $name -and $_.record.volume -ceq $volume }
    if (-not $entry -or $entry.record.id -cnotmatch '^[0-9a-f]{32}$' -or
        $entry.record.engineId -cne $engine -or $entry.record.volume -cne $volume) { throw 'Unexpected environment checkpoint' }
    $entry
}
function Assert-Engine {
    if ((Docker-Checked @('info', '--format', '{{.ID}}')) -cne $engine) { throw 'The Docker engine changed during Provision' }
}
function Assert-Container([string]$Id, [string]$EnvironmentId, [string]$Role, [string]$ExpectedImage = $imageId) {
    if ($Id -cnotmatch '^[0-9a-f]{64}$') { throw 'Invalid Docker container ID' }
    $c = Docker-Checked @('container', 'inspect', '--format', '{{json .}}', $Id) | ConvertFrom-Json
    if ($c.Id -cne $Id -or $c.Config.Labels.$owner -cne $EnvironmentId -or $c.Config.Labels.$flavor -cne 'test' -or
        $c.Config.Labels.$roleLabel -cne $Role -or $c.Image -cne $ExpectedImage) { throw "Container ownership changed: $Id" }
    $c
}

function Assert-RemovalReceipt([string]$Receipt, [string]$Observed) {
    if ($Receipt -cnotmatch '^[0-9a-f]{64}$' -or $Observed -cne $Receipt) {
        throw 'No matching creation receipt; container left in place'
    }
}

function Invoke-Switch {
    $drive = Join-Path $stage 'drive.txt'
    $clipboard = Join-Path $stage 'clipboard.json'
    $log = Join-Path $stage 'luna.log'
    $fault = Join-Path $stage 'relay-fault.txt'
    $nativeWork = Join-Path $stage 'native-work'
    $null = New-Item -ItemType Directory -Path (Join-Path $stage 'accounts'), $nativeWork
    [IO.File]::WriteAllText((Join-Path $stage 'luna-test-fake-root'), "luna disposable fake accounts v1`n")
    $created = Invoke-ProvisionProcess 'window-tool' @('fake-cli-provision', 'claude', 'native-fake') 15
    if ($created.Code) { throw "Native fake provisioning failed: $($created.Err)" }
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.WorkingDirectory = $stage
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    foreach ($key in @($start.Environment.Keys | Where-Object { $_ -like 'LUNA_*' })) { $null = $start.Environment.Remove($key) }
    if ($BackgroundProbe) { $start.Environment['LUNA_TEST_PROVIDER_PROBE'] = $name }
    if ($BackgroundProbe -or $Case -cne 'ProviderProbe') { $start.Environment['LUNA_TEST_WINDOW'] = 'background' }
    $start.Environment['LUNA_TEST_DRIVE'] = $drive
    $start.Environment['LUNA_TEST_CLIPBOARD'] = $clipboard
    $null = $start.Environment.Remove('LUNA_FAKE_CLI')
    if ($Case -cne 'ProviderProbe') { $start.Environment['LUNA_FAKE_CLI'] = '1' }
    $start.Environment['LUNA_TEST_LINUX_CORE'] = $core
    $start.Environment['LUNA_TEST_ENVIRONMENT_IMAGE'] = $imageId
    $start.Environment['LUNA_TEST_ENVIRONMENT_FAULT'] = $fault
    if ($Case -in 'Update', 'EndToEnd') { $start.Environment['LUNA_TEST_UPDATE_REGISTRY'] = $port }
    if ($ProxyAnswers) { $start.Environment['LUNA_TEST_PROXY_ANSWERS'] = '1' }
    if ($Case -ceq 'EndToEnd') { $start.Environment['LUNA_TEST_SIGNED_CREATION'] = $port }
    if ($Case -ceq 'EndToEnd') {
        # Only the disposable fake-provider stage owns these two parents.
        $claudeParent = Join-Path $stage 'accounts/anthropic/template'
        $codexParent = Join-Path $stage 'accounts/openai/template'
        $null = New-Item -ItemType Directory -Path $claudeParent, $codexParent
        $claudeParentFile = Join-Path $claudeParent 'settings.json'
        $codexParentFile = Join-Path $codexParent 'config.toml'
        [IO.File]::WriteAllText($claudeParentFile, '{"model":"native-parent-fixture","effortLevel":"medium"}')
        [IO.File]::WriteAllText($codexParentFile, 'model = "native-parent-fixture"')
        $devToken = [Convert]::ToHexString([Security.Cryptography.RandomNumberGenerator]::GetBytes(32)).ToLowerInvariant()
        $start.Environment['LUNA_DEV_TOKEN'] = $devToken
        $start.Environment['LUNA_DEV_FOLDER'] = $nativeWork
        $start.Environment['LUNA_DEV_ACCOUNT'] = Join-Path $stage 'accounts/anthropic/native-fake'
        $fixtureSkill = Join-Path $stage 'library/skills/acceptance-review'
        $null = New-Item -ItemType Directory -Path $fixtureSkill
        [IO.File]::WriteAllLines((Join-Path $fixtureSkill 'SKILL.md'), [string[]]@('---', 'name: acceptance-review', 'description: Test fixture', '---', 'Original skill'))
        $null = Driver @('seed-settings', '7')
    }
    $window = Start-WithoutOurOutput $start
    $failed = $false
    function Drive([string[]]$Lines) {
        foreach ($line in $Lines) {
            if ($window.HasExited) { throw "The background test window exited ($($window.ExitCode))" }
            [IO.File]::AppendAllText($drive, "$line`n")
            Start-Sleep -Milliseconds 400
        }
    }
    function Until([string]$What, [scriptblock]$Ready, [int]$Seconds = 25) {
        $wait = [Diagnostics.Stopwatch]::StartNew()
        do {
            $met = & $Ready
            Save-RunEnvironments $stage $runLedger
            if ($met) { return }
            Assert-NoFailedWork
            if ($window.HasExited) { throw "The test window exited while waiting for $What" }
            Start-Sleep -Milliseconds 300
        } while ($wait.Elapsed.TotalSeconds -lt $Seconds)
        throw "Timed out waiting for $What. See $log"
    }
    function Expect-Drive([string]$Command, [string]$Pattern, [int]$Seconds = 25) {
        Until $Pattern {
            $before = if (Test-Path -LiteralPath $log) { (Get-Item -LiteralPath $log).Length } else { 0 }
            Drive @($Command)
            if (-not (Test-Path -LiteralPath $log)) { return $false }
            $reader = [IO.File]::Open($log, 'Open', 'Read', 'ReadWrite')
            try {
                $reader.Position = $before
                $tail = [IO.StreamReader]::new($reader)
                if ($tail.ReadToEnd() -notmatch $Pattern) { return $false }
                $driveSaid.Match = $Matches
                $true
            } finally { $reader.Dispose() }
        } $Seconds
    }
    # What the last Expect-Drive matched.
    $driveSaid = @{}
    # Up to this line of the log, work on an environment that failed is seen to.
    $workSeen = @{ Line = 0; Judged = $false }
    function Start-Chat([string]$Path, [int]$Account, [string]$Sandbox) {
        Drive @("dialog new-chat $Path")
        # The folder comes once the core is up, and brings its own start for
        # the boxes: what is picked before it would be lost.
        Expect-Drive 'dialogs' 'new-chat up, folder "[^"]+", account Some'
        Drive @("newchat account $Account")
        # Native fixture files live under this checkout's test-build. The
        # normal default offers a worktree there, which the fixture must not
        # ask the provider to create.
        Drive @('newchat worktree off')
        if ($Sandbox) { Drive @("newchat sandbox $Sandbox") }
        Expect-Drive 'dialogs' 'new-chat up.*can create true'
        Drive @('newchat create')
    }
    # Tells the fake CLI in a pane to exit, once what is typed there goes to it:
    # a chat attaches only as it is shown, and a pane takes nothing while its
    # environment is being checked. Typed once: a key lost after that is
    # Luna's to answer for.
    function Send-Exit([int]$Pane = 1) {
        Drive @("focus $Pane")
        # Up over the board, a peek has the keys whatever has the focus.
        Expect-Drive 'dump' "seats \[(?<seats>[^\]]*)\] peek None keyboard terminal active pane $Pane " 60
        $seat = ($driveSaid.Match.seats -split ', ')[$Pane - 1]
        if ($seat -cnotmatch '^Some\("([^"]+)"\)$') { throw "Pane $Pane holds no chat: $seat" }
        Expect-Drive 'terms' ('"' + [regex]::Escape($Matches[1]) + ' Live[^"]* takes input ') 60
        Drive @('text exit', 'keys enter', 'terms')
    }
    # The same for the list's nth chat, from the first pane.
    function End-Fake([int]$Chat) {
        Drive @("put 1 $Chat")
        Send-Exit
    }
    function Native-Fakes {
        @(Get-CimInstance Win32_Process -Filter "Name = 'rm-luna-test-core.exe'" | Where-Object {
            $_.ExecutablePath -and $_.ExecutablePath.StartsWith("$stage\", [StringComparison]::OrdinalIgnoreCase) -and
                $_.CommandLine -match '\bfake-cli claude\b'
        } | Select-Object -ExpandProperty ProcessId)
    }
    function Guest-Fakes([string]$Id) {
        @((Docker-Checked @('top', $Id, '-eo', 'pid,args')) -split "`n" | ForEach-Object {
            if ($_ -match '^\s*(\d+)\s+.*\bfake-cli (claude|codex)\b') { "$($Matches[2]):$($Matches[1])" }
        } | Sort-Object)
    }
    try {
        Expect-Drive 'dump' 'chats 0 folders 0'
        if ($Case -ceq 'Switch') {
            Start-Chat $nativeWork 1
            Until 'native fake' { @(Native-Fakes).Count -eq 1 }
            $nativePid = @(Native-Fakes)[0]
        }
        Drive @('panel environments')
        Expect-Drive 'environment state' 'environment Some.*available: true, can_create: true.*\) Up error None'
        if ($Case -cne 'Update') { Drive @("environment create $name") }
        Until 'environment made in the panel' {
            if (-not (Test-Path -LiteralPath $registry)) { return $false }
            (Checkpoint).ready
        } $creationSeconds
        $entry = Checkpoint
        $id = $entry.record.containerId
        $null = Assert-Container $id $entry.record.id 'container'
        $guestExe = "$root/.luna/luna"
        if ($Case -in 'EndToEnd', 'ProviderProbe') {
            Assert-AcceptanceMount $entry
            Guest @('/usr/bin/touch', "$root/.luna/acceptance-fixture") | Out-Null
        }
        if ($Case -ceq 'ProviderProbe') {
            try { Invoke-ProviderProbe } catch {
                if ($BackgroundProbe) {
                    try { Stop-InterruptedProbe } catch {
                        Write-Warning 'Probe cleanup could not be verified. Treat the guest volume as holding live credentials.'
                    }
                }
                throw
            }
            return
        }
        $null = Docker-Checked @('exec', '-u', 'agent', $id, '/bin/sh', '-ec',
            'umask 077; printf "luna disposable fake accounts v1\n" > "$1/luna-test-fake-root"', 'sh', "$root/.luna")
        $fixtureAccounts = @{}
        foreach ($provider in 'claude', 'codex') {
            $account = Docker-Checked @('exec', '-u', 'agent', $id, $guestExe, 'fake-cli-provision', $provider, "$provider-fake")
            if ($account -cnotlike "$root/.luna/accounts/*/$provider-fake") { throw "Unexpected guest account path: $account" }
            $fixtureAccounts[$provider] = $account
        }
        if ($Case -cne 'EndToEnd') {
            # Docker blocks Codex's sandboxes: no Codex chat starts here until
            # the account names the mode without one (EndToEnd sets it later).
            $null = Docker-Checked @('exec', '-u', 'agent', $id, '/bin/sh', '-ec',
                'umask 077; old=$(cat "$1" 2>/dev/null || :); printf "sandbox_mode = \"danger-full-access\"\n%s\n" "$old" > "$1"', 'sh', "$($fixtureAccounts.codex)/config.toml")
        }
        if ($Case -in 'Update', 'EndToEnd') {
            $accountSentinel = "$account/luna-update-sentinel"
            $repoHead = Docker-Checked @('exec', '-u', 'agent', $id, '/bin/sh', '-ec',
                'umask 077; printf %s "$1" > "$2"; printf %s "$1" > "$HOME/home-sentinel"; printf %s "$1" > "$HOME/.luna/data-sentinel"; git init -q; printf %s "$1" > update-sentinel; git add update-sentinel; git -c user.email=fixture@example.invalid -c user.name=Fixture commit -qm fixture; git rev-parse HEAD',
                'sh', $nonce, $accountSentinel)
        }
        # No Attach click. The window discovers the new running guest
        # while the native reader continues to serve This PC.
        Expect-Drive 'links' "This PC Up, $name Up" 60
        if ($Case -ceq 'EndToEnd') {
            Assert-GuestSettingsIsolated
            Assert-AcceptanceAccounts
            Assert-AcceptancePasteSettings
            Drive @('panel environments')
            Start-ChatOnStoppedEnvironment
            Start-ChatInNewFolder
        } else {
            Drive @('panel close', "board-target $name")
            Expect-Drive 'links' "This PC Up, $name Up board Docker"
            Start-Chat "$root/projects" 1
            Until 'first guest fake' { @(Guest-Fakes $id).Count -eq 1 }
            # Docker blocks Codex's own sandboxes, and New chat refuses one.
            Start-Chat "$root/projects" 2 'danger-full-access'
        }
        Until 'both guest fakes' {
            $p = @(Guest-Fakes $id)
            $p.Count -eq 2 -and $p[0] -like 'claude:*' -and $p[1] -like 'codex:*'
        }
        $guestPids = @(Guest-Fakes $id) -join ','
        $guestBefore = (Driver @('status', $entry.record.id)).welcome
        if ($guestBefore.sessions -ne 2) { throw 'Guest core did not report both live sessions' }
        if ($Case -ceq 'EndToEnd') { $acceptanceChats = @(Invoke-AcceptanceChats) }

        if ($Case -in 'Update', 'EndToEnd') {
            Drive @('panel environments')
            Expect-Drive 'environment state' 'offered_digest: Some.*\) Up error'
            Invoke-EnvironmentWork 'update' -Fails 'failed, held by sessions: '
            if ((Checkpoint).record.containerId -cne $id -or ((@(Guest-Fakes $id) -join ',') -cne $guestPids)) {
                throw 'Busy update changed the container or its running sessions'
            }
            if ($Case -ceq 'EndToEnd') { Record-Acceptance 'busyUpdateRefused' }
            Expect-Drive 'links' "This PC Up, $name Up" 60
            Drive @('panel close')
            End-Fake 1
            Until 'first guest fake to exit' { @(Guest-Fakes $id).Count -eq 1 }
            End-Fake 2
            Until 'second guest fake to exit' { @(Guest-Fakes $id).Count -eq 0 }
            if ($Case -ceq 'EndToEnd') { Assert-AcceptanceExit }
            # A chat left in the pane is resumed by the core that a rolled
            # back update starts, and is work that holds the next one.
            Drive @('unseat 1')
            Drive @('board-target this-pc')
            Expect-Drive 'links' 'This PC Up.*board ThisPc'
            Drive @('panel close', 'panel environments')
            Expect-Drive 'environment state' 'offered_digest: Some.*\) Up error'
            $interrupt = Join-Path $assetDir 'update-fault.txt'
            $failurePoints = if ($Sidecar) {
                'after-proxy-installer', 'after-proxy-create'
            } elseif ($Case -ceq 'Update') { 'after-create', 'failed-handshake' } else { @() }
            function Wait-IdleUpdateFixture {
                Until 'guest to become idle for maintenance' {
                    try { (Driver @('status', $entry.record.id)).welcome.sessions -eq 0 }
                    catch {
                        if ($_.Exception.Message -cne 'Provision test driver failed: another Docker environment operation is in progress') { throw }
                        $false
                    }
                } 60
            }
            function Invoke-IdleUpdate([string]$Fails) {
                Wait-IdleUpdateFixture
                # The row takes an Update only once its status and offer
                # have been read again after the last operation, and not
                # while it says it is connecting or being checked.
                Drive @('panel close', 'panel environments')
                Expect-Drive 'environment state' 'offered_digest: Some.*status: "Running".*\) Up error.* said \[.*Some\(Update\)' 90
                Invoke-EnvironmentWork 'update' -Fails $Fails -Seconds 240
            }
            foreach ($point in $failurePoints) {
                [IO.File]::WriteAllText($interrupt, $point)
                Invoke-IdleUpdate "Interrupted at the $point checkpoint"
                $rolledBack = Checkpoint
                if ($rolledBack.record.containerId -cne $id -or $rolledBack.volume_created -cne $entry.volume_created -or $rolledBack.Contains('update')) {
                    throw "Rollback after $point did not restore the original receipt and volume"
                }
                if ($Sidecar) {
                    Assert-Sidecar $rolledBack $id $imageId
                    Record-Acceptance "rollback-$point"
                }
            }
            [IO.File]::WriteAllText($interrupt, '')
            # What a shell's startup file or a person leaves running there. The
            # kernel hides the program of both from their own user: of the first
            # as its file cannot be read, and an ssh-agent hides itself.
            function Get-HiddenProgram([string]$Comm, [string]$Socket) {
                # One of the name, alive after the kernel refused its program,
                # and with its socket there where it has one.
                $check = 'pid=$(pgrep -x "$1"); case $pid in ""|*[!0-9]*) exit 1;; esac; test -z "$2" || test -S "$2"; ' +
                    'LC_ALL=C readlink -v "/proc/$pid/exe" 2>&1 | grep -q "Permission denied"; test "$(pgrep -x "$1")" = "$pid"; echo "$pid"'
                $r = Docker-Checked @('exec', '-u', 'agent', $id, '/bin/sh', '-ec', $check, 'sh', $Comm, $Socket) -AllowFailure
                if (!$r.Code) { "$($r.Out)".Trim() }
            }
            function Start-HiddenProgram([string]$Comm, [string[]]$Command, [string]$Socket) {
                Docker-Checked (@('exec', '-d', '-u', 'agent', $id) + $Command) | Out-Null
                Until "$Comm to run unread" { Get-HiddenProgram $Comm $Socket }
                Get-HiddenProgram $Comm $Socket
            }
            $hidden = Start-HiddenProgram 'fixture-hidden' @('/bin/sh', '-ec',
                'cp /usr/bin/sleep /tmp/fixture-hidden; chmod 0111 /tmp/fixture-hidden; exec /tmp/fixture-hidden 600')
            Invoke-IdleUpdate 'failed, held by a process: .*: the environment calls it "fixture-hidden", whose program Luna cannot read'
            if ((Checkpoint).record.containerId -cne $id) { throw 'A refused update replaced the container' }
            if (!$hidden -or (Get-HiddenProgram 'fixture-hidden') -cne $hidden) { throw 'The program that held the update is not the one started' }
            Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/grep', '-E',
                'a stop was refused: A process outside .*: fixture-hidden, whose program Luna cannot read', "$root/.luna/luna.log") | Out-Host
            Record-Acceptance 'unreadProgramNamedInRefusal'
            Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/pkill', '-x', 'fixture-hidden') | Out-Null
            $agent = Start-HiddenProgram 'ssh-agent' @('/usr/bin/ssh-agent', '-D', '-a', '/tmp/fixture-agent.sock') '/tmp/fixture-agent.sock'
            Wait-IdleUpdateFixture
            if (!$agent -or (Get-HiddenProgram 'ssh-agent' '/tmp/fixture-agent.sock') -cne $agent) { throw 'The ssh-agent did not stay up' }
            Invoke-IdleUpdate
            Until 'verified replacement' { (Checkpoint).record.imageDigest -ceq $updateDigest }
            $updated = Checkpoint
            $after = $updated.record.containerId
            $replacement = Assert-Container $after $entry.record.id 'container' $updateImageId
            if ($replacement.Name -cne "/$volume") { throw 'Replacement did not restore the canonical container name' }
            $vol = Docker-Checked @('volume', 'inspect', '--format', '{{json .}}', $volume) | ConvertFrom-Json
            if ($after -ceq $id -or $updated.record.id -cne $entry.record.id -or !(Test-VolumeStamp $vol $entry.volume_created) -or
                $vol.Labels.$owner -cne $entry.record.id -or $vol.Mountpoint -cne $mountpoint -or
                (Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', "id=$id"))) {
                throw 'Replacement did not preserve the environment and volume identity or retire the original container'
            }
            # Written as the original stopped: the agent was there to the end.
            Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/grep', '-F', "stops with an ssh-agent left in it (pid $agent)", "$root/.luna/luna.log") | Out-Host
            Record-Acceptance 'updatedWithSshAgentLeft'
            # Another Luna's environment on this Docker may hold the image the
            # update replaced; the log says so, and Docker has to agree.
            $imageLine = "(removed|kept) the previous environment image $digest"
            Until 'word of the replaced image' { Select-String -LiteralPath $log -Pattern $imageLine -Quiet } 60
            $said = Select-String -LiteralPath $log -Pattern $imageLine | Select-Object -Last 1
            $there = (Docker-Checked @('image', 'inspect', $imageId) -AllowFailure).Code -eq 0
            if ($there -ne ($said.Matches[0].Groups[1].Value -ceq 'kept')) { throw "Docker disagrees about the replaced image: $($said.Line)" }
            Write-Host $said.Line
            if ((Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/git', 'rev-parse', 'HEAD')) -cne $repoHead -or
                (Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/cat', "$root/projects/update-sentinel")) -cne $nonce -or
                (Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/cat', $accountSentinel)) -cne $nonce -or
                (Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/cat', "$root/home-sentinel")) -cne $nonce -or
                (Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/cat', "$root/.luna/data-sentinel")) -cne $nonce) {
                throw 'An account, home, Luna data or project sentinel did not survive the update'
            }
            if ($Case -ceq 'EndToEnd') {
                foreach ($path in $fixtureAccounts.Values) {
                    if ((Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/cat', "$path/acceptance-sentinel")) -cne $nonce) {
                        throw 'An account sentinel did not survive update'
                    }
                }
                Assert-Sidecar $updated $after $updateImageId
                if ($updated.sidecar.process.id -ceq $entry.sidecar.process.id) { throw 'Update reused the previous sidecar' }
                if ($updated.sidecar.work_created -cne $entry.sidecar.work_created -or
                    (Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/cat', "$root/projects/acceptance-bind/result")) -cne "$nonce$nonce") {
                    throw 'Projects volume or Compose bind result did not survive update'
                }
                Record-Acceptance 'updatedWithSameVolumes' @{ container = $after; image = $updateImageId }
                # Discovery must start a seeded core after the probe.
                # An orderly exit then leaves it down for coreless Stop.
                Assert-CorelessReplacement $updated
                Invoke-AcceptanceLifecycle @('stop', 'start')
                Record-Acceptance 'corelessStop'
            }
            # The coordinator starts the replacement and the window finds
            # its new receipt without an explicit Attach.
            Expect-Drive 'links' "This PC Up, $name Up" 60
            # Restoring the saved board can resume its visible fake. End
            # it through the pane before asking cleanup to remove anything.
            Drive @('panel close', "board-target $name")
            if ($Case -ceq 'EndToEnd') {
                Drive @('row 2')
                Until 'Codex pane on the replacement' { (@(Guest-Fakes $after) -join ',') -match '^codex:[0-9]+$' }
            }
            foreach ($fake in @(Guest-Fakes $after)) {
                $chat = if ($fake -like 'claude:*') { 1 } else { 2 }
                End-Fake $chat
            }
            Until 'reattached guest to become idle' { (Driver @('status', $entry.record.id)).welcome.sessions -eq 0 }
            if ($Case -ceq 'Update') { Drive @('unseat 1') }
            Drive @('board-target this-pc')
            Expect-Drive 'links' 'This PC Up.*board ThisPc'
            $beforeRefresh = Checkpoint
            if ($Case -ceq 'EndToEnd') {
                $id = $after
                $attachmentDirectory = "$root/pasted"
                $attachmentHashes = Guest @('/bin/sh', '-ec', 'sha256sum "$1"/*/* | sort', 'sh', $attachmentDirectory)
                $trusted = (Guest @('/usr/bin/cat', "$root/.luna/settings.json") | ConvertFrom-Json).codexTrustedRoots
                if ($trusted -cnotcontains "$root/projects" -or ($attachmentHashes -split "`n").Count -ne 2) {
                    throw 'Missing trusted projects folder or saved attachments before Refresh'
                }
            }
            # Trailing bytes change the staged ELF's digest while retaining
            # the fixture's executable code and matching protocol fingerprint.
            Add-Content -LiteralPath $core -AsByteStream -Value ([byte]1)
            Wait-IdleUpdateFixture
            $null = Driver @('refresh-signed', $entry.record.id)
            $updated = Checkpoint
            $after = $updated.record.containerId
            if ($after -ceq $beforeRefresh.record.containerId -or $updated.core_hash -ceq $beforeRefresh.core_hash -or
                $updated.record.imageDigest -cne $beforeRefresh.record.imageDigest -or $updated.volume_created -cne $entry.volume_created -or
                $updated.sidecar.work_created -cne $entry.sidecar.work_created) { throw 'Refresh did not replace only the executable and container' }
            Assert-Sidecar $updated $after $updateImageId
            foreach ($path in @($accountSentinel, "$root/home-sentinel", "$root/.luna/data-sentinel", "$root/projects/update-sentinel")) {
                if ((Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/cat', $path)) -cne $nonce) { throw 'A sentinel did not survive Refresh' }
            }
            if ((Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/git', 'rev-parse', 'HEAD')) -cne $repoHead) { throw 'Git HEAD did not survive Refresh' }
            Record-Acceptance 'sameImageRefreshKeptBothVolumes' @{ container = $after; image = $updateImageId }
            if ($Case -ceq 'EndToEnd') {
                $id = $after
                $trustedAfter = (Guest @('/usr/bin/cat', "$root/.luna/settings.json") | ConvertFrom-Json).codexTrustedRoots
                $hashesAfter = Guest @('/bin/sh', '-ec', 'sha256sum "$1"/*/* | sort', 'sh', $attachmentDirectory)
                if (($trusted -join "`n") -cne ($trustedAfter -join "`n") -or $hashesAfter -cne $attachmentHashes) {
                    throw 'Refresh changed the trusted folders or attachment contents'
                }
                foreach ($path in $fixtureAccounts.Values) {
                    if ((Guest @('/usr/bin/cat', "$path/acceptance-sentinel")) -cne $nonce) { throw 'Refresh lost a fake account' }
                }
                Record-Acceptance 'refreshKeptTrustedFoldersAttachmentsAndFakeAccounts'
                Expect-Drive 'links' "This PC Up, $name Up" 60
                Until 'visible Codex chat after Refresh' { (@(Guest-Fakes $after) -join ',') -match '^codex:[0-9]+$' }
                Drive @('panel close', "board-target $name", 'put 1 2')
                Expect-Drive 'dump' ('seats \[Some\("' + [regex]::Escape($acceptanceChats[1].id) + '"\)')
                Send-Exit
                Wait-IdleUpdateFixture
                Record-Acceptance 'cleanReplacementAttachment'
                Drive @('board-target this-pc')
                Expect-Drive 'links' 'This PC Up.*board ThisPc'
                Drive @('panel close', 'panel environments')
                Expect-Drive 'environment state' 'status: "Running".*\) Up error'
                Invoke-AcceptanceLifecycle @('stop', 'start')
                # A fresh guest core resumes the visible pane even with This PC focused.
                Until 'visible Codex chat after Start' { (@(Guest-Fakes $after) -join ',') -match '^codex:[0-9]+$' }
                Drive @('panel close', "board-target $name")
                Expect-Drive 'dump' ('seats \[Some\("' + $acceptanceChats[1].id + '"\)')
                Send-Exit
                Until 'resumed chat to exit' { (Driver @('status', $entry.record.id)).welcome.sessions -eq 0 }
                Record-Acceptance 'visiblePaneResumedAfterStart'
                Drive @('board-target this-pc', 'panel environments')
                Expect-Drive 'environment state' 'status: "Running".*\) Up error None'
                # A last edit need not have reached a guest save point.
                Assert-Engine
                $null = Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/touch',
                    "$root/library/skills/acceptance-review/on-remove.txt")
                Invoke-AcceptanceLifecycle @('stop')
                Record-Acceptance 'stopStartStop'
                Invoke-AcceptanceLifecycle @('start')
                Drive @('panel close', "board-target $name")
                Expect-Drive 'links' "This PC Up, $name Up board Docker"
                if (!@(Guest-Fakes $after).Count) { Start-Chat "$root/projects" 1 }
                Until 'guest fake for Quit' { @(Guest-Fakes $after).Count -gt 0 }
                Drive @('board-target this-pc')
                Expect-Drive 'links' 'This PC Up.*board ThisPc'
                Start-Chat $nativeWork 1
                Until 'native fake for Quit' { @(Native-Fakes).Count -eq 1 }
                $updated = Checkpoint
                $replacementExe = if ($updated.Contains('named_core') -and $updated.named_core) { "$guestExe-$($updated.core_hash)" } else { $guestExe }
                $inspectArgs = @('exec', '-u', 'agent', $after, $replacementExe, 'inspect')
                Until 'guest in contact before Quit' { (Driver @('SettingsDelivery', $entry.record.id)).result.state.status -ceq 'applied' }
                Drive @('tray-quit')
                if (!$window.WaitForExit(60000)) { throw 'Quit did not finish' }
                $running = Assert-Container $after $entry.record.id 'container' $updateImageId
                if (!$running.State.Running -or @(Guest-Fakes $after).Count -or @(Native-Fakes).Count) { throw 'Quit lost the container or left a session running' }
                if ((Docker-Checked $inspectArgs) -cne 'quit') { throw 'Missing orderly guest exit after Quit' }
                if (!(Select-String -LiteralPath $log -SimpleMatch "$($name): sessions ended")) { throw 'Missing guest Quit report' }
                Record-Acceptance 'quitEndedBothTargets'
                $window.Dispose()
                [IO.File]::WriteAllText($drive, '')
                $window = Start-WithoutOurOutput $start
                Expect-Drive 'links' 'This PC Up' 60
                Drive @('board-target this-pc')
                Start-Sleep -Seconds 10
                if ((Docker-Checked $inspectArgs) -cne 'quit' -or @(Guest-Fakes $after).Count) { throw 'Startup restarted the guest after Quit' }
                Record-Acceptance 'freshStartHonorsQuit'
                if (@(Native-Fakes).Count) {
                    # The mixed-board check already created and exited chat 1.
                    # Put the Quit fixture's own chat in the pane before typing.
                    $nativeChats = (Get-Content -LiteralPath (Join-Path $stage 'window/chats.json') -Raw | ConvertFrom-Json).folders[0].chats
                    if ($nativeChats.Count -ne 2) { throw 'Unexpected native chats after Quit' }
                    Drive @('put 1 2')
                    Expect-Drive 'dump' ('seats \[Some\("' + [regex]::Escape($nativeChats[1].id) + '"\)')
                    Send-Exit
                    Until 'restored native fake to exit' { @(Native-Fakes).Count -eq 0 }
                }
                Drive @('panel environments')
                Expect-Drive 'environment state' 'status: "Running".*\) Up error'
                $null = Assert-Container $after $entry.record.id 'container' $updateImageId
                Docker-Checked @('exec', '-d', '-u', 'agent', '-e', 'LUNA_TERMINAL=1', '-w', "$root/projects",
                    $after, '/bin/bash', '--login', '-c', 'echo $$ > "$HOME/.luna/acceptance-terminal.pid"; exec sleep 300') | Out-Null
                Until 'marked agent terminal process' {
                    $check = 'pid=$(cat "$HOME/.luna/acceptance-terminal.pid") && tr "\000" "\n" < "/proc/$pid/environ" | grep -Fx LUNA_TERMINAL=1'
                    (Docker-Checked @('exec', '-u', 'agent', $after, '/bin/sh', '-ec', $check) -AllowFailure).Code -eq 0
                }
                Invoke-AcceptanceLifecycle @('stop') -ClosePanel
                Record-Acceptance 'markedTerminalDidNotBlockStopWithSettingsClosed'
                $workspace = Join-Path $stage "window/environment-$($entry.record.id)"
                if (!(Test-Path -LiteralPath $workspace)) { throw 'No saved guest workspace to remove' }
                Invoke-EnvironmentWork 'remove' -ClosePanel
                if ((Read-Shared $registry | ConvertFrom-Json).entries.Count) { throw 'The environment was not removed while the panel was closed' }
                Drive @('panel environments')
                Expect-Drive 'environment state' 'environments: \[\].*\) Up error None' 120
                Assert-Engine
                if ((Read-Shared $registry | ConvertFrom-Json).entries.Count -ne 0 -or
                    (Test-Path -LiteralPath $workspace) -or
                    (Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', "id=$after")) -or
                    (Docker-Checked @('volume', 'ls', '-q', '--filter', "name=^$volume$"))) {
                    throw 'Confirmed removal left the registry entry, workspace, management container or volume'
                }
                Expect-Drive 'links' 'This PC Up board ThisPc'
                if ($Sidecar) {
                    foreach ($kind in 'volume', 'network', 'container') {
                        $opts = if ($kind -eq 'container') { @('-a') } else { @() }
                        if (Docker-Checked (@($kind, 'ls', '-q', '--filter', "label=$owner=$($entry.record.id)") + $opts)) {
                            throw "Confirmed removal left sidecar resources ($kind)"
                        }
                    }
                }
                Record-Acceptance 'confirmedRemoval'
                Record-Acceptance 'removedWithSettingsClosed'
                Drive @('panel close', 'panel library', 'library-incoming')
                Expect-Drive 'panels' 'library up, incoming skills/acceptance-review' 60
                if (Test-Path -LiteralPath (Join-Path $fixtureSkill 'on-remove.txt')) {
                    throw 'Remove installed an unapproved guest edit'
                }
                Record-Acceptance 'libraryPendingAfterRemove'
            } else {
                Drive @('panel environments')
                Expect-Drive 'environment state' 'status: "Running".*\) Up error None' 60
                Invoke-EnvironmentWork 'remove'
                Expect-Drive 'environment state' 'environments: \[\].*\) Up error None' 120
                Assert-Engine
                foreach ($kind in 'volume', 'network', 'container') {
                    $options = if ($kind -eq 'container') { @('-a') } else { @() }
                    if (Docker-Checked (@($kind, 'ls', '-q', '--filter', "label=$owner=$($entry.record.id)") + $options)) {
                        throw "Confirmed removal left resources ($kind)"
                    }
                }
                Record-Acceptance 'confirmedRemoval'
            }
            Drive @('quit')
            if (-not $window.WaitForExit(15000)) { throw 'The test window did not finish quitting' }
            $kernel = Docker-Checked @('info', '--format', '{{.KernelVersion}}')
            Write-Host "$Case passed on $kernel using $after"
            return
        }

        Drive @('board-target this-pc')
        Expect-Drive 'links' 'This PC Up.*board ThisPc'
        Expect-Drive 'dump' 'chats 1 folders 1'
        if ((@(Native-Fakes) -join ',') -cne "$nativePid") { throw 'Native session was replaced during the switch' }
        if ((@(Guest-Fakes $id) -join ',') -cne $guestPids) { throw 'Guest fakes were replaced when detached' }
        Drive @('panel environments')
        Expect-Drive 'environment state' 'status: "Running"'
        [IO.File]::WriteAllText($fault, 'cancel')
        Drive @("environment attach $name")
        Until 'guest relay with hello still pending' {
            (Docker-Checked @('top', $id, '-eo', 'pid,args')) -match '/usr/bin/sleep 12'
        }
        $canceled = [Diagnostics.Stopwatch]::StartNew()
        Drive @('board-target this-pc')
        Expect-Drive 'links' 'This PC Up.*board ThisPc'
        if ($canceled.Elapsed.TotalSeconds -ge 8) { throw 'This PC waited for the pending guest hello' }
        foreach ($faultKind in 'absent', 'slow', 'eof') {
            [IO.File]::WriteAllText($fault, $faultKind)
            Drive @("environment attach $name")
            # Luna shows an attach that fails as connecting for a minute.
            Expect-Drive 'links' "This PC Up, $name Down" 75
            Drive @('board-target this-pc')
            Expect-Drive 'links' 'This PC Up.*board ThisPc'
        }
        [IO.File]::WriteAllText($fault, '')
        Drive @("environment attach $name")
        Expect-Drive 'links' "This PC Up, $name Up"
        Drive @('panel close', "board-target $name")
        Expect-Drive 'dump' 'chats 2 folders 1'
        $again = (Driver @('status', $entry.record.id)).welcome
        if ($again.pid -ne $guestBefore.pid -or $again.started -ne $guestBefore.started -or $again.sessions -ne 2 -or
            ((@(Guest-Fakes $id) -join ',') -cne $guestPids)) { throw 'Guest identity changed across detach or failure' }

        # A failed registry read must not disable This PC, even on a freshly
        # opened Environments panel with no cached rows.
        $registryBytes = [IO.File]::ReadAllBytes($registry)
        try {
            [IO.File]::WriteAllText($registry, 'unreadable registry fixture')
            Drive @('panel close', 'panel environments')
            Expect-Drive 'environment state' '\bUp error None unread Some'
            Drive @('panel close','board-target this-pc','panel environments')
            Expect-Drive 'environment state' '\bUp error None unread Some'
        } finally {
            [IO.File]::WriteAllBytes($registry, $registryBytes)
        }
        Drive @('panel close', "board-target $name")
        Expect-Drive 'links' "This PC Up, $name Up"

        End-Fake 1
        Until 'first guest fake to exit' { @(Guest-Fakes $id).Count -eq 1 }
        End-Fake 2
        Until 'second guest fake to exit' { @(Guest-Fakes $id).Count -eq 0 }
        Drive @('board-target this-pc')
        Expect-Drive 'links' 'This PC Up.*board ThisPc'
        End-Fake 1
        Until 'native fake to exit' { @(Native-Fakes).Count -eq 0 }
        Drive @('quit')
        if (-not $window.WaitForExit(15000)) { throw 'The test window did not finish quitting' }
        Write-Host "Switch passed on $id"
    } catch {
        $failed = $true
        Write-Warning "$($Case) failed: $_"
        if ($Case -ceq 'EndToEnd') {
            $failure = $_.Exception.Message
            Record-Acceptance 'failed' $failure.Substring(0, [Math]::Min($failure.Length, 360))
        }
        if ($Case -ceq 'EndToEnd' -and (Get-Command Observe -ErrorAction SilentlyContinue) -and $id -and $entry.ready) {
            try {
                Assert-Engine
                $fixtureImage = $imageId
                $receipt = $evidence.assertions['sameImageRefreshKeptBothVolumes'] ?? $evidence.assertions['updatedWithSameVolumes']
                if ($receipt) {
                    $id = $receipt.container
                    $fixtureImage = $receipt.image
                }
                # Update can have replaced the first container. Only the
                # published receipt with this fixture's image and label can
                # receive the fake-only graceful exit.
                $current = Checkpoint
                if (!$current.ready -or $current.record.id -cne $entry.record.id -or
                    $current.image_id -cne $fixtureImage) { throw 'Fixture receipt changed' }
                Assert-RemovalReceipt $id $current.record.containerId
                $owned = Assert-Container $id $entry.record.id 'container' $current.image_id
                if ($owned.Config.Labels.$testLabel -cne $nonce) { throw 'Fixture label changed' }
                $guestExe = "$root/.luna/luna"
                if ($current.Contains('named_core') -and $current.named_core) { $guestExe = "$guestExe-$($current.core_hash)" }
                Observe @{ op = 'end-fakes' } | Out-Null
                Until 'remaining disposable fakes to exit' { (Driver @('status', $entry.record.id)).welcome.sessions -eq 0 } 15
            } catch { Write-Warning 'Normal cleanup exit could not be verified; idle maintenance will recheck before stopping the guest' }
        }
        throw
    } finally {
        if (-not $window.HasExited) {
            try { Drive @('quit') } catch { Write-Warning $_ }
            if (-not $window.WaitForExit(15000)) { $window.Kill(); $null = $window.WaitForExit(3000) }
        }
        $window.Dispose()
        # Address only this fixture's core. The core seals starts and checks
        # idleness again before accepting the stop. One that refuses is ended
        # all the same: it would outlive the run with nobody to stop it. After
        # a failure the refusal is expected, and asked for once.
        try {
            Stop-NativeFixtureWithin ($failed ? 0 : 60)
        } catch {
            $refused = "Native fixture core under ${stage}: $_"
            try {
                Stop-FailedNativeFixture
                if ($failed) { Write-Warning "$refused (ended)" } else { $cleanup.Add("$refused (ended)") }
            } catch { $cleanup.Add("$refused ($_)") }
        }
    }
}

# An observed name can now point at another ID. The cleanup path must refuse
# it even when an inspected object exists and has readable metadata.
try {
    Assert-RemovalReceipt ('a' * 64) ('b' * 64)
    throw 'Cleanup accepted a replacement ID'
} catch {
    if ($_.Exception.Message -cne 'No matching creation receipt; container left in place') { throw }
}

$engine = Docker-Checked @('info', '--format', '{{.ID}}')
$evidence = [ordered]@{
    case = $Case; run = $nonce; engine = $engine; volumeName = $volume; assertions = [ordered]@{}
}
function Save-AcceptanceEvidence {
    $evidence | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $stage 'acceptance.json') -Encoding utf8NoBOM
}
function Record-Acceptance([string]$Assertion, $Value = $true) {
    $evidence.assertions[$Assertion] = $Value
    Save-AcceptanceEvidence
    Write-Host "Acceptance: $Assertion"
}
if ($Case -in 'EndToEnd', 'ProviderProbe') {
    $evidence.kernel = Docker-Checked @('info', '--format', '{{.KernelVersion}}')
    $evidence.backend = if ($evidence.kernel -match 'WSL2') { 'WSL 2' } elseif ($evidence.kernel -match 'linuxkit') { 'Docker VMM' } else { 'unknown' }
    Record-Acceptance 'matchingTestArtifacts' $linuxFingerprint
}
$id = $null
$imageId = $null
$fixtureName = "partial-$nonce$suffix"
$cleanup = [Collections.Generic.List[string]]::new()
$registryName = "registry-$nonce$suffix"
$builder = "luna-provision-$nonce"
$updateImageId = $null
. "$PSScriptRoot/environment-acceptance.ps1"
if ($Case -in 'Image', 'Update', 'EndToEnd') {
    . "$PSScriptRoot/env-image-verify.ps1"
}
function Save-AcceptanceWorkloadReceipt {
    Assert-Engine
    $project = $evidence.composeProject
    $filters = @('--filter', "label=$composeLabel=$nonce", '--filter', "label=com.docker.compose.project=$project")
    $until = [DateTimeOffset]::UtcNow.AddSeconds(1).ToUnixTimeSeconds()
    $raw = Docker-Checked (@('events', '--since', "$($evidence.composeSince)", '--until', "$until", '--filter', 'type=container',
        '--filter', 'event=create', '--format', '{{json .}}') + $filters) 10
    $receipts = @($raw -split "`n" | Where-Object { $_ } | ConvertFrom-Json | Where-Object {
        $_.Actor.Attributes.$composeLabel -ceq $nonce -and $_.Actor.Attributes.'com.docker.compose.project' -ceq $project
    } | ForEach-Object { $_.Actor.ID } | Sort-Object -Unique)
    $seen = Docker-Checked (@('container', 'ls', '-aq', '--no-trunc') + $filters)
    if ($receipts.Count -ne 1) { throw 'Compose workload has no unique Docker create receipt; left in place' }
    $receipt = $receipts[0]
    Assert-RemovalReceipt $receipt $seen
    # Docker's event history is bounded. Save the ID at creation, not after
    # reconnect and update have had time to fill the daemon's event buffer.
    Record-Acceptance 'composeCreationReceipt' $receipt
}
function Remove-AcceptanceWorkload {
    $receipt = $evidence.assertions['composeCreationReceipt']
    $project = $evidence.composeProject
    $seen = Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', "id=$receipt")
    Assert-RemovalReceipt $receipt $seen
    $c = Docker-Checked @('container', 'inspect', '--format', '{{json .}}', $receipt) | ConvertFrom-Json
    $management = $evidence.assertions.settingsCreatedOwnedMounts
    if ($c.Id -cne $receipt -or $c.Config.Labels.$composeLabel -cne $nonce -or $c.Config.Labels.$workloadOwner -cne $management.environment -or
        $c.Config.Labels.'com.docker.compose.project' -cne $project -or $c.Image -cne $evidence.composeImage -or $c.State.Running) {
        throw "Compose workload identity changed or it is running ($receipt); left in place"
    }
    Assert-Engine
    Docker-Checked @('container', 'rm', $receipt) | Out-Null
    Record-Acceptance 'composeCleaned'
}
foreach ($line in Invoke-RunSweep (Join-Path $RepoRoot 'test-build') -Apply) { Write-Warning $line }
# Before anything is made: a run that is killed cleans up nothing itself.
$runLedger = New-RunLedger $stage $nonce $engine $Case
$runFailed = $false
try {
    if ($Case -in 'Image', 'Update', 'EndToEnd') {
        # A run-owned builder keeps the image work under the local CPU cap
        # without reconfiguring the daemon or the operator's Buildx profile.
        Assert-Engine
        Docker-Checked @('buildx', 'create', '--name', $builder, '--driver', 'docker-container',
            '--driver-opt', 'cpu-period=100000', '--driver-opt', 'cpu-quota=400000') | Out-Null
        $buildArgs = @('buildx', 'build', '--builder', $builder, '--quiet', '--platform', 'linux/amd64',
            '--provenance=false', '--sbom=false', '--load', '--label', "$testLabel=$nonce")
        $registryContext = Join-Path $stage 'registry'
        New-Item -ItemType Directory -Path $registryContext | Out-Null
        # A wrapper keeps the pinned base in BuildKit and gives the only
        # loaded registry image a unique tag and ownership label.
        Set-Content -LiteralPath (Join-Path $registryContext 'Dockerfile') -Value (
            'FROM registry:3.1.4@sha256:d7dbad838027a9f30bac9bf39cb9be62e47b2a90173fd103e81235bc63861309')
        $registryTag = "env-image-fixture:$registryName"
        $registryImage = Use-BuildLock {
            Docker-Checked ($buildArgs + @('--tag', $registryTag, $registryContext)) 360
        }
        Assert-EnvImageDigest $registryImage
        # Desktop's published loopback port belongs to Windows on some
        # backends. Push and pull originate in the Linux daemon, so have the
        # registry listen only on that namespace's loopback. A minimal
        # config also drops the image's default all-interfaces debug port.
        $registryConfig = Join-Path $stage 'registry.yml'
        Set-Content -LiteralPath $registryConfig -Value @'
version: 0.1
storage:
  filesystem:
    rootdirectory: /var/lib/registry
http:
  addr: 127.0.0.1:0
'@
        $registryContainer = Docker-Checked @('container', 'create', '--name', $registryName, '--network', 'host',
            '--mount', "type=bind,source=$registryConfig,target=/etc/distribution/config.yml,readonly",
            '--tmpfs', '/var/lib/registry', '--label', "$testLabel=$nonce", $registryImage)
        if ($registryContainer -cnotmatch '^[0-9a-f]{64}$') { throw 'No registry container creation receipt' }
        Docker-Checked @('container', 'start', $registryContainer) | Out-Null
        $port = $null
        $ready = [Diagnostics.Stopwatch]::StartNew()
        do {
            $logs = Docker-Checked @('container', 'logs', '--tail', '16', $registryContainer) 5 -AllowFailure
            if ($logs.Code) { throw 'Could not read the loopback registry startup log' }
            if ("$($logs.Out)`n$($logs.Err)" -cmatch 'listening on 127\.0\.0\.1:([1-9][0-9]{0,4})"') {
                $port = $Matches[1]
                break
            }
            Start-Sleep -Milliseconds 250
        } while ($ready.Elapsed.TotalSeconds -lt 15)
        if (!$port) { throw 'Fixture registry did not announce a daemon-loopback listener' }
        $address = "127.0.0.1:$port"
        $metadata = Join-Path $stage 'image-build.json'
        $fixtureTag = "$address/env-luna:fixture-$nonce$suffix"
        Use-BuildLock {
            # A cold recipe prints more APT progress than the bounded fixture
            # supervisor's stderr can hold. The metadata file carries the digest.
            Docker-Checked ($buildArgs + @('--metadata-file', $metadata, '--tag', $fixtureTag,
                (Join-Path $RepoRoot 'docker/env-luna'))) 1200 | Out-Host
        }
        $imageId = Docker-Checked @('image', 'inspect', '--format', '{{.Id}}', $fixtureTag)
        Assert-EnvImageDigest $imageId
        $digest = Get-EnvImageDigest $metadata
        $runLedger.published += "$address/env-luna@$digest"
        Save-RunLedger $stage $runLedger
        $pushed = Docker-Checked @('image', 'push', $fixtureTag) 120
        if ($pushed -cnotmatch "(?m)digest: $digest size:") { throw 'The loopback registry stored a different platform manifest' }
        $fixture = Join-Path $assetDir 'image-fixture.json'
        $key = Join-Path $assetDir 'image-fixture-key.txt'
        if ($Case -in 'Update', 'EndToEnd') {
            $metadata2 = Join-Path $stage 'update-build.json'
            $updateTag = "$address/env-luna:update-$nonce$suffix"
            Use-BuildLock {
                Docker-Checked ($buildArgs + @('--metadata-file', $metadata2, '--label', 'io.github.nrubinmosin.luna.fixture-version=2',
                    '--tag', $updateTag, (Join-Path $RepoRoot 'docker/env-luna'))) 360 | Out-Host
            }
            $updateImageId = Docker-Checked @('image', 'inspect', '--format', '{{.Id}}', $updateTag)
            Assert-EnvImageDigest $updateImageId
            $updateDigest = Get-EnvImageDigest $metadata2
            $runLedger.published += "$address/env-luna@$updateDigest"
            Save-RunLedger $stage $runLedger
            $pushed = Docker-Checked @('image', 'push', $updateTag) 120
            if ($updateDigest -ceq $digest -or $pushed -cnotmatch "(?m)digest: $updateDigest size:") {
                throw 'The update fixture did not publish its distinct platform digest to loopback'
            }
            Assert-Engine
            foreach ($builtId in $imageId, $updateImageId) {
                $builtImage = Docker-Checked @('image', 'inspect', '--format', '{{json .}}', $builtId) | ConvertFrom-Json
                if ($builtImage.Id -cne $builtId -or $builtImage.Config.Labels.$testLabel -cne $nonce) { throw 'Signed fixture image identity changed' }
                Docker-Checked @('image', 'rm', '--no-prune', $builtId) | Out-Null
            }
            $original = Driver @('signed-update-fixture', $digest, "env-v$version")
            $next = Driver @('signed-update-fixture', $updateDigest, "env-v$($version+1)")
            if ($original.key -cne $next.key) { throw 'The signed test fixtures do not use the same test key' }
            $original.envelope | ConvertTo-Json -Compress | Set-Content -LiteralPath $fixture -Encoding utf8NoBOM
            $next.envelope | ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $assetDir 'update-fixture.json') -Encoding utf8NoBOM
            [IO.File]::WriteAllText($key, $original.key)
            [IO.File]::WriteAllText((Join-Path $assetDir 'update-version.txt'), "env-v$($version+1)")
            if ($Case -ceq 'Update') { $null = Driver @('create-signed', $name, "$version", $port) }
            Invoke-Switch
            return
        }
        Docker-Checked @('image', 'rm', $imageId) | Out-Null
        & "$PSScriptRoot/env-image-manifest.ps1" -Tag "env-v$version" -Digest $digest -MinLuna '0.1.0' -Out $fixture -Throwaway -FixturePublicKey $key -OpenSsl $OpenSsl
        $record = Driver @('create-signed', $name, "$version", $port)
        $reference = "$address/env-luna@$digest"
        $c = Assert-Container $record.containerId $record.id 'container'
        if ($c.Config.Image -cne $reference -or $record.imageDigest -cne $digest -or $record.imageVersion -ne $version -or
            (Driver @('status', $record.id)).welcome.sessions -ne 0) { throw 'Creation did not use the signed digest' }

        $bad = 'sha256:' + '0' * 64
        & "$PSScriptRoot/env-image-manifest.ps1" -Tag "env-v$($version+1)" -Digest $bad -MinLuna '0.1.0' -Out $fixture -Throwaway -FixturePublicKey $key -OpenSsl $OpenSsl
        Driver @('create-signed', $collision, "$($version+1)", $port) -Refused "could not pull the authenticated environment image $address/env-luna@$bad" | Out-Null
        if ((Docker-Checked @('volume', 'ls', '-q', '--filter', "name=^$foreign$")) -or
            (Docker-Checked @('container', 'ls', '-aq', '--filter', "name=^/$foreign$"))) {
            throw 'The wrong digest left a provisioned resource'
        }
        Write-Host "Signed image creation used $reference and refused a wrong digest"
        return
    }

    $built = Use-BuildLock {
        Docker-Checked @('build', '--quiet', '--platform', 'linux/amd64', '--label', "$testLabel=$nonce", '--tag', $image,
            (Join-Path $RepoRoot 'docker/env-luna')) 360
    }
    Assert-Engine
    if ($built -cnotmatch '^sha256:[0-9a-f]{64}$') { throw 'Fixture build did not return an image ID' }
    $builtImage = Docker-Checked @('image', 'inspect', '--format', '{{json .}}', $built) | ConvertFrom-Json
    if ($builtImage.Id -cne $built -or $builtImage.Config.Labels.$testLabel -cne $nonce) {
        throw 'Fixture build image identity changed'
    }
    $imageId = $built

    if ($Case -in 'Switch', 'ProviderProbe') {
        if ($BackgroundProbe) {
            . "$PSScriptRoot/environment-probe.ps1"
            Invoke-BackgroundProbe
        } else { Invoke-Switch }
        return
    }

    if (Docker-Checked @('volume', 'ls', '-q', '--filter', "name=^${foreign}$")) { throw "Foreign test volume name in use: $foreign" }
    New-RunVolume $stage $runLedger $foreign
    Driver @('create', $collision, $imageId) -Refused 'already in use' | Out-Null
    $reserved = Docker-Checked @('volume', 'inspect', '--format', '{{json .}}', $foreign) | ConvertFrom-Json
    if ($reserved.Labels.$testLabel -cne $nonce -or $reserved.Labels.$owner) { throw 'Foreign volume ownership changed' }

    Driver @('create', $name, $imageId) -Interrupt 'after-volume' -Refused 'interrupted at after-volume checkpoint' | Out-Null
    $pending = Checkpoint
    # A disposable stopped holder pins the fixture's volume before inserting
    # one directory and a sentinel. This simulates a partial initialization.
    $partialId = Docker-Checked @('container', 'create', '--name', $fixtureName, '--network', 'none', '--read-only',
        '--cap-drop', 'ALL', '--cap-add', 'CHOWN', '--cap-add', 'DAC_OVERRIDE', '--security-opt', 'no-new-privileges=true', '--user', '0:0',
        '--label', "$testLabel=$nonce", '--entrypoint', '/bin/sh',
        '--mount', "type=volume,source=$volume,target=/fixture,volume-nocopy", $imageId,
        '-ec', 'test ! -e /fixture/.luna; printf %s "$1" > /fixture/provision-sentinel; chown 1000:1000 /fixture/provision-sentinel',
        'sh', $nonce)
    if ($partialId -cnotmatch '^[0-9a-f]{64}$') { throw 'Invalid partial fixture holder ID' }
    Assert-Engine
    $v = Docker-Checked @('volume', 'inspect', '--format', '{{json .}}', $volume) | ConvertFrom-Json
    if (!(Test-VolumeStamp $v $pending.volume_created) -or $v.Labels.$owner -cne $pending.record.id) {
        throw 'Fixture volume changed before the partial seed'
    }
    Docker-Checked @('container', 'start', '-a', $partialId) | Out-Null
    if ((Docker-Checked @('container', 'inspect', '--format', '{{.State.ExitCode}}', $partialId)) -cne '0') {
        throw 'Could not create the partial volume fixture'
    }

    Driver @('create', $name, $imageId) -Interrupt 'after-create' -Refused 'interrupted at after-create checkpoint' | Out-Null
    $created = Checkpoint
    $createdId = $created.record.containerId
    $first = Assert-Container $createdId $pending.record.id 'container'
    if ($first.State.Status -cne 'created' -or $created.volume_created -cne $pending.volume_created -or -not $created.seed_id) {
        throw 'The post-create checkpoint did not record the stopped management container and its volume'
    }
    Driver @('create', $name, $imageId) -Interrupt 'after-seed-removal' -Refused 'interrupted at after-seed-removal checkpoint' | Out-Null
    $removed = Checkpoint
    if ($removed.record.containerId -cne $createdId -or $removed.seed_removed -or
        (Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', "id=$($created.seed_id)"))) {
        throw 'Seed-removal retry did not retain the same management container'
    }
    Driver @('create', $name, $imageId) -Interrupt 'after-exe-install' -Refused 'interrupted at after-exe-install checkpoint' | Out-Null
    $installed = Checkpoint
    if ($installed.record.containerId -cne $createdId -or $installed.ready) { throw 'Installation checkpoint did not retain the container' }
    $beforeRetryHash = Docker-Checked @('exec', '-u', 'agent', $createdId, '/usr/bin/sha256sum', "$root/.luna/luna")

    $record = Driver @('create', $name, $imageId)
    $duplicate = Driver @('create', $name, $imageId)
    if ($record.id -cne $duplicate.id -or $record.containerId -cne $duplicate.containerId -or $record.volume -cne $volume -or
        $record.engineId -cne $engine -or $record.imageDigest -cne $imageId -or $record.id -cne $pending.record.id -or
        $record.containerId -cne $createdId -or
        $pending.ready -or -not $pending.volume_created) { throw 'Retried or duplicate create did not converge' }
    $id = $record.containerId
    $management = Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', "label=$owner=$($record.id)",
        '--filter', "label=$roleLabel=container", '--filter', "label=$flavor=test")
    if ($management -cne $id -or
        (Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/provision-sentinel")) -cne $nonce -or
        (Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/sha256sum', "$root/.luna/luna")) -cne $beforeRetryHash) {
        throw 'Retry did not keep one container, the partially seeded data, and the installed executable'
    }
    $container = Assert-Container $id $record.id 'container'
    if ($container.Config.Env -cnotcontains "LUNA_DOCKER_ENVIRONMENT=$($record.id)" -or
        $container.Config.Env -cnotcontains "LUNA_ENVIRONMENT_VOLUME=$root" -or
        $container.Config.Env -cnotcontains 'LUNA_FAKE_CLI=1') {
        throw 'The container does not carry its environment ID, volume root, and fixture offline mode'
    }
    if ((Driver @('status', $record.id)).welcome.sessions -ne 0) { throw 'The test guest unexpectedly has active sessions' }

    Assert-AcceptanceMount (Checkpoint)
    $checkGuest = @(
        'test "$(id -u)" = 1000; test "$(id -g)" = 1000; test "$(id -G)" = 1000',
        'grep -Eq "^CapEff:[[:space:]]+0+$" /proc/self/status; grep -Eq "^NoNewPrivs:[[:space:]]+1$" /proc/self/status',
        'test -S /var/run/docker.sock; docker version --format "{{.Server.Version}}"; docker compose version',
        'test "$HOME:$PWD" = /home/agent:/home/agent/projects',
        'for dir in "$HOME" "$HOME/library" "$HOME/.luna" "$HOME/.luna/accounts" "$HOME/.luna/library"; do test "$(stat -c "%a:%u:%g" "$dir")" = 700:1000:1000; done',
        'test "$(stat -c "%a:%u:%g" "$PWD")" = 770:1000:1000',
        'ldd "$HOME/.luna/luna" | grep "libgtk-3.so"',
        'set -- "$HOME"/.luna/core/core-*.sock; test "$#" = 1 && test -S "$1" && test "$1" = "/home/agent/.luna/core/$(basename "$1")"'
    ) -join "`n"
    Docker-Checked @('exec', '-u', 'agent', $id, '/bin/sh', '-ec', $checkGuest) | Out-Host
    $wrongVolume = Docker-Checked @('exec', '-u', 'agent', '-e', "LUNA_ENVIRONMENT_VOLUME=$root/projects", $id,
        "$root/.luna/luna", '--environment-provision-test', "$root/.luna/wrong-volume.json", 'guest-accounts') -AllowFailure
    $refusal = Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/.luna/wrong-volume.json") | ConvertFrom-Json
    if ($wrongVolume.Code -ne 1 -or $refusal.error -cnotlike '*data and projects volumes*') {
        throw 'The guest core reader did not reject an inconsistent volume marker'
    }
    Docker-Checked @('exec', '-u', 'agent', $id, "$root/.luna/luna", '--environment-provision-test', "$root/.luna/provision.json", 'guest-accounts') | Out-Null
    $accounts = Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/.luna/provision.json") | ConvertFrom-Json
    if ($accounts.root -cne "$root/.luna/accounts" -or $accounts.accounts.Count -ne 2 -or
        ($accounts.accounts | Where-Object { $_.path -cnotlike "$root/.luna/accounts/*/provision-test" })) {
        throw 'Guest accounts were not created inside the volume'
    }

    $wrongHash = '0' * 64
    $failed = Docker-Checked @('exec', '-i', '-u', 'agent', $id, '/usr/local/bin/install-core.sh', $wrongHash) -AllowFailure
    if (-not $failed.Code) { throw 'A copy with the wrong hash was accepted' }
    $actual = Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/sha256sum', "$root/.luna/luna")
    if (($actual -split ' ')[0] -ine (Get-FileHash -LiteralPath $core).Hash) { throw 'A failed copy changed the installed executable' }
    Assert-Engine
    $null = Assert-Container $id $record.id 'container'
    if ((Driver @('status', $record.id)).welcome.sessions -ne 0) { throw 'The test guest has active sessions' }
    Docker-Checked @('container', 'stop', '-t', '3', $id) | Out-Null
    $after = Driver @('start', $record.id)
    if ($after.record.containerId -cne $id -or $after.welcome.sessions -ne 0) { throw 'The environment did not restart as itself' }
    if ((Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/provision-sentinel")) -cne $nonce) {
        throw 'Volume content did not survive the second start'
    }
    Docker-Checked @('exec', '-u', 'agent', $id, '/bin/sh', '-ec', $checkGuest) | Out-Host
    Write-Host "Provision passed for $name using $id"
} catch {
    $runFailed = $true
    if ($Case -ceq 'EndToEnd' -and !$evidence.assertions.Contains('failed')) {
        $failure = $_.Exception.Message
        Record-Acceptance 'failed' $failure.Substring(0, [Math]::Min($failure.Length, 360))
    }
    # A guest of the probe may name real accounts.
    if ($Case -cne 'ProviderProbe') { Save-GuestLogs }
    throw
} finally {
    try {
        if (Test-Path -LiteralPath $bindFolder) { Remove-Item -LiteralPath $bindFolder -Recurse }
    } catch { $cleanup.Add("Bind fixture ${bindFolder}: $_") }
    try { Invoke-FixtureCleanup } catch {
        # The run's own error is what the caller has to hear.
        if (!$runFailed) { $runFailed = $true; throw }
        Write-Warning $_
    } finally {
        # With a ledger there, the next run or -Clean still works from it.
        if (!(Test-Path -LiteralPath (Get-RunLedgerPath $stage))) { Remove-RunFolder $stage -KeepLogs:$runFailed }
        if ($runFailed) { Write-Host "What the run logged is in $stage" }
    }
}
