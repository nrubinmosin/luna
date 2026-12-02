#Requires -Version 7.4
param([string]$TestBuild)

. "$PSScriptRoot/lib.ps1"
if (-not $IsWindows) { throw 'The repair fixture requires Windows and NTFS.' }

if (-not $TestBuild) { $TestBuild = Join-Path $RepoRoot 'test-build' }
$TestBuild = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($TestBuild))
$drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($TestBuild))
$format = $drive.DriveFormat
if ($drive.DriveType -ne 'Fixed' -or $format -ne 'NTFS') {
    throw "The repair fixture requires a local NTFS volume. $($drive.Name) is $($drive.DriveType), $format."
}
"Repair fixture: $TestBuild ($format)"
$fixture = Join-Path $TestBuild ('repair-test-' + [guid]::NewGuid().ToString('n'))
$root = Join-Path $fixture 'luna'
$script = Join-Path $PSScriptRoot 'repair-windows-data.ps1'
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$private = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;$sid)"
$loose = 'D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1301bf;;;AU)(A;OICI;RC;;;OW)'

function New-TestDirectory([string]$Path, [string]$Sddl) {
    $security = [Security.AccessControl.DirectorySecurity]::new()
    $security.SetSecurityDescriptorSddlForm($Sddl)
    [IO.FileSystemAclExtensions]::Create([IO.DirectoryInfo]::new($Path), $security)
}

function Assert-Refuses([scriptblock]$Run, [string]$Message) {
    try { & $Run | Out-Null } catch {
        if ($_.Exception.Message -like "*$Message*") { return }
        throw
    }
    throw "Expected refusal containing $Message"
}

