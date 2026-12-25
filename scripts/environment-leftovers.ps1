# Dot-sourced by environment-tests.ps1: how what a run of it made is found and
# removed, at the run's own end and, for a run that was killed, at the next
# one's start or by -Clean. Needs environment-cleanup.ps1, Docker-Checked and
# Assert-Engine; $engine is the engine they check. Docker-Checked reads the
# running script's own $stage, so nothing here may be named that.
#
# A run writes a ledger before it makes anything, and the IDs of its
# environments as Luna gives them. Its things are found by the labels its
# random ID is in and by Luna's registry in its folder. Each is proved again
# right before its removal, and never goes without the test build's marker:
# the volumes of the Luna in use carry the same owner label and could be named
# by a registry that is wrong.
#
# A label on an image is on every container and image made from it, so on a
# container or an image it finds a thing and does not prove whose it is.
$LeftoverSuffix = '-luna-test'
$LeftoverLabels = @{
    Run = 'io.github.nrubinmosin.luna.provision-test'
    Compose = 'luna.test.compose-run'
    Workload = 'luna.test.run'
    Owner = 'io.github.nrubinmosin.luna.environment'
    Flavor = 'io.github.nrubinmosin.luna.flavor'
    Role = 'io.github.nrubinmosin.luna.role'
    Creation = 'io.github.nrubinmosin.luna.creation'
}
# The spellings of -Case, which PowerShell takes in any case.
$LeftoverCases = 'Provision', 'Image', 'Switch', 'Update', 'EndToEnd', 'ProviderProbe'
$LeftoverHost = 'npipe:////./pipe/dockerDesktopLinuxEngine'
$SignedInHold = 'it may hold live sign-ins; end its chats and delete its accounts first'

function Resolve-RunCase([string]$Name) {
    $known = $LeftoverCases | Where-Object { $_ -eq $Name }
    if (!$known) { throw "No such case: $Name" }
    $known
}

# The docker CLI itself, for -Clean, which has no staged test build to run it
# under. A Docker that stalls is ended with what it started.
function Invoke-DockerWithin([string[]]$Arguments, [int]$Seconds, [string]$Program = 'docker') {
    $start = [Diagnostics.ProcessStartInfo]::new($Program)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $start.RedirectStandardOutput = $start.RedirectStandardError = $true
    foreach ($arg in $Arguments) { $start.ArgumentList.Add($arg) }
    $p = [Diagnostics.Process]::Start($start)
    try {
        $out = $p.StandardOutput.ReadToEndAsync()
        $err = $p.StandardError.ReadToEndAsync()
        if (!$p.WaitForExit($Seconds * 1000) -or ![Threading.Tasks.Task]::WaitAll(@($out, $err), 5000)) {
            throw "Docker did not answer within $Seconds s"
        }
        @{ Code = $p.ExitCode; Out = $out.Result.TrimEnd(); Err = $err.Result.TrimEnd() }
    } finally {
        if (!$p.HasExited) { $p.Kill($true) }
        $p.Dispose()
    }
}

