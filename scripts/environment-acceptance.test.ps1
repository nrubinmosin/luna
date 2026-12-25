#Requires -Version 7.4
# How the environment tests wait: for Luna's work by how it ended, not by its
# words, and with input only for a pane that takes it. On a made-up window.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/environment-cleanup.ps1"
. "$PSScriptRoot/environment-leftovers.ps1"
. "$PSScriptRoot/environment-acceptance.ps1"

function Must-Refuse([scriptblock]$Run, [string]$Message) {
    try { & $Run | Out-Null } catch {
        if ("$_" -like "*$Message*") { return }
        throw
    }
    throw "Expected refusal matching $Message"
}
function Assert-That([bool]$Holds, [string]$What) { if (!$Holds) { throw "not so: $What" } }

# Drive, Until, Expect-Drive, Send-Exit and End-Fake as the script has them.
$script = [Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/environment-tests.ps1", [ref]$null, [ref]$null)
foreach ($name in 'Until', 'Expect-Drive', 'Send-Exit', 'End-Fake') {
    $found = $script.Find({ param($a) $a -is [Management.Automation.Language.FunctionDefinitionAst] -and $a.Name -ceq $name }, $true)
    . ([scriptblock]::Create("$found"))
}
$runLedger = $null
function Save-RunEnvironments { }
function Start-Sleep { }
$name = 'fixture'
$stage = Join-Path $PSScriptRoot "../test-build/clean-test-$([guid]::NewGuid().ToString('n'))"
$null = New-Item -ItemType Directory -Path $stage
$stage = (Resolve-Path -LiteralPath $stage).Path
$log = Join-Path $stage 'luna.log'
$window = @{ HasExited = $false; ExitCode = 0 }
$drove = [Collections.Generic.List[string]]::new()
$answers = [Collections.Generic.Queue[string]]::new()
$typing = @{ After = 0 }
# What Luna logs as the window is asked how the environment stands.
$late = @{ Line = $null }
# Each action a person confirmed is answered with the next line of $answers.
function Drive([string[]]$Lines) {
    foreach ($line in $Lines) {
        $drove.Add($line)
        $said = switch -Wildcard ($line) {
            'environment state' { $late.Line; 'drive: environment status: "Running" ) Up error None' }
            'dialogs' { 'drive: environment-ask up' }
            'panels' { 'drive: no panel up' }
            'dump' { 'drive: board 1 layout 2 seats [Some("first"), Some("second")] peek None keyboard terminal active pane 2 chats 2' }
            'terms' {
                $taken = $typing.After-- -gt 0 ? 'takes none' : 'takes input'
                "drive: terms [`"first Live(1) None None takes input None`", `"second Live(2) None None $taken None`"]"
            }
            'environment-confirm yes' { if ($answers.Count) { $answers.Dequeue() } }
        }
        if ($said) { Add-Content -LiteralPath $log -Value $said }
    }
}
function Reset([string[]]$Answers) {
    $script:driveSaid = @{}
    $script:workSeen = @{ Line = 0; Judged = $false }
    $late.Line = $null
    $drove.Clear()
    $script:answers.Clear()
    foreach ($a in $Answers) { $script:answers.Enqueue($a) }
    Set-Content -LiteralPath $log -Value 'drive: environment_remove succeeded'
}
$busy = 'drive: environment_remove failed: another Docker environment operation is in progress'

