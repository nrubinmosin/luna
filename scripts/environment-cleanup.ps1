# Dot-sourced by environment-tests.ps1 with the run's staged paths and receipts.
function Native-FixtureCores {
    Get-CimInstance Win32_Process -Filter "Name = 'rm-luna-test-core.exe'" | Where-Object {
        $_.ExecutablePath -and $_.ExecutablePath.StartsWith("$stage\core\", [StringComparison]::OrdinalIgnoreCase)
    }
}

# With the window and whatever else runs from the run's folder.
function Native-FixtureProcesses {
    Get-CimInstance Win32_Process -Filter "Name LIKE 'rm-luna-test%'" | Where-Object {
        $_.ExecutablePath -and $_.ExecutablePath.StartsWith("$stage\", [StringComparison]::OrdinalIgnoreCase)
    }
}

function Stop-NativeFixture {
    $stop = Driver @('stop-native-idle')
    if ($stop.stopped -cne $true -or @(Native-FixtureCores).Count) {
        throw 'No verified idle stop of the staged native core'
    }
}

# The core watches its environments on its own beat, and right after one
# failed it cannot say that nothing runs there. That refusal is asked again
# for a while; any other answer (a live session, another build) stands.
function Stop-NativeFixtureWithin([int]$Seconds = 60, [int]$PauseMilliseconds = 2000) {
    $wait = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        try { return Stop-NativeFixture } catch {
            if ("$_" -cnotlike '*refused the idle stop*' -or $wait.Elapsed.TotalSeconds -ge $Seconds) { throw }
        }
        Start-Sleep -Milliseconds $PauseMilliseconds
    }
}

# For a run that did not end well: its core cannot prove itself idle with a
# fake CLI still in it. Ends what runs from this run's own folder, by
# pid. Each process is held open while its path is looked at again, so a pid
# that Windows gave to another program meanwhile is never ended.
function Stop-FailedNativeFixture([int]$Seconds = 15) {
    $wait = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        $left = @(Native-FixtureProcesses)
        if (!$left.Count) { return }
        if ($wait.Elapsed.TotalSeconds -ge $Seconds) { throw "still running: $($left.ProcessId -join ', ')" }
        foreach ($found in $left) {
            try { $p = [Diagnostics.Process]::GetProcessById($found.ProcessId) } catch { continue }
            try {
                $null = $p.SafeHandle
                if ($p.MainModule.FileName.StartsWith("$stage\", [StringComparison]::OrdinalIgnoreCase)) { $p.Kill() }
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

# What the guests of a failed run logged, which goes with their volumes: the end
# of Luna's own log there and of what the containers printed. A stopped
# container gives both too. What cannot be had is said and ends nothing.
function Save-GuestLogs([int]$Limit = 4MB) {
    Set-StrictMode -Off # A field that is absent is an empty one here.
    try { $entries = @((Read-Shared $registry | ConvertFrom-Json -AsHashtable).entries) } catch { return }
    foreach ($e in $entries) {
        $guests = @($e.record.containerId, $e.update?.candidate | Where-Object { $_ })
        foreach ($id in $guests + @($e.sidecar?.process?.id | Where-Object { $_ })) {
            $kept = Join-Path $stage "guest-$($id.Substring(0, 12))"
            try {
                $said = Docker-Checked @('container', 'logs', '--timestamps', '--tail', '400', $id) 20 -AllowFailure
                [IO.File]::WriteAllText("$kept-container.log", "$($said.Out)`n$($said.Err)")
                if ($id -cnotin $guests) { continue }
                Docker-Checked @('container', 'cp', "${id}:/home/agent/.luna/luna.log", "$kept-luna.log") 30 | Out-Null
                $size = (Get-Item -LiteralPath "$kept-luna.log").Length
                if ($size -gt $Limit) {
                    $bytes = [IO.File]::ReadAllBytes("$kept-luna.log")
                    [IO.File]::WriteAllBytes("$kept-luna.log", $bytes[($size - $Limit)..($size - 1)])
                }
            } catch { Write-Warning "The log of container $id was not saved: $_" }
        }
    }
}

function Stop-ProbeGuest {
    if (!(Test-Path -LiteralPath $registry)) { return }
    $entry = Checkpoint
    $id = $entry.record.containerId
    if (!$id -or !(Assert-Container $id $entry.record.id 'container' $entry.image_id).State.Running) { return }
    if ((Driver @('status', $entry.record.id)).welcome.sessions -ne 0) { throw 'It has active sessions' }
    Driver @('stop-idle', $entry.record.id) | Out-Null
    if ((Assert-Container $id $entry.record.id 'container' $entry.image_id).State.Running) { throw 'It did not stop through idle maintenance' }
}

function Invoke-FixtureCleanup {
    # Real accounts may be signed in there: only a guest that proves itself
    # idle is stopped, and only then does anything of the run go.
    $idle = $false
    if ($Case -ceq 'ProviderProbe') {
        try { Stop-ProbeGuest; $idle = $true } catch { $cleanup.Add("The probe's guest was left as it is: $_") }
    }
    $left = @(Clear-Run $stage -Apply -Idle:$idle)
    foreach ($line in $left) { Write-Warning $line }
    if ($left) {
        # This process may live on in a terminal: the next run may look again.
        $runLedger.ended = $true
        Save-RunLedger $stage $runLedger
    }
    if ($Case -in 'EndToEnd', 'ProviderProbe') {
        Record-Acceptance 'cleanup' @{
            failures = @($cleanup | ForEach-Object { "$_".Substring(0, [Math]::Min("$_".Length, 360)) })
            left = $left
        }
        Write-Host "Acceptance: $($evidence.assertions.Count) results on $($evidence.backend), $($evidence.kernel)"
    }
    # The probe's volumes stay on purpose.
    foreach ($line in $left) { if (!$idle -or $line -cnotlike "*left: $SignedInHold*") { $cleanup.Add($line) } }
    if ($cleanup.Count) { throw "$Case cleanup was incomplete: $($cleanup -join '; ')" }
}
