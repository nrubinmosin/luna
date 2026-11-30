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
$user = [Security.Principal.WindowsIdentity]::GetCurrent().User
$administrators = 'S-1-5-32-544'
$trusted = @($user.Value, $administrators, 'S-1-5-18', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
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
    const uint GenericRead = 0x80000000, Delete = 0x10000, ReadAttributes = 0x80;
    const uint OpenExisting = 3, ShareRead = 1, ShareWrite = 2;
    const uint OpenReparsePoint = 0x00200000, BackupSemantics = 0x02000000;
    const uint Directory = 0x10, ReparsePoint = 0x400, Device = 0x40;
    const int FileDispositionInfo = 4, FileStreamInfo = 7;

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
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool SetFileInformationByHandle(SafeFileHandle handle, int infoClass, ref byte delete, int size);

    public static SafeFileHandle Open(string path, bool directory, bool delete) {
        uint access = directory ? ReadAttributes : GenericRead;
        if (delete) access |= Delete;
        var handle = CreateFileW(@"\\?\" + path, access, directory ? ShareRead | ShareWrite : ShareRead,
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

    // NTFS stream sizes come from the open file. Refuse if enumeration
    // fails or needs more room than the buffer.
    public static bool StreamsMatch(SafeFileHandle handle, bool empty) {
        const int capacity = 65536;
        var buffer = Marshal.AllocHGlobal(capacity);
        try {
            if (!GetFileInformationByHandleEx(handle, FileStreamInfo, buffer, capacity))
                throw new Win32Exception();
            if (!empty) {
                const string name = "::$DATA";
                int nameBytes = Marshal.ReadInt32(buffer, 4);
                return Marshal.ReadInt32(buffer, 0) == 0 && nameBytes == name.Length * sizeof(char) &&
                    Marshal.PtrToStringUni(IntPtr.Add(buffer, 24), name.Length) == name;
            }
            for (int offset = 0; ; ) {
                if (Marshal.ReadInt64(buffer, offset + 8) != 0) return false;
                int next = Marshal.ReadInt32(buffer, offset);
                if (next == 0) return true;
                if (next < 24 || next > capacity - offset - 24)
                    throw new IOException("Invalid NTFS stream information.");
                offset += next;
            }
        } finally {
            Marshal.FreeHGlobal(buffer);
        }
    }

    public static void Remove(SafeFileHandle handle) {
        byte delete = 1;
        if (!SetFileInformationByHandle(handle, FileDispositionInfo, ref delete, 1))
            throw new Win32Exception();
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
    if ($descriptor.Owner.Value -notin $trusted -or -not $descriptor.DiscretionaryAcl) { return $false }
    foreach ($ace in $descriptor.DiscretionaryAcl) {
        if ($ace.AceType -eq 'AccessDenied') { continue }
        if ($ace.AceType -ne 'AccessAllowed' -or $ace.SecurityIdentifier.Value -notin $trusted) { return $false }
    }
    return $true
}

function Remove-EmptyLock($File, [bool]$Legacy) {
    try {
        $handle = [LunaRepairFile]::Open($File.FullName, $false, [bool]$Apply)
        try {
            if ($Legacy) {
                $acl = Get-Acl -LiteralPath $File.FullName
                if ($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne $administrators -or (Test-Private $acl)) {
                    return
                }
            }
            if (-not [LunaRepairFile]::StreamsMatch($handle, $true)) {
                Write-Warning "Leaving lock with data in an NTFS stream: $($File.FullName)"
                return
            }
            if ($Apply) { [LunaRepairFile]::Remove($handle) }
            "Delete empty lock: $($File.FullName)"
        } finally { $handle.Dispose() }
    } catch {
        Write-Warning "Leaving lock $($File.FullName): $_"
    }
}

function Repair-Locks($Directory, [string]$Names) {
    $pin = [LunaRepairFile]::Open($Directory.FullName, $true, $false)
    try {
        $suffix = '(\.untrusted-[0-9a-f]{16})+$'
        if ($Apply) { Assert-Closed }
        foreach ($item in Get-ChildItem -LiteralPath $Directory.FullName -Force) {
            if ($item.Name -match ($Names + $suffix)) {
                Remove-EmptyLock $item $false
            } elseif ($item.Name -match ($Names + '$')) {
                Remove-EmptyLock $item $true
            } elseif ($item.Name -match $suffix -and $item.Name -notmatch ('^luna\.log' + $suffix)) {
                "Leave unrecognized set-aside name: $($item.FullName)"
            }
        }
    } finally { $pin.Dispose() }
}

function Repair-Agents($Agents) {
    $pin = [LunaRepairFile]::Open($Agents.FullName, $true, $false)
    $stage = $null
    $saved = $null
    $copied = [Collections.Generic.List[string]]::new()
    try {
        try {
            if (Test-Private (Get-Acl -LiteralPath $Agents.FullName)) { return }
            "Replace agents with a private copy: $($Agents.FullName)"
            if ($Apply) {
                $stage = [IO.DirectoryInfo]::new((Join-Path $root.FullName ('.agents-repair-' + [guid]::NewGuid().ToString('n'))))
                $acl = [Security.AccessControl.DirectorySecurity]::new()
                $acl.SetSecurityDescriptorSddlForm("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;$($user.Value))")
                [IO.FileSystemAclExtensions]::Create($stage, $acl)
            }
            foreach ($item in Get-ChildItem -LiteralPath $Agents.FullName -Force) {
                try {
                    $handle = [LunaRepairFile]::Open($item.FullName, $false, $false)
                    try {
                        if (-not [LunaRepairFile]::StreamsMatch($handle, $false)) {
                            throw 'The note has named NTFS streams.'
                        }
                        if ($Apply) {
                            $inputFile = [IO.FileStream]::new($handle, [IO.FileAccess]::Read)
                            try {
                                $target = Join-Path $stage.FullName $item.Name
                                $outputFile = [IO.File]::Open($target, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
                                try { $inputFile.CopyTo($outputFile) } finally { $outputFile.Dispose() }
                            } finally { $inputFile.Dispose() }
                            $copied.Add($item.Name)
                        }
                        "Copy note contents: $($item.FullName)"
                    } finally { $handle.Dispose() }
                } catch {
                    if ($Apply -and $stage -and (Test-Path -LiteralPath (Join-Path $stage.FullName $item.Name))) { throw }
                    Write-Warning "Leaving entry in the old agents folder: $($item.FullName). $_"
                }
            }
        } finally { $pin.Dispose() }
        if (-not $Apply) { return }
        Assert-Closed
        $saved = Join-Path $root.FullName ('agents.old-' + [guid]::NewGuid().ToString('n'))
        [IO.Directory]::Move($Agents.FullName, $saved)
        try { [IO.Directory]::Move($stage.FullName, $Agents.FullName) }
        catch {
            [IO.Directory]::Move($saved, $Agents.FullName)
            throw
        }
        $stage = $null
        Assert-Closed
        $backupPin = [LunaRepairFile]::Open($saved, $true, $false)
        try {
            foreach ($name in $copied) {
                $source = Join-Path $saved $name
                try {
                    $handle = [LunaRepairFile]::Open($source, $false, $true)
                    try {
                        if (-not [LunaRepairFile]::StreamsMatch($handle, $false)) { continue }
                        $stream = [IO.FileStream]::new($handle, [IO.FileAccess]::Read)
                        try {
                            $oldHash = (Get-FileHash -InputStream $stream).Hash
                            $newHash = (Get-FileHash -LiteralPath (Join-Path $Agents.FullName $name)).Hash
                            if ($oldHash -eq $newHash) { [LunaRepairFile]::Remove($handle) }
                        } finally { $stream.Dispose() }
                    } finally { $handle.Dispose() }
                } catch {
                    Write-Warning "Leaving original note $source in the backup. $_"
                }
            }
            $remaining = Get-ChildItem -LiteralPath $saved -Force | Select-Object -First 1
        } finally { $backupPin.Dispose() }
        if ($remaining) {
            "Old agents folder with skipped entries: $saved"
        } else {
            [IO.Directory]::Delete($saved)
        }
    } finally {
        if ($stage -and $stage.Exists) { [IO.Directory]::Delete($stage.FullName, $true) }
    }
}

$pins = [Collections.Generic.Stack[Microsoft.Win32.SafeHandles.SafeFileHandle]]::new()
try {
    $ancestors = [Collections.Generic.Stack[string]]::new()
    for ($part = $root; $part; $part = $part.Parent) { $ancestors.Push($part.FullName) }
    foreach ($path in $ancestors) { $pins.Push([LunaRepairFile]::Open($path, $true, $false)) }

    if ($Apply) { Assert-Closed }
    $logs = @(Get-ChildItem -LiteralPath $root.FullName -Force | Where-Object Name -match '^luna\.log(\.untrusted-[0-9a-f]{16})+$')
    $archive = Join-Path $root.FullName 'luna.log.old'
    if ($logs.Count -gt 1 -or ($logs.Count -eq 1 -and (Test-Path -LiteralPath $archive))) {
        throw 'Log archive name is in use or multiple logs exist. Save them under distinct names before retrying.'
    }
    if ($logs.Count -eq 1) {
        $logPin = [LunaRepairFile]::Open($logs[0].FullName, $false, $false)
        $logPin.Dispose()
        if ($Apply) { [IO.File]::Move($logs[0].FullName, $archive) }
        "Rename log: $($logs[0].FullName) -> $archive"
    }

    Repair-Locks $root '^(account-settings|library-state\.json|library-system|luna\.log|luna\.window|nvidia-profile|settings\.json)\.lock'
    $version = '\d+\.\d+\.\d+(?:-[0-9a-z-]+(?:\.[0-9a-z-]+)*)?(?:\+[0-9a-z-]+(?:\.[0-9a-z-]+)*)?(?:~\d+)?'
    foreach ($providerName in 'claude-cli', 'codex-cli') {
        $provider = Get-Item -LiteralPath (Join-Path $root.FullName $providerName) -Force -ErrorAction SilentlyContinue
        if (-not $provider) { continue }
        $providerPin = [LunaRepairFile]::Open($provider.FullName, $true, $false)
        try {
            Repair-Locks $provider '^state\.lock'
            $inUse = Get-Item -LiteralPath (Join-Path $provider.FullName 'in-use') -Force -ErrorAction SilentlyContinue
            if ($inUse) { Repair-Locks $inUse "^$version" }
            $versions = Get-Item -LiteralPath (Join-Path $provider.FullName 'versions') -Force -ErrorAction SilentlyContinue
            if ($versions) {
                $versionsPin = [LunaRepairFile]::Open($versions.FullName, $true, $false)
                try {
                    if ($Apply) { Assert-Closed }
                    foreach ($dir in Get-ChildItem -LiteralPath $versions.FullName -Force) {
                        if ($dir.Name -notmatch "^$version$" -or $dir -isnot [IO.DirectoryInfo] -or
                            ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                            "Leave unexpected managed version entry: $($dir.FullName)"
                            continue
                        }
                        if (-not (Test-Private (Get-Acl -LiteralPath $dir.FullName))) {
                            if ($Apply) { [IO.Directory]::Delete($dir.FullName, $true) }
                            "Delete exposed managed version for redownload: $($dir.FullName)"
                        }
                    }
                } finally { $versionsPin.Dispose() }
            }
            foreach ($name in 'staging', 'versions', 'in-use') {
                $folder = Get-Item -LiteralPath (Join-Path $provider.FullName $name) -Force -ErrorAction SilentlyContinue
                if ($folder -and (($folder.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
                    -not (Test-Private (Get-Acl -LiteralPath $folder.FullName)))) {
                    Write-Warning "Managed storage still needs a private parent before redownload: $($folder.FullName)"
                }
            }
            if (-not (Test-Private (Get-Acl -LiteralPath $provider.FullName))) {
                Write-Warning "Managed storage still needs a private parent before redownload: $($provider.FullName)"
            }
        } finally { $providerPin.Dispose() }
    }
    $agents = Get-Item -LiteralPath (Join-Path $root.FullName 'agents') -Force -ErrorAction SilentlyContinue
    if ($agents) { Repair-Agents $agents }
} finally {
    while ($pins.Count) { $pins.Pop().Dispose() }
}