try {
    Set-StrictMode -Version Latest
    Reset 'drive: environment_remove succeeded'
    Invoke-EnvironmentWork 'remove'
    Assert-That (($drove -join ',') -ceq 'environment remove fixture,environment-confirm yes') "asked once: $drove"

    # An older success is not this one's, and what is busy is asked again.
    Reset $busy, 'drive: environment_remove succeeded'
    Invoke-EnvironmentWork 'remove' -ClosePanel
    Assert-That (@($drove -ceq 'environment-confirm yes').Count -eq 2 -and $drove[-1] -ceq 'panels') "asked again, the panel closed after: $drove"

    Reset 'drive: environment_update failed, held by sessions: in any words'
    Invoke-EnvironmentWork 'update' -Fails 'failed, held by sessions: '
    Until 'something later' { $true }
    Assert-NoFailedWork
    foreach ($other in 'succeeded', 'failed, held by a process: sleep') {
        Reset "drive: environment_update $other"
        Must-Refuse { Invoke-EnvironmentWork 'update' -Fails 'failed, held by sessions: ' } 'Not how the update'
    }
    Reset 'drive: environment_update failed: No room.'
    Must-Refuse { Invoke-EnvironmentWork 'update' } 'No room.'

    # What was asked for ends while the script looks whether to ask again.
    Reset
    $late.Line = 'drive: environment_update failed: Interrupted at the test checkpoint'
    Invoke-EnvironmentWork 'update' -Fails 'Interrupted at the test checkpoint' -AskAgain -1
    Assert-That (@($drove -ceq 'environment-confirm yes').Count -eq 1) "and is not asked again: $drove"

    # Work that failed on its own ends whatever waits for its result.
    Reset
    $workSeen.Line = @(Get-Content -LiteralPath $log).Count
    Add-Content -LiteralPath $log -Value 'drive: environment_create failed: No image.'
    Must-Refuse { Until 'an environment' { $false } 600 } 'No image.'

    # Nor is it passed over by the next thing asked for; it is said once.
    Reset 'drive: environment_remove succeeded'
    Add-Content -LiteralPath $log -Value 'drive: environment_create failed: No image.', 'drive: environment_stop succeeded'
    Must-Refuse { Invoke-EnvironmentWork 'remove' } 'No image.'
    Assert-That (!$drove.Count) "nothing was asked: $drove"
    Invoke-EnvironmentWork 'remove'

    # Nothing is typed before the pane takes it, and then once.
    Reset
    $typing.After = 2
    $workSeen.Line = @(Get-Content -LiteralPath $log).Count
    Send-Exit 2
    Assert-That (($drove -join ',') -ceq 'focus 2,dump,terms,terms,terms,text exit,keys enter,terms') "typed once it takes input: $drove"

    # --- The guests' logs of a run that failed. ---
    $registry = Join-Path $stage 'registry.json'
    $ids = @{ Guest = 'a' * 64; Proxy = 'b' * 64; Gone = 'c' * 64 }
    @{ entries = @(
            @{ record = @{ containerId = $ids.Guest }; sidecar = @{ process = @{ id = $ids.Proxy } } }
            @{ record = @{ containerId = $ids.Gone } }) } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $registry
    function Docker-Checked([string[]]$Arguments, [int]$Seconds, [switch]$AllowFailure) {
        if ($Arguments[-1] -ceq $ids.Gone) { throw 'No such container' }
        if ($Arguments[1] -ceq 'logs') { return @{ Code = 0; Out = "said by $($Arguments[-1][0])"; Err = '' } }
        [IO.File]::WriteAllText($Arguments[-1], 'the start and the end')
    }
    $said = Save-GuestLogs -Limit 7 3>&1
    Assert-That ("$said" -like "*$($ids.Gone) was not saved: No such container*") "one that is gone is said: $said"
    Assert-That ([IO.File]::ReadAllText("$stage/guest-$('a' * 12)-luna.log") -ceq 'the end') 'the end of a long log'
    Assert-That ((Get-Content -Raw -LiteralPath "$stage/guest-$('b' * 12)-container.log") -like 'said by b*') "the proxy's output"
    Assert-That (!(Test-Path -LiteralPath "$stage/guest-$('b' * 12)-luna.log")) 'which has no log of Luna'
} finally {
    Remove-Item -LiteralPath $stage -Recurse
}
Write-Host 'Environment acceptance helper tests passed'
