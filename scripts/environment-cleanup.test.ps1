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
        'exec -u' {
            if ($Arguments[-2] -cne 'LUNA-FAKE-GUARD pass acceptance-compose' -or $Arguments[-4] -cne "$conversation.jsonl") {
                throw 'Compose verdict was not checked literally in the selected transcript'
            }
            @{ Code = $fakeReply; Err = '' }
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
$Recreate = $false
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

function Observe($Request) { @{ compose = $guardPass; composeError = $guardError; conversation = $conversation } }
function Until($What, [scriptblock]$Ready) { if (!(& $Ready)) { throw "Timed out waiting for $What" } }
$chat = @{ id = 'fixture'; account = '/fixture/claude' }
$conversation = '00000000-0000-0000-0000-000000000001'
$id = 'fixture'
$guardPass = $false
$guardError = 'denied'
$fakeReply = 1
Must-Refuse { Require-AcceptanceComposeApproval $chat } 'rejected by the guard'
$guardPass = $true
$guardError = $null
Must-Refuse { Require-AcceptanceComposeApproval $chat } 'fake Claude to receive'
if ($recorded.ContainsKey('guardAllowedCompose')) { throw 'Core receipt alone counted as Compose approval' }
$fakeReply = 0
Require-AcceptanceComposeApproval $chat
if (!$recorded.guardAllowedCompose) { throw 'The verified fake receipt was not recorded' }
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
Write-Host 'Environment cleanup and Compose approval tests passed'
