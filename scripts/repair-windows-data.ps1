#Requires -Version 7.4
# Repairs the legacy ACL failure described in docs/user-guide/settings.md.
param(
    [Parameter(Mandatory)][string]$Data,
    [switch]$Apply
)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'This repair requires Windows and NTFS.' }
$root = Get-Item -LiteralPath $Data -Force
if ($root -isnot [IO.DirectoryInfo] -or $null -eq $root.Parent -or
    $root.FullName -notmatch '^[A-Za-z]:\\' -or [IO.DriveInfo]::new($root.Root.Name).DriveFormat -ne 'NTFS') {
    throw 'Use a dedicated Luna data directory on a local NTFS volume.'
}
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$user = $identity.User
$trusted = @($user.Value, 'S-1-5-32-544', 'S-1-5-18')
$trustedOwners = $trusted + 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
$rootPrefix = $root.FullName.TrimEnd('\') + '\'

# Pin ancestor directories against rename. For files, inspect and operate on
# the same handle, opening a link as itself and refusing it before reading.
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

public static class LunaRepairFile {
    const uint GenericRead = 0x80000000, ReadAttributes = 0x80;
    const uint OpenExisting = 3, ShareRead = 1, ShareWrite = 2;
    const uint OpenReparsePoint = 0x00200000, BackupSemantics = 0x02000000;
    const uint Directory = 0x10, ReparsePoint = 0x400, Device = 0x40;
    const int FileStreamInfo = 7;

    [StructLayout(LayoutKind.Sequential)]
    struct FileInformation {
        public uint Attributes, CreationLow, CreationHigh, AccessLow, AccessHigh;
        public uint WriteLow, WriteHigh, Volume, SizeHigh, SizeLow, Links, IndexHigh, IndexLow;
    }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern SafeFileHandle CreateFileW(string path, uint access, uint share, IntPtr security,
        uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetFileInformationByHandle(SafeFileHandle handle, out FileInformation info);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetFileInformationByHandleEx(SafeFileHandle handle, int infoClass, IntPtr buffer, int size);
    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool GetTokenInformation(SafeAccessTokenHandle token, int infoClass, out int result, int size, out int returned);

    public static bool Elevated(SafeAccessTokenHandle token) {
        const int TokenElevation = 20;
        if (!GetTokenInformation(token, TokenElevation, out int elevated, sizeof(int), out _))
            throw new Win32Exception();
        return elevated != 0;
    }

    public static SafeFileHandle Open(string path, bool directory) {
        uint access = directory ? ReadAttributes : GenericRead;
        uint share = directory ? ShareRead | ShareWrite : ShareRead;
        var handle = CreateFileW(@"\\?\" + path, access, share,
            IntPtr.Zero, OpenExisting, OpenReparsePoint | BackupSemantics, IntPtr.Zero);
        try {
            if (handle.IsInvalid || !GetFileInformationByHandle(handle, out var info))
                throw new Win32Exception();
            if ((info.Attributes & (ReparsePoint | Device)) != 0 ||
                ((info.Attributes & Directory) != 0) != directory || (!directory && info.Links != 1))
                throw new IOException("A link or different object is at this path.");
            return handle;
        } catch {
            handle.Dispose();
            throw;
        }
    }

    // Copy only the unnamed data stream. The original keeps any others.
    public static bool HasOnlyDefaultStream(SafeFileHandle handle) {
        const int capacity = 65536;
        const string name = "::$DATA";
        var buffer = Marshal.AllocHGlobal(capacity);
        try {
            if (!GetFileInformationByHandleEx(handle, FileStreamInfo, buffer, capacity))
                throw new Win32Exception();
            return Marshal.ReadInt32(buffer, 0) == 0 && Marshal.ReadInt32(buffer, 4) == name.Length * sizeof(char) &&
                Marshal.PtrToStringUni(IntPtr.Add(buffer, 24), name.Length) == name;
        } finally {
            Marshal.FreeHGlobal(buffer);
        }
    }
}
'@

function Assert-Closed {
    $running = Get-CimInstance Win32_Process | Where-Object {
        if ($_.ExecutablePath) { $_.ExecutablePath.StartsWith($rootPrefix, [StringComparison]::OrdinalIgnoreCase) }
        else { $_.Name -match '^(?:(?:rm-)?luna(?:-test)?(?:-core)?|codex|claude)\.exe$' }
    }
    if ($running) { throw 'Close Luna, its core, and its managed CLIs before applying the repair.' }
}

function Test-Private($Acl) {
    $descriptor = [Security.AccessControl.RawSecurityDescriptor]::new($Acl.GetSecurityDescriptorBinaryForm(), 0)
    if ($descriptor.Owner.Value -notin $trustedOwners -or -not $descriptor.DiscretionaryAcl) { return $false }
    foreach ($ace in $descriptor.DiscretionaryAcl) {
        if ($ace.AceType -eq 'AccessDenied') { continue }
        if ($ace.AceType -ne 'AccessAllowed' -or $ace.SecurityIdentifier.Value -notin $trusted) { return $false }
    }
    return $true
}

function Assert-PrivateRoot {
    $acl = Get-Acl -LiteralPath $root.FullName
    $inheritable = $acl.Access | Where-Object {
        $_.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value -eq $user.Value -and
        $_.AccessControlType -eq 'Allow' -and $_.FileSystemRights -eq 'FullControl' -and
        $_.InheritanceFlags -eq 'ContainerInherit, ObjectInherit' -and $_.PropagationFlags -eq 'None'
    }
    if (-not $acl.AreAccessRulesProtected -or -not (Test-Private $acl) -or -not $inheritable) {
        throw 'The data root needs a protected, inheritable private ACL. Keep Luna closed and use a private data directory.'
    }
}

function Test-PlainDirectory($Directory) {
    return $Directory -is [IO.DirectoryInfo] -and -not ($Directory.Attributes -band [IO.FileAttributes]::ReparsePoint)
}

function Test-ProviderPrivate($Provider) {
    if (-not (Test-Private (Get-Acl -LiteralPath $Provider.FullName))) { return $false }
    foreach ($name in 'in-use', 'staging', 'versions') {
        $child = Get-Item -LiteralPath (Join-Path $Provider.FullName $name) -Force -ErrorAction SilentlyContinue
        if (-not $child) { continue }
        if (-not (Test-PlainDirectory $child) -or -not (Test-Private (Get-Acl -LiteralPath $child.FullName))) { return $false }
        if ($name -eq 'versions') {
            foreach ($version in Get-ChildItem -LiteralPath $child.FullName -Force -Directory) {
                if (-not (Test-PlainDirectory $version) -or -not (Test-Private (Get-Acl -LiteralPath $version.FullName))) { return $false }
            }
        }
    }
    return $true
}

function New-BackupName([string]$Name) {
    $date = (Get-Date -AsUTC -Format "yyyyMMdd'T'HHmmss'Z'")
    return "$Name.old-$date-$([guid]::NewGuid().ToString('n').Substring(0, 8))"
}

function Repair-Agents($Agents) {
    $pin = [LunaRepairFile]::Open($Agents.FullName, $true)
    $stage = $null
    $backupName = New-BackupName 'agents'
    $saved = Join-Path $root.FullName $backupName
    try {
        if (Test-Private (Get-Acl -LiteralPath $Agents.FullName)) { return }
        "Back up agents and replace it with a private copy: $($Agents.FullName) -> $saved"
        if ($Apply) {
            $stageName = $backupName.Replace('agents.old-', '.agents-repair-')
            $stage = [IO.DirectoryInfo]::new((Join-Path $root.FullName $stageName))
            $acl = [Security.AccessControl.DirectorySecurity]::new()
            $acl.SetSecurityDescriptorSddlForm("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;$($user.Value))")
            [IO.FileSystemAclExtensions]::Create($stage, $acl)
        }
        foreach ($item in Get-ChildItem -LiteralPath $Agents.FullName -Force) {
            $handle = $null
            try {
                $handle = [LunaRepairFile]::Open($item.FullName, $false)
                if (-not [LunaRepairFile]::HasOnlyDefaultStream($handle)) {
                    throw 'The note has named NTFS streams.'
                }
            } catch {
                if ($handle) { $handle.Dispose() }
                Write-Warning "Leaving entry only in the original agents folder: $($item.FullName). $_"
                continue
            }
            try {
                if ($Apply) {
                    $inputFile = [IO.FileStream]::new($handle, [IO.FileAccess]::Read)
                    try {
                        $target = '\\?\' + (Join-Path $stage.FullName $item.Name)
                        $outputFile = [IO.File]::Open($target, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
                        try { $inputFile.CopyTo($outputFile) } finally { $outputFile.Dispose() }
                    } finally { $inputFile.Dispose() }
                }
                "Copy note contents: $($item.FullName)"
            } finally { $handle.Dispose() }
        }
    } finally { $pin.Dispose() }

    if ($Apply) {
        Assert-Closed
        [IO.Directory]::Move($Agents.FullName, $saved)
        [IO.Directory]::Move($stage.FullName, $Agents.FullName)
    }
}

if ($Apply -and [LunaRepairFile]::Elevated($identity.AccessToken)) {
    throw 'Run Apply from an ordinary PowerShell, without administrator rights.'
}

$pins = [Collections.Generic.Stack[Microsoft.Win32.SafeHandles.SafeFileHandle]]::new()
try {
    $ancestors = [Collections.Generic.Stack[string]]::new()
    for ($part = $root; $part; $part = $part.Parent) { $ancestors.Push($part.FullName) }
    foreach ($path in $ancestors) { $pins.Push([LunaRepairFile]::Open($path, $true)) }
    Assert-PrivateRoot

    $pending = @(Get-ChildItem -LiteralPath $root.FullName -Force -Filter '.agents-repair-*')
    if ($pending) {
        $names = $pending.Name -join ', '
        $backups = ($pending.Name -replace '^\.agents-repair-', 'agents.old-') -join ', '
        throw "An agents swap was interrupted ($names). Keep Luna closed. If agents is missing, restore its original folder ($backups) to agents before proceeding. Move the staged copy out of this folder before retrying."
    }
    if ($Apply) { Assert-Closed }
    $logs = @(Get-ChildItem -LiteralPath $root.FullName -Force | Where-Object Name -match '^luna\.log(\.untrusted-[0-9a-f]{16})+$')
    $archive = Join-Path $root.FullName 'luna.log.old'
    if ($logs.Count -gt 1 -or ($logs.Count -eq 1 -and (Test-Path -LiteralPath $archive))) {
        throw 'Log archive name is in use or multiple logs exist. Save them under distinct names before retrying.'
    }
    if ($logs.Count -eq 1) {
        $logPin = [LunaRepairFile]::Open($logs[0].FullName, $false)
        $logPin.Dispose()
        if ($Apply) { [IO.File]::Move($logs[0].FullName, $archive) }
        "Rename log: $($logs[0].FullName) -> $archive"
    }

    foreach ($name in 'claude-cli', 'codex-cli') {
        $path = Join-Path $root.FullName $name
        $provider = Get-Item -LiteralPath $path -Force -ErrorAction SilentlyContinue
        if (-not $provider) {
            if (Get-ChildItem -LiteralPath $root.FullName -Force -Filter "$name.old-*" | Select-Object -First 1) {
                "Provider already backed up. Luna will create it on next start: $path"
            }
            continue
        }
        $pin = [LunaRepairFile]::Open($path, $true)
        try { $private = Test-ProviderPrivate $provider } finally { $pin.Dispose() }
        if ($private) { continue }
        $saved = Join-Path $root.FullName (New-BackupName $name)
        if ($Apply) {
            Assert-Closed
            [IO.Directory]::Move($path, $saved)
        }
        "Back up exposed provider storage: $path -> $saved"
    }
    $agents = Get-Item -LiteralPath (Join-Path $root.FullName 'agents') -Force -ErrorAction SilentlyContinue
    if ($agents) { Repair-Agents $agents }
} finally {
    while ($pins.Count) { $pins.Pop().Dispose() }
    $identity.Dispose()
}