New-Item -ItemType Directory -Path $fixture -Force | Out-Null
try {
    New-TestDirectory $root $private
    $openRoot = Join-Path $fixture 'open'
    New-TestDirectory $openRoot $loose
    Assert-Refuses { & $script -Data $openRoot } 'protected, inheritable private ACL'

    $agents = Join-Path $root 'agents'
    New-TestDirectory $agents $loose
    $note = Join-Path $agents 'plain.md'
    [IO.File]::WriteAllText($note, 'copied contents')
    $longName = ('n' * 220) + '.md'
    $longNote = Join-Path $agents $longName
    if ($longNote.Length -le 260) { throw 'The fixture must use a long path.' }
    [IO.File]::WriteAllText($longNote, 'long note')
    $outside = Join-Path $fixture 'outside'
    New-Item -ItemType Directory -Path $outside | Out-Null
    $external = Join-Path $outside 'external.md'
    [IO.File]::WriteAllText($external, 'outside')
    New-Item -ItemType HardLink -Path (Join-Path $agents 'linked.md') -Target $external | Out-Null
    New-Item -ItemType Junction -Path (Join-Path $agents 'junction') -Target $outside | Out-Null
    $namedNote = Join-Path $agents 'streams.md'
    [IO.File]::WriteAllText($namedNote, 'original note')
    Set-Content -LiteralPath $namedNote -Stream extra -Value 'named data'

    $codex = Join-Path $root 'codex-cli'
    New-TestDirectory $codex $loose
    $inUse = Join-Path $codex 'in-use'
    $version = Join-Path $codex 'versions/0.172.0'
    New-Item -ItemType Directory -Path $inUse,$version -Force | Out-Null
    $chainName = '0.172.0' + '.untrusted-1234567890abcdef' * 9
    [IO.File]::WriteAllBytes((Join-Path $inUse $chainName), [byte[]]@())
    [IO.File]::WriteAllText((Join-Path $version 'codex.exe'), 'original binary')
    [IO.File]::WriteAllText((Join-Path $codex 'state.json'), 'original state')
    $oldProviderAcl = (Get-Acl -LiteralPath $codex).Sddl
    $claude = Join-Path $root 'claude-cli'
    New-TestDirectory $claude $private
    $claudeStage = Join-Path $claude 'staging'
    New-TestDirectory $claudeStage $loose

    $namedLock = Join-Path $root 'settings.json.lock.untrusted-234567890abcdef1'
    $emptyLock = Join-Path $root 'settings.json.lock.untrusted-34567890abcdef12'
    $log = Join-Path $root 'luna.log.untrusted-1234567890abcdef'
    foreach ($lock in $namedLock,$emptyLock) { [IO.File]::WriteAllBytes($lock, [byte[]]@()) }
    Set-Content -LiteralPath $namedLock -Stream extra -Value 'named data'
    [IO.File]::WriteAllText($log, 'archived log')

    $preview = @(& $script -Data $root)
    if ("Copy note contents: $longNote" -notin $preview -or @($preview -like 'Back up exposed provider storage:*').Count -ne 2 -or
        -not [IO.File]::Exists($longNote) -or -not [IO.Directory]::Exists($codex) -or -not [IO.File]::Exists($log)) {
        throw 'Preview did not describe the repair without applying it.'
    }

    # Simulate interruption after the old agents directory moved.
    $interrupted = Join-Path $root 'agents.old-20261130T112233Z-01234567'
    $staged = Join-Path $root '.agents-repair-20261130T112233Z-01234567'
    New-TestDirectory $staged $private
    [IO.Directory]::Move($agents, $interrupted)
    Assert-Refuses { & $script -Data $root } 'restore its original folder (agents.old-20261130T112233Z-01234567)'
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    try { $elevated = [LunaRepairFile]::Elevated($identity.AccessToken) } finally { $identity.Dispose() }
    if (-not $elevated) {
        Assert-Refuses { & $script -Data $root -Apply } 'An agents swap was interrupted'
    }
    if ([IO.Directory]::Exists($agents) -or -not [IO.Directory]::Exists($staged) -or
        -not [IO.Directory]::Exists($interrupted) -or -not [IO.File]::Exists($log)) {
        throw 'The interrupted repair changed files.'
    }
    [IO.Directory]::Move($interrupted, $agents)
    [IO.Directory]::Move($staged, (Join-Path $fixture 'staged-copy'))

    if ($elevated) {
        Assert-Refuses { & $script -Data $root -Apply } 'without administrator rights'
        if (-not [IO.File]::Exists($longNote) -or -not [IO.File]::Exists($log) -or -not [IO.Directory]::Exists($codex)) {
            throw 'Elevated Apply changed the fixture.'
        }
        'Preview, interrupted-swap detection and elevated Apply refusal passed. Run this fixture under an ordinary token to test Apply.'
        return
    }

    & $script -Data $root -Apply
    if (-not [IO.File]::Exists($emptyLock) -or -not [IO.File]::Exists($namedLock) -or
        (Get-Content -LiteralPath $namedLock -Stream extra -Raw).Trim() -ne 'named data' -or
        [IO.File]::ReadAllText((Join-Path $root 'luna.log.old')) -ne 'archived log') {
        throw 'Apply did not preserve the root locks or archive the log.'
    }
    $codexBackup = @(Get-ChildItem -LiteralPath $root -Directory -Filter 'codex-cli.old-*')
    $claudeBackup = @(Get-ChildItem -LiteralPath $root -Directory -Filter 'claude-cli.old-*')
    if ([IO.Directory]::Exists($codex) -or [IO.Directory]::Exists($claude) -or $codexBackup.Count -ne 1 -or $claudeBackup.Count -ne 1 -or
        -not [IO.File]::Exists((Join-Path $codexBackup[0].FullName "in-use/$chainName")) -or
        (Get-Acl -LiteralPath $codexBackup[0].FullName).Sddl -ne $oldProviderAcl -or
        [IO.File]::ReadAllText((Join-Path $codexBackup[0].FullName 'versions/0.172.0/codex.exe')) -ne 'original binary' -or
        [IO.File]::ReadAllText((Join-Path $codexBackup[0].FullName 'state.json')) -ne 'original state') {
        throw 'Provider storage was not moved intact.'
    }
    $agentsBackup = @(Get-ChildItem -LiteralPath $root -Directory -Filter 'agents.old-*')
    $acl = Get-Acl -LiteralPath $agents
    if ($agentsBackup.Count -ne 1 -or -not $acl.AreAccessRulesProtected -or
        $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne $sid -or [IO.File]::ReadAllText($note) -ne 'copied contents' -or
        [IO.File]::ReadAllText($longNote) -ne 'long note' -or
        [IO.File]::Exists($namedNote) -or [IO.File]::Exists((Join-Path $agents 'linked.md')) -or
        [IO.Directory]::Exists((Join-Path $agents 'junction')) -or [IO.File]::ReadAllText($external) -ne 'outside' -or
        -not [IO.File]::Exists((Join-Path $agentsBackup[0].FullName 'plain.md')) -or
        -not [IO.Directory]::Exists((Join-Path $agentsBackup[0].FullName 'junction'))) {
        throw 'The original agents folder was not kept intact with a private replacement.'
    }
    $again = @(& $script -Data $root)
    if (@($again -like 'Provider already backed up.*').Count -ne 2) { throw 'A rerun did not recognize the completed provider moves.' }

    $busyRoot = Join-Path $fixture 'busy'
    $busyAgents = Join-Path $busyRoot 'agents'
    New-TestDirectory $busyRoot $private
    New-TestDirectory $busyAgents $loose
    $busyNote = Join-Path $busyAgents 'busy.md'
    [IO.File]::WriteAllText($busyNote, 'busy note')
    $busy = [IO.File]::Open($busyNote, [IO.FileMode]::Open, [IO.FileAccess]::Write, [IO.FileShare]::Read)
    try {
        Assert-Refuses { & $script -Data $busyRoot -Apply } 'calling "Move"'
    } finally { $busy.Dispose() }
    if ([IO.File]::ReadAllText($busyNote) -ne 'busy note') { throw 'Apply changed an open source.' }
    Assert-Refuses { & $script -Data $busyRoot -Apply } 'An agents swap was interrupted'
    "Ordinary-token Apply passed with a $($longNote.Length)-character note and an interrupted-swap fixture."
} finally {
    $checked = (Resolve-Path -LiteralPath $fixture).ProviderPath
    if ($checked -cne $fixture -or [IO.Path]::GetDirectoryName($checked) -cne $TestBuild) {
        throw "Unsafe fixture cleanup path: $checked"
    }
    Remove-Item -LiteralPath $checked -Recurse -Force
}
