#Requires -Version 7.4
# environment-leftovers.ps1 on a made-up Docker: what a dead run left goes, and
# nothing that only looks like it.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/environment-cleanup.ps1"
. "$PSScriptRoot/environment-leftovers.ps1"

function Must-Refuse([scriptblock]$Run, [string]$Message) {
    try { & $Run | Out-Null } catch {
        if ("$_" -like "*$Message*") { return }
        throw
    }
    throw "Expected refusal matching $Message"
}
function Assert-That([bool]$Holds, [string]$What) { if (!$Holds) { throw "not so: $What" } }

# --- A Docker that remembers. ---
$engine = 'engine-test'
$docker = @{}
$removed = [Collections.Generic.List[string]]::new()
function Assert-Engine { if ($engineNow -cne $engine) { throw 'The Docker engine changed' } }
function Docker-Checked([string[]]$Arguments, [int]$Seconds, [switch]$AllowFailure) {
    if ($Arguments[0] -ceq '--config') {
        Assert-That ($Arguments[1] -ceq (Join-Path $testBuild "provision-$run/docker-config")) "the run's own Buildx: $Arguments"
        $Arguments = $Arguments[2..9]
    }
    $kind, $verb = $Arguments[0..1]
    $last = $Arguments[-1]
    if ($last -clike '{{.Label *') {
        $part = ($Arguments -clike 'name=*').Substring(5)
        return ($docker[$kind].Values | Where-Object { "$($_.Name)".Contains($part) } |
                ForEach-Object { ($_.Labels ?? $_.Config.Labels).($LeftoverLabels.Owner) }) -join "`n"
    }
    if ($verb -ceq 'ls' -and $last -clike 'label=*') {
        $asked = $Arguments -clike 'label=*' | ForEach-Object { $_.Substring(6) }
        return ($docker[$kind].GetEnumerator() | Where-Object {
                $labels = $_.Value.Labels ?? $_.Value.Config.Labels
                !($asked | Where-Object { $key, $value = $_ -split '=', 2; $labels.$key -cne $value })
            } | ForEach-Object Key) -join "`n"
    }
    switch ("$kind $verb") {
        'volume ls' { return ($docker.volume.Keys | Where-Object { $_ -cmatch $last.Substring(5) }) -join "`n" }
        'buildx rm' {
            $docker.container.Remove("buildx_buildkit_${last}0")
            $removed.Add("builder $last")
            return
        }
        'container ls' {
            if ($last -clike 'name=*') { return ($docker.container.Keys | Where-Object { "/$_" -cmatch $last.Substring(5) }) -join "`n" }
            $what = $last -creplace '^(volume|ancestor)='
            return ($docker.container.Values | Where-Object { $_.Uses -ccontains $what -or $_.Image -ceq $what } | ForEach-Object { $_.Id }) -join "`n"
        }
        'volume inspect' { return $docker.volume[$last] | ConvertTo-Json -Compress }
        { $_ -cmatch '^(container|image|network) inspect$' } {
            $o = $docker[$kind][$last]
            if ($docker.broken -ceq $last) { return @{ Code = 1; Err = $docker.says } }
            if (!$o) {
                $said = if ($kind -ceq 'network') { "network $last not found" } else { "No such ${kind}: $last" }
                return @{ Code = 1; Err = "Error response from daemon: $said" }
            }
            return @{ Code = 0; Out = ($o | ConvertTo-Json -Depth 4 -Compress) }
        }
        { $_ -cmatch ' rm$' } {
            if (!$docker[$kind].ContainsKey($last)) { throw "Removed twice: $last" }
            $docker[$kind].Remove($last)
            if ($docker.racing -ceq $last) { throw "Error: No such ${kind}: $last" }
            $removed.Add("$kind $last")
            return
        }
        default { throw "Unexpected Docker command: $Arguments" }
    }
}

$run = 'ab' * 16
$envId = '1' * 32
$realId = '2' * 32
$name = "p${run}xxx"
$when = '2026-01-02T03:04:05Z'
$bridge = '4' * 64
$ids = @{ guest = '5' * 64; proxy = '6' * 64; registry = '7' * 64; image = "sha256:$('8' * 64)"; plain = "sha256:$('0' * 64)" }
function New-Volume([string]$Name, [string]$Role, [string]$Stamp, [string]$Owner = $envId, [string]$Flavor = 'test') {
    $labels = @{ $LeftoverLabels.Owner = $Owner; $LeftoverLabels.Flavor = $Flavor; $LeftoverLabels.Role = $Role; $LeftoverLabels.Creation = $Stamp * 32 }
    $docker.volume[$Name] = @{ Name = $Name; Driver = 'local'; CreatedAt = $when; Labels = $labels }
}
function New-Labels([string]$Owner, [string]$Flavor) { @{ $LeftoverLabels.Owner = $Owner; $LeftoverLabels.Flavor = $Flavor } }

