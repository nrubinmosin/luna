#Requires -Version 7.4
param(
    [Parameter(Mandatory)][ValidateSet('Provision', 'Image', 'Switch', 'Update', 'EndToEnd', 'ProviderProbe')][string]$Case,
    [switch]$Build,
    [string]$WindowsExe = 'test-build/rm-luna-test.exe',
    [string]$LinuxCore = 'test-build/provision-artifacts/rm-luna-test-linux-x86_64',
    [string]$OpenSsl = 'openssl'
)
. "$PSScriptRoot/lib.ps1"
. "$PSScriptRoot/release-lib.ps1"

if (-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw "$Case needs a Windows x64 host with Docker Desktop Linux"
}
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Use an ordinary Windows terminal' }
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
$tail = '/_data/luna/core/core-0000000000000000.sock'
$maxName = 107 - $parent.Length - $tail.Length - $suffix.Length
$name = ('p' + $nonce + ('x' * $maxName)).Substring(0, $maxName)
$volume = "$name$suffix"
$collision = "foreign-$($nonce.Substring(0, 12))"
$foreign = "$collision$suffix"
$root = "$parent$volume/_data"
$image = "env-luna:provision-$nonce$suffix"
$testLabel = 'io.github.nrubinmosin.luna.provision-test'
$workloadOwner = 'io.github.nrubinmosin.luna.workload'
$owner = 'io.github.nrubinmosin.luna.environment'
$flavor = 'io.github.nrubinmosin.luna.flavor'
$roleLabel = 'io.github.nrubinmosin.luna.role'
$stage = Join-Path $RepoRoot "test-build/provision-$nonce"
Assert-PlainReleasePath $stage -AllowMissing
$assetDir = Join-Path $stage 'environment-test'
$config = Join-Path $stage 'docker-config'
New-Item -ItemType Directory -Path $assetDir, $config | Out-Null
$exe = Join-Path $stage 'rm-luna-test.exe'
$core = Join-Path $assetDir 'luna-linux'
Copy-Item -LiteralPath $WindowsExe -Destination $exe
Copy-Item -LiteralPath $LinuxCore -Destination $core
$report = Join-Path $stage 'report.json'
$registry = Join-Path $stage 'docker-environments/registry.json'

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
        if (-not $p.WaitForExit(5000)) { $p.Kill(); throw 'The Windows fingerprint probe timed out' }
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

function Driver([string[]]$Arguments, [string]$Refused, [string]$Interrupt) {
    if (Test-Path -LiteralPath $report) { Remove-Item -LiteralPath $report }
    $r = Invoke-ProvisionProcess 'driver' $Arguments 180 $Interrupt
    $json = Get-Content -LiteralPath $report -Raw | ConvertFrom-Json
    if ($Refused) {
        if ($r.Code -ne 1 -or $json.error -notlike "*$Refused*") { throw "Expected $Refused, got $($json.error)" }
    } elseif ($r.Code) { throw "Provision test driver failed: $($json.error)" }
    $json
}

