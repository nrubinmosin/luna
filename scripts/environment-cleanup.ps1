# Dot-sourced by environment-tests.ps1 with the run's staged paths and receipts.
function Native-FixtureCores {
    Get-CimInstance Win32_Process -Filter "Name = 'rm-luna-test-core.exe'" | Where-Object {
        $_.ExecutablePath -and $_.ExecutablePath.StartsWith("$stage\core\", [StringComparison]::OrdinalIgnoreCase)
    }
}

function Stop-NativeFixture {
    $stop = Driver @('stop-native-idle')
    if ($stop.stopped -cne $true -or @(Native-FixtureCores).Count) {
        throw 'No verified idle stop of the staged native core'
    }
}

# For a run that did not end well: its core cannot prove itself idle with a
# fake CLI still in it. Ends what runs from this run's own core folder, by
# pid. Each process is held open while its path is looked at again, so a pid
# that Windows gave to another program meanwhile is never ended.
function Stop-FailedNativeFixture([int]$Seconds = 15) {
    $wait = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        $left = @(Native-FixtureCores)
        if (!$left.Count) { return }
        if ($wait.Elapsed.TotalSeconds -ge $Seconds) { throw "still running: $($left.ProcessId -join ', ')" }
        foreach ($found in $left) {
            try { $p = [Diagnostics.Process]::GetProcessById($found.ProcessId) } catch { continue }
            try {
                $null = $p.SafeHandle
                if ($p.MainModule.FileName.StartsWith("$stage\core\", [StringComparison]::OrdinalIgnoreCase)) { $p.Kill() }
            } catch {
                # It ended by itself, or the next look says it did not.
            } finally { $p.Dispose() }
        }
        Start-Sleep -Milliseconds 200
    }
}

# The core outlives the window and has every handle the window could hand on.
# With this script's own output among them, whoever reads that output waits
# for as long as the core runs. So the window gets pipes of its own, and the
# script's three handles stay behind. What it says on stderr, all there is of
# a failure before its log starts, is said again on the script's.
function Start-WithoutOurOutput([Diagnostics.ProcessStartInfo]$Start) {
    if (!('LunaTest.StdHandles' -as [type])) {
        Add-Type -Namespace LunaTest -Name StdHandles -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern IntPtr GetStdHandle(int which);
[DllImport("kernel32.dll")] public static extern bool GetHandleInformation(IntPtr handle, out uint flags);
[DllImport("kernel32.dll")] public static extern bool SetHandleInformation(IntPtr handle, uint mask, uint flags);
public static void PassErrors(System.Diagnostics.Process p) { p.ErrorDataReceived += (_, e) => { if (e.Data != null) Console.Error.WriteLine(e.Data); }; }
'@
    }
    $inherited = @(foreach ($which in -10, -11, -12) {
            $handle = [LunaTest.StdHandles]::GetStdHandle($which)
            $flags = [uint32]0
            if ([LunaTest.StdHandles]::GetHandleInformation($handle, [ref]$flags) -and ($flags -band 1)) { $handle }
        })
    $Start.RedirectStandardInput = $Start.RedirectStandardOutput = $Start.RedirectStandardError = $true
    try {
        foreach ($handle in $inherited) { $null = [LunaTest.StdHandles]::SetHandleInformation($handle, 1, 0) }
        $p = [Diagnostics.Process]::Start($Start)
    } finally {
        foreach ($handle in $inherited) { $null = [LunaTest.StdHandles]::SetHandleInformation($handle, 1, 1) }
    }
    $p.StandardInput.Close()
    $p.BeginOutputReadLine()
    [LunaTest.StdHandles]::PassErrors($p)
    $p.BeginErrorReadLine()
    $p
}

function Remove-FixtureImage([string]$Id, [string]$Tag) {
    Assert-Engine
    if ($Id -cnotmatch '^sha256:[0-9a-f]{64}$') {
        if ($Tag -and (Docker-Checked @('image', 'ls', '-aq', '--no-trunc', '--filter', "reference=$Tag"))) {
            $retainedImages.Add($Tag)
            throw 'No immutable image ID was recorded; tag retained'
        }
        return
    }
    $observed = Docker-Checked @('image', 'inspect', '--format', '{{json .}}', $Id) -AllowFailure
    if ($observed.Code) {
        if ($observed.Err -match 'No such (image|object):') { return }
        throw "Could not inspect fixture image: $($observed.Err)"
    }
    $im = $observed.Out | ConvertFrom-Json
    if ($im.Id -cne $Id -or $im.Config.Labels.$testLabel -cne $nonce) { throw 'Image ownership changed' }
    Assert-Engine
    Docker-Checked @('image', 'rm', '--no-prune', $Id) | Out-Null
}

function Remove-FixtureSidecar($Entry) {
    if (!$Entry.Contains('sidecar') -or !$Entry.sidecar) { return }
    $seen = ''
    $envId = $Entry.record.id
    if ($envId -cnotmatch '^[0-9a-f]{32}$') { throw 'Invalid fixture environment ID' }
    $base = "luna-env-$envId"
    $proxyName = "$base-proxy$suffix"
    $bridgeName = "$base-bridge$suffix"
    try {
        Assert-Engine
        $seen = Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', "name=^/$proxyName$")
        if ($seen) {
            $p = $Entry.sidecar.process
            Assert-RemovalReceipt $p.id $seen
            $role = if ($p.installer) { 'install' } else { 'proxy' }
            $c = Assert-Container $p.id $envId $role $p.image
            if ($c.Name -cne "/$proxyName") { throw 'Sidecar name changed' }
            Assert-Engine
            Docker-Checked @('container', 'rm', '-f', $p.id) | Out-Null
        }
    } catch { $cleanup.Add("$proxyName ($seen): $_") }
    $seen = ''
    try {
        Assert-Engine
        $seen = Docker-Checked @('network', 'ls', '-q', '--no-trunc', '--filter', "name=^$bridgeName$")
        if ($seen) {
            Assert-RemovalReceipt $Entry.sidecar.network $seen
            $bridge = Docker-Checked @('network', 'inspect', '--format', '{{json .}}', $seen) | ConvertFrom-Json
            if ($bridge.Id -cne $seen -or $bridge.Name -cne $bridgeName -or $bridge.Driver -cne 'bridge' -or
                $bridge.Labels.$owner -cne $envId -or $bridge.Labels.$flavor -cne 'test' -or
                $bridge.Labels.$roleLabel -cne 'bridge') { throw 'Bridge ownership changed' }
            Assert-Engine
            Docker-Checked @('network', 'rm', $seen) | Out-Null
        }
    } catch { $cleanup.Add("$bridgeName ($seen): $_") }
    foreach ($role in 'bin', 'state', 'socket') {
        $n = "$base-$role$suffix"
        try {
            Assert-Engine
            if (Docker-Checked @('volume', 'ls', '-q', '--filter', "name=^$n$")) {
                $retainedVolumes.Add($n)
                Write-Warning "Private fixture volume retained for inspection: $n"
            }
        } catch { $cleanup.Add("Volume ${n}: $_") }
    }
}

function Remove-ManagementFixtures {
    if (!(Test-Path -LiteralPath $registry)) { return }
    if ($Case -in 'Update', 'EndToEnd' -and $evidence.Contains('assertions') -and $evidence.assertions['confirmedRemoval']) { return }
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
                Driver @('stop-idle', $entry.record.id) | Out-Null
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
    Remove-FixtureSidecar $entry
}

function Invoke-FixtureCleanup {
    # Never remove by name. Docker has no immutable volume ID and no
    # compare-and-delete, so even these disposable named volumes stay.
    try {
        Assert-Engine
        if ($Case -ceq 'EndToEnd' -and $evidence.Contains('composeProject')) {
            try { Remove-AcceptanceWorkload } catch { $cleanup.Add("Compose $($evidence.composeProject): $_") }
        }
        if ($partialId -cmatch '^[0-9a-f]{64}$') {
            try {
                $c = Docker-Checked @('container', 'inspect', '--format', '{{json .}}', $partialId) | ConvertFrom-Json
                if ($c.Id -cne $partialId -or $c.Name -cne "/$fixtureName" -or $c.Config.Labels.$testLabel -cne $nonce -or
                    $c.Image -cne $imageId) { throw 'Partial fixture ownership changed' }
                Assert-Engine
                Docker-Checked @('container', 'rm', '-f', $partialId) | Out-Null
            } catch { $cleanup.Add("${fixtureName}: $_") }
        }
        try { Remove-ManagementFixtures } catch {
            $cleanup.Add("Management checkpoint under ${stage}: $_ (unverified containers retained)")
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
        $inventory = @($volume, $foreign)
        if ($Sidecar) { $inventory += $workVolume }
        foreach ($candidate in $inventory) {
            try {
                Assert-Engine
                if (Docker-Checked @('volume', 'ls', '-q', '--filter', "name=^${candidate}$")) {
                    $retainedVolumes.Add($candidate)
                    Write-Warning "Named volume left in place (Docker has no ID-conditional removal): $candidate"
                }
            } catch { $cleanup.Add("Volume ${candidate}: $_") }
        }
        foreach ($item in @(@{ Id = $imageId; Tag = ($fixtureTag ?? $image) }, @{ Id = $updateImageId; Tag = $updateTag },
                @{ Id = $registryImage; Tag = $registryTag })) {
            try { Remove-FixtureImage $item.Id $item.Tag } catch {
                $resource = if ($item.Id -cmatch '^sha256:[0-9a-f]{64}$') { $item.Id } else { $item.Tag }
                $cleanup.Add("Image ${resource}: $_")
            }
        }
    } catch { $cleanup.Add("engine: $_") }
    if ($Case -in 'EndToEnd', 'ProviderProbe') {
        Record-Acceptance 'cleanup' @{
            failures = @($cleanup | ForEach-Object { "$_".Substring(0, [Math]::Min("$_".Length, 360)) })
            retainedVolumes = @($retainedVolumes); retainedImages = @($retainedImages)
        }
        Write-Host "Acceptance evidence: $stage/acceptance.json ($($evidence.backend), $($evidence.kernel))"
    }
    if ($cleanup.Count) { throw "$Case cleanup was incomplete: $($cleanup -join '; ')" }
}