$testBuild = [IO.Path]::GetFullPath("../test-build/clean-test-$([guid]::NewGuid().ToString('n'))", $PSScriptRoot)
$stage = Join-Path $testBuild "provision-$run"
$runFolder = $stage
$registry = Join-Path $stage 'docker-environments/registry.json'
$volumes = "$name-luna-test", "$name-projects-test", "luna-env-$envId-bin-luna-test", "luna-env-$envId-state-luna-test", "luna-env-$envId-socket-luna-test"

# A killed run with all it can leave, its process gone; $Edit changes its
# registry before it is written.
function Reset-Run([scriptblock]$Edit, [string]$MadeBy = 'EndToEnd') {
    $script:engineNow = $engine
    $removed.Clear()
    foreach ($kind in 'container', 'network', 'image', 'volume') { $docker[$kind] = @{} }
    $roles = 'volume', 'work', 'bin', 'state', 'socket'
    0..4 | ForEach-Object { New-Volume $volumes[$_] $roles[$_] 'abcde'[$_] }
    $docker.container[$ids.guest] = @{ Id = $ids.guest; Name = "/$name"; Image = $ids.image; Uses = $volumes[0..3]; Config = @{ Labels = New-Labels $envId 'test' } }
    $docker.container[$ids.proxy] = @{ Id = $ids.proxy; Name = "/luna-env-$envId-proxy"; Image = $ids.image; Uses = @($volumes[2..4]); Config = @{ Labels = New-Labels $envId 'test' } }
    $docker.container["buildx_buildkit_luna-provision-${run}0"] = @{ Id = 'f' * 64; Uses = @(); Config = @{ Labels = @{} } }
    $docker.container[$ids.registry] = @{ Id = $ids.registry; Name = "/registry-$run-luna-test"; Image = $ids.image; Uses = @(); Config = @{ Labels = @{ $LeftoverLabels.Run = $run } } }
    $docker.image[$ids.image] = @{ Id = $ids.image; RepoTags = @("env-luna:provision-$run-luna-test"); RepoDigests = @("env-luna@$($ids.image)")
        Config = @{ Labels = @{ $LeftoverLabels.Run = $run } } }
    $docker.image[$ids.plain] = @{ Id = $ids.plain; RepoTags = @('alpine:3'); Config = @{ Labels = $null } }
    $docker.network[$bridge] = @{ Id = $bridge; Labels = New-Labels $envId 'test' }
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse }
    $null = New-Item -ItemType Directory -Path (Split-Path $registry)
    $script:ledger = New-RunLedger $stage $run $engine $madeBy
    $entry = @{
        record = @{ id = $envId; name = $name; volume = $volumes[0]; engineId = $engine; containerId = $ids.guest }
        volume_created = "$when/$('a' * 32)"; seed_id = '9' * 64
        sidecar = @{ work_created = "$when/$('b' * 32)"; volumes = @('c', 'd', 'e' | ForEach-Object { "$when/$($_ * 32)" })
            network = $bridge; process = @{ id = $ids.proxy } }
    }
    $script:made = @{ schema = 6; flavor = 'test'; entries = @($entry) }
    if ($Edit) { & $Edit $entry }
    $made | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $registry
    $ledger.started = 1
    Save-RunLedger $stage $ledger
}
function New-Started([string]$Id, [string]$Image, $Labels, [string]$Called = '/busy_name') {
    $docker.container[$Id] = @{ Id = $Id; Name = $Called; Image = $Image; Uses = @(); Config = @{ Labels = $Labels } }
}
$programs = @()
function Native-FixtureProcesses { if ($stage -ceq $runFolder) { $programs } }
function Stop-FailedNativeFixture { Assert-That ($stage -ceq $runFolder) 'the programs of the dead run alone'; $removed.Add('programs'); $script:programs = @() }
function Sweep([switch]$Apply) { @(Invoke-RunSweep $testBuild -Apply:$Apply 6>$null) }