function Checkpoint {
    $entry = (Get-Content -LiteralPath $registry -Raw | ConvertFrom-Json -AsHashtable).entries |
        Where-Object { $_.record.name -ceq $name }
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
    if ($Case -cne 'ProviderProbe') { $start.Environment['LUNA_TEST_WINDOW'] = 'background' }
    $start.Environment['LUNA_TEST_DRIVE'] = $drive
    $null = $start.Environment.Remove('LUNA_FAKE_CLI')
    if ($Case -cne 'ProviderProbe') { $start.Environment['LUNA_FAKE_CLI'] = '1' }
    $start.Environment['LUNA_TEST_LINUX_CORE'] = $core
    $start.Environment['LUNA_TEST_ENVIRONMENT_IMAGE'] = $imageId
    $start.Environment['LUNA_TEST_ENVIRONMENT_FAULT'] = $fault
    if ($Case -in 'Update', 'EndToEnd') { $start.Environment['LUNA_TEST_UPDATE_REGISTRY'] = $port }
    if ($Case -ceq 'EndToEnd') { $start.Environment['LUNA_TEST_SIGNED_CREATION'] = $port }
    $window = [Diagnostics.Process]::Start($start)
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
            if (& $Ready) { return }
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
                $tail.ReadToEnd() -match $Pattern
            } finally { $reader.Dispose() }
        } $Seconds
    }
    function Start-Chat([string]$Path, [int]$Account) {
        Drive @("dialog new-chat $Path", "newchat account $Account")
        # Native fixture files live under this checkout's test-build. The
        # normal default offers a worktree there, which the fixture must not
        # ask the provider to create.
        if ($Path -ceq $nativeWork -or $Case -in 'Update', 'EndToEnd', 'ProviderProbe') { Drive @('newchat worktree') }
        Expect-Drive 'dialogs' 'new-chat up.*can create true'
        Drive @('newchat create')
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
        Drive @('panel settings')
        Expect-Drive 'environment state' 'environment Some.* Up'
        if ($Case -cne 'Update') { Drive @("environment create $name") }
        Until 'Settings-created environment' {
            if (-not (Test-Path -LiteralPath $registry)) { return $false }
            (Checkpoint).ready
        } 180
        $entry = Checkpoint
        $id = $entry.record.containerId
        $null = Assert-Container $id $entry.record.id 'container'
        $guestExe = "$root/luna/luna"
        if ($Case -in 'EndToEnd', 'ProviderProbe') {
            . "$PSScriptRoot/environment-acceptance.ps1"
            Assert-AcceptanceMount $entry
            Guest @('/usr/bin/touch', "$root/luna/acceptance-fixture") | Out-Null
        }
        if ($Case -ceq 'ProviderProbe') {
            Invoke-ProviderProbe
            return
        }
        $null = Docker-Checked @('exec', '-u', 'agent', $id, '/bin/sh', '-ec',
            'umask 077; printf "luna disposable fake accounts v1\n" > "$1/luna-test-fake-root"', 'sh', "$root/luna")
        $fixtureAccounts = @{}
        foreach ($provider in 'claude', 'codex') {
            $account = Docker-Checked @('exec', '-u', 'agent', $id, $guestExe, 'fake-cli-provision', $provider, "$provider-fake")
            if ($account -cnotlike "$root/luna/accounts/*/$provider-fake") { throw "Unexpected guest account path: $account" }
            $fixtureAccounts[$provider] = $account
        }
        if ($Case -in 'Update', 'EndToEnd') {
            $accountSentinel = "$account/luna-update-sentinel"
            $repoHead = Docker-Checked @('exec', '-u', 'agent', $id, '/bin/sh', '-ec',
                'umask 077; printf %s "$1" > "$2"; git init -q; printf %s "$1" > update-sentinel; git add update-sentinel; git -c user.email=fixture@example.invalid -c user.name=Fixture commit -qm fixture; git rev-parse HEAD',
                'sh', $nonce, $accountSentinel)
        }
        Drive @("environment attach $name")
        if ($Case -ceq 'EndToEnd') {
            try { Expect-Drive 'environment state' 'active_id: Some.* Up' 30 } catch {
                # Retry only the named idle fixture, and retain the driver's
                # concrete error if the guest cannot complete admission.
                if ((Driver @('status', $entry.record.id)).welcome.sessions -ne 0) { throw }
                Drive @("environment attach $name")
                Expect-Drive 'environment state' 'active_id: Some.* Up' 30
            }
        } else { Expect-Drive 'environment state' 'active_id: Some.* Up' }
        Drive @('panel close')
        Start-Chat "$root/work" 1
        Until 'first guest fake' { @(Guest-Fakes $id).Count -eq 1 }
        Start-Chat "$root/work" 2
        Until 'both guest fakes' {
            $p = @(Guest-Fakes $id)
            $p.Count -eq 2 -and $p[0] -like 'claude:*' -and $p[1] -like 'codex:*'
        }
        $guestPids = @(Guest-Fakes $id) -join ','
        $guestBefore = (Driver @('status', $entry.record.id)).welcome
        if ($guestBefore.sessions -ne 2) { throw 'Guest core did not report both live sessions' }
        if ($Case -ceq 'EndToEnd') { $acceptanceChats = @(Invoke-AcceptanceChats) }

        if ($Case -in 'Update', 'EndToEnd') {
            Drive @('panel settings')
            Expect-Drive 'environment state' 'offered_digest: Some.* Up'
            Drive @("environment update $name")
            Expect-Drive 'environment state' 'still has work running' 120
            if ((Checkpoint).record.containerId -cne $id -or ((@(Guest-Fakes $id) -join ',') -cne $guestPids)) {
                throw 'Busy update changed the container or its running sessions'
            }
            if ($Case -ceq 'EndToEnd') { Record-Acceptance 'busyUpdateRefused' }
            Drive @('panel close', 'put 1 1', 'focus 1', 'text exit', 'keys enter')
            Until 'first guest fake to exit' { @(Guest-Fakes $id).Count -eq 1 }
            Drive @('put 1 2', 'focus 1', 'text exit', 'keys enter')
            Until 'second guest fake to exit' { @(Guest-Fakes $id).Count -eq 0 }
            if ($Case -ceq 'EndToEnd') { Assert-AcceptanceExit }
            Drive @('panel settings', 'environment attach this-pc')
            Expect-Drive 'environment state' 'active_id: None.* Up'
            Drive @('panel close', 'panel settings')
            Expect-Drive 'environment state' 'offered_digest: Some.* Up'
            $interrupt = Join-Path $assetDir 'update-fault.txt'
            $failurePoints = if ($Case -ceq 'Update') { 'after-create', 'failed-handshake' } else { @() }
            foreach ($point in $failurePoints) {
                [IO.File]::WriteAllText($interrupt, $point)
                $null = Driver @('status', $entry.record.id)
                Drive @("environment update $name")
                Expect-Drive 'environment state' "Interrupted at the $point checkpoint" 120
                $rolledBack = Checkpoint
                if ($rolledBack.record.containerId -cne $id -or $rolledBack.volume_created -cne $entry.volume_created -or $rolledBack.Contains('update')) {
                    throw "Rollback after $point did not restore the original receipt and volume"
                }
                $null = Driver @('status', $entry.record.id)
            }
            [IO.File]::WriteAllText($interrupt, '')
            $lastRefusal = 0
            $refusedUpdate = 'environment_update: .*maintenance refused:'
            if ($Case -ceq 'EndToEnd') {
                $lastRefusal = (Select-String -LiteralPath $log -Pattern $refusedUpdate | Select-Object -Last 1).LineNumber
            }
            Drive @("environment update $name")
            Until 'verified replacement' {
                if ($Case -ceq 'EndToEnd') {
                    $refusal = Select-String -LiteralPath $log -Pattern $refusedUpdate | Select-Object -Last 1
                    if ($refusal.LineNumber -gt $lastRefusal) {
                        throw 'Guest maintenance refused the idle update after both providers exited with zero sessions'
                    }
                }
                (Checkpoint).record.imageDigest -ceq $updateDigest
            } 120
            $updated = Checkpoint
            $after = $updated.record.containerId
            $replacement = Assert-Container $after $entry.record.id 'container' $updateImageId
            if ($replacement.Name -cne "/$volume") { throw 'Replacement did not restore the canonical container name' }
            $vol = Docker-Checked @('volume', 'inspect', '--format', '{{json .}}', $volume) | ConvertFrom-Json
            if ($after -ceq $id -or $updated.record.id -cne $entry.record.id -or $vol.CreatedAt -cne $entry.volume_created -or
                $vol.Labels.$owner -cne $entry.record.id -or $vol.Mountpoint -cne $root -or
                (Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', "id=$id"))) {
                throw 'Replacement did not preserve the environment and volume identity or retire the original container'
            }
            if ((Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/git', 'rev-parse', 'HEAD')) -cne $repoHead -or
                (Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/cat', "$root/work/update-sentinel")) -cne $nonce -or
                (Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/cat', $accountSentinel)) -cne $nonce) {
                throw 'Account or repository contents did not survive the update'
            }
            if ($Case -ceq 'EndToEnd') {
                foreach ($path in $fixtureAccounts.Values) {
                    if ((Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/cat', "$path/acceptance-sentinel")) -cne $nonce) {
                        throw 'An account sentinel did not survive update'
                    }
                }
                if ((Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/cat', "$root/work/acceptance-bind/result")) -cne $nonce) {
                    throw 'Compose bind result did not survive update'
                }
                Record-Acceptance 'recreatedWithSameVolume' @{ container = $after; image = $updateImageId }
            }
            Drive @("environment attach $name")
            Expect-Drive 'environment state' 'active_id: Some.* Up'
            # Restoring the saved board can resume its visible fake. End
            # it through the pane before asking cleanup to remove anything.
            Drive @('panel close')
            foreach ($fake in @(Guest-Fakes $after)) {
                $chat = if ($fake -like 'claude:*') { 1 } else { 2 }
                Drive @("put 1 $chat", 'focus 1', 'text exit', 'keys enter')
            }
            Until 'reattached guest to become idle' { (Driver @('status', $entry.record.id)).welcome.sessions -eq 0 }
            if ($Case -ceq 'EndToEnd') { Record-Acceptance 'cleanReplacementAttachment' }
            Drive @('quit')
            if (-not $window.WaitForExit(15000)) { throw 'The test window did not finish quitting' }
            if ($Case -ceq 'EndToEnd') {
                $failures = @('composeGuardRefused', 'relayScrollbackMissing', 'reattachedScrollbackMissing' |
                    Where-Object { $evidence.assertions.Contains($_) })
                if ($failures.Count) { throw "Acceptance assertions failed: $($failures -join ', ')" }
            }
            $kernel = Docker-Checked @('info', '--format', '{{.KernelVersion}}')
            Write-Host "Update passed on $kernel using $after (evidence in $stage)"
            return
        }

        Drive @('panel settings', 'environment attach this-pc')
        Expect-Drive 'environment state' 'active_id: None.* Up'
        Expect-Drive 'dump' 'chats 1 folders 1'
        if ((@(Native-Fakes) -join ',') -cne "$nativePid") { throw 'Native session was replaced during the switch' }
        if ((@(Guest-Fakes $id) -join ',') -cne $guestPids) { throw 'Guest fakes were replaced when detached' }
        [IO.File]::WriteAllText($fault, 'cancel')
        Drive @("environment attach $name")
        Until 'guest relay with hello still pending' {
            (Docker-Checked @('top', $id, '-eo', 'pid,args')) -match '/usr/bin/sleep 12'
        }
        $canceled = [Diagnostics.Stopwatch]::StartNew()
        Drive @('environment attach this-pc')
        Expect-Drive 'environment state' 'active_id: None.* Up'
        if ($canceled.Elapsed.TotalSeconds -ge 8) { throw 'This PC waited for the pending guest hello' }
        foreach ($faultKind in 'absent', 'slow', 'eof') {
            [IO.File]::WriteAllText($fault, $faultKind)
            Drive @("environment attach $name")
            Expect-Drive 'environment state' 'active_id: Some.* Down'
            Drive @('environment attach this-pc')
            Expect-Drive 'environment state' 'active_id: None.* Up'
        }
        [IO.File]::WriteAllText($fault, '')
        Drive @("environment attach $name")
        Expect-Drive 'environment state' 'active_id: Some.* Up'
        Expect-Drive 'dump' 'chats 2 folders 1'
        $again = (Driver @('status', $entry.record.id)).welcome
        if ($again.pid -ne $guestBefore.pid -or $again.started -ne $guestBefore.started -or $again.sessions -ne 2 -or
            ((@(Guest-Fakes $id) -join ',') -cne $guestPids)) { throw 'Guest identity changed across detach or failure' }

        # A failed registry read must not disable This PC, even on a freshly
        # opened Settings panel with no cached rows.
        $registryBytes = [IO.File]::ReadAllBytes($registry)
        try {
            if ($Case -in 'EndToEnd', 'ProviderProbe') {
                $idle = Driver @('native-idle')
                if (!$idle.idle) { throw 'Native fixture core still has active work; left running' }
            }
            [IO.File]::WriteAllText($registry, 'unreadable registry fixture')
            Drive @('panel close', 'panel settings')
            Expect-Drive 'environment state' 'active_id: Some.*registry_error: Some.* Up'
            Drive @('environment attach this-pc')
            Expect-Drive 'environment state' 'active_id: None.*registry_error: Some.* Up'
        } finally {
            [IO.File]::WriteAllBytes($registry, $registryBytes)
        }
        Drive @('panel close', 'panel settings', "environment attach $name")
        Expect-Drive 'environment state' 'active_id: Some.* Up'

        Drive @('panel close', 'put 1 1', 'focus 1', 'text exit', 'keys enter')
        Until 'first guest fake to exit' { @(Guest-Fakes $id).Count -eq 1 }
        Drive @('put 1 2', 'focus 1', 'text exit', 'keys enter')
        Until 'second guest fake to exit' { @(Guest-Fakes $id).Count -eq 0 }
        Drive @('panel settings', 'environment attach this-pc')
        Expect-Drive 'environment state' 'active_id: None.* Up'
        Drive @('panel close', 'put 1 1', 'focus 1', 'text exit', 'keys enter')
        Until 'native fake to exit' { @(Native-Fakes).Count -eq 0 }
        Drive @('quit')
        if (-not $window.WaitForExit(15000)) { throw 'The test window did not finish quitting' }
        Write-Host "Switch passed on $id (evidence in $stage)"
    } catch {
        Write-Warning "$($Case) failed: $_"
        if ($Case -ceq 'EndToEnd') {
            $failure = $_.Exception.Message
            Record-Acceptance 'failed' $failure.Substring(0, [Math]::Min($failure.Length, 360))
        }
        if ($Case -ceq 'EndToEnd' -and (Get-Command Observe -ErrorAction SilentlyContinue) -and $id -and $entry.ready) {
            try {
                Assert-Engine
                $null = Assert-Container $id $entry.record.id 'container'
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
        # This command addresses only the core next to the newly staged
        # fixture exe, including a fake that did not reach its normal exit.
        try {
            $stop = Invoke-ProvisionProcess 'window-tool' @('--stop-core') 45
            if ($stop.Code -or @(Native-Fakes).Count) { $cleanup.Add("Could not stop the native fixture core under $stage") }
        } catch { $cleanup.Add("Native fixture core under ${stage}: $_") }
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
function Record-Acceptance([string]$Assertion, $Value = $true) {
    $evidence.assertions[$Assertion] = $Value
    $evidence | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $stage 'acceptance.json') -Encoding utf8NoBOM
    Write-Host "Acceptance: $Assertion"
}
if ($Case -in 'EndToEnd', 'ProviderProbe') {
    $evidence.kernel = Docker-Checked @('info', '--format', '{{.KernelVersion}}')
    $evidence.backend = if ($evidence.kernel -match 'WSL2') { 'WSL 2' } elseif ($evidence.kernel -match 'linuxkit') { 'Docker VMM' } else { 'unknown' }
    Record-Acceptance 'matchingTestArtifacts' $linuxFingerprint
}
$imageId = $null
$partialId = $null
$fixtureName = "partial-$nonce$suffix"
$cleanup = [Collections.Generic.List[string]]::new()
$retainedVolumes = [Collections.Generic.List[string]]::new()
$registryContainer = $null
$registryImage = $null
$registryName = "registry-$nonce$suffix"
$updateImageId = $null
if ($Case -in 'Image', 'Update', 'EndToEnd') {
    . "$PSScriptRoot/env-image-verify.ps1"
}
function Save-AcceptanceWorkloadReceipt([switch]$Required) {
    if (!$evidence.Contains('composeProject') -or $evidence.assertions.Contains('composeCreationReceipt')) { return }
    Assert-Engine
    $project = $evidence.composeProject
    $filters = @('--filter', "label=$testLabel=$nonce", '--filter', "label=com.docker.compose.project=$project")
    $until = [DateTimeOffset]::UtcNow.AddSeconds(1).ToUnixTimeSeconds()
    $raw = Docker-Checked (@('events', '--since', "$($evidence.composeSince)", '--until', "$until", '--filter', 'type=container',
        '--filter', 'event=create', '--format', '{{json .}}') + $filters) 10
    $receipts = @($raw -split "`n" | Where-Object { $_ } | ConvertFrom-Json | Where-Object {
        $_.Actor.Attributes.$testLabel -ceq $nonce -and $_.Actor.Attributes.'com.docker.compose.project' -ceq $project
    } | ForEach-Object { $_.Actor.ID } | Sort-Object -Unique)
    $seen = Docker-Checked (@('container', 'ls', '-aq', '--no-trunc') + $filters)
    if (!$seen -and !$Required) { return }
    if ($receipts.Count -ne 1) { throw 'Compose workload has no unique Docker create receipt; left in place' }
    $receipt = $receipts[0]
    Assert-RemovalReceipt $receipt $seen
    # Docker's event history is bounded. Save the ID at creation, not after
    # reconnect and update have had time to fill the daemon's event buffer.
    Record-Acceptance 'composeCreationReceipt' $receipt
}
function Remove-AcceptanceWorkload {
    Save-AcceptanceWorkloadReceipt
    $receipt = $evidence.assertions.composeCreationReceipt
    if (!$receipt) { return }
    $project = $evidence.composeProject
    $seen = Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', "id=$receipt")
    Assert-RemovalReceipt $receipt $seen
    $c = Docker-Checked @('container', 'inspect', '--format', '{{json .}}', $receipt) | ConvertFrom-Json
    $management = $evidence.assertions.settingsCreatedOwnedMounts
    if ($c.Id -cne $receipt -or $c.Config.Labels.$testLabel -cne $nonce -or $c.Config.Labels.$workloadOwner -cne $management.environment -or
        $c.Config.Labels.'com.docker.compose.project' -cne $project -or $c.Image -cne $imageId -or $c.State.Running) {
        throw "Compose workload identity changed or it is running ($receipt); left in place"
    }
    Assert-Engine
    Docker-Checked @('container', 'rm', $receipt) | Out-Null
}
function Stop-AcceptanceFixture($Entry, [string]$ContainerId, [string]$ExpectedImage) {
    try { Driver @('stop-idle', $Entry.record.id) | Out-Null; return } catch {
        # The test may have exercised both helpers before maintenance could
        # stop the fixture. The remaining keeper is not a provider process.
        # This fallback is for cleanup only, never for the Update assertion.
        if ($Case -cne 'EndToEnd') { throw }
        Assert-Engine
        $c = Assert-Container $ContainerId $Entry.record.id 'container' $ExpectedImage
        if ($c.Config.Labels.$testLabel -cne $nonce -or (Driver @('status', $Entry.record.id)).welcome.sessions -ne 0) { throw }
        $lines = (Docker-Checked @('top', $ContainerId, '-eo', 'pid,ppid,args')) -split "`n"
        if ($lines.Count -ne 5 -or $lines[0].Trim() -cnotmatch '^PID\s+PPID\s+COMMAND$') { throw }
        $processes = @{}
        foreach ($line in ($lines | Select-Object -Skip 1)) {
            if ($line.Trim() -cnotmatch '^(\d+)\s+(\d+)\s+(.+)$' -or $processes.ContainsKey($Matches[3])) { throw }
            $processes[$Matches[3]] = @{ pid = $Matches[1]; parent = $Matches[2] }
        }
        $init = $processes['/usr/bin/tini -- /usr/local/bin/entrypoint.sh']
        $anchor = $processes['/usr/bin/sleep infinity']
        $coreProcess = $processes["$root/luna/luna --core --data-dir $root/luna --log $root/luna/luna.log"]
        $keeper = $processes["luna-keeper --keep-ties --log $root/luna/luna.log"]
        if (!$init -or !$anchor -or !$coreProcess -or !$keeper -or $anchor.parent -cne $init.pid -or
            $coreProcess.parent -cne $init.pid -or $keeper.parent -cne $coreProcess.pid) { throw }
        Assert-Engine
        Docker-Checked @('container', 'stop', '-t', '5', $ContainerId) | Out-Null
        Record-Acceptance 'cleanupVerifiedKeeperOnly' $ContainerId
    }
}
try {
    if ($Case -in 'Image', 'Update', 'EndToEnd') {
        $registryContext = Join-Path $stage 'registry'
        New-Item -ItemType Directory -Path $registryContext | Out-Null
        # A wrapper keeps the pinned base in BuildKit and gives the only
        # loaded registry image a unique tag and ownership label.
        Set-Content -LiteralPath (Join-Path $registryContext 'Dockerfile') -Value (
            'FROM registry:3.1.4@sha256:d7dbad838027a9f30bac9bf39cb9be62e47b2a90173fd103e81235bc63861309')
        $registryTag = "env-image-fixture:$registryName"
        $registryImage = Use-BuildLock {
            Docker-Checked @('build', '--quiet', '--platform', 'linux/amd64', '--provenance=false', '--sbom=false',
                '--label', "$testLabel=$nonce", '--tag', $registryTag, $registryContext) 360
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
            Docker-Checked @('buildx', 'build', '--quiet', '--platform', 'linux/amd64', '--provenance=false', '--sbom=false',
                '--load', '--metadata-file', $metadata, '--label', "$testLabel=$nonce", '--tag', $fixtureTag,
                (Join-Path $RepoRoot 'docker/env-luna')) 360 | Out-Host
        }
        $imageId = Docker-Checked @('image', 'inspect', '--format', '{{.Id}}', $fixtureTag)
        Assert-EnvImageDigest $imageId
        $digest = Get-EnvImageDigest $metadata
        $pushed = Docker-Checked @('image', 'push', $fixtureTag) 120
        if ($pushed -cnotmatch "(?m)digest: $digest size:") { throw 'The loopback registry stored a different platform manifest' }
        $fixture = Join-Path $assetDir 'image-fixture.json'
        $key = Join-Path $assetDir 'image-fixture-key.txt'
        if ($Case -in 'Update', 'EndToEnd') {
            $metadata2 = Join-Path $stage 'update-build.json'
            $updateTag = "$address/env-luna:update-$nonce$suffix"
            Use-BuildLock {
                Docker-Checked @('buildx', 'build', '--quiet', '--platform', 'linux/amd64', '--provenance=false', '--sbom=false',
                    '--load', '--metadata-file', $metadata2, '--label', "$testLabel=$nonce", '--label', 'io.github.nrubinmosin.luna.fixture-version=2',
                    '--tag', $updateTag, (Join-Path $RepoRoot 'docker/env-luna')) 360 | Out-Host
            }
            $updateImageId = Docker-Checked @('image', 'inspect', '--format', '{{.Id}}', $updateTag)
            Assert-EnvImageDigest $updateImageId
            $updateDigest = Get-EnvImageDigest $metadata2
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
            $original = Driver @('signed-update-fixture', $digest, 'env-v1')
            $next = Driver @('signed-update-fixture', $updateDigest, 'env-v2')
            if ($original.key -cne $next.key) { throw 'The signed test fixtures do not use the same test key' }
            $original.envelope | ConvertTo-Json -Compress | Set-Content -LiteralPath $fixture -Encoding utf8NoBOM
            $next.envelope | ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $assetDir 'update-fixture.json') -Encoding utf8NoBOM
            [IO.File]::WriteAllText($key, $original.key)
            [IO.File]::WriteAllText((Join-Path $assetDir 'update-version.txt'), 'env-v2')
            if ($Case -ceq 'Update') { $null = Driver @('create-signed', $name, '1', $port) }
            Invoke-Switch
            return
        }
        Docker-Checked @('image', 'rm', $imageId) | Out-Null
        & "$PSScriptRoot/env-image-manifest.ps1" -Tag env-v1 -Digest $digest -MinLuna '0.1.0' -Out $fixture -Throwaway -FixturePublicKey $key -OpenSsl $OpenSsl
        $record = Driver @('create-signed', $name, '1', $port)
        $reference = "$address/env-luna@$digest"
        $c = Assert-Container $record.containerId $record.id 'container'
        if ($c.Config.Image -cne $reference -or $record.imageDigest -cne $digest -or $record.imageVersion -ne 1 -or
            (Driver @('status', $record.id)).welcome.sessions -ne 0) { throw 'Creation did not use the signed digest' }

        $bad = 'sha256:' + '0' * 64
        & "$PSScriptRoot/env-image-manifest.ps1" -Tag env-v2 -Digest $bad -MinLuna '0.1.0' -Out $fixture -Throwaway -FixturePublicKey $key -OpenSsl $OpenSsl
        Driver @('create-signed', $collision, '2', $port) -Refused "could not pull the authenticated environment image $address/env-luna@$bad" | Out-Null
        if ((Docker-Checked @('volume', 'ls', '-q', '--filter', "name=^$foreign$")) -or
            (Docker-Checked @('container', 'ls', '-aq', '--filter', "name=^/$foreign$"))) {
            throw 'The wrong digest left a provisioned resource'
        }
        Write-Host "Signed image creation used $reference and refused a wrong digest (evidence in $stage)"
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
        Invoke-Switch
        return
    }

    if (Docker-Checked @('volume', 'ls', '-q', '--filter', "name=^${foreign}$")) { throw "Foreign test volume name in use: $foreign" }
    Docker-Checked @('volume', 'create', '--label', "$testLabel=$nonce", $foreign) | Out-Null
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
        '-ec', 'test ! -e /fixture/home; mkdir -m 700 /fixture/work; printf %s "$1" > /fixture/work/provision-sentinel; chown -R 1000:1000 /fixture/work',
        'sh', $nonce)
    if ($partialId -cnotmatch '^[0-9a-f]{64}$') { throw 'Invalid partial fixture holder ID' }
    Assert-Engine
    $v = Docker-Checked @('volume', 'inspect', '--format', '{{json .}}', $volume) | ConvertFrom-Json
    if ($v.CreatedAt -cne $pending.volume_created -or $v.Labels.$owner -cne $pending.record.id) {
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
    $beforeRetryHash = Docker-Checked @('exec', '-u', 'agent', $createdId, '/usr/bin/sha256sum', "$root/luna/luna")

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
        (Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/work/provision-sentinel")) -cne $nonce -or
        (Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/sha256sum', "$root/luna/luna")) -cne $beforeRetryHash) {
        throw 'Retry did not keep one container, the partially seeded data, and the installed executable'
    }
    $container = Assert-Container $id $record.id 'container'
    if ($container.Config.Env -cnotcontains "LUNA_DOCKER_ENVIRONMENT=$($record.id)" -or
        $container.Config.Env -cnotcontains "LUNA_ENVIRONMENT_VOLUME=$root" -or
        $container.Config.Env -cnotcontains 'LUNA_FAKE_CLI=1') {
        throw 'The container does not carry its environment ID, volume root, and fixture offline mode'
    }
    if ($container.Mounts.Count -ne 2 -or -not ($container.Mounts | Where-Object { $_.Name -ceq $volume -and $_.Source -ceq $root -and $_.Destination -ceq $root }) -or
        -not ($container.Mounts | Where-Object { $_.Type -ceq 'bind' -and $_.Destination -ceq '/var/run/docker.sock' })) {
        throw 'Unexpected environment mount list'
    }
    if ((Driver @('status', $record.id)).welcome.sessions -ne 0) { throw 'The test guest unexpectedly has active sessions' }

    $checkGuest = @(
        'test "$(id -u)" = 1000; test "$(id -g)" = 1000; case " $(id -G) " in *" 0 "*) ;; *) exit 1 ;; esac',
        'grep -Eq "^CapEff:[[:space:]]+0+$" /proc/self/status; grep -Eq "^NoNewPrivs:[[:space:]]+1$" /proc/self/status',
        'test -S /var/run/docker.sock; docker version --format "{{.Server.Version}}"; docker compose version',
        'for dir in "$HOME" "$PWD" "${HOME%/home}/luna/accounts" "${HOME%/home}/luna/library"; do test "$(stat -c "%a:%u:%g" "$dir")" = 700:1000:1000; done',
        'ldd "${HOME%/home}/luna/luna" | grep "libgtk-3.so"',
        'set -- "${HOME%/home}"/luna/core/core-*.sock; test "$#" = 1 && test -S "$1" && test "${#1}" = 107'
    ) -join "`n"
    Docker-Checked @('exec', '-u', 'agent', $id, '/bin/sh', '-ec', $checkGuest) | Out-Host
    Docker-Checked @('exec', '-u', 'agent', $id, "$root/luna/luna", '--environment-provision-test',
        "$root/luna/guard.json", 'guest-guard', $imageId) | Out-Null
    $guard = Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/luna/guard.json") | ConvertFrom-Json
    if ($guard.environment -cne $record.id -or $guard.work -cne "$root/work" -or $guard.ownWork -cne 'pass' -or
        $guard.outside -cne 'ask') {
        throw 'The guard did not use the provisioned ID and workspace or classified a bind incorrectly'
    }
    Write-Host 'Provisioned guard: own-work bind passed, outside bind asked (classification only)'
    $wrongVolume = Docker-Checked @('exec', '-u', 'agent', '-e', "LUNA_ENVIRONMENT_VOLUME=$root/work", $id,
        "$root/luna/luna", '--environment-provision-test', "$root/luna/wrong-volume.json", 'guest-accounts') -AllowFailure
    $refusal = Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/luna/wrong-volume.json") | ConvertFrom-Json
    if ($wrongVolume.Code -ne 1 -or $refusal.error -cnotlike '*Luna data directly inside it*') {
        throw 'The guest core reader did not reject an inconsistent volume marker'
    }
    Docker-Checked @('exec', '-u', 'agent', $id, "$root/luna/luna", '--environment-provision-test', "$root/luna/provision.json", 'guest-accounts') | Out-Null
    $accounts = Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/luna/provision.json") | ConvertFrom-Json
    if ($accounts.root -cne "$root/luna/accounts" -or $accounts.accounts.Count -ne 2 -or
        ($accounts.accounts | Where-Object { $_.path -cnotlike "$root/luna/accounts/*/provision-test" })) {
        throw 'Guest accounts were not created inside the volume'
    }

    $wrongHash = '0' * 64
    $failed = Docker-Checked @('exec', '-i', '-u', 'agent', $id, '/usr/local/bin/install-core.sh', $wrongHash) -AllowFailure
    if (-not $failed.Code) { throw 'A copy with the wrong hash was accepted' }
    $actual = Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/sha256sum', "$root/luna/luna")
    if (($actual -split ' ')[0] -ine (Get-FileHash -LiteralPath $core).Hash) { throw 'A failed copy changed the installed executable' }
    Assert-Engine
    $null = Assert-Container $id $record.id 'container'
    if ((Driver @('status', $record.id)).welcome.sessions -ne 0) { throw 'The test guest has active sessions' }
    Docker-Checked @('container', 'stop', '-t', '3', $id) | Out-Null
    $after = Driver @('start', $record.id)
    if ($after.record.containerId -cne $id -or $after.welcome.sessions -ne 0) { throw 'The environment did not restart as itself' }
    if ((Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/work/provision-sentinel")) -cne $nonce) {
        throw 'Volume content did not survive the second start'
    }
    Docker-Checked @('exec', '-u', 'agent', $id, '/bin/sh', '-ec', $checkGuest) | Out-Host
    Write-Host "Provision passed for $name using $id (evidence in $stage)"
} finally {
    # Never remove by name. Docker has no immutable volume ID and no
    # compare-and-delete, so even these disposable named volumes stay.
    try {
        Assert-Engine
        if ($Case -ceq 'EndToEnd') {
            try { Remove-AcceptanceWorkload } catch { $cleanup.Add("Compose $($evidence.composeProject): $_") }
        }
        if ($partialId -cmatch '^[0-9a-f]{64}$') {
            try {
                $c = Docker-Checked @('container', 'inspect', '--format', '{{json .}}', $partialId) | ConvertFrom-Json
                if ($c.Id -cne $partialId -or $c.Name -cne "/$fixtureName" -or $c.Config.Labels.$testLabel -cne $nonce -or
                    $c.Image -cne $imageId) { throw 'Partial fixture ownership changed' }
                Docker-Checked @('container', 'rm', '-f', $partialId) | Out-Null
            } catch { $cleanup.Add("${fixtureName}: $_") }
        }
        if (Test-Path -LiteralPath $registry) {
            $entry = Checkpoint
            $managementName = if ($entry.Contains('slot')) { "luna-env-$($entry.slot)$suffix" } else { $volume }
            $renamingId = $null
            $items = @(
                @{ Name = $managementName; Role = 'container'; Id = $entry.record.containerId; Published = $true; Image = $entry.image_id },
                @{ Name = "luna-seed-$($entry.record.id)$suffix"; Role = 'seed'; Id = $entry.seed_id; Published = $false; Image = $imageId }
            )
            if ($entry.Contains('update')) {
                $candidateName = "luna-env-$($entry.update.nonce)$suffix"
                if ($entry.update.phase -ceq 'Renaming' -and $entry.update.candidate -cmatch '^[0-9a-f]{64}$') {
                    $renamingId = $entry.update.candidate
                }
                $items += @{ Name = $candidateName; Role = 'container'; Id = $entry.update.candidate;
                    Published = $false; Image = $entry.update.image_id }
            }
            foreach ($item in $items) {
                try {
                    $renamingCandidate = $renamingId -and !$item.Published -and $item.Id -ceq $renamingId
                    $filter = if ($renamingCandidate) { "id=$renamingId" } else { "name=^/$($item.Name)$" }
                    $seen = Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', $filter)
                    if (-not $seen) { continue }
                    # The canonical name can now point at the candidate. It
                    # is checked separately against its own receipt and image.
                    if ($item.Published -and $item.Name -ceq $volume -and $renamingId -and $seen -ceq $renamingId) { continue }
                    Assert-RemovalReceipt $item.Id $seen
                    $c = Assert-Container $item.Id $entry.record.id $item.Role $item.Image
                    if ($c.Name -cne "/$($item.Name)" -and !($renamingCandidate -and $c.Name -ceq "/$volume")) {
                        throw 'Container name changed'
                    }
                    if ($Case -in 'EndToEnd', 'ProviderProbe' -and $c.State.Running) {
                        if (-not $item.Published -or !$entry.ready -or (Driver @('status', $entry.record.id)).welcome.sessions -ne 0) {
                            throw 'Fixture left running because idle state was not proved'
                        }
                        Stop-AcceptanceFixture $entry $item.Id $item.Image
                        if ((Assert-Container $item.Id $entry.record.id $item.Role $item.Image).State.Running) {
                            throw 'Fixture did not stop through idle maintenance'
                        }
                    } elseif ($item.Role -ceq 'container' -and $entry.ready -and $c.State.Running) {
                        if (-not $item.Published -or (Driver @('status', $entry.record.id)).welcome.sessions -ne 0) {
                            throw "Fixture container $($item.Id) was left running: active sessions or idle state not proved"
                        }
                    }
                    Assert-Engine
                    $remove = @('container', 'rm')
                    if ($Case -notin 'EndToEnd', 'ProviderProbe') { $remove += '-f' }
                    Docker-Checked ($remove + $item.Id) | Out-Null
                } catch { $cleanup.Add("$($item.Name) ($($item.Id)): $_") }
            }
        }
        foreach ($candidate in $volume, $foreign) {
            if (Docker-Checked @('volume', 'ls', '-q', '--filter', "name=^${candidate}$")) {
                $retainedVolumes.Add($candidate)
                Write-Warning "Named volume left in place (Docker has no ID-conditional removal): $candidate"
            }
        }
        foreach ($fixtureImage in $imageId, $updateImageId) {
            try {
                if ($fixtureImage -cmatch '^sha256:[0-9a-f]{64}$') {
                    $observed = Docker-Checked @('image', 'inspect', '--format', '{{json .}}', $fixtureImage) -AllowFailure
                    if (!$observed.Code) {
                        $im = $observed.Out | ConvertFrom-Json
                        if ($im.Id -cne $fixtureImage -or $im.Config.Labels.$testLabel -cne $nonce) { throw 'Image ownership changed' }
                        Assert-Engine
                        Docker-Checked @('image', 'rm', '--no-prune', $fixtureImage) | Out-Null
                    }
                } elseif (-not (Docker-Checked @('image', 'inspect', $image) -AllowFailure).Code) {
                    throw 'No image ID was recorded; image left in place'
                }
            } catch { $cleanup.Add("${fixtureImage}: $_") }
        }
        if ($registryContainer -cmatch '^[0-9a-f]{64}$') {
            try {
                $c = Docker-Checked @('container', 'inspect', '--format', '{{json .}}', $registryContainer) | ConvertFrom-Json
                if ($c.Id -cne $registryContainer -or $c.Name -cne "/$registryName" -or $c.Config.Labels.$testLabel -cne $nonce -or
                    $c.Image -cne $registryImage) { throw 'Registry fixture identity changed' }
                if ($Case -ceq 'EndToEnd') {
                    foreach ($mount in $c.Mounts | Where-Object Type -ceq 'volume') { $retainedVolumes.Add($mount.Name) }
                }
                Assert-Engine
                $remove = if ($Case -in 'Update', 'EndToEnd') { '-f' } else { '-fv' }
                Docker-Checked @('container', 'rm', $remove, $registryContainer) | Out-Null
            } catch { $cleanup.Add("${registryName}: $_") }
        }
        if ($registryImage -cmatch '^sha256:[0-9a-f]{64}$') {
            try {
                $im = Docker-Checked @('image', 'inspect', '--format', '{{json .}}', $registryImage) | ConvertFrom-Json
                if ($im.Id -cne $registryImage -or $im.Config.Labels.$testLabel -cne $nonce) { throw 'Registry image identity changed' }
                Assert-Engine
                Docker-Checked @('image', 'rm', '--no-prune', $registryImage) | Out-Null
            } catch { $cleanup.Add("${registryImage}: $_") }
        }
    } catch { $cleanup.Add("engine: $_") }
    if ($Case -in 'EndToEnd', 'ProviderProbe') {
        Record-Acceptance 'cleanup' @{ failures = @($cleanup | ForEach-Object { "$_".Substring(0, [Math]::Min("$_".Length, 360)) }); retainedVolumes = @($retainedVolumes) }
        Write-Host "Acceptance evidence: $stage/acceptance.json ($($evidence.backend), $($evidence.kernel))"
    }
    if ($cleanup.Count) { throw "$Case cleanup was incomplete: $($cleanup -join '; ')" }
}
