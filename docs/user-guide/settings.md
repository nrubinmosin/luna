# Settings

Settings is a window over the main one, opened by the status bar's Settings
button or the Accounts window's. It opens on the General page every time.
Pages are listed on the left, with Luna's version under them, and the page is
on the right; only the page scrolls. Esc closes a question Settings is asking
(Roll back's), then Settings itself; so does its X. It has less on its pages
than 0.19's ([ADR-0030](../adr/0030-scope-of-0-20.md)).

Each setting is a row: its name and a line on what it does on the left, its
control on the right.

## Pages

| Page | Settings |
| --- | --- |
| General | Window scale (80% to 250%, on top of the display's scaling and Windows' text size: [the window](window.md)); play a sound; ask to turn G-SYNC off in NVIDIA's profile that holds Luna's exe name (Windows with an NVIDIA driver: [the window](window.md), G-SYNC); the accounts folder (Change…, Default) |
| Chats | Git worktree (offered by the new-chat dialog only in a folder in git) and Luna tools, as the new-chat dialog starts them; copy on select, for Claude Code and Codex chats (Off, On, As the account has it) |
| Agents & trust | Helpers per chat (- and +, 16 to start); delegates' auto-compaction (tokens or Off); trusted folders (Add folder..., Remove) |
| CLIs | For each CLI its version, what its last check found, and Check; **Roll back to** the version kept before this one, shut with the reason beside it where it would be refused; a version the automatic rollback turned away says so, and an open Settings shows it as soon as the rollback is made. Nothing here chooses a version otherwise ([updates](updates.md#the-clis)) |
| Updates | Luna's version, when it was last checked (a clock time, while it is the newest) and Check; Update... opens the status bar's update confirmation, the one the update chip opens, with the new version and its notes, before it downloads and installs; the core's version and the first 8 characters of its fingerprint, since when it runs and its process id, and Restart (Start when no core runs; off while an update holds the core), which ends the sessions in it: the chats resume in the new core from their transcripts |

- **New chats start with:** how the new-chat dialog's boxes start in a folder
  with no start of its own; a flip in the dialog is for that chat alone.
- **Accounts folder:** Change... and Default move where Luna looks for accounts.
  The accounts themselves are moved by hand.
- **Copy on select** (both CLIs): Off by default. A Codex chat is told at
  every start (`never` or `always`); Off and On are written into each Claude
  Code account's `.claude.json` before its next chat starts, where it differs.
  As the account has it passes nothing to Codex and leaves Claude Code's file
  alone ([accounts](accounts.md#what-luna-passes-at-every-start)). It is kept in
  `settings.json` in Luna's data folder, as `copyOnSelect`.

Gone: the cap on helpers' privilege and a helper's default mode,
the waiting marker, Codex hooks without asking, the wait guard, the worktree fetch and delete defaults, auto-handoff for leads, the
CLIs' channels, Use, marks, known-good list and Keep it. Long work says where
it is in words (Checking..., Downloading 0.171.0: 50%), and a time is the clock
time it happened. Auto-tile is on the title bar ([the window](window.md)). The sound and the new chat's boxes are kept in
`window.json` in Luna's data folder; the window scale is kept with the chat
list (`window\chats.json`), and Ctrl+=, Ctrl+- and Ctrl+0 change it too.

**Roll back** asks once, naming the CLI and both versions ("Roll back Claude
Code from 2.1.330 to 2.1.328?"), and then says what it did ("Rolled back Claude
Code: 2.1.330 → 2.1.328.") or why it did nothing, in the core's words. If the
current version is no longer the one you saw (a check installed another), it
says so and the versions on the page are read again; look and press it again.
Running sessions keep their version ([updates](updates.md#the-clis)).

## Repairing Windows data folder permissions

If `luna.log` says Luna could not make a data folder entry private, Windows
may still give the entry to Administrators and inherit access for other
signed-in users. An ordinary Luna process cannot rewrite that ACL. Repair
it once from an elevated PowerShell, then start Luna as your ordinary user.

1. In an ordinary PowerShell opened as the account that runs Luna, run
   `whoami /user` and copy the SID. Find the data folder named in the warning.
2. Quit Luna, its core, and any managed CLIs. Back up the dedicated Luna data
   folder before continuing. The repair rewrites ACLs throughout that folder,
   so use it only on a local NTFS folder that belongs to Luna. The script
   stops if it finds a link or junction.
3. Save the script below as `repair-luna.ps1` outside the data folder.
   Set `$Data` to that folder and `$OwnerSid` to the SID from step 1.
   Run `pwsh -File .\repair-luna.ps1` to preview all changes. Then use
   `pwsh -File .\repair-luna.ps1 -Apply` in an elevated PowerShell.
4. Start Luna normally and check the new startup messages in `luna.log`.
   An ACL repair controls future access. Use a trusted backup for any file
   whose contents might have been changed while the folder was open.

The script uses `takeown` and `icacls` to restore the ordinary account as
owner. The root gets a protected ACL granting Full Control to that account,
SYSTEM, and Administrators. Children inherit those grants. Cleanup removes
only empty, set-aside lock files and archives one quarantined `luna.log` as
`luna.log.old`. If several quarantined logs exist or the archive name is
taken, the script stops so you can back up each log under a separate name.

```powershell
#Requires -Version 7.4
param([switch]$Apply)

$ErrorActionPreference = 'Stop'
$Data = 'C:\path\to\Luna'
$OwnerSid = 'S-1-5-21-REPLACE-WITH-YOUR-SID'

$root = Get-Item -LiteralPath $Data -Force
if ($root -isnot [IO.DirectoryInfo] -or $null -eq $root.Parent -or
    $root.FullName -notmatch '^[A-Za-z]:\\') {
    throw 'Use a dedicated local Luna data folder.'
}
try {
    $OwnerSid = [Security.Principal.SecurityIdentifier]::new($OwnerSid).Value
} catch {
    throw 'Set OwnerSid to the SID from whoami /user in the ordinary Luna account.'
}

function Assert-Plain($Item) {
    if (($Item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $Item.LinkType -eq 'HardLink') {
        throw "Repair stopped at a link: $($Item.FullName)"
    }
}
for ($p = $root; $p; $p = $p.Parent) {
    Assert-Plain $p
}

$items = [Collections.Generic.List[IO.FileSystemInfo]]::new()
$items.Add($root)
for ($i = 0; $i -lt $items.Count; $i++) {
    if ($items[$i] -is [IO.DirectoryInfo]) {
        foreach ($child in Get-ChildItem -LiteralPath $items[$i].FullName -Force) {
            Assert-Plain $child
            $items.Add($child)
        }
    }
}

$suffix = '(\.untrusted-[0-9a-f]{16})+$'
$rootLocks = '^(account-settings|library-state\.json|library-system|luna\.log|luna\.window|nvidia-profile|settings\.json)\.lock'
$identifiers = '[0-9a-z-]+(?:\.[0-9a-z-]+)*'
$versionDir = "\d+\.\d+\.\d+(?:-$identifiers)?(?:\+$identifiers)?(?:~\d+)?"
$logs = @()
$emptyLocks = @()
foreach ($file in $items) {
    if ($file -isnot [IO.FileInfo]) { continue }
    $rel = [IO.Path]::GetRelativePath($root.FullName, $file.FullName)
    if ($rel -match ('^luna\.log' + $suffix)) {
        $logs += $file
    }
    if ($file.Length -eq 0 -and (
        $rel -match ($rootLocks + $suffix) -or
        $rel -match ('^(claude|codex)-cli\\state\.lock' + $suffix) -or
        $rel -match ('^(claude|codex)-cli\\in-use\\' + $versionDir + $suffix)
    )) {
        $emptyLocks += $file
    }
}
foreach ($item in $items) { "Repair owner and ACL: $($item.FullName)" }
foreach ($file in $emptyLocks) { "Delete empty lock: $($file.FullName)" }
$oldLog = Join-Path $root.FullName 'luna.log.old'
if ($logs.Count -gt 1 -or ($logs.Count -eq 1 -and (Test-Path -LiteralPath $oldLog))) {
    throw 'Multiple quarantined logs or an existing luna.log.old. Back up the logs under distinct names before retrying.'
}
if ($logs.Count -eq 1) { "Rename log: $($logs[0].FullName) -> $oldLog" }
if (-not $Apply) { return }

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run the repair from an elevated PowerShell.'
}
$underRoot = $root.FullName.TrimEnd('\') + '\'
if (Get-CimInstance Win32_Process | Where-Object {
    $_.ExecutablePath -and $_.ExecutablePath.StartsWith($underRoot, [StringComparison]::OrdinalIgnoreCase)
}) {
    throw 'Close Luna, its core and any managed CLIs before repairing their data folder.'
}

function Invoke-RepairCommand([string]$Command, [string[]]$Arguments) {
    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Command failed with exit code $LASTEXITCODE." }
}
$takeown = Join-Path $env:SystemRoot 'System32/takeown.exe'
$icacls = Join-Path $env:SystemRoot 'System32/icacls.exe'
Invoke-RepairCommand $takeown @('/F', $root.FullName, '/A')
$acl = Get-Acl -LiteralPath $root.FullName
$sddl = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;$OwnerSid)"
$acl.SetSecurityDescriptorSddlForm($sddl, [Security.AccessControl.AccessControlSections]::Access)
Set-Acl -LiteralPath $root.FullName -AclObject $acl

foreach ($item in $items) {
    # Native tools need an extended-length path for deep quarantine chains.
    $nativePath = $item.FullName
    if ($nativePath.Length -ge 260) { $nativePath = '\\?\' + $nativePath }
    if ($item -ne $root) {
        Assert-Plain (Get-Item -LiteralPath $item.FullName -Force)
        Invoke-RepairCommand $takeown @('/F', $nativePath, '/A')
        Invoke-RepairCommand $icacls @($nativePath, '/reset', '/L', '/Q')
    }
    Invoke-RepairCommand $icacls @($nativePath, '/setowner', "*$OwnerSid", '/L', '/Q')
}

if ($logs.Count -eq 1) {
    Assert-Plain (Get-Item -LiteralPath $logs[0].FullName -Force)
    [IO.File]::Move($logs[0].FullName, $oldLog)
}
foreach ($file in $emptyLocks) {
    $current = Get-Item -LiteralPath $file.FullName -Force
    Assert-Plain $current
    if ($current -is [IO.FileInfo] -and $current.Length -eq 0) {
        Remove-Item -LiteralPath $current.FullName -Force
    }
}
```