try {
    # --- A dead run goes whole, what uses a thing before the thing. ---
    Reset-Run
    $programs = @(@{ Name = 'rm-luna-test-core.exe'; ProcessId = 1234 })
    Assert-That (!(Sweep) -and !$removed.Count) 'without -Apply nothing is removed or said to stay'
    Assert-That (!(Sweep -Apply)) 'nothing of a dead run stays'
    Assert-That ($removed.Count -eq 12) "all twelve went once: $removed"
    Assert-That ($removed[0] -ceq 'programs' -and $removed[1] -ceq "builder luna-provision-$run") "its programs first, then its builder: $removed"
    Assert-That (($removed[2..4] -notmatch '^container').Count -eq 0) 'then its containers'
    Assert-That (!(Test-Path -LiteralPath (Get-RunLedgerPath $stage))) 'and the ledger last'
    Assert-That ($docker.image.ContainsKey($ids.plain)) 'an image with no label of the run stays'
    $docker.image.Remove($ids.plain)
    foreach ($kind in $docker.Keys) { Assert-That (!$docker[$kind].Count) "no $kind left" }
    $removed.Clear()
    Assert-That (!(Sweep -Apply) -and !$removed.Count) 'a second sweep finds nothing'

    # --- The cases that load env-image-verify.ps1 run strict. ---
    Reset-Run
    & { Set-StrictMode -Version Latest; Assert-That (!(Clear-Run $stage -Apply 6>$null) -and !$docker.volume.Count) 'a strict caller changes nothing' }

    # --- Another run clears the same one at the same moment. ---
    Reset-Run
    $docker.racing = $volumes[1]
    Assert-That (!(Sweep -Apply) -and !$docker.volume.Count) 'what another took meanwhile is not said to stay'
    $docker.Remove('racing')

    # --- Killed before Luna or the script could write a thing down. ---
    Reset-Run { param($e) $e.record.containerId = $null; $e.sidecar.process = $null; $e.sidecar.network = $null; $e.sidecar.volumes = @("$when/$('c' * 32)") }
    $said = @(Sweep -Apply)
    Assert-That (!$docker.container.Count -and !$docker.network.Count -and !$docker.image.ContainsKey($ids.image)) 'what its labels show goes'
    Assert-That ($docker.volume.Count -eq 2 -and $said.Count -eq 2 -and !($said -notlike '*No creation receipt*docker --host npipe:*volume rm*')) "volumes with no receipt are said: $said"
    Assert-That (Test-Path -LiteralPath (Get-RunLedgerPath $stage)) 'and the ledger stays with them'

    # --- A volume of the script's own. ---
    Reset-Run
    function New-Foreign {
        function Docker-Checked([string[]]$Arguments) {
            if ($Arguments[1] -ceq 'inspect') {
                # As the packet Docker-Checked reads gives a lone timestamp.
                if ($Arguments[-2] -cne '{{json .}}') { return "$([datetime]$when)" }
                return $docker.volume['foreign-luna-test'] | ConvertTo-Json
            }
            $labels = @{}
            $Arguments -cmatch '=' | ForEach-Object { $key, $value = $_ -split '=', 2; $labels[$key] = $value }
            $docker.volume['foreign-luna-test'] = @{ Name = 'foreign-luna-test'; Driver = 'local'; CreatedAt = $when; Labels = $labels }
        }
        New-RunVolume $stage $ledger 'foreign-luna-test'
    }
    New-Foreign
    Assert-That (!(Sweep -Apply) -and !$docker.volume.Count) 'it goes by the ledger''s receipt'
    Reset-Run
    New-Foreign
    $docker.volume['foreign-luna-test'].CreatedAt = '2026-01-02T03:04:06Z'
    Assert-That ((Sweep -Apply) -like '*No matching creation stamp*' -and $docker.volume.Count -eq 1) 'one made again under its name stays'

    # --- A run with real accounts. ---
    Reset-Run -MadeBy 'ProviderProbe'
    $programs = @(@{ Name = 'rm-luna-test.exe'; ProcessId = 1234 })
    $said = @(Sweep -Apply)
    Assert-That (!$removed.Count -and $said.Count -eq 11 -and !($said -notlike "*$SignedInHold*")) "a dead probe keeps all and says so: $said"
    $programs = @()
    $docker.volume[$volumes[0]].CreatedAt = '2026-01-02T03:04:06Z'
    Assert-That ((Clear-Run $stage -Apply -Idle 6>$null) -join "`n" -like "*volume $($volumes[0]) left: No matching creation stamp; $SignedInHold*") 'a volume that stays for another reason too says both'
    Reset-Run -MadeBy 'ProviderProbe'
    $said = @(Clear-Run $stage -Apply -Idle 6>$null)
    Assert-That ($docker.volume.Count -eq 5 -and !$docker.network.Count -and !$docker.image.ContainsKey($ids.image) -and $said.Count -eq 5) "an idle one keeps its volumes: $said"

    # --- A run still going, and a pid Windows gave to another program. ---
    Reset-Run
    $ledger.started = (Get-Process -Id $PID).StartTime.ToUniversalTime().Ticks
    Save-RunLedger $stage $ledger
    Assert-That (!(Sweep -Apply) -and !$removed.Count) 'a live run keeps its things'
    Assert-That ((Invoke-RunSweep $testBuild 6>&1) -like "*skipped: pid $PID still runs") 'and is said to be skipped'
    Assert-That (Test-RunOver @{ pid = $PID; started = 1 }) 'another process under its pid is not the run'
    Assert-That (Test-RunOver @{ ended = $true; pid = $PID; started = $ledger.started }) 'one that said it ended is over'
    Assert-That (!(Test-RunOver @{ pid = 1; started = 1 } { throw 'access denied' })) 'a process that cannot be read counts as the run'
    Assert-That (Test-RunOver @{ pid = [int]::MaxValue; started = 1 }) 'a gone process is over'

    # --- A volume that is not the one the run made. ---
    foreach ($case in @(
            @{ Change = { param($v) $v.Labels.($LeftoverLabels.Creation) = 'f' * 32 }; Why = 'No matching creation stamp' }
            @{ Change = { param($v) $v.CreatedAt = '2026-01-02T03:04:06Z' }; Why = 'No matching creation stamp' }
            @{ Change = { param($v) $v.Labels.($LeftoverLabels.Owner) = $realId }; Why = 'Volume owner changed' }
            @{ Change = { param($v) $v.Labels.($LeftoverLabels.Role) = 'state' }; Why = 'Volume owner changed' }
            @{ Change = { param($v) $v.Labels.($LeftoverLabels.Flavor) = 'release' }; Why = 'Not labeled as a volume of the test build' }
            @{ Change = { param($v) $v.Labels.Remove($LeftoverLabels.Flavor) }; Why = 'Not labeled as a volume of the test build' })) {
        Reset-Run
        & $case.Change $docker.volume[$volumes[0]]
        $said = @(Sweep -Apply)
        Assert-That ($docker.volume.ContainsKey($volumes[0]) -and $docker.volume.Count -eq 1) "only the changed one stays: $($case.Why)"
        Assert-That ($said.Count -eq 1 -and $said[0] -like "*$($case.Why)*docker --host * volume rm $($volumes[0])") "it is said, with its command: $said"
    }
    Reset-Run { param($e) $e.volume_created = $null }
    Assert-That ((Sweep -Apply) -like '*No creation receipt*' -and $docker.volume.ContainsKey($volumes[0])) 'no receipt, no removal'
    Reset-Run
    $docker.container['stranger'] = @{ Id = 'e' * 64; Uses = @($volumes[1]); Config = @{ Labels = @{} } }
    Assert-That ((Sweep) -like '*A container uses it*') 'one in use is not listed as going'
    Assert-That ((Sweep -Apply) -like '*A container uses it*' -and $docker.volume.ContainsKey($volumes[1])) 'one in use stays'

    & {
        function Docker-Checked { "$($volumes[0])`nwork-luna-test" }
        Must-Refuse { Assert-RunVolume @{ Name = $volumes[0] } } 'Another volume answers to the name'
    }

    # --- A real environment's things under a forged ledger and registry. ---
    $real = 'work-luna'
    $realGuest = 'd' * 64
    $forged = {
        param($e)
        New-Volume $real 'volume' 'a' $realId 'release'
        $docker.container[$realGuest] = @{ Id = $realGuest; Uses = @(); Config = @{ Labels = New-Labels $realId 'release' } }
        $e.record.id = $realId
        $e.record.volume = $real
        $e.record.containerId = $realGuest
        $e.Remove('sidecar')
    }
    Reset-Run $forged
    $ledger.volumes = @(@{ name = $real; receipt = "$when/$('a' * 32)" })
    Save-RunLedger $stage $ledger
    $said = @(Sweep -Apply)
    Assert-That ($docker.volume.ContainsKey($real) -and $docker.container.ContainsKey($realGuest)) 'a real environment keeps its volume and container'
    Assert-That (($said -join "`n") -like '*Not named as a volume of the test build*' -and ($said -join "`n") -like "*does not carry the run's labels*") "both are said: $said"
    # Even one named like the test build's, by its label alone.
    Reset-Run { param($e) & $forged $e; $e.record.volume = 'work-luna-test'; New-Volume 'work-luna-test' 'volume' 'a' $realId 'release' }
    Assert-That ((Sweep -Apply) -join "`n" -like '*Not labeled as a volume of the test build*') 'the label is asked too'
    Assert-That ($docker.volume.ContainsKey('work-luna-test')) 'and it stays'
    foreach ($case in @(
            @{ Edit = { param($e) $e.record.name = 'work' }; Why = "not the run's" }
            @{ Edit = { param($e) $e.record.engineId = 'other' }; Why = 'another Docker engine' }
            @{ Edit = { $made.flavor = 'release' }; Why = "not the test build's" })) {
        Reset-Run $case.Edit
        $said = @(Sweep -Apply)
        Assert-That ($docker.container.Count -eq 2 -and $docker.network.Count -eq 1 -and $docker.volume.Count -eq 5) "a registry not the run's leads to nothing: $($case.Why)"
        Assert-That ($said.Count -eq 9 -and !($said[0..7] -notlike "*$($case.Why)*docker --host *")) "each is said, with its command: $said"
        Assert-That ($said[8] -like '*image * left: A container uses it*') "and the image they hold: $said"
        Assert-That (($removed -join ' ') -ceq "builder luna-provision-$run container $($ids.registry)") "what is proven without it goes: $removed"
    }

    # --- A registry nobody can read, as a case leaves it for a moment. ---
    Reset-Run
    $ledger.environments = @($envId)
    Save-RunLedger $stage $ledger
    Set-Content -LiteralPath $registry -Value 'unreadable registry fixture'
    $said = @(Sweep -Apply)
    Assert-That (!$docker.container.Count -and !$docker.network.Count -and !$docker.image.ContainsKey($ids.image)) 'the ledger names its environment'
    Assert-That ($said.Count -eq 5 -and !($said -notlike '*No creation receipt*volume rm*')) "the volumes stay without their receipts: $said"

    # --- An environment that Luna dropped, with something of it left. ---
    Reset-Run
    $script:registryRead = $null
    Save-RunEnvironments $stage $ledger
    Assert-That ("$((Read-RunLedger $stage).environments)" -ceq $envId) 'its ID is in the ledger once the registry names it'
    @{ schema = 6; flavor = 'test'; entries = @() } | ConvertTo-Json | Set-Content -LiteralPath $registry
    (Get-Item -LiteralPath $registry).LastWriteTimeUtc = [datetime]::UtcNow.AddMinutes(1)
    Save-RunEnvironments $stage $ledger
    Assert-That ("$((Read-RunLedger $stage).environments)" -ceq $envId) 'and stays there'
    $said = @(Sweep -Apply)
    Assert-That (!$docker.container.Count -and !$docker.network.Count -and $said.Count -eq 5) "it is still looked for by its labels: $said"
    # --- Files that another process replaces, or holds. ---
    Reset-Run
    & {
        function Get-Content { throw 'a plain read blocks the replacement' }
        Assert-That ((Read-RunLedger $stage).run -ceq $run) 'the ledger is read shared'
    }
    $reader = Open-Shared (Get-RunLedgerPath $stage)
    try { Save-RunLedger $stage $ledger } finally { $reader.Dispose() }
    $script:registryRead = $null
    & {
        # Held by another process, which only Windows refuses.
        function Save-RunLedger { throw 'used by another process' }
        Save-RunEnvironments $stage $ledger
    }
    Assert-That (!$ledger.environments) 'a ledger that cannot be written ends no run'
    Save-RunEnvironments $stage $ledger
    Assert-That ("$((Read-RunLedger $stage).environments)" -ceq $envId) 'and is written at the next look'

    # A real environment's ID there leads to nothing.
    Reset-Run
    $docker.container[$realGuest] = @{ Id = $realGuest; Image = $ids.plain; Uses = @(); Config = @{ Labels = New-Labels $realId 'release' } }
    New-Volume $real 'volume' 'a' $realId 'release'
    $ledger.environments = @($realId)
    Save-RunLedger $stage $ledger
    Assert-That (!(Sweep -Apply) -and $docker.container.ContainsKey($realGuest) -and $docker.volume.ContainsKey($real)) 'one of the Luna in use is not even found'

    # --- What a person made from the run's image has the image's labels. ---
    $byHand = 'a1' * 32
    $derived = "sha256:$('a2' * 32)"
    Reset-Run
    New-Started $byHand $ids.image @{ $LeftoverLabels.Run = $run }
    Assert-That (((Sweep) -join "`n") -like "*container $byHand left: *from its image alone*image $($ids.image) left: A container uses it*") 'both are listed as staying'
    $said = @(Sweep -Apply)
    Assert-That ($docker.container.Count -eq 1 -and $docker.container.ContainsKey($byHand) -and $docker.image.ContainsKey($ids.image)) 'it stays, and so does the image it holds'
    Assert-That ($said.Count -eq 2 -and $said[0] -like '*from its image alone*container rm -f*' -and $said[1] -like "*A container uses it: $byHand*") "both are said: $said"
    Reset-Run
    New-Started $byHand $ids.plain @{ $LeftoverLabels.Workload = $run }
    Assert-That (!(Sweep -Apply) -and !$docker.container.Count) 'a label its image does not have is its own'
    Reset-Run
    New-Started $byHand "sha256:$('a3' * 32)" @{ $LeftoverLabels.Run = $run }
    Assert-That ((Sweep -Apply) -like '*Its image is gone*' -and $docker.container.ContainsKey($byHand)) 'with its image gone nothing tells'
    $own = "env-luna:provision-$run-luna-test"
    $pulled = "127.0.0.1:5001/env-luna@$derived"
    foreach ($names in @{ RepoTags = @('mine:latest') }, @{ RepoTags = @() }, @{ RepoTags = @("saved:debug-$run") }, @{ RepoTags = @("$own-fix") },
        @{ RepoTags = @("my/$own") }, @{ RepoTags = @($own.ToUpper()) }, @{ RepoTags = @("127.0.0.1:5001/env-luna:fixture-$run-luna-test-fix") },
        @{ RepoTags = @("10.0.0.1:5001/env-luna:fixture-$run-luna-test") }, @{ RepoTags = @($own, 'mine:1') },
        @{ RepoTags = @($own); RepoDigests = @("mine@$derived") }, @{ RepoTags = @(); RepoDigests = @($pulled) },
        @{ RepoTags = @($pulled); RepoDigests = @($pulled) }) {
        Reset-Run
        $docker.image[$derived] = @{ Id = $derived; Config = @{ Labels = @{ $LeftoverLabels.Run = $run } } } + $names
        Assert-That ((Sweep -Apply) -like '*but not its names alone*' -and $docker.image.ContainsKey($derived)) "an image a person may have stays: $($names.RepoTags)"
    }
    foreach ($tag in $own, "env-image-fixture:registry-$run-luna-test", "127.0.0.1:5001/env-luna:fixture-$run-luna-test",
        "127.0.0.1:5001/env-luna:update-$run-luna-test", "w13b2-$run-app:latest", $pulled, $null) {
        Reset-Run
        $docker.image[$derived] = @{ Id = $derived; RepoTags = @($tag); RepoDigests = @($tag -and $tag -cne $pulled ? "$($tag -creplace ':[^:]+$')@$derived" : $pulled)
            Config = @{ Labels = @{ $LeftoverLabels.Run = $run } } }
        if (!$tag -or $tag -ceq $pulled) { $ledger.published = @($pulled); Save-RunLedger $stage $ledger }
        Assert-That (!(Sweep -Apply) -and !$docker.image.ContainsKey($derived)) "the run's own goes: $($tag ?? $pulled)"
    }
    # The scripts give no other: a new --tag or build -t belongs in the list.
    $given = Select-String -Path "$PSScriptRoot/environment-tests.ps1", "$PSScriptRoot/environment-acceptance.ps1" -CaseSensitive -Pattern "'--tag', (\S+?)[,)]", 'build -t (\S+)' |
        ForEach-Object { $_.Matches[0].Groups[1].Value }
    Assert-That (($given -join ' ') -ceq '$registryTag $fixtureTag $updateTag $image "$RUN-app:latest"') "the images the scripts name: $given"

    # --- An image that Docker describes only in part. ---
    Reset-Run
    New-Started $byHand $ids.plain @{ $LeftoverLabels.Run = $run }
    $docker.image[$ids.plain].Remove('Config')
    Assert-That ((Sweep -Apply) -like '*does not say what labels its image has*' -and $docker.container.ContainsKey($byHand)) 'labels nobody can compare prove nothing'

    # --- Only Docker's own words for the very object say that it is gone. ---
    foreach ($says in 'Error response from daemon: 404 page not found', "Error: No such container: $('b' * 64)", 'request returned 404 Not Found for API route', 'context not found') {
        Reset-Run
        $docker.broken = $ids.registry
        $docker.says = $says
        $said = @(Sweep -Apply)
        Assert-That ($docker.container.ContainsKey($ids.registry) -and ($said -join "`n") -like "*container $($ids.registry) left: Could not inspect*") "not gone: $says"
        Assert-That (Test-Path -LiteralPath (Get-RunLedgerPath $stage)) 'and the ledger stays'
        $docker.Remove('broken'); $docker.Remove('says')
    }

    # --- A replaced ID, a changed engine, a ledger that is not whole. ---
    Reset-Run
    $docker.container[$ids.guest].Id = 'c' * 64
    Assert-That ((Sweep -Apply) -join "`n" -like '*Another object answers to the ID*') 'a replaced ID is refused'
    Assert-That ($docker.container.ContainsKey($ids.guest)) 'and stays'
    Reset-Run
    $engineNow = 'other'
    $said = @(Sweep -Apply)
    Assert-That (!$removed.Count -and $said.Count -and !($said -notlike '*engine changed*')) 'a changed engine removes nothing'
    Reset-Run
    Set-Content -LiteralPath (Get-RunLedgerPath $stage) -Value '{"version":1,'
    Assert-That ((Sweep -Apply) -like '*left alone*' -and !$removed.Count) 'a torn ledger removes nothing'
    Reset-Run
    $ledger.run = 'cd' * 16
    Save-RunLedger $stage $ledger
    Assert-That ((Sweep -Apply) -like "*not this folder's*" -and !$removed.Count) 'a ledger of another folder removes nothing'
    foreach ($edit in @{ case = $null }, @{ case = 'providerprobe' }, @{ case = 'Other' }) {
        Reset-Run -MadeBy 'ProviderProbe'
        $ledger.case = $edit.case
        Save-RunLedger $stage $ledger
        Assert-That ((Sweep -Apply) -like '*left alone: The ledger names no known case*' -and !$removed.Count) "a ledger of no known case removes nothing: $($edit.case)"
    }
    Reset-Run -MadeBy 'ProviderProbe'
    $ledger.Remove('case')
    Save-RunLedger $stage $ledger
    Assert-That ((Sweep -Apply) -like '*names no known case*' -and !$removed.Count) 'nor one with none at all'
    foreach ($folder in $null, "$stage-elsewhere") {
        Reset-Run
        $ledger.folder = $folder
        Save-RunLedger $stage $ledger
        Assert-That ((Sweep -Apply) -like '*written in another folder*' -and !$removed.Count) 'a copy of a run''s folder is not the run''s'
    }
    Reset-Run
    $ledger.environments = @($envId, 'x')
    Save-RunLedger $stage $ledger
    Assert-That ((Sweep -Apply) -like '*invalid environment ID*' -and !$removed.Count) 'nor one with something else for an environment''s ID'
    Reset-Run
    $ledger.engine = 'other'
    Save-RunLedger $stage $ledger
    Assert-That ((Sweep -Apply) -like '*left alone: The run used another Docker engine*-Clean -Apply*' -and !$removed.Count) 'a run of another engine: said, nothing removed'
    Must-Refuse { Assert-RunBuilder 'work' $run } 'Not the builder of the run'
    Reset-Run
    $programs = @(@{ Name = 'rm-luna-test-core.exe'; ProcessId = 1234 })
    & {
        function Stop-FailedNativeFixture { throw 'still running: 1234' }
        Assert-That ((Sweep -Apply) -like '*left alone: still running*' -and !$removed.Count) 'with a core that will not end, nothing goes'
    }
    $programs = @()

    # --- The run's folder: gone, or down to what it logged. ---
    function New-RunFolder {
        if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
        $null = New-Item -ItemType Directory -Path "$stage/core/1", "$stage/claude-cli/bin"
        foreach ($file in 'luna.log', 'acceptance.json', 'drive.txt', 'core/1/core.log', 'rm-luna-test.exe', 'core/1/luna.exe', 'claude-cli/bin/claude', 'test-hook.secret') {
            Set-Content -LiteralPath "$stage/$file" -Value 'x'
        }
        (Get-Item -LiteralPath "$stage/claude-cli/bin/claude").IsReadOnly = $true
        $null = New-Item -ItemType Directory -Force -Path "$testBuild/elsewhere"
        Set-Content -LiteralPath "$testBuild/elsewhere/kept.bin" -Value 'x'
        $null = New-Item -ItemType ($IsWindows ? 'Junction' : 'SymbolicLink') -Path "$stage/link" -Target "$testBuild/elsewhere"
    }
    function Get-Kept { (Get-ChildItem -LiteralPath $stage -Recurse -File | Sort-Object FullName | ForEach-Object Name) -join ' ' }
    New-RunFolder
    Remove-RunFolder $stage -KeepLogs
    Assert-That ((Get-Kept) -ceq 'acceptance.json core.log drive.txt luna.log') "what tells how it failed stays: $(Get-Kept)"
    Assert-That (!(Test-Path -LiteralPath "$stage/claude-cli") -and !(Test-Path -LiteralPath "$stage/link")) 'no empty folder or link stays'
    Remove-RunFolder $stage
    Assert-That (!(Test-Path -LiteralPath $stage)) 'a run that passed leaves no folder'
    New-RunFolder
    Remove-RunFolder $stage
    Assert-That (!(Test-Path -LiteralPath $stage) -and (Test-Path -LiteralPath "$testBuild/elsewhere/kept.bin")) 'what a link leads to stays'
    if ($IsWindows) {
        New-RunFolder
        $open = [IO.File]::Open("$stage/rm-luna-test.exe", 'Open', 'Read', 'Read')
        try { $said = Remove-RunFolder $stage -Seconds 0 3>&1 } finally { $open.Dispose() }
        Assert-That ("$said" -like '*Not removed: *rm-luna-test.exe*' -and (Get-Kept) -ceq 'rm-luna-test.exe') "a held file is said, and ends nothing: $said"
    }
    Must-Refuse { Remove-RunFolder "$testBuild/elsewhere" } "Not a run's folder"
    Reset-Run
    Set-Content -LiteralPath "$stage/rm-luna-test.exe" -Value 'x'
    $null = Sweep
    Assert-That (Test-Path -LiteralPath "$stage/rm-luna-test.exe") 'a list changes nothing'
    $null = Sweep -Apply
    Assert-That ((Get-Kept) -ceq 'registry.json') "a killed run's copies go once nothing else is left: $(Get-Kept)"
    Reset-Run { param($e) $e.volume_created = $null }
    Set-Content -LiteralPath "$stage/rm-luna-test.exe" -Value 'x'
    $null = Sweep -Apply
    Assert-That (Test-Path -LiteralPath "$stage/rm-luna-test.exe") 'and stay while something is'

    # --- -Case, in whatever case it was typed. ---
    Assert-That ((Resolve-RunCase 'endtoend') -ceq 'EndToEnd' -and (Resolve-RunCase 'IMAGE') -ceq 'Image') 'one spelling'
    Must-Refuse { Resolve-RunCase 'Ima' } 'No such case'
    $script = [Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/environment-tests.ps1", [ref]$null, [ref]$null)
    $parameter = $script.ParamBlock.Parameters | Where-Object { $_.Name.VariablePath.UserPath -ceq 'Case' }
    $spelled = ($parameter.Attributes | Where-Object { $_.TypeName.Name -ceq 'ValidateSet' }).PositionalArguments.Value
    Assert-That (($spelled -join ' ') -ceq ($LeftoverCases -join ' ')) 'the ledger and -Case know the same cases'
    $first = $script.EndBlock.Find({ param($a) $a -is [Management.Automation.Language.VariableExpressionAst] -and $a.VariablePath.UserPath -ceq 'Case' }, $true)
    Assert-That ("$($first.Parent)" -ceq '$Case = Resolve-RunCase $Case') "it is settled before anything reads it: $($first.Parent)"

    # --- Only a creation may take the ten minutes. ---
    & {
        $functions = $script.FindAll({ param($a) $a -is [Management.Automation.Language.FunctionDefinitionAst] -and $a.Name -ceq 'Driver' }, $true)
        . ([scriptblock]::Create("$functions"))
        $report = Join-Path $testBuild 'report.json'
        $creationSeconds = 600
        $runLedger = $ledger
        function Invoke-ProvisionProcess($Mode, $Arguments, $Seconds) { Set-Content -LiteralPath $report "{""limit"":$Seconds}"; @{ Code = 0 } }
        foreach ($op in 'create', 'create-signed') { Assert-That ((Driver @($op, 'x')).limit -eq 600) "ten minutes: $op" }
        foreach ($op in 'status', 'start', 'stop-idle', 'stop-native-idle', 'WindDown') { Assert-That ((Driver @($op)).limit -eq 180) "three minutes: $op" }
    }

    # --- -Clean's own Docker, bounded, and the commands it prints. ---
    $pwsh = (Get-Process -Id $PID).Path
    $r = Invoke-DockerWithin @('-NoProfile', '-Command', '[Console]::Error.WriteLine("no"); "a b"; exit 3') 60 $pwsh
    Assert-That ($r.Code -eq 3 -and $r.Out -ceq 'a b' -and $r.Err -ceq 'no') "what it said and how it ended: $($r | ConvertTo-Json -Compress)"
    $wait = [Diagnostics.Stopwatch]::StartNew()
    Must-Refuse { Invoke-DockerWithin @('-NoProfile', '-Command', 'Start-Sleep 60') 1 $pwsh } 'did not answer within 1 s'
    Assert-That ($wait.Elapsed.TotalSeconds -lt 30) 'one that stalls is not waited for'
    Assert-That ((Format-DockerCommand @('--config', "C:\a b\it's", 'buildx', 'rm', 'x')) -ceq "docker --host $LeftoverHost --config 'C:\a b\it''s' buildx rm x") 'a path is quoted'
    Assert-That (!(Invoke-RunSweep (Join-Path $testBuild 'none'))) 'a checkout with no test build has nothing to clean'
} finally {
    if (Test-Path -LiteralPath $testBuild) { Remove-Item -LiteralPath $testBuild -Recurse }
}
Write-Host 'Environment leftovers tests passed'