# A command to paste into PowerShell, for the same engine.
function Format-DockerCommand([string[]]$Arguments) {
    'docker ' + ((@('--host', $LeftoverHost) + $Arguments | ForEach-Object {
                if ($_ -cmatch '^[\w./:=@+-]+$') { $_ } else { "'$($_.Replace("'", "''"))'" }
            }) -join ' ')
}

function Get-RunLedgerPath([string]$Folder) { Join-Path $Folder 'run-ledger.json' }

# For a file that a running Luna or test replaces, which a plain read blocks.
function Open-Shared([string]$Path) { [IO.StreamReader]::new([IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite, Delete')) }
function Read-Shared([string]$Path) {
    $reader = Open-Shared $Path
    try { $reader.ReadToEnd() } finally { $reader.Dispose() }
}

function Save-RunLedger([string]$Folder, $Ledger) {
    # Whole or not at all: a run can be killed at any moment.
    $path = Get-RunLedgerPath $Folder
    $Ledger | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$path.new" -Encoding utf8NoBOM
    # A move over a file is refused while anybody has it open, however shared.
    if (Test-Path -LiteralPath $path) { [IO.File]::Replace("$path.new", $path, [NullString]::Value) } else { [IO.File]::Move("$path.new", $path) }
}

function New-RunLedger([string]$Folder, [string]$Run, [string]$Engine, [string]$RunCase) {
    $ledger = [ordered]@{
        version = 1; folder = [IO.Path]::GetFullPath($Folder); run = $Run; engine = $Engine; case = $RunCase; ended = $false
        pid = $PID; started = (Get-Process -Id $PID).StartTime.ToUniversalTime().Ticks; volumes = @(); environments = @(); published = @()
    }
    Save-RunLedger $Folder $ledger
    $ledger
}

# A volume the script itself makes, stamped and written down as Luna does with
# an environment's.
function New-RunVolume([string]$Folder, $Ledger, [string]$Volume) {
    $stamp = [guid]::NewGuid().ToString('n')
    Docker-Checked @('volume', 'create', '--label', "$($LeftoverLabels.Run)=$($Ledger.run)", '--label', "$($LeftoverLabels.Flavor)=test",
        '--label', "$($LeftoverLabels.Creation)=$stamp", $Volume) | Out-Null
    # The whole of it: a lone timestamp comes back from Docker-Checked's own
    # JSON as a DateTime, printed in no fixed form.
    $made = Docker-Checked @('volume', 'inspect', '--format', '{{json .}}', $Volume) | ConvertFrom-Json
    $created = ([DateTimeOffset]$made.CreatedAt).ToUniversalTime().ToString('o')
    $Ledger.volumes = @($Ledger.volumes) + @{ name = $Volume; receipt = "$created/$stamp" }
    Save-RunLedger $Folder $Ledger
}

# Writes down each environment of the run while Luna's registry still names it:
# one that Luna dropped from there can have left something in Docker.
$script:registryRead = $null
function Save-RunEnvironments([string]$Folder, $Ledger) {
    $known = $Ledger.environments
    try {
        $written = [IO.File]::GetLastWriteTimeUtc((Join-Path $Folder 'docker-environments/registry.json')).Ticks
        if ($written -eq $registryRead) { return }
        $new = @(Get-RunRegistry $Folder $Ledger | ForEach-Object { $_.record.id } | Where-Object { $_ -cnotin $known })
        if ($new) {
            $Ledger.environments = @($known) + $new
            Save-RunLedger $Folder $Ledger
        }
        $script:registryRead = $written
    } catch {
        # Both files are tried again at the next look: one case makes the
        # registry unreadable for a moment.
        $Ledger.environments = $known
    }
}

# A run is over when it said so, or when its process is certainly gone.
# Windows gives a pid out again, so the start time tells the two apart; one
# that cannot be read counts as the run's.
function Test-RunOver($Ledger, [scriptblock]$StartOf = { param($Id) (Get-Process -Id $Id -ErrorAction Stop).StartTime.ToUniversalTime().Ticks }) {
    if ($Ledger.ended) { return $true }
    try { $ticks = & $StartOf $Ledger.pid } catch [Microsoft.PowerShell.Commands.ProcessCommandException] { return $true } catch { return $false }
    [bool]$ticks -and [long]$ticks -ne [long]$Ledger.started
}

function Read-RunLedger([string]$Folder) {
    $ledger = Read-Shared (Get-RunLedgerPath $Folder) | ConvertFrom-Json -AsHashtable
    if ($ledger.version -ne 1 -or $ledger.run -cnotmatch '^[0-9a-f]{32}$' -or
        (Split-Path -Leaf $Folder) -cne "provision-$($ledger.run)" -or !$ledger.engine -or !$ledger.pid -or !$ledger.started) {
        throw 'The ledger is not this folder''s'
    }
    # A copy of a run's folder is not the run's.
    if ("$($ledger.folder)" -ne [IO.Path]::GetFullPath($Folder)) { throw 'The ledger was written in another folder' }
    # The case says whether real accounts may be signed in there.
    if ($ledger.case -cnotin $LeftoverCases) { throw "The ledger names no known case: '$($ledger.case)'" }
    if (@($ledger.environments) -cnotmatch '^[0-9a-f]{32}$') { throw 'The ledger holds an invalid environment ID' }
    $ledger
}

function Get-RunRegistry([string]$Folder, $Ledger) {
    $path = Join-Path $Folder 'docker-environments/registry.json'
    if (!(Test-Path -LiteralPath $path)) { return }
    $made = Read-Shared $path | ConvertFrom-Json -AsHashtable
    if ($made.flavor -cne 'test') { throw 'The registry is not the test build''s' }
    foreach ($e in $made.entries) {
        if ($e.record.engineId -cne $Ledger.engine) { throw 'The registry is of another Docker engine' }
        if ($e.record.id -cnotmatch '^[0-9a-f]{32}$') { throw 'The registry holds an invalid environment ID' }
        # Every environment a run makes has the run's random ID in its name.
        if (!"$($e.record.name)".Contains($Ledger.run.Substring(0, 12))) { throw 'The registry names an environment that is not the run''s' }
        $e
    }
}

# The volumes of an environment, by the receipts the run's registry holds.
function Get-RunVolumes($Entry) {
    $id = $Entry.record.id
    $made = @(@{ Name = $Entry.record.volume; Role = 'volume'; Receipt = $Entry.volume_created })
    if ($Entry.sidecar) {
        $made += @{ Name = "$($Entry.record.name)-projects-test"; Role = 'work'; Receipt = $Entry.sidecar.work_created }
        $at = 0
        foreach ($role in 'bin', 'state', 'socket') {
            $made += @{ Name = "luna-env-$id-$role$LeftoverSuffix"; Role = $role; Receipt = @($Entry.sidecar.volumes)[$at++] }
        }
    }
    foreach ($v in $made) { $v.Labels = @{ $LeftoverLabels.Owner = $id; $LeftoverLabels.Role = $v.Role }; $v }
}

function Test-VolumeStamp($Metadata, [string]$Receipt) {
    $stamp = $Metadata.Labels.($LeftoverLabels.Creation)
    if ($stamp -cnotmatch '^[0-9a-f]{32}$') { throw 'No random creation stamp on the volume' }
    # ConvertFrom-Json may have parsed the timestamp as a DateTime.
    $created, $recorded = $Receipt -split '/', 2
    $stamp -ceq $recorded -and [DateTimeOffset]$Metadata.CreatedAt -eq [DateTimeOffset]$created
}

# -Going are the containers that would be gone by then.
function Assert-Unused([string]$Filter, [string[]]$Going) {
    $by = @((Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', $Filter)) -split "`n" | Where-Object { $_ -and $_ -cnotin $Going })
    if ($by) { throw "A container uses it: $($by -join ', ')" }
}

# Docker removes a volume by its name alone, so everything that tells this one
# from another is looked at right before. Returns whether it is there.
function Assert-RunVolume($Volume, [string[]]$Going) {
    if ($Volume.Name -cnotmatch '^[a-z0-9][a-z0-9_.-]*(-luna-test|-projects-test)$') { throw 'Not named as a volume of the test build' }
    Assert-Engine
    # The filter takes a pattern: only the whole name is the volume.
    $seen = @((Docker-Checked @('volume', 'ls', '-q', '--filter', "name=^$([regex]::Escape($Volume.Name))$")) -split "`n" | Where-Object { $_ })
    if (!$seen) { return $false }
    if ($seen.Count -ne 1 -or $seen[0] -cne $Volume.Name) { throw 'Another volume answers to the name' }
    if ("$($Volume.Receipt)" -cnotmatch '^[^/]+/[0-9a-f]{32}$') { throw 'No creation receipt' }
    $v = Docker-Checked @('volume', 'inspect', '--format', '{{json .}}', $Volume.Name) | ConvertFrom-Json
    if ($v.Name -cne $Volume.Name -or $v.Driver -cne 'local') { throw 'Volume identity changed' }
    if ($v.Labels.($LeftoverLabels.Flavor) -cne 'test') { throw 'Not labeled as a volume of the test build' }
    foreach ($label in $Volume.Labels.Keys) {
        if ($v.Labels.$label -cne $Volume.Labels[$label]) { throw 'Volume owner changed' }
    }
    if (!(Test-VolumeStamp $v $Volume.Receipt)) { throw 'No matching creation stamp' }
    Assert-Unused "volume=$($Volume.Name)" $Going
    $true
}

# An object by its ID, or nothing if Docker says that this very one is not there.
function Get-DockerObject([string]$Kind, [string]$Id) {
    if ($Id -cnotmatch '^(sha256:)?[0-9a-f]{64}$') { throw "Invalid Docker $Kind ID" }
    $observed = Docker-Checked @($Kind, 'inspect', '--format', '{{json .}}', $Id) -AllowFailure
    if ($observed.Code) {
        if ($observed.Err -cmatch "(?m)(No such ${Kind}: $Id|$Kind $Id not found)\s*$") { return }
        throw "Could not inspect the ${Kind}: $($observed.Err)"
    }
    $o = $observed.Out | ConvertFrom-Json
    if ($o.Id -cne $Id) { throw 'Another object answers to the ID' }
    $o
}

# Those of the labels that say the object is the run's.
function Get-RunLabels($Labels, [string]$Run, [string[]]$Environments) {
    foreach ($label in 'Run', 'Compose', 'Workload') { if ($Labels.($LeftoverLabels[$label]) -ceq $Run) { $LeftoverLabels[$label] } }
    if ($Labels.($LeftoverLabels.Flavor) -ceq 'test' -and $Labels.($LeftoverLabels.Owner) -cin $Environments) { $LeftoverLabels.Owner }
}

# A container somebody started from the run's image has the image's labels, so
# one is the run's by an ID in its registry, by the exact name the script gave
# it, or by a label that its image does not have.
function Assert-RunContainer($Container, [string]$Run, [string[]]$Labels, [bool]$Recorded) {
    if ($Recorded -or $Container.Name -cin "/registry-$Run$LeftoverSuffix", "/partial-$Run$LeftoverSuffix") { return }
    $image = Get-DockerObject 'image' $Container.Image
    if (!$image) { throw 'Its image is gone, so nothing tells whether its labels are its own' }
    if (!$image.Config) { throw 'Docker does not say what labels its image has' }
    if (!($Labels | Where-Object { $image.Config.Labels.$_ -cne $Container.Config.Labels.$_ })) {
        throw 'It has the run''s label from its image alone, so somebody may have started it by hand'
    }
}

# An image built on the run's, or committed from its container, has the label
# too, and may be named after the run. So every tag must be one that a script
# gives, whole. One with no tag was pulled by its digest, and counts only by a
# reference the run wrote down when it published it: anybody can push to the
# registry on this PC's loopback. Docker's containerd store lists such a
# reference among the tags as well.
function Assert-RunImage($Image, [string]$Run, [string[]]$Published, [string[]]$Going) {
    $tags = @($Image.RepoTags | Where-Object { $_ })
    $digests = @($Image.RepoDigests | Where-Object { $_ })
    $own = "env-luna:provision-$Run$LeftoverSuffix", "env-image-fixture:registry-$Run$LeftoverSuffix", "w13b2-$Run-app:latest"
    $fixture = "^127\.0\.0\.1:[0-9]+/env-luna:(fixture|update)-$Run$LeftoverSuffix\z"
    $repositories = @($tags | ForEach-Object { $_ -creplace ':[^:/]+$' })
    if (!($tags + $digests) -or ($tags | Where-Object { $_ -cnotin $own + $Published -and $_ -cnotmatch $fixture }) -or
        ($digests | Where-Object { ($_ -split '@')[0] -cnotin $repositories -and $_ -cnotin $Published })) {
        throw 'It has the run''s label but not its names alone, so somebody may have made or kept it'
    }
    Assert-Unused "ancestor=$($Image.Id)" $Going
}

function Assert-RunObject($Left, [string[]]$Going) {
    Assert-Engine
    $o = Get-DockerObject $Left.Kind $Left.What
    if (!$o) { return $false }
    $labels = @(Get-RunLabels ($Left.Kind -ceq 'network' ? $o.Labels : $o.Config.Labels) $Left.Run $Left.Environments)
    if (!$labels) { throw "The $($Left.Kind) does not carry the run's labels" }
    switch ($Left.Kind) {
        'container' { Assert-RunContainer $o $Left.Run $labels ([bool]$Left.Item.Recorded) }
        'image' { Assert-RunImage $o $Left.Run $Left.Published $Going }
    }
    $true
}

# Buildx gives its container and volume no label of ours. Their names hold the
# run's whole random ID, and Buildx removes them by the run's own configuration.
function Assert-RunBuilder([string]$Builder, [string]$Run) {
    if ($Builder -cne "luna-provision-$Run") { throw 'Not the builder of the run' }
    Assert-Engine
    [bool]((Docker-Checked @('container', 'ls', '-aq', '--filter', "name=^/buildx_buildkit_${Builder}0$")) -or
        (Docker-Checked @('volume', 'ls', '-q', '--filter', "name=^buildx_buildkit_${Builder}0_state$")))
}

function Assert-Leftover($Left, [string[]]$Going) {
    switch ($Left.Kind) {
        'volume' { Assert-RunVolume $Left.Item $Going }
        'builder' { Assert-RunBuilder $Left.What $Left.Run }
        default { Assert-RunObject $Left $Going }
    }
}

function Find-Labeled([string]$Kind, [string[]]$Labels) {
    $list = @($Kind, 'ls', '-q')
    if ($Kind -cin 'container', 'image') { $list += '-a' }
    if ($Kind -cne 'volume') { $list += '--no-trunc' }
    foreach ($label in $Labels) { $list += '--filter', "label=$label" }
    (Docker-Checked $list) -split "`n" | Where-Object { $_ }
}

function Find-RunLabeled([string]$Kind, $Ledger) {
    foreach ($label in @('Run') + @(if ($Ledger.case -ceq 'EndToEnd') { 'Compose', 'Workload' })) {
        Find-Labeled $Kind "$($LeftoverLabels[$label])=$($Ledger.run)"
    }
}

function Find-EnvironmentLabeled([string]$Kind, [string[]]$Environments) {
    if ($Kind -ceq 'image') { return }
    foreach ($id in $Environments) { Find-Labeled $Kind "$($LeftoverLabels.Owner)=$id", "$($LeftoverLabels.Flavor)=test" }
}

# The environments that carry the run's ID in the names of their things. A name
# is enough to tell a person of them, not to remove them.
function Find-NamedEnvironments($Ledger) {
    foreach ($kind in 'container', 'volume') {
        $list = @($kind, 'ls') + @(if ($kind -ceq 'container') { '-a' })
        (Docker-Checked ($list + '--filter' + "name=$($Ledger.run.Substring(0, 12))" + '--filter' + "label=$($LeftoverLabels.Flavor)=test" +
                '--format' + "{{.Label `"$($LeftoverLabels.Owner)`"}}")) -split "`n" | Where-Object { $_ -cmatch '^[0-9a-f]{32}$' }
    }
}

# What a run left in Docker, in the order it can go: what uses a thing before
# the thing. Each has Why when it stays, with the command that would remove it.
function Get-RunLeftovers([string]$Folder, $Ledger) {
    if ($Ledger.engine -cne $engine) { throw 'The run used another Docker engine, so nothing in Docker was looked at or removed. With that one running again: ./scripts/environment-tests.ps1 -Clean -Apply' }
    Assert-Engine
    $entries = $doubted = @()
    # Without its registry the run's own labels and ledger still count. What
    # only a name leads to is said and stays.
    try { $entries = @(Get-RunRegistry $Folder $Ledger) } catch {
        $doubt = "Luna's registry of the run does not tell whose it is: $_"
        $doubted = @(Find-NamedEnvironments $Ledger | Where-Object { $_ -cnotin $Ledger.environments } | Select-Object -Unique)
    }
    $environments = @(@($Ledger.environments) + @($entries | ForEach-Object { $_.record.id }) | Where-Object { $_ } | Select-Object -Unique)
    $going = @()
    foreach ($kind in 'builder', 'container', 'network', 'volume', 'image') {
        $items = [ordered]@{}
        switch ($kind) {
            'builder' { if ($Ledger.case -cin 'Image', 'Update', 'EndToEnd') { $items["luna-provision-$($Ledger.run)"] = $null } }
            'container' { foreach ($e in $entries) { foreach ($id in $e.record.containerId, $e.seed_id, $e.update?.candidate, $e.sidecar?.process?.id) { if ($id) { $items[$id] = @{ Recorded = $true } } } } }
            'network' { foreach ($e in $entries) { if ($e.sidecar?.network) { $items[$e.sidecar.network] = $null } } }
            'volume' {
                foreach ($v in $Ledger.volumes) { $items[$v.name] = @{ Name = $v.name; Receipt = $v.receipt; Labels = @{ $LeftoverLabels.Run = $Ledger.run } } }
                foreach ($e in $entries) { foreach ($v in Get-RunVolumes $e) { $items[$v.Name] = $v } }
            }
        }
        if ($kind -cne 'builder') {
            foreach ($what in @(Find-RunLabeled $kind $Ledger) + @(Find-EnvironmentLabeled $kind $environments)) {
                if (!$items.Contains($what)) { $items[$what] = @{ Name = $what; Labels = @{} } }
            }
            foreach ($what in Find-EnvironmentLabeled $kind $doubted) {
                if (!$items.Contains($what)) { $items[$what] = @{ Doubt = $doubt } }
            }
        }
        foreach ($what in @($items.Keys)) {
            $left = @{ Kind = $kind; What = $what; Item = $items[$what]; Run = $Ledger.run; Environments = $environments; Published = $Ledger.published; Why = $null
                Remove = switch ($kind) {
                    'builder' { '--config', (Join-Path $Folder 'docker-config'), 'buildx', 'rm', $what }
                    'container' { 'container', 'rm', '-f', $what }
                    'image' { 'image', 'rm', '--no-prune', $what }
                    default { $kind, 'rm', $what }
                } }
            try {
                if ($left.Item.Doubt) { throw $left.Item.Doubt }
                if (!(Assert-Leftover $left $going)) { continue }
                if ($kind -ceq 'container') { $going += $what }
            } catch { $left.Why = "$_" }
            $left
        }
    }
}

# Lists what one run left; -Apply ends its programs and removes what passes
# every check, looked at once more. Returns a line for each thing that stays,
# and drops the ledger once nothing does. A run with real sign-ins gives up
# nothing unless its guest was stopped idle (-Idle), and its volumes never.
function Clear-Run([string]$Folder, [switch]$Apply, [switch]$Idle) {
    # A field that is absent means as much here as an empty one, and the cases
    # that load env-image-verify.ps1 are strict.
    Set-StrictMode -Off
    $label = Split-Path -Leaf $Folder
    try {
        $ledger = Read-RunLedger $Folder
        $signedIn = $ledger.case -ceq 'ProviderProbe'
        $running = @(& { $stage = $Folder; Native-FixtureProcesses })
        $stays = @(foreach ($p in $running) {
                $line = "${label}: $($p.Name) (pid $($p.ProcessId))"
                if ($signedIn) { "$line left: $SignedInHold" } elseif (!$Apply) { Write-Host "$line would be ended" }
            })
        if ($Apply -and $running -and !$signedIn) {
            & { $stage = $Folder; Stop-FailedNativeFixture }
            Write-Host "${label}: its window and core were ended"
        }
        $found = @(Get-RunLeftovers $Folder $ledger)
    } catch { return "$label left alone: $_" }
    $stays += foreach ($left in $found) {
        $line = "${label}: $($left.Kind) $($left.What)"
        if ($signedIn -and (!$Idle -or $left.Kind -ceq 'volume')) { $left.Why = $left.Why ? "$($left.Why); $SignedInHold" : $SignedInHold }
        if (!$left.Why -and !$Apply) { Write-Host "$line would be removed"; continue }
        if (!$left.Why) {
            try {
                if (Assert-Leftover $left) {
                    Docker-Checked $left.Remove 60 | Out-Null
                    Write-Host "$line removed"
                }
                continue
            } catch { $left.Why = "$_" }
            # Another run that started now may be clearing the same one.
            try { if (!(Assert-Leftover $left)) { Write-Host "$line gone meanwhile"; continue } } catch { }
        }
        "$line left: $($left.Why). If it is yours to remove: $(Format-DockerCommand $left.Remove)"
    }
    if ($Apply -and !$stays) { [IO.File]::Delete((Get-RunLedgerPath $Folder)) }
    $stays
}

# A run's folder once nothing of the run is left: gone, or with -KeepLogs down
# to what tells how it failed, which clean.ps1 takes in time. The rest is copies
# of the test build and the CLIs, over a gigabyte of them. A link goes, never
# what it leads to, and a file still held ends no run.
function Remove-RunFolder([string]$Folder, [switch]$KeepLogs, [int]$Seconds = 10) {
    if ((Split-Path -Leaf $Folder) -cnotmatch '^provision-[0-9a-f]{32}$') { throw "Not a run's folder: $Folder" }
    $every = [IO.EnumerationOptions]@{ AttributesToSkip = 0; IgnoreInaccessible = $false }
    function Remove-Within([IO.DirectoryInfo]$From) {
        foreach ($entry in @($From.EnumerateFileSystemInfos('*', $every))) {
            try {
                $link = [bool]($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)
                if ($entry -is [IO.DirectoryInfo] -and !$link) {
                    Remove-Within $entry
                    if (@($entry.EnumerateFileSystemInfos('*', $every)).Count) { continue }
                } elseif ($KeepLogs -and !$link -and $entry.Extension -cin '.log', '.json', '.txt') { continue }
                # Git writes its objects read-only.
                if (!$link) { $entry.Attributes = 'Normal' }
                $entry.Delete()
            } catch { $held.Add("$($entry.FullName): $($_.Exception.InnerException.Message ?? $_)") }
        }
    }
    $wait = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        $held = [Collections.Generic.List[string]]::new()
        $top = Get-Item -LiteralPath $Folder -Force
        if ($top.LinkType) { throw "A link, not a run's folder: $Folder" }
        Remove-Within $top
        if (!$held.Count) {
            if (!$KeepLogs) { $top.Delete() }
            return
        }
        if ($wait.Elapsed.TotalSeconds -ge $Seconds) { Write-Warning "Not removed: $($held -join '; ')"; return }
        Start-Sleep -Milliseconds 500
    }
}

# The same for every run under test-build/ that is over and left a ledger.
function Invoke-RunSweep([string]$TestBuild, [switch]$Apply) {
    Set-StrictMode -Off # As in Clear-Run.
    if (!(Test-Path -LiteralPath $TestBuild)) { return }
    foreach ($found in Get-ChildItem -LiteralPath $TestBuild -Directory -Filter 'provision-*' | Where-Object Name -CMatch '^provision-[0-9a-f]{32}$') {
        if ($found.LinkType -or !(Test-Path -LiteralPath (Get-RunLedgerPath $found.FullName))) { continue }
        try { $ledger = Read-RunLedger $found.FullName } catch { "$($found.Name) left alone: $_"; continue }
        if (!(Test-RunOver $ledger)) { Write-Host "$($found.Name) skipped: pid $($ledger.pid) still runs"; continue }
        Clear-Run $found.FullName -Apply:$Apply
        if ($Apply -and !(Test-Path -LiteralPath (Get-RunLedgerPath $found.FullName))) { Remove-RunFolder $found.FullName -KeepLogs }
    }
}
